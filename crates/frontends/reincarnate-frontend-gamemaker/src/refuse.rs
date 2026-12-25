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
use reincarnate_core::ir::func::FuncId;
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
    let rt_ty = module.runtime_type_id.map(|id| Type::Instance(id, vec![]));

    let is_implemented = |fid: FuncId| -> bool {
        let f = &module.functions[fid];
        f.inline_hint.has_body()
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
            if module.functions[*func].inline_hint.has_body() {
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
pub(crate) mod tests {
    use super::*;
    use crate::translate::runner::{Platform, Target};
    use datawin::{BytecodeVersion, RuntimeVersion};
    use reincarnate_core::ir::builder::{FunctionBuilder, ModuleBuilder};
    use reincarnate_core::ir::func::Visibility;
    use reincarnate_core::ir::inst::Terminator;
    use reincarnate_core::ir::ty::FunctionSig;

    fn src() -> &'static Path {
        Path::new("test.win")
    }

    fn void_sig() -> FunctionSig {
        FunctionSig::default()
    }

    /// Add a user function `name` that calls each of `callees` once.
    fn add_caller(mb: &mut ModuleBuilder, name: &str, callees: &[&str]) {
        let mut fb = FunctionBuilder::new(name, void_sig(), Visibility::Public, mb.type_vars());
        fb.set_registry(mb.runtime_registry().clone());
        for callee in callees {
            fb.try_call_named(callee, &[], Type::Void).unwrap();
        }
        fb.ret(None);
        mb.add_function(fb.build()).unwrap();
    }

    #[test]
    fn bodyless_call_is_refused_by_name() {
        let mut mb = ModuleBuilder::new("t");
        mb.register_runtime("round".to_string(), void_sig())
            .unwrap();
        add_caller(&mut mb, "user", &["round"]);
        let err = refuse_unimplemented_runtime_calls(&mb.build(), &HashSet::new(), src())
            .unwrap_err()
            .to_string();
        assert!(err.contains("round (called from user)"), "{err}");
    }

    #[test]
    fn uncalled_bodyless_function_is_accepted() {
        let mut mb = ModuleBuilder::new("t");
        mb.register_runtime("round".to_string(), void_sig())
            .unwrap();
        add_caller(&mut mb, "user", &[]);
        refuse_unimplemented_runtime_calls(&mb.build(), &HashSet::new(), src()).unwrap();
    }

    #[test]
    fn every_unimplemented_callee_is_named() {
        let mut mb = ModuleBuilder::new("t");
        mb.register_runtime("round".to_string(), void_sig())
            .unwrap();
        mb.register_runtime("string_pos".to_string(), void_sig())
            .unwrap();
        add_caller(&mut mb, "user", &["round", "string_pos"]);
        let err = refuse_unimplemented_runtime_calls(&mb.build(), &HashSet::new(), src())
            .unwrap_err()
            .to_string();
        assert!(err.contains("round") && err.contains("string_pos"), "{err}");
    }

    #[test]
    fn ir_body_runtime_stateful_and_declared_functions_are_accepted() {
        let mut mb = ModuleBuilder::new("t");
        let rt_ty = Type::Instance(mb.intern_type("GameRuntime"), vec![]);
        mb.module_mut().runtime_type_id = Some(match &rt_ty {
            Type::Instance(id, _) => *id,
            _ => unreachable!(),
        });
        mb.register_runtime("with_body".to_string(), void_sig())
            .unwrap();
        let stateful = FunctionSig {
            params: vec![rt_ty],
            ..Default::default()
        };
        mb.register_runtime("stateful".to_string(), stateful)
            .unwrap();
        let declared = mb
            .register_runtime("declared".to_string(), void_sig())
            .unwrap();
        mb.module_mut()
            .attach_runtime_body("with_body", &[], Type::Void, |b| {
                b.ret(None);
                Ok(())
            })
            .unwrap();
        // `stateful` takes `_rt`, so the call passes it a runtime value.
        let mut fb = FunctionBuilder::new("user", void_sig(), Visibility::Public, mb.type_vars());
        fb.set_registry(mb.runtime_registry().clone());
        fb.try_call_named("with_body", &[], Type::Void).unwrap();
        fb.try_call_named("declared", &[], Type::Void).unwrap();
        fb.try_call_named("stateful", &[], Type::Void).unwrap();
        fb.ret(None);
        mb.add_function(fb.build()).unwrap();
        let declared: HashSet<FuncId> = [declared].into_iter().collect();
        refuse_unimplemented_runtime_calls(&mb.build(), &declared, src()).unwrap();
    }

    #[test]
    fn bodyless_call_inside_a_called_runtime_body_is_refused() {
        let mut mb = ModuleBuilder::new("t");
        mb.register_runtime("gone".to_string(), void_sig()).unwrap();
        mb.register_runtime("with_body".to_string(), void_sig())
            .unwrap();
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

    /// Bytecode 14 was not run, so no body that depends on the runner is attached.
    const UNKNOWN_RUNNER: Target = Target {
        bytecode: BytecodeVersion(14),
        platform: None,
        runtime: Some(RuntimeVersion::new(1, 0, 0, 0)),
    };

    const MEASURED_RUNNER: Target = Target {
        bytecode: BytecodeVersion(17),
        platform: Some(Platform::Windows),
        runtime: Some(RuntimeVersion::new(2024, 13, 1, 242)),
    };

    /// Build the module the way `extract` does, minus the data.win-derived parts.
    pub(crate) fn gml_module() -> (Module, HashSet<FuncId>) {
        gml_module_for(MEASURED_RUNNER)
    }

    pub(crate) fn gml_module_for(target: Target) -> (Module, HashSet<FuncId>) {
        let mut mb = ModuleBuilder::new("t");
        let rt_type_id = mb.intern_type("GameRuntime");
        let rt_ty = Type::Instance(rt_type_id, vec![]);
        crate::register_gml_builtins(&mut mb, rt_type_id).unwrap();
        let mut declared: HashSet<FuncId> =
            crate::register_gml_syscall_intrinsics(mb.module_mut(), rt_ty)
                .unwrap()
                .into_iter()
                .collect();
        crate::register_gml_operator_builtins(mb.module_mut(), Type::Instance(rt_type_id, vec![]))
            .unwrap();
        let mut module = mb.build();
        declared.extend(crate::register_gml_backend_primitives(&mut module).unwrap());
        crate::runtime_bodies::register_runtime_bodies(&mut module, target).unwrap();
        (module, declared)
    }

    fn call_in_user_function(module: Module, callee: &str) -> Module {
        let mut module = module;
        let mut fb =
            FunctionBuilder::new("user", void_sig(), Visibility::Public, &module.type_vars);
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

    fn assert_refused(target: Target, name: &str) {
        let (module, declared) = gml_module_for(target);
        let module = call_in_user_function(module, name);
        let err = refuse_unimplemented_runtime_calls(&module, &declared, src())
            .expect_err(name)
            .to_string();
        assert!(
            err.contains(name) && err.contains("(called from user)"),
            "{err}"
        );
    }

    #[test]
    fn deleted_gml_function_bodies_are_refused() {
        for name in ["is_struct", "is_numeric", "string_byte_at"] {
            assert_refused(UNKNOWN_RUNNER, name);
        }
    }

    /// A function whose behavior depends on the runner has a body for the runners
    /// that were run and is refused for any other.
    #[test]
    fn a_function_of_the_runner_is_refused_when_the_runner_is_not_known() {
        let linux_15 = |build| Target {
            bytecode: BytecodeVersion(15),
            platform: Some(Platform::Linux),
            runtime: Some(RuntimeVersion::new(1, 0, 0, build)),
        };
        for name in ["round", "string_pos", "merge_color", "chr"] {
            assert_refused(UNKNOWN_RUNNER, name);
            assert_refused(
                Target {
                    platform: None,
                    ..linux_15(1763)
                },
                name,
            );
            let (module, declared) = gml_module_for(linux_15(1763));
            let module = call_in_user_function(module, name);
            refuse_unimplemented_runtime_calls(&module, &declared, src()).expect(name);
        }
        // The Linux builds that were run differ in it.
        assert_refused(linux_15(1700), "round");
        // The runner appends a NUL.
        assert_refused(linux_15(1757), "string_copy");
        // Bytecode 17 data says at most the lowest version it can be.
        let windows_17 = |runtime| Target {
            bytecode: BytecodeVersion(17),
            platform: Some(Platform::Windows),
            runtime,
        };
        for unmeasured in [
            None,
            Some(RuntimeVersion::new(2024, 11, 0, 0)),
            Some(RuntimeVersion::new(2024, 8, 1, 218)),
        ] {
            for name in ["round", "abs", "string_delete", "point_direction"] {
                assert_refused(windows_17(unmeasured), name);
            }
        }
        for runtime in crate::translate::runner::WINDOWS_17_RUNTIMES {
            let (module, declared) = gml_module_for(windows_17(Some(runtime.1)));
            let module = call_in_user_function(module, "string_delete");
            refuse_unimplemented_runtime_calls(&module, &declared, src()).unwrap();
        }
    }

    /// An inlined body never meets the type checker as a function, so a body of other types than the
    /// declared ones is not seen there. The ones that disagree take a `Value`, an optional argument or
    /// return a matrix (TODO.md).
    #[test]
    fn bodies_have_the_declared_types() {
        let (module, _) = gml_module();
        let mut disagree: Vec<&str> = Vec::new();
        for func in module.functions.values() {
            if !func.inline_hint.has_body() {
                continue;
            }
            let params: Vec<_> = func.blocks[func.entry]
                .params
                .iter()
                .map(|p| p.ty.clone())
                .collect();
            let returned = func
                .blocks
                .values()
                .filter_map(|block| match &block.terminator {
                    Terminator::Return(value) => Some(value),
                    _ => None,
                })
                .all(|value| {
                    let ty = value.map_or(Type::Void, |v| func.value_types[v].clone());
                    ty == func.sig.return_ty
                });
            if params != func.sig.params || !returned {
                disagree.push(&func.name);
            }
        }
        disagree.sort_unstable();
        assert_eq!(
            disagree,
            [
                "array_contains",
                "array_get_index",
                "array_insert",
                "is_infinity",
                "is_nan",
                "matrix_build"
            ]
        );
    }

    #[test]
    fn implemented_gml_functions_are_accepted() {
        for name in ["floor", "degtorad", "GameMaker.Instance.getField"] {
            let (module, declared) = gml_module();
            let module = call_in_user_function(module, name);
            refuse_unimplemented_runtime_calls(&module, &declared, src()).expect(name);
        }
    }
}
