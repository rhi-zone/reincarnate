//! Twine-specific JsExpr → JsExpr rewrite pass.
//!
//! Shared tree traversal dispatches to engine-specific sub-modules:
//! - `engine` — Harlowe.Engine dispatch-string resolution
//! - `sugarcube` — SugarCube.Engine native JS construct rewrites
//!
//! All other SystemCalls pass through to runtime modules via the printer's
//! `SystemCall` fallback + auto-import machinery.

mod engine;
mod sugarcube;

use reincarnate_core::error::CoreError;

use crate::js_ast::{JsExpr, JsFunction, JsStmt};

/// Rewrite a function's body, resolving Twine SystemCalls that map
/// to native JS constructs.
pub fn rewrite_twine_function(mut func: JsFunction) -> Result<JsFunction, CoreError> {
    rewrite_stmts(&mut func.body)?;
    Ok(func)
}

fn rewrite_stmts(stmts: &mut [JsStmt]) -> Result<(), CoreError> {
    for stmt in stmts.iter_mut() {
        rewrite_stmt(stmt)?;
    }
    Ok(())
}

fn rewrite_stmt(stmt: &mut JsStmt) -> Result<(), CoreError> {
    match stmt {
        JsStmt::VarDecl { init, .. } => {
            if let Some(expr) = init {
                rewrite_expr(expr)?;
            }
        }
        JsStmt::Assign { target, value } => {
            rewrite_expr(target)?;
            rewrite_expr(value)?;
        }
        JsStmt::CompoundAssign { target, value, .. } => {
            rewrite_expr(target)?;
            rewrite_expr(value)?;
        }
        JsStmt::Expr(e) => rewrite_expr(e)?,
        JsStmt::Return(Some(e)) => rewrite_expr(e)?,
        JsStmt::Return(None) => {}
        JsStmt::If {
            cond,
            then_body,
            else_body,
        } => {
            rewrite_expr(cond)?;
            rewrite_stmts(then_body)?;
            rewrite_stmts(else_body)?;
        }
        JsStmt::While { cond, body } => {
            rewrite_expr(cond)?;
            rewrite_stmts(body)?;
        }
        JsStmt::For {
            init,
            cond,
            update,
            body,
        } => {
            rewrite_stmts(init)?;
            rewrite_expr(cond)?;
            rewrite_stmts(update)?;
            rewrite_stmts(body)?;
        }
        JsStmt::Loop { body } => rewrite_stmts(body)?,
        JsStmt::ForOf { iterable, body, .. } => {
            rewrite_expr(iterable)?;
            rewrite_stmts(body)?;
        }
        JsStmt::Throw(e) => rewrite_expr(e)?,
        JsStmt::Switch {
            value,
            cases,
            default_body,
        } => {
            rewrite_expr(value)?;
            for (_, stmts) in cases {
                rewrite_stmts(stmts)?;
            }
            rewrite_stmts(default_body)?;
        }
        JsStmt::Break | JsStmt::Continue | JsStmt::LabeledBreak { .. } => {}
    }
    Ok(())
}

fn rewrite_expr(expr: &mut JsExpr) -> Result<(), CoreError> {
    // Recurse into children first.
    rewrite_expr_children(expr)?;

    // Then attempt to resolve SystemCall patterns.
    let replacement = match expr {
        JsExpr::SystemCall {
            system,
            method,
            args,
        } => try_rewrite_system_call(system, method, args)?,
        _ => None,
    };

    if let Some(new_expr) = replacement {
        *expr = new_expr;
    }
    Ok(())
}

fn rewrite_expr_children(expr: &mut JsExpr) -> Result<(), CoreError> {
    match expr {
        JsExpr::Binary { lhs, rhs, .. }
        | JsExpr::Cmp { lhs, rhs, .. }
        | JsExpr::LooseEq { lhs, rhs }
        | JsExpr::LooseNe { lhs, rhs } => {
            rewrite_expr(lhs)?;
            rewrite_expr(rhs)?;
        }
        JsExpr::LogicalOr { lhs, rhs } | JsExpr::LogicalAnd { lhs, rhs } => {
            rewrite_expr(lhs)?;
            rewrite_expr(rhs)?;
        }
        JsExpr::Unary { expr: inner, .. } => rewrite_expr(inner)?,
        JsExpr::Not(inner) | JsExpr::PostIncrement(inner) | JsExpr::Spread(inner) => {
            rewrite_expr(inner)?
        }
        JsExpr::Field { object, .. } => rewrite_expr(object)?,
        JsExpr::Index { collection, index } => {
            rewrite_expr(collection)?;
            rewrite_expr(index)?;
        }
        JsExpr::Call { callee, args } => {
            rewrite_expr(callee)?;
            for arg in args {
                rewrite_expr(arg)?;
            }
        }
        JsExpr::Ternary {
            cond,
            then_val,
            else_val,
        } => {
            rewrite_expr(cond)?;
            rewrite_expr(then_val)?;
            rewrite_expr(else_val)?;
        }
        JsExpr::ArrayInit(items) | JsExpr::TupleInit(items) => {
            for item in items {
                rewrite_expr(item)?;
            }
        }
        JsExpr::ObjectInit(fields) => {
            for (_, val) in fields {
                rewrite_expr(val)?;
            }
        }
        JsExpr::New { callee, args } => {
            rewrite_expr(callee)?;
            for arg in args {
                rewrite_expr(arg)?;
            }
        }
        JsExpr::TypeOf(inner) => rewrite_expr(inner)?,
        JsExpr::In { key, object } => {
            rewrite_expr(key)?;
            rewrite_expr(object)?;
        }
        JsExpr::Delete { object, key } => {
            rewrite_expr(object)?;
            rewrite_expr(key)?;
        }
        JsExpr::Cast { expr: inner, .. } | JsExpr::TypeCheck { expr: inner, .. } => {
            rewrite_expr(inner)?;
        }
        JsExpr::ArrowFunction { body, .. } => rewrite_stmts(body)?,
        JsExpr::SuperCall(args) | JsExpr::SuperMethodCall { args, .. } => {
            for arg in args {
                rewrite_expr(arg)?;
            }
        }
        JsExpr::SuperGet(_) => {}
        JsExpr::SuperSet { value, .. } => rewrite_expr(value)?,
        JsExpr::GeneratorCreate { args, .. } => {
            for arg in args {
                rewrite_expr(arg)?;
            }
        }
        JsExpr::GeneratorResume(inner) => rewrite_expr(inner)?,
        JsExpr::Yield(inner) => {
            if let Some(e) = inner {
                rewrite_expr(e)?;
            }
        }
        JsExpr::NonNull(inner) => rewrite_expr(inner)?,
        JsExpr::NullCoalesceAssign { target, value } => {
            rewrite_expr(target)?;
            rewrite_expr(value)?;
        }
        JsExpr::Assign { lhs, rhs } => {
            rewrite_expr(lhs)?;
            rewrite_expr(rhs)?;
        }
        JsExpr::Activation => {}
        JsExpr::SystemCall { args, .. } => {
            for arg in args {
                rewrite_expr(arg)?;
            }
        }
        JsExpr::Literal(_) | JsExpr::Var(_) | JsExpr::Regex(_) | JsExpr::This => {}
    }
    Ok(())
}

/// Dispatch a SystemCall to the appropriate engine-specific rewriter.
fn try_rewrite_system_call(
    system: &str,
    method: &str,
    args: &mut Vec<JsExpr>,
) -> Result<Option<JsExpr>, CoreError> {
    if system == "Harlowe.Engine" {
        return engine::try_rewrite(method, args);
    }
    if system == "SugarCube.Engine" {
        return sugarcube::try_rewrite(method, args);
    }
    Ok(None)
}
