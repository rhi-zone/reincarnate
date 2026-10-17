//! Refusal of calls to runtime functions that have no implementation.
//!
//! Every function in the GML builtin table is registered as a bodyless runtime
//! stub before translation, so that `Op::Call` has a `FuncId` to target. A stub
//! is only meaningful when something provides its behaviour:
//!
//! - an IR body attached by `register_runtime_bodies` (`InlineHint::Always`);
//! - the runtime library, signalled in the IR by `_rt: GameRuntime` as
//!   parameter 0 (injected for every function in `STATEFUL_RUNTIME_FUNS`);
//! - a core arithmetic builtin (`Module::core_builtin_fids`);
//! - a function this frontend itself declared as lowered by the backend
//!   (backend primitives, syscall intrinsics, `@@NewGMLObject@@`).
//!
//! A stub with none of these (for example a function whose wrong body was
//! deleted) has no defined behaviour; a program that calls it is refused here,
//! at translate, rather than failing later in the target-language compiler.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::Path;

use reincarnate_core::error::CoreError;
use reincarnate_core::ir::func::{FuncId, InlineHint};
use reincarnate_core::ir::inst::Op;
use reincarnate_core::ir::module::Module;
use reincarnate_core::ir::ty::Type;

/// Return an error naming every bodyless runtime function that the module's
/// code calls (directly, or through the body of a called runtime function).
///
/// `declared` is the set of runtime functions this frontend registered as
/// lowered by the backend.
pub(crate) fn refuse_unimplemented_runtime_calls(
    module: &Module,
    declared: &HashSet<FuncId>,
    source: &Path,
) -> Result<(), CoreError> {
    let runtime_fids: HashSet<FuncId> = module.runtime_registry.values().copied().collect();
    let rt_ty = module.runtime_type_id.map(Type::Instance);

    let is_implemented = |fid: FuncId| -> bool {
        let f = &module.functions[fid];
        f.inline_hint == InlineHint::Always
            || declared.contains(&fid)
            || module.core_builtin_fids.contains(&fid)
            || (rt_ty.is_some() && f.sig.params.first() == rt_ty.as_ref())
    };

    // callee name -> the first function found calling it.
    let mut unimplemented: BTreeMap<String, String> = BTreeMap::new();
    let mut seen: HashSet<FuncId> = HashSet::new();
    let mut work: Vec<FuncId> = module
        .functions
        .keys()
        .filter(|fid| !runtime_fids.contains(fid))
        .collect();
    while let Some(caller) = work.pop() {
        if !seen.insert(caller) {
            continue;
        }
        for inst in module.functions[caller].insts.values() {
            let Op::Call { func, .. } = &inst.op else {
                continue;
            };
            if !runtime_fids.contains(func) {
                continue;
            }
            if module.functions[*func].inline_hint == InlineHint::Always {
                work.push(*func);
            } else if !is_implemented(*func) {
                // Name every spelling the program may have used (aliases share a FuncId).
                let mut spellings: Vec<&str> = module
                    .runtime_registry
                    .iter()
                    .filter(|(_, fid)| **fid == *func)
                    .map(|(name, _)| name.as_str())
                    .collect();
                spellings.sort_unstable();
                unimplemented
                    .entry(spellings.join(" / "))
                    .or_insert_with(|| module.functions[caller].name.clone());
            }
        }
    }

    if unimplemented.is_empty() {
        return Ok(());
    }
    let names: BTreeSet<&String> = unimplemented.keys().collect();
    let detail: Vec<String> = unimplemented
        .iter()
        .map(|(callee, caller)| format!("{callee} (called from {caller})"))
        .collect();
    Err(CoreError::Translate {
        file: source.to_path_buf(),
        message: format!(
            "the program calls {} GML function(s) with no implementation (no IR body, no runtime \
             implementation, no backend lowering): {}",
            names.len(),
            detail.join(", ")
        ),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use reincarnate_core::ir::builder::{FunctionBuilder, ModuleBuilder};
    use reincarnate_core::ir::func::Visibility;
    use reincarnate_core::ir::ty::FunctionSig;

    fn src() -> &'static Path {
        Path::new("test.win")
    }

    fn void_sig() -> FunctionSig {
        FunctionSig::default()
    }

    /// Add a user function `name` that calls each of `callees` once.
    fn add_caller(mb: &mut ModuleBuilder, name: &str, callees: &[&str]) {
        let mut fb = FunctionBuilder::new(name, void_sig(), Visibility::Public);
        fb.set_registry(mb.runtime_registry().clone());
        for callee in callees {
            fb.try_call_named(callee, &[], Type::Void).unwrap();
        }
        fb.ret(None);
        mb.add_function(fb.build());
    }

    #[test]
    fn bodyless_call_is_refused_by_name() {
        let mut mb = ModuleBuilder::new("t");
        mb.register_runtime("round".to_string(), void_sig());
        add_caller(&mut mb, "user", &["round"]);
        let err = refuse_unimplemented_runtime_calls(&mb.build(), &HashSet::new(), src())
            .unwrap_err()
            .to_string();
        assert!(err.contains("round (called from user)"), "{err}");
    }

    #[test]
    fn uncalled_bodyless_function_is_accepted() {
        let mut mb = ModuleBuilder::new("t");
        mb.register_runtime("round".to_string(), void_sig());
        add_caller(&mut mb, "user", &[]);
        refuse_unimplemented_runtime_calls(&mb.build(), &HashSet::new(), src()).unwrap();
    }

    #[test]
    fn every_unimplemented_callee_is_named() {
        let mut mb = ModuleBuilder::new("t");
        mb.register_runtime("round".to_string(), void_sig());
        mb.register_runtime("string_pos".to_string(), void_sig());
        add_caller(&mut mb, "user", &["round", "string_pos"]);
        let err = refuse_unimplemented_runtime_calls(&mb.build(), &HashSet::new(), src())
            .unwrap_err()
            .to_string();
        assert!(err.contains("round") && err.contains("string_pos"), "{err}");
    }

    #[test]
    fn ir_body_runtime_stateful_and_declared_functions_are_accepted() {
        let mut mb = ModuleBuilder::new("t");
        let rt_ty = Type::Instance(mb.intern_type("GameRuntime"));
        mb.module_mut().runtime_type_id = Some(match &rt_ty {
            Type::Instance(id) => *id,
            _ => unreachable!(),
        });
        mb.register_runtime("with_body".to_string(), void_sig());
        let stateful = FunctionSig {
            params: vec![rt_ty],
            ..Default::default()
        };
        mb.register_runtime("stateful".to_string(), stateful);
        let declared = mb.register_runtime("declared".to_string(), void_sig());
        mb.module_mut()
            .attach_runtime_body("with_body", &[], Type::Void, |b| {
                b.ret(None);
                Ok(())
            })
            .unwrap();
        // `stateful` takes `_rt`, so the call passes it a runtime value.
        let mut fb = FunctionBuilder::new("user", void_sig(), Visibility::Public);
        fb.set_registry(mb.runtime_registry().clone());
        fb.try_call_named("with_body", &[], Type::Void).unwrap();
        fb.try_call_named("declared", &[], Type::Void).unwrap();
        fb.try_call_named("stateful", &[], Type::Void).unwrap();
        fb.ret(None);
        mb.add_function(fb.build());
        let declared: HashSet<FuncId> = [declared].into_iter().collect();
        refuse_unimplemented_runtime_calls(&mb.build(), &declared, src()).unwrap();
    }

    #[test]
    fn bodyless_call_inside_a_called_runtime_body_is_refused() {
        let mut mb = ModuleBuilder::new("t");
        mb.register_runtime("gone".to_string(), void_sig());
        mb.register_runtime("with_body".to_string(), void_sig());
        let registry = mb.runtime_registry().clone();
        mb.module_mut()
            .attach_runtime_body("with_body", &[], Type::Void, |b| {
                b.set_registry(registry);
                b.try_call_named("gone", &[], Type::Void)?;
                b.ret(None);
                Ok(())
            })
            .unwrap();
        add_caller(&mut mb, "user", &["with_body"]);
        let err = refuse_unimplemented_runtime_calls(&mb.build(), &HashSet::new(), src())
            .unwrap_err()
            .to_string();
        assert!(err.contains("gone (called from with_body)"), "{err}");
    }

    /// Build the module the way `extract` does, minus the data.win-derived parts.
    fn gml_module() -> (Module, HashSet<FuncId>) {
        let mut mb = ModuleBuilder::new("t");
        let rt_type_id = mb.intern_type("GameRuntime");
        let rt_ty = Type::Instance(rt_type_id);
        for (name, sig, aliases) in crate::builtins_generated::gml_builtins() {
            let fid = mb.register_runtime(name.to_string(), sig);
            for alias in aliases {
                // Alias collisions in the generated table are `extract`'s concern, not this check's.
                let _ = mb.module_mut().register_alias(*alias, fid);
            }
        }
        mb.module_mut().runtime_type_id = Some(rt_type_id);
        for name in crate::stateful_funs::STATEFUL_RUNTIME_FUNS.iter() {
            if let Some(&fid) = mb.runtime_registry().get(*name) {
                mb.module_mut().functions[fid]
                    .sig
                    .params
                    .insert(0, rt_ty.clone());
            }
        }
        let mut declared: HashSet<FuncId> =
            crate::register_gml_syscall_intrinsics(mb.module_mut(), rt_ty)
                .into_iter()
                .collect();
        let mut module = mb.build();
        declared.extend(crate::register_gml_backend_primitives(&mut module));
        crate::runtime_bodies::register_runtime_bodies(&mut module).unwrap();
        (module, declared)
    }

    fn call_in_user_function(module: Module, callee: &str) -> Module {
        let mut module = module;
        let mut fb = FunctionBuilder::new("user", void_sig(), Visibility::Public);
        fb.set_registry(module.runtime_registry.clone());
        let ret = module.functions[module.runtime_registry[callee]]
            .sig
            .return_ty
            .clone();
        fb.try_call_named(callee, &[], ret).unwrap();
        fb.ret(None);
        let f = fb.build();
        module.name_table.func_names.push(f.name.clone());
        module.functions.push(f);
        module
    }

    #[test]
    fn deleted_gml_function_bodies_are_refused() {
        for name in [
            "round",
            "string_pos",
            "is_struct",
            "merge_color",
            "color_get_value",
            "color_get_saturation",
            "color_get_hue",
        ] {
            let (module, declared) = gml_module();
            let module = call_in_user_function(module, name);
            let err = refuse_unimplemented_runtime_calls(&module, &declared, src())
                .expect_err(name)
                .to_string();
            assert!(
                err.contains(name) && err.contains("(called from user)"),
                "{err}"
            );
        }
    }

    #[test]
    fn implemented_gml_functions_are_accepted() {
        for name in ["floor", "string_digits_rt", "GameMaker.Instance.getField"] {
            let (module, declared) = gml_module();
            let module = call_in_user_function(module, name);
            refuse_unimplemented_runtime_calls(&module, &declared, src()).expect(name);
        }
    }

    /// Every function the frontend treats as runtime-implemented must have a
    /// `stateful` `function_modules` entry in the runtime package.
    #[test]
    fn stateful_runtime_funs_are_implemented_by_the_runtime_package() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../runtime/gamemaker/ts/runtime.json");
        let json: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        let provided: HashSet<&str> = json["function_modules"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|g| g["stateful"].as_bool() == Some(true))
            .flat_map(|g| g["names"].as_array().unwrap())
            .map(|n| n.as_str().unwrap())
            .collect();
        let registered: HashSet<&str> = crate::builtins_generated::gml_builtins()
            .into_iter()
            .flat_map(|(name, _, aliases)| std::iter::once(name).chain(aliases.iter().copied()))
            .collect();
        let missing: Vec<&&str> = crate::stateful_funs::STATEFUL_RUNTIME_FUNS
            .iter()
            .filter(|n| registered.contains(**n) && !provided.contains(**n))
            .collect();
        assert!(missing.is_empty(), "{missing:?}");
    }
}
