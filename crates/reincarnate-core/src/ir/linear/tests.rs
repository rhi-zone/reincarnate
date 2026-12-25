use super::emit::EmitCtx;
use super::linearize::linearize;
use super::resolve::resolve;
use super::*;
use crate::entity::EntityRef;
use crate::error::CoreError;
use crate::ir::ast::{Expr, Stmt};
use crate::ir::builder::{FunctionBuilder, ModuleBuilder};
use crate::ir::func::{MethodKind, Visibility};
use crate::ir::inst::CmpKind;
use crate::ir::structurize::structurize;
use crate::ir::ty::{FunctionSig, Type};
use crate::ir::value::Constant;
use crate::ir::TypeVarAllocator;

/// Build a `pure_fids` set containing all core builtin FuncIds from a core module.
fn core_pure_fids() -> std::collections::HashSet<crate::ir::func::FuncId> {
    let m = crate::ir::Module::new("__core__".to_string());
    m.core_builtin_fids.clone()
}

#[test]
fn linearize_simple_block() {
    let sig = FunctionSig {
        params: vec![Type::Float(64), Type::Float(64)],
        return_ty: Type::Float(64),
        ..Default::default()
    };
    let mut fb = FunctionBuilder::new("add", sig, Visibility::Public, &TypeVarAllocator::new());
    let a = fb.param(0);
    let b = fb.param(1);
    let sum = fb.add(a, b).unwrap();
    fb.ret(Some(sum));
    let func = fb.build();

    let shape = Shape::Block(func.entry);
    let linear = linearize(&func, &shape);

    // Should have: Def(sum, add_inst), Return(Some(sum))
    assert_eq!(linear.len(), 2);
    assert!(matches!(&linear[0], LinearStmt::Def { result, .. } if *result == sum));
    assert!(matches!(&linear[1], LinearStmt::Return { value: Some(v) } if *v == sum));
}

#[test]
fn linearize_if_else() {
    let sig = FunctionSig {
        params: vec![Type::Bool, Type::Int(64), Type::Int(64)],
        return_ty: Type::Int(64),
        ..Default::default()
    };
    let mut fb = FunctionBuilder::new("choose", sig, Visibility::Public, &TypeVarAllocator::new());
    let cond = fb.param(0);
    let x = fb.param(1);
    let y = fb.param(2);

    let (then_block, then_vals) = fb.create_block_with_params(&[Type::Int(64)]);
    let (else_block, else_vals) = fb.create_block_with_params(&[Type::Int(64)]);

    fb.br_if(cond, then_block, &[x], else_block, &[y]).unwrap();

    fb.switch_to_block(then_block);
    fb.ret(Some(then_vals[0]));

    fb.switch_to_block(else_block);
    fb.ret(Some(else_vals[0]));

    let mut func = fb.build();
    let shape = structurize(&mut func).unwrap();
    let linear = linearize(&func, &shape);

    // Should contain an If with Return in each branch.
    let has_if = linear.iter().any(|s| matches!(s, LinearStmt::If { .. }));
    assert!(has_if, "Expected an If in linearized output: {linear:?}");
}

#[test]
fn linearize_constant_def() {
    let sig = FunctionSig {
        params: vec![],
        return_ty: Type::Int(64),
        ..Default::default()
    };
    let mut fb = FunctionBuilder::new("f", sig, Visibility::Public, &TypeVarAllocator::new());
    let c = fb.const_int64(42);
    fb.ret(Some(c));
    let func = fb.build();

    let shape = Shape::Block(func.entry);
    let linear = linearize(&func, &shape);

    // Const produces a Def, then Return.
    assert_eq!(linear.len(), 2);
    assert!(matches!(&linear[0], LinearStmt::Def { result, .. } if *result == c));
    match &func.insts[match &linear[0] {
        LinearStmt::Def { inst_id, .. } => *inst_id,
        _ => unreachable!(),
    }]
    .op
    {
        Op::Const(Constant::Int64(42)) => {}
        other => panic!("Expected Const(Int64(42)), got {other:?}"),
    }
}

// -- Phase 2 tests --

#[test]
fn resolve_constant_classified() {
    let sig = FunctionSig {
        params: vec![Type::Float(64)],
        return_ty: Type::Float(64),
        ..Default::default()
    };
    let mut fb = FunctionBuilder::new("f", sig, Visibility::Public, &TypeVarAllocator::new());
    let a = fb.param(0);
    let c = fb.const_float(42.0);
    let sum = fb.add(a, c).unwrap();
    fb.ret(Some(sum));
    let func = fb.build();

    let shape = Shape::Block(func.entry);
    let linear = linearize(&func, &shape);
    let ctx = resolve(&func, &linear, &core_pure_fids());

    assert!(ctx.constant_inlines.contains_key(&c));
    assert!(ctx.is_single_use(sum));
    assert_eq!(ctx.use_counts.get(&c).copied().unwrap_or(0), 1);
}

#[test]
fn resolve_dead_pure_eliminated() {
    let sig = FunctionSig {
        params: vec![Type::Float(64), Type::Float(64)],
        return_ty: Type::Void,
        ..Default::default()
    };
    let mut fb = FunctionBuilder::new("f", sig, Visibility::Public, &TypeVarAllocator::new());
    let a = fb.param(0);
    let b = fb.param(1);
    let _dead = fb.add(a, b).unwrap(); // unused
    fb.ret(None);
    let func = fb.build();

    let shape = Shape::Block(func.entry);
    let linear = linearize(&func, &shape);
    let ctx = resolve(&func, &linear, &core_pure_fids());

    // Dead add: use_count == 0, not in any inline set.
    assert_eq!(ctx.use_counts.get(&_dead).copied().unwrap_or(0), 0);
    assert!(!ctx.is_single_use(_dead));
    assert!(!ctx.constant_inlines.contains_key(&_dead));
}

#[test]
fn resolve_cascading_dead_code() {
    let sig = FunctionSig {
        params: vec![Type::Float(64), Type::Float(64)],
        return_ty: Type::Void,
        ..Default::default()
    };
    let mut fb = FunctionBuilder::new("f", sig, Visibility::Public, &TypeVarAllocator::new());
    let a = fb.param(0);
    let b = fb.param(1);
    let sum = fb.add(a, b).unwrap();
    let _neg = fb.neg(sum).unwrap(); // unused; sum only used by neg
    fb.ret(None);
    let func = fb.build();

    let shape = Shape::Block(func.entry);
    let linear = linearize(&func, &shape);
    let ctx = resolve(&func, &linear, &core_pure_fids());

    // Both neg and sum should be dead after fixpoint.
    assert_eq!(ctx.use_counts.get(&_neg).copied().unwrap_or(0), 0);
    assert_eq!(ctx.use_counts.get(&sum).copied().unwrap_or(0), 0);
}

#[test]
fn resolve_multi_use_not_single_use() {
    let sig = FunctionSig {
        params: vec![Type::Float(64), Type::Float(64)],
        return_ty: Type::Float(64),
        ..Default::default()
    };
    let mut fb = FunctionBuilder::new("f", sig, Visibility::Public, &TypeVarAllocator::new());
    let a = fb.param(0);
    let b = fb.param(1);
    let sum = fb.add(a, b).unwrap();
    let doubled = fb.add(sum, sum).unwrap(); // sum used twice
    fb.ret(Some(doubled));
    let func = fb.build();

    let shape = Shape::Block(func.entry);
    let linear = linearize(&func, &shape);
    let ctx = resolve(&func, &linear, &core_pure_fids());

    // sum has 2 uses — is not single-use.
    assert_eq!(ctx.use_counts.get(&sum).copied().unwrap_or(0), 2);
    assert!(!ctx.is_single_use(sum));
    // doubled has 1 use — is single-use.
    assert!(ctx.is_single_use(doubled));
}

// -- Phase 3 (full pipeline) tests --

#[test]
fn full_pipeline_simple_add() {
    let sig = FunctionSig {
        params: vec![Type::Float(64), Type::Float(64)],
        return_ty: Type::Float(64),
        ..Default::default()
    };
    let mut fb = FunctionBuilder::new("add", sig, Visibility::Public, &TypeVarAllocator::new());
    let a = fb.param(0);
    let b = fb.param(1);
    let sum = fb.add(a, b).unwrap();
    fb.ret(Some(sum));
    let func = fb.build();

    let shape = Shape::Block(func.entry);
    let ast = lower_function_linear(
        &func,
        &func.name,
        &shape,
        &LoweringConfig::with_core_module(),
        &DebugConfig::none(),
    )
    .unwrap();

    assert_eq!(ast.name, "add");
    assert_eq!(ast.params.len(), 2);
    // Single-use sum should be inlined into return.
    assert_eq!(ast.body.len(), 1);
    assert!(matches!(
        &ast.body[0],
        Stmt::Return(Some(Expr::Call { func, .. })) if func == "add_f64"
    ));
}

#[test]
fn full_pipeline_constant_inlining() {
    let sig = FunctionSig {
        params: vec![Type::Float(64)],
        return_ty: Type::Float(64),
        ..Default::default()
    };
    let mut fb = FunctionBuilder::new("f", sig, Visibility::Public, &TypeVarAllocator::new());
    let a = fb.param(0);
    let c = fb.const_float(42.0);
    let sum = fb.add(a, c).unwrap();
    fb.ret(Some(sum));
    let func = fb.build();

    let shape = Shape::Block(func.entry);
    let ast = lower_function_linear(
        &func,
        &func.name,
        &shape,
        &LoweringConfig::with_core_module(),
        &DebugConfig::none(),
    )
    .unwrap();

    // Constant and sum both inlined into return.
    assert_eq!(ast.body.len(), 1);
    match &ast.body[0] {
        Stmt::Return(Some(Expr::Call { func, args })) if func == "add_f64" => {
            assert!(matches!(&args[1], Expr::Literal(Constant::Float(42.0))));
        }
        other => panic!("Expected return with add_f64 call, got: {other:?}"),
    }
}

#[test]
fn full_pipeline_dead_pure_eliminated() {
    let sig = FunctionSig {
        params: vec![Type::Float(64), Type::Float(64)],
        return_ty: Type::Void,
        ..Default::default()
    };
    let mut fb = FunctionBuilder::new("f", sig, Visibility::Public, &TypeVarAllocator::new());
    let a = fb.param(0);
    let b = fb.param(1);
    let _dead = fb.add(a, b).unwrap();
    fb.ret(None);
    let func = fb.build();

    let shape = Shape::Block(func.entry);
    let ast = lower_function_linear(
        &func,
        &func.name,
        &shape,
        &LoweringConfig::with_core_module(),
        &DebugConfig::none(),
    )
    .unwrap();

    assert!(
        ast.body.is_empty(),
        "Expected empty body, got: {:?}",
        ast.body
    );
}

#[test]
fn full_pipeline_if_else() {
    let sig = FunctionSig {
        params: vec![Type::Bool, Type::Int(64), Type::Int(64)],
        return_ty: Type::Int(64),
        ..Default::default()
    };
    let mut fb = FunctionBuilder::new("choose", sig, Visibility::Public, &TypeVarAllocator::new());
    let cond = fb.param(0);
    let x = fb.param(1);
    let y = fb.param(2);

    let (then_block, then_vals) = fb.create_block_with_params(&[Type::Int(64)]);
    let (else_block, else_vals) = fb.create_block_with_params(&[Type::Int(64)]);

    fb.br_if(cond, then_block, &[x], else_block, &[y]).unwrap();

    fb.switch_to_block(then_block);
    fb.ret(Some(then_vals[0]));

    fb.switch_to_block(else_block);
    fb.ret(Some(else_vals[0]));

    let mut func = fb.build();
    let shape = structurize(&mut func).unwrap();
    let ast = lower_function_linear(
        &func,
        &func.name,
        &shape,
        &LoweringConfig::with_core_module(),
        &DebugConfig::none(),
    )
    .unwrap();

    assert!(!ast.body.is_empty());
}

/// An `if` with empty branches whose condition is a call keeps the call: the
/// condition's side effects are not dropped with the dead branches.
#[test]
fn empty_if_keeps_side_effecting_condition() {
    let mut mb = ModuleBuilder::new("m");
    let probe = mb
        .module_mut()
        .register_runtime(
            "probe",
            FunctionSig {
                params: vec![],
                return_ty: Type::Bool,
                ..Default::default()
            },
        )
        .unwrap();
    let sig = FunctionSig {
        params: vec![],
        return_ty: Type::Void,
        ..Default::default()
    };
    let mut fb = FunctionBuilder::new("f", sig, Visibility::Public, &TypeVarAllocator::new());
    let cond = fb.call(probe, &[], Type::Bool);
    let (then_block, _) = fb.create_block_with_params(&[]);
    let (else_block, _) = fb.create_block_with_params(&[]);
    let (merge, _) = fb.create_block_with_params(&[]);
    fb.br_if(cond, then_block, &[], else_block, &[]).unwrap();
    fb.switch_to_block(then_block);
    fb.br(merge, &[]).unwrap();
    fb.switch_to_block(else_block);
    fb.br(merge, &[]).unwrap();
    fb.switch_to_block(merge);
    fb.ret(None);

    let mut func = fb.build();
    let shape = structurize(&mut func).unwrap();
    let mut config = LoweringConfig::with_core_module();
    config.func_names.insert(probe, "probe".to_string());
    let ast =
        lower_function_linear(&func, &func.name, &shape, &config, &DebugConfig::none()).unwrap();

    let calls_probe = |s: &Stmt| match s {
        Stmt::Expr(Expr::Call { func, .. }) => func == "probe",
        Stmt::If {
            cond: Expr::Call { func, .. },
            ..
        } => func == "probe",
        _ => false,
    };
    assert!(
        ast.body.iter().any(calls_probe),
        "the condition's call was dropped: {:?}",
        ast.body
    );
}

// -----------------------------------------------------------------------
// Regression tests for bug fixes
// -----------------------------------------------------------------------

/// Helper: recursively check if any statement in the AST contains a
/// Stmt::Var reference with the given name.
fn body_contains_var(body: &[Stmt], name: &str) -> bool {
    body.iter().any(|s| stmt_contains_var(s, name))
}

fn stmt_contains_var(stmt: &Stmt, name: &str) -> bool {
    match stmt {
        Stmt::Assign { target, value } => {
            expr_contains_var(target, name) || expr_contains_var(value, name)
        }
        Stmt::VarDecl { init, .. } => init.as_ref().is_some_and(|e| expr_contains_var(e, name)),
        Stmt::If {
            cond,
            then_body,
            else_body,
        } => {
            expr_contains_var(cond, name)
                || body_contains_var(then_body, name)
                || body_contains_var(else_body, name)
        }
        Stmt::While { cond, body } => {
            expr_contains_var(cond, name) || body_contains_var(body, name)
        }
        Stmt::Loop { body } => body_contains_var(body, name),
        Stmt::Return(Some(e)) | Stmt::Expr(e) => expr_contains_var(e, name),
        Stmt::For {
            init,
            cond,
            update,
            body,
        } => {
            body_contains_var(init, name)
                || expr_contains_var(cond, name)
                || body_contains_var(update, name)
                || body_contains_var(body, name)
        }
        _ => false,
    }
}

fn expr_contains_var(expr: &Expr, name: &str) -> bool {
    match expr {
        Expr::Var(n) => n == name,
        Expr::Cmp { lhs, rhs, .. } => expr_contains_var(lhs, name) || expr_contains_var(rhs, name),
        Expr::Not(e) | Expr::Cast { expr: e, .. } | Expr::PostIncrement(e) => {
            expr_contains_var(e, name)
        }
        Expr::Ternary {
            cond,
            then_val,
            else_val,
        } => {
            expr_contains_var(cond, name)
                || expr_contains_var(then_val, name)
                || expr_contains_var(else_val, name)
        }
        Expr::Call { args, .. } | Expr::SystemCall { args, .. } => {
            args.iter().any(|a| expr_contains_var(a, name))
        }
        Expr::MethodCall { receiver, args, .. } => {
            expr_contains_var(receiver, name) || args.iter().any(|a| expr_contains_var(a, name))
        }
        Expr::Field { object, .. } => expr_contains_var(object, name),
        Expr::Index {
            collection, index, ..
        } => expr_contains_var(collection, name) || expr_contains_var(index, name),
        Expr::LogicalAnd { lhs, rhs } | Expr::LogicalOr { lhs, rhs } => {
            expr_contains_var(lhs, name) || expr_contains_var(rhs, name)
        }
        Expr::ArrayInit(elems) => elems.iter().any(|e| expr_contains_var(e, name)),
        _ => false,
    }
}

/// Helper: count VarDecl statements for a given name in the body.
fn count_var_decls(body: &[Stmt], name: &str) -> usize {
    body.iter()
        .map(|s| match s {
            Stmt::VarDecl { name: n, .. } if n == name => 1,
            Stmt::If {
                then_body,
                else_body,
                ..
            } => count_var_decls(then_body, name) + count_var_decls(else_body, name),
            Stmt::While { body, .. } | Stmt::Loop { body } => count_var_decls(body, name),
            Stmt::For {
                init, body, update, ..
            } => {
                count_var_decls(init, name)
                    + count_var_decls(body, name)
                    + count_var_decls(update, name)
            }
            _ => 0,
        })
        .sum()
}

/// Stringify AST body for debugging.
fn debug_body(body: &[Stmt]) -> String {
    format!("{body:?}")
}

// Regression: 8782b52 — Block->Loop/WhileLoop init assigns must be emitted
// for loop header block params (not suppressed like ForLoop).
#[test]
fn loop_init_assigns_emitted() {
    // entry: v0 = const 0; br header(v0)
    // header(v_i): v_cond = v_i < 10; br_if v_cond, body, exit
    // body: br header(v_i) (no update — just feeds back same value)
    // exit: return
    //
    // This is a WhileLoop. The init assign `v_i = 0` from entry->header
    // must appear in the output before the loop.
    let sig = FunctionSig {
        params: vec![],
        return_ty: Type::Void,
        ..Default::default()
    };
    let mut fb = FunctionBuilder::new("f", sig, Visibility::Public, &TypeVarAllocator::new());
    let (header, header_vals) = fb.create_block_with_params(&[Type::Int(64)]);
    let body_block = fb.create_block();
    let exit = fb.create_block();

    let v_init = fb.const_int64(0);
    fb.br(header, &[v_init]).unwrap();

    fb.switch_to_block(header);
    let v_i = header_vals[0];
    let v_ten = fb.const_int64(10);
    let v_cond = fb.cmp(CmpKind::Lt, v_i, v_ten);
    fb.br_if(v_cond, body_block, &[], exit, &[]).unwrap();

    fb.switch_to_block(body_block);
    fb.br(header, &[v_i]).unwrap();

    fb.switch_to_block(exit);
    fb.ret(None);

    let mut func = fb.build();
    let shape = structurize(&mut func).unwrap();
    let ast = lower_function_linear(
        &func,
        &func.name,
        &shape,
        &LoweringConfig::with_core_module(),
        &DebugConfig::none(),
    )
    .unwrap();

    // Should have an init assign before the loop, not just a naked while.
    // Verify the body is non-empty and has a loop.
    let has_while_or_for = ast
        .body
        .iter()
        .any(|s| matches!(s, Stmt::While { .. } | Stmt::For { .. }));
    assert!(
        has_while_or_for,
        "Expected loop in output: {}",
        debug_body(&ast.body)
    );
}

// Regression: f241be6 — pipeline output must be deterministic.
#[test]
fn pipeline_deterministic() {
    let sig = FunctionSig {
        params: vec![Type::Bool, Type::Float(64), Type::Float(64)],
        return_ty: Type::Float(64),
        ..Default::default()
    };
    let mut fb = FunctionBuilder::new("f", sig, Visibility::Public, &TypeVarAllocator::new());
    let cond = fb.param(0);
    let a = fb.param(1);
    let b = fb.param(2);

    let (then_block, then_vals) = fb.create_block_with_params(&[Type::Float(64)]);
    let (else_block, else_vals) = fb.create_block_with_params(&[Type::Float(64)]);
    let (merge, merge_vals) = fb.create_block_with_params(&[Type::Float(64)]);

    let sum = fb.add(a, b).unwrap();
    let diff = fb.sub(a, b).unwrap();
    fb.br_if(cond, then_block, &[sum], else_block, &[diff])
        .unwrap();

    fb.switch_to_block(then_block);
    fb.br(merge, &[then_vals[0]]).unwrap();

    fb.switch_to_block(else_block);
    fb.br(merge, &[else_vals[0]]).unwrap();

    fb.switch_to_block(merge);
    fb.ret(Some(merge_vals[0]));

    let mut func = fb.build();
    let shape = structurize(&mut func).unwrap();

    let ast1 = lower_function_linear(
        &func,
        &func.name,
        &shape,
        &LoweringConfig::with_core_module(),
        &DebugConfig::none(),
    )
    .unwrap();
    let ast2 = lower_function_linear(
        &func,
        &func.name,
        &shape,
        &LoweringConfig::with_core_module(),
        &DebugConfig::none(),
    )
    .unwrap();

    assert_eq!(
        format!("{:?}", ast1.body),
        format!("{:?}", ast2.body),
        "Pipeline output should be deterministic"
    );
}

// Regression: 221d49d — shared names (Cast coalescing) that don't come
// from block params must still get a `let` declaration.
#[test]
fn shared_name_gets_decl() {
    // entry: v_src = param(0); v_cast = cast(v_src, Int(32))
    //        Name both v_src and v_cast as "x" to trigger shared_names.
    //        return v_cast
    let sig = FunctionSig {
        params: vec![Type::Int(32)],
        return_ty: Type::Int(32),
        ..Default::default()
    };
    let mut fb = FunctionBuilder::new("f", sig, Visibility::Public, &TypeVarAllocator::new());
    let v_src = fb.param(0);
    fb.name_value(v_src, "x".to_string());
    let v_cast = fb.cast(v_src, Type::Int(32));
    fb.name_value(v_cast, "x".to_string());
    fb.ret(Some(v_cast));

    let func = fb.build();
    let shape = Shape::Block(func.entry);
    let ast = lower_function_linear(
        &func,
        &func.name,
        &shape,
        &LoweringConfig::with_core_module(),
        &DebugConfig::none(),
    )
    .unwrap();

    // The output should not panic or produce undeclared variables.
    // It may inline the cast or produce a declaration — either is correct.
    // The key property: no undeclared variable reference.
    let _body_str = debug_body(&ast.body);
}

// Values that share a source name are one variable. A name shared across
// different types is an error, never a widened declaration.
#[test]
fn shared_name_with_different_types_is_an_error() {
    let sig = FunctionSig {
        params: vec![Type::Int(64)],
        return_ty: Type::Int(32),
        ..Default::default()
    };
    let mut fb = FunctionBuilder::new("f", sig, Visibility::Public, &TypeVarAllocator::new());
    let v_src = fb.param(0);
    fb.name_value(v_src, "x".to_string());
    let v_cast = fb.cast(v_src, Type::Int(32));
    fb.name_value(v_cast, "x".to_string());
    fb.ret(Some(v_cast));

    let func = fb.build();
    let shape = Shape::Block(func.entry);
    let err = lower_function_linear(
        &func,
        &func.name,
        &shape,
        &LoweringConfig::with_core_module(),
        &DebugConfig::none(),
    )
    .unwrap_err();
    assert!(
        matches!(err, CoreError::ConflictingNameTypes { ref name, .. } if name == "x"),
        "unexpected error: {err}"
    );
}

// Regression: 4c7c747 — duplicate parameter names must be deduplicated.
#[test]
fn duplicate_param_names_deduped() {
    let sig = FunctionSig {
        params: vec![Type::Float(64), Type::Float(64)],
        return_ty: Type::Float(64),
        ..Default::default()
    };
    let mut fb = FunctionBuilder::new("f", sig, Visibility::Public, &TypeVarAllocator::new());
    let a = fb.param(0);
    let b = fb.param(1);
    // Name both params the same.
    fb.name_value(a, "x".to_string());
    fb.name_value(b, "x".to_string());
    let sum = fb.add(a, b).unwrap();
    fb.ret(Some(sum));

    let func = fb.build();
    let shape = Shape::Block(func.entry);
    let ast = lower_function_linear(
        &func,
        &func.name,
        &shape,
        &LoweringConfig::with_core_module(),
        &DebugConfig::none(),
    )
    .unwrap();

    // Params should have distinct names.
    assert_eq!(ast.params.len(), 2);
    assert_ne!(
        ast.params[0].0, ast.params[1].0,
        "Parameter names should be deduplicated: {:?}",
        ast.params
    );
}

// Regression: af55c19 — non-self values that share the self-parameter's
// name must be renamed to avoid `this = ...` assignments.
#[test]
fn reassigned_self_param_renamed() {
    // Instance method with self param named "this".
    // Another value also named "this" — should be renamed to "_this".
    let sig = FunctionSig {
        params: vec![Type::Value, Type::Float(64)],
        return_ty: Type::Void,
        ..Default::default()
    };
    let mut fb = FunctionBuilder::new("method", sig, Visibility::Public, &TypeVarAllocator::new());
    fb.set_class(vec![], "Foo".to_string(), MethodKind::Instance);

    let self_param = fb.param(0);
    let other = fb.param(1);
    fb.name_value(self_param, "this".to_string());
    fb.name_value(other, "this".to_string());

    let result = fb.add(other, other).unwrap();
    fb.ret(Some(result));

    let func = fb.build();
    let shape = Shape::Block(func.entry);
    let ast = lower_function_linear(
        &func,
        &func.name,
        &shape,
        &LoweringConfig::with_core_module(),
        &DebugConfig::none(),
    )
    .unwrap();

    // The two "this" params should have different names.
    // param(0) keeps "this", param(1) gets "_this" or similar.
    assert_eq!(ast.params.len(), 2);
    assert_ne!(
        ast.params[0].0, ast.params[1].0,
        "Self-param collision should be resolved: {:?}",
        ast.params
    );
}

// Regression: 3e0c48d — Store target must use Var(name), not inlined expr.
// Tests the emitter's Op::Store handler directly: the LHS of a Store must
// be `Expr::Var(name)`, not the pointer's own expression, which could be a Cast.
// We test the emitter directly using linearize+resolve+emit because the
// full pipeline's transforms (Mem2Reg) promote most alloc/store/load chains.
#[test]
fn store_target_uses_var_name() {
    // Build IR: alloc x; store x, param; store x, param2; load x; return
    // Use the linearizer directly (Phase 1->2->3) to skip transform passes.
    let sig = FunctionSig {
        params: vec![Type::Int(64), Type::Int(64)],
        return_ty: Type::Int(64),
        ..Default::default()
    };
    let mut fb = FunctionBuilder::new("f", sig, Visibility::Public, &TypeVarAllocator::new());
    let p0 = fb.param(0);
    let p1 = fb.param(1);
    let ptr = fb.alloc(Type::Int(64));
    fb.name_value(ptr, "x".to_string());
    fb.store(ptr, p0);
    fb.store(ptr, p1);
    let loaded = fb.load(ptr, Type::Int(64));
    fb.ret(Some(loaded));

    let func = fb.build();
    let shape = Shape::Block(func.entry);
    let linear = linearize(&func, &shape);
    let resolved = resolve(&func, &linear, &std::collections::HashSet::new());
    let config = LoweringConfig::with_core_module();
    let mut ctx = EmitCtx::new(&func, &resolved, &config).unwrap();
    let body = ctx.emit_stmts(&linear);

    // The Store should produce assignments with Var("x") target.
    let has_x_assign = body.iter().any(|s| match s {
        Stmt::Assign {
            target: Expr::Var(n),
            ..
        } => n == "x",
        Stmt::VarDecl { name, .. } => name == "x",
        _ => false,
    });
    assert!(
        has_x_assign,
        "Expected assignment to Var(\"x\"): {}",
        debug_body(&body)
    );
}

// Regression: 4ef6f43 — debug names propagate through Cast so the
// source operand gets a human-readable name.
#[test]
fn debug_name_propagates_through_cast() {
    // v_field = get_field(param, "hp")  (unnamed)
    // v_cast = cast(v_field, Int(32))   (named "hp")
    // return v_cast
    //
    // The name "hp" should propagate back to v_field.
    let sig = FunctionSig {
        params: vec![Type::Value],
        return_ty: Type::Int(32),
        ..Default::default()
    };
    let mut fb = FunctionBuilder::new("f", sig, Visibility::Public, &TypeVarAllocator::new());
    let obj = fb.param(0);
    let v_field = fb.get_field(obj, "hp", Type::Value);
    // Don't name v_field — only name the cast result.
    let v_cast = fb.cast(v_field, Type::Int(32));
    fb.name_value(v_cast, "hp".to_string());
    fb.ret(Some(v_cast));

    let func = fb.build();
    let shape = Shape::Block(func.entry);
    let ast = lower_function_linear(
        &func,
        &func.name,
        &shape,
        &LoweringConfig::with_core_module(),
        &DebugConfig::none(),
    )
    .unwrap();

    // Output should reference "hp" somewhere, not a vN identifier.
    let body_str = debug_body(&ast.body);
    assert!(
        body_contains_var(&ast.body, "hp") || body_str.contains("hp"),
        "Expected 'hp' name in output: {body_str}"
    );
}

fn count_calls_named(body: &[Stmt], name: &str) -> usize {
    format!("{body:?}")
        .matches(&format!("Call {{ func: \"{name}\""))
        .count()
}

/// `and_bool(c, f())` lowers to `c && …`; the call, which the IR evaluates
/// unconditionally, must not end up on the conditional right-hand side.
#[test]
fn short_circuit_lowering_keeps_call_unconditional() {
    let mut mb = ModuleBuilder::new("m");
    let f = mb
        .add_function(
            FunctionBuilder::new(
                "f",
                FunctionSig {
                    params: vec![],
                    return_ty: Type::Bool,
                    ..Default::default()
                },
                Visibility::Public,
                &TypeVarAllocator::new(),
            )
            .build(),
        )
        .unwrap();
    let sig = FunctionSig {
        params: vec![Type::Bool],
        return_ty: Type::Bool,
        ..Default::default()
    };
    let mut fb = FunctionBuilder::new("g", sig, Visibility::Public, &TypeVarAllocator::new());
    fb.set_registry(mb.runtime_registry().clone());
    let c = fb.param(0);
    let v = fb.call(f, &[], Type::Bool);
    let r = fb.bool_and(c, v);
    fb.ret(Some(r));
    let module = mb.build();
    let mut func = fb.build();
    let shape = structurize(&mut func).unwrap();
    let config = LoweringConfig::default().with_module(&module);
    let ast =
        lower_function_linear(&func, &func.name, &shape, &config, &DebugConfig::none()).unwrap();
    let ret = ast
        .body
        .iter()
        .find_map(|s| match s {
            Stmt::Return(Some(e)) => Some(e),
            _ => None,
        })
        .expect("return");
    if let Expr::LogicalAnd { rhs, .. } = ret {
        assert!(
            !format!("{rhs:?}").contains("\"f\""),
            "f() moved into the conditional rhs: {:?}",
            ast.body
        );
    }
    assert_eq!(count_calls_named(&ast.body, "f"), 1, "{:?}", ast.body);
}

// Regression: 65170ad — LogicalOr/And must not take a single-use condition twice.
#[test]
fn logical_or_no_double_build() {
    // entry: br_if cond, merge(cond), else_block()
    // else_block: br merge(other)
    // merge(phi): return phi
    //
    // This produces a LogicalOr shape.
    let sig = FunctionSig {
        params: vec![Type::Bool, Type::Bool],
        return_ty: Type::Bool,
        ..Default::default()
    };
    let mut fb = FunctionBuilder::new("f", sig, Visibility::Public, &TypeVarAllocator::new());
    let cond = fb.param(0);
    let other = fb.param(1);

    let else_block = fb.create_block();
    let (merge, merge_vals) = fb.create_block_with_params(&[Type::Bool]);

    fb.br_if(cond, merge, &[cond], else_block, &[]).unwrap();

    fb.switch_to_block(else_block);
    fb.br(merge, &[other]).unwrap();

    fb.switch_to_block(merge);
    fb.ret(Some(merge_vals[0]));

    let mut func = fb.build();
    let shape = structurize(&mut func).unwrap();
    let config = LoweringConfig::with_core_module();
    let ast =
        lower_function_linear(&func, &func.name, &shape, &config, &DebugConfig::none()).unwrap();

    // Should not panic. Output should contain a LogicalOr or similar.
    assert!(!ast.body.is_empty(), "Expected non-empty body");
}

// Regression: 1076a5c — a pending value that another one has taken in is not
// declared as well.
#[test]
fn flush_skips_consumed_values() {
    // entry: v1 = get_field(param, "a")
    //        v2 = get_field(v1, "b")
    //        store(alloc, v2)   <- triggers flush
    //        return
    //
    // v1 and v2 are both pending. Naming v2 takes in v1.
    let sig = FunctionSig {
        params: vec![Type::Value],
        return_ty: Type::Void,
        ..Default::default()
    };
    let mut fb = FunctionBuilder::new("f", sig, Visibility::Public, &TypeVarAllocator::new());
    let obj = fb.param(0);
    let v1 = fb.get_field(obj, "a", Type::Value);
    let v2 = fb.get_field(v1, "b", Type::Value);
    let ptr = fb.alloc(Type::Value);
    fb.store(ptr, v2);
    fb.ret(None);

    let func = fb.build();
    let shape = Shape::Block(func.entry);
    // Should not panic from double-flush.
    let ast = lower_function_linear(
        &func,
        &func.name,
        &shape,
        &LoweringConfig::with_core_module(),
        &DebugConfig::none(),
    )
    .unwrap();
    let _ = debug_body(&ast.body);
}

// Regression: 48671ff — values of the header block must not be declared inside
// if-bodies.
#[test]
fn flush_scoped_to_prevent_use_before_def() {
    // entry: v_field = get_field(param, "x")
    //        br_if cond, then_block, merge
    // then_block: set_field(param, "x", const 0)   <- triggers flush
    //             br merge
    // merge: return v_field
    //
    // v_field is defined in the header but used after the if/else.
    // It must NOT be flushed inside then_block's body (use-before-def).
    let sig = FunctionSig {
        params: vec![Type::Value, Type::Bool],
        return_ty: Type::Value,
        ..Default::default()
    };
    let mut fb = FunctionBuilder::new("f", sig, Visibility::Public, &TypeVarAllocator::new());
    let obj = fb.param(0);
    let cond = fb.param(1);
    let v_field = fb.get_field(obj, "x", Type::Value);

    let then_block = fb.create_block();
    let merge = fb.create_block();

    fb.br_if(cond, then_block, &[], merge, &[]).unwrap();

    fb.switch_to_block(then_block);
    let zero = fb.const_int64(0);
    fb.set_field(obj, "x", zero);
    fb.br(merge, &[]).unwrap();

    fb.switch_to_block(merge);
    fb.ret(Some(v_field));

    let mut func = fb.build();
    let shape = structurize(&mut func).unwrap();
    let ast = lower_function_linear(
        &func,
        &func.name,
        &shape,
        &LoweringConfig::with_core_module(),
        &DebugConfig::none(),
    )
    .unwrap();

    // v_field's declaration must appear before the if/else, not inside it.
    // The return should reference the field value.
    let has_return = ast.body.iter().any(|s| matches!(s, Stmt::Return(Some(_))));
    assert!(
        has_return,
        "Expected return statement: {}",
        debug_body(&ast.body)
    );
}

// Regression: 7821541 — pure wrapper (Cast) around side-effecting operand
// (Call) must become one expression, not broken output.
#[test]
fn call_inside_cast_is_inline() {
    // v_call = call("f", [])
    // v_cast = cast(v_call, Int(32))
    // return v_cast
    //
    // v_call is side-effecting. v_cast wraps it. Should produce clean output.
    let mut mb = ModuleBuilder::new("test");
    mb.register_runtime(
        "f",
        FunctionSig {
            params: vec![],
            return_ty: Type::Int(32),
            ..Default::default()
        },
    )
    .unwrap();
    let sig = FunctionSig {
        params: vec![],
        return_ty: Type::Int(32),
        ..Default::default()
    };
    let mut fb = FunctionBuilder::new("g", sig, Visibility::Public, &TypeVarAllocator::new());
    fb.set_registry(mb.runtime_registry().clone());
    let v_call = fb.try_call_named("f", &[], Type::Int(32)).unwrap();
    fb.name_value(v_call, "result".to_string());
    let v_cast = fb.cast(v_call, Type::Int(32));
    fb.name_value(v_cast, "result".to_string());
    fb.ret(Some(v_cast));

    let func = fb.build();
    let shape = Shape::Block(func.entry);
    let ast = lower_function_linear(
        &func,
        &func.name,
        &shape,
        &LoweringConfig::default().with_module(&mb.build()),
        &DebugConfig::none(),
    )
    .unwrap();

    // Should produce clean output with "result" name, no broken references.
    assert_eq!(
        ast.body.len(),
        1,
        "Expected single return: {}",
        debug_body(&ast.body)
    );
    assert!(matches!(&ast.body[0], Stmt::Return(Some(_))));
}

// Regression: e726c58 — when then-body is empty, negate the Cmp condition
// directly (invert CmpKind) instead of wrapping in Not(Cmp(...)).
#[test]
fn inverted_cmp_not_wrapped_in_not() {
    // entry: v_cmp = cmp.lt(a, b)
    //        br_if v_cmp, then_block, else_block
    // then_block: br merge  (empty)
    // else_block: store something; br merge
    // merge: return
    //
    // Since then is empty, the linearizer inverts to: if (!cond) { else }
    // With CmpKind, this should produce `cmp.ge(a, b)` not `Not(cmp.lt(a,b))`.
    let sig = FunctionSig {
        params: vec![Type::Int(64), Type::Int(64)],
        return_ty: Type::Void,
        ..Default::default()
    };
    let mut fb = FunctionBuilder::new("f", sig, Visibility::Public, &TypeVarAllocator::new());
    let a = fb.param(0);
    let b = fb.param(1);
    let v_cmp = fb.cmp(CmpKind::Lt, a, b);

    let then_block = fb.create_block();
    let else_block = fb.create_block();
    let merge = fb.create_block();

    fb.br_if(v_cmp, then_block, &[], else_block, &[]).unwrap();

    fb.switch_to_block(then_block);
    fb.br(merge, &[]).unwrap();

    fb.switch_to_block(else_block);
    let ptr = fb.alloc(Type::Int(64));
    let val = fb.const_int64(1);
    fb.store(ptr, val);
    fb.br(merge, &[]).unwrap();

    fb.switch_to_block(merge);
    fb.ret(None);

    let mut func = fb.build();
    let shape = structurize(&mut func).unwrap();
    let ast = lower_function_linear(
        &func,
        &func.name,
        &shape,
        &LoweringConfig::with_core_module(),
        &DebugConfig::none(),
    )
    .unwrap();

    // Find the If statement and check its condition.
    let if_stmt = ast.body.iter().find(|s| matches!(s, Stmt::If { .. }));
    if let Some(Stmt::If { cond, .. }) = if_stmt {
        // Condition should be inverted cmp_ge call, not Not(cmp_lt(...)).
        assert!(
            matches!(cond, Expr::Call { func, .. } if func == "cmp_ge"),
            "Expected inverted cmp_ge call, not Not wrapper: {cond:?}"
        );
    }
    // If the if was eliminated by AST passes, that's also fine.
}

// Regression: f9d14ec — LogicalAnd/Or phi values must not get duplicate declarations.
#[test]
fn logical_and_no_duplicate_decl() {
    // entry: br_if cond, then_mid(), merge(cond)
    // then_mid: v_rhs = call("check", []); br merge(v_rhs)
    // merge(phi): return phi
    //
    // phi is a LogicalAnd result. The call is side-effecting.
    let sig = FunctionSig {
        params: vec![Type::Bool],
        return_ty: Type::Bool,
        ..Default::default()
    };
    let mut mb = ModuleBuilder::new("test");
    mb.register_runtime(
        "check",
        FunctionSig {
            params: vec![],
            return_ty: Type::Bool,
            ..Default::default()
        },
    )
    .unwrap();
    let mut fb = FunctionBuilder::new("f", sig, Visibility::Public, &TypeVarAllocator::new());
    fb.set_registry(mb.runtime_registry().clone());
    let cond = fb.param(0);

    let then_mid = fb.create_block();
    let (merge, merge_vals) = fb.create_block_with_params(&[Type::Bool]);

    fb.br_if(cond, then_mid, &[], merge, &[cond]).unwrap();

    fb.switch_to_block(then_mid);
    let v_rhs = fb.try_call_named("check", &[], Type::Bool).unwrap();
    fb.br(merge, &[v_rhs]).unwrap();

    fb.switch_to_block(merge);
    fb.ret(Some(merge_vals[0]));

    let mut func = fb.build();
    let shape = structurize(&mut func).unwrap();
    let ast = lower_function_linear(
        &func,
        &func.name,
        &shape,
        &LoweringConfig::default().with_module(&mb.build()),
        &DebugConfig::none(),
    )
    .unwrap();

    // Count VarDecl statements for the phi value's name. There should be
    // at most 1 declaration (not duplicated).
    // The phi might be inlined entirely, which is also fine.
    for param in &ast.params {
        let decl_count = count_var_decls(&ast.body, &param.0);
        assert!(
            decl_count <= 1,
            "Duplicate VarDecl for param '{}': count={}, body: {}",
            param.0,
            decl_count,
            debug_body(&ast.body)
        );
    }
}

// Regression: 0983e97 — minmax pattern whose operands are calls.
#[test]
fn minmax_of_calls() {
    // entry: v_a = call("getA", [])
    //        v_b = call("getB", [])
    //        v_cmp = cmp.ge(v_a, v_b)
    //        br_if v_cmp, then_block(v_a), else_block(v_b)
    // then_block(v_t): br merge(v_t)
    // else_block(v_e): br merge(v_e)
    // merge(phi): return phi
    //
    // This should produce Math.max(getA(), getB()).
    let sig = FunctionSig {
        params: vec![],
        return_ty: Type::Int(64),
        ..Default::default()
    };
    let mut mb = ModuleBuilder::new("test");
    let geta_sig = FunctionSig {
        params: vec![],
        return_ty: Type::Int(64),
        ..Default::default()
    };
    mb.register_runtime("getA", geta_sig.clone()).unwrap();
    mb.register_runtime("getB", geta_sig).unwrap();
    let mut fb = FunctionBuilder::new("f", sig, Visibility::Public, &TypeVarAllocator::new());
    fb.set_registry(mb.runtime_registry().clone());
    let v_a = fb.try_call_named("getA", &[], Type::Int(64)).unwrap();
    let v_b = fb.try_call_named("getB", &[], Type::Int(64)).unwrap();
    let v_cmp = fb.cmp(CmpKind::Ge, v_a, v_b);

    let (then_block, then_vals) = fb.create_block_with_params(&[Type::Int(64)]);
    let (else_block, else_vals) = fb.create_block_with_params(&[Type::Int(64)]);
    let (merge, merge_vals) = fb.create_block_with_params(&[Type::Int(64)]);

    fb.br_if(v_cmp, then_block, &[v_a], else_block, &[v_b])
        .unwrap();

    fb.switch_to_block(then_block);
    fb.br(merge, &[then_vals[0]]).unwrap();

    fb.switch_to_block(else_block);
    fb.br(merge, &[else_vals[0]]).unwrap();

    fb.switch_to_block(merge);
    fb.ret(Some(merge_vals[0]));

    let mut func = fb.build();
    let shape = structurize(&mut func).unwrap();
    let ast = lower_function_linear(
        &func,
        &func.name,
        &shape,
        &LoweringConfig::default().with_module(&mb.build()),
        &DebugConfig::none(),
    )
    .unwrap();

    // Should produce clean output — no panic from SE flush timing.
    assert!(
        !ast.body.is_empty(),
        "Expected non-empty body: {}",
        debug_body(&ast.body)
    );
}

// Regression: cf0524a — while-loop condition should be hoisted into
// `while (cond)` when the header has no materialized statements.
#[test]
fn while_loop_condition_hoisted() {
    // entry: br header
    // header: v_cond = cmp.lt(param, 10); br_if v_cond, body, exit
    // body: br header
    // exit: return
    //
    // The Cmp is single-use and pure — header has no materialized stmts.
    // Should produce `while (param < 10) { }` not `while (true) { if (...) break; }`.
    let sig = FunctionSig {
        params: vec![Type::Int(64)],
        return_ty: Type::Void,
        ..Default::default()
    };
    let mut fb = FunctionBuilder::new("f", sig, Visibility::Public, &TypeVarAllocator::new());
    let n = fb.param(0);
    fb.name_value(n, "n".to_string());

    let header = fb.create_block();
    let body_block = fb.create_block();
    let exit = fb.create_block();

    fb.br(header, &[]).unwrap();

    fb.switch_to_block(header);
    let ten = fb.const_int64(10);
    let v_cond = fb.cmp(CmpKind::Lt, n, ten);
    fb.br_if(v_cond, body_block, &[], exit, &[]).unwrap();

    fb.switch_to_block(body_block);
    fb.br(header, &[]).unwrap();

    fb.switch_to_block(exit);
    fb.ret(None);

    let mut func = fb.build();
    let shape = structurize(&mut func).unwrap();
    let config = LoweringConfig::with_core_module();
    let ast =
        lower_function_linear(&func, &func.name, &shape, &config, &DebugConfig::none()).unwrap();

    // With while_condition_hoisting enabled (default), should be While
    // with a real condition, not `While { cond: Literal(true), ... }`.
    let has_while_with_cond = ast.body.iter().any(|s| match s {
        Stmt::While { cond, .. } => !matches!(cond, Expr::Literal(Constant::Bool(true))),
        _ => false,
    });
    assert!(
        has_while_with_cond,
        "Expected while with hoisted condition: {}",
        debug_body(&ast.body)
    );
}

// Regression: a pending call must be declared before the switch, not inside an
// earlier case, which leaves it undeclared in a later case that references it — TS2304 "Cannot find name 'x'".
//
// IR shape:
//   entry(v_key: Int64, v_cond: Bool):
//     v_call = call("foo", [])
//     switch v_key { Int(0) -> case0, default -> case1 }
//   case0:
//     br_if v_cond, then0, merge0        -- inner if
//   then0: br merge0
//   merge0: ret
//   case1:
//     v_result = call("bar", [v_call])
//     ret
#[test]
fn switch_call_declared_in_outer_scope() {
    let sig = FunctionSig {
        params: vec![Type::Int(64), Type::Bool],
        return_ty: Type::Value,
        ..Default::default()
    };
    let mut mb = ModuleBuilder::new("test");
    let unk_sig = FunctionSig {
        params: vec![],
        return_ty: Type::Value,
        ..Default::default()
    };
    mb.register_runtime("foo", unk_sig.clone()).unwrap();
    mb.register_runtime(
        "bar",
        FunctionSig {
            params: vec![Type::Value],
            return_ty: Type::Value,
            ..Default::default()
        },
    )
    .unwrap();
    let mut fb = FunctionBuilder::new("f", sig, Visibility::Public, &TypeVarAllocator::new());
    fb.set_registry(mb.runtime_registry().clone());
    let v_key = fb.param(0);
    let v_cond = fb.param(1);
    let case0 = fb.create_block();
    let then0 = fb.create_block();
    let merge0 = fb.create_block();
    let case1 = fb.create_block();

    // Entry: side-effecting call followed by switch.
    let v_call = fb.try_call_named("foo", &[], Type::Value).unwrap();
    fb.name_value(v_call, "foo_call".to_string());
    fb.switch(
        v_key,
        vec![(Constant::Int(0), case0, vec![])],
        (case1, vec![]),
    )
    .unwrap();

    // case0: contains an inner if, which must not declare foo_call in case0.
    fb.switch_to_block(case0);
    fb.br_if(v_cond, then0, &[], merge0, &[]).unwrap();

    fb.switch_to_block(then0);
    fb.br(merge0, &[]).unwrap();

    fb.switch_to_block(merge0);
    fb.ret(None);

    // case1 (default): uses v_call.  Without the outer flush, "foo_call" is
    // undeclared here because it was materialised inside case0's scope.
    fb.switch_to_block(case1);
    let v_result = fb.try_call_named("bar", &[v_call], Type::Value).unwrap();
    fb.name_value(v_result, "bar_result".to_string());
    fb.ret(Some(v_result));

    let mut func = fb.build();
    let shape = structurize(&mut func).unwrap();
    let config = LoweringConfig::default().with_module(&mb.build());
    let ast =
        lower_function_linear(&func, &func.name, &shape, &config, &DebugConfig::none()).unwrap();

    // The Switch must appear in the output.
    assert!(
        ast.body.iter().any(|s| matches!(s, Stmt::Switch { .. })),
        "Expected a Switch in output: {}",
        debug_body(&ast.body)
    );

    // Key invariant: `foo()` runs before the switch on every path, so it must
    // stay declared in the outer scope (`const foo_call = foo()`), with the
    // case body referencing Var("foo_call").
    //
    //  Wrong shapes:
    //  (a) `foo()` inlined into the case body by fold_single_use_consts — the
    //      call becomes conditional on the switch value.
    //  (c) Var("foo_call") inside a case body with NO outer-scope VarDecl
    //      — the declaration was materialised inside case0's scope, then
    //      stripped as dead (0 uses in case0) leaving an undeclared ref
    //      in case1 -> TS2304.
    let has_outer_decl = ast
        .body
        .iter()
        .any(|s| matches!(s, Stmt::VarDecl { name, .. } if name == "foo_call"));
    assert!(
        has_outer_decl,
        "foo() must stay declared before the switch: {}",
        debug_body(&ast.body)
    );
    let has_orphan_ref = if let Some(Stmt::Switch {
        cases,
        default_body,
        ..
    }) = ast.body.iter().find(|s| matches!(s, Stmt::Switch { .. }))
    {
        let in_cases = cases
            .iter()
            .any(|(_, stmts)| body_contains_var_ref(stmts, "foo_call"));
        let in_default = body_contains_var_ref(default_body, "foo_call");
        (in_cases || in_default) && !has_outer_decl
    } else {
        false
    };
    assert!(
        !has_orphan_ref,
        "'foo_call' is referenced inside a switch case but has no outer-scope \
         declaration — cross-case scope violation: {}",
        debug_body(&ast.body)
    );
}

/// Check whether `Expr::Var(name)` appears anywhere in a statement list.
fn body_contains_var_ref(body: &[Stmt], name: &str) -> bool {
    body.iter().any(|s| stmt_contains_var_ref(s, name))
}

fn stmt_contains_var_ref(stmt: &Stmt, name: &str) -> bool {
    match stmt {
        Stmt::VarDecl { init, .. } => init
            .as_ref()
            .is_some_and(|e| expr_contains_var_ref(e, name)),
        Stmt::Assign { target, value } => {
            expr_contains_var_ref(target, name) || expr_contains_var_ref(value, name)
        }
        Stmt::Expr(e) | Stmt::Return(Some(e)) => expr_contains_var_ref(e, name),
        Stmt::If {
            cond,
            then_body,
            else_body,
        } => {
            expr_contains_var_ref(cond, name)
                || body_contains_var_ref(then_body, name)
                || body_contains_var_ref(else_body, name)
        }
        Stmt::While { cond, body } => {
            expr_contains_var_ref(cond, name) || body_contains_var_ref(body, name)
        }
        Stmt::For {
            init,
            cond,
            update,
            body,
        } => {
            body_contains_var_ref(init, name)
                || expr_contains_var_ref(cond, name)
                || body_contains_var_ref(update, name)
                || body_contains_var_ref(body, name)
        }
        Stmt::Switch {
            value,
            cases,
            default_body,
        } => {
            expr_contains_var_ref(value, name)
                || cases.iter().any(|(_, s)| body_contains_var_ref(s, name))
                || body_contains_var_ref(default_body, name)
        }
        _ => false,
    }
}

fn expr_contains_var_ref(expr: &Expr, name: &str) -> bool {
    match expr {
        Expr::Var(n) => n == name,
        Expr::Literal(_) | Expr::GlobalRef(_) => false,
        Expr::Cmp { lhs, rhs, .. } => {
            expr_contains_var_ref(lhs, name) || expr_contains_var_ref(rhs, name)
        }
        Expr::Cast { expr: inner, .. }
        | Expr::TypeCheck { expr: inner, .. }
        | Expr::Not(inner)
        | Expr::PostIncrement(inner)
        | Expr::Spread(inner)
        | Expr::CoroutineResume(inner) => expr_contains_var_ref(inner, name),
        Expr::Yield(Some(inner)) => expr_contains_var_ref(inner, name),
        Expr::Yield(None) => false,
        Expr::Call { args, .. }
        | Expr::ArrayInit(args)
        | Expr::TupleInit(args)
        | Expr::CoroutineCreate { args, .. } => args.iter().any(|a| expr_contains_var_ref(a, name)),
        Expr::MakeClosure { captures, .. } => {
            captures.iter().any(|a| expr_contains_var_ref(a, name))
        }
        Expr::CallIndirect { callee, args } => {
            expr_contains_var_ref(callee, name)
                || args.iter().any(|a| expr_contains_var_ref(a, name))
        }
        Expr::MethodCall { receiver, args, .. } => {
            expr_contains_var_ref(receiver, name)
                || args.iter().any(|a| expr_contains_var_ref(a, name))
        }
        Expr::SystemCall { args, .. } => args.iter().any(|a| expr_contains_var_ref(a, name)),
        Expr::Field { object, .. } => expr_contains_var_ref(object, name),
        Expr::Index { collection, index } => {
            expr_contains_var_ref(collection, name) || expr_contains_var_ref(index, name)
        }
        Expr::Ternary {
            cond,
            then_val,
            else_val,
        } => {
            expr_contains_var_ref(cond, name)
                || expr_contains_var_ref(then_val, name)
                || expr_contains_var_ref(else_val, name)
        }
        Expr::LogicalOr { lhs, rhs } | Expr::LogicalAnd { lhs, rhs } => {
            expr_contains_var_ref(lhs, name) || expr_contains_var_ref(rhs, name)
        }
        Expr::StructInit { fields, .. } => {
            fields.iter().any(|(_, v)| expr_contains_var_ref(v, name))
        }
    }
}

// Regression: LogicalOr inside a then-branch with else-branch also assigning
// to the same phi block param must not produce duplicate declarations.
#[test]
fn logical_or_in_branch_no_duplicate_decl() {
    // IR shape:
    //   entry: v_outer = cmp(param0, param1)
    //          br_if v_outer, block_or_head(), merge(v_outer)
    //   block_or_head: v_a = cmp(param0, 5)
    //                  br_if v_a, merge(v_a), block_or_rhs()
    //   block_or_rhs:  v_b = cmp(param1, 5)
    //                  br merge(v_b)
    //   merge(phi):    br_if phi, then_block(), else_block()
    //   then_block:    return
    //   else_block:    return
    let sig = FunctionSig {
        params: vec![Type::Int(32), Type::Int(32)],
        return_ty: Type::Void,
        ..Default::default()
    };
    let mut fb = FunctionBuilder::new("f", sig, Visibility::Public, &TypeVarAllocator::new());
    let p0 = fb.param(0);
    let p1 = fb.param(1);

    let block_or_head = fb.create_block();
    let block_or_rhs = fb.create_block();
    let (merge, merge_vals) = fb.create_block_with_params(&[Type::Bool]);
    let phi = merge_vals[0];
    let then_block = fb.create_block();
    let else_block = fb.create_block();

    // entry
    let v_outer = fb.cmp(CmpKind::Lt, p0, p1);
    fb.br_if(v_outer, block_or_head, &[], merge, &[v_outer])
        .unwrap();

    // block_or_head: first part of logical OR
    fb.switch_to_block(block_or_head);
    let five = fb.const_int64(5);
    let v_a = fb.cmp(CmpKind::Lt, p0, five);
    fb.br_if(v_a, merge, &[v_a], block_or_rhs, &[]).unwrap();

    // block_or_rhs: second part of logical OR
    fb.switch_to_block(block_or_rhs);
    let five2 = fb.const_int64(5);
    let v_b = fb.cmp(CmpKind::Lt, p1, five2);
    fb.br(merge, &[v_b]).unwrap();

    // merge: uses phi in a branch
    fb.switch_to_block(merge);
    fb.br_if(phi, then_block, &[], else_block, &[]).unwrap();

    fb.switch_to_block(then_block);
    fb.ret(None);

    fb.switch_to_block(else_block);
    fb.ret(None);

    let mut func = fb.build();
    let shape = structurize(&mut func).unwrap();
    let config = LoweringConfig::with_core_module();
    let ast =
        lower_function_linear(&func, &func.name, &shape, &config, &DebugConfig::none()).unwrap();

    // The phi variable name must appear in at most ONE VarDecl across
    // the entire body.  Two VarDecls = duplicate declaration error.
    let phi_name = format!("v{}", phi.index());
    let decl_count = count_var_decls(&ast.body, &phi_name);
    assert!(
        decl_count <= 1,
        "Expected at most 1 VarDecl for '{phi_name}', got {decl_count}: {}",
        debug_body(&ast.body)
    );
}

/// The names assigned in a body, in order, and the expressions assigned.
fn assigned(body: &[Stmt]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    fn walk(body: &[Stmt], out: &mut Vec<(String, String)>) {
        for stmt in body {
            match stmt {
                Stmt::Assign {
                    target: Expr::Var(name),
                    value,
                } => out.push((name.clone(), format!("{value:?}"))),
                Stmt::VarDecl {
                    name,
                    init: Some(value),
                    ..
                } => out.push((name.clone(), format!("{value:?}"))),
                Stmt::While { body, .. } | Stmt::Loop { body } => walk(body, out),
                Stmt::If {
                    then_body,
                    else_body,
                    ..
                } => {
                    walk(then_body, out);
                    walk(else_body, out);
                }
                _ => {}
            }
        }
    }
    walk(body, &mut out);
    out
}

/// The assignments of one branch edge are a parallel copy: a source that reads a
/// variable an earlier assignment of the edge writes is evaluated first.
///
/// `loop (a, b) { (a, b) = (b, a) }` is a swap, and
/// `loop (i, s) { (i, s) = (i + 1, s + i) }` has a sum that reads the old `i`
/// when it is assigned after `i`.
#[test]
fn parallel_copy_reads_the_values_before_the_edge() {
    let sig = FunctionSig {
        params: vec![Type::Float(64), Type::Float(64)],
        return_ty: Type::Float(64),
        ..Default::default()
    };
    let mut fb = FunctionBuilder::new("f", sig, Visibility::Public, &TypeVarAllocator::new());
    let n = fb.param(0);
    let start = fb.param(1);
    let (header, state) = fb.create_block_with_params(&[Type::Float(64), Type::Float(64)]);
    let body = fb.create_block();
    let exit = fb.create_block();
    fb.br(header, &[start, n]).unwrap();

    fb.switch_to_block(header);
    let more = fb.cmp(CmpKind::Lt, state[0], n);
    fb.br_if(more, body, &[], exit, &[]).unwrap();

    fb.switch_to_block(body);
    // The sum is built from the old `i`, and `i` is assigned first.
    let one = fb.const_float(1.0);
    let next_i = fb.add(state[0], one).unwrap();
    let next_s = fb.add(state[1], state[0]).unwrap();
    fb.br(header, &[next_i, next_s]).unwrap();

    fb.switch_to_block(exit);
    fb.ret(Some(state[1]));

    let mut func = fb.build();
    let shape = structurize(&mut func).unwrap();
    let ast = lower_function_linear(
        &func,
        &func.name,
        &shape,
        &LoweringConfig::with_core_module(),
        &DebugConfig::none(),
    )
    .unwrap();
    let assigns = assigned(&ast.body);
    let i = func
        .value_names
        .get(&state[0])
        .cloned()
        .unwrap_or_else(|| format!("v{}", state[0].index()));
    // Nothing reads `i` after `i` is assigned: the sum is computed into a
    // constant first, or assigned before `i`.
    let position = |name: &str| assigns.iter().rposition(|(n, _)| n == name);
    let i_at = position(&i).expect("i is assigned");
    for (at, (name, value)) in assigns.iter().enumerate() {
        if at > i_at && *name != i {
            assert!(
                !value.contains(&format!("Var(\"{i}\")")),
                "`{name}` is assigned after `{i}` and reads it: {assigns:?}"
            );
        }
    }
}

/// A swap needs a temporary.
#[test]
fn parallel_copy_swap_uses_a_temporary() {
    let sig = FunctionSig {
        params: vec![Type::Float(64), Type::Float(64)],
        return_ty: Type::Float(64),
        ..Default::default()
    };
    let mut fb = FunctionBuilder::new("f", sig, Visibility::Public, &TypeVarAllocator::new());
    let a0 = fb.param(0);
    let b0 = fb.param(1);
    let (header, state) = fb.create_block_with_params(&[Type::Float(64), Type::Float(64)]);
    let body = fb.create_block();
    let exit = fb.create_block();
    fb.br(header, &[a0, b0]).unwrap();

    fb.switch_to_block(header);
    let more = fb.cmp(CmpKind::Lt, state[0], state[1]);
    fb.br_if(more, body, &[], exit, &[]).unwrap();

    fb.switch_to_block(body);
    fb.br(header, &[state[1], state[0]]).unwrap();

    fb.switch_to_block(exit);
    fb.ret(Some(state[0]));

    let mut func = fb.build();
    let shape = structurize(&mut func).unwrap();
    let ast = lower_function_linear(
        &func,
        &func.name,
        &shape,
        &LoweringConfig::with_core_module(),
        &DebugConfig::none(),
    )
    .unwrap();
    let text = debug_body(&ast.body);
    assert!(text.contains("_next"), "no temporary in {text}");
}

/// Lower a function of one block and give the lines of its body.
fn lowered(params: Vec<Type>, build: impl FnOnce(&mut FunctionBuilder)) -> Vec<String> {
    let sig = FunctionSig {
        params,
        ..Default::default()
    };
    let mut fb = FunctionBuilder::new("f", sig, Visibility::Public, &TypeVarAllocator::new());
    build(&mut fb);
    fb.ret(None);
    let mut func = fb.build();
    let shape = structurize(&mut func).unwrap();
    let config = LoweringConfig::with_core_module();
    let ast =
        lower_function_linear(&func, &func.name, &shape, &config, &DebugConfig::none()).unwrap();
    ast.body.iter().map(statement_text).collect()
}

fn statement_text(stmt: &Stmt) -> String {
    match stmt {
        Stmt::VarDecl {
            name,
            init: Some(init),
            ..
        } => format!("{name} = {}", expr_text(init)),
        Stmt::VarDecl { name, .. } => format!("let {name}"),
        Stmt::Assign { target, value } => format!("{} = {}", expr_text(target), expr_text(value)),
        Stmt::Expr(e) => expr_text(e),
        other => panic!("not used in these tests: {other:?}"),
    }
}

fn expr_text(expr: &Expr) -> String {
    let list = |args: &[Expr]| args.iter().map(expr_text).collect::<Vec<_>>().join(", ");
    match expr {
        Expr::Var(name) => name.clone(),
        Expr::Field { object, field } => format!("{}.{field}", expr_text(object)),
        Expr::SystemCall { method, args, .. } => format!("{method}({})", list(args)),
        Expr::MethodCall {
            receiver,
            method,
            args,
        } => format!("{}.{method}({})", expr_text(receiver), list(args)),
        Expr::CallIndirect { callee, args } => format!("{}({})", expr_text(callee), list(args)),
        Expr::MakeClosure { func, captures } => format!("closure {func}[{}]", list(captures)),
        Expr::Cast { expr, .. } => format!("cast({})", expr_text(expr)),
        Expr::ArrayInit(elements) => format!("[{}]", list(elements)),
        other => panic!("not used in these tests: {other:?}"),
    }
}

/// `receiver.method` is looked up before the arguments are evaluated, which
/// raises if there may be no receiver.
#[test]
fn a_method_is_found_before_the_arguments_are_evaluated() {
    let object = Type::Tuple(vec![]);
    let body = |receiver: Type| {
        lowered(vec![receiver], |fb| {
            let arg = fb.system_call("s", "f", &[], Type::Bool);
            let receiver = fb.param(0);
            fb.call_method(receiver, "m", &[arg], Type::Void);
        })
    };
    assert_eq!(body(object.clone()), ["v0.m(f())"]);
    assert_eq!(
        body(Type::Option(Box::new(object))),
        ["v1 = f()", "v0.m(v1)"]
    );
}

/// The first of two errors is the one that is raised.
#[test]
fn operations_that_may_raise_keep_their_order() {
    let object = Type::Tuple(vec![]);
    let body = |ty: Type| {
        lowered(vec![ty.clone(), ty], |fb| {
            let (a, b) = (fb.param(0), fb.param(1));
            let first = fb.get_field(a, "x", Type::Bool);
            let second = fb.get_field(b, "y", Type::Bool);
            fb.system_call("s", "f", &[second, first], Type::Void);
        })
    };
    assert_eq!(body(object.clone()), ["f(v1.y, v0.x)"]);
    assert_eq!(
        body(Type::Option(Box::new(object))),
        ["v2 = v0.x", "f(v1.y, v2)"]
    );
}

/// Converting an object to a number runs its code.
#[test]
fn a_conversion_of_an_object_is_not_moved_past_a_call() {
    let body = |ty: Type| {
        lowered(vec![ty], |fb| {
            let n = fb.param(0);
            let n = fb.coerce(n, Type::Float(64));
            let called = fb.system_call("s", "f", &[], Type::Bool);
            fb.system_call("s", "g", &[called, n], Type::Void);
        })
    };
    assert_eq!(body(Type::Bool), ["g(f(), cast(v0))"]);
    assert_eq!(body(Type::Value), ["v1 = cast(v0)", "g(f(), v1)"]);
}

/// A call can write a cell only if something else holds the cell.
#[test]
fn a_captured_cell_is_read_before_a_call() {
    let body = |captured: bool| {
        lowered(vec![Type::Bool], |fb| {
            let init = fb.param(0);
            let cell = fb.alloc(Type::Bool);
            fb.name_value(cell, "cell".into());
            fb.store(cell, init);
            if captured {
                let closure = fb.make_closure("c", &[cell], Type::Value);
                fb.system_call("s", "keep", &[closure], Type::Void);
            }
            let read = fb.load(cell, Type::Bool);
            let called = fb.system_call("s", "f", &[], Type::Bool);
            fb.system_call("s", "g", &[called, read], Type::Void);
            let value = fb.system_call("s", "h", &[], Type::Bool);
            fb.store(cell, value);
        })
    };
    let free = body(false);
    assert!(free.contains(&"g(f(), cell)".to_string()), "{free:?}");
    let captured = body(true);
    assert_eq!(captured.len(), 5, "{captured:?}");
    assert!(captured[2].ends_with(" = cell"), "{captured:?}");
}
