//! Cross-pass interaction tests — verify that passes compose correctly.

use crate::entity::EntityRef;
use crate::ir::builder::{FunctionBuilder, ModuleBuilder};
use crate::ir::ty::FunctionSig;
use crate::ir::TypeVarAllocator;
use crate::ir::{FuncId, Module, Op, Type, Visibility};
use crate::pipeline::{PassConfig, Transform};
use crate::transforms::util::test_helpers::assert_well_formed;
use crate::transforms::{CfgSimplify, ConstantFolding, DeadCodeElimination, Mem2Reg};

/// ConstantFolding folds `1 + 2` → `3`, leaving the original Const(1) and Const(2)
/// dead. DCE should remove them.
#[test]
fn const_fold_then_dce() {
    let sig = FunctionSig {
        params: vec![],
        return_ty: Type::Float(64),
        ..Default::default()
    };
    let mut fb = FunctionBuilder::new("test", sig, Visibility::Private, &TypeVarAllocator::new());
    let a = fb.const_float(1.0);
    let b = fb.const_float(2.0);
    let sum = fb.add(a, b).unwrap();
    fb.ret(Some(sum));
    let func = fb.build();

    let mut mb = ModuleBuilder::new("test");
    mb.add_function(func).unwrap();
    let module = mb.build();

    // Fold constants.
    let r1 = ConstantFolding.apply(module, None).unwrap();
    assert!(r1.changed, "should fold 1+2");

    // The original Const(1) and Const(2) are now dead. DCE removes them.
    let r2 = DeadCodeElimination.apply(r1.module, None).unwrap();
    assert!(r2.changed, "DCE should remove dead constants after folding");

    let func = &r2.module.functions[FuncId::new(Module::NUM_CORE_BUILTINS)];
    assert_well_formed(func);

    // Only the folded Const(3) and Return should remain.
    let live_ops: Vec<_> = func.blocks[func.entry]
        .insts
        .iter()
        .map(|&id| &func.insts[id].op)
        .collect();
    assert!(
        live_ops
            .iter()
            .filter(|op| matches!(op, Op::Const(_)))
            .count()
            <= 1,
        "at most one constant should survive after fold+DCE"
    );
}

/// Mem2Reg promotes alloc/store/load to SSA values, substituting loads with
/// the stored value directly. DCE then cleans up dead instructions.
/// Note: Store is a side-effect in DCE and stays; pipeline compaction handles cleanup.
#[test]
fn mem2reg_then_dce() {
    let sig = FunctionSig {
        params: vec![],
        return_ty: Type::Float(64),
        ..Default::default()
    };
    let mut fb = FunctionBuilder::new("test", sig, Visibility::Private, &TypeVarAllocator::new());
    let ptr = fb.alloc(Type::Float(64));
    let val = fb.const_float(42.0);
    fb.store(ptr, val);
    let loaded = fb.load(ptr, Type::Float(64));
    // Add a dead intermediate so DCE has something to remove.
    let dead = fb.const_float(999.0);
    let _dead_add = fb.add(dead, dead).unwrap();
    fb.ret(Some(loaded));
    let func = fb.build();

    let mut mb = ModuleBuilder::new("test");
    mb.add_function(func).unwrap();
    let module = mb.build();

    // Mem2Reg promotes to SSA (Load substituted with stored value, removed from blocks).
    let r1 = Mem2Reg.apply(module, None).unwrap();
    assert!(r1.changed);
    let func = &r1.module.functions[FuncId::new(Module::NUM_CORE_BUILTINS)];
    // Check block-owned instructions (not the full arena, which retains dead entries).
    let has_load = func.blocks.values().any(|b| {
        b.insts
            .iter()
            .any(|&id| matches!(func.insts[id].op, Op::Load(_)))
    });
    assert!(
        !has_load,
        "Load should be removed from blocks after mem2reg"
    );

    // DCE removes the dead constant and add.
    let r2 = DeadCodeElimination.apply(r1.module, None).unwrap();
    assert!(r2.changed, "DCE should remove dead ops after mem2reg");

    let func = &r2.module.functions[FuncId::new(Module::NUM_CORE_BUILTINS)];
    assert_well_formed(func);
}

/// CfgSimplify merges empty forwarding blocks, enabling Mem2Reg to see a
/// simpler CFG and promote allocs.
#[test]
fn cfg_simplify_then_mem2reg() {
    let sig = FunctionSig {
        params: vec![],
        return_ty: Type::Int(64),
        ..Default::default()
    };
    let mut fb = FunctionBuilder::new("test", sig, Visibility::Private, &TypeVarAllocator::new());
    let ptr = fb.alloc(Type::Int(64));
    let val = fb.const_int(99, 64);
    fb.store(ptr, val);

    // Create an empty forwarding block.
    let mid = fb.create_block();
    let exit = fb.create_block();
    fb.br(mid, &[]).unwrap();

    fb.switch_to_block(mid);
    fb.br(exit, &[]).unwrap();

    fb.switch_to_block(exit);
    let loaded = fb.load(ptr, Type::Int(64));
    fb.ret(Some(loaded));
    let func = fb.build();

    let mut mb = ModuleBuilder::new("test");
    mb.add_function(func).unwrap();
    let module = mb.build();

    // Simplify CFG first.
    let r1 = CfgSimplify.apply(module, None).unwrap();
    assert!(r1.changed, "should merge empty forwarding block");

    // Now Mem2Reg on the simplified CFG.
    let r2 = Mem2Reg.apply(r1.module, None).unwrap();
    assert!(
        r2.changed,
        "mem2reg should promote after CFG simplification"
    );

    let func = &r2.module.functions[FuncId::new(Module::NUM_CORE_BUILTINS)];
    assert_well_formed(func);
}

/// Full pipeline on a multi-block function — verify well-formedness of output.
#[test]
fn full_pipeline_well_formed() {
    let sig = FunctionSig {
        params: vec![Type::Bool],
        return_ty: Type::Value,
        ..Default::default()
    };
    let mut fb = FunctionBuilder::new("test", sig, Visibility::Public, &TypeVarAllocator::new());
    let cond = fb.param(0);
    let ptr = fb.alloc(Type::Float(64));

    // Constant arithmetic that can be folded.
    let a = fb.const_float(10.0);
    let b = fb.const_float(20.0);
    let sum = fb.add(a, b).unwrap();
    fb.store(ptr, sum);

    let then_b = fb.create_block();
    let else_b = fb.create_block();
    let merge = fb.create_block();

    fb.br_if(cond, then_b, &[], else_b, &[]).unwrap();

    fb.switch_to_block(then_b);
    let val_t = fb.const_float(1.0);
    fb.store(ptr, val_t);
    fb.br(merge, &[]).unwrap();

    fb.switch_to_block(else_b);
    let val_f = fb.const_float(0.0);
    fb.store(ptr, val_f);
    fb.br(merge, &[]).unwrap();

    fb.switch_to_block(merge);
    let loaded = fb.load(ptr, Type::Float(64));
    fb.ret(Some(loaded));
    let func = fb.build();

    let mut mb = ModuleBuilder::new("test");
    mb.add_function(func).unwrap();
    let module = mb.build();

    let config = PassConfig::default();
    let pipeline = super::build_pipeline(&config).unwrap();
    let result = pipeline.run(module).unwrap();

    let func = &result.functions[FuncId::new(Module::NUM_CORE_BUILTINS)];
    assert_well_formed(func);
}

/// Full pipeline applied twice — second run should produce no changes.
#[test]
fn full_pipeline_idempotent() {
    let sig = FunctionSig {
        params: vec![Type::Bool],
        return_ty: Type::Value,
        ..Default::default()
    };
    let mut fb = FunctionBuilder::new("test", sig, Visibility::Public, &TypeVarAllocator::new());
    let cond = fb.param(0);
    let then_b = fb.create_block();
    let else_b = fb.create_block();

    fb.br_if(cond, then_b, &[], else_b, &[]).unwrap();

    fb.switch_to_block(then_b);
    let one = fb.const_int(1, 64);
    fb.ret(Some(one));

    fb.switch_to_block(else_b);
    let zero = fb.const_int(0, 64);
    fb.ret(Some(zero));

    let func = fb.build();

    let mut mb = ModuleBuilder::new("test");
    mb.add_function(func).unwrap();
    let module = mb.build();

    let config = PassConfig::default();

    // First run.
    let pipeline1 = super::build_pipeline(&config).unwrap();
    let result1 = pipeline1.run(module).unwrap();
    let func1 = &result1.functions[FuncId::new(Module::NUM_CORE_BUILTINS)];
    assert_well_formed(func1);
    let printed1 = format!("{func1}");

    // Second run on the already-optimized module.
    let pipeline2 = super::build_pipeline(&config).unwrap();
    let result2 = pipeline2.run(result1).unwrap();
    let func2 = &result2.functions[FuncId::new(Module::NUM_CORE_BUILTINS)];
    assert_well_formed(func2);
    assert_eq!(
        printed1,
        format!("{func2}"),
        "second pipeline run changed the function"
    );
}
