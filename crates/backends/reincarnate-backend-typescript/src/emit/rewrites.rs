use std::collections::HashSet;

use reincarnate_core::ir::{Constant, Visibility};

use crate::js_ast::{JsExpr, JsStmt};

// ---------------------------------------------------------------------------
// Global assignment rewriting (ESM compatibility)
// ---------------------------------------------------------------------------

/// Rewrite assignments to mutable globals into setter function calls.
///
/// ES modules make `import { x }` a read-only binding. To write to `x` from
/// another module, the exporting module provides `$set_x(v)`. This pass
/// rewrites `x = v` → `$set_x(v)` and `x op= v` → `$set_x(x op v)`.
///
/// Skips variables that have a local `VarDecl` in an enclosing or current scope,
/// since those shadow the global name.
pub(super) fn rewrite_global_assignments(body: &mut [JsStmt], mutable_globals: &HashSet<String>) {
    if mutable_globals.is_empty() {
        return;
    }
    rewrite_global_assignments_inner(body, mutable_globals, &HashSet::new());
}

fn rewrite_global_assignments_inner(
    body: &mut [JsStmt],
    mutable_globals: &HashSet<String>,
    parent_locals: &HashSet<String>,
) {
    // Accumulate local declarations from this scope and parent scopes.
    let mut local_decls = parent_locals.clone();
    for s in body.iter() {
        if let JsStmt::VarDecl { name, .. } = s {
            local_decls.insert(name.clone());
        }
    }

    for stmt in body.iter_mut() {
        match stmt {
            JsStmt::Assign {
                target: JsExpr::Var(name),
                ..
            } if mutable_globals.contains(name.as_str())
                && !local_decls.contains(name.as_str()) =>
            {
                // Replace: `name = value` → `$set_name(value)`
                let setter = format!("$set_{name}");
                let dummy = JsExpr::Literal(Constant::Null);
                if let JsStmt::Assign { value, .. } =
                    std::mem::replace(stmt, JsStmt::Expr(dummy.clone()))
                {
                    *stmt = JsStmt::Expr(JsExpr::Call {
                        callee: Box::new(JsExpr::Var(setter)),
                        args: vec![value],
                    });
                }
            }
            JsStmt::CompoundAssign {
                target: JsExpr::Var(name),
                ..
            } if mutable_globals.contains(name.as_str())
                && !local_decls.contains(name.as_str()) =>
            {
                // Replace: `name op= value` → `$set_name(name op value)`
                let var_name = name.clone();
                let setter = format!("$set_{var_name}");
                let dummy = JsExpr::Literal(Constant::Null);
                if let JsStmt::CompoundAssign { op, value, .. } =
                    std::mem::replace(stmt, JsStmt::Expr(dummy.clone()))
                {
                    *stmt = JsStmt::Expr(JsExpr::Call {
                        callee: Box::new(JsExpr::Var(setter)),
                        args: vec![JsExpr::Binary {
                            op,
                            lhs: Box::new(JsExpr::Var(var_name)),
                            rhs: Box::new(value),
                        }],
                    });
                }
            }
            // Recurse into nested bodies.
            JsStmt::If {
                then_body,
                else_body,
                ..
            } => {
                rewrite_global_assignments_inner(then_body, mutable_globals, &local_decls);
                rewrite_global_assignments_inner(else_body, mutable_globals, &local_decls);
            }
            JsStmt::While { body, .. }
            | JsStmt::Loop { body }
            | JsStmt::Labeled { body, .. }
            | JsStmt::ForOf { body, .. } => {
                rewrite_global_assignments_inner(body, mutable_globals, &local_decls);
            }
            JsStmt::For {
                init, body, update, ..
            } => {
                rewrite_global_assignments_inner(init, mutable_globals, &local_decls);
                rewrite_global_assignments_inner(body, mutable_globals, &local_decls);
                rewrite_global_assignments_inner(update, mutable_globals, &local_decls);
            }
            JsStmt::Switch {
                cases,
                default_body,
                ..
            } => {
                for (_, body) in cases {
                    rewrite_global_assignments_inner(body, mutable_globals, &local_decls);
                }
                rewrite_global_assignments_inner(default_body, mutable_globals, &local_decls);
            }
            // Leaf statements and non-matching forms — no nested assignments to rewrite.
            JsStmt::VarDecl { .. }
            | JsStmt::Assign { .. }
            | JsStmt::CompoundAssign { .. }
            | JsStmt::Expr(_)
            | JsStmt::Return(_)
            | JsStmt::Break
            | JsStmt::Continue
            | JsStmt::LabeledBreak { .. }
            | JsStmt::LabeledContinue { .. }
            | JsStmt::Throw(_) => {}
        }
    }
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// Whether a cinit statement is a redundant assignment to a field that already
/// has a `static readonly` default value on the class.
pub(super) fn is_redundant_static_assign(stmt: &JsStmt, const_fields: &HashSet<String>) -> bool {
    if let JsStmt::Assign {
        target: JsExpr::Field { object, field },
        ..
    } = stmt
    {
        matches!(**object, JsExpr::This) && const_fields.contains(field)
    } else {
        false
    }
}

pub(super) fn visibility_prefix(vis: Visibility) -> &'static str {
    match vis {
        Visibility::Public => "export ",
        Visibility::Private | Visibility::Protected => "",
    }
}
