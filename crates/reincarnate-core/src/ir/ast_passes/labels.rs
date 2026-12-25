//! Labels: breaks out of labeled blocks become `else` branches where they can.

use std::collections::HashMap;

use super::super::ast::{Expr, Label, Stmt};
use super::super::value::Constant;
use super::{body_always_exits, child_bodies, labels_loop};

/// Rewrite the branches that leave a labeled block early, and remove the labels
/// that nothing needs any more:
///
/// ```text
/// L: {
///   if (a) { ..x; break L; }
///   ..y
/// }
/// ```
/// is `if (a) { ..x } else { ..y }`.
///
/// Recurses into nested bodies first.
pub fn remove_labels(body: &mut Vec<Stmt>) {
    let mut i = 0;
    while i < body.len() {
        for nested in child_bodies(&mut body[i]) {
            remove_labels(nested);
        }
        if let Stmt::Labeled { label, body: inner } = &mut body[i] {
            if !labels_loop(inner) {
                before_end_of(*label, inner);
            }
            if !uses_label(inner, *label) {
                let inner = std::mem::take(inner);
                let len = inner.len();
                body.splice(i..=i, inner);
                i += len;
                continue;
            }
        }
        i += 1;
    }
}

/// Remove the breaks out of the block `label` from `body`, whose end is where
/// that block ends.
fn before_end_of(label: Label, body: &mut Vec<Stmt>) {
    let leaves = |body: &[Stmt]| body_always_exits(body) && ends_in_break(body, label);
    for i in 0..body.len().saturating_sub(1) {
        merge_nested_condition(&mut body[i], leaves);
        let Stmt::If {
            then_body,
            else_body,
            ..
        } = &body[i]
        else {
            continue;
        };
        let then_leaves = leaves(then_body);
        if !then_leaves && !leaves(else_body) {
            continue;
        }
        let rest = body.split_off(i + 1);
        if let Stmt::If {
            cond,
            then_body,
            else_body,
        } = &mut body[i]
        {
            if then_leaves {
                else_body.extend(rest);
            } else {
                then_body.extend(rest);
            }
            if let Some(opposite) = without_nots(cond) {
                *cond = opposite;
                std::mem::swap(then_body, else_body);
            }
        }
        break;
    }
    match body.last_mut() {
        Some(Stmt::LabeledBreak { label: l }) if *l == label => {
            body.pop();
            before_end_of(label, body);
        }
        Some(stmt @ (Stmt::If { .. } | Stmt::Switch { .. })) => {
            for nested in child_bodies(stmt) {
                before_end_of(label, nested);
            }
        }
        Some(Stmt::Labeled { body, .. }) if !labels_loop(body) => before_end_of(label, body),
        _ => {}
    }
}

/// `if (a) { if (b) { .. } }` is `if (a && b) { .. }`. Done where `wanted` of
/// the inner body.
pub(super) fn merge_nested_condition(stmt: &mut Stmt, wanted: impl Fn(&[Stmt]) -> bool + Copy) {
    let Stmt::If {
        cond,
        then_body,
        else_body,
    } = stmt
    else {
        return;
    };
    if !else_body.is_empty() || then_body.len() != 1 {
        return;
    }
    merge_nested_condition(&mut then_body[0], wanted);
    match then_body.pop() {
        Some(Stmt::If {
            cond: inner,
            then_body: body,
            else_body: other,
        }) if other.is_empty() && wanted(&body) => {
            let outer = std::mem::replace(cond, Expr::Literal(Constant::Null));
            *cond = Expr::LogicalAnd {
                lhs: Box::new(outer),
                rhs: Box::new(inner),
            };
            *then_body = body;
        }
        other => then_body.extend(other),
    }
}

/// The opposite of a condition of which each part is negated.
fn without_nots(cond: &Expr) -> Option<Expr> {
    match cond {
        Expr::Not(inner) => Some((**inner).clone()),
        Expr::Call { func, args } if func == "not_bool" && args.len() == 1 => Some(args[0].clone()),
        Expr::LogicalAnd { lhs, rhs } => Some(Expr::LogicalOr {
            lhs: Box::new(without_nots(lhs)?),
            rhs: Box::new(without_nots(rhs)?),
        }),
        Expr::LogicalOr { lhs, rhs } => Some(Expr::LogicalAnd {
            lhs: Box::new(without_nots(lhs)?),
            rhs: Box::new(without_nots(rhs)?),
        }),
        _ => None,
    }
}

/// Whether a path that comes to the end of `body` has a break out of `label`
/// there.
fn ends_in_break(body: &[Stmt], label: Label) -> bool {
    match body.last() {
        Some(Stmt::LabeledBreak { label: l }) => *l == label,
        Some(Stmt::If {
            then_body,
            else_body,
            ..
        }) => ends_in_break(then_body, label) || ends_in_break(else_body, label),
        _ => false,
    }
}

fn uses_label(body: &mut [Stmt], label: Label) -> bool {
    body.iter_mut().any(|stmt| match stmt {
        Stmt::LabeledBreak { label: l } | Stmt::LabeledContinue { label: l } => *l == label,
        other => child_bodies(other)
            .into_iter()
            .any(|nested| uses_label(nested, label)),
    })
}

/// Number the labels in the order they appear in, from 1.
pub fn renumber_labels(body: &mut [Stmt]) {
    fn walk(body: &mut [Stmt], numbers: &mut HashMap<Label, Label>) {
        for stmt in body {
            match stmt {
                Stmt::Labeled { label, .. }
                | Stmt::LabeledBreak { label }
                | Stmt::LabeledContinue { label } => {
                    let next = Label(numbers.len() as u32 + 1);
                    *label = *numbers.entry(*label).or_insert(next);
                }
                _ => {}
            }
            for nested in child_bodies(stmt) {
                walk(nested, numbers);
            }
        }
    }
    walk(body, &mut HashMap::new());
}

#[cfg(test)]
mod tests {
    use super::*;

    const L: Label = Label(7);

    fn var(name: &str) -> Expr {
        Expr::Var(name.into())
    }

    fn does(name: &str) -> Stmt {
        Stmt::Expr(var(name))
    }

    fn when(cond: &str, then_body: Vec<Stmt>, else_body: Vec<Stmt>) -> Stmt {
        Stmt::If {
            cond: var(cond),
            then_body,
            else_body,
        }
    }

    fn block(body: Vec<Stmt>) -> Stmt {
        Stmt::Labeled { label: L, body }
    }

    #[track_caller]
    fn check(mut body: Vec<Stmt>, expected: &[Stmt]) {
        remove_labels(&mut body);
        assert_eq!(format!("{body:?}"), format!("{expected:?}"));
    }

    #[test]
    fn a_break_becomes_an_else() {
        let body = vec![
            when(
                "a",
                vec![does("x"), Stmt::LabeledBreak { label: L }],
                vec![],
            ),
            does("y"),
        ];
        check(
            vec![block(body), does("z")],
            &[when("a", vec![does("x")], vec![does("y")]), does("z")],
        );
    }

    #[test]
    fn a_break_out_of_a_loop_keeps_its_label() {
        let inner = Stmt::Loop {
            body: vec![when("a", vec![Stmt::LabeledBreak { label: L }], vec![])],
        };
        let body = vec![block(vec![inner, does("x")])];
        check(body.clone(), &body);
    }

    #[test]
    fn a_labeled_loop_stays_labeled() {
        let inner = Stmt::Loop {
            body: vec![when("a", vec![Stmt::LabeledContinue { label: L }], vec![])],
        };
        let outer = Stmt::Loop {
            body: vec![inner, does("x")],
        };
        let body = vec![block(vec![outer])];
        check(body.clone(), &body);
    }

    #[test]
    fn an_unused_label_is_removed() {
        check(vec![block(vec![does("x")])], &[does("x")]);
    }
}
