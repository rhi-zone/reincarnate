//! Variable-related passes: scope narrowing, decl/init merging, const folding
//! and forward substitution.

use super::super::ast::{Expr, Stmt};
use super::super::effects::{
    effects_before_read, escaped_vars, expr_effects, stmt_effects, Escaped,
};
use super::{
    count_unconditional_reads, count_var_reads_in_stmt, expr_references_var,
    find_unique_child_body, precompute_stmt_ref_counts, precompute_var_read_counts,
    remove_dead_var_decl, stmt_references_var, substitute_var_in_stmt, var_is_reassigned,
};

// ---------------------------------------------------------------------------
// Moving a value to its use
// ---------------------------------------------------------------------------

/// Replace the only read of the variable `name`, which is after `body[at]`, by
/// the value that `body[at]` gives it, and remove `body[at]`.
///
/// Returns `false`, leaving `body` untouched, unless the read is the only thing
/// that happens to the variable and evaluating the value there cannot be told
/// from evaluating it at `body[at]`:
/// - The read must be evaluated exactly once, unconditionally, when its
///   statement runs (see [`count_unconditional_reads`]). A literal is the same
///   value however often it is evaluated.
/// - Nothing evaluated in between, in the statements between or in the using
///   statement before the read, may interact with the value
///   ([`Effects::conflicts_with`](crate::ir::effects::Effects::conflicts_with)).
fn move_to_use(
    body: &mut Vec<Stmt>,
    at: usize,
    name: &str,
    value: &Expr,
    escaped: &Escaped,
) -> bool {
    // A closure that captures the variable holds the variable.
    if escaped.contains(name) || var_is_reassigned(&body[at + 1..], name) {
        return false;
    }
    let Some(use_at) = (at + 1..body.len()).find(|&j| count_var_reads_in_stmt(&body[j], name) > 0)
    else {
        return false;
    };
    if !matches!(value, Expr::Literal(_)) {
        if count_unconditional_reads(&body[use_at], name) != 1 {
            return false;
        }
        let effects = expr_effects(value, escaped);
        let passes_any = body[at + 1..use_at]
            .iter()
            .map(|s| stmt_effects(s, escaped))
            .chain([effects_before_read(&body[use_at], name, escaped)])
            .any(|passed| passed.conflicts_with(&effects));
        if passes_any {
            return false;
        }
    }
    let mut replacement = Some(value.clone());
    if !substitute_var_in_stmt(&mut body[use_at], name, &mut replacement) {
        return false;
    }
    body.remove(at);
    true
}

// ---------------------------------------------------------------------------
// Single-use const folding
// ---------------------------------------------------------------------------

/// Fold single-use `const x = expr; ... use(x) ...` into `... use(expr) ...`,
/// where that keeps the order of effects.
///
/// A declared variable (mutable or not) that is not reassigned after its
/// declaration and is read exactly once is replaced by its init expression.
/// Declarations that nothing reads are removed.
///
/// Runs iteratively until fixpoint: a declaration that moves out of the way can
/// let the one before it move too. Recurses into nested bodies.
pub fn fold_single_use_consts(body: &mut Vec<Stmt>) {
    let escaped = escaped_vars(body);
    fold_in(body, &escaped);
}

fn fold_in(body: &mut Vec<Stmt>, escaped: &Escaped) {
    // Fold at this level first -- batch pass with precomputed counts.
    while try_fold_batch(body, escaped) {}
    // Then recurse into nested bodies.
    for stmt in body.iter_mut() {
        match stmt {
            Stmt::If {
                then_body,
                else_body,
                ..
            } => {
                fold_in(then_body, escaped);
                fold_in(else_body, escaped);
            }
            Stmt::While { body, .. }
            | Stmt::Loop { body }
            | Stmt::Labeled { body, .. }
            | Stmt::ForOf { body, .. } => {
                fold_in(body, escaped);
            }
            Stmt::For {
                init, update, body, ..
            } => {
                fold_in(init, escaped);
                fold_in(update, escaped);
                fold_in(body, escaped);
            }
            Stmt::Switch {
                cases,
                default_body,
                ..
            } => {
                for (_, case_body) in cases {
                    fold_in(case_body, escaped);
                }
                fold_in(default_body, escaped);
            }
            _ => {}
        }
    }
}

/// Batch version: precompute all variable read counts once, then process all
/// VarDecl candidates in a single forward pass. O(n) per call instead of O(n^2).
fn try_fold_batch(body: &mut Vec<Stmt>, escaped: &Escaped) -> bool {
    if body.is_empty() {
        return false;
    }

    // Phase 1: count all variable reads in one pass.
    let counts = precompute_var_read_counts(body);

    // Phase 2: process candidates in forward order.
    let mut changed = false;
    let mut i = 0;
    while i < body.len() {
        // Dead uninit decl: `let vN: T;` with no remaining references.
        if let Stmt::VarDecl {
            name, init: None, ..
        } = &body[i]
        {
            // The precomputed count includes the VarDecl name itself (1).
            // refs_after_decl = total - 1.
            let total = counts.get(name.as_str()).copied().unwrap_or(0);
            if total <= 1 {
                let removed = remove_dead_var_decl(body, i);
                if !removed {
                    i += 1;
                }
                changed |= removed;
                continue;
            }
        }

        let (name, init) = match &body[i] {
            Stmt::VarDecl {
                name,
                init: Some(init),
                ..
            } => (name.clone(), init),
            _ => {
                i += 1;
                continue;
            }
        };

        let total = counts.get(name.as_str()).copied().unwrap_or(0);
        let refs_after = total.saturating_sub(1);

        // Dead declaration: zero reads after the decl.
        if refs_after == 0 {
            let removed = remove_dead_var_decl(body, i);
            if !removed {
                i += 1;
            }
            changed |= removed;
            continue;
        }

        let init = init.clone();
        if refs_after == 1 && move_to_use(body, i, &name, &init, escaped) {
            changed = true;
            // Don't increment i -- the next statement shifted down.
        } else {
            i += 1;
        }
    }

    changed
}

// ---------------------------------------------------------------------------
// Forward substitution
// ---------------------------------------------------------------------------

/// Forward-substitute single-use assigns into adjacent use sites.
///
/// For each `x = E;` at position i, if `x` appears exactly once in the
/// remaining body and that use is at position i+1 (adjacent), substitute E
/// directly into the use site and remove the assign, where that keeps the order
/// of effects.
///
/// Recurses into nested bodies.
pub fn forward_substitute(body: &mut Vec<Stmt>) {
    let escaped = escaped_vars(body);
    forward_in(body, &escaped);
}

fn forward_in(body: &mut Vec<Stmt>, escaped: &Escaped) {
    // Substitute at this level first.
    while try_forward_substitute_one(body, escaped) {}
    // Then recurse into nested bodies.
    for stmt in body.iter_mut() {
        match stmt {
            Stmt::If {
                then_body,
                else_body,
                ..
            } => {
                forward_in(then_body, escaped);
                forward_in(else_body, escaped);
            }
            Stmt::While { body, .. }
            | Stmt::Loop { body }
            | Stmt::Labeled { body, .. }
            | Stmt::ForOf { body, .. } => {
                forward_in(body, escaped);
            }
            Stmt::For {
                init, update, body, ..
            } => {
                forward_in(init, escaped);
                forward_in(update, escaped);
                forward_in(body, escaped);
            }
            Stmt::Switch {
                cases,
                default_body,
                ..
            } => {
                for (_, case_body) in cases {
                    forward_in(case_body, escaped);
                }
                forward_in(default_body, escaped);
            }
            _ => {}
        }
    }
}

fn try_forward_substitute_one(body: &mut Vec<Stmt>, escaped: &Escaped) -> bool {
    for i in 0..body.len() {
        // Match: x = E; where x is a Var
        let (name, value) = match &body[i] {
            Stmt::Assign {
                target: Expr::Var(name),
                value,
            } => (name.clone(), value.clone()),
            _ => continue,
        };

        // Don't substitute assignments to outer-scope variables -- removing
        // the assignment would lose the update visible to outer scopes.
        let is_local = body
            .iter()
            .any(|s| matches!(s, Stmt::VarDecl { name: n, .. } if n == &name));
        if !is_local {
            continue;
        }

        // Count ALL references in the remaining body at this scope level.
        let total_refs: usize = body[i + 1..]
            .iter()
            .map(|s| count_var_reads_in_stmt(s, &name))
            .sum();

        if total_refs != 1 {
            continue;
        }

        // Adjacent check: the single use (read) must be at position i+1.
        if i + 1 >= body.len() || count_var_reads_in_stmt(&body[i + 1], &name) == 0 {
            continue;
        }

        if move_to_use(body, i, &name, &value, escaped) {
            return true;
        }
    }
    false
}

// ---------------------------------------------------------------------------
// Declaration/init merging
// ---------------------------------------------------------------------------

/// Merge uninitialized `let x: T;` declarations with their first assignment.
///
/// Rewrites:
/// ```text
/// let x: number;
/// ...            // no references to x
/// x = expr;
/// ```
/// into:
/// ```text
/// ...
/// let x: number = expr;
/// ```
///
/// Recurses into nested bodies after merging at the current level.
pub fn merge_decl_init(body: &mut Vec<Stmt>) {
    loop {
        if !try_merge_one_decl(body) {
            break;
        }
    }
    for stmt in body.iter_mut() {
        match stmt {
            Stmt::If {
                then_body,
                else_body,
                ..
            } => {
                merge_decl_init(then_body);
                merge_decl_init(else_body);
            }
            Stmt::While { body, .. }
            | Stmt::Loop { body }
            | Stmt::Labeled { body, .. }
            | Stmt::ForOf { body, .. } => {
                merge_decl_init(body);
            }
            Stmt::For {
                init, update, body, ..
            } => {
                merge_decl_init(init);
                merge_decl_init(update);
                merge_decl_init(body);
            }
            Stmt::Switch {
                cases,
                default_body,
                ..
            } => {
                for (_, case_body) in cases {
                    merge_decl_init(case_body);
                }
                merge_decl_init(default_body);
            }
            _ => {}
        }
    }
}

fn try_merge_one_decl(body: &mut Vec<Stmt>) -> bool {
    for i in 0..body.len() {
        let (name, ty) = match &body[i] {
            Stmt::VarDecl {
                name,
                ty,
                init: None,
                mutable: true,
            } => (name.clone(), ty.clone()),
            _ => continue,
        };

        // Find the first top-level statement after the decl that references this var.
        for j in (i + 1)..body.len() {
            if !stmt_references_var(&body[j], &name) {
                continue;
            }

            // First reference found. Is it a plain `name = value;`?
            let value = match &body[j] {
                Stmt::Assign {
                    target: Expr::Var(tname),
                    value,
                } if tname == &name && !expr_references_var(value, &name) => value.clone(),
                _ => break, // first reference isn't a mergeable assign
            };

            // Safe to merge. Remove the uninit decl at i.
            body.remove(i);
            // The assign shifted left by 1.
            let assign_idx = j - 1;
            // Extract the value and replace with an initialized VarDecl.
            body[assign_idx] = Stmt::VarDecl {
                name,
                ty,
                init: Some(value),
                mutable: true,
            };
            return true;
        }
    }
    false
}

// ---------------------------------------------------------------------------
// Scope narrowing
// ---------------------------------------------------------------------------

/// Push uninitialized `let` declarations into the innermost scope that uses them.
///
/// When a `let vN: T;` at the current scope is referenced only inside a single
/// child scope body (one if-branch, one loop body, etc.), move the declaration
/// into that child body.
///
/// Recurses into nested scopes after narrowing.
pub fn narrow_var_scope(body: &mut Vec<Stmt>) {
    loop {
        if !try_narrow_batch(body) {
            break;
        }
    }
    for stmt in body.iter_mut() {
        match stmt {
            Stmt::If {
                then_body,
                else_body,
                ..
            } => {
                narrow_var_scope(then_body);
                narrow_var_scope(else_body);
            }
            Stmt::While { body, .. }
            | Stmt::Loop { body }
            | Stmt::Labeled { body, .. }
            | Stmt::ForOf { body, .. } => {
                narrow_var_scope(body);
            }
            Stmt::For {
                init, update, body, ..
            } => {
                narrow_var_scope(init);
                narrow_var_scope(update);
                narrow_var_scope(body);
            }
            Stmt::Switch {
                cases,
                default_body,
                ..
            } => {
                for (_, case_body) in cases {
                    narrow_var_scope(case_body);
                }
                narrow_var_scope(default_body);
            }
            _ => {}
        }
    }
}

fn try_narrow_batch(body: &mut Vec<Stmt>) -> bool {
    if body.is_empty() {
        return false;
    }

    let ref_counts = precompute_stmt_ref_counts(body);

    let mut changed = false;
    let mut i = 0;
    while i < body.len() {
        let (name, ty) = match &body[i] {
            Stmt::VarDecl {
                name,
                ty,
                init: None,
                mutable: true,
            } => (name.clone(), ty.clone()),
            _ => {
                i += 1;
                continue;
            }
        };

        let total = ref_counts.get(name.as_str()).copied().unwrap_or(0);
        if total != 2 {
            i += 1;
            continue;
        }

        let j = match (i + 1..body.len()).find(|&j| stmt_references_var(&body[j], &name)) {
            Some(j) => j,
            None => {
                i += 1;
                continue;
            }
        };

        // Moving the declaration into a loop body re-initializes it every
        // iteration, losing a value carried from one iteration to the next.
        // Only allow that when each iteration writes the variable before
        // reading it.
        let into_loop = match &body[j] {
            Stmt::While { .. } | Stmt::Loop { .. } | Stmt::ForOf { .. } => true,
            Stmt::For { init, .. } => !init.iter().any(|s| stmt_references_var(s, &name)),
            _ => false,
        };

        if let Some(target_body) = find_unique_child_body(&mut body[j], &name) {
            if into_loop && !first_ref_is_plain_write(target_body, &name) {
                i += 1;
                continue;
            }
            target_body.insert(
                0,
                Stmt::VarDecl {
                    name,
                    ty,
                    init: None,
                    mutable: true,
                },
            );
            body.remove(i);
            changed = true;
            continue;
        }

        i += 1;
    }

    changed
}

/// Whether the first top-level statement of `body` that references `name` is
/// `name = v` with `v` not reading `name`.
fn first_ref_is_plain_write(body: &[Stmt], name: &str) -> bool {
    match body.iter().find(|s| stmt_references_var(s, name)) {
        Some(Stmt::Assign {
            target: Expr::Var(t),
            value,
        }) => t == name && !expr_references_var(value, name),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::ast::{Expr, Stmt};
    use crate::ir::value::Constant;

    fn var(name: &str) -> Expr {
        Expr::Var(name.to_string())
    }

    fn int(n: i32) -> Expr {
        Expr::Literal(Constant::Int(n))
    }

    fn assign(target: Expr, value: Expr) -> Stmt {
        Stmt::Assign { target, value }
    }

    fn uninit_decl(name: &str) -> Stmt {
        Stmt::VarDecl {
            name: name.to_string(),
            ty: Some(crate::ir::ty::Type::Int(64)),
            init: None,
            mutable: true,
        }
    }

    fn const_decl(name: &str, init: Expr) -> Stmt {
        Stmt::VarDecl {
            name: name.to_string(),
            ty: None,
            init: Some(init),
            mutable: false,
        }
    }

    fn empty_array() -> Expr {
        Expr::ArrayInit(vec![])
    }

    fn side_effect_call() -> Stmt {
        Stmt::Expr(Expr::Call {
            func: "side_effect".to_string(),
            args: vec![],
        })
    }

    fn br_call() -> Expr {
        Expr::Call {
            func: "br".to_string(),
            args: vec![],
        }
    }

    fn str_lit(s: &str) -> Expr {
        Expr::Literal(Constant::String(s.to_string()))
    }

    fn call(name: &str, args: Vec<Expr>) -> Expr {
        Expr::Call {
            func: name.to_string(),
            args,
        }
    }

    fn dbg(body: &[Stmt]) -> String {
        format!("{body:?}")
    }

    /// A call computed before an `if` and read once inside it stays where it
    /// is: folding would make the call conditional.
    #[test]
    fn fold_does_not_move_call_into_branch() {
        let mut body = vec![
            const_decl("v", call("f", vec![])),
            Stmt::If {
                cond: var("c"),
                then_body: vec![Stmt::Expr(call("use", vec![var("v")]))],
                else_body: vec![],
            },
        ];
        let before = dbg(&body);
        fold_single_use_consts(&mut body);
        assert_eq!(dbg(&body), before);
    }

    /// A value read in a `while` condition is re-evaluated every iteration;
    /// it must not be folded into the condition.
    #[test]
    fn fold_does_not_move_into_while_condition() {
        let mut body = vec![
            const_decl("n", call("len", vec![var("a")])),
            Stmt::While {
                cond: Expr::Cmp {
                    kind: crate::ir::inst::CmpKind::Lt,
                    lhs: Box::new(var("i")),
                    rhs: Box::new(var("n")),
                },
                body: vec![Stmt::Expr(call("push", vec![var("a")]))],
            },
        ];
        let before = dbg(&body);
        fold_single_use_consts(&mut body);
        assert_eq!(dbg(&body), before);
    }

    /// `const v = a; a = 5; use(v)` must not become `a = 5; use(a)`.
    #[test]
    fn fold_does_not_sink_past_write_of_input() {
        let mut body = vec![
            const_decl("v", var("a")),
            assign(var("a"), int(5)),
            Stmt::Return(Some(var("v"))),
        ];
        let before = dbg(&body);
        fold_single_use_consts(&mut body);
        assert_eq!(dbg(&body), before);
    }

    /// `const v = f(); g(); use(v)` must not become `g(); use(f())`.
    #[test]
    fn fold_does_not_sink_call_past_call() {
        let mut body = vec![
            const_decl("v", call("f", vec![])),
            side_effect_call(),
            Stmt::Return(Some(var("v"))),
        ];
        let before = dbg(&body);
        fold_single_use_consts(&mut body);
        assert_eq!(dbg(&body), before);
    }

    /// What the using statement evaluates before the read counts as passed.
    #[test]
    fn values_do_not_move_past_what_the_using_statement_does_first() {
        // const v = <init>; use(f(), v);
        let body = |init: Expr| {
            vec![
                const_decl("v", init),
                Stmt::Expr(call("use", vec![call("f", vec![]), var("v")])),
            ]
        };
        let field = Expr::Field {
            object: Box::new(var("o")),
            field: "x".into(),
        };
        for kept in [call("g", vec![]), field] {
            let mut folded = body(kept.clone());
            fold_single_use_consts(&mut folded);
            assert_eq!(dbg(&folded), dbg(&body(kept)));
        }
        for moved in [
            var("local"),
            empty_array(),
            call("add_f64", vec![var("local"), int(1)]),
        ] {
            let mut folded = body(moved.clone());
            fold_single_use_consts(&mut folded);
            assert_eq!(
                dbg(&folded),
                dbg(&[Stmt::Expr(call("use", vec![call("f", vec![]), moved]))])
            );
        }
    }

    #[test]
    fn forward_sub_does_not_move_call_past_call() {
        let body = || {
            vec![
                uninit_decl("v"),
                assign(var("v"), call("g", vec![])),
                Stmt::Expr(call("use", vec![call("f", vec![]), var("v")])),
            ]
        };
        let mut substituted = body();
        forward_substitute(&mut substituted);
        assert_eq!(dbg(&substituted), dbg(&body()));
    }

    /// A closure may write the variable it captured.
    #[test]
    fn captured_variable_is_read_where_it_was() {
        let body = || {
            vec![
                const_decl(
                    "c",
                    Expr::MakeClosure {
                        func: "increment".into(),
                        captures: vec![var("n")],
                    },
                ),
                const_decl("v", var("n")),
                Stmt::Expr(Expr::CallIndirect {
                    callee: Box::new(var("c")),
                    args: vec![],
                }),
                Stmt::Expr(call("use", vec![var("c"), var("v")])),
            ]
        };
        let mut folded = body();
        fold_single_use_consts(&mut folded);
        assert_eq!(dbg(&folded), dbg(&body()));
    }

    /// `let x = null; for (x of xs) {}` — the binding writes x; the init
    /// must not be folded away (the declaration would be lost).
    #[test]
    fn fold_keeps_decl_of_undeclared_for_of_binding() {
        let mut body = vec![
            Stmt::VarDecl {
                name: "x".to_string(),
                ty: None,
                init: Some(Expr::Literal(Constant::Null)),
                mutable: true,
            },
            Stmt::ForOf {
                binding: "x".to_string(),
                declare: false,
                binding_ty: None,
                iterable: var("xs"),
                body: vec![],
            },
        ];
        let before = dbg(&body);
        fold_single_use_consts(&mut body);
        assert_eq!(dbg(&body), before);
    }

    /// An uninitialized `let` whose loop body reads it before writing it
    /// carries a value across iterations; it must not move into the loop.
    #[test]
    fn narrow_keeps_loop_carried_var_outside_loop() {
        let mut body = vec![
            uninit_decl("acc"),
            Stmt::Loop {
                body: vec![
                    Stmt::Expr(call("use", vec![var("acc")])),
                    assign(var("acc"), int(1)),
                ],
            },
        ];
        let before = dbg(&body);
        narrow_var_scope(&mut body);
        assert_eq!(dbg(&body), before);

        // Written before read each iteration: narrowing is fine.
        let mut body = vec![
            uninit_decl("t"),
            Stmt::Loop {
                body: vec![
                    assign(var("t"), int(1)),
                    Stmt::Expr(call("use", vec![var("t")])),
                ],
            },
        ];
        narrow_var_scope(&mut body);
        assert!(matches!(&body[0], Stmt::Loop { .. }));
    }

    // -----------------------------------------------------------------------
    // Decl/init merge tests
    // -----------------------------------------------------------------------

    #[test]
    fn merge_decl_basic() {
        let mut body = vec![uninit_decl("x"), assign(var("x"), int(5))];
        merge_decl_init(&mut body);
        assert_eq!(body.len(), 1);
        match &body[0] {
            Stmt::VarDecl {
                name,
                init,
                mutable,
                ..
            } => {
                assert_eq!(name, "x");
                assert_eq!(*init, Some(int(5)));
                assert!(*mutable);
            }
            other => panic!("Expected VarDecl, got: {other:?}"),
        }
    }

    #[test]
    fn merge_decl_with_gap() {
        let y_decl = Stmt::VarDecl {
            name: "y".to_string(),
            ty: None,
            init: Some(int(10)),
            mutable: false,
        };
        let mut body = vec![uninit_decl("x"), y_decl, assign(var("x"), int(5))];
        merge_decl_init(&mut body);
        assert_eq!(body.len(), 2);
        assert!(matches!(&body[0], Stmt::VarDecl { name, .. } if name == "y"));
        match &body[1] {
            Stmt::VarDecl { name, init, .. } => {
                assert_eq!(name, "x");
                assert_eq!(*init, Some(int(5)));
            }
            other => panic!("Expected VarDecl, got: {other:?}"),
        }
    }

    #[test]
    fn merge_decl_no_merge_first_ref_is_read() {
        let mut body = vec![
            uninit_decl("x"),
            assign(
                var("y"),
                Expr::Call {
                    func: "add_i32".to_string(),
                    args: vec![var("x"), int(1)],
                },
            ),
            assign(var("x"), int(5)),
        ];
        merge_decl_init(&mut body);
        assert_eq!(body.len(), 3);
        assert!(matches!(&body[0], Stmt::VarDecl { init: None, .. }));
    }

    #[test]
    fn merge_decl_no_merge_self_reference() {
        let mut body = vec![
            uninit_decl("x"),
            assign(
                var("x"),
                Expr::Call {
                    func: "add_i32".to_string(),
                    args: vec![var("x"), int(1)],
                },
            ),
        ];
        merge_decl_init(&mut body);
        assert_eq!(body.len(), 2);
        assert!(matches!(&body[0], Stmt::VarDecl { init: None, .. }));
    }

    #[test]
    fn merge_decl_no_merge_inside_if() {
        let mut body = vec![
            uninit_decl("x"),
            Stmt::If {
                cond: var("c"),
                then_body: vec![assign(var("x"), int(1))],
                else_body: vec![assign(var("x"), int(2))],
            },
        ];
        merge_decl_init(&mut body);
        assert_eq!(body.len(), 2);
        assert!(matches!(&body[0], Stmt::VarDecl { init: None, .. }));
    }

    #[test]
    fn merge_decl_ternary() {
        let mut body = vec![
            uninit_decl("x"),
            assign(
                var("x"),
                Expr::Ternary {
                    cond: Box::new(var("c")),
                    then_val: Box::new(var("a")),
                    else_val: Box::new(var("b")),
                },
            ),
        ];
        merge_decl_init(&mut body);
        assert_eq!(body.len(), 1);
        match &body[0] {
            Stmt::VarDecl { name, init, .. } => {
                assert_eq!(name, "x");
                assert!(matches!(init, Some(Expr::Ternary { .. })));
            }
            other => panic!("Expected VarDecl, got: {other:?}"),
        }
    }

    #[test]
    fn merge_decl_preserves_order() {
        let mut body = vec![
            uninit_decl("x"),
            uninit_decl("y"),
            assign(var("y"), int(5)),
            assign(
                var("x"),
                Expr::Call {
                    func: "add_i32".to_string(),
                    args: vec![var("y"), int(1)],
                },
            ),
        ];
        merge_decl_init(&mut body);
        assert_eq!(body.len(), 2);
        match &body[0] {
            Stmt::VarDecl { name, init, .. } => {
                assert_eq!(name, "y");
                assert_eq!(*init, Some(int(5)));
            }
            other => panic!("Expected VarDecl for y, got: {other:?}"),
        }
        match &body[1] {
            Stmt::VarDecl { name, init, .. } => {
                assert_eq!(name, "x");
                assert!(init.is_some());
            }
            other => panic!("Expected VarDecl for x, got: {other:?}"),
        }
    }

    // -----------------------------------------------------------------------
    // Single-use const folding tests
    // -----------------------------------------------------------------------

    #[test]
    fn fold_adjacent_pure() {
        let logical_and = Expr::LogicalAnd {
            lhs: Box::new(var("a")),
            rhs: Box::new(var("b")),
        };
        let mut body = vec![
            const_decl("v17", logical_and.clone()),
            assign(
                var("x"),
                Expr::Ternary {
                    cond: Box::new(var("v17")),
                    then_val: Box::new(int(1)),
                    else_val: Box::new(int(2)),
                },
            ),
        ];
        fold_single_use_consts(&mut body);
        assert_eq!(body.len(), 1);
        match &body[0] {
            Stmt::Assign { value, .. } => match value {
                Expr::Ternary { cond, .. } => {
                    assert!(matches!(cond.as_ref(), Expr::LogicalAnd { .. }));
                }
                other => panic!("Expected Ternary, got: {other:?}"),
            },
            other => panic!("Expected Assign, got: {other:?}"),
        }
    }

    #[test]
    fn fold_adjacent_impure() {
        let call = Expr::Call {
            func: "f".to_string(),
            args: vec![],
        };
        let mut body = vec![
            const_decl("v", call),
            Stmt::If {
                cond: var("v"),
                then_body: vec![assign(var("x"), int(1))],
                else_body: vec![],
            },
        ];
        fold_single_use_consts(&mut body);
        assert_eq!(body.len(), 1);
        match &body[0] {
            Stmt::If { cond, .. } => {
                assert!(matches!(cond, Expr::Call { .. }));
            }
            other => panic!("Expected If, got: {other:?}"),
        }
    }

    #[test]
    fn fold_no_fold_multi_use() {
        let mut body = vec![
            const_decl(
                "v",
                Expr::Call {
                    func: "add_i32".to_string(),
                    args: vec![var("a"), var("b")],
                },
            ),
            assign(var("x"), var("v")),
            assign(var("y"), var("v")),
        ];
        fold_single_use_consts(&mut body);
        assert_eq!(body.len(), 3);
        assert!(matches!(&body[0], Stmt::VarDecl { .. }));
    }

    #[test]
    fn fold_cascading() {
        let mut body = vec![
            const_decl("a", int(1)),
            const_decl(
                "b",
                Expr::Call {
                    func: "add_i32".to_string(),
                    args: vec![var("a"), int(2)],
                },
            ),
            assign(var("x"), var("b")),
        ];
        fold_single_use_consts(&mut body);
        assert_eq!(body.len(), 1);
        assert!(matches!(
            &body[0],
            Stmt::Assign {
                value: Expr::Call { .. },
                ..
            }
        ));
    }

    #[test]
    fn fold_non_adjacent_pure_across_pure_decls() {
        let mut body = vec![
            const_decl(
                "a",
                Expr::Call {
                    func: "add_i32".to_string(),
                    args: vec![var("x"), int(1)],
                },
            ),
            const_decl(
                "b",
                Expr::Call {
                    func: "add_i32".to_string(),
                    args: vec![var("y"), int(2)],
                },
            ),
            assign(
                var("z"),
                Expr::Call {
                    func: "add_i32".to_string(),
                    args: vec![var("a"), var("b")],
                },
            ),
        ];
        fold_single_use_consts(&mut body);
        assert_eq!(body.len(), 1);
    }

    #[test]
    fn fold_single_use_mutable() {
        let mut body = vec![
            Stmt::VarDecl {
                name: "v".to_string(),
                ty: None,
                init: Some(int(1)),
                mutable: true,
            },
            assign(var("x"), var("v")),
        ];
        fold_single_use_consts(&mut body);
        assert_eq!(body.len(), 1);
        assert!(matches!(&body[0], Stmt::Assign { value, .. } if *value == int(1)));
    }

    #[test]
    fn fold_hp_pattern() {
        let mut body = vec![
            const_decl("v35", var("HP")),
            assign(
                var("HP"),
                Expr::Call {
                    func: "sub_i32".to_string(),
                    args: vec![var("v35"), var("v11")],
                },
            ),
        ];
        fold_single_use_consts(&mut body);
        assert_eq!(body.len(), 1);
        match &body[0] {
            Stmt::Assign { target, value } => {
                assert_eq!(*target, var("HP"));
                match value {
                    Expr::Call { func, args } => {
                        assert_eq!(func, "sub_i32");
                        assert_eq!(args[0], var("HP"));
                        assert_eq!(args[1], var("v11"));
                    }
                    other => panic!("Expected Call, got: {other:?}"),
                }
            }
            other => panic!("Expected Assign, got: {other:?}"),
        }
    }

    // -----------------------------------------------------------------------
    // Regression tests
    // -----------------------------------------------------------------------

    #[test]
    fn fold_const_skips_bare_write() {
        let mut body = vec![
            const_decl("x", var("a")),
            assign(var("x"), int(5)),
            assign(var("y"), var("x")),
        ];
        fold_single_use_consts(&mut body);
        assert_eq!(
            body.len(),
            3,
            "All three statements should be preserved: {body:?}"
        );
        assert!(matches!(&body[0], Stmt::VarDecl { name, init: Some(_), .. } if name == "x"));
    }

    #[test]
    fn dead_decl_removes_orphaned_assigns() {
        let mut body = vec![uninit_decl("x"), assign(var("x"), int(0))];
        fold_single_use_consts(&mut body);
        assert!(body.is_empty(), "Expected empty body: {body:?}");
    }

    #[test]
    fn forward_sub_preserves_outer_scope_assign() {
        let call = Expr::Call {
            func: "f".to_string(),
            args: vec![],
        };
        let mut body = vec![assign(var("x"), call.clone()), assign(var("y"), var("x"))];
        forward_substitute(&mut body);
        assert!(
            body.iter()
                .any(|s| matches!(s, Stmt::Assign { target, .. } if *target == var("x"))),
            "Expected outer-scope assign to x to be preserved: {body:?}"
        );
    }

    #[test]
    fn forward_sub_no_replace_assign_target() {
        let call = Expr::Call {
            func: "f".to_string(),
            args: vec![],
        };
        let mut body = vec![const_decl("v", call), assign(var("v"), int(5))];
        forward_substitute(&mut body);
        let has_var_target = body.iter().any(|s| match s {
            Stmt::Assign { target, value } => *target == var("v") && *value == int(5),
            _ => false,
        });
        assert!(has_var_target, "Expected `v = 5` with Var target: {body:?}");
    }

    #[test]
    fn dead_decl_pure_removed() {
        let mut body = vec![const_decl("v", int(42))];
        fold_single_use_consts(&mut body);
        assert!(
            body.is_empty(),
            "Expected pure dead decl to be removed: {body:?}"
        );
    }

    #[test]
    fn dead_decl_impure_kept_as_expr() {
        let call = Expr::Call {
            func: "f".to_string(),
            args: vec![],
        };
        let mut body = vec![const_decl("v", call.clone())];
        fold_single_use_consts(&mut body);
        assert_eq!(body.len(), 1, "Expected one statement: {body:?}");
        match &body[0] {
            Stmt::Expr(expr) => {
                assert!(matches!(expr, Expr::Call { func, .. } if func == "f"));
            }
            other => panic!("Expected Stmt::Expr, got: {other:?}"),
        }
    }

    #[test]
    fn forward_sub_no_consume_loop_carried_var() {
        let mut body = vec![
            Stmt::VarDecl {
                name: "count".to_string(),
                ty: None,
                init: None,
                mutable: true,
            },
            assign(var("count"), int(3)),
            Stmt::Loop {
                body: vec![
                    Stmt::Expr(Expr::Call {
                        func: "doWork".to_string(),
                        args: vec![],
                    }),
                    assign(
                        var("count"),
                        Expr::Call {
                            func: "sub_i32".to_string(),
                            args: vec![var("count"), int(1)],
                        },
                    ),
                    Stmt::If {
                        cond: Expr::Call {
                            func: "isDone".to_string(),
                            args: vec![var("count")],
                        },
                        then_body: vec![Stmt::Break],
                        else_body: vec![],
                    },
                ],
            },
        ];
        forward_substitute(&mut body);
        let has_count_assign = body.iter().any(|s| {
            matches!(s, Stmt::Assign { target, value }
                if *target == var("count") && *value == int(3))
        });
        assert!(
            has_count_assign,
            "Init assign was incorrectly consumed: {body:?}"
        );
    }

    #[test]
    fn forward_sub_no_consume_nested_write_only() {
        let mut body = vec![
            Stmt::VarDecl {
                name: "i".to_string(),
                ty: None,
                init: None,
                mutable: true,
            },
            assign(
                var("i"),
                Expr::Ternary {
                    cond: Box::new(var("cond")),
                    then_val: Box::new(int(1)),
                    else_val: Box::new(int(0)),
                },
            ),
            Stmt::If {
                cond: var("x"),
                then_body: vec![assign(var("i"), int(0))],
                else_body: vec![],
            },
            Stmt::Return(Some(var("i"))),
        ];
        forward_substitute(&mut body);
        let has_ternary_assign = body.iter().any(|s| {
            matches!(s, Stmt::Assign { target, value }
                if *target == var("i") && matches!(value, Expr::Ternary { .. }))
        });
        assert!(
            has_ternary_assign,
            "Ternary assign was incorrectly consumed: {body:?}"
        );
    }

    #[test]
    fn fold_calls_blocked_by_if() {
        let mut body = vec![
            Stmt::VarDecl {
                name: "v0".into(),
                ty: None,
                init: Some(br_call()),
                mutable: false,
            },
            Stmt::VarDecl {
                name: "v6".into(),
                ty: None,
                init: Some(Expr::Call {
                    func: "em".into(),
                    args: vec![Expr::ArrayInit(vec![str_lit("x")])],
                }),
                mutable: false,
            },
            Stmt::If {
                cond: var("cond"),
                then_body: vec![side_effect_call()],
                else_body: vec![],
            },
            Stmt::Return(Some(Expr::ArrayInit(vec![var("v0"), var("v6")]))),
        ];
        fold_single_use_consts(&mut body);
        assert_eq!(body.len(), 4, "VarDecls should remain: {body:?}");
        assert!(matches!(&body[0], Stmt::VarDecl { name, .. } if name == "v0"));
        assert!(matches!(&body[1], Stmt::VarDecl { name, .. } if name == "v6"));
    }

    #[test]
    fn fold_calls_cascading_no_barrier() {
        let em_call = Expr::Call {
            func: "em".into(),
            args: vec![Expr::ArrayInit(vec![str_lit("x")])],
        };
        let mut body = vec![
            Stmt::VarDecl {
                name: "v0".into(),
                ty: None,
                init: Some(br_call()),
                mutable: false,
            },
            Stmt::VarDecl {
                name: "v1".into(),
                ty: None,
                init: Some(em_call.clone()),
                mutable: false,
            },
            Stmt::VarDecl {
                name: "v2".into(),
                ty: None,
                init: Some(br_call()),
                mutable: false,
            },
            Stmt::Return(Some(Expr::ArrayInit(vec![var("v0"), var("v1"), var("v2")]))),
        ];
        fold_single_use_consts(&mut body);
        assert_eq!(body.len(), 1, "All VarDecls should be removed: {body:?}");
        match &body[0] {
            Stmt::Return(Some(Expr::ArrayInit(elems))) => {
                assert_eq!(elems.len(), 3);
                assert_eq!(elems[0], br_call());
                assert_eq!(elems[1], em_call);
                assert_eq!(elems[2], br_call());
            }
            _ => panic!("Expected return with array: {body:?}"),
        }
    }

    #[test]
    fn fold_calls_into_if_condition() {
        let mut body = vec![
            Stmt::VarDecl {
                name: "v0".into(),
                ty: None,
                init: Some(br_call()),
                mutable: false,
            },
            Stmt::If {
                cond: var("v0"),
                then_body: vec![side_effect_call()],
                else_body: vec![],
            },
        ];
        fold_single_use_consts(&mut body);
        assert_eq!(body.len(), 1, "VarDecl should be removed: {body:?}");
        match &body[0] {
            Stmt::If { cond, .. } => {
                assert_eq!(*cond, br_call());
            }
            _ => panic!("Expected if: {body:?}"),
        }
    }

    #[test]
    fn fold_calls_refuses_conditional_use() {
        let mut body = vec![
            Stmt::VarDecl {
                name: "v0".into(),
                ty: None,
                init: Some(br_call()),
                mutable: false,
            },
            Stmt::If {
                cond: var("cond"),
                then_body: vec![Stmt::Return(Some(Expr::ArrayInit(vec![var("v0")])))],
                else_body: vec![Stmt::Return(Some(empty_array()))],
            },
        ];
        fold_single_use_consts(&mut body);
        assert_eq!(body.len(), 2, "VarDecl should remain: {body:?}");
        assert!(matches!(&body[0], Stmt::VarDecl { name, .. } if name == "v0"));
    }
}
