// ---------------------------------------------------------------------------
// Class grouping, class emission, and function emission
// ---------------------------------------------------------------------------

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt::Write;

use reincarnate_core::error::CoreError;
use reincarnate_core::ir::{
    structurize, ClassDef, Constant, FieldDef, FuncId, Function, MethodKind, Module, Type,
};
use reincarnate_core::pipeline::{DebugConfig, LoweringConfig};
use reincarnate_core::project::RuntimeConfig;

use crate::js_ast::{JsExpr, JsFunction, JsStmt};
use crate::types::{find_type_id, ts_type_with_names_and_module};

use super::rewrites;
use super::scaffold::ClassMeta;
use super::{lowering_config_for_engine, qualified_class_name, sanitize_ident, EngineKind};

pub(crate) struct ClassGroup {
    pub(crate) class_def: ClassDef,
    pub(crate) fields: Vec<FieldDef>,
    pub(crate) methods: Vec<FuncId>,
}

/// Partition module contents into class groups and free functions.
///
/// Classes are returned in topological order (superclass before subclass) so
/// that barrel-file exports work correctly with bundlers like esbuild that
/// flatten modules into a single scope.
pub(super) fn group_by_class(module: &Module) -> Result<(Vec<ClassGroup>, Vec<FuncId>), CoreError> {
    let mut claimed: HashSet<FuncId> = HashSet::new();
    let mut groups = Vec::new();

    for class in &module.classes {
        let fields = module
            .types
            .get(class.type_id)
            .ok_or_else(|| {
                CoreError::Project(format!(
                    "class `{}` refers to a type id that is not in the module's type arena",
                    class.name
                ))
            })?
            .fields()
            .to_vec();
        for &fid in &class.methods {
            if module.functions.get(fid).is_none() {
                return Err(CoreError::Project(format!(
                    "class `{}` lists a method whose function id is not in the module",
                    class.name
                )));
            }
            claimed.insert(fid);
        }
        let methods: Vec<FuncId> = class.methods.clone();
        groups.push(ClassGroup {
            class_def: class.clone(),
            fields,
            methods,
        });
    }

    // Exclude all runtime functions registered via Module::register_runtime —
    // they belong in the handwritten runtime TS files, not the game's emitted
    // free-function file.  Emitting them here would cause name collisions with
    // game-defined scripts of the same name.
    let runtime_ids: HashSet<FuncId> = module.runtime_registry.values().copied().collect();
    let free: Vec<FuncId> = module
        .functions
        .keys()
        .filter(|fid| !claimed.contains(fid) && !runtime_ids.contains(fid))
        .collect();

    Ok((groups, free))
}

// ---------------------------------------------------------------------------
// Functions
// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
pub(super) fn emit_functions(
    module: &mut Module,
    mutable_global_names: &HashSet<String>,
    lowering_config: &LoweringConfig,
    engine: EngineKind,
    stateful_system_aliases: &BTreeMap<String, String>,
    runtime_config: Option<&RuntimeConfig>,
    debug: &DebugConfig,
    out: &mut String,
) -> Result<(), CoreError> {
    let all_ids: Vec<_> = module.functions.keys().collect();
    let closure_fids: Vec<FuncId> = all_ids
        .iter()
        .copied()
        .filter(|&fid| module.functions[fid].method_kind == MethodKind::Closure)
        .collect();
    // Pre-build effective lowering config with GML intrinsic_calls populated from
    // the module so that Op::Call with intrinsic functions is lowered to
    // Expr::SystemCall by the linear emitter. This config is passed to all
    // downstream emit functions so they don't need direct module access.
    let effective_lowering = lowering_config_for_engine(lowering_config, engine, Some(module));
    let effective_lowering_ref: &LoweringConfig = &effective_lowering;
    let call_names = crate::lower::collect_call_names(module);
    let closure_bodies =
        compile_closures(&closure_fids, module, effective_lowering_ref, engine, debug)?;
    for id in all_ids {
        if module.functions[id].method_kind != MethodKind::Closure {
            let func_name = module.name_table.func_name(id).to_string();
            emit_function(
                &mut module.functions[id],
                &func_name,
                &module.types,
                mutable_global_names,
                effective_lowering_ref,
                engine,
                &closure_bodies,
                stateful_system_aliases,
                &call_names,
                runtime_config,
                debug,
                out,
            )?;
        }
    }
    Ok(())
}

#[allow(clippy::too_many_arguments)]
pub(super) fn emit_function(
    func: &mut Function,
    func_name: &str,
    module_types: &reincarnate_core::entity::PrimaryMap<
        reincarnate_core::ir::TypeId,
        reincarnate_core::ir::module::TypeDecl,
    >,
    mutable_global_names: &HashSet<String>,
    lowering_config: &LoweringConfig,
    engine: EngineKind,
    closure_bodies: &HashMap<String, JsFunction>,
    stateful_system_aliases: &BTreeMap<String, String>,
    call_names: &crate::lower::CallNames,
    runtime_config: Option<&RuntimeConfig>,
    debug: &DebugConfig,
    out: &mut String,
) -> Result<(), CoreError> {
    use reincarnate_core::ir::linear;

    if debug.dump_ir && debug.should_dump(func_name) {
        eprintln!("=== IR: {} ===\n{}\n=== end IR ===\n", func_name, func);
    }

    func.hoist_allocs();
    let shape = structurize::structurize(func)?;
    let effective_config = lowering_config_for_engine(lowering_config, engine, None);
    let ast = linear::lower_function_linear(
        func,
        func_name,
        &shape,
        &effective_config,
        debug,
        Some(module_types),
    )?;
    let ctx = crate::lower::LowerCtx {
        self_param_name: None,
        stateful_names: call_names.stateful.clone(),
        rt_via_this: false,
    };
    let js_func = crate::lower::lower_function(&ast, &ctx)?;
    let mut js_func = match engine {
        EngineKind::GameMaker => {
            crate::rewrites::gamemaker::rewrite_gamemaker_function(js_func, None)?
        }
        EngineKind::Flash => crate::rewrites::flash::rewrite_flash_function(js_func, false)
            .map_err(|message| CoreError::UnsupportedLowering {
                function: func_name.to_string(),
                message,
            })?,
        EngineKind::Twine => {
            crate::rewrites::twine::rewrite_twine_function(js_func, closure_bodies)?
        }
    };
    crate::ast_passes::check_no_unrewritten_calls(&js_func, func_name, &call_names.dotted)?;
    rewrites::rewrite_global_assignments(&mut js_func.body, mutable_global_names);
    crate::ast_passes::simplify_boolean_returns(&mut js_func.body);
    crate::ast_passes::hoist_else_after_terminal(&mut js_func.body);
    // Build preamble for Twine stateful system aliases (unrelated to GML _rt.foo pattern).
    let preamble = if !stateful_system_aliases.is_empty() {
        // Twine: alias stateful system modules from `_rt` properties.
        let rt_type_name = runtime_config
            .and_then(|c| c.runtime_type.as_ref())
            .map(|t| t.name.as_str())
            .ok_or_else(|| {
                CoreError::Project(format!(
                    "`{func_name}` uses stateful system modules but the runtime config declares no `runtime_type`"
                ))
            })?;
        // Runtime types are pre-interned by intern_runtime_types() in emit_module_to_string/dir.
        let rt_ty = find_type_id(module_types, rt_type_name)
            .map(Type::Instance)
            .ok_or_else(|| {
                CoreError::Project(format!(
                    "runtime type `{rt_type_name}` is not interned in the module's type arena"
                ))
            })?;
        js_func.params.insert(0, ("_rt".into(), rt_ty));
        js_func.param_defaults.insert(0, None);
        let lines: Vec<String> = stateful_system_aliases
            .iter()
            .map(|(ident, prop)| format!("const {ident} = _rt.{prop};"))
            .collect();
        Some(lines.join("\n  "))
    } else {
        None
    };
    ensure_trailing_unreachable(func, &mut js_func);
    crate::ast_printer::print_function(&js_func, preamble.as_deref(), module_types, out)
}

// ---------------------------------------------------------------------------
// Class emission
// ---------------------------------------------------------------------------

/// The members visible in `qualified`'s parent class. `ClassMeta::build`
/// computes an entry for every class in the module.
fn parent_member_set<'a>(
    class_meta: &'a ClassMeta,
    qualified: &str,
) -> Result<&'a HashSet<String>, CoreError> {
    class_meta
        .parent_method_name_sets
        .get(qualified)
        .ok_or_else(|| {
            CoreError::Project(format!(
                "class '{qualified}' has no computed parent member set"
            ))
        })
}

/// Emit a TypeScript class from a `ClassGroup`.
#[allow(clippy::too_many_arguments)]
pub(super) fn emit_class(
    group: &ClassGroup,
    module: &mut Module,
    class_names: &HashMap<String, String>,
    class_meta: &ClassMeta,
    mutable_global_names: &HashSet<String>,
    late_bound: &HashMap<String, String>,
    lowering_config: &LoweringConfig,
    engine: EngineKind,
    debug: &DebugConfig,
    out: &mut String,
    override_class_name: Option<&str>,
) -> Result<(), CoreError> {
    let qualified = qualified_class_name(&group.class_def);
    // Use the (possibly disambiguated) TypeScript class identifier.
    // `override_class_name` is set when two classes in the same namespace share
    // the same sanitized name — the second one gets a unique suffix assigned by
    // the caller.
    let class_name = match override_class_name {
        Some(name) => name.to_string(),
        None => super::class_ts_name(class_names, &group.class_def)?.clone(),
    };
    let vis = rewrites::visibility_prefix(group.class_def.visibility);

    let extends = match &group.class_def.super_class {
        Some(sc) => {
            let base = sc.rsplit("::").next().unwrap_or(sc);
            // `extends Object` is redundant in JS — all classes extend Object implicitly.
            if base == "Object" {
                String::new()
            } else {
                // Use disambiguated name for the superclass if it's a duplicate.
                let super_ts = match class_names.get(sc.as_str()) {
                    Some(name) => name.clone(),
                    None => sanitize_ident(base)?,
                };
                format!(" extends {super_ts}")
            }
        }
        None => String::new(),
    };

    let abstract_kw = if group.class_def.is_interface {
        "abstract "
    } else {
        ""
    };
    let _ = writeln!(out, "{vis}{abstract_kw}class {class_name}{extends} {{");
    // Hoist parent member set lookup so it's available for field override detection below.
    let parent_method_names_early = parent_member_set(class_meta, &qualified)?;

    // Static fields from ClassDef (class-level Slot/Const + promoted instance Consts).
    for f in &group.class_def.static_fields {
        let ident = sanitize_ident(&f.name)?;
        let ts = ts_type_with_names_and_module(&f.ty, class_names, &module.types)?;
        let ov = if parent_method_names_early.contains(f.name.as_str()) {
            "override "
        } else {
            ""
        };
        // AS3 `const` is not enforced as immutable at runtime — Flash Player
        // allows reassignment of static const fields.  Emitting `readonly`
        // causes TS2540 when game code does reassign them, so we omit it.
        let ro = "";
        if let Some(val) = &f.default {
            let val_str = crate::ast_printer::emit_constant(val);
            let _ = writeln!(out, "  static {ov}{ro}{ident}: {ts} = {val_str};");
        } else {
            let _ = writeln!(out, "  static {ov}{ident}: {ts};");
        }
    }

    // Instance fields from the class's TypeDecl.
    for field in &group.fields {
        let ident = sanitize_ident(&field.name)?;
        let ts = ts_type_with_names_and_module(&field.ty, class_names, &module.types)?;
        // A field that shadows a parent-class field/method needs `override`.
        let ov = if parent_method_names_early.contains(field.name.as_str()) {
            "override "
        } else {
            ""
        };
        if let Some(val) = &field.default {
            let val_str = crate::ast_printer::emit_constant(val);
            let _ = writeln!(out, "  {ov}{ident}: {ts} = {val_str};");
        } else if group.class_def.zero_initialized {
            // AS3 instance fields with no initializer are semantically zero-initialized,
            // but TypeScript's strictPropertyInitialization doesn't know that. Use `!`
            // (definite assignment assertion) to suppress TS2564 for AS3-compiled code.
            let _ = writeln!(out, "  {ov}{ident}!: {ts};");
        } else if engine == EngineKind::GameMaker {
            // GML fields with no initializer are assigned in the create event, not at
            // construction time.
            // - Non-override: `declare x: T` tells TypeScript the field exists at runtime
            //   without requiring an initializer (suppresses TS2564).
            // - Override: `declare override` is illegal (TS1243). Use `override x!: T`
            //   (definite-assignment assertion) instead.
            if ov == "override " {
                let _ = writeln!(out, "  override {ident}!: {ts};");
            } else {
                let _ = writeln!(out, "  declare {ident}: {ts};");
            }
        } else {
            let _ = writeln!(out, "  {ov}{ident}: {ts};");
        }
    }
    // Abstract member declarations for interface classes (getters, setters, methods
    // that have no body in the ABC and are not emitted as real methods).
    for m in &group.class_def.abstract_members {
        emit_abstract_member(m, &module.types, out)?;
    }
    let has_fields = !group.fields.is_empty()
        || !group.class_def.static_fields.is_empty()
        || !group.class_def.abstract_members.is_empty();
    if has_fields && !group.methods.is_empty() {
        out.push('\n');
    }

    // Methods — sorted: constructor first, then instance, static, getters, setters.
    // For interfaces, skip the constructor (AS3 interfaces have no constructor bodies).
    // Closures are separated and compiled for inlining as arrow functions.
    let mut sorted_methods: Vec<FuncId> = group
        .methods
        .iter()
        .copied()
        .filter(|&fid| {
            let mk = module.functions[fid].method_kind;
            if group.class_def.is_interface && mk == MethodKind::Constructor {
                return false;
            }
            mk != MethodKind::Closure
        })
        .collect();
    let closure_fids: Vec<FuncId> = group
        .methods
        .iter()
        .copied()
        .filter(|&fid| module.functions[fid].method_kind == MethodKind::Closure)
        .collect();
    sorted_methods.sort_by_key(|&fid| match module.functions[fid].method_kind {
        MethodKind::Constructor => 0,
        MethodKind::Instance => 1,
        MethodKind::Getter => 2,
        MethodKind::Setter => 3,
        MethodKind::Static | MethodKind::StaticInit => 4,
        MethodKind::Free => 5,
        MethodKind::Closure => 6,
    });

    let parent_method_names = parent_member_set(class_meta, &qualified)?;
    // Const static fields with scalar defaults: their cinit assignments are redundant
    // (the default already appears on the declaration).  Only filter fields that
    // actually have a default — const fields without defaults (e.g. CockTypesEnum.HUMAN)
    // need their cinit assignments to survive.
    let const_instance_fields: HashSet<String> = group
        .class_def
        .static_fields
        .iter()
        .filter(|f| f.is_const && f.default.is_some())
        .map(|f| f.name.clone())
        .collect();

    let suppress_super = extends.is_empty();
    // Pre-build effective lowering config with GML intrinsic_calls so that
    // Op::Call with intrinsic functions is lowered to Expr::SystemCall.
    let effective_lowering_for_class =
        lowering_config_for_engine(lowering_config, engine, Some(module));
    let effective_lowering_class_ref: &LoweringConfig = &effective_lowering_for_class;
    // Collect stateful runtime function names so that lower_call emits method-call syntax.
    let call_names = crate::lower::collect_call_names(module);
    // Compile closure bodies for inlining as arrow functions.
    let closure_bodies = compile_closures(
        &closure_fids,
        module,
        effective_lowering_class_ref,
        engine,
        debug,
    )?;

    for (i, &fid) in sorted_methods.iter().enumerate() {
        if i > 0 {
            out.push('\n');
        }
        let func_name = module.name_table.func_name(fid).to_string();
        emit_class_method(
            &mut module.functions[fid],
            &func_name,
            &module.types,
            parent_method_names,
            suppress_super,
            &const_instance_fields,
            mutable_global_names,
            late_bound,
            &closure_bodies,
            &call_names,
            effective_lowering_class_ref,
            engine,
            debug,
            out,
        )?;
    }

    let _ = writeln!(out, "}}\n");
    Ok(())
}

fn emit_abstract_member(
    m: &reincarnate_core::ir::AbstractMember,
    module_types: &reincarnate_core::entity::PrimaryMap<
        reincarnate_core::ir::TypeId,
        reincarnate_core::ir::module::TypeDecl,
    >,
    out: &mut String,
) -> Result<(), CoreError> {
    use crate::types::ts_type_with_module;
    let ident = sanitize_ident(&m.name)?;
    let ret_ts = ts_type_with_module(&m.return_ty, module_types)?;
    match m.kind {
        MethodKind::Getter => {
            let _ = writeln!(out, "  abstract get {ident}(): {ret_ts};");
        }
        MethodKind::Setter => {
            let param_ts = if let Some(p) = m.params.first() {
                ts_type_with_module(p, module_types)?
            } else {
                return Err(CoreError::Project(format!(
                    "abstract setter `{}` declares no parameter type",
                    m.name
                )));
            };
            // TypeScript disallows return type annotation on set accessors (TS1095).
            let _ = writeln!(out, "  abstract set {ident}(v: {param_ts});");
        }
        MethodKind::Instance => {
            let param_strs: Vec<String> = m
                .params
                .iter()
                .enumerate()
                .map(|(i, p)| {
                    let pts = ts_type_with_module(p, module_types)?;
                    Ok(format!("p{i}: {pts}"))
                })
                .collect::<Result<_, CoreError>>()?;
            let _ = writeln!(
                out,
                "  abstract {ident}({}): {ret_ts};",
                param_strs.join(", ")
            );
        }
        // Abstract members are only Getter, Setter, or Instance — other kinds
        // (Free, Constructor, Static, StaticInit, Closure) don't appear here.
        MethodKind::Free
        | MethodKind::Constructor
        | MethodKind::Static
        | MethodKind::StaticInit
        | MethodKind::Closure => {}
    }
    Ok(())
}

/// Compile closure functions into JS AST form for inlining as arrow functions.
///
/// Closures are lowered through the same pipeline (structurize → linear → JS lower)
/// but WITHOUT any engine rewrite pass — that happens when the closure is inlined
/// into its parent method.
pub(super) fn compile_closures(
    closure_fids: &[FuncId],
    module: &mut Module,
    lowering_config: &LoweringConfig,
    engine: EngineKind,
    debug: &DebugConfig,
) -> Result<HashMap<String, JsFunction>, CoreError> {
    use reincarnate_core::ir::linear;

    let effective_config = lowering_config_for_engine(lowering_config, engine, Some(module));
    let mut result = HashMap::new();
    for &fid in closure_fids {
        let name = module.name_table.func_name(fid).to_string();
        let short = name.rsplit("::").next().unwrap_or(&name).to_string();
        let func = &mut module.functions[fid];
        func.hoist_allocs();
        let shape = structurize::structurize(func)?;
        let ast = linear::lower_function_linear(
            func,
            &name,
            &shape,
            &effective_config,
            debug,
            Some(&module.types),
        )?;

        // Closures: self_param_name = None — the first param is the activation
        // scope, NOT `this`. This prevents the lowering pass from substituting
        // it with JsExpr::This.
        let ctx = crate::lower::LowerCtx {
            self_param_name: None,
            stateful_names: crate::lower::collect_stateful_runtime_names(module),
            rt_via_this: false,
        };
        let js_func = crate::lower::lower_function(&ast, &ctx)?;
        if result.insert(short.clone(), js_func).is_some() {
            return Err(CoreError::Project(format!(
                "two closures share the short name `{short}` (`{name}`); closure bodies are inlined by short name"
            )));
        }
    }
    Ok(result)
}

/// Emit a single method inside a class body.
fn emit_class_method(
    func: &mut Function,
    func_name: &str,
    module_types: &reincarnate_core::entity::PrimaryMap<
        reincarnate_core::ir::TypeId,
        reincarnate_core::ir::module::TypeDecl,
    >,
    parent_method_names: &HashSet<String>,
    suppress_super: bool,
    const_instance_fields: &HashSet<String>,
    mutable_global_names: &HashSet<String>,
    late_bound: &HashMap<String, String>,
    closure_bodies: &HashMap<String, JsFunction>,
    call_names: &crate::lower::CallNames,
    lowering_config: &LoweringConfig,
    engine: EngineKind,
    debug: &DebugConfig,
    out: &mut String,
) -> Result<(), CoreError> {
    #![allow(clippy::too_many_arguments)]
    use reincarnate_core::ir::linear;

    let raw_name = func_name
        .rsplit("::")
        .next()
        .unwrap_or(func_name)
        .to_string();

    let has_self = matches!(
        func.method_kind,
        MethodKind::Constructor
            | MethodKind::Instance
            | MethodKind::Getter
            | MethodKind::Setter
            | MethodKind::Static
            | MethodKind::StaticInit
            | MethodKind::Closure
    );

    if debug.dump_ir && debug.should_dump(func_name) {
        eprintln!("=== IR: {} ===\n{}\n=== end IR ===\n", func_name, func);
    }

    func.hoist_allocs();
    let shape = structurize::structurize(func)?;
    let effective_config = lowering_config_for_engine(lowering_config, engine, None);
    let ast = linear::lower_function_linear(
        func,
        func_name,
        &shape,
        &effective_config,
        debug,
        Some(module_types),
    )?;

    // Determine self_param_name for `this` substitution.
    // GameMaker IR places `_rt` as param 0; the real self parameter follows.
    // Skip past any leading `_rt` param so `this` substitution targets the
    // right value.
    let is_cinit = matches!(func.method_kind, MethodKind::StaticInit);
    let self_param_idx = if ast.params.first().is_some_and(|(n, _)| n == "_rt") {
        1
    } else {
        0
    };
    let self_param_name = if is_cinit || has_self {
        let (name, _) = ast.params.get(self_param_idx).ok_or_else(|| {
            CoreError::Project(format!(
                "`{func_name}` is a {:?} method but declares no self parameter",
                func.method_kind
            ))
        })?;
        Some(name.clone())
    } else {
        None
    };

    let ctx = crate::lower::LowerCtx {
        self_param_name,
        stateful_names: call_names.stateful.clone(),
        // Class methods access the runtime via `this._rt`, not a JS parameter.
        rt_via_this: true,
    };
    let js_func = crate::lower::lower_function(&ast, &ctx)?;
    let mut js_func = match engine {
        EngineKind::GameMaker => {
            crate::rewrites::gamemaker::rewrite_gamemaker_function(js_func, Some(&raw_name))?
        }
        EngineKind::Flash => {
            crate::rewrites::flash::rewrite_flash_function(js_func, !suppress_super).map_err(
                |message| CoreError::UnsupportedLowering {
                    function: func_name.to_string(),
                    message,
                },
            )?
        }
        EngineKind::Twine => {
            crate::rewrites::twine::rewrite_twine_function(js_func, closure_bodies)?
        }
    };
    crate::ast_passes::check_no_unrewritten_calls(&js_func, func_name, &call_names.dotted)?;
    rewrites::rewrite_global_assignments(&mut js_func.body, mutable_global_names);
    rewrites::rewrite_late_bound_types(&mut js_func.body, late_bound, module_types)?;
    // Filter cinit: remove assignments that duplicate static readonly field defaults,
    // and skip emitting entirely if the body is empty after filtering.
    if is_cinit {
        js_func
            .body
            .retain(|stmt| !rewrites::is_redundant_static_assign(stmt, const_instance_fields));
        if js_func.body.is_empty() {
            return Ok(());
        }
    }
    crate::ast_passes::simplify_boolean_returns(&mut js_func.body);
    crate::ast_passes::hoist_else_after_terminal(&mut js_func.body);
    // GML constructors in derived classes (suppress_super = false) need an explicit
    // `super()` call before any `this` access.  TypeScript enforces this as TS17009.
    // The body already contains `super.create()` (from event_inherited), but that is
    // a method call, not the required constructor call — so we prepend `super()` here.
    let preamble: Option<String> = if engine == EngineKind::GameMaker
        && func.method_kind == MethodKind::Constructor
        && !suppress_super
    {
        Some("super();".to_string())
    } else {
        None
    };
    // A method needs `override` if a parent class defines a method with the same name.
    // Constructors and cinit blocks are excluded — TypeScript forbids `override` on them.
    // Static methods ARE eligible for override when the parent class has a same-named static.
    //
    // For getters/setters, also check the bare property name — a parent may expose only a
    // getter (recorded as "timeQ") while the child adds a setter ("set_timeQ").  TypeScript
    // requires `override` on the setter because the getter is inherited, so we must check
    // both the prefixed name and the un-prefixed property name.
    let bare_prop_name = raw_name
        .strip_prefix("get_")
        .or_else(|| raw_name.strip_prefix("set_"))
        .map(str::to_string);
    let is_override = !is_cinit
        && !matches!(func.method_kind, MethodKind::Constructor)
        && (parent_method_names.contains(&raw_name)
            || bare_prop_name
                .as_deref()
                .is_some_and(|p| parent_method_names.contains(p)));
    // Add `throw new Error("unreachable")` when the function has a non-void return type
    // but TypeScript cannot prove all paths return (e.g. exhaustive switch without default).
    // Silences TS2366 without changing observable behaviour.
    ensure_trailing_unreachable(func, &mut js_func);
    // Compute how many leading params to skip in the printed signature.
    // GML IR params are [_rt, self, ...args]; both must be dropped from the signature.
    // When there is a self param (has_self = true), self_param_idx is 1 (_rt is param 0),
    // so skip_count = self_param_idx + 1 = 2 (skip _rt and self).
    // When there is no self param, skip only _rt: skip_count = 1.
    // For non-GML functions that don't have an _rt param, self_param_idx is 0 and
    // has_self controls whether to skip param 0 (the self param itself).
    let skip_count = if has_self {
        self_param_idx + 1
    } else if ast.params.first().is_some_and(|(n, _)| n == "_rt") {
        1
    } else {
        0
    };
    crate::ast_printer::print_class_method(
        &js_func,
        &raw_name,
        skip_count,
        preamble.as_deref(),
        is_override,
        module_types,
        out,
    )
}

/// Append `throw new Error("unreachable")` to a non-void function body if the
/// body does not already have a guaranteed return on all paths.  This silences
/// TS2366 ("Function lacks ending return statement") for exhaustive switch/if
/// trees that TypeScript cannot prove are complete.
///
/// Special case: if the body ends with a Switch whose default body is empty but
/// all case bodies are terminal, inject the throw into the default body instead
/// of after the switch.  This prevents TS7027 ("Unreachable code") when
/// TypeScript can prove the switch is exhaustive from the discriminant type.
fn ensure_trailing_unreachable(func: &Function, js_func: &mut JsFunction) {
    // A void function simply falls off its end; appending a throw there would be wrong.
    if matches!(js_func.return_ty, Type::Void) || matches!(func.sig.return_ty, Type::Void) {
        return;
    }
    if crate::ast_printer::ends_with_terminal(&js_func.body) {
        return;
    }
    let unreachable_throw = JsStmt::Throw(JsExpr::New {
        callee: Box::new(JsExpr::Var("Error".into())),
        args: vec![JsExpr::Literal(Constant::String("unreachable".into()))],
    });
    // If the body ends with a switch where all cases are terminal but there's
    // no default, inject the throw as the default body so TS sees the switch
    // itself as exhaustive and doesn't flag code after it as unreachable.
    if let Some(JsStmt::Switch {
        default_body,
        cases,
        ..
    }) = js_func.body.last_mut()
    {
        let all_cases_terminal = cases
            .iter()
            .all(|(_, body)| body.is_empty() || crate::ast_printer::ends_with_terminal(body));
        if default_body.is_empty() && all_cases_terminal {
            default_body.push(unreachable_throw);
            return;
        }
    }
    js_func.body.push(unreachable_throw);
}
