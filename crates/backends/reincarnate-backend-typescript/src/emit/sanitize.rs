// ---------------------------------------------------------------------------
// Identifier sanitization
// ---------------------------------------------------------------------------

use std::collections::{BTreeSet, HashMap, HashSet};

use reincarnate_core::error::CoreError;
use reincarnate_core::ir::module::TypeDecl;
use reincarnate_core::ir::{FuncId, MethodKind, Module, NameInterner};

/// JS/TS reserved words that cannot be used as identifiers.
///
/// Includes ECMAScript reserved words, strict-mode reserved words, and
/// TypeScript contextual keywords that cause parse errors as identifiers.
const JS_RESERVED: &[&str] = &[
    "arguments",
    "async",
    "await",
    "break",
    "case",
    "catch",
    "class",
    "const",
    "continue",
    "debugger",
    "default",
    "delete",
    "do",
    "else",
    "enum",
    "eval",
    "export",
    "extends",
    "false",
    "finally",
    "for",
    "function",
    "if",
    "implements",
    "import",
    "in",
    "instanceof",
    "interface",
    "let",
    "new",
    "null",
    "package",
    "private",
    "protected",
    "public",
    "return",
    "static",
    "super",
    "switch",
    "this",
    "throw",
    "true",
    "try",
    "typeof",
    "var",
    "void",
    "while",
    "with",
    "yield",
];

/// Sanitize a name into a valid JavaScript identifier.
///
/// Replaces non-alphanumeric characters with `_` and prefixes with `_` if the
/// name starts with a digit or is a reserved word.
///
/// An empty name has no identifier and is an error. Distinct names can map to
/// one identifier; [`check_declared_names`] detects that where names are declared.
pub(crate) fn sanitize_ident(name: &str) -> Result<String, CoreError> {
    let mut out = String::with_capacity(name.len());
    for (i, ch) in name.chars().enumerate() {
        if i == 0 {
            // Allow digits at start — handled by the digit-start prepend below.
            if unicode_ident::is_xid_start(ch)
                || unicode_ident::is_xid_continue(ch)
                || ch == '_'
                || ch == '$'
            {
                out.push(ch);
            } else {
                out.push('_');
            }
        } else if unicode_ident::is_xid_continue(ch) || ch == '$' {
            out.push(ch);
        } else {
            out.push('_');
        }
    }
    if out.is_empty() {
        return Err(CoreError::Project(
            "an empty name cannot be emitted as an identifier".into(),
        ));
    }
    if out.starts_with(|c: char| c.is_ascii_digit()) {
        out.insert(0, '_');
    }
    if JS_RESERVED.contains(&out.as_str()) {
        out.insert(0, '_');
    }
    Ok(out)
}

/// Rename free functions whose sanitized name collides with a class name or
/// global variable name, avoiding TS2308/TS2440 duplicate-export errors.
/// Renames both `func.name` and all `Op::Call` references throughout the module.
///
/// A `NameInterner` is seeded with all class names and sanitized global names so
/// that free function names that collide with those reserved names, or with each
/// other, get unique `_2`, `_3`, … suffixes.
pub(super) fn rename_colliding_free_funcs(
    module: &mut Module,
    free_funcs: &[FuncId],
    known_classes: &HashSet<String>,
) -> Result<(), CoreError> {
    let sanitized_global_names: HashSet<String> = module
        .globals
        .iter()
        .map(|g| sanitize_ident(&g.name))
        .collect::<Result<_, _>>()?;

    // Seed the interner with all names that must not be used by free functions.
    let reserved = known_classes
        .iter()
        .cloned()
        .chain(sanitized_global_names.iter().cloned());
    let mut interner = NameInterner::with_reserved(reserved);

    // Intern each free function's sanitized name. Functions whose sanitized name
    // does not collide get it back unchanged; colliding ones get a unique suffix.
    let mut renames: HashMap<String, String> = HashMap::new();
    for &fid in free_funcs {
        let raw = sanitize_ident(&module.functions[fid].name)?;
        let interned = interner.intern(raw.clone());
        if interned != raw {
            renames.insert(module.functions[fid].name.clone(), interned);
        }
    }

    if !renames.is_empty() {
        // Rename the function definitions (both Function::name and NameTable).
        for fid in free_funcs {
            let name = &module.functions[*fid].name;
            if let Some(new_name) = renames.get(name) {
                module.functions[*fid].name = new_name.clone();
                *module.name_table.func_name_mut(*fid) = new_name.clone();
            }
        }
        // Op::Call references don't need updating — they use FuncId, not name strings.
        // The function name update above (Function::name and NameTable) is sufficient.
    }
    Ok(())
}

/// Rename local variables (IR value names) that shadow imported function names.
///
/// GML allows local variables to share names with built-in functions (e.g. a
/// local `int` alongside calls to `int()`). In the emitted TypeScript, the
/// import `import { int } from "..."` is file-scoped, so a local `let int = ...`
/// shadows it, causing TS2349 ("This expression is not callable").
///
/// This pass prefixes colliding value names with `_`.
pub(super) fn rename_shadowing_locals(module: &mut Module, imported_names: &BTreeSet<String>) {
    for func in module.functions.values_mut() {
        for name in func.value_names.values_mut() {
            if imported_names.contains(name.as_str()) {
                *name = format!("_{name}");
            }
        }
    }
}

/// Collect the names declared in one scope and refuse a scope in which two
/// distinct names would be emitted as the same identifier, or in which a name
/// is empty. The error names both source names.
struct Scope<'a> {
    what: String,
    emitted: HashMap<String, &'a str>,
}

impl<'a> Scope<'a> {
    fn new(what: impl Into<String>) -> Self {
        Self {
            what: what.into(),
            emitted: HashMap::new(),
        }
    }

    fn declare(&mut self, name: &'a str) -> Result<(), CoreError> {
        let ident = sanitize_ident(name)
            .map_err(|_| CoreError::Project(format!("{} declares an empty name", self.what)))?;
        match self.emitted.get(ident.as_str()) {
            Some(&other) if other != name => Err(CoreError::Project(format!(
                "{}: the names `{other}` and `{name}` are both emitted as `{ident}`",
                self.what
            ))),
            Some(_) => Ok(()),
            None => {
                self.emitted.insert(ident, name);
                Ok(())
            }
        }
    }
}

/// Refuse a module in which a scope the emitter declares names in has an empty
/// name or two distinct names that sanitize to the same identifier: the module's
/// globals, each struct's fields, each class's instance and static members, and
/// each function's named values. The sanitization mapping itself is unchanged.
pub(super) fn check_declared_names(module: &Module) -> Result<(), CoreError> {
    let mut globals = Scope::new("the module's globals");
    for g in &module.globals {
        globals.declare(&g.name)?;
    }

    let class_type_ids: HashSet<_> = module.classes.iter().map(|c| c.type_id).collect();
    for (id, decl) in module.types.iter() {
        if class_type_ids.contains(&id) {
            continue;
        }
        if let TypeDecl::Object {
            name: Some(name),
            fields,
            ..
        } = decl
        {
            let mut scope = Scope::new(format!("struct `{name}`"));
            for f in fields {
                scope.declare(&f.name)?;
            }
        }
    }

    for class in &module.classes {
        let mut instance = Scope::new(format!("the instance members of class `{}`", class.name));
        let mut statics = Scope::new(format!("the static members of class `{}`", class.name));
        if let Some(decl) = module.types.get(class.type_id) {
            for f in decl.fields() {
                instance.declare(&f.name)?;
            }
        }
        for f in &class.static_fields {
            statics.declare(&f.name)?;
        }
        for m in &class.abstract_members {
            instance.declare(&m.name)?;
        }
        for &fid in &class.methods {
            let func = module.functions.get(fid).ok_or_else(|| {
                CoreError::Project(format!(
                    "class `{}` lists a method whose function id is not in the module",
                    class.name
                ))
            })?;
            let full = module.func_name(fid);
            let raw = full.rsplit("::").next().unwrap_or(full);
            match func.method_kind {
                MethodKind::Static => statics.declare(raw)?,
                MethodKind::Instance => instance.declare(raw)?,
                MethodKind::Getter => instance.declare(raw.strip_prefix("get_").unwrap_or(raw))?,
                MethodKind::Setter => instance.declare(raw.strip_prefix("set_").unwrap_or(raw))?,
                _ => {}
            }
        }
    }

    for (fid, func) in module.functions.iter() {
        let mut scope = Scope::new(format!("function `{}`", module.func_name(fid)));
        for name in func.value_names.values() {
            scope.declare(name)?;
        }
    }
    Ok(())
}
