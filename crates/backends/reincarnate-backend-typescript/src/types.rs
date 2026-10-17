use std::collections::HashMap;

use reincarnate_core::entity::PrimaryMap;
use reincarnate_core::error::CoreError;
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

/// The named declaration behind a `TypeId`. A type reference that is not in
/// `module_types`, or names no type, is an inference/IR defect and must not be
/// printed as a type.
fn named_type(id: TypeId, module_types: &PrimaryMap<TypeId, TypeDecl>) -> Result<&str, CoreError> {
    module_types
        .get(id)
        .and_then(|decl| decl.name())
        .ok_or_else(|| {
            CoreError::Project(format!(
                "type reference {id:?} does not resolve to a named type in the module type table"
            ))
        })
}

/// The unqualified name of the type `id` (`"Monster"` for `"classes::Monster"`),
/// unsanitized.
pub fn instance_short_name(
    id: TypeId,
    module_types: &PrimaryMap<TypeId, TypeDecl>,
) -> Result<String, CoreError> {
    let name = named_type(id, module_types)?;
    Ok(name.rsplit("::").next().unwrap_or(name).to_string())
}

/// Resolve a [`TypeId`] to its short TypeScript identifier using `module_types`.
///
/// Returns the sanitized short name (e.g. `"Monster"` for `"classes::Monster"`).
/// Fails when `id` is not in `module_types` or names no type.
pub fn ts_type_id(
    id: TypeId,
    module_types: &PrimaryMap<TypeId, TypeDecl>,
) -> Result<String, CoreError> {
    sanitize_ident(&instance_short_name(id, module_types)?)
}

/// Map an IR [`Type`] to its TypeScript representation.
///
/// For `Type::Instance`, `module_types` is required to resolve the type name.
/// Use [`ts_type`] in contexts where `Instance` is guaranteed not to appear.
pub fn ts_type_with_module(
    ty: &Type,
    module_types: &PrimaryMap<TypeId, TypeDecl>,
) -> Result<String, CoreError> {
    Ok(match ty {
        Type::Instance(id, args) => {
            let name = ts_type_id(*id, module_types)?;
            if args.is_empty() {
                name
            } else {
                let args = args
                    .iter()
                    .map(|a| ts_type_with_module(a, module_types))
                    .collect::<Result<Vec<_>, CoreError>>()?;
                format!("{name}<{}>", args.join(", "))
            }
        }
        // Recurse into composite types so nested Instance(id) references are resolved.
        Type::Array(elem) => format!("{}[]", ts_type_paren_with_module(elem, module_types)?),
        Type::Option(inner) => {
            format!("{} | null", ts_type_paren_with_module(inner, module_types)?)
        }
        Type::Function(sig) => {
            let params = sig
                .params
                .iter()
                .enumerate()
                .map(|(i, t)| Ok(format!("p{}: {}", i, ts_type_with_module(t, module_types)?)))
                .collect::<Result<Vec<_>, CoreError>>()?;
            format!(
                "({}) => {}",
                params.join(", "),
                ts_type_with_module(&sig.return_ty, module_types)?
            )
        }
        Type::Union(types) => {
            let parts = types
                .iter()
                .map(|t| ts_type_with_module(t, module_types))
                .collect::<Result<Vec<_>, CoreError>>()?;
            parts.join(" | ")
        }
        Type::Map(k, v) => format!(
            "Map<{}, {}>",
            ts_type_with_module(k, module_types)?,
            ts_type_with_module(v, module_types)?
        ),
        Type::Tuple(elems) => {
            let parts = elems
                .iter()
                .map(|t| ts_type_with_module(t, module_types))
                .collect::<Result<Vec<_>, CoreError>>()?;
            format!("[{}]", parts.join(", "))
        }
        Type::Coroutine {
            yield_ty,
            return_ty,
        } => format!(
            "Generator<{}, {}, unknown>",
            ts_type_with_module(yield_ty, module_types)?,
            ts_type_with_module(return_ty, module_types)?
        ),
        _ => ts_type(ty)?,
    })
}

fn ts_type_paren_with_module(
    ty: &Type,
    module_types: &PrimaryMap<TypeId, TypeDecl>,
) -> Result<String, CoreError> {
    let s = ts_type_with_module(ty, module_types)?;
    Ok(if matches!(ty, Type::Union(_) | Type::Function(_)) {
        format!("({s})")
    } else {
        s
    })
}

/// Map an IR [`Type`] to its TypeScript representation, without a module.
///
/// Fails on `Type::Instance` (the name needs `module_types`: use
/// [`ts_type_with_module`]), on `Type::ClassRef` (no printing is defined for it)
/// and on `Type::InferVar` (unresolved inference must never reach the printer).
pub fn ts_type(ty: &Type) -> Result<String, CoreError> {
    Ok(match ty {
        Type::Void => "void".into(),
        Type::Bool => "boolean".into(),
        // A 64-bit integer is held exactly only by a bigint: a number loses
        // precision above 2^53.
        Type::Int(64) => "bigint".into(),
        Type::Int(_) | Type::UInt(_) | Type::Float(_) => "number".into(),
        Type::String => "string".into(),
        Type::Array(elem) => format!("{}[]", ts_type_paren(elem)?),
        Type::Map(k, v) => format!("Map<{}, {}>", ts_type(k)?, ts_type(v)?),
        Type::Option(inner) => format!("{} | null", ts_type_paren(inner)?),
        Type::Tuple(elems) => {
            let parts = elems
                .iter()
                .map(ts_type)
                .collect::<Result<Vec<_>, CoreError>>()?;
            format!("[{}]", parts.join(", "))
        }
        Type::Instance(id, _) => {
            return Err(CoreError::Project(format!(
            "Type::Instance({id:?}, vec![]) printed without module_types; use ts_type_with_module"
        )))
        }
        Type::ClassRef(id) => {
            return Err(CoreError::Project(format!(
                "Type::ClassRef({id:?}) has no defined TypeScript type"
            )))
        }
        Type::Function(sig) => {
            let params = sig
                .params
                .iter()
                .enumerate()
                .map(|(i, t)| Ok(format!("p{}: {}", i, ts_type(t)?)))
                .collect::<Result<Vec<_>, CoreError>>()?;
            format!("({}) => {}", params.join(", "), ts_type(&sig.return_ty)?)
        }
        Type::Coroutine {
            yield_ty,
            return_ty,
        } => format!(
            "Generator<{}, {}, unknown>",
            ts_type(yield_ty)?,
            ts_type(return_ty)?
        ),
        Type::Union(types) => {
            let mut parts = Vec::new();
            for t in types {
                let s = ts_type(t)?;
                if !parts.contains(&s) {
                    parts.push(s);
                }
            }
            parts.join(" | ")
        }
        Type::InferVar(v) => {
            return Err(CoreError::Project(format!(
                "unresolved Type::InferVar({v:?}) reached the printer"
            )))
        }
        // The honest type of a genuinely dynamic value.
        Type::Value => "unknown".into(),
    })
}

/// Map an IR [`Type`] to its TypeScript representation, using `class_names` to
/// resolve disambiguated class names when two classes share the same short name.
///
/// `class_names` maps qualified IR type names (e.g. `"classes.Items.Armors::GooArmor"`)
/// to the TypeScript identifier used in the emitted file (e.g. `"Armors_GooArmor"`).
/// Pass an empty map for contexts where no disambiguation is needed.
pub fn ts_type_with_names(
    ty: &Type,
    _class_names: &HashMap<String, String>,
) -> Result<String, CoreError> {
    // Instance(id) is resolved by ts_type_with_names_and_module which has module_types.
    // All other types use ts_type directly.
    ts_type(ty)
}

/// Like [`ts_type_with_names`] but also resolves `Type::Instance(id)` via `module_types`.
///
/// Use this for struct/class field types and other types stored in the module
/// (which are `Instance` after `normalize_struct_types`). Fails when
/// `Type::Instance(id)` does not resolve to a named type.
pub fn ts_type_with_names_and_module(
    ty: &Type,
    class_names: &HashMap<String, String>,
    module_types: &PrimaryMap<TypeId, TypeDecl>,
) -> Result<String, CoreError> {
    match ty {
        Type::Instance(id, args) => {
            let name = instance_name_with_names(*id, class_names, module_types)?;
            if args.is_empty() {
                return Ok(name);
            }
            let args = args
                .iter()
                .map(|a| ts_type_with_names_and_module(a, class_names, module_types))
                .collect::<Result<Vec<_>, CoreError>>()?;
            Ok(format!("{name}<{}>", args.join(", ")))
        }
        _ => ts_type_with_names(ty, class_names),
    }
}

/// Resolve `Instance(id)` to its emitted identifier, preferring the disambiguated
/// name from `class_names`. Fails when `id` does not resolve to a named type.
fn instance_name_with_names(
    id: TypeId,
    class_names: &HashMap<String, String>,
    module_types: &PrimaryMap<TypeId, TypeDecl>,
) -> Result<String, CoreError> {
    let name = named_type(id, module_types)?;
    match class_names.get(name) {
        Some(ts_name) => Ok(ts_name.clone()),
        None => sanitize_ident(name.rsplit("::").next().unwrap_or(name)),
    }
}

/// Wrap compound types in parens when used in contexts like `T[]`.
fn ts_type_paren(ty: &Type) -> Result<String, CoreError> {
    Ok(match ty {
        Type::Option(_) | Type::Function(_) | Type::Union(_) => format!("({})", ts_type(ty)?),
        _ => ts_type(ty)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use reincarnate_core::ir::builder::ModuleBuilder;

    #[test]
    fn instance_without_args_prints_its_name() {
        let mut mb = ModuleBuilder::new("t");
        let monster = mb.intern_type("Monster");
        let module = mb.build();
        assert_eq!(
            ts_type_with_module(&Type::Instance(monster, vec![]), &module.types).unwrap(),
            "Monster"
        );
    }

    #[test]
    fn instance_args_print_in_angle_brackets() {
        let mut mb = ModuleBuilder::new("t");
        let boxed = mb.intern_type("Box");
        let pair = mb.intern_type("Pair");
        let module = mb.build();
        let ty = Type::Instance(
            pair,
            vec![
                Type::Float(64),
                Type::Instance(boxed, vec![Type::Array(Box::new(Type::String))]),
            ],
        );
        assert_eq!(
            ts_type_with_module(&ty, &module.types).unwrap(),
            "Pair<number, Box<string[]>>"
        );
        assert_eq!(
            ts_type_with_names_and_module(&ty, &HashMap::new(), &module.types).unwrap(),
            "Pair<number, Box<string[]>>"
        );
        // An argument is wrapped like any other type constructor operand.
        let arr = Type::Array(Box::new(Type::Instance(boxed, vec![Type::Bool])));
        assert_eq!(
            ts_type_with_module(&arr, &module.types).unwrap(),
            "Box<boolean>[]"
        );
        let union_arg = Type::Instance(
            boxed,
            vec![Type::Union(vec![Type::String, Type::Float(64)])],
        );
        assert_eq!(
            ts_type_with_module(&union_arg, &module.types).unwrap(),
            "Box<string | number>"
        );
    }

    #[test]
    fn disambiguated_class_names_apply_to_generic_instances() {
        let mut mb = ModuleBuilder::new("t");
        let boxed = mb.intern_type("a::Box");
        let module = mb.build();
        let names: HashMap<String, String> = [("a::Box".to_string(), "a_Box".to_string())].into();
        let ty = Type::Instance(boxed, vec![Type::Bool]);
        assert_eq!(
            ts_type_with_names_and_module(&ty, &names, &module.types).unwrap(),
            "a_Box<boolean>"
        );
    }

    #[test]
    fn unresolved_variable_inside_args_is_an_error() {
        let mut mb = ModuleBuilder::new("t");
        let boxed = mb.intern_type("Box");
        let var = mb.fresh_var();
        let module = mb.build();
        let err = ts_type_with_module(&Type::Instance(boxed, vec![var]), &module.types)
            .unwrap_err()
            .to_string();
        assert!(err.contains("InferVar"), "unexpected error: {err}");
    }

    #[test]
    fn instance_without_module_is_an_error_even_with_args() {
        let mut mb = ModuleBuilder::new("t");
        let boxed = mb.intern_type("Box");
        let _ = mb.build();
        assert!(ts_type(&Type::Instance(boxed, vec![Type::Bool])).is_err());
    }
}
