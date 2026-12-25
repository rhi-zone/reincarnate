mod class;
#[cfg(test)]
mod evaluation_order_tests;
mod imports;
mod rewrites;
mod sanitize;
mod scaffold;
#[cfg(test)]
mod tests;

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt::Write;
use std::fs;
use std::path::Path;

use reincarnate_core::entity::PrimaryMap;
use reincarnate_core::error::CoreError;
use reincarnate_core::ir::module::TypeDecl;
use reincarnate_core::ir::{ClassDef, FieldDef, FuncId, MethodKind, Module, TypeId, Visibility};
use reincarnate_core::pipeline::{DebugConfig, LoweringConfig};
use reincarnate_core::project::RuntimeConfig;
use reincarnate_core::typecheck::CheckedModule;

use crate::ast_printer::escape_js_string;
use crate::types::ts_type_with_module;

// Re-export public items from sub-modules.
pub(crate) use class::ClassGroup;
pub(crate) use sanitize::sanitize_ident;

// Use items from sub-modules within this module.
use class::{emit_class, emit_function, emit_functions, group_by_class};
use imports::{
    check_calls_resolvable, collect_all_struct_names, collect_call_names_from_funcs,
    collect_class_references, collect_global_type_imports, collect_runtime_system_names,
    collect_type_refs_from_function, compute_transitive_value_imports, emit_external_imports,
    emit_free_function_imports, emit_function_imports_with_prefix, emit_imports,
    emit_intra_imports, emit_runtime_imports, emit_runtime_imports_for, registry_entry,
    relative_import_path, strip_unused_namespace_imports, CallTargets,
};
use rewrites::visibility_prefix;
use sanitize::{check_declared_names, rename_colliding_free_funcs, rename_shadowing_locals};
use scaffold::ClassMeta;

/// Which engine's rewrite pass to use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EngineKind {
    Flash,
    GameMaker,
    Twine,
}

/// Detect engine from runtime config system_modules keys.
fn detect_engine(runtime_config: Option<&RuntimeConfig>) -> EngineKind {
    if let Some(cfg) = runtime_config {
        if cfg
            .system_modules
            .keys()
            .any(|k| k.starts_with("SugarCube.") || k.starts_with("Harlowe."))
        {
            return EngineKind::Twine;
        }
        if cfg
            .system_modules
            .keys()
            .any(|k| k.starts_with("GameMaker."))
        {
            return EngineKind::GameMaker;
        }
    }
    EngineKind::Flash
}

/// Build a `LoweringConfig` augmented with engine-specific settings.
///
/// - Twine: sets `output_node_system = ("Harlowe.H", "h")` so that Harlowe output-node
///   SystemCalls are lowered to `h.method()` MethodCalls before optimization.
pub(crate) fn lowering_config_for_engine<'a>(
    config: &'a LoweringConfig,
    engine: EngineKind,
    module: Option<&Module>,
) -> std::borrow::Cow<'a, LoweringConfig> {
    // Build func_names map from the module's name table so the linear emitter
    // can resolve FuncId → function name for builtin prefix checks and
    // intrinsic_calls lookups.  Only when we have the module AND the map
    // isn't already populated.
    let module_func_names: Option<std::collections::HashMap<FuncId, String>> =
        if config.func_names.is_empty() {
            module.map(|m| {
                m.functions
                    .iter()
                    .map(|(fid, _func)| (fid, m.name_table.func_name(fid).to_string()))
                    .collect()
            })
        } else {
            None
        };

    // Build pure_fids set from core_builtin_fids — these map to native operators
    // and have no side effects.
    // Only when we have the module AND the set isn't already populated.
    let module_pure_fids: Option<std::collections::HashSet<FuncId>> = if config.pure_fids.is_empty()
    {
        module.map(|m| m.core_builtin_fids.clone())
    } else {
        None
    };

    let needs_twine = engine == EngineKind::Twine && config.output_node_system.is_none();
    let needs_func_names = module_func_names.is_some() || module_pure_fids.is_some();
    if needs_twine || needs_func_names {
        let mut c = config.clone();
        if let Some(fnames) = module_func_names {
            c.func_names = fnames;
        }
        if let Some(pfids) = module_pure_fids {
            c.pure_fids = pfids;
        }
        if needs_twine {
            c.output_node_system = Some(("Harlowe.H".to_string(), "h".to_string()));
        }
        std::borrow::Cow::Owned(c)
    } else {
        std::borrow::Cow::Borrowed(config)
    }
}

/// Import the external types and classes the module's functions refer to, for flat
/// output. The module's own classes are defined in the same file and need no import.
fn emit_flat_external_imports(
    module: &Module,
    class_names: &HashMap<String, String>,
    runtime_config: Option<&RuntimeConfig>,
    engine: EngineKind,
    out: &mut String,
) -> Result<(), CoreError> {
    if module.external_imports.is_empty() {
        return Ok(());
    }
    let registry = ClassRegistry::from_module(module, class_names, runtime_config)?;
    let global_names: HashSet<String> = module.globals.iter().map(|g| g.name.clone()).collect();
    let func_names: HashMap<FuncId, String> = module
        .functions
        .keys()
        .map(|fid| (fid, module.func_name(fid).to_string()))
        .collect();
    let mut refs = RefSets::default();
    for func in module.functions.values() {
        collect_type_refs_from_function(
            func,
            "",
            "",
            &module.types,
            &registry,
            &module.external_imports,
            &global_names,
            engine,
            None,
            Some(&func_names),
            &mut refs,
        )?;
    }
    let no_exports = BTreeMap::new();
    let module_exports = runtime_config
        .map(|c| &c.module_exports)
        .unwrap_or(&no_exports);
    emit_external_imports(
        &refs.ext_value_refs,
        &refs.ext_type_refs,
        &module.external_imports,
        module_exports,
        ".",
        out,
    )
}

/// Pre-intern runtime type names into the module's type arena.
///
/// `emit_function` only receives `module_types: &PrimaryMap<TypeId, TypeDecl>` (not
/// the full `Module`), so it cannot call `module.intern_type()`. Interning the
/// runtime type name here — before any emit calls — ensures that
/// `find_type_id(module_types, name)` finds them during emission and they can be
/// stored as `Type::Instance(id)` rather than `Type::Struct(name)`.
fn intern_runtime_types(module: &mut Module, runtime_config: Option<&RuntimeConfig>) {
    if let Some(rc) = runtime_config {
        if let Some(rt_type) = &rc.runtime_type {
            module.intern_type(&rt_type.name);
        }
    }
}

/// A `Closure`-kind function is a lifted function body that a `MakeClosure` reference
/// would have to bind to its captures. The backend has no lowering for that reference
/// (`lower_expr` refuses it), so no closure is both referenced and lowered; emitting a
/// module that contains one would silently drop its body.
fn refuse_closure_functions(module: &Module) -> Result<(), CoreError> {
    let closures: Vec<&str> = module
        .functions
        .iter()
        .filter(|(_, f)| f.method_kind == MethodKind::Closure)
        .map(|(fid, _)| module.name_table.func_name(fid))
        .collect();
    if closures.is_empty() {
        return Ok(());
    }
    Err(CoreError::Project(format!(
        "module `{}` contains {} closure function(s) ({}); the backend has no lowering for a closure, so its body would be dropped",
        module.name,
        closures.len(),
        closures.join(", ")
    )))
}

/// Emit a single module into `output_dir`.
///
/// If the module has classes, emits a directory with one file per class plus
/// a barrel `index.ts`. Otherwise emits a flat `.ts` file.
///
/// Returns the module with the names it was emitted under.
pub fn emit_module(
    module: CheckedModule,
    output_dir: &Path,
    lowering_config: &LoweringConfig,
    runtime_config: Option<&RuntimeConfig>,
    debug: &DebugConfig,
) -> Result<Module, CoreError> {
    let mut module = module.into_module();
    if module.classes.is_empty() {
        let out = write_flat(&mut module, lowering_config, runtime_config, debug)?;
        let path = output_dir.join(format!("{}.ts", module.name));
        fs::write(&path, &out).map_err(CoreError::Io)?;
    } else {
        write_dir(
            &mut module,
            output_dir,
            lowering_config,
            runtime_config,
            debug,
        )?;
    }
    Ok(module)
}

/// Emit a module to a string (flat output — for testing or class-free modules).
pub fn emit_module_to_string(
    module: CheckedModule,
    lowering_config: &LoweringConfig,
    runtime_config: Option<&RuntimeConfig>,
    debug: &DebugConfig,
) -> Result<String, CoreError> {
    write_flat(
        &mut module.into_module(),
        lowering_config,
        runtime_config,
        debug,
    )
}

fn write_flat(
    module: &mut Module,
    lowering_config: &LoweringConfig,
    runtime_config: Option<&RuntimeConfig>,
    debug: &DebugConfig,
) -> Result<String, CoreError> {
    if let Some(config) = runtime_config {
        crate::runtime::validate_runtime_config(config)?;
    }
    intern_runtime_types(module, runtime_config);
    let mut out = String::new();
    let class_names = build_class_names(module)?;
    let empty_type_defs = BTreeMap::new();
    let type_defs = runtime_config
        .map(|c| &c.type_definitions)
        .unwrap_or(&empty_type_defs);
    let class_meta = ClassMeta::build(module, type_defs)?;

    refuse_closure_functions(module)?;
    check_declared_names(module)?;
    let engine = detect_engine(runtime_config);
    {
        // Flat output defines every free function in the one file and has no
        // generated `_runtime` module.
        let (_, free_funcs) = group_by_class(module)?;
        let free_func_names: HashSet<String> = free_funcs
            .iter()
            .map(|&fid| sanitize_ident(module.func_name(fid)))
            .collect::<Result<_, _>>()?;
        let generated = generated_runtime_names(module)?;
        check_calls_resolvable(
            module,
            runtime_config,
            &CallTargets {
                free_funcs: &free_func_names,
                generated_runtime: &generated,
            },
        )?;
    }
    let mut stateful_system_aliases = BTreeMap::new();
    emit_runtime_imports(
        module,
        &mut out,
        runtime_config,
        engine,
        &mut stateful_system_aliases,
    )?;
    // If any system modules are stateful, import the runtime type for `_rt` parameter.
    if !stateful_system_aliases.is_empty() {
        if let Some(rt_type) = runtime_config.and_then(|c| c.runtime_type.as_ref()) {
            let _ = writeln!(
                out,
                "import type {{ {} }} from \"./runtime/{}\";",
                rt_type.name, rt_type.path,
            );
            out.push('\n');
        }
    }
    if let Some(preamble) = runtime_config.and_then(|c| c.class_preamble.as_ref()) {
        let _ = writeln!(
            out,
            "import {{ {} }} from \"./runtime/{}\";",
            preamble.names.join(", "),
            preamble.path,
        );
        out.push('\n');
    }
    emit_flat_external_imports(module, &class_names, runtime_config, engine, &mut out)?;
    emit_imports(module, &mut out)?;
    emit_structs(module, &mut out)?;
    emit_enums(module, &mut out)?;
    emit_globals(module, &mut out)?;

    // Single-file mode — globals are in the same scope, no ESM setter rewrite needed.
    let no_mutable_globals = HashSet::new();
    if module.classes.is_empty() {
        emit_functions(
            module,
            &no_mutable_globals,
            lowering_config,
            engine,
            &stateful_system_aliases,
            runtime_config,
            debug,
            &mut out,
        )?;
    } else {
        // Single-file mode: no circular imports (all classes in one scope).
        let (class_groups, free_funcs) = group_by_class(module)?;
        let no_sys_aliases = BTreeMap::new();
        for group in &class_groups {
            emit_class(
                group,
                module,
                &class_names,
                &class_meta,
                &no_mutable_globals,
                lowering_config,
                engine,
                debug,
                &mut out,
                None,
            )?;
        }
        let call_names = crate::lower::collect_call_names(module);
        // The generated runtime functions are defined in the one file.
        let runtime_fids = collect_runtime_body_fids(module);
        for &fid in free_funcs.iter().chain(&runtime_fids) {
            let func_name = module.name_table.func_name(fid).to_string();
            emit_function(
                &mut module.functions[fid],
                &func_name,
                &module.types,
                &no_mutable_globals,
                lowering_config,
                engine,
                &no_sys_aliases,
                &call_names,
                runtime_config,
                debug,
                &mut out,
            )?;
        }
    }

    strip_unused_namespace_imports(&mut out);
    Ok(out)
}

// ---------------------------------------------------------------------------
// ClassRegistry — maps qualified names to filesystem paths for imports
// ---------------------------------------------------------------------------

pub(crate) struct ClassEntry {
    pub(crate) short_name: String,
    /// Path segments from module root, e.g. ["classes", "Scenes", "Swamp", "Swamp"].
    pub(crate) path_segments: Vec<String>,
}

pub(crate) struct ClassRegistry {
    /// Keyed by both qualified name and bare name (fallback).
    pub(crate) classes: HashMap<String, ClassEntry>,
    /// Type names the runtime config makes available to every emitted file
    /// without a per-reference import: the class preamble's names and the
    /// runtime type.
    runtime_provided: HashSet<String>,
}

impl ClassRegistry {
    /// Build the registry from a module.
    ///
    /// `class_names` is the output of [`build_class_names`] — it maps qualified
    /// class names to their (possibly disambiguated) TypeScript identifiers.
    fn from_module(
        module: &Module,
        class_names: &HashMap<String, String>,
        runtime_config: Option<&RuntimeConfig>,
    ) -> Result<Self, CoreError> {
        let mut classes = HashMap::new();
        for class in &module.classes {
            let base_short = sanitize_ident(&class.name)?;
            let qualified = qualified_class_name(class);
            // Use the disambiguated TypeScript identifier as the short_name.
            let ts_name = class_ts_name(class_names, class)?.clone();

            // Path segments use the BASE file-system name (not the TS identifier),
            // since the file on disk is still named after the original short name.
            let mut segments: Vec<String> = class
                .namespace
                .iter()
                .map(|s| sanitize_ident(s))
                .collect::<Result<_, _>>()?;
            segments.push(base_short.clone());

            // Key by qualified name: "classes.Scenes.Areas.Swamp::CorruptedDriderScene"
            classes.insert(
                qualified,
                ClassEntry {
                    short_name: ts_name.clone(),
                    path_segments: segments.clone(),
                },
            );
            // Key by the TypeScript identifier for import-generation lookups.
            // `or_insert` ensures the first class wins when two classes share the
            // same ts_name (shouldn't happen after disambiguation, but safe).
            classes.entry(ts_name.clone()).or_insert(ClassEntry {
                short_name: ts_name.clone(),
                path_segments: segments.clone(),
            });
            // Also key by the sanitized short name so that raw GML names
            // (e.g. "TOTCLeaderboard") resolve to the disambiguated ts_name
            // even when the file-system name has a namespace prefix.
            classes.entry(base_short.clone()).or_insert(ClassEntry {
                short_name: ts_name,
                path_segments: segments,
            });
        }
        let mut runtime_provided = HashSet::new();
        if let Some(cfg) = runtime_config {
            if let Some(preamble) = &cfg.class_preamble {
                runtime_provided.extend(preamble.names.iter().cloned());
            }
            if let Some(rt_type) = &cfg.runtime_type {
                runtime_provided.insert(rt_type.name.clone());
            }
        }
        if let Some(name) = module
            .runtime_type_id
            .and_then(|id| module.types.get(id))
            .and_then(|decl| decl.name())
        {
            runtime_provided.insert(name.to_string());
        }
        Ok(Self {
            classes,
            runtime_provided,
        })
    }

    /// Whether `short_name` is a type the runtime config provides to every
    /// emitted file (see [`ClassRegistry::runtime_provided`]).
    pub(crate) fn is_runtime_provided(&self, short_name: &str) -> bool {
        self.runtime_provided.contains(short_name)
    }

    pub(crate) fn lookup(&self, name: &str) -> Option<&ClassEntry> {
        self.classes
            .get(name)
            .or_else(|| {
                // Try extracting the short name after `::`
                let short = name.rsplit("::").next()?;
                self.classes.get(short)
            })
            .or_else(|| {
                // Try sanitized form — raw GML names like "6parent" need the
                // underscore prefix added by sanitize_ident → "_6parent".
                // An empty name sanitizes to nothing and names no class.
                let sanitized = sanitize_ident(name).ok()?;
                if sanitized != name {
                    self.classes.get(&sanitized)
                } else {
                    None
                }
            })
    }
}

/// Build a map from qualified class names to TypeScript class identifiers.
///
/// When two classes share the same sanitized short name (e.g., two classes both
/// named `GooArmor` in different AS3 namespaces), both are disambiguated by
/// prepending the last namespace segment: `Armors_GooArmor` and `NPCs_GooArmor`.
/// Unique class names are kept as-is.
pub(crate) fn build_class_names(module: &Module) -> Result<HashMap<String, String>, CoreError> {
    // Count occurrences of each sanitized short name.
    let mut counts: HashMap<String, usize> = HashMap::new();
    for class in &module.classes {
        *counts.entry(sanitize_ident(&class.name)?).or_insert(0) += 1;
    }
    module
        .classes
        .iter()
        .map(|c| {
            let short = sanitize_ident(&c.name)?;
            let ts_name = if counts.get(&short).copied().unwrap_or(0) > 1 {
                // Disambiguate: prepend the last namespace segment.
                let ns_last = match c.namespace.last() {
                    Some(s) => sanitize_ident(s)?,
                    None => String::new(),
                };
                format!("{ns_last}_{short}")
            } else {
                short
            };
            Ok((qualified_class_name(c), ts_name))
        })
        .collect()
}

/// The TypeScript identifier of a module class. `build_class_names` covers every
/// class in the module, so a missing entry means `class_names` was built from a
/// different module.
pub(crate) fn class_ts_name<'a>(
    class_names: &'a HashMap<String, String>,
    class: &ClassDef,
) -> Result<&'a String, CoreError> {
    class_names
        .get(&qualified_class_name(class))
        .ok_or_else(|| {
            CoreError::Project(format!(
                "class '{}' has no TypeScript name",
                qualified_class_name(class)
            ))
        })
}

pub(crate) fn qualified_class_name(class: &ClassDef) -> String {
    if class.namespace.is_empty() {
        class.name.clone()
    } else {
        format!("{}::{}", class.namespace.join("."), class.name)
    }
}

/// Bundled output sets for collecting class/type references.
#[derive(Default)]
pub(crate) struct RefSets {
    /// Intra-module value refs (class constructor needed at runtime).
    pub(crate) value_refs: BTreeSet<String>,
    /// Intra-module type-only refs (erased at runtime).
    pub(crate) type_refs: BTreeSet<String>,
    /// Intra-module value refs from TypeCheck/NullableCoerce only (may be late-bound).
    pub(crate) typecheck_value_refs: BTreeSet<String>,
    /// External value refs (e.g. Flash stdlib runtime classes).
    pub(crate) ext_value_refs: BTreeSet<String>,
    /// External type-only refs.
    pub(crate) ext_type_refs: BTreeSet<String>,
    /// Module-level globals referenced via scope lookups.
    pub(crate) globals_used: BTreeSet<String>,
}

// ---------------------------------------------------------------------------
// Structs → interfaces
// ---------------------------------------------------------------------------

fn emit_structs(module: &Module, out: &mut String) -> Result<(), CoreError> {
    // Pure structs are TypeDecl::Object entries whose TypeId does NOT appear as any
    // ClassDef's type_id.  Class TypeDecls are emitted as `class` declarations elsewhere.
    use reincarnate_core::ir::ty::TypeId;
    let class_type_ids: HashSet<TypeId> = module.classes.iter().map(|c| c.type_id).collect();
    for (id, td) in module.types.iter() {
        if class_type_ids.contains(&id) {
            continue;
        }
        if let TypeDecl::Object {
            name: Some(name),
            visibility,
            fields,
            ..
        } = td
        {
            if fields.is_empty() {
                continue;
            }
            emit_struct_fields(name, *visibility, fields, &module.types, out)?;
        }
    }
    Ok(())
}

fn emit_struct_fields(
    name: &str,
    visibility: Visibility,
    fields: &[FieldDef],
    module_types: &PrimaryMap<TypeId, TypeDecl>,
    out: &mut String,
) -> Result<(), CoreError> {
    let vis = visibility_prefix(visibility);
    let _ = writeln!(out, "{vis}interface {} {{", sanitize_ident(name)?);
    for field in fields {
        let _ = writeln!(
            out,
            "  {}: {};",
            sanitize_ident(&field.name)?,
            ts_type_with_module(&field.ty, module_types)?
        );
    }
    let _ = writeln!(out, "}}\n");
    Ok(())
}

// ---------------------------------------------------------------------------
// Enums → discriminated union types
// ---------------------------------------------------------------------------

fn emit_enums(module: &Module, out: &mut String) -> Result<(), CoreError> {
    for def in &module.enums {
        let vis = visibility_prefix(def.visibility);
        let variants: Vec<String> = def
            .variants
            .iter()
            .map(|v| {
                if v.fields.is_empty() {
                    Ok(format!("{{ tag: \"{}\" }}", escape_js_string(&v.name)))
                } else {
                    let fields: Vec<String> = v
                        .fields
                        .iter()
                        .enumerate()
                        .map(|(i, t)| {
                            Ok(format!(
                                "field{i}: {}",
                                ts_type_with_module(t, &module.types)?
                            ))
                        })
                        .collect::<Result<_, CoreError>>()?;
                    Ok(format!(
                        "{{ tag: \"{}\", {} }}",
                        escape_js_string(&v.name),
                        fields.join(", ")
                    ))
                }
            })
            .collect::<Result<_, CoreError>>()?;
        let _ = writeln!(
            out,
            "{vis}type {} = {};",
            sanitize_ident(&def.name)?,
            variants.join(" | ")
        );
        out.push('\n');
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Globals
// ---------------------------------------------------------------------------

fn emit_globals(module: &Module, out: &mut String) -> Result<(), CoreError> {
    for global in &module.globals {
        let vis = visibility_prefix(global.visibility);
        // const without initializer is invalid JS — demote to let.
        let kw = if global.mutable || global.init.is_none() {
            "let"
        } else {
            "const"
        };
        let ident = sanitize_ident(&global.name)?;
        let ts = ts_type_with_module(&global.ty, &module.types)?;
        if let Some(val) = &global.init {
            let _ = writeln!(
                out,
                "{vis}{kw} {ident}: {ts} = {};",
                crate::ast_printer::emit_constant(val)
            );
        } else {
            let _ = writeln!(out, "{vis}{kw} {ident}: {ts};");
        }
    }
    if !module.globals.is_empty() {
        out.push('\n');
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Module directory emission
// ---------------------------------------------------------------------------

/// Emit `_globals.ts` — module-level global variable declarations.
/// Returns `true` if the file was written (so the caller can add a barrel export).
fn emit_globals_file(
    module: &Module,
    module_dir: &Path,
    registry: &ClassRegistry,
    runtime_config: Option<&RuntimeConfig>,
) -> Result<bool, CoreError> {
    if module.globals.is_empty() {
        return Ok(false);
    }
    let mut out = String::new();

    // Collect type imports for Struct-typed globals.
    let mut type_imports: BTreeSet<String> = BTreeSet::new();
    // All struct/enum names used in globals (includes runtime types not in registry).
    let mut all_struct_names: BTreeSet<String> = BTreeSet::new();
    for global in &module.globals {
        collect_global_type_imports(&global.ty, &module.types, registry, &mut type_imports);
        collect_all_struct_names(&global.ty, &module.types, &mut all_struct_names);
    }
    let mut any_import = false;
    // Import runtime/preamble types (e.g. GMLObject) that are used as global types
    // but are not emitted classes. _globals.ts is one level below the output root.
    if let Some(preamble) = runtime_config.and_then(|c| c.class_preamble.as_ref()) {
        let preamble_needed: Vec<&str> = preamble
            .names
            .iter()
            .filter(|n| all_struct_names.contains(n.as_str()))
            .map(|n| n.as_str())
            .collect();
        if !preamble_needed.is_empty() {
            let _ = writeln!(
                out,
                "import {{ {} }} from \"../runtime/{}\";",
                preamble_needed.join(", "),
                preamble.path,
            );
            any_import = true;
        }
    }
    for short_name in &type_imports {
        let entry = registry_entry(registry, "_globals", short_name)?;
        let rel = format!("./{}", entry.path_segments.join("/"));
        let _ = writeln!(out, "import type {{ {short_name} }} from \"{rel}\";");
        any_import = true;
    }
    if any_import {
        out.push('\n');
    }

    for global in &module.globals {
        // const without initializer is invalid JS — demote to let.
        let kw = if global.mutable || global.init.is_none() {
            "let"
        } else {
            "const"
        };
        let ident = sanitize_ident(&global.name)?;
        let ts = ts_type_with_module(&global.ty, &module.types)?;
        if let Some(val) = &global.init {
            let _ = writeln!(
                out,
                "export {kw} {ident}: {ts} = {};",
                crate::ast_printer::emit_constant(val)
            );
        } else {
            let _ = writeln!(out, "export {kw} {ident}: {ts};");
        }
        // ESM setter for mutable globals — imports are read-only bindings.
        if global.mutable {
            let _ = writeln!(
                out,
                "export function $set_{ident}(v: {ts}) {{ {ident} = v; }}"
            );
        }
    }
    let path = module_dir.join("_globals.ts");
    fs::write(&path, &out).map_err(CoreError::Io)?;

    Ok(true)
}

/// Pre-collect all classes' direct value imports for cycle detection, then
/// compute the transitive closure.
fn collect_transitive_imports(
    class_groups: &[ClassGroup],
    module: &Module,
    registry: &ClassRegistry,
    class_names: &HashMap<String, String>,
    global_names: &HashSet<String>,
    engine: EngineKind,
) -> Result<HashMap<String, HashSet<String>>, CoreError> {
    let mut direct_value_imports: HashMap<String, BTreeSet<String>> = HashMap::new();
    for group in class_groups {
        let ts_name = class_ts_name(class_names, &group.class_def)?.clone();
        let refs = collect_class_references(
            group,
            module,
            registry,
            &module.external_imports,
            global_names,
            engine,
            &ts_name,
        )?;
        direct_value_imports.insert(ts_name, refs.value_refs);
    }
    Ok(compute_transitive_value_imports(&direct_value_imports))
}

/// Emit a single class file (and optional companion `_traits.ts` file).
/// Returns the barrel export paths added by this class.
#[allow(clippy::too_many_arguments)]
fn emit_class_file(
    group: &ClassGroup,
    module: &mut Module,
    module_dir: &Path,
    class_names: &HashMap<String, String>,
    class_meta: &ClassMeta,
    registry: &ClassRegistry,
    global_names: &HashSet<String>,
    mutable_global_names: &HashSet<String>,
    free_func_names: &HashSet<String>,
    module_exports: &BTreeMap<String, Vec<String>>,
    transitive_value_imports: &HashMap<String, HashSet<String>>,
    generated_runtime_names: &BTreeSet<String>,
    lowering_config: &LoweringConfig,
    runtime_config: Option<&RuntimeConfig>,
    engine: EngineKind,
    debug: &DebugConfig,
    barrel_exports: &mut Vec<String>,
    seen_paths: &mut HashMap<String, usize>,
) -> Result<(), CoreError> {
    let class_def = &group.class_def;
    let short_name = sanitize_ident(&class_def.name)?;

    // Path segments for this class: namespace segments + class name.
    let mut segments: Vec<String> = class_def
        .namespace
        .iter()
        .map(|s| sanitize_ident(s))
        .collect::<Result<_, _>>()?;
    segments.push(short_name.clone());

    // Detect file-path collisions: two classes in the same namespace with the
    // same sanitized name (e.g., a game OBJT chunk with duplicate object names).
    // When a collision is detected, append a numeric suffix (_2, _3, …) to the
    // last segment so each class gets a unique file and unique export identifier.
    let base_export_path = segments.join("/");
    let collision_n = {
        let count = seen_paths.entry(base_export_path).or_insert(0);
        *count += 1;
        *count
    };
    let ts_name_override: Option<String>;
    if collision_n > 1 {
        // Derive the ts_name from class_names (same qualified key, first one wins).
        let base_ts = class_ts_name(class_names, class_def)?;
        let unique_suffix = format!("{base_ts}_{collision_n}");
        if let Some(last) = segments.last_mut() {
            *last = format!("{last}_{collision_n}");
        }
        ts_name_override = Some(unique_suffix);
    } else {
        ts_name_override = None;
    }

    // Depth = number of namespace segments (directories below module_dir).
    let depth = class_def.namespace.len();

    // Create nested directory.
    let mut file_dir = module_dir.to_path_buf();
    for seg in &class_def.namespace {
        file_dir = file_dir.join(sanitize_ident(seg)?);
    }
    fs::create_dir_all(&file_dir).map_err(CoreError::Io)?;

    let mut out = String::new();
    let class_funcs = || group.methods.iter().map(|&fid| &module.functions[fid]);
    let systems = collect_runtime_system_names(class_funcs(), engine);
    let mut _class_sys_aliases = BTreeMap::new();
    emit_runtime_imports_for(
        systems,
        &mut out,
        depth,
        runtime_config,
        &mut _class_sys_aliases,
    )?;
    let func_names_class: HashMap<FuncId, String> = module
        .functions
        .keys()
        .map(|fid| (fid, module.func_name(fid).to_string()))
        .collect();
    let calls = collect_call_names_from_funcs(class_funcs(), &func_names_class)?;
    let func_prefix = "../".repeat(depth + 1);
    let func_prefix = func_prefix.trim_end_matches('/');
    // Game-defined scripts shadow runtime functions with the same name.
    // Only pass runtime calls (names not defined in _init.ts) to the prefix emitter.
    let runtime_calls: BTreeSet<String> = calls
        .iter()
        .filter(|n| !free_func_names.contains(n.as_str()))
        .cloned()
        .collect();

    // Calls to IR-bodied runtime functions import from `_runtime`.
    let generated_calls: BTreeSet<String> = runtime_calls
        .iter()
        .filter(|n| generated_runtime_names.contains(n.as_str()))
        .cloned()
        .collect();
    if !generated_calls.is_empty() {
        // _runtime.ts lives at module_dir; traverse `depth` parent dirs to reach it.
        // depth=0 → "./_runtime", depth=1 → "../_runtime", etc.
        let runtime_prefix = if depth == 0 {
            ".".to_string()
        } else {
            "../".repeat(depth).trim_end_matches('/').to_string()
        };
        let names: Vec<&str> = {
            let mut v: Vec<&str> = generated_calls.iter().map(|s| s.as_str()).collect();
            v.sort();
            v
        };
        let _ = writeln!(
            out,
            "import {{ {} }} from \"{runtime_prefix}/_runtime\";",
            names.join(", ")
        );
        out.push('\n');
    }

    // Calls to handwritten runtime functions still use function_modules routing.
    let handwritten_calls: BTreeSet<String> = runtime_calls
        .iter()
        .filter(|n| !generated_runtime_names.contains(n.as_str()))
        .cloned()
        .collect();
    emit_function_imports_with_prefix(
        &handwritten_calls,
        &mut out,
        func_prefix,
        runtime_config,
        module,
    );
    emit_free_function_imports(&calls, free_func_names, depth, &mut out)?;
    if let Some(preamble) = runtime_config.and_then(|c| c.class_preamble.as_ref()) {
        let prefix = "../".repeat(depth + 1);
        let prefix = prefix.trim_end_matches('/');
        let _ = writeln!(
            out,
            "import {{ {} }} from \"{prefix}/runtime/{}\";",
            preamble.names.join(", "),
            preamble.path,
        );
        out.push('\n');
    }
    // Compute the disambiguated TypeScript identifier for self (used by
    // emit_intra_imports to avoid false self-import matches when two classes
    // share the same raw GML name).
    let self_ts_name_owned;
    let self_ts_name = if let Some(ov) = ts_name_override.as_deref() {
        ov
    } else {
        self_ts_name_owned = class_ts_name(class_names, &group.class_def)?.clone();
        &self_ts_name_owned
    };
    emit_intra_imports(
        group,
        module,
        &segments,
        registry,
        global_names,
        mutable_global_names,
        module_exports,
        transitive_value_imports,
        depth,
        engine,
        self_ts_name,
        &mut out,
    )?;

    emit_class(
        group,
        module,
        class_names,
        class_meta,
        mutable_global_names,
        lowering_config,
        engine,
        debug,
        &mut out,
        ts_name_override.as_deref(),
    )?;

    strip_unused_namespace_imports(&mut out);
    // File name: use the last segment of `segments` (may have a collision suffix).
    // `segments` always ends with the class's own file-name segment.
    let file_name = segments
        .last()
        .ok_or_else(|| CoreError::Project(format!("class '{short_name}' has no path segments")))?;
    let path = file_dir.join(format!("{file_name}.ts"));
    fs::write(&path, &out).map_err(CoreError::Io)?;

    // Barrel export path: relative from module_dir.
    let export_path = segments.join("/");
    barrel_exports.push(export_path);
    Ok(())
}

/// The sanitized names (canonical names and aliases) of the runtime functions
/// that have IR bodies, which dir output emits into `_runtime.ts`.
fn generated_runtime_names(module: &Module) -> Result<BTreeSet<String>, CoreError> {
    module
        .runtime_registry
        .iter()
        .filter(|(_name, &fid)| module.functions[fid].inline_hint.has_body())
        .map(|(name, _fid)| sanitize_ident(name))
        .collect()
}

/// Collect the FuncIds of runtime functions that have non-stub IR bodies.
///
/// A stub is registered with a single entry block containing no instructions
/// and a `Return(None)` terminator. After `register_runtime_bodies` runs,
/// functions like `floor`, `dsin`, `point_distance`, etc. have `InlineHint::Always`
/// set and non-empty instruction maps. We use `InlineHint::Always` as the
/// canonical indicator that a body was attached.
fn collect_runtime_body_fids(module: &Module) -> Vec<FuncId> {
    // Deduplicate: aliased functions share a FuncId, so values() may yield
    // the same FuncId more than once.
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for &fid in module.runtime_registry.values() {
        if module.functions[fid].inline_hint.has_body() && seen.insert(fid) {
            out.push(fid);
        }
    }
    // Sort by name for stable output.
    out.sort_by_key(|&fid| module.func_name(fid));
    out
}

/// Emit `_runtime.ts` — IR-bodied runtime function definitions generated from IR.
///
/// These are pure math/string/color functions that have IR bodies attached by
/// `register_runtime_bodies`. They do NOT take `_rt` as a parameter.
/// Returns `true` if the file was written (so the caller can add a barrel export).
#[allow(clippy::too_many_arguments)]
fn emit_runtime_functions_file(
    module: &mut Module,
    module_dir: &Path,
    runtime_fids: &[FuncId],
    generated_runtime_names: &BTreeSet<String>,
    lowering_config: &LoweringConfig,
    runtime_config: Option<&RuntimeConfig>,
    engine: EngineKind,
    debug: &DebugConfig,
) -> Result<bool, CoreError> {
    if runtime_fids.is_empty() {
        return Ok(false);
    }
    let mut out = String::new();

    // Collect all function names called by the runtime body functions.
    let func_names_rt: HashMap<FuncId, String> = module
        .functions
        .keys()
        .map(|fid| (fid, module.func_name(fid).to_string()))
        .collect();
    let rt_fn_iter = || runtime_fids.iter().map(|&fid| &module.functions[fid]);
    let calls = collect_call_names_from_funcs(rt_fn_iter(), &func_names_rt)?;

    // Functions in `_runtime.ts` that call other functions also in `_runtime.ts`
    // don't need imports — they're in the same file. Only functions calling
    // handwritten runtime modules need imports.
    let external_calls: BTreeSet<String> = calls
        .iter()
        .filter(|n| !generated_runtime_names.contains(n.as_str()))
        .cloned()
        .collect();

    // Import any handwritten runtime functions called from within this file.
    emit_function_imports_with_prefix(&external_calls, &mut out, "..", runtime_config, module);

    let effective_lowering = lowering_config_for_engine(lowering_config, engine, Some(module));
    let effective_lowering_ref: &LoweringConfig = &effective_lowering;

    let no_sys_aliases = BTreeMap::new();
    let call_names = crate::lower::collect_call_names(module);
    for &fid in runtime_fids {
        let func_name = module.name_table.func_name(fid).to_string();
        emit_function(
            &mut module.functions[fid],
            &func_name,
            &module.types,
            &HashSet::new(),
            effective_lowering_ref,
            engine,
            &no_sys_aliases,
            &call_names,
            runtime_config,
            debug,
            &mut out,
        )?;
    }

    strip_unused_namespace_imports(&mut out);
    let path = module_dir.join("_runtime.ts");
    fs::write(&path, &out).map_err(CoreError::Io)?;
    Ok(true)
}

/// Emit `_init.ts` — free (non-class) function definitions.
/// Returns `true` if the file was written (so the caller can add a barrel export).
#[allow(clippy::too_many_arguments)]
fn emit_free_functions_file(
    module: &mut Module,
    module_dir: &Path,
    free_funcs: &[FuncId],
    free_func_names: &HashSet<String>,
    registry: &ClassRegistry,
    global_names: &HashSet<String>,
    mutable_global_names: &HashSet<String>,
    module_exports: &BTreeMap<String, Vec<String>>,
    generated_runtime_names: &BTreeSet<String>,
    lowering_config: &LoweringConfig,
    runtime_config: Option<&RuntimeConfig>,
    engine: EngineKind,
    debug: &DebugConfig,
) -> Result<bool, CoreError> {
    if free_funcs.is_empty() {
        return Ok(false);
    }
    let mut out = String::new();
    let free_fn_iter = || free_funcs.iter().map(|&fid| &module.functions[fid]);
    let systems = collect_runtime_system_names(free_fn_iter(), engine);
    let mut _free_sys_aliases = BTreeMap::new();
    emit_runtime_imports_for(systems, &mut out, 0, runtime_config, &mut _free_sys_aliases)?;
    let func_names_free: HashMap<FuncId, String> = module
        .functions
        .keys()
        .map(|fid| (fid, module.func_name(fid).to_string()))
        .collect();
    let calls = collect_call_names_from_funcs(free_fn_iter(), &func_names_free)?;
    // Game-defined free functions shadow runtime functions with the same name.
    // Only pass runtime calls (names not defined in this file) to the prefix emitter.
    let free_runtime_calls: BTreeSet<String> = calls
        .iter()
        .filter(|n| !free_func_names.contains(n.as_str()))
        .cloned()
        .collect();

    // Calls to IR-bodied runtime functions import from `_runtime`.
    let generated_calls: BTreeSet<String> = free_runtime_calls
        .iter()
        .filter(|n| generated_runtime_names.contains(n.as_str()))
        .cloned()
        .collect();
    if !generated_calls.is_empty() {
        let names: Vec<&str> = {
            let mut v: Vec<&str> = generated_calls.iter().map(|s| s.as_str()).collect();
            v.sort();
            v
        };
        let _ = writeln!(
            out,
            "import {{ {} }} from \"./_runtime\";",
            names.join(", ")
        );
        out.push('\n');
    }

    // Calls to handwritten runtime functions still use function_modules routing.
    let handwritten_calls: BTreeSet<String> = free_runtime_calls
        .iter()
        .filter(|n| !generated_runtime_names.contains(n.as_str()))
        .cloned()
        .collect();
    emit_function_imports_with_prefix(&handwritten_calls, &mut out, "..", runtime_config, module);
    // All game functions have _rt as param 0; import the runtime type whenever
    // a runtime type is present in the module.
    if module.runtime_type_id.is_some() {
        if let Some(preamble_cfg) = runtime_config.and_then(|c| c.class_preamble.as_ref()) {
            let _ = writeln!(
                out,
                "import type {{ GameRuntime }} from \"../runtime/{}\";",
                preamble_cfg.path
            );
        }
    }
    if let Some(preamble) = runtime_config.and_then(|c| c.class_preamble.as_ref()) {
        let prefix = "../";
        let prefix = prefix.trim_end_matches('/');
        let _ = writeln!(
            out,
            "import {{ {} }} from \"{prefix}/runtime/{}\";",
            preamble.names.join(", "),
            preamble.path,
        );
        out.push('\n');
    }

    // Scan free functions for external class references.
    let free_fid_names: HashMap<FuncId, String> = module
        .functions
        .keys()
        .map(|fid| (fid, module.func_name(fid).to_string()))
        .collect();
    let mut refs = RefSets::default();
    for &fid in free_funcs {
        let func = &module.functions[fid];
        collect_type_refs_from_function(
            func,
            "",
            "",
            &module.types,
            registry,
            &module.external_imports,
            global_names,
            engine,
            None,
            Some(&free_fid_names),
            &mut refs,
        )?;
    }
    emit_external_imports(
        &refs.ext_value_refs,
        &refs.ext_type_refs,
        &module.external_imports,
        module_exports,
        "..",
        &mut out,
    )?;

    // Intra-module class imports for free functions.
    let init_segments = vec!["_init".to_string()];
    for short_name in &refs.value_refs {
        let entry = registry_entry(registry, "_init", short_name)?;
        let rel = relative_import_path(&init_segments, &entry.path_segments);
        let _ = writeln!(out, "import {{ {short_name} }} from \"{rel}\";");
    }
    for short_name in &refs.type_refs {
        if refs.value_refs.contains(short_name) {
            continue;
        }
        let entry = registry_entry(registry, "_init", short_name)?;
        let rel = relative_import_path(&init_segments, &entry.path_segments);
        let _ = writeln!(out, "import type {{ {short_name} }} from \"{rel}\";");
    }

    // Globals imports for free functions.
    if !refs.globals_used.is_empty() {
        let mut import_names: Vec<String> = Vec::new();
        for name in &refs.globals_used {
            import_names.push(sanitize_ident(name)?);
            if mutable_global_names.contains(name.as_str()) {
                import_names.push(format!("$set_{}", sanitize_ident(name)?));
            }
        }
        let _ = writeln!(
            out,
            "import {{ {} }} from \"./_globals\";",
            import_names.join(", ")
        );
    }

    emit_imports(module, &mut out)?;

    // Pre-build effective lowering config with intrinsic_calls populated from
    // the module so that Op::Call with intrinsic functions is lowered to
    // Expr::SystemCall by the linear emitter (same as emit_class_functions does).
    let effective_lowering = lowering_config_for_engine(lowering_config, engine, Some(module));
    let effective_lowering_ref: &LoweringConfig = &effective_lowering;
    let call_names = crate::lower::collect_call_names(module);
    let no_sys_aliases = BTreeMap::new();
    for &fid in free_funcs {
        let func_name = module.name_table.func_name(fid).to_string();
        emit_function(
            &mut module.functions[fid],
            &func_name,
            &module.types,
            mutable_global_names,
            effective_lowering_ref,
            engine,
            &no_sys_aliases,
            &call_names,
            runtime_config,
            debug,
            &mut out,
        )?;
    }
    strip_unused_namespace_imports(&mut out);
    let path = module_dir.join("_init.ts");
    fs::write(&path, &out).map_err(CoreError::Io)?;
    Ok(true)
}

/// Write the barrel `index.ts` that re-exports all emitted files.
fn write_barrel_file(module_dir: &Path, barrel_exports: &[String]) -> Result<(), CoreError> {
    let mut barrel = String::new();
    for export_path in barrel_exports {
        let _ = writeln!(barrel, "export * from \"./{export_path}\";");
    }
    fs::write(module_dir.join("index.ts"), &barrel).map_err(CoreError::Io)?;
    Ok(())
}

/// Emit a module as a directory with one `.ts` file per class in nested dirs.
fn write_dir(
    module: &mut Module,
    output_dir: &Path,
    lowering_config: &LoweringConfig,
    runtime_config: Option<&RuntimeConfig>,
    debug: &DebugConfig,
) -> Result<(), CoreError> {
    if let Some(config) = runtime_config {
        crate::runtime::validate_runtime_config(config)?;
    }
    intern_runtime_types(module, runtime_config);
    let module_dir = output_dir.join(&module.name);
    fs::create_dir_all(&module_dir).map_err(CoreError::Io)?;

    let (class_groups, free_funcs) = group_by_class(module)?;
    let class_names = build_class_names(module)?;
    let registry = ClassRegistry::from_module(module, &class_names, runtime_config)?;
    let empty_type_defs = BTreeMap::new();
    let type_defs = runtime_config
        .map(|c| &c.type_definitions)
        .unwrap_or(&empty_type_defs);
    let empty_mod_exports = BTreeMap::new();
    let module_exports = runtime_config
        .map(|c| &c.module_exports)
        .unwrap_or(&empty_mod_exports);
    let class_meta = ClassMeta::build(module, type_defs)?;
    let global_names: HashSet<String> = module.globals.iter().map(|g| g.name.clone()).collect();
    let mutable_global_names: HashSet<String> = module
        .globals
        .iter()
        .filter(|g| g.mutable)
        .map(|g| g.name.clone())
        .collect();
    let mut known_classes: HashSet<String> = class_names.values().cloned().collect();
    if let Some(rc) = runtime_config {
        known_classes.extend(rc.type_definitions.keys().cloned());
    }
    let engine = detect_engine(runtime_config);

    // Rename colliding free functions before emission.
    rename_colliding_free_funcs(module, &free_funcs, &known_classes)?;

    // Rename local variables that shadow imported function names (e.g. `int`).
    let func_names_global: HashMap<FuncId, String> = module
        .runtime_registry
        .iter()
        .map(|(name, &fid)| (fid, name.clone()))
        .collect();
    let imported_names =
        collect_call_names_from_funcs(module.functions.values(), &func_names_global)?;
    rename_shadowing_locals(module, &imported_names);
    refuse_closure_functions(module)?;
    check_declared_names(module)?;

    // Rebuild free_func_names after potential renames.
    let free_func_names: HashSet<String> = free_funcs
        .iter()
        .map(|&fid| sanitize_ident(module.func_name(fid)))
        .collect::<Result<_, _>>()?;

    // Collect generated runtime function names before emitting anything so that
    // all emit steps can route imports to `_runtime` vs. handwritten modules.
    let runtime_fids = collect_runtime_body_fids(module);
    // Include ALL registry keys (canonical names + aliases) that resolve to an
    // IR-body FuncId, so the routing covers every name a call site might emit.
    let generated_runtime_names = generated_runtime_names(module)?;
    check_calls_resolvable(
        module,
        runtime_config,
        &CallTargets {
            free_funcs: &free_func_names,
            generated_runtime: &generated_runtime_names,
        },
    )?;

    let mut barrel_exports: Vec<String> = Vec::new();

    // Globals → _globals.ts
    if emit_globals_file(module, &module_dir, &registry, runtime_config)? {
        barrel_exports.push("_globals".to_string());
    }

    // Pre-collect transitive value imports for cycle detection.
    let transitive_value_imports = collect_transitive_imports(
        &class_groups,
        module,
        &registry,
        &class_names,
        &global_names,
        engine,
    )?;

    // Emit one .ts file per class.
    let mut seen_paths: HashMap<String, usize> = HashMap::new();
    for group in &class_groups {
        emit_class_file(
            group,
            module,
            &module_dir,
            &class_names,
            &class_meta,
            &registry,
            &global_names,
            &mutable_global_names,
            &free_func_names,
            module_exports,
            &transitive_value_imports,
            &generated_runtime_names,
            lowering_config,
            runtime_config,
            engine,
            debug,
            &mut barrel_exports,
            &mut seen_paths,
        )?;
    }

    // Free functions → _init.ts
    if emit_free_functions_file(
        module,
        &module_dir,
        &free_funcs,
        &free_func_names,
        &registry,
        &global_names,
        &mutable_global_names,
        module_exports,
        &generated_runtime_names,
        lowering_config,
        runtime_config,
        engine,
        debug,
    )? {
        barrel_exports.push("_init".to_string());
    }

    // Generated runtime functions → _runtime.ts
    // _runtime.ts is internal: not added to the barrel because its exports are
    // lower-level runtime helpers, not game API. Each file that needs them
    // imports directly from "./_runtime".
    emit_runtime_functions_file(
        module,
        &module_dir,
        &runtime_fids,
        &generated_runtime_names,
        lowering_config,
        runtime_config,
        engine,
        debug,
    )?;

    // Barrel file: index.ts
    write_barrel_file(&module_dir, &barrel_exports)?;

    Ok(())
}
