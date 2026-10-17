use std::collections::HashSet;

use crate::error::CoreError;
use crate::ir::{FuncId, Module, Op};
use crate::pipeline::{Transform, TransformResult};

/// Coroutine lowering transform.
///
/// There is no state-machine lowering: every function carrying coroutine
/// metadata is refused with [`CoreError::UnsupportedLowering`] naming it.
/// A previous lowering split blocks at yields and emitted a resume function,
/// but a block ending in a yield was emitted as "set `__done`, return null"
/// rather than as a yield, so it was removed instead of kept wrong. Callers'
/// `CoroutineCreate`/`CoroutineResume` ops are likewise never rewritten, so
/// clearing the coroutine flag on a yield-free coroutine would leave them
/// pointing at an ordinary function.
pub struct CoroutineLowering;

impl Transform for CoroutineLowering {
    fn name(&self) -> &str {
        "coroutine-lowering"
    }

    fn apply(
        &self,
        module: Module,
        dirty: Option<&HashSet<FuncId>>,
    ) -> Result<TransformResult, CoreError> {
        for (func_id, func) in module.functions.iter() {
            if func.coroutine.is_none() || dirty.is_some_and(|d| !d.contains(&func_id)) {
                continue;
            }
            let yields = func
                .blocks
                .values()
                .flat_map(|b| b.insts.iter())
                .filter(|&&i| matches!(func.insts[i].op, Op::Yield(_)))
                .count();
            return Err(CoreError::UnsupportedLowering {
                function: module.func_name(func_id).to_string(),
                message: format!(
                    "coroutine lowering is not implemented ({yields} yield op(s)); \
                     refusing rather than emitting a state machine"
                ),
            });
        }
        Ok(TransformResult {
            module,
            changed: false,
            changed_funcs: HashSet::new(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::builder::{FunctionBuilder, ModuleBuilder};
    use crate::ir::coroutine::CoroutineInfo;
    use crate::ir::ty::FunctionSig;
    use crate::ir::TypeVarAllocator;
    use crate::ir::{Type, Visibility};

    fn coroutine_module(yields: usize) -> Module {
        let sig = FunctionSig {
            params: vec![],
            return_ty: Type::Void,
            ..Default::default()
        };
        let mut fb = FunctionBuilder::new("gen", sig, Visibility::Public, &TypeVarAllocator::new());
        for i in 0..yields {
            let v = fb.const_int(i as i64, 64);
            let _ = fb.yield_(Some(v), Type::Value);
        }
        fb.ret(None);
        let mut func = fb.build();
        func.coroutine = Some(CoroutineInfo {
            yield_ty: Type::Int(64),
            return_ty: Type::Void,
        });
        let mut mb = ModuleBuilder::new("test");
        mb.add_function(func).unwrap();
        mb.build()
    }

    #[test]
    fn coroutine_with_yields_is_refused_by_name() {
        match CoroutineLowering.apply(coroutine_module(2), None) {
            Err(CoreError::UnsupportedLowering { function, .. }) => assert_eq!(function, "gen"),
            _ => panic!("expected UnsupportedLowering"),
        }
    }

    #[test]
    fn coroutine_without_yields_is_refused() {
        assert!(matches!(
            CoroutineLowering.apply(coroutine_module(0), None),
            Err(CoreError::UnsupportedLowering { .. })
        ));
    }

    #[test]
    fn non_coroutine_unchanged() {
        let sig = FunctionSig {
            params: vec![],
            return_ty: Type::Void,
            ..Default::default()
        };
        let mut fb =
            FunctionBuilder::new("normal", sig, Visibility::Private, &TypeVarAllocator::new());
        fb.ret(None);
        let mut mb = ModuleBuilder::new("test");
        mb.add_function(fb.build()).unwrap();
        let result = CoroutineLowering.apply(mb.build(), None).unwrap();
        assert!(!result.changed);
    }
}
