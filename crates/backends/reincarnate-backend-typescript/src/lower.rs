//! Core AST → JS AST mechanical lowering pass.
//!
//! Converts the engine-agnostic `Stmt`/`Expr` tree into `JsStmt`/`JsExpr`
//! with a 1:1 structural mapping. The GameMaker runtime calls that have no
//! implementation of their own are resolved by a separate post-lowering pass
//! (`rewrites::gamemaker`).

use reincarnate_core::error::CoreError;
use reincarnate_core::ir::ast::{AstFunction, Expr, Stmt};
use reincarnate_core::ir::module::Module;
use reincarnate_core::ir::{CmpKind, Primitive, Type};
use reincarnate_core::project::FunctionBinding;
use std::collections::BTreeMap;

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
    /// Where the runtime implements the external functions, by function name.
    pub bindings: BTreeMap<String, FunctionBinding>,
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
        Stmt::Labeled { label, body } => JsStmt::Labeled {
            label: *label,
            body: lower_stmts(body, ctx)?,
        },
        Stmt::LabeledBreak { label } => JsStmt::LabeledBreak { label: *label },
        Stmt::LabeledContinue { label } => JsStmt::LabeledContinue { label: *label },

        Stmt::Switch {
            value,
            cases,
            default_body,
        } => JsStmt::Switch {
            value: lower_expr(value, ctx)?,
            cases: cases
                .iter()
                .map(|(values, stmts)| {
                    let values = values.iter().cloned().map(JsExpr::Literal).collect();
                    Ok((values, lower_stmts(stmts, ctx)?))
                })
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

/// Lower a call of a declared function by how that function is implemented.
fn lower_call(fname: &str, args: &[Expr], ctx: &LowerCtx) -> Result<JsExpr, CoreError> {
    if let Some(primitive) = Primitive::from_name(fname) {
        return lower_primitive(primitive, args, ctx);
    }
    match ctx.bindings.get(fname) {
        Some(FunctionBinding::Method(path)) => {
            return lower_method_call(fname, path.iter().map(String::as_str), args, ctx);
        }
        Some(FunctionBinding::Global(path)) => {
            return Ok(JsExpr::Call {
                callee: Box::new(global_path(path.iter().map(String::as_str))),
                args: lower_exprs(args, ctx)?,
            });
        }
        None => {}
    }
    // A function of the runtime object, which is its first argument.
    if ctx.stateful_names.contains(fname) {
        return lower_method_call(fname, [fname], args, ctx);
    }
    if let Some(expr) = lower_native_external(fname, args, ctx)? {
        return Ok(expr);
    }
    Ok(JsExpr::Call {
        callee: Box::new(JsExpr::Var(fname.to_string())),
        args: lower_exprs(args, ctx)?,
    })
}

/// `receiver.a.b(rest)`, where the receiver is the first argument and `path`
/// is `a`, `b`.
fn lower_method_call<'a>(
    fname: &str,
    path: impl IntoIterator<Item = &'a str>,
    args: &[Expr],
    ctx: &LowerCtx,
) -> Result<JsExpr, CoreError> {
    let Some((receiver, rest)) = args.split_first() else {
        return Err(CoreError::Project(format!(
            "call to `{fname}`, a method of its first argument, has no argument"
        )));
    };
    Ok(JsExpr::Call {
        callee: Box::new(member_path(lower_expr(receiver, ctx)?, path)),
        args: lower_exprs(rest, ctx)?,
    })
}

/// `object.a.b` for the path `a`, `b`.
fn member_path<'a>(object: JsExpr, path: impl IntoIterator<Item = &'a str>) -> JsExpr {
    path.into_iter()
        .fold(object, |object, field| JsExpr::Field {
            object: Box::new(object),
            field: field.to_string(),
        })
}

/// `a.b` in the global scope for the path `a`, `b`.
fn global_path<'a>(path: impl IntoIterator<Item = &'a str>) -> JsExpr {
    let mut path = path.into_iter();
    // `validate_runtime_config` refuses an empty path.
    let first = path.next().unwrap_or_default();
    member_path(JsExpr::Var(first.to_string()), path)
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
        callee: Box::new(global_path(["Math", method])),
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
        callee: Box::new(global_path(["Math", method])),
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

/// Whether [`lower_native_external`] implements the external function `name`
/// with a native construct, so that no function of the runtime has to exist.
///
/// Derived from `lower_native_external` itself (its arms are the only
/// definition of the set): the name is lowered against more arguments than any
/// arm reads, and `Some` means an arm matched.
pub fn is_native_external(name: &str) -> bool {
    let ctx = LowerCtx {
        self_param_name: None,
        stateful_names: Default::default(),
        rt_via_this: false,
        bindings: Default::default(),
    };
    let probe: Vec<Expr> = (0..8).map(|i| Expr::Var(format!("a{i}"))).collect();
    matches!(lower_native_external(name, &probe, &ctx), Ok(Some(_)))
}

/// `Array.from(s)`: the characters (code points) of the string `s`.
fn characters(s: JsExpr) -> JsExpr {
    JsExpr::Call {
        callee: Box::new(global_path(["Array", "from"])),
        args: vec![s],
    }
}

/// The TypeScript for a call of a core primitive.
fn lower_primitive(
    primitive: Primitive,
    args: &[Expr],
    ctx: &LowerCtx,
) -> Result<JsExpr, CoreError> {
    let op_name = primitive.name();
    Ok(match primitive {
        // --- Arithmetic binary ---
        Primitive::AddF64 | Primitive::ConcatStr => bin_op(op_name, BinOp::Add, args, ctx)?,
        // Wrapping 32-bit addition: the exact double sum of two int32 values
        // wrapped back to int32 by ToInt32.
        Primitive::AddI32 => JsExpr::Binary {
            op: BinOp::BitOr,
            lhs: Box::new(bin_op(op_name, BinOp::Add, args, ctx)?),
            rhs: Box::new(JsExpr::Literal(reincarnate_core::ir::value::Constant::Int(
                0,
            ))),
        },
        // Wrapping 32-bit subtraction: the exact double difference of two
        // int32 values wrapped back to int32 by ToInt32.
        Primitive::SubI32 => JsExpr::Binary {
            op: BinOp::BitOr,
            lhs: Box::new(bin_op(op_name, BinOp::Sub, args, ctx)?),
            rhs: Box::new(JsExpr::Literal(reincarnate_core::ir::value::Constant::Int(
                0,
            ))),
        },
        // Wrapping 32-bit multiplication: the product of two int32 values can
        // exceed 2^53, so `a * b` rounded and then wrapped is not the wrapped
        // product; `Math.imul` is exactly the low 32 bits.
        Primitive::MulI32 => math_call_2(op_name, "imul", args, ctx)?,
        Primitive::SubF64 => bin_op(op_name, BinOp::Sub, args, ctx)?,
        Primitive::MulF64 => bin_op(op_name, BinOp::Mul, args, ctx)?,
        Primitive::DivF64 => bin_op(op_name, BinOp::Div, args, ctx)?,
        Primitive::RemF64 => bin_op(op_name, BinOp::Rem, args, ctx)?,

        // --- Bitwise binary ---
        Primitive::ShlI32 => bin_op(op_name, BinOp::Shl, args, ctx)?,
        Primitive::ShrI32 => bin_op(op_name, BinOp::Shr, args, ctx)?,
        Primitive::LshrI32 => bin_op(op_name, BinOp::Ushr, args, ctx)?,
        Primitive::BitandI32 => bin_op(op_name, BinOp::BitAnd, args, ctx)?,
        Primitive::BitorI32 => bin_op(op_name, BinOp::BitOr, args, ctx)?,
        Primitive::BitxorI32 => bin_op(op_name, BinOp::BitXor, args, ctx)?,

        // --- 64-bit bitwise (bigint operands) ---
        // `&`, `|`, `^` and `~` on two in-range signed bigints stay in the
        // signed 64-bit range, so they need no wrapping.
        Primitive::BitandI64 => bin_op(op_name, BinOp::BitAnd, args, ctx)?,
        Primitive::BitorI64 => bin_op(op_name, BinOp::BitOr, args, ctx)?,
        Primitive::BitxorI64 => bin_op(op_name, BinOp::BitXor, args, ctx)?,
        Primitive::BitnotI64 => unary_op(op_name, UnaryOp::BitNot, args, ctx)?,
        // `BigInt.asIntN(64, a << (count & 63n))`: a bigint shift does not
        // wrap, so the result is wrapped to 64 bits, and the count is the low
        // 6 bits of the right operand (a bigint is two's complement for `&`,
        // so a negative count is masked too).
        Primitive::ShlI64 => {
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
            JsExpr::Call {
                callee: Box::new(global_path(["BigInt", "asIntN"])),
                args: vec![
                    JsExpr::Literal(reincarnate_core::ir::value::Constant::Int(64)),
                    shifted,
                ],
            }
        }

        // `BigInt.asIntN(64, a + b)` (and `-`, `*`, `/`): a bigint operation does
        // not wrap, so the exact result is wrapped to 64 bits.
        // A bigint `/` truncates toward zero.
        Primitive::AddI64 | Primitive::SubI64 | Primitive::MulI64 | Primitive::DivI64 => {
            let op = match primitive {
                Primitive::AddI64 => BinOp::Add,
                Primitive::SubI64 => BinOp::Sub,
                Primitive::MulI64 => BinOp::Mul,
                _ => BinOp::Div,
            };
            JsExpr::Call {
                callee: Box::new(global_path(["BigInt", "asIntN"])),
                args: vec![
                    JsExpr::Literal(reincarnate_core::ir::value::Constant::Int(64)),
                    bin_op(op_name, op, args, ctx)?,
                ],
            }
        }
        // Arithmetic right shift: `a >> (count & 63n)`. A bigint `>>` copies
        // the sign bit, and the result is within the 64-bit range, so it
        // needs no wrapping.
        Primitive::ShrI64 => {
            let value = lower_expr(arg(op_name, args, 0)?, ctx)?;
            let count = lower_expr(arg(op_name, args, 1)?, ctx)?;
            let masked = JsExpr::Binary {
                op: BinOp::BitAnd,
                lhs: Box::new(count),
                rhs: Box::new(JsExpr::Literal(
                    reincarnate_core::ir::value::Constant::Int64(63),
                )),
            };
            JsExpr::Binary {
                op: BinOp::Shr,
                lhs: Box::new(value),
                rhs: Box::new(masked),
            }
        }
        // `BigInt(Math.trunc(x))`: the truncation makes the number whole, and
        // the caller guarantees it is finite and in the 64-bit range.
        Primitive::TruncF64I64 => JsExpr::Call {
            callee: Box::new(JsExpr::Var("BigInt".to_string())),
            args: vec![JsExpr::Call {
                callee: Box::new(global_path(["Math", "trunc"])),
                args: vec![lower_expr(arg(op_name, args, 0)?, ctx)?],
            }],
        },

        // --- String primitives ---
        // `s.length`, `s.charCodeAt(i)`, `s.slice(start, end)`: a JavaScript
        // string is a sequence of UTF-16 code units, the unit of these
        // primitives.
        Primitive::StringLengthStr => JsExpr::Field {
            object: Box::new(lower_expr(arg(op_name, args, 0)?, ctx)?),
            field: "length".to_string(),
        },
        Primitive::StringCodeUnitAtStr => method_call(op_name, 0, "charCodeAt", &[1], args, ctx)?,
        Primitive::StringSliceStr => method_call(op_name, 0, "slice", &[1, 2], args, ctx)?,
        // The string iterator yields one string per code point.
        Primitive::StringCharacterCountStr => JsExpr::Field {
            object: Box::new(characters(lower_expr(arg(op_name, args, 0)?, ctx)?)),
            field: "length".to_string(),
        },
        Primitive::StringCharacterSliceStr => {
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
            JsExpr::Call {
                callee: Box::new(JsExpr::Field {
                    object: Box::new(slice),
                    field: "join".to_string(),
                }),
                args: vec![JsExpr::Literal(
                    reincarnate_core::ir::value::Constant::String(String::new()),
                )],
            }
        }
        // `s.codePointAt(i)!`: undefined only beyond the end, which the
        // primitive excludes.
        Primitive::StringCodePointAtStr => JsExpr::NonNull(Box::new(method_call(
            op_name,
            0,
            "codePointAt",
            &[1],
            args,
            ctx,
        )?)),
        Primitive::StringFromCodePointI32 => JsExpr::Call {
            callee: Box::new(global_path(["String", "fromCodePoint"])),
            args: vec![lower_expr(arg(op_name, args, 0)?, ctx)?],
        },
        Primitive::StringIndexOfStr => method_call(op_name, 0, "indexOf", &[1, 2], args, ctx)?,
        Primitive::RoundF64F32 => math_call_1(op_name, "fround", args, ctx)?,
        // `x.toFixed(f)`: the rounding of `toExponential` below ("let n be an
        // integer for which n / 10^f - x is as close to zero as possible. If
        // there are two such n, pick the larger n"), with no exponent below 10^21.
        Primitive::FormatFF64 => method_call(op_name, 0, "toFixed", &[1], args, ctx)?,

        // --- Numbers and their decimal digits ---
        // `x.toExponential(f)`: the digits of the exact value rounded to f + 1
        // significant digits, an exact tie rounded up ("let n be an integer for
        // which n / 10^(e - f) - x is as close to zero as possible. If there
        // are two such n, pick the larger n", ECMAScript Number.prototype.
        // toExponential), in the `d.ddde+X` form `format_e_f64` defines.
        Primitive::FormatEF64 => method_call(op_name, 0, "toExponential", &[1], args, ctx)?,
        // `Number(s)`: the number nearest to the decimal string `s`, whose
        // grammar `parse_f64_str` restricts to what `Number` reads the same way.
        Primitive::ParseF64Str => JsExpr::Call {
            callee: Box::new(JsExpr::Var("Number".to_string())),
            args: vec![lower_expr(arg(op_name, args, 0)?, ctx)?],
        },
        // --- Unary ops ---
        Primitive::NegF64 => unary_op(op_name, UnaryOp::Neg, args, ctx)?,
        Primitive::BitnotI32 => unary_op(op_name, UnaryOp::BitNot, args, ctx)?,

        // --- Boolean NOT ---
        Primitive::NotBool => JsExpr::Not(Box::new(lower_expr(arg(op_name, args, 0)?, ctx)?)),

        // --- Math 1-arg ---
        Primitive::SinF64 => math_call_1(op_name, "sin", args, ctx)?,
        Primitive::CosF64 => math_call_1(op_name, "cos", args, ctx)?,
        Primitive::TanF64 => math_call_1(op_name, "tan", args, ctx)?,
        Primitive::AsinF64 => math_call_1(op_name, "asin", args, ctx)?,
        Primitive::AcosF64 => math_call_1(op_name, "acos", args, ctx)?,
        Primitive::AtanF64 => math_call_1(op_name, "atan", args, ctx)?,
        Primitive::SqrtF64 => math_call_1(op_name, "sqrt", args, ctx)?,
        Primitive::ExpF64 => math_call_1(op_name, "exp", args, ctx)?,
        Primitive::LnF64 => math_call_1(op_name, "log", args, ctx)?,
        Primitive::Log2F64 => math_call_1(op_name, "log2", args, ctx)?,
        Primitive::Log10F64 => math_call_1(op_name, "log10", args, ctx)?,
        Primitive::AbsF64 => math_call_1(op_name, "abs", args, ctx)?,
        Primitive::FloorF64 => math_call_1(op_name, "floor", args, ctx)?,
        Primitive::CeilF64 => math_call_1(op_name, "ceil", args, ctx)?,
        Primitive::TruncF64 => math_call_1(op_name, "trunc", args, ctx)?,
        Primitive::SignF64 => math_call_1(op_name, "sign", args, ctx)?,

        // --- Math 2-arg ---
        Primitive::Atan2F64 => math_call_2(op_name, "atan2", args, ctx)?,
        Primitive::PowF64 => math_call_2(op_name, "pow", args, ctx)?,
        Primitive::HypotF64 => math_call_2(op_name, "hypot", args, ctx)?,
        Primitive::MinF64 => JsExpr::Call {
            callee: Box::new(global_path(["Math", "min"])),
            args: collect_chained_args("min_f64", args, ctx)?,
        },
        Primitive::MaxF64 => JsExpr::Call {
            callee: Box::new(global_path(["Math", "max"])),
            args: collect_chained_args("max_f64", args, ctx)?,
        },

        // --- String operations ---
        Primitive::StringSplitStr => method_call(op_name, 0, "split", &[1], args, ctx)?,
        Primitive::StringJoinArr => method_call(op_name, 0, "join", &[1], args, ctx)?,

        // --- Array operations ---
        Primitive::ArrayLengthArr => JsExpr::Field {
            object: Box::new(lower_expr(arg(op_name, args, 0)?, ctx)?),
            field: "length".to_string(),
        },
        Primitive::ArrayContainsArr => method_call(op_name, 0, "includes", &[1], args, ctx)?,
        // --- Other ---

        // --- Comparison builtins ---
        Primitive::CmpEq => JsExpr::Cmp {
            kind: CmpKind::Eq,
            lhs: Box::new(lower_expr(arg(op_name, args, 0)?, ctx)?),
            rhs: Box::new(lower_expr(arg(op_name, args, 1)?, ctx)?),
        },
        Primitive::CmpNe => JsExpr::Cmp {
            kind: CmpKind::Ne,
            lhs: Box::new(lower_expr(arg(op_name, args, 0)?, ctx)?),
            rhs: Box::new(lower_expr(arg(op_name, args, 1)?, ctx)?),
        },
        Primitive::CmpLt => JsExpr::Cmp {
            kind: CmpKind::Lt,
            lhs: Box::new(lower_expr(arg(op_name, args, 0)?, ctx)?),
            rhs: Box::new(lower_expr(arg(op_name, args, 1)?, ctx)?),
        },
        Primitive::CmpLe => JsExpr::Cmp {
            kind: CmpKind::Le,
            lhs: Box::new(lower_expr(arg(op_name, args, 0)?, ctx)?),
            rhs: Box::new(lower_expr(arg(op_name, args, 1)?, ctx)?),
        },
        Primitive::CmpGe => JsExpr::Cmp {
            kind: CmpKind::Ge,
            lhs: Box::new(lower_expr(arg(op_name, args, 0)?, ctx)?),
            rhs: Box::new(lower_expr(arg(op_name, args, 1)?, ctx)?),
        },
        Primitive::CmpGt => JsExpr::Cmp {
            kind: CmpKind::Gt,
            lhs: Box::new(lower_expr(arg(op_name, args, 0)?, ctx)?),
            rhs: Box::new(lower_expr(arg(op_name, args, 1)?, ctx)?),
        },
        // The linear emitter turns these into control flow before a backend
        // sees them; a call that reaches here means the same.
        Primitive::AndBool => JsExpr::LogicalAnd {
            lhs: Box::new(lower_expr(arg(op_name, args, 0)?, ctx)?),
            rhs: Box::new(lower_expr(arg(op_name, args, 1)?, ctx)?),
        },
        Primitive::OrBool => JsExpr::LogicalOr {
            lhs: Box::new(lower_expr(arg(op_name, args, 0)?, ctx)?),
            rhs: Box::new(lower_expr(arg(op_name, args, 1)?, ctx)?),
        },
        Primitive::Select => JsExpr::Ternary {
            cond: Box::new(lower_expr(arg(op_name, args, 0)?, ctx)?),
            then_val: Box::new(lower_expr(arg(op_name, args, 1)?, ctx)?),
            else_val: Box::new(lower_expr(arg(op_name, args, 2)?, ctx)?),
        },
    })
}

/// The TypeScript for a call of an external function that this backend
/// implements with a native construct instead of a function of the runtime.
/// `None` if `op_name` is not one.
fn lower_native_external(
    op_name: &str,
    args: &[Expr],
    ctx: &LowerCtx,
) -> Result<Option<JsExpr>, CoreError> {
    Ok(match op_name {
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
        _ => None,
    })
}
