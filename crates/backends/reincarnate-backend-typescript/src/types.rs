use std::collections::HashMap;

use reincarnate_core::entity::PrimaryMap;
use reincarnate_core::ir::module::TypeDecl;
use reincarnate_core::ir::{Type, TypeId};

use crate::emit::sanitize_ident;

/// Find a [`TypeId`] by name in `module_types` via a linear scan.
///
/// Used in emission contexts where only `module_types` (not the full `Module`) is
/// available but a name → TypeId lookup is needed (e.g. for runtime type names).
/// Returns `None` if no entry with the given name exists.
pub fn find_type_id(module_types: &PrimaryMap<TypeId, TypeDecl>, name: &str) -> Option<TypeId> {
    module_types
        .iter()
        .find(|(_, decl)| decl.name() == Some(name))
        .map(|(id, _)| id)
}

/// Resolve a [`TypeId`] to its short TypeScript identifier using `module_types`.
///
/// Returns the sanitized short name (e.g. `"Monster"` for `"classes::Monster"`).
///
/// # Panics
/// Panics when `id` is not in `module_types` or names no type: an unresolvable
/// type reference is an inference/IR defect and must not be printed as a type.
pub fn ts_type_id(id: TypeId, module_types: &PrimaryMap<TypeId, TypeDecl>) -> String {
    let name = module_types
        .get(id)
        .and_then(|decl| decl.name())
        .unwrap_or_else(|| panic!("ts_type_id: TypeId {id:?} does not resolve to a named type"));
    let short = name.rsplit("::").next().unwrap_or(name);
    sanitize_ident(short)
}

/// Map an IR [`Type`] to its TypeScript representation.
///
/// For `Type::Instance(id)`, `module_types` is required to resolve the type name.
/// Use [`ts_type`] in contexts where `Instance` is guaranteed not to appear.
pub fn ts_type_with_module(ty: &Type, module_types: &PrimaryMap<TypeId, TypeDecl>) -> String {
    match ty {
        Type::Instance(id) => ts_type_id(*id, module_types),
        // Recurse into composite types so nested Instance(id) references are resolved.
        Type::Array(elem) => format!("{}[]", ts_type_paren_with_module(elem, module_types)),
        Type::Option(inner) => format!("{} | null", ts_type_paren_with_module(inner, module_types)),
        Type::Function(sig) => {
            let params: Vec<_> = sig
                .params
                .iter()
                .enumerate()
                .map(|(i, t)| format!("p{}: {}", i, ts_type_with_module(t, module_types)))
                .collect();
            format!(
                "({}) => {}",
                params.join(", "),
                ts_type_with_module(&sig.return_ty, module_types)
            )
        }
        Type::Union(types) => {
            let parts: Vec<_> = types
                .iter()
                .map(|t| ts_type_with_module(t, module_types))
                .collect();
            parts.join(" | ")
        }
        Type::Map(k, v) => format!(
            "Map<{}, {}>",
            ts_type_with_module(k, module_types),
            ts_type_with_module(v, module_types)
        ),
        Type::Tuple(elems) => {
            let parts: Vec<_> = elems
                .iter()
                .map(|t| ts_type_with_module(t, module_types))
                .collect();
            format!("[{}]", parts.join(", "))
        }
        Type::Coroutine {
            yield_ty,
            return_ty,
        } => format!(
            "Generator<{}, {}, unknown>",
            ts_type_with_module(yield_ty, module_types),
            ts_type_with_module(return_ty, module_types)
        ),
        _ => ts_type(ty),
    }
}

fn ts_type_paren_with_module(ty: &Type, module_types: &PrimaryMap<TypeId, TypeDecl>) -> String {
    let s = ts_type_with_module(ty, module_types);
    if matches!(ty, Type::Union(_) | Type::Function(_)) {
        format!("({s})")
    } else {
        s
    }
}

/// Map an IR [`Type`] to its TypeScript representation, without a module.
///
/// # Panics
/// Panics on `Type::Instance` (the name needs `module_types`: use
/// [`ts_type_with_module`]), on `Type::ClassRef` (no printing is defined for it)
/// and on `Type::InferVar` (unresolved inference must never reach the printer).
pub fn ts_type(ty: &Type) -> String {
    match ty {
        Type::Void => "void".into(),
        Type::Bool => "boolean".into(),
        Type::Int(_) | Type::UInt(_) | Type::Float(_) => "number".into(),
        Type::String => "string".into(),
        Type::Array(elem) => format!("{}[]", ts_type_paren(elem)),
        Type::Map(k, v) => format!("Map<{}, {}>", ts_type(k), ts_type(v)),
        Type::Option(inner) => format!("{} | null", ts_type_paren(inner)),
        Type::Tuple(elems) => {
            let parts: Vec<_> = elems.iter().map(ts_type).collect();
            format!("[{}]", parts.join(", "))
        }
        Type::Instance(id) => panic!(
            "ts_type: Type::Instance({id:?}) printed without module_types; use ts_type_with_module"
        ),
        Type::ClassRef(id) => panic!("ts_type: Type::ClassRef({id:?}) has no defined TypeScript type"),
        Type::Function(sig) => {
            let params: Vec<_> = sig
                .params
                .iter()
                .enumerate()
                .map(|(i, t)| format!("p{}: {}", i, ts_type(t)))
                .collect();
            format!("({}) => {}", params.join(", "), ts_type(&sig.return_ty))
        }
        Type::Coroutine {
            yield_ty,
            return_ty,
        } => format!(
            "Generator<{}, {}, unknown>",
            ts_type(yield_ty),
            ts_type(return_ty)
        ),
        Type::Union(types) => {
            let mut parts = Vec::new();
            for t in types {
                let s = ts_type(t);
                if !parts.contains(&s) {
                    parts.push(s);
                }
            }
            parts.join(" | ")
        }
        Type::InferVar(v) => panic!("ts_type: unresolved Type::InferVar({v:?}) reached the printer"),
        // The honest type of a genuinely dynamic value.
        Type::Value => "unknown".into(),
    }
}

/// Map an IR [`Type`] to its TypeScript representation in a Flash-specific context.
///
/// Differs from [`ts_type`] in one way: `Map<Value, _>` → `"Dictionary"` (the
/// Flash runtime class that wraps `Map<unknown, unknown>` with a Proxy that supports
/// bracket-notation access).  Callers must ensure `Dictionary` is imported.
pub fn flash_ts_type(ty: &Type) -> String {
    match ty {
        Type::Map(k, _) if matches!(k.as_ref(), Type::Value) => "Dictionary".into(),
        _ => ts_type(ty),
    }
}

/// Map an IR [`Type`] to its TypeScript representation for Flash in a context
/// where `module_types` is available to resolve [`Type::Instance`].
pub fn flash_ts_type_with_module(ty: &Type, module_types: &PrimaryMap<TypeId, TypeDecl>) -> String {
    match ty {
        Type::Map(k, _) if matches!(k.as_ref(), Type::Value) => "Dictionary".into(),
        _ => ts_type_with_module(ty, module_types),
    }
}

/// Map an IR [`Type`] to its TypeScript representation, using `class_names` to
/// resolve disambiguated class names when two classes share the same short name.
///
/// `class_names` maps qualified IR type names (e.g. `"classes.Items.Armors::GooArmor"`)
/// to the TypeScript identifier used in the emitted file (e.g. `"Armors_GooArmor"`).
/// Pass an empty map for contexts where no disambiguation is needed.
pub fn ts_type_with_names(ty: &Type, _class_names: &HashMap<String, String>) -> String {
    // Instance(id) is resolved by ts_type_with_names_and_module which has module_types.
    // All other types use ts_type directly.
    ts_type(ty)
}

/// Like [`ts_type_with_names`] but also resolves `Type::Instance(id)` via `module_types`.
///
/// Use this for struct/class field types and other types stored in the module
/// (which are `Instance` after `normalize_struct_types`).
///
/// # Panics
/// Panics when `Type::Instance(id)` does not resolve to a named type.
pub fn ts_type_with_names_and_module(
    ty: &Type,
    class_names: &HashMap<String, String>,
    module_types: &PrimaryMap<TypeId, TypeDecl>,
) -> String {
    match ty {
        Type::Instance(id) => instance_name_with_names(*id, class_names, module_types),
        _ => ts_type_with_names(ty, class_names),
    }
}

/// Like [`flash_ts_type_with_names`] but also resolves `Type::Instance(id)` via `module_types`.
pub fn flash_ts_type_with_names_and_module(
    ty: &Type,
    class_names: &HashMap<String, String>,
    module_types: &PrimaryMap<TypeId, TypeDecl>,
) -> String {
    match ty {
        Type::Map(k, _) if matches!(k.as_ref(), Type::Value) => "Dictionary".into(),
        Type::Instance(id) => instance_name_with_names(*id, class_names, module_types),
        _ => flash_ts_type_with_names(ty, class_names),
    }
}

/// Like [`flash_ts_type`] but resolves disambiguated class names from `class_names`.
pub fn flash_ts_type_with_names(ty: &Type, class_names: &HashMap<String, String>) -> String {
    match ty {
        Type::Map(k, _) if matches!(k.as_ref(), Type::Value) => "Dictionary".into(),
        _ => ts_type_with_names(ty, class_names),
    }
}

/// Resolve `Instance(id)` to its emitted identifier, preferring the disambiguated
/// name from `class_names`.
///
/// # Panics
/// Panics when `id` does not resolve to a named type.
fn instance_name_with_names(
    id: TypeId,
    class_names: &HashMap<String, String>,
    module_types: &PrimaryMap<TypeId, TypeDecl>,
) -> String {
    let name = module_types
        .get(id)
        .and_then(|decl| decl.name())
        .unwrap_or_else(|| panic!("TypeId {id:?} does not resolve to a named type"));
    class_names
        .get(name)
        .cloned()
        .unwrap_or_else(|| sanitize_ident(name.rsplit("::").next().unwrap_or(name)))
}

/// Wrap compound types in parens when used in contexts like `T[]`.
fn ts_type_paren(ty: &Type) -> String {
    match ty {
        Type::Option(_) | Type::Function(_) | Type::Union(_) => format!("({})", ts_type(ty)),
        _ => ts_type(ty),
    }
}
