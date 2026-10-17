//! Engine-agnostic AST passes for the TypeScript backend.
//!
//! These run after engine-specific rewrites and before printing. Only passes
//! that are provably semantics-preserving syntactic idiom lowerings live here.

use reincarnate_core::ir::value::Constant;

use crate::js_ast::{JsExpr, JsStmt};

// ---------------------------------------------------------------------------
// Boolean return simplification
// ---------------------------------------------------------------------------

/// Simplify `if (cond) { return true; } else { return false; }` → `return cond;`
/// and `if (cond) { return false; } else { return true; }` → `return !cond;`.
pub fn simplify_boolean_returns(body: &mut [JsStmt]) {
    // Recurse into nested bodies first.
    for stmt in body.iter_mut() {
        match stmt {
            JsStmt::If {
                then_body,
                else_body,
                ..
            } => {
                simplify_boolean_returns(then_body);
                simplify_boolean_returns(else_body);
            }
            JsStmt::While { body, .. } | JsStmt::Loop { body } | JsStmt::ForOf { body, .. } => {
                simplify_boolean_returns(body);
            }
            JsStmt::For {
                init, body, update, ..
            } => {
                simplify_boolean_returns(init);
                simplify_boolean_returns(body);
                simplify_boolean_returns(update);
            }
            JsStmt::Switch {
                cases,
                default_body,
                ..
            } => {
                for (_, case_body) in cases {
                    simplify_boolean_returns(case_body);
                }
                simplify_boolean_returns(default_body);
            }
            JsStmt::Dispatch { blocks, .. } => {
                for (_, block_body) in blocks {
                    simplify_boolean_returns(block_body);
                }
            }
            _ => {}
        }
    }

    // Now simplify at this level.
    let mut i = 0;
    while i < body.len() {
        let replaced = if let JsStmt::If {
            cond,
            then_body,
            else_body,
        } = &body[i]
        {
            match (
                returns_bool_literal(then_body),
                returns_bool_literal(else_body),
            ) {
                // if (cond) { return true; } else { return false; } → return cond;
                // Only when cond is known-boolean to avoid returning non-boolean values.
                (Some(true), Some(false)) if is_boolean_expr(cond) => {
                    Some(JsStmt::Return(Some(cond.clone())))
                }
                // if (cond) { return false; } else { return true; } → return !cond;
                (Some(false), Some(true)) if is_boolean_expr(cond) => {
                    Some(JsStmt::Return(Some(JsExpr::Not(Box::new(cond.clone())))))
                }
                _ => None,
            }
        } else {
            None
        };

        if let Some(replacement) = replaced {
            body[i] = replacement;
        }
        i += 1;
    }
}

/// Hoist else bodies when then-body ends in a terminal (return/throw/break/continue).
/// `if (c) { ...; return X; } else { S1; S2; }` → `if (c) { ...; return X; } S1; S2;`
pub fn hoist_else_after_terminal(body: &mut Vec<JsStmt>) {
    // Recurse into nested bodies first.
    for stmt in body.iter_mut() {
        match stmt {
            JsStmt::If {
                then_body,
                else_body,
                ..
            } => {
                hoist_else_after_terminal(then_body);
                hoist_else_after_terminal(else_body);
            }
            JsStmt::While { body, .. } | JsStmt::Loop { body } | JsStmt::ForOf { body, .. } => {
                hoist_else_after_terminal(body);
            }
            JsStmt::For {
                init, body, update, ..
            } => {
                hoist_else_after_terminal(init);
                hoist_else_after_terminal(body);
                hoist_else_after_terminal(update);
            }
            JsStmt::Switch {
                cases,
                default_body,
                ..
            } => {
                for (_, case_body) in cases {
                    hoist_else_after_terminal(case_body);
                }
                hoist_else_after_terminal(default_body);
            }
            JsStmt::Dispatch { blocks, .. } => {
                for (_, block_body) in blocks {
                    hoist_else_after_terminal(block_body);
                }
            }
            _ => {}
        }
    }

    // Recurse into expressions containing arrow function bodies.
    for stmt in body.iter_mut() {
        hoist_else_in_stmt_exprs(stmt);
    }

    let mut i = 0;
    while i < body.len() {
        let hoist = if let JsStmt::If {
            then_body,
            else_body,
            ..
        } = &body[i]
        {
            !else_body.is_empty() && crate::ast_printer::ends_with_terminal(then_body)
        } else {
            false
        };
        if hoist {
            if let JsStmt::If { else_body, .. } = &mut body[i] {
                let hoisted = std::mem::take(else_body);
                let insert_at = i + 1;
                for (j, stmt) in hoisted.into_iter().enumerate() {
                    body.insert(insert_at + j, stmt);
                }
            }
        }
        i += 1;
    }
}

/// Walk all expressions in a statement, applying `hoist_else_after_terminal` to any
/// arrow function bodies found. This extends the pass to cover closures.
fn hoist_else_in_stmt_exprs(stmt: &mut JsStmt) {
    match stmt {
        JsStmt::VarDecl { init: Some(e), .. } | JsStmt::Expr(e) | JsStmt::Return(Some(e)) => {
            hoist_else_in_expr(e);
        }
        JsStmt::Assign { target, value } | JsStmt::CompoundAssign { target, value, .. } => {
            hoist_else_in_expr(target);
            hoist_else_in_expr(value);
        }
        JsStmt::Throw(e) => hoist_else_in_expr(e),
        // If/While/Loop/For/ForOf/Switch/Dispatch are handled by the main recursion
        _ => {}
    }
}

/// Walk an expression tree, applying `hoist_else_after_terminal` to any arrow function bodies.
fn hoist_else_in_expr(expr: &mut JsExpr) {
    match expr {
        JsExpr::ArrowFunction { body, .. } => {
            hoist_else_after_terminal(body);
        }
        JsExpr::Binary { lhs, rhs, .. } | JsExpr::Cmp { lhs, rhs, .. } => {
            hoist_else_in_expr(lhs);
            hoist_else_in_expr(rhs);
        }
        JsExpr::LogicalOr { lhs, rhs } | JsExpr::LogicalAnd { lhs, rhs } => {
            hoist_else_in_expr(lhs);
            hoist_else_in_expr(rhs);
        }
        JsExpr::Unary { expr: e, .. }
        | JsExpr::Not(e)
        | JsExpr::PostIncrement(e)
        | JsExpr::Spread(e)
        | JsExpr::Cast { expr: e, .. }
        | JsExpr::TypeCheck { expr: e, .. }
        | JsExpr::TypeOf(e)
        | JsExpr::GeneratorResume(e)
        | JsExpr::NonNull(e) => hoist_else_in_expr(e),
        JsExpr::Field { object, .. } => hoist_else_in_expr(object),
        JsExpr::Index { collection, index } => {
            hoist_else_in_expr(collection);
            hoist_else_in_expr(index);
        }
        JsExpr::Ternary {
            cond,
            then_val,
            else_val,
        } => {
            hoist_else_in_expr(cond);
            hoist_else_in_expr(then_val);
            hoist_else_in_expr(else_val);
        }
        JsExpr::Call { callee, args } | JsExpr::New { callee, args } => {
            hoist_else_in_expr(callee);
            for a in args {
                hoist_else_in_expr(a);
            }
        }
        JsExpr::ArrayInit(elems) | JsExpr::TupleInit(elems) => {
            for e in elems {
                hoist_else_in_expr(e);
            }
        }
        JsExpr::ObjectInit(pairs) => {
            for (_, v) in pairs {
                hoist_else_in_expr(v);
            }
        }
        JsExpr::In { key, object } | JsExpr::Delete { key, object } => {
            hoist_else_in_expr(key);
            hoist_else_in_expr(object);
        }
        JsExpr::NullCoalesceAssign { target, value } => {
            hoist_else_in_expr(target);
            hoist_else_in_expr(value);
        }
        JsExpr::SuperSet { value, .. } => hoist_else_in_expr(value),
        JsExpr::SuperCall(args)
        | JsExpr::SuperMethodCall { args, .. }
        | JsExpr::GeneratorCreate { args, .. } => {
            for a in args {
                hoist_else_in_expr(a);
            }
        }
        JsExpr::SystemCall { args, .. } => {
            for a in args {
                hoist_else_in_expr(a);
            }
        }
        JsExpr::Yield(Some(e)) => hoist_else_in_expr(e),
        // Leaf nodes — no sub-expressions
        _ => {}
    }
}

/// If `body` is exactly `[Return(Literal(Bool(b)))]`, return `Some(b)`.
fn returns_bool_literal(body: &[JsStmt]) -> Option<bool> {
    if body.len() == 1 {
        if let JsStmt::Return(Some(JsExpr::Literal(Constant::Bool(b)))) = &body[0] {
            return Some(*b);
        }
    }
    None
}

/// Check if an expression is known to produce a boolean result.
/// Only matches expressions whose JS result is always a boolean: comparisons,
/// negation, `in`, and boolean literals. `&&`/`||` yield an operand, not a boolean.
fn is_boolean_expr(expr: &JsExpr) -> bool {
    matches!(
        expr,
        JsExpr::Cmp { .. }
            | JsExpr::Not(_)
            | JsExpr::Literal(Constant::Bool(_))
            | JsExpr::In { .. }
    )
}
