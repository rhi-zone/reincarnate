//! Stress tests — systematically exercise transform passes on varied IR shapes.
//!
//! These tests generate IR programmatically with varying block counts, instruction
//! mixes, and type combinations, then run each pass and verify:
//! 1. No panics
//! 2. Output is well-formed
//! 3. Passes are idempotent (second run reports no changes)

use crate::entity::EntityRef;
use crate::ir::builder::{FunctionBuilder, ModuleBuilder};
use crate::ir::ty::FunctionSig;
use crate::ir::{FuncId, Module, Type, Visibility};
use crate::pipeline::Transform;
use crate::transforms::util::test_helpers::assert_well_formed;
use crate::transforms::{
    CfgSimplify, ConstantFolding, ConstraintSolveHM, DeadCodeElimination, IntToBoolPromotion,
    Mem2Reg, RedundantCastElimination,
};

/// Arithmetic-compatible types for functions that use `fb.add` / `fb.sub` etc.
///
/// Only includes types handled by `builtin_type_suffix` — Float and Int variants.
/// `Bool`, `String`, and `Value` are not valid arithmetic operand types.
const ARITH_TYPES: &[Type] = &[
    Type::Int(64),
    Type::Int(32),
    Type::Float(64),
    Type::Float(32),
];

/// All concrete types for non-arithmetic tests (cast chains, alloc patterns, etc.).
const TYPES: &[Type] = &[
    Type::Int(64),
    Type::Int(32),
    Type::Float(64),
    Type::Bool,
    Type::String,
];

/// Emit the constant `1` typed `ty`, so `fb.add(x_of_ty, one)` is a well-typed
/// call to the `add_<ty>` builtin.
fn const_one(fb: &mut FunctionBuilder, ty: &Type) -> crate::ir::ValueId {
    match ty {
        Type::Int(bits) => fb.const_int(1, *bits),
        Type::Float(64) => fb.const_float(1.0),
        Type::Float(_) => {
            let one = fb.const_float(1.0);
            fb.coerce(one, ty.clone())
        }
        other => panic!("const_one: not an arithmetic type: {other:?}"),
    }
}

/// Build a linear chain of N blocks, each doing some arithmetic, returning the result.
fn build_linear_chain(n: usize, ty: Type) -> crate::ir::Function {
    let sig = FunctionSig {
        params: vec![ty.clone()],
        return_ty: ty.clone(),
        ..Default::default()
    };
    let mut fb = FunctionBuilder::new("chain", sig, Visibility::Private);
    let mut current = fb.param(0);

    for _ in 0..n {
        let next_block = fb.create_block();
        fb.br(next_block, &[]);
        fb.switch_to_block(next_block);
        let one = const_one(&mut fb, &ty);
        current = fb.add(current, one);
    }

    fb.ret(Some(current));
    fb.build()
}

/// Build a diamond CFG with block params, returning a merge of both branches.
fn build_diamond(ty: Type) -> crate::ir::Function {
    let sig = FunctionSig {
        params: vec![Type::Bool, ty.clone()],
        return_ty: ty.clone(),
        ..Default::default()
    };
    let mut fb = FunctionBuilder::new("diamond", sig, Visibility::Private);
    let cond = fb.param(0);
    let val = fb.param(1);

    let then_b = fb.create_block();
    let else_b = fb.create_block();
    let (merge, merge_params) = fb.create_block_with_params(std::slice::from_ref(&ty));

    fb.br_if(cond, then_b, &[], else_b, &[]);

    fb.switch_to_block(then_b);
    let one = const_one(&mut fb, &ty);
    let sum = fb.add(val, one);
    fb.br(merge, &[sum]);

    fb.switch_to_block(else_b);
    fb.br(merge, &[val]);

    fb.switch_to_block(merge);
    fb.ret(Some(merge_params[0]));

    fb.build()
}

/// Build a simple loop: entry → header(param) → body → header, exit → ret.
fn build_loop(ty: Type) -> crate::ir::Function {
    let sig = FunctionSig {
        params: vec![Type::Bool, ty.clone()],
        return_ty: ty.clone(),
        ..Default::default()
    };
    let mut fb = FunctionBuilder::new("loopy", sig, Visibility::Private);
    let cond = fb.param(0);
    let init = fb.param(1);

    let one_ty = ty.clone();
    let (header, header_params) = fb.create_block_with_params(&[ty]);
    let body = fb.create_block();
    let exit = fb.create_block();

    fb.br(header, &[init]);

    fb.switch_to_block(header);
    fb.br_if(cond, body, &[], exit, &[]);

    fb.switch_to_block(body);
    let one = const_one(&mut fb, &one_ty);
    let next = fb.add(header_params[0], one);
    fb.br(header, &[next]);

    fb.switch_to_block(exit);
    fb.ret(Some(header_params[0]));

    fb.build()
}

/// Build a function with alloc/store/load pattern.
fn build_alloc_pattern(ty: Type) -> crate::ir::Function {
    let sig = FunctionSig {
        params: vec![ty.clone()],
        return_ty: ty.clone(),
        ..Default::default()
    };
    let mut fb = FunctionBuilder::new("alloc_test", sig, Visibility::Private);
    let val = fb.param(0);
    let ptr = fb.alloc(ty.clone());
    fb.store(ptr, val);
    let loaded = fb.load(ptr, ty);
    fb.ret(Some(loaded));
    fb.build()
}

/// Build a function with redundant casts.
fn build_cast_chain(ty: Type) -> crate::ir::Function {
    let sig = FunctionSig {
        params: vec![ty.clone()],
        return_ty: ty.clone(),
        ..Default::default()
    };
    let mut fb = FunctionBuilder::new("cast_chain", sig, Visibility::Private);
    let val = fb.param(0);
    let c1 = fb.cast(val, ty.clone());
    let c2 = fb.coerce(c1, ty.clone());
    let c3 = fb.cast(c2, ty);
    fb.ret(Some(c3));
    fb.build()
}

/// Build a function that returns 0 or 1 (bool-literal-return candidate).
fn build_bool_return() -> crate::ir::Function {
    let sig = FunctionSig {
        params: vec![Type::Bool],
        return_ty: Type::Value,
        ..Default::default()
    };
    let mut fb = FunctionBuilder::new("bool_ret", sig, Visibility::Public);
    let cond = fb.param(0);
    let then_b = fb.create_block();
    let else_b = fb.create_block();
    fb.br_if(cond, then_b, &[], else_b, &[]);

    fb.switch_to_block(then_b);
    let one = fb.const_int(1, 64);
    fb.ret(Some(one));

    fb.switch_to_block(else_b);
    let zero = fb.const_int(0, 64);
    fb.ret(Some(zero));

    fb.build()
}

/// Build a chain of `depth` diamonds one after another (each merge block is
/// the next diamond's branch block) — sequential, not nested.
fn build_diamond_chain(depth: usize) -> crate::ir::Function {
    let sig = FunctionSig {
        params: vec![Type::Bool],
        return_ty: Type::Int(64),
        ..Default::default()
    };
    let mut fb = FunctionBuilder::new("nested", sig, Visibility::Private);
    let cond = fb.param(0);

    // Build a chain of sequential if-else diamonds.
    let mut merge_blocks = Vec::new();

    for _ in 0..depth {
        let then_b = fb.create_block();
        let else_b = fb.create_block();
        let merge = fb.create_block();
        fb.br_if(cond, then_b, &[], else_b, &[]);

        fb.switch_to_block(then_b);
        fb.br(merge, &[]);

        // else block becomes the new "current" for next nesting.
        fb.switch_to_block(else_b);
        fb.br(merge, &[]);

        merge_blocks.push(merge);
        fb.switch_to_block(merge);
    }

    let val = fb.const_int(42, 64);
    fb.ret(Some(val));
    fb.build()
}

/// Apply a pass to a function, check well-formedness, and verify idempotency.
fn stress_pass<T: Transform>(pass: &T, func: crate::ir::Function) {
    let mut mb = ModuleBuilder::new("test");
    mb.add_function(func);
    let module = mb.build();

    // First application.
    let r1 = pass.apply(module, None).unwrap();
    let func1 = &r1.module.functions[FuncId::new(Module::NUM_CORE_BUILTINS)];
    assert_well_formed(func1);

    // Compact to remove dead arena entries before second run.
    let mut module2 = r1.module;
    for func in module2.functions.values_mut() {
        func.compact_insts();
    }

    // Second application — should be idempotent.
    let r2 = pass.apply(module2, None).unwrap();
    assert!(
        !r2.changed,
        "{} not idempotent on stress input",
        pass.name()
    );
    assert_well_formed(&r2.module.functions[FuncId::new(Module::NUM_CORE_BUILTINS)]);
}

/// Apply a pass to a module with two functions (needed for ConstraintSolve).
fn stress_pass_module<T: Transform>(
    pass: &T,
    func1: crate::ir::Function,
    func2: crate::ir::Function,
) {
    let mut mb = ModuleBuilder::new("test");
    mb.add_function(func1);
    mb.add_function(func2);
    let module = mb.build();

    let r1 = pass.apply(module, None).unwrap();
    for func in r1.module.functions.values() {
        assert_well_formed(func);
    }

    let mut module2 = r1.module;
    for func in module2.functions.values_mut() {
        func.compact_insts();
    }

    let r2 = pass.apply(module2, None).unwrap();
    assert!(
        !r2.changed,
        "{} not idempotent on stress input",
        pass.name()
    );
}

// ---- ConstantFolding stress tests ----

#[test]
fn stress_const_fold_linear_chains() {
    let pass = ConstantFolding;
    for n in [1, 5, 10, 20] {
        for ty in ARITH_TYPES {
            stress_pass(&pass, build_linear_chain(n, ty.clone()));
        }
    }
}

#[test]
fn stress_const_fold_diamonds() {
    let pass = ConstantFolding;
    for ty in ARITH_TYPES {
        stress_pass(&pass, build_diamond(ty.clone()));
    }
}

#[test]
fn stress_const_fold_nested() {
    let pass = ConstantFolding;
    for depth in [1, 3, 5, 10] {
        stress_pass(&pass, build_diamond_chain(depth));
    }
}

// ---- CfgSimplify stress tests ----

#[test]
fn stress_cfg_simplify_linear_chains() {
    let pass = CfgSimplify;
    for n in [1, 5, 10, 20] {
        for ty in ARITH_TYPES {
            stress_pass(&pass, build_linear_chain(n, ty.clone()));
        }
    }
}

#[test]
fn stress_cfg_simplify_nested() {
    let pass = CfgSimplify;
    for depth in [1, 3, 5, 10] {
        stress_pass(&pass, build_diamond_chain(depth));
    }
}

// ---- DCE stress tests ----

#[test]
fn stress_dce_linear_chains() {
    let pass = DeadCodeElimination;
    for n in [1, 5, 10, 20] {
        for ty in ARITH_TYPES {
            stress_pass(&pass, build_linear_chain(n, ty.clone()));
        }
    }
}

#[test]
fn stress_dce_loops() {
    let pass = DeadCodeElimination;
    for ty in ARITH_TYPES {
        stress_pass(&pass, build_loop(ty.clone()));
    }
}

// ---- Mem2Reg stress tests ----

#[test]
fn stress_mem2reg_alloc_patterns() {
    let pass = Mem2Reg;
    for ty in TYPES {
        stress_pass(&pass, build_alloc_pattern(ty.clone()));
    }
}

// ---- ConstraintSolveHM stress tests ----

#[test]
fn stress_constraint_solve_hm_varied_shapes() {
    let pass = ConstraintSolveHM;
    for ty in ARITH_TYPES {
        stress_pass(&pass, build_linear_chain(3, ty.clone()));
        stress_pass(&pass, build_diamond(ty.clone()));
        stress_pass(&pass, build_loop(ty.clone()));
    }
    for ty in TYPES {
        stress_pass(&pass, build_cast_chain(ty.clone()));
    }
}

#[test]
fn stress_constraint_solve_hm_multi_function() {
    let pass = ConstraintSolveHM;
    for ty in ARITH_TYPES {
        stress_pass_module(
            &pass,
            build_linear_chain(3, ty.clone()),
            build_diamond(ty.clone()),
        );
    }
}

// ---- RedundantCastElim stress tests ----

#[test]
fn stress_red_cast_elim_cast_chains() {
    let pass = RedundantCastElimination;
    for ty in TYPES {
        stress_pass(&pass, build_cast_chain(ty.clone()));
    }
}

// ---- IntToBoolPromotion stress tests ----

#[test]
fn stress_int_to_bool_promotion() {
    let pass = IntToBoolPromotion;
    stress_pass(&pass, build_bool_return());
    // Non-bool functions: no panic, well-formed, idempotent.
    for ty in ARITH_TYPES {
        stress_pass(&pass, build_linear_chain(3, ty.clone()));
    }
}

// ---- Full pipeline stress ----

#[test]
fn stress_full_pipeline_varied_shapes() {
    use crate::pipeline::PassConfig;
    use crate::transforms::build_pipeline;

    let config = PassConfig::default();
    let shapes: Vec<crate::ir::Function> = vec![
        build_linear_chain(1, Type::Int(64)),
        build_linear_chain(10, Type::Int(32)),
        build_diamond(Type::Int(64)),
        build_diamond(Type::Float(64)),
        build_loop(Type::Int(64)),
        build_loop(Type::Float(64)),
        build_alloc_pattern(Type::Int(64)),
        build_cast_chain(Type::Bool),
        build_bool_return(),
        build_diamond_chain(5),
    ];

    for func in shapes {
        let mut mb = ModuleBuilder::new("test");
        mb.add_function(func);
        let module = mb.build();

        let pipeline = build_pipeline(&config);
        let result = pipeline.run(module).unwrap();
        let func = &result.functions[FuncId::new(Module::NUM_CORE_BUILTINS)];
        assert_well_formed(func);
    }
}
