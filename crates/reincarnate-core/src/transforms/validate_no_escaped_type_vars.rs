//! `ValidateNoEscapedTypeVars` pass: the gate that stops the pipeline on
//! unresolved inference.
//!
//! No `Type::InferVar` may remain in `func.value_types`, `func.sig.params`,
//! `func.sig.return_ty`, `module.globals`, or any `TypeDecl::Object` field
//! type. Every surviving one is a location nothing resolved. This pass lists
//! each such location by name and returns
//! [`CoreError::UnresolvedInference`], which aborts the pipeline before emit.
//! There is no non-fatal mode and the pass cannot be skipped through
//! `PassConfig`.
//!
//! Block-param `ty` fields are not walked: the type checker
//! ([`crate::typecheck`]) refuses one that differs from `value_types`.
//!
//! Only values that are defined (block param or instruction result) are
//! walked: arena slots of removed instructions are not locations. The pass
//! runs after dead-code-elimination so dead values that were never
//! emitted are not listed.
//!
//! Source locations are not available at this stage; locations are named by
//! function, value id (and source name where one exists), type or global.

use std::collections::HashSet;

use crate::entity::EntityRef;
use crate::error::CoreError;
use crate::ir::func::FuncId;
use crate::ir::module::TypeDecl;
use crate::ir::ty::Type;
use crate::ir::Module;
use crate::pipeline::{Transform, TransformResult};

// ---------------------------------------------------------------------------
// contains_nonpersistable_typevar
// ---------------------------------------------------------------------------

/// Returns `true` if `ty` contains a `Type::InferVar` anywhere in its tree.
///
/// Exhaustive match, no `_` wildcard, so future `Type` variants force a
/// decision at this site.
///
/// When `Type::Template` is added, add an arm here:
///
/// ```text
/// // FUTURE: Type::Template(u32) must also never persist in value_types.
/// // Add the arm below and update the doc-comment when the variant lands.
/// // Type::Template(_) => true,
/// ```
fn contains_nonpersistable_typevar(ty: &Type) -> bool {
    match ty {
        // The target: any InferVar anywhere in the tree is a leak.
        Type::InferVar(_) => true,

        // Compound types — recurse into inner types.
        Type::Array(elem) => contains_nonpersistable_typevar(elem),
        Type::Map(k, v) => contains_nonpersistable_typevar(k) || contains_nonpersistable_typevar(v),
        Type::Option(inner) => contains_nonpersistable_typevar(inner),
        Type::Tuple(elems) => elems.iter().any(contains_nonpersistable_typevar),
        Type::Union(variants) => variants.iter().any(contains_nonpersistable_typevar),
        Type::Instance(_, args) => args.iter().any(contains_nonpersistable_typevar),
        Type::Function(sig) => {
            sig.params.iter().any(contains_nonpersistable_typevar)
                || contains_nonpersistable_typevar(&sig.return_ty)
        }
        Type::Coroutine {
            yield_ty,
            return_ty,
        } => {
            contains_nonpersistable_typevar(yield_ty) || contains_nonpersistable_typevar(return_ty)
        }

        // Leaf types — no nested type variables, cannot contain InferVar.
        Type::Void
        | Type::Bool
        | Type::Int(_)
        | Type::UInt(_)
        | Type::Float(_)
        | Type::String
        | Type::ClassRef(_)
        | Type::Value => false,
    }
}

// ---------------------------------------------------------------------------
// ValidateNoEscapedTypeVars
// ---------------------------------------------------------------------------

/// `ValidateNoEscapedTypeVars` — fails the pipeline on any `Type::InferVar`
/// that remains in the module, naming every such location.
pub struct ValidateNoEscapedTypeVars;

impl Transform for ValidateNoEscapedTypeVars {
    fn name(&self) -> &str {
        "validate-no-escaped-type-vars"
    }

    fn run_once(&self) -> bool {
        true
    }

    /// Requires DCE so dead values don't produce spurious locations.
    fn requires(&self) -> &[&str] {
        &["dead-code-elimination"]
    }

    fn apply(
        &self,
        module: Module,
        _dirty: Option<&HashSet<FuncId>>,
    ) -> Result<TransformResult, CoreError> {
        let mut locations: Vec<String> = Vec::new();

        for (_func_id, func) in module.functions.iter() {
            let func_name = &func.name;

            // `value_types` is an arena: removing an instruction (Mem2Reg
            // promoting an Alloc, DCE) leaves its value's slot behind. Only
            // values with a definition (block param or instruction result)
            // can be emitted, so only those are locations.
            let mut defined: HashSet<crate::ir::ValueId> = HashSet::new();
            for (_bid, block) in func.blocks.iter() {
                defined.extend(block.params.iter().map(|p| p.value));
                defined.extend(block.insts.iter().filter_map(|&iid| func.insts[iid].result));
            }

            for (vid, ty) in func.value_types.iter() {
                if defined.contains(&vid) && contains_nonpersistable_typevar(ty) {
                    let named = match func.value_names.get(&vid) {
                        Some(n) => format!(" (`{n}`)"),
                        None => String::new(),
                    };
                    locations.push(format!(
                        "function `{func_name}`: value v{}{named} has no resolved type",
                        vid.index()
                    ));
                }
            }

            for (i, param_ty) in func.sig.params.iter().enumerate() {
                if contains_nonpersistable_typevar(param_ty) {
                    locations.push(format!(
                        "function `{func_name}`: parameter {i} has no resolved type"
                    ));
                }
            }

            if contains_nonpersistable_typevar(&func.sig.return_ty) {
                locations.push(format!(
                    "function `{func_name}`: return type has no resolved type"
                ));
            }
        }

        for global in &module.globals {
            if contains_nonpersistable_typevar(&global.ty) {
                locations.push(format!("global `{}`: no resolved type", global.name));
            }
        }

        for (_type_id, type_decl) in module.types.iter() {
            if let TypeDecl::Object { name, fields, .. } = type_decl {
                let type_name = name.as_deref().unwrap_or("<anonymous>");
                for field in fields {
                    if contains_nonpersistable_typevar(&field.ty) {
                        locations.push(format!(
                            "type `{type_name}`: field `{}` has no resolved type",
                            field.name
                        ));
                    }
                }
            }
        }

        if !locations.is_empty() {
            return Err(CoreError::UnresolvedInference { locations });
        }

        Ok(TransformResult {
            module,
            changed: false,
            changed_funcs: HashSet::new(),
        })
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::builder::{FunctionBuilder, ModuleBuilder};
    use crate::ir::module::{FieldDef, TypeDecl};
    use crate::ir::ty::FunctionSig;
    use crate::ir::TypeVarAllocator;
    use crate::ir::{Type, Visibility};
    use crate::pipeline::Transform;

    fn infer_var() -> Type {
        TypeVarAllocator::new().fresh_var()
    }

    fn unresolved(result: Result<TransformResult, CoreError>) -> Vec<String> {
        match result {
            Err(CoreError::UnresolvedInference { locations }) => locations,
            Err(e) => panic!("wrong error: {e}"),
            Ok(_) => panic!("expected the pipeline to stop on unresolved inference"),
        }
    }

    /// An InferVar left in value_types stops the pipeline and names the value.
    #[test]
    fn infervar_in_value_types_is_an_error() {
        let sig = FunctionSig {
            params: vec![Type::Float(64)],
            return_ty: Type::Float(64),
            ..Default::default()
        };
        let mut fb = FunctionBuilder::new(
            "leaky_fn",
            sig,
            Visibility::Private,
            &TypeVarAllocator::new(),
        );
        let p = fb.param(0);
        fb.ret(Some(p));
        let mut func = fb.build();
        let vid = func.value_types.keys().next().unwrap();
        func.value_types[vid] = infer_var();

        let mut mb = ModuleBuilder::new("test");
        mb.add_function(func).unwrap();
        let locations = unresolved(ValidateNoEscapedTypeVars.apply(mb.build(), None));
        assert_eq!(locations.len(), 1);
        assert!(locations[0].contains("leaky_fn"));
        assert!(locations[0].contains(&format!("v{}", vid.index())));
    }

    /// A value slot with no definition (its instruction was removed) is not a
    /// location; a surviving Alloc whose cell type is unresolved is.
    #[test]
    fn undefined_slot_is_skipped_but_live_alloc_is_listed() {
        let sig = FunctionSig {
            return_ty: Type::Void,
            ..Default::default()
        };
        let mut fb = FunctionBuilder::new(
            "alloc_fn",
            sig,
            Visibility::Private,
            &TypeVarAllocator::new(),
        );
        let live = fb.alloc(Type::Int(64));
        fb.ret(None);
        let mut func = fb.build();
        func.value_types.push(infer_var());

        let mut mb = ModuleBuilder::new("test");
        mb.add_function(func).unwrap();
        let locations = unresolved(ValidateNoEscapedTypeVars.apply(mb.build(), None));
        assert_eq!(locations.len(), 1);
        assert!(locations[0].contains(&format!("v{}", live.index())));
    }

    /// A module with no InferVars passes.
    #[test]
    fn clean_module_passes() {
        let sig = FunctionSig {
            params: vec![Type::Float(64)],
            return_ty: Type::Float(64),
            ..Default::default()
        };
        let mut fb = FunctionBuilder::new(
            "clean_fn",
            sig,
            Visibility::Private,
            &TypeVarAllocator::new(),
        );
        let p = fb.param(0);
        fb.ret(Some(p));

        let mut mb = ModuleBuilder::new("test");
        mb.add_function(fb.build()).unwrap();
        let result = ValidateNoEscapedTypeVars.apply(mb.build(), None).unwrap();
        assert!(!result.changed);
    }

    /// InferVar in sig.return_ty, sig.params and a TypeDecl::Object field are
    /// all listed.
    #[test]
    fn infervar_in_signature_and_type_field_all_listed() {
        let sig = FunctionSig {
            params: vec![infer_var()],
            return_ty: infer_var(),
            ..Default::default()
        };
        let mut fb = FunctionBuilder::new(
            "leaky_sig",
            sig,
            Visibility::Private,
            &TypeVarAllocator::new(),
        );
        fb.ret(None);

        let mut mb = ModuleBuilder::new("test");
        mb.add_function(fb.build()).unwrap();
        mb.module_mut().types.push(TypeDecl::Object {
            name: Some("LeakyStruct".to_string()),
            namespace: vec![],
            visibility: Visibility::Public,
            parent: None,
            fields: vec![FieldDef {
                name: "bad_field".to_string(),
                ty: infer_var(),
                default: None,
            }],
            methods: vec![],
            class_ref: None,
        });

        let locations = unresolved(ValidateNoEscapedTypeVars.apply(mb.build(), None));
        assert!(locations
            .iter()
            .any(|l| l.contains("leaky_sig") && l.contains("parameter 0")));
        assert!(locations
            .iter()
            .any(|l| l.contains("leaky_sig") && l.contains("return type")));
        assert!(locations
            .iter()
            .any(|l| l.contains("LeakyStruct") && l.contains("bad_field")));
    }

    /// An InferVar left in a global's type is listed by global name.
    #[test]
    fn infervar_in_global_is_an_error() {
        use crate::ir::module::Global;

        let mut mb = ModuleBuilder::new("test");
        mb.add_global(Global {
            name: "leaky_global".to_string(),
            ty: infer_var(),
            visibility: Visibility::Public,
            mutable: true,
            init: None,
        });
        let locations = unresolved(ValidateNoEscapedTypeVars.apply(mb.build(), None));
        assert!(locations.iter().any(|l| l.contains("leaky_global")));
    }

    /// An InferVar inside the type arguments of an `Instance` is a leak, in a
    /// signature as much as anywhere else.
    #[test]
    fn infervar_in_instance_type_arguments_is_an_error() {
        let mut mb = ModuleBuilder::new("test");
        let boxed = mb.intern_type("Box");
        let sig = FunctionSig {
            params: vec![Type::Instance(boxed, vec![Type::Float(64)])],
            return_ty: Type::Instance(boxed, vec![Type::Array(Box::new(mb.fresh_var()))]),
            ..Default::default()
        };
        let mut fb = FunctionBuilder::new("generic_fn", sig, Visibility::Private, mb.type_vars());
        fb.ret(None);
        mb.add_function(fb.build()).unwrap();
        let locations = unresolved(ValidateNoEscapedTypeVars.apply(mb.build(), None));
        assert!(
            locations.iter().any(|l| l.contains("generic_fn")),
            "{locations:?}"
        );

        let mut mb = ModuleBuilder::new("test");
        let boxed = mb.intern_type("Box");
        let sig = FunctionSig {
            params: vec![Type::Instance(boxed, vec![Type::Float(64)])],
            return_ty: Type::Void,
            ..Default::default()
        };
        let mut fb = FunctionBuilder::new("ok_fn", sig, Visibility::Private, mb.type_vars());
        fb.ret(None);
        mb.add_function(fb.build()).unwrap();
        ValidateNoEscapedTypeVars.apply(mb.build(), None).unwrap();
    }
}
