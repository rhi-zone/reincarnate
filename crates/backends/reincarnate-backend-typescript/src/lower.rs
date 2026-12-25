//! Core AST → JS AST mechanical lowering pass.
//!
//! Converts the engine-agnostic `Stmt`/`Expr` tree into `JsStmt`/`JsExpr`
//! with a 1:1 structural mapping. Engine-specific rewrites (scope-lookup
//! resolution, SystemCall → native JS constructs, etc.) are handled by a
//! separate post-lowering rewrite pass (e.g. `rewrites::flash`).

use reincarnate_core::error::CoreError;
use reincarnate_core::ir::ast::{AstFunction, Expr, Stmt};
use reincarnate_core::ir::module::Module;
use reincarnate_core::ir::{CmpKind, Type};

/// Collect the names of all runtime functions whose IR signature begins with
/// `_rt: Type::Instance(module.runtime_type_id)`.
///
/// These are the "stateful" runtime calls: the frontend prepends the runtime
/// handle as the first IR argument, and the backend lowers each call as
/// `arg0.fname(rest_args)` via [`LowerCtx::stateful_names`].
pub fn collect_stateful_runtime_names(module: &Module) -> std::collections::BTreeSet<String> {
    let Some(rt_tid) = module.runtime_type_id else {
        return Default::default();
    };
    let rt_ty = Type::Instance(rt_tid, vec![]);
    module
        .runtime_registry
        .iter()
        .filter(|(_, &fid)| module.functions[fid].sig.params.first() == Some(&rt_ty))
        .map(|(name, _)| name.clone())
        .collect()
}

/// The call names the emitter treats specially, collected from a module.
pub struct CallNames {
    /// Stateful runtime functions (see [`collect_stateful_runtime_names`]).
    pub stateful: std::collections::BTreeSet<String>,
    /// Dotted callee names (`A.b`) that are not stateful: runtime intrinsics
    /// the engine rewrites must consume.
    pub dotted: std::collections::BTreeSet<String>,
}

/// Collect the [`CallNames`] of `module`.
pub fn collect_call_names(module: &Module) -> CallNames {
    let stateful = collect_stateful_runtime_names(module);
    let mut dotted = std::collections::BTreeSet::new();
    for func in module.functions.values() {
        for (_id, inst) in func.insts.iter() {
            if let reincarnate_core::ir::Op::Call { func: callee, .. } = &inst.op {
                let name = module.func_name(*callee);
                if name.contains('.') && !stateful.contains(name) {
                    dotted.insert(name.to_string());
                }
            }
        }
    }
    CallNames { stateful, dotted }
}

use crate::js_ast::{BinOp, UnaryOp};

use crate::js_ast::{JsExpr, JsFunction, JsStmt};

// ---------------------------------------------------------------------------
// Lowering context
// ---------------------------------------------------------------------------

/// Context for the lowering pass.
pub struct LowerCtx {
    /// Self parameter name — the IR parameter that maps to `this`.
    pub self_param_name: Option<String>,
    /// Names of stateful runtime functions whose IR signature begins with
    /// `_rt: GameRuntime`.  Calls to these functions are lowered as
    /// `arg0.fname(rest_args)` (i.e. the first IR arg becomes the receiver).
    pub stateful_names: std::collections::BTreeSet<String>,
    /// When true, `Expr::Var("_rt")` is lowered to `this._rt` rather than the
    /// bare `_rt` identifier.  Set by class-method emit paths where the runtime
    /// handle lives as an instance field instead of an explicit parameter.
    pub rt_via_this: bool,
}

// ---------------------------------------------------------------------------
// Function lowering
// ---------------------------------------------------------------------------

/// Lower an entire function from core AST to JS AST.
pub fn lower_function(ast: &AstFunction, ctx: &LowerCtx) -> Result<JsFunction, CoreError> {
    let body = lower_stmts(&ast.body, ctx)?;

    Ok(JsFunction {
        name: ast.name.clone(),
        params: ast.params.clone(),
        param_defaults: ast.param_defaults.clone(),
        return_ty: ast.return_ty.clone(),
        body,
        is_generator: ast.is_generator,
        visibility: ast.visibility,
        method_kind: ast.method_kind,
        has_rest_param: ast.has_rest_param,
        num_capture_params: ast.num_capture_params,
        capture_modes: ast.capture_modes.clone(),
    })
}

// ---------------------------------------------------------------------------
// Statement lowering
// ---------------------------------------------------------------------------

fn lower_stmts(stmts: &[Stmt], ctx: &LowerCtx) -> Result<Vec<JsStmt>, CoreError> {
    stmts.iter().map(|s| lower_stmt(s, ctx)).collect()
}

/// Lower a single statement.
fn lower_stmt(stmt: &Stmt, ctx: &LowerCtx) -> Result<JsStmt, CoreError> {
    Ok(match stmt {
        Stmt::VarDecl {
            name,
            ty,
            init,
            mutable,
        } => JsStmt::VarDecl {
            name: name.clone(),
            ty: ty.clone(),
            init: init.as_ref().map(|e| lower_expr(e, ctx)).transpose()?,
            mutable: *mutable,
        },

        Stmt::Assign { target, value } => JsStmt::Assign {
            target: lower_expr(target, ctx)?,
            value: lower_expr(value, ctx)?,
        },

        Stmt::Expr(expr) => JsStmt::Expr(lower_expr(expr, ctx)?),

        Stmt::If {
            cond,
            then_body,
            else_body,
        } => JsStmt::If {
            cond: lower_expr(cond, ctx)?,
            then_body: lower_stmts(then_body, ctx)?,
            else_body: lower_stmts(else_body, ctx)?,
        },

        Stmt::While { cond, body } => JsStmt::While {
            cond: lower_expr(cond, ctx)?,
            body: lower_stmts(body, ctx)?,
        },

        Stmt::For {
            init,
            cond,
            update,
            body,
        } => JsStmt::For {
            init: lower_stmts(init, ctx)?,
            cond: lower_expr(cond, ctx)?,
            update: lower_stmts(update, ctx)?,
            body: lower_stmts(body, ctx)?,
        },

        Stmt::Loop { body } => JsStmt::Loop {
            body: lower_stmts(body, ctx)?,
        },

        Stmt::ForOf {
            binding,
            declare,
            binding_ty,
            iterable,
            body,
        } => JsStmt::ForOf {
            binding: binding.clone(),
            declare: *declare,
            binding_ty: binding_ty.clone(),
            iterable: lower_expr(iterable, ctx)?,
            body: lower_stmts(body, ctx)?,
        },

        Stmt::Return(expr) => {
            JsStmt::Return(expr.as_ref().map(|e| lower_expr(e, ctx)).transpose()?)
        }
        Stmt::Break => JsStmt::Break,
        Stmt::Continue => JsStmt::Continue,
        Stmt::LabeledBreak { depth } => JsStmt::LabeledBreak { depth: *depth },

        Stmt::Switch {
            value,
            cases,
            default_body,
        } => JsStmt::Switch {
            value: lower_expr(value, ctx)?,
            cases: cases
                .iter()
                .map(|(c, stmts)| Ok((JsExpr::Literal(c.clone()), lower_stmts(stmts, ctx)?)))
                .collect::<Result<_, CoreError>>()?,
            default_body: lower_stmts(default_body, ctx)?,
        },
    })
}

// ---------------------------------------------------------------------------
// Expression lowering
// ---------------------------------------------------------------------------

/// Lower a single expression from core AST to JS AST.
fn lower_expr(expr: &Expr, ctx: &LowerCtx) -> Result<JsExpr, CoreError> {
    Ok(match expr {
        Expr::Literal(c) => JsExpr::Literal(c.clone()),

        Expr::Var(name) => {
            if let Some(ref self_name) = ctx.self_param_name {
                if name == self_name {
                    return Ok(JsExpr::This);
                }
            }
            // Class methods carry the runtime as an instance field rather than
            // a JS parameter, so the IR `_rt` value must be lowered as
            // `this._rt` to keep the reference well-formed.
            if ctx.rt_via_this && name == "_rt" {
                return Ok(JsExpr::Field {
                    object: Box::new(JsExpr::This),
                    field: "_rt".to_string(),
                });
            }
            JsExpr::Var(name.clone())
        }

        Expr::Cmp { kind, lhs, rhs } => JsExpr::Cmp {
            kind: *kind,
            lhs: Box::new(lower_expr(lhs, ctx)?),
            rhs: Box::new(lower_expr(rhs, ctx)?),
        },

        Expr::Field { object, field } => lower_field(object, field, ctx)?,

        Expr::Index { collection, index } => JsExpr::Index {
            collection: Box::new(lower_expr(collection, ctx)?),
            index: Box::new(lower_expr(index, ctx)?),
        },

        Expr::Call { func: fname, args } => lower_call(fname, args, ctx)?,

        Expr::CallIndirect { callee, args } => JsExpr::Call {
            callee: Box::new(lower_expr(callee, ctx)?),
            args: lower_exprs(args, ctx)?,
        },

        Expr::SystemCall {
            system,
            method,
            args,
        } => JsExpr::SystemCall {
            system: system.clone(),
            method: method.clone(),
            args: lower_exprs(args, ctx)?,
        },

        Expr::MethodCall {
            receiver,
            method,
            args,
        } => JsExpr::Call {
            callee: Box::new(lower_field(receiver, method, ctx)?),
            args: lower_exprs(args, ctx)?,
        },

        Expr::Ternary {
            cond,
            then_val,
            else_val,
        } => JsExpr::Ternary {
            cond: Box::new(lower_expr(cond, ctx)?),
            then_val: Box::new(lower_expr(then_val, ctx)?),
            else_val: Box::new(lower_expr(else_val, ctx)?),
        },

        Expr::LogicalOr { lhs, rhs } => JsExpr::LogicalOr {
            lhs: Box::new(lower_expr(lhs, ctx)?),
            rhs: Box::new(lower_expr(rhs, ctx)?),
        },

        Expr::LogicalAnd { lhs, rhs } => JsExpr::LogicalAnd {
            lhs: Box::new(lower_expr(lhs, ctx)?),
            rhs: Box::new(lower_expr(rhs, ctx)?),
        },

        Expr::Cast {
            expr: inner,
            from,
            ty,
            kind,
        } => JsExpr::Cast {
            expr: Box::new(lower_expr(inner, ctx)?),
            from: from.clone(),
            ty: ty.clone(),
            kind: *kind,
        },

        Expr::TypeCheck { expr: inner, ty } => JsExpr::TypeCheck {
            expr: Box::new(lower_expr(inner, ctx)?),
            ty: ty.clone(),
            use_instanceof: false,
        },

        Expr::ArrayInit(elems) => JsExpr::ArrayInit(lower_exprs(elems, ctx)?),

        Expr::StructInit { name: _, fields } => {
            let pairs: Vec<(String, JsExpr)> = fields
                .iter()
                .map(|(name, val)| Ok((name.clone(), lower_expr(val, ctx)?)))
                .collect::<Result<_, CoreError>>()?;
            JsExpr::ObjectInit(pairs)
        }

        Expr::TupleInit(elems) => JsExpr::TupleInit(lower_exprs(elems, ctx)?),

        Expr::GlobalRef(name) => JsExpr::Var(name.clone()),

        Expr::CoroutineCreate { func: fname, args } => JsExpr::GeneratorCreate {
            func: fname.clone(),
            args: lower_exprs(args, ctx)?,
        },

        Expr::CoroutineResume(inner) => JsExpr::GeneratorResume(Box::new(lower_expr(inner, ctx)?)),

        Expr::Yield(v) => JsExpr::Yield(
            v.as_ref()
                .map(|e| lower_expr(e, ctx).map(Box::new))
                .transpose()?,
        ),

        Expr::Not(inner) => JsExpr::Not(Box::new(lower_expr(inner, ctx)?)),

        Expr::PostIncrement(inner) => JsExpr::PostIncrement(Box::new(lower_expr(inner, ctx)?)),

        Expr::Spread(inner) => JsExpr::Spread(Box::new(lower_expr(inner, ctx)?)),

        Expr::MakeClosure { func, captures } => {
            return Err(CoreError::Project(format!(
                "closure `{func}` with {} capture(s): the backend has no target-language lowering for a closure reference, which carries only a function name and capture values and not the body",
                captures.len()
            )));
        }
    })
}

/// Lower a slice of expressions.
fn lower_exprs(exprs: &[Expr], ctx: &LowerCtx) -> Result<Vec<JsExpr>, CoreError> {
    exprs.iter().map(|e| lower_expr(e, ctx)).collect()
}

// ---------------------------------------------------------------------------
// Field access lowering
// ---------------------------------------------------------------------------

/// Lower a field access with `::` namespace stripping (IR convention).
fn lower_field(object: &Expr, field: &str, ctx: &LowerCtx) -> Result<JsExpr, CoreError> {
    let effective = if field.contains("::") {
        field.rsplit("::").next().unwrap_or(field)
    } else {
        field
    };

    Ok(JsExpr::Field {
        object: Box::new(lower_expr(object, ctx)?),
        field: effective.to_string(),
    })
}

// ---------------------------------------------------------------------------
// Call lowering
// ---------------------------------------------------------------------------

/// Lower a Call expression, handling dotted paths and free function calls.
fn lower_call(fname: &str, args: &[Expr], ctx: &LowerCtx) -> Result<JsExpr, CoreError> {
    // Core builtin operator expansion — try direct name dispatch first.
    if let Some(expr) = lower_builtin_opt(fname, args, ctx)? {
        return Ok(expr);
    }

    // Stateful runtime call — emit as `arg0.fname(rest_args)`.
    // The frontend prepends the runtime handle (`_rt` or `this._rt`) as the
    // first IR argument for these calls; we surface that as the JS receiver.
    if ctx.stateful_names.contains(fname) {
        let mut lowered_args = lower_exprs(args, ctx)?;
        if lowered_args.is_empty() {
            return Err(CoreError::Project(format!(
                "call to stateful runtime function `{fname}` has no runtime-handle argument"
            )));
        }
        let receiver = lowered_args.remove(0);
        return Ok(JsExpr::Call {
            callee: Box::new(JsExpr::Field {
                object: Box::new(receiver),
                field: fname.to_string(),
            }),
            args: lowered_args,
        });
    }

    // Dotted name (e.g. Math.max) → global function call.
    if fname.contains('.') {
        return Ok(JsExpr::Call {
            callee: Box::new(build_dotted_path(fname)),
            args: lower_exprs(args, ctx)?,
        });
    }

    // Free function call.
    Ok(JsExpr::Call {
        callee: Box::new(JsExpr::Var(fname.to_string())),
        args: lower_exprs(args, ctx)?,
    })
}

/// Build a JsExpr for a dotted path like `"Math.max"` → `Field(Var("Math"), "max")`.
fn build_dotted_path(name: &str) -> JsExpr {
    let mut parts = name.split('.');
    // `split` always yields at least one item.
    let first = parts.next().unwrap_or(name);
    let mut expr = JsExpr::Var(first.to_string());
    for part in parts {
        expr = JsExpr::Field {
            object: Box::new(expr),
            field: part.to_string(),
        };
    }
    expr
}

// ---------------------------------------------------------------------------
// Builtin operator expansion
// ---------------------------------------------------------------------------

/// The `i`th argument of builtin `op`; a call with too few arguments is malformed IR.
fn arg<'a>(op: &str, args: &'a [Expr], i: usize) -> Result<&'a Expr, CoreError> {
    args.get(i).ok_or_else(|| {
        CoreError::Project(format!(
            "builtin `{op}` called with {} argument(s); argument {i} is missing",
            args.len()
        ))
    })
}

/// Helper: binary op from two args.
fn bin_op(op_name: &str, op: BinOp, args: &[Expr], ctx: &LowerCtx) -> Result<JsExpr, CoreError> {
    Ok(JsExpr::Binary {
        op,
        lhs: Box::new(lower_expr(arg(op_name, args, 0)?, ctx)?),
        rhs: Box::new(lower_expr(arg(op_name, args, 1)?, ctx)?),
    })
}

/// Helper: unary op from one arg.
fn unary_op(
    op_name: &str,
    op: UnaryOp,
    args: &[Expr],
    ctx: &LowerCtx,
) -> Result<JsExpr, CoreError> {
    Ok(JsExpr::Unary {
        op,
        expr: Box::new(lower_expr(arg(op_name, args, 0)?, ctx)?),
    })
}

/// Helper: `Math.method(arg0)`.
fn math_call_1(
    op_name: &str,
    method: &str,
    args: &[Expr],
    ctx: &LowerCtx,
) -> Result<JsExpr, CoreError> {
    Ok(JsExpr::Call {
        callee: Box::new(build_dotted_path(&format!("Math.{method}"))),
        args: vec![lower_expr(arg(op_name, args, 0)?, ctx)?],
    })
}

/// Helper: `Math.method(arg0, arg1)`.
fn math_call_2(
    op_name: &str,
    method: &str,
    args: &[Expr],
    ctx: &LowerCtx,
) -> Result<JsExpr, CoreError> {
    Ok(JsExpr::Call {
        callee: Box::new(build_dotted_path(&format!("Math.{method}"))),
        args: vec![
            lower_expr(arg(op_name, args, 0)?, ctx)?,
            lower_expr(arg(op_name, args, 1)?, ctx)?,
        ],
    })
}

/// Recursively collect args for chained calls of `func_name`, flattening them
/// into a single flat argument list.  For example, `max_f64(max_f64(a, b), c)`
/// becomes `[a, b, c]` so the backend can emit `Math.max(a, b, c)`.
fn collect_chained_args(
    func_name: &str,
    args: &[Expr],
    ctx: &LowerCtx,
) -> Result<Vec<JsExpr>, CoreError> {
    let mut result = Vec::new();
    for arg in args {
        if let Expr::Call { func, args: inner } = arg {
            if func == func_name {
                result.extend(collect_chained_args(func_name, inner, ctx)?);
                continue;
            }
        }
        result.push(lower_expr(arg, ctx)?);
    }
    Ok(result)
}

/// Helper: `receiver.method(call_args...)` where receiver and call_args are
/// selected from the lowered args by index.
fn method_call(
    op_name: &str,
    receiver_idx: usize,
    method: &str,
    arg_indices: &[usize],
    args: &[Expr],
    ctx: &LowerCtx,
) -> Result<JsExpr, CoreError> {
    let receiver = lower_expr(arg(op_name, args, receiver_idx)?, ctx)?;
    let call_args: Vec<JsExpr> = arg_indices
        .iter()
        .map(|&i| lower_expr(arg(op_name, args, i)?, ctx))
        .collect::<Result<_, CoreError>>()?;
    Ok(JsExpr::Call {
        callee: Box::new(JsExpr::Field {
            object: Box::new(receiver),
            field: method.to_string(),
        }),
        args: call_args,
    })
}

/// Whether `name` is lowered to a native construct by [`lower_builtin_opt`]
/// rather than emitted as a call to a function that must exist.
///
/// Derived from `lower_builtin_opt` itself (the lowering arms are the only
/// definition of the natively lowered set): the name is lowered against more
/// arguments than any arm reads, and `Some` means an arm matched.
pub fn is_native_builtin(name: &str) -> bool {
    let ctx = LowerCtx {
        self_param_name: None,
        stateful_names: Default::default(),
        rt_via_this: false,
    };
    let probe: Vec<Expr> = (0..8).map(|i| Expr::Var(format!("a{i}"))).collect();
    matches!(lower_builtin_opt(name, &probe, &ctx), Ok(Some(_)))
}

/// `Array.from(s)`: the characters (code points) of the string `s`.
fn characters(s: JsExpr) -> JsExpr {
    JsExpr::Call {
        callee: Box::new(build_dotted_path("Array.from")),
        args: vec![s],
    }
}

/// Try to expand a core builtin name into the appropriate `JsExpr`.
/// Returns `None` if the name is not a known core builtin.
fn lower_builtin_opt(
    op_name: &str,
    args: &[Expr],
    ctx: &LowerCtx,
) -> Result<Option<JsExpr>, CoreError> {
    Ok(match op_name {
        // --- Arithmetic binary ---
        "add_f64" | "concat_str" => Some(bin_op(op_name, BinOp::Add, args, ctx)?),
        // Wrapping 32-bit addition: the exact double sum of two int32 values
        // wrapped back to int32 by ToInt32.
        "add_i32" => Some(JsExpr::Binary {
            op: BinOp::BitOr,
            lhs: Box::new(bin_op(op_name, BinOp::Add, args, ctx)?),
            rhs: Box::new(JsExpr::Literal(reincarnate_core::ir::value::Constant::Int(
                0,
            ))),
        }),
        // Wrapping 32-bit subtraction: the exact double difference of two
        // int32 values wrapped back to int32 by ToInt32.
        "sub_i32" => Some(JsExpr::Binary {
            op: BinOp::BitOr,
            lhs: Box::new(bin_op(op_name, BinOp::Sub, args, ctx)?),
            rhs: Box::new(JsExpr::Literal(reincarnate_core::ir::value::Constant::Int(
                0,
            ))),
        }),
        // Wrapping 32-bit multiplication: the product of two int32 values can
        // exceed 2^53, so `a * b` rounded and then wrapped is not the wrapped
        // product; `Math.imul` is exactly the low 32 bits.
        "mul_i32" => Some(math_call_2(op_name, "imul", args, ctx)?),
        "sub_f64" => Some(bin_op(op_name, BinOp::Sub, args, ctx)?),
        "mul_f64" => Some(bin_op(op_name, BinOp::Mul, args, ctx)?),
        "div_f64" => Some(bin_op(op_name, BinOp::Div, args, ctx)?),
        "rem_f64" => Some(bin_op(op_name, BinOp::Rem, args, ctx)?),

        // --- Bitwise binary ---
        "shl_i32" => Some(bin_op(op_name, BinOp::Shl, args, ctx)?),
        "shr_i32" => Some(bin_op(op_name, BinOp::Shr, args, ctx)?),
        "lshr_i32" => Some(bin_op(op_name, BinOp::Ushr, args, ctx)?),

        // --- instanceof (registered by the SugarCube frontend) ---
        // `instanceof_val(value, constructor)` -> `value instanceof constructor`
        "instanceof_val" => Some(bin_op(op_name, BinOp::Instanceof, args, ctx)?),

        // --- Dynamic-value operators (registered by the Flash frontend) ---
        // Each is the target's native operator, whose semantics on arbitrary
        // values are the ECMAScript abstract operations the registering
        // frontend names in its contract (ToPrimitive may run user code, so
        // none of them has an IR body).
        "add_val" => Some(bin_op(op_name, BinOp::Add, args, ctx)?),
        "loose_eq_val" => Some(JsExpr::LooseEq {
            lhs: Box::new(lower_expr(arg(op_name, args, 0)?, ctx)?),
            rhs: Box::new(lower_expr(arg(op_name, args, 1)?, ctx)?),
        }),
        "loose_ne_val" => Some(JsExpr::LooseNe {
            lhs: Box::new(lower_expr(arg(op_name, args, 0)?, ctx)?),
            rhs: Box::new(lower_expr(arg(op_name, args, 1)?, ctx)?),
        }),
        "strict_eq_val" => Some(JsExpr::StrictEq {
            lhs: Box::new(lower_expr(arg(op_name, args, 0)?, ctx)?),
            rhs: Box::new(lower_expr(arg(op_name, args, 1)?, ctx)?),
        }),
        "strict_ne_val" => Some(JsExpr::StrictNe {
            lhs: Box::new(lower_expr(arg(op_name, args, 0)?, ctx)?),
            rhs: Box::new(lower_expr(arg(op_name, args, 1)?, ctx)?),
        }),
        "lt_val" | "le_val" | "gt_val" | "ge_val" => Some(JsExpr::Cmp {
            kind: match op_name {
                "lt_val" => CmpKind::Lt,
                "le_val" => CmpKind::Le,
                "gt_val" => CmpKind::Gt,
                _ => CmpKind::Ge,
            },
            lhs: Box::new(lower_expr(arg(op_name, args, 0)?, ctx)?),
            rhs: Box::new(lower_expr(arg(op_name, args, 1)?, ctx)?),
        }),
        "bitand_i32" => Some(bin_op(op_name, BinOp::BitAnd, args, ctx)?),
        "bitor_i32" => Some(bin_op(op_name, BinOp::BitOr, args, ctx)?),
        "bitxor_i32" => Some(bin_op(op_name, BinOp::BitXor, args, ctx)?),

        // --- 64-bit bitwise (bigint operands) ---
        // `&`, `|`, `^` and `~` on two in-range signed bigints stay in the
        // signed 64-bit range, so they need no wrapping.
        "bitand_i64" => Some(bin_op(op_name, BinOp::BitAnd, args, ctx)?),
        "bitor_i64" => Some(bin_op(op_name, BinOp::BitOr, args, ctx)?),
        "bitxor_i64" => Some(bin_op(op_name, BinOp::BitXor, args, ctx)?),
        "bitnot_i64" => Some(unary_op(op_name, UnaryOp::BitNot, args, ctx)?),
        // `BigInt.asIntN(64, a << (count & 63n))`: a bigint shift does not
        // wrap, so the result is wrapped to 64 bits, and the count is the low
        // 6 bits of the right operand (a bigint is two's complement for `&`,
        // so a negative count is masked too).
        "shl_i64" => {
            let value = lower_expr(arg(op_name, args, 0)?, ctx)?;
            let count = lower_expr(arg(op_name, args, 1)?, ctx)?;
            let masked = JsExpr::Binary {
                op: BinOp::BitAnd,
                lhs: Box::new(count),
                rhs: Box::new(JsExpr::Literal(
                    reincarnate_core::ir::value::Constant::Int64(63),
                )),
            };
            let shifted = JsExpr::Binary {
                op: BinOp::Shl,
                lhs: Box::new(value),
                rhs: Box::new(masked),
            };
            Some(JsExpr::Call {
                callee: Box::new(build_dotted_path("BigInt.asIntN")),
                args: vec![
                    JsExpr::Literal(reincarnate_core::ir::value::Constant::Int(64)),
                    shifted,
                ],
            })
        }

        // `BigInt.asIntN(64, a + b)` (and `-`, `*`, `/`): a bigint operation does
        // not wrap, so the exact result is wrapped to 64 bits.
        // A bigint `/` truncates toward zero.
        "add_i64" | "sub_i64" | "mul_i64" | "div_i64" => {
            let op = match op_name {
                "add_i64" => BinOp::Add,
                "sub_i64" => BinOp::Sub,
                "mul_i64" => BinOp::Mul,
                _ => BinOp::Div,
            };
            Some(JsExpr::Call {
                callee: Box::new(build_dotted_path("BigInt.asIntN")),
                args: vec![
                    JsExpr::Literal(reincarnate_core::ir::value::Constant::Int(64)),
                    bin_op(op_name, op, args, ctx)?,
                ],
            })
        }
        // Arithmetic right shift: `a >> (count & 63n)`. A bigint `>>` copies
        // the sign bit, and the result is within the 64-bit range, so it
        // needs no wrapping.
        "shr_i64" => {
            let value = lower_expr(arg(op_name, args, 0)?, ctx)?;
            let count = lower_expr(arg(op_name, args, 1)?, ctx)?;
            let masked = JsExpr::Binary {
                op: BinOp::BitAnd,
                lhs: Box::new(count),
                rhs: Box::new(JsExpr::Literal(
                    reincarnate_core::ir::value::Constant::Int64(63),
                )),
            };
            Some(JsExpr::Binary {
                op: BinOp::Shr,
                lhs: Box::new(value),
                rhs: Box::new(masked),
            })
        }
        // `BigInt(Math.trunc(x))`: the truncation makes the number whole, and
        // the caller guarantees it is finite and in the 64-bit range.
        "trunc_f64_i64" => Some(JsExpr::Call {
            callee: Box::new(JsExpr::Var("BigInt".to_string())),
            args: vec![JsExpr::Call {
                callee: Box::new(build_dotted_path("Math.trunc")),
                args: vec![lower_expr(arg(op_name, args, 0)?, ctx)?],
            }],
        }),

        // --- String primitives ---
        // `s.length`, `s.charCodeAt(i)`, `s.slice(start, end)`: a JavaScript
        // string is a sequence of UTF-16 code units, the unit of these
        // primitives.
        "string_length_str" => Some(JsExpr::Field {
            object: Box::new(lower_expr(arg(op_name, args, 0)?, ctx)?),
            field: "length".to_string(),
        }),
        "string_code_unit_at_str" => Some(method_call(op_name, 0, "charCodeAt", &[1], args, ctx)?),
        "string_slice_str" => Some(method_call(op_name, 0, "slice", &[1, 2], args, ctx)?),

        // The string iterator yields one string per code point.
        "string_character_count_str" => Some(JsExpr::Field {
            object: Box::new(characters(lower_expr(arg(op_name, args, 0)?, ctx)?)),
            field: "length".to_string(),
        }),
        "string_character_slice_str" => {
            let slice = JsExpr::Call {
                callee: Box::new(JsExpr::Field {
                    object: Box::new(characters(lower_expr(arg(op_name, args, 0)?, ctx)?)),
                    field: "slice".to_string(),
                }),
                args: vec![
                    lower_expr(arg(op_name, args, 1)?, ctx)?,
                    lower_expr(arg(op_name, args, 2)?, ctx)?,
                ],
            };
            Some(JsExpr::Call {
                callee: Box::new(JsExpr::Field {
                    object: Box::new(slice),
                    field: "join".to_string(),
                }),
                args: vec![JsExpr::Literal(
                    reincarnate_core::ir::value::Constant::String(String::new()),
                )],
            })
        }
        // `s.codePointAt(i)!`: undefined only beyond the end, which the
        // primitive excludes.
        "string_code_point_at_str" => Some(JsExpr::NonNull(Box::new(method_call(
            op_name,
            0,
            "codePointAt",
            &[1],
            args,
            ctx,
        )?))),
        "string_from_code_point_i32" => Some(JsExpr::Call {
            callee: Box::new(build_dotted_path("String.fromCodePoint")),
            args: vec![lower_expr(arg(op_name, args, 0)?, ctx)?],
        }),
        "string_index_of_str" => Some(method_call(op_name, 0, "indexOf", &[1, 2], args, ctx)?),

        // --- Numbers and their decimal digits ---
        // `x.toExponential(f)`: the digits of the exact value rounded to f + 1
        // significant digits, an exact tie rounded up ("let n be an integer for
        // which n / 10^(e - f) - x is as close to zero as possible. If there
        // are two such n, pick the larger n", ECMAScript Number.prototype.
        // toExponential), in the `d.ddde+X` form `format_e_f64` defines.
        "format_e_f64" => Some(method_call(op_name, 0, "toExponential", &[1], args, ctx)?),
        // `x.toFixed(f)`: the same rounding ("let n be an integer for which
        // n / 10^f - x is as close to zero as possible. If there are two such n,
        // pick the larger n"), with no exponent below 10^21.
        "format_f_f64" => Some(method_call(op_name, 0, "toFixed", &[1], args, ctx)?),
        // `Number(s)`: the number nearest to the decimal string `s`, whose
        // grammar `parse_f64_str` restricts to what `Number` reads the same way.
        "parse_f64_str" => Some(JsExpr::Call {
            callee: Box::new(JsExpr::Var("Number".to_string())),
            args: vec![lower_expr(arg(op_name, args, 0)?, ctx)?],
        }),
        // --- Unary ops ---
        "neg_f64" => Some(unary_op(op_name, UnaryOp::Neg, args, ctx)?),
        "bitnot_i32" => Some(unary_op(op_name, UnaryOp::BitNot, args, ctx)?),

        // --- Boolean NOT ---
        "not_bool" => Some(JsExpr::Not(Box::new(lower_expr(
            arg(op_name, args, 0)?,
            ctx,
        )?))),

        // --- Math 1-arg ---
        "sin_f64" => Some(math_call_1(op_name, "sin", args, ctx)?),
        "cos_f64" => Some(math_call_1(op_name, "cos", args, ctx)?),
        "tan_f64" => Some(math_call_1(op_name, "tan", args, ctx)?),
        "asin_f64" => Some(math_call_1(op_name, "asin", args, ctx)?),
        "acos_f64" => Some(math_call_1(op_name, "acos", args, ctx)?),
        "atan_f64" => Some(math_call_1(op_name, "atan", args, ctx)?),
        "sqrt_f64" => Some(math_call_1(op_name, "sqrt", args, ctx)?),
        "exp_f64" => Some(math_call_1(op_name, "exp", args, ctx)?),
        "ln_f64" => Some(math_call_1(op_name, "log", args, ctx)?),
        "log2_f64" => Some(math_call_1(op_name, "log2", args, ctx)?),
        "log10_f64" => Some(math_call_1(op_name, "log10", args, ctx)?),
        "abs_f64" => Some(math_call_1(op_name, "abs", args, ctx)?),
        "floor_f64" => Some(math_call_1(op_name, "floor", args, ctx)?),
        "ceil_f64" => Some(math_call_1(op_name, "ceil", args, ctx)?),
        "trunc_f64" => Some(math_call_1(op_name, "trunc", args, ctx)?),
        "round_f64_f32" => Some(math_call_1(op_name, "fround", args, ctx)?),
        "sign_f64" => Some(math_call_1(op_name, "sign", args, ctx)?),

        // --- Math 2-arg ---
        "atan2_f64" => Some(math_call_2(op_name, "atan2", args, ctx)?),
        "pow_f64" => Some(math_call_2(op_name, "pow", args, ctx)?),
        "hypot_f64" => Some(math_call_2(op_name, "hypot", args, ctx)?),
        "min_f64" => Some(JsExpr::Call {
            callee: Box::new(build_dotted_path("Math.min")),
            args: collect_chained_args("min_f64", args, ctx)?,
        }),
        "max_f64" => Some(JsExpr::Call {
            callee: Box::new(build_dotted_path("Math.max")),
            args: collect_chained_args("max_f64", args, ctx)?,
        }),

        // --- String operations ---
        "string_split_str" => Some(method_call(op_name, 0, "split", &[1], args, ctx)?),
        "string_join_arr" => Some(method_call(op_name, 0, "join", &[1], args, ctx)?),

        // --- Array operations ---
        "array_length_arr" => Some(JsExpr::Field {
            object: Box::new(lower_expr(arg(op_name, args, 0)?, ctx)?),
            field: "length".to_string(),
        }),
        "array_contains_arr" => Some(method_call(op_name, 0, "includes", &[1], args, ctx)?),
        // array_pop_arr(arr) -> arr.pop()
        "array_pop_arr" => Some(method_call(op_name, 0, "pop", &[], args, ctx)?),
        // array_delete_arr(arr, index, count) -> arr.splice(index, count)
        "array_delete_arr" => Some(method_call(op_name, 0, "splice", &[1, 2], args, ctx)?),
        // array_insert_arr(arr, index, val) -> arr.splice(index, 0, val)
        "array_insert_arr" => {
            let receiver = lower_expr(arg(op_name, args, 0)?, ctx)?;
            let index = lower_expr(arg(op_name, args, 1)?, ctx)?;
            let zero = JsExpr::Literal(reincarnate_core::ir::value::Constant::Float(0.0));
            let val = lower_expr(arg(op_name, args, 2)?, ctx)?;
            Some(JsExpr::Call {
                callee: Box::new(JsExpr::Field {
                    object: Box::new(receiver),
                    field: "splice".to_string(),
                }),
                args: vec![index, zero, val],
            })
        }
        // array_resize_arr(arr, newSize) -> arr.length = newSize
        "array_resize_arr" => Some(JsExpr::Assign {
            lhs: Box::new(JsExpr::Field {
                object: Box::new(lower_expr(arg(op_name, args, 0)?, ctx)?),
                field: "length".to_string(),
            }),
            rhs: Box::new(lower_expr(arg(op_name, args, 1)?, ctx)?),
        }),
        // array_get_index_arr(arr, value) -> arr.indexOf(value)
        "array_get_index_arr" => Some(method_call(op_name, 0, "indexOf", &[1], args, ctx)?),
        // --- Other ---

        // --- Comparison builtins ---
        "cmp_eq" => Some(JsExpr::Cmp {
            kind: CmpKind::Eq,
            lhs: Box::new(lower_expr(arg(op_name, args, 0)?, ctx)?),
            rhs: Box::new(lower_expr(arg(op_name, args, 1)?, ctx)?),
        }),
        "cmp_ne" => Some(JsExpr::Cmp {
            kind: CmpKind::Ne,
            lhs: Box::new(lower_expr(arg(op_name, args, 0)?, ctx)?),
            rhs: Box::new(lower_expr(arg(op_name, args, 1)?, ctx)?),
        }),
        "cmp_lt" => Some(JsExpr::Cmp {
            kind: CmpKind::Lt,
            lhs: Box::new(lower_expr(arg(op_name, args, 0)?, ctx)?),
            rhs: Box::new(lower_expr(arg(op_name, args, 1)?, ctx)?),
        }),
        "cmp_le" => Some(JsExpr::Cmp {
            kind: CmpKind::Le,
            lhs: Box::new(lower_expr(arg(op_name, args, 0)?, ctx)?),
            rhs: Box::new(lower_expr(arg(op_name, args, 1)?, ctx)?),
        }),
        "cmp_ge" => Some(JsExpr::Cmp {
            kind: CmpKind::Ge,
            lhs: Box::new(lower_expr(arg(op_name, args, 0)?, ctx)?),
            rhs: Box::new(lower_expr(arg(op_name, args, 1)?, ctx)?),
        }),
        "cmp_gt" => Some(JsExpr::Cmp {
            kind: CmpKind::Gt,
            lhs: Box::new(lower_expr(arg(op_name, args, 0)?, ctx)?),
            rhs: Box::new(lower_expr(arg(op_name, args, 1)?, ctx)?),
        }),

        // --- Not a core builtin ---
        _ => None,
    })
}
