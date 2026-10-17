//! Control-flow rewrite passes: ternary, min/max, for-each, loop-to-while,
//! logical operator simplification, and output node lowering.

use super::super::ast::{Expr, Stmt};
use super::super::inst::CmpKind;
use super::super::ty::Type;
use super::super::value::Constant;
use super::{expr_has_side_effects, recurse_into_stmt};

// ---------------------------------------------------------------------------
// Lower synthetic output SystemCalls to native AST nodes
// ---------------------------------------------------------------------------

/// Rewrite `SystemCall(system, method, args)` to `MethodCall(receiver_var, method, args)`.
///
/// `system` and `receiver_var` come from `LoweringConfig::output_node_system`.
/// Doing this early lets optimization passes see them as regular method calls.
pub fn lower_output_nodes(body: &mut [Stmt], system: &str, receiver_var: &str) {
    for stmt in body.iter_mut() {
        lower_output_nodes_in_stmt(stmt, system, receiver_var);
    }
}

fn lower_output_nodes_in_stmt(stmt: &mut Stmt, system: &str, receiver_var: &str) {
    match stmt {
        Stmt::VarDecl { init: Some(e), .. } => {
            lower_output_nodes_in_expr(e, system, receiver_var);
        }
        Stmt::Assign { target, value } => {
            lower_output_nodes_in_expr(target, system, receiver_var);
            lower_output_nodes_in_expr(value, system, receiver_var);
        }
        Stmt::Expr(e) => lower_output_nodes_in_expr(e, system, receiver_var),
        Stmt::If {
            cond,
            then_body,
            else_body,
        } => {
            lower_output_nodes_in_expr(cond, system, receiver_var);
            lower_output_nodes(then_body, system, receiver_var);
            lower_output_nodes(else_body, system, receiver_var);
        }
        Stmt::While { cond, body } => {
            lower_output_nodes_in_expr(cond, system, receiver_var);
            lower_output_nodes(body, system, receiver_var);
        }
        Stmt::For {
            init,
            cond,
            update,
            body,
        } => {
            lower_output_nodes(init, system, receiver_var);
            lower_output_nodes_in_expr(cond, system, receiver_var);
            lower_output_nodes(update, system, receiver_var);
            lower_output_nodes(body, system, receiver_var);
        }
        Stmt::Loop { body } | Stmt::ForOf { body, .. } => {
            lower_output_nodes(body, system, receiver_var);
        }
        Stmt::Return(Some(e)) => lower_output_nodes_in_expr(e, system, receiver_var),
        Stmt::Switch {
            value,
            cases,
            default_body,
        } => {
            lower_output_nodes_in_expr(value, system, receiver_var);
            for (_, case_body) in cases {
                lower_output_nodes(case_body, system, receiver_var);
            }
            lower_output_nodes(default_body, system, receiver_var);
        }
        Stmt::Dispatch { blocks, .. } => {
            for (_, block_body) in blocks {
                lower_output_nodes(block_body, system, receiver_var);
            }
        }
        _ => {}
    }
}

fn lower_output_nodes_in_expr(expr: &mut Expr, system: &str, receiver_var: &str) {
    // Post-order: recurse first, then try to rewrite this node.
    match expr {
        Expr::Cmp { lhs, rhs, .. } => {
            lower_output_nodes_in_expr(lhs, system, receiver_var);
            lower_output_nodes_in_expr(rhs, system, receiver_var);
        }
        Expr::LogicalOr { lhs, rhs } | Expr::LogicalAnd { lhs, rhs } => {
            lower_output_nodes_in_expr(lhs, system, receiver_var);
            lower_output_nodes_in_expr(rhs, system, receiver_var);
        }
        Expr::Cast { expr: inner, .. }
        | Expr::TypeCheck { expr: inner, .. }
        | Expr::Not(inner)
        | Expr::Spread(inner) => {
            lower_output_nodes_in_expr(inner, system, receiver_var);
        }
        Expr::Field { object, .. } => lower_output_nodes_in_expr(object, system, receiver_var),
        Expr::Index { collection, index } => {
            lower_output_nodes_in_expr(collection, system, receiver_var);
            lower_output_nodes_in_expr(index, system, receiver_var);
        }
        Expr::Call { args, .. }
        | Expr::CoroutineCreate { args, .. }
        | Expr::SystemCall { args, .. } => {
            for a in args {
                lower_output_nodes_in_expr(a, system, receiver_var);
            }
        }
        Expr::CallIndirect { callee, args } => {
            lower_output_nodes_in_expr(callee, system, receiver_var);
            for a in args {
                lower_output_nodes_in_expr(a, system, receiver_var);
            }
        }
        Expr::MethodCall { receiver, args, .. } => {
            lower_output_nodes_in_expr(receiver, system, receiver_var);
            for a in args {
                lower_output_nodes_in_expr(a, system, receiver_var);
            }
        }
        Expr::Ternary {
            cond,
            then_val,
            else_val,
        } => {
            lower_output_nodes_in_expr(cond, system, receiver_var);
            lower_output_nodes_in_expr(then_val, system, receiver_var);
            lower_output_nodes_in_expr(else_val, system, receiver_var);
        }
        Expr::ArrayInit(elems) | Expr::TupleInit(elems) => {
            for e in elems {
                lower_output_nodes_in_expr(e, system, receiver_var);
            }
        }
        Expr::StructInit { fields, .. } => {
            for (_, v) in fields {
                lower_output_nodes_in_expr(v, system, receiver_var);
            }
        }
        Expr::PostIncrement(inner) | Expr::CoroutineResume(inner) => {
            lower_output_nodes_in_expr(inner, system, receiver_var);
        }
        Expr::Yield(Some(e)) => {
            lower_output_nodes_in_expr(e, system, receiver_var);
        }
        _ => {} // Literal, Var, GlobalRef -- no children
    }

    // Rewrite SystemCall(system, method, args) -> MethodCall(receiver_var, method, args).
    if let Expr::SystemCall {
        system: s,
        method,
        args,
    } = expr
    {
        if s == system {
            *expr = Expr::MethodCall {
                receiver: Box::new(Expr::Var(receiver_var.into())),
                method: std::mem::take(method),
                args: std::mem::take(args),
            };
        }
    }
}

// ---------------------------------------------------------------------------
// Ternary rewrite
// ---------------------------------------------------------------------------

/// Rewrite single-assign if/else to ternary expressions.
///
/// Matches:
/// ```text
/// if (cond) { x = a; } else { x = b; }
/// ```
/// and rewrites to:
/// ```text
/// x = cond ? a : b;
/// ```
///
/// Recurses into all nested statement bodies.
pub fn rewrite_ternary(body: &mut [Stmt]) {
    for stmt in body.iter_mut() {
        // First recurse into nested bodies.
        recurse_into_stmt(stmt, rewrite_ternary);

        // Then try to rewrite this statement.
        let replacement = match stmt {
            Stmt::If {
                cond,
                then_body,
                else_body,
            } => match_ternary(cond, then_body, else_body),
            _ => None,
        };

        if let Some(new_stmt) = replacement {
            *stmt = new_stmt;
        }
    }
}

/// Check whether an if/else matches the single-assign ternary pattern.
fn match_ternary(cond: &Expr, then_body: &[Stmt], else_body: &[Stmt]) -> Option<Stmt> {
    if then_body.len() != 1 || else_body.len() != 1 {
        return None;
    }

    let (then_target, then_value) = match &then_body[0] {
        Stmt::Assign { target, value } => (target, value),
        _ => return None,
    };
    let (else_target, else_value) = match &else_body[0] {
        Stmt::Assign { target, value } => (target, value),
        _ => return None,
    };

    if then_target != else_target {
        return None;
    }

    // `T = c ? a : b` evaluates T's subexpressions and c in an order the
    // if/else form does not (target-language dependent). Only rewrite when
    // that order cannot matter: a plain variable target, or a side-effect-free
    // target and condition.
    if !matches!(then_target, Expr::Var(_))
        && (expr_has_side_effects(then_target) || expr_has_side_effects(cond))
    {
        return None;
    }

    // Skip identity-branch ternaries where one side is just the target variable
    // (e.g. `x = cond ? x : y` -> better as `if (!cond) { x = y; }`).
    if then_value == then_target || else_value == then_target {
        return None;
    }

    Some(Stmt::Assign {
        target: then_target.clone(),
        value: Expr::Ternary {
            cond: Box::new(cond.clone()),
            then_val: Box::new(then_value.clone()),
            else_val: Box::new(else_value.clone()),
        },
    })
}

// ---------------------------------------------------------------------------
// Math.max / Math.min rewrite
// ---------------------------------------------------------------------------

/// Rewrite comparison+ternary patterns to `Math.max` / `Math.min`.
///
/// Must run **after** `rewrite_ternary`. Recurses into all nested statement
/// bodies.
pub fn rewrite_minmax(body: &mut [Stmt]) {
    for stmt in body.iter_mut() {
        recurse_into_stmt(stmt, rewrite_minmax);

        let replacement = match stmt {
            Stmt::Assign { target, value } => match_minmax(target, value),
            _ => None,
        };

        if let Some(new_stmt) = replacement {
            *stmt = new_stmt;
        }
    }
}

/// Check whether an assign of a ternary matches a Math.max/min pattern.
fn match_minmax(target: &Expr, value: &Expr) -> Option<Stmt> {
    let (cond, then_val, else_val) = match value {
        Expr::Ternary {
            cond,
            then_val,
            else_val,
        } => (cond.as_ref(), then_val.as_ref(), else_val.as_ref()),
        _ => return None,
    };

    let (kind, cmp_lhs, cmp_rhs) = match cond {
        Expr::Cmp { kind, lhs, rhs } => (*kind, lhs.as_ref(), rhs.as_ref()),
        _ => return None,
    };

    let func_name = match kind {
        CmpKind::Ge | CmpKind::Gt => {
            if then_val == cmp_lhs && else_val == cmp_rhs {
                "Math.max"
            } else if then_val == cmp_rhs && else_val == cmp_lhs {
                "Math.min"
            } else {
                return None;
            }
        }
        CmpKind::Le | CmpKind::Lt => {
            if then_val == cmp_lhs && else_val == cmp_rhs {
                "Math.min"
            } else if then_val == cmp_rhs && else_val == cmp_lhs {
                "Math.max"
            } else {
                return None;
            }
        }
        _ => return None,
    };

    Some(Stmt::Assign {
        target: target.clone(),
        value: Expr::Call {
            func: func_name.to_string(),
            args: vec![then_val.clone(), else_val.clone()],
        },
    })
}

// ---------------------------------------------------------------------------
// Simplify ternary to logical operators
// ---------------------------------------------------------------------------

/// Simplify `cond ? then_val : cond` -> `cond && then_val`,
/// and `cond ? cond : else_val` -> `cond || else_val`.
///
/// Recurses bottom-up into all sub-expressions and then into nested
/// statement bodies.
pub fn simplify_ternary_to_logical(body: &mut [Stmt]) {
    for stmt in body.iter_mut() {
        simplify_ternary_in_stmt(stmt);
    }
}

fn simplify_ternary_in_stmt(stmt: &mut Stmt) {
    match stmt {
        Stmt::VarDecl { init, .. } => {
            if let Some(e) = init {
                simplify_ternary_in_expr(e);
            }
        }
        Stmt::Assign { target, value } => {
            simplify_ternary_in_expr(target);
            simplify_ternary_in_expr(value);
        }
        Stmt::Expr(e) => {
            simplify_ternary_in_expr(e);
        }
        Stmt::If {
            cond,
            then_body,
            else_body,
        } => {
            simplify_ternary_in_expr(cond);
            simplify_ternary_to_logical(then_body);
            simplify_ternary_to_logical(else_body);
        }
        Stmt::While { cond, body } => {
            simplify_ternary_in_expr(cond);
            simplify_ternary_to_logical(body);
        }
        Stmt::For {
            init,
            cond,
            update,
            body,
        } => {
            simplify_ternary_to_logical(init);
            simplify_ternary_in_expr(cond);
            simplify_ternary_to_logical(update);
            simplify_ternary_to_logical(body);
        }
        Stmt::Loop { body } => {
            simplify_ternary_to_logical(body);
        }
        Stmt::ForOf { iterable, body, .. } => {
            simplify_ternary_in_expr(iterable);
            simplify_ternary_to_logical(body);
        }
        Stmt::Return(Some(e)) => {
            simplify_ternary_in_expr(e);
        }
        Stmt::Dispatch { blocks, .. } => {
            for (_, block_body) in blocks {
                simplify_ternary_to_logical(block_body);
            }
        }
        Stmt::Switch {
            value,
            cases,
            default_body,
        } => {
            simplify_ternary_in_expr(value);
            for (_, case_body) in cases {
                simplify_ternary_to_logical(case_body);
            }
            simplify_ternary_to_logical(default_body);
        }
        Stmt::Return(None) | Stmt::Break | Stmt::Continue | Stmt::LabeledBreak { .. } => {}
    }
}

fn simplify_ternary_in_expr(expr: &mut Expr) {
    // Recurse into sub-expressions first (bottom-up).
    match expr {
        Expr::Literal(_) | Expr::Var(_) | Expr::GlobalRef(_) => {}
        Expr::Cmp { lhs, rhs, .. } => {
            simplify_ternary_in_expr(lhs);
            simplify_ternary_in_expr(rhs);
        }
        Expr::LogicalOr { lhs, rhs } | Expr::LogicalAnd { lhs, rhs } => {
            simplify_ternary_in_expr(lhs);
            simplify_ternary_in_expr(rhs);
        }
        Expr::Cast { expr: inner, .. }
        | Expr::TypeCheck { expr: inner, .. }
        | Expr::Not(inner)
        | Expr::CoroutineResume(inner)
        | Expr::PostIncrement(inner)
        | Expr::Spread(inner) => {
            simplify_ternary_in_expr(inner);
        }
        Expr::Field { object, .. } => {
            simplify_ternary_in_expr(object);
        }
        Expr::Index { collection, index } => {
            simplify_ternary_in_expr(collection);
            simplify_ternary_in_expr(index);
        }
        Expr::Call { args, .. } | Expr::CoroutineCreate { args, .. } => {
            for a in args {
                simplify_ternary_in_expr(a);
            }
        }
        Expr::CallIndirect { callee, args } => {
            simplify_ternary_in_expr(callee);
            for a in args {
                simplify_ternary_in_expr(a);
            }
        }
        Expr::SystemCall { args, .. } => {
            for a in args {
                simplify_ternary_in_expr(a);
            }
        }
        Expr::MethodCall { receiver, args, .. } => {
            simplify_ternary_in_expr(receiver);
            for a in args {
                simplify_ternary_in_expr(a);
            }
        }
        Expr::Ternary {
            cond,
            then_val,
            else_val,
        } => {
            simplify_ternary_in_expr(cond);
            simplify_ternary_in_expr(then_val);
            simplify_ternary_in_expr(else_val);
        }
        Expr::ArrayInit(elems) | Expr::TupleInit(elems) => {
            for e in elems {
                simplify_ternary_in_expr(e);
            }
        }
        Expr::StructInit { fields, .. } => {
            for (_, v) in fields {
                simplify_ternary_in_expr(v);
            }
        }
        Expr::Yield(v) => {
            if let Some(e) = v {
                simplify_ternary_in_expr(e);
            }
        }
        Expr::MakeClosure { captures, .. } => {
            for c in captures {
                simplify_ternary_in_expr(c);
            }
        }
    }

    // After recursion, check if this is a simplifiable ternary.
    if let Expr::Ternary {
        cond,
        then_val,
        else_val,
    } = expr
    {
        if **cond == **else_val {
            // cond ? then_val : cond -> cond && then_val
            let dummy = Expr::Literal(Constant::Null);
            let old = std::mem::replace(expr, dummy);
            if let Expr::Ternary { cond, then_val, .. } = old {
                *expr = Expr::LogicalAnd {
                    lhs: cond,
                    rhs: then_val,
                };
            }
        } else if **cond == **then_val {
            // cond ? cond : else_val -> cond || else_val
            let dummy = Expr::Literal(Constant::Null);
            let old = std::mem::replace(expr, dummy);
            if let Expr::Ternary { cond, else_val, .. } = old {
                *expr = Expr::LogicalOr {
                    lhs: cond,
                    rhs: else_val,
                };
            }
        }
    }
}

// ---------------------------------------------------------------------------
// For-each (hasNext2) -> for-of rewrite
// ---------------------------------------------------------------------------

/// Rewrite `while (true) { hasNext2 boilerplate ... }` loops into `for (const x of ...)`.
///
/// Recurses into all nested statement bodies.
pub fn rewrite_foreach_loops(body: &mut [Stmt], iterator_system: &str) {
    let mut i = 0;
    while i < body.len() {
        if let Some(for_of) = try_rewrite_foreach(&body[i], iterator_system) {
            body[i] = for_of;
        }
        i += 1;
    }
    for stmt in body.iter_mut() {
        match stmt {
            Stmt::If {
                then_body,
                else_body,
                ..
            } => {
                rewrite_foreach_loops(then_body, iterator_system);
                rewrite_foreach_loops(else_body, iterator_system);
            }
            Stmt::While { body, .. } | Stmt::Loop { body } | Stmt::ForOf { body, .. } => {
                rewrite_foreach_loops(body, iterator_system);
            }
            Stmt::For {
                init, update, body, ..
            } => {
                rewrite_foreach_loops(init, iterator_system);
                rewrite_foreach_loops(update, iterator_system);
                rewrite_foreach_loops(body, iterator_system);
            }
            Stmt::Dispatch { blocks, .. } => {
                for (_, block_body) in blocks {
                    rewrite_foreach_loops(block_body, iterator_system);
                }
            }
            Stmt::Switch {
                cases,
                default_body,
                ..
            } => {
                for (_, case_body) in cases {
                    rewrite_foreach_loops(case_body, iterator_system);
                }
                rewrite_foreach_loops(default_body, iterator_system);
            }
            _ => {}
        }
    }
}

fn try_rewrite_foreach(stmt: &Stmt, iterator_system: &str) -> Option<Stmt> {
    let loop_body = match stmt {
        Stmt::Loop { body } => body,
        _ => return None,
    };

    let hn2_idx = loop_body.iter().position(|s| {
        matches!(
            s,
            Stmt::VarDecl {
                init: Some(Expr::SystemCall { system, method, .. }),
                ..
            } if system == iterator_system && method == "hasNext2"
        )
    })?;

    if loop_body.len() < hn2_idx + 5 {
        return None;
    }

    let (tmp_name, obj_expr) = match &loop_body[hn2_idx] {
        Stmt::VarDecl {
            name,
            init: Some(Expr::SystemCall { args, .. }),
            ..
        } if args.len() == 2 => (name.as_str(), &args[0]),
        _ => return None,
    };

    let obj_name = match_index_assign(&loop_body[hn2_idx + 1], tmp_name, 0)?;
    let idx_name = match_index_assign(&loop_body[hn2_idx + 2], tmp_name, 1)?;

    if !matches!(
        &loop_body[hn2_idx + 3],
        Stmt::If {
            cond: Expr::Not(inner),
            then_body,
            else_body,
        } if else_body.is_empty()
            && then_body.len() == 1
            && matches!(&then_body[0], Stmt::Break)
            && matches!(
                inner.as_ref(),
                Expr::Index { collection, index }
                    if matches!(collection.as_ref(), Expr::Var(v) if v == tmp_name)
                    && matches!(index.as_ref(), Expr::Literal(Constant::Int(2)))
            )
    ) {
        return None;
    }

    let remaining = &loop_body[hn2_idx + 4..];
    let (next_method, next_stmt_idx) =
        find_next_call(remaining, &obj_name, &idx_name, iterator_system)?;

    let wrapper = match next_method {
        "nextValue" => "Object.values",
        "nextName" => "Object.keys",
        _ => return None,
    };

    let iterable = Expr::Call {
        func: wrapper.to_string(),
        args: vec![obj_expr.clone()],
    };

    // Statements before the hasNext2 call run at the top of every iteration.
    // Only uninitialized declarations are supported there; they are kept at
    // the top of the for-of body. Anything else blocks the rewrite.
    let prefix = &loop_body[..hn2_idx];
    if !prefix
        .iter()
        .all(|s| matches!(s, Stmt::VarDecl { init: None, .. }))
    {
        return None;
    }

    let mut new_body: Vec<Stmt> = remaining.to_vec();
    let (binding, declare) = extract_binding_and_replace(
        &mut new_body,
        next_stmt_idx,
        &obj_name,
        &idx_name,
        iterator_system,
    )?;

    let mut body = prefix.to_vec();
    body.extend(new_body);
    Some(Stmt::ForOf {
        binding,
        declare,
        binding_ty: Some(Type::Value),
        iterable,
        body,
    })
}

fn match_index_assign(stmt: &Stmt, tmp_name: &str, index_val: i64) -> Option<String> {
    match stmt {
        Stmt::Assign {
            target: Expr::Var(name),
            value: Expr::Index { collection, index },
        } => {
            if !matches!(collection.as_ref(), Expr::Var(v) if v == tmp_name) {
                return None;
            }
            if !matches!(index.as_ref(), Expr::Literal(Constant::Int(i)) if *i == index_val) {
                return None;
            }
            Some(name.clone())
        }
        _ => None,
    }
}

fn find_next_call<'a>(
    body: &'a [Stmt],
    obj_name: &str,
    idx_name: &str,
    iterator_system: &str,
) -> Option<(&'a str, usize)> {
    for (i, stmt) in body.iter().enumerate() {
        if let Some(method) = stmt_contains_next_call(stmt, obj_name, idx_name, iterator_system) {
            return Some((method, i));
        }
    }
    None
}

fn stmt_contains_next_call<'a>(
    stmt: &'a Stmt,
    obj_name: &str,
    idx_name: &str,
    iterator_system: &str,
) -> Option<&'a str> {
    match stmt {
        Stmt::VarDecl { init: Some(e), .. } => {
            expr_contains_next_call(e, obj_name, idx_name, iterator_system)
        }
        Stmt::Assign { value, .. } => {
            expr_contains_next_call(value, obj_name, idx_name, iterator_system)
        }
        Stmt::Expr(e) => expr_contains_next_call(e, obj_name, idx_name, iterator_system),
        Stmt::If { cond, .. } => expr_contains_next_call(cond, obj_name, idx_name, iterator_system),
        _ => None,
    }
}

fn expr_contains_next_call<'a>(
    expr: &'a Expr,
    obj_name: &str,
    idx_name: &str,
    iterator_system: &str,
) -> Option<&'a str> {
    match expr {
        Expr::SystemCall {
            system,
            method,
            args,
        } if system == iterator_system
            && (method == "nextValue" || method == "nextName")
            && args.len() == 2
            && matches!(&args[0], Expr::Var(v) if v == obj_name)
            && matches!(&args[1], Expr::Var(v) if v == idx_name) =>
        {
            Some(method.as_str())
        }
        Expr::Cast { expr, .. } => {
            expr_contains_next_call(expr, obj_name, idx_name, iterator_system)
        }
        Expr::Call { args, .. } | Expr::SystemCall { args, .. } => args
            .iter()
            .find_map(|a| expr_contains_next_call(a, obj_name, idx_name, iterator_system)),
        Expr::CallIndirect { callee, args } => {
            expr_contains_next_call(callee, obj_name, idx_name, iterator_system).or_else(|| {
                args.iter()
                    .find_map(|a| expr_contains_next_call(a, obj_name, idx_name, iterator_system))
            })
        }
        Expr::Cmp { lhs, rhs, .. } => {
            expr_contains_next_call(lhs, obj_name, idx_name, iterator_system)
                .or_else(|| expr_contains_next_call(rhs, obj_name, idx_name, iterator_system))
        }
        Expr::Not(expr) => expr_contains_next_call(expr, obj_name, idx_name, iterator_system),
        Expr::Index { collection, index } => {
            expr_contains_next_call(collection, obj_name, idx_name, iterator_system)
                .or_else(|| expr_contains_next_call(index, obj_name, idx_name, iterator_system))
        }
        Expr::Field { object, .. } => {
            expr_contains_next_call(object, obj_name, idx_name, iterator_system)
        }
        Expr::Ternary {
            cond,
            then_val,
            else_val,
        } => expr_contains_next_call(cond, obj_name, idx_name, iterator_system)
            .or_else(|| expr_contains_next_call(then_val, obj_name, idx_name, iterator_system))
            .or_else(|| expr_contains_next_call(else_val, obj_name, idx_name, iterator_system)),
        Expr::ArrayInit(elems) => elems
            .iter()
            .find_map(|e| expr_contains_next_call(e, obj_name, idx_name, iterator_system)),
        Expr::TypeCheck { expr, .. } => {
            expr_contains_next_call(expr, obj_name, idx_name, iterator_system)
        }
        _ => None,
    }
}

fn extract_binding_and_replace(
    body: &mut Vec<Stmt>,
    idx: usize,
    obj_name: &str,
    idx_name: &str,
    iterator_system: &str,
) -> Option<(String, bool)> {
    if let Stmt::VarDecl {
        name,
        init: Some(init),
        ..
    } = &body[idx]
    {
        let is_direct = is_next_call(init, obj_name, idx_name, iterator_system);
        let is_cast_wrapped = matches!(
            init,
            Expr::Cast { expr, .. } if is_next_call(expr, obj_name, idx_name, iterator_system)
        );
        if is_direct || is_cast_wrapped {
            let binding = name.clone();
            body.remove(idx);
            return Some((binding, true));
        }
    }

    if let Stmt::Assign {
        target: Expr::Var(name),
        value,
    } = &body[idx]
    {
        let is_direct = is_next_call(value, obj_name, idx_name, iterator_system);
        let is_cast_wrapped = matches!(
            value,
            Expr::Cast { expr, .. } if is_next_call(expr, obj_name, idx_name, iterator_system)
        );
        if is_direct || is_cast_wrapped {
            let binding = name.clone();
            body.remove(idx);
            return Some((binding, false));
        }
    }

    let binding = "$item".to_string();
    let replaced = replace_next_call_in_stmt(
        &mut body[idx],
        obj_name,
        idx_name,
        &binding,
        iterator_system,
    );
    if replaced {
        Some((binding, true))
    } else {
        None
    }
}

fn is_next_call(expr: &Expr, obj_name: &str, idx_name: &str, iterator_system: &str) -> bool {
    matches!(
        expr,
        Expr::SystemCall { system, method, args }
            if system == iterator_system
            && (method == "nextValue" || method == "nextName")
            && args.len() == 2
            && matches!(&args[0], Expr::Var(v) if v == obj_name)
            && matches!(&args[1], Expr::Var(v) if v == idx_name)
    )
}

fn replace_next_call_in_stmt(
    stmt: &mut Stmt,
    obj_name: &str,
    idx_name: &str,
    binding: &str,
    iterator_system: &str,
) -> bool {
    match stmt {
        Stmt::VarDecl { init: Some(e), .. } => {
            replace_next_call_in_expr(e, obj_name, idx_name, binding, iterator_system)
        }
        Stmt::Assign { value, .. } => {
            replace_next_call_in_expr(value, obj_name, idx_name, binding, iterator_system)
        }
        Stmt::Expr(e) => replace_next_call_in_expr(e, obj_name, idx_name, binding, iterator_system),
        Stmt::If { cond, .. } => {
            replace_next_call_in_expr(cond, obj_name, idx_name, binding, iterator_system)
        }
        _ => false,
    }
}

fn replace_next_call_in_expr(
    expr: &mut Expr,
    obj_name: &str,
    idx_name: &str,
    binding: &str,
    iterator_system: &str,
) -> bool {
    if is_next_call(expr, obj_name, idx_name, iterator_system) {
        *expr = Expr::Var(binding.to_string());
        return true;
    }
    if let Expr::Cast { expr: inner, .. } = expr {
        if is_next_call(inner, obj_name, idx_name, iterator_system) {
            *expr = Expr::Var(binding.to_string());
            return true;
        }
    }

    match expr {
        Expr::Cast { expr, .. } => {
            replace_next_call_in_expr(expr, obj_name, idx_name, binding, iterator_system)
        }
        Expr::Call { args, .. } | Expr::SystemCall { args, .. } => args
            .iter_mut()
            .any(|a| replace_next_call_in_expr(a, obj_name, idx_name, binding, iterator_system)),
        Expr::CallIndirect { callee, args } => {
            replace_next_call_in_expr(callee, obj_name, idx_name, binding, iterator_system)
                || args.iter_mut().any(|a| {
                    replace_next_call_in_expr(a, obj_name, idx_name, binding, iterator_system)
                })
        }
        Expr::Cmp { lhs, rhs, .. } => {
            replace_next_call_in_expr(lhs, obj_name, idx_name, binding, iterator_system)
                || replace_next_call_in_expr(rhs, obj_name, idx_name, binding, iterator_system)
        }
        Expr::Not(expr) => {
            replace_next_call_in_expr(expr, obj_name, idx_name, binding, iterator_system)
        }
        Expr::Index { collection, index } => {
            replace_next_call_in_expr(collection, obj_name, idx_name, binding, iterator_system)
                || replace_next_call_in_expr(index, obj_name, idx_name, binding, iterator_system)
        }
        Expr::Field { object, .. } => {
            replace_next_call_in_expr(object, obj_name, idx_name, binding, iterator_system)
        }
        Expr::Ternary {
            cond,
            then_val,
            else_val,
        } => {
            replace_next_call_in_expr(cond, obj_name, idx_name, binding, iterator_system)
                || replace_next_call_in_expr(then_val, obj_name, idx_name, binding, iterator_system)
                || replace_next_call_in_expr(else_val, obj_name, idx_name, binding, iterator_system)
        }
        Expr::ArrayInit(elems) => elems
            .iter_mut()
            .any(|e| replace_next_call_in_expr(e, obj_name, idx_name, binding, iterator_system)),
        Expr::TypeCheck { expr, .. } => {
            replace_next_call_in_expr(expr, obj_name, idx_name, binding, iterator_system)
        }
        Expr::LogicalOr { lhs, rhs } | Expr::LogicalAnd { lhs, rhs } => {
            replace_next_call_in_expr(lhs, obj_name, idx_name, binding, iterator_system)
                || replace_next_call_in_expr(rhs, obj_name, idx_name, binding, iterator_system)
        }
        _ => false,
    }
}

// ---------------------------------------------------------------------------
// Loop -> While normalization
// ---------------------------------------------------------------------------

/// Rewrite `while (true) { if (cond) { break; } ...rest }` to
/// `while (!cond) { ...rest }`.
///
/// This is the most common loop pattern produced by the structurizer: a
/// general `Loop` node whose only exit is a leading guard.  Applying this
/// pass before `promote_while_to_for` lets the promotion pass see the
/// resulting `While` and potentially lift it further to a `For`.
///
/// Recurses into all nested statement bodies.
pub fn rewrite_loop_to_while(body: &mut [Stmt]) {
    for stmt in body.iter_mut() {
        recurse_into_stmt(stmt, rewrite_loop_to_while);

        let replacement = try_rewrite_loop_to_while(stmt);
        if let Some(new_stmt) = replacement {
            *stmt = new_stmt;
        }
    }
}

/// Try to match `Loop { [If { cond, [Break], [] }, ...rest] }` and rewrite.
fn try_rewrite_loop_to_while(stmt: &Stmt) -> Option<Stmt> {
    let body = match stmt {
        Stmt::Loop { body } => body,
        _ => return None,
    };

    if body.is_empty() {
        return None;
    }

    let (while_cond, rest) = match &body[0] {
        // `if (cond) { break; }` → `while (!cond) { ...rest }`
        Stmt::If {
            cond,
            then_body,
            else_body,
        } if else_body.is_empty()
            && then_body.len() == 1
            && matches!(then_body[0], Stmt::Break) =>
        {
            (super::negate_expr(cond.clone()), &body[1..])
        }
        // `if (cond) { } else { break; }` → `while (cond) { ...rest }`
        Stmt::If {
            cond,
            then_body,
            else_body,
        } if then_body.is_empty()
            && else_body.len() == 1
            && matches!(else_body[0], Stmt::Break) =>
        {
            (cond.clone(), &body[1..])
        }
        _ => return None,
    };

    Some(Stmt::While {
        cond: while_cond,
        body: rest.to_vec(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::ast::{Expr, Stmt};
    use crate::ir::inst::CmpKind;
    use crate::ir::value::Constant;

    fn var(name: &str) -> Expr {
        Expr::Var(name.to_string())
    }

    fn int(n: i64) -> Expr {
        Expr::Literal(Constant::Int(n))
    }

    fn assign(target: Expr, value: Expr) -> Stmt {
        Stmt::Assign { target, value }
    }

    fn str_lit(s: &str) -> Expr {
        Expr::Literal(Constant::String(s.to_string()))
    }

    fn call(name: &str) -> Expr {
        Expr::Call {
            func: name.to_string(),
            args: vec![],
        }
    }

    /// A non-variable target with a side-effecting index or condition is
    /// not rewritten (evaluation order of target vs condition would change).
    #[test]
    fn ternary_no_rewrite_effectful_complex_target() {
        let target = Expr::Index {
            collection: Box::new(var("a")),
            index: Box::new(call("g")),
        };
        let mut body = vec![Stmt::If {
            cond: var("c"),
            then_body: vec![assign(target.clone(), int(1))],
            else_body: vec![assign(target, int(2))],
        }];
        rewrite_ternary(&mut body);
        assert!(matches!(body[0], Stmt::If { .. }));

        let target = Expr::Field {
            object: Box::new(var("o")),
            field: "f".to_string(),
        };
        let mut body = vec![Stmt::If {
            cond: call("f"),
            then_body: vec![assign(target.clone(), int(1))],
            else_body: vec![assign(target, int(2))],
        }];
        rewrite_ternary(&mut body);
        assert!(matches!(body[0], Stmt::If { .. }));
    }

    #[test]
    fn ternary_rewrite_basic() {
        let mut body = vec![Stmt::If {
            cond: var("c"),
            then_body: vec![assign(var("x"), int(1))],
            else_body: vec![assign(var("x"), int(2))],
        }];

        rewrite_ternary(&mut body);

        assert_eq!(body.len(), 1);
        match &body[0] {
            Stmt::Assign { target, value } => {
                assert_eq!(*target, var("x"));
                match value {
                    Expr::Ternary {
                        cond,
                        then_val,
                        else_val,
                    } => {
                        assert_eq!(**cond, var("c"));
                        assert_eq!(**then_val, int(1));
                        assert_eq!(**else_val, int(2));
                    }
                    other => panic!("Expected Ternary, got: {other:?}"),
                }
            }
            other => panic!("Expected Assign, got: {other:?}"),
        }
    }

    #[test]
    fn ternary_no_rewrite_different_targets() {
        let mut body = vec![Stmt::If {
            cond: var("c"),
            then_body: vec![assign(var("x"), int(1))],
            else_body: vec![assign(var("y"), int(2))],
        }];

        rewrite_ternary(&mut body);
        assert!(matches!(&body[0], Stmt::If { .. }));
    }

    #[test]
    fn ternary_no_rewrite_multi_stmt() {
        let mut body = vec![Stmt::If {
            cond: var("c"),
            then_body: vec![assign(var("x"), int(1)), assign(var("y"), int(2))],
            else_body: vec![assign(var("x"), int(3))],
        }];

        rewrite_ternary(&mut body);
        assert!(matches!(&body[0], Stmt::If { .. }));
    }

    #[test]
    fn ternary_recurses_into_nested() {
        let inner_if = Stmt::If {
            cond: var("c"),
            then_body: vec![assign(var("x"), int(1))],
            else_body: vec![assign(var("x"), int(2))],
        };
        let mut body = vec![Stmt::While {
            cond: var("true"),
            body: vec![inner_if],
        }];

        rewrite_ternary(&mut body);

        match &body[0] {
            Stmt::While { body, .. } => match &body[0] {
                Stmt::Assign { value, .. } => {
                    assert!(matches!(value, Expr::Ternary { .. }));
                }
                other => panic!("Expected Assign, got: {other:?}"),
            },
            other => panic!("Expected While, got: {other:?}"),
        }
    }

    #[test]
    fn minmax_rewrite_ge_max() {
        let mut body = vec![assign(
            var("x"),
            Expr::Ternary {
                cond: Box::new(Expr::Cmp {
                    kind: CmpKind::Ge,
                    lhs: Box::new(var("a")),
                    rhs: Box::new(var("b")),
                }),
                then_val: Box::new(var("a")),
                else_val: Box::new(var("b")),
            },
        )];

        rewrite_minmax(&mut body);

        match &body[0] {
            Stmt::Assign { value, .. } => match value {
                Expr::Call { func, args } => {
                    assert_eq!(func, "Math.max");
                    assert_eq!(args.len(), 2);
                    assert_eq!(args[0], var("a"));
                    assert_eq!(args[1], var("b"));
                }
                other => panic!("Expected Call, got: {other:?}"),
            },
            other => panic!("Expected Assign, got: {other:?}"),
        }
    }

    #[test]
    fn minmax_rewrite_ge_min() {
        let mut body = vec![assign(
            var("x"),
            Expr::Ternary {
                cond: Box::new(Expr::Cmp {
                    kind: CmpKind::Ge,
                    lhs: Box::new(var("a")),
                    rhs: Box::new(var("b")),
                }),
                then_val: Box::new(var("b")),
                else_val: Box::new(var("a")),
            },
        )];

        rewrite_minmax(&mut body);

        match &body[0] {
            Stmt::Assign { value, .. } => match value {
                Expr::Call { func, args } => {
                    assert_eq!(func, "Math.min");
                    assert_eq!(args.len(), 2);
                }
                other => panic!("Expected Call, got: {other:?}"),
            },
            other => panic!("Expected Assign, got: {other:?}"),
        }
    }

    #[test]
    fn minmax_rewrite_le_min() {
        let mut body = vec![assign(
            var("x"),
            Expr::Ternary {
                cond: Box::new(Expr::Cmp {
                    kind: CmpKind::Le,
                    lhs: Box::new(var("a")),
                    rhs: Box::new(var("b")),
                }),
                then_val: Box::new(var("a")),
                else_val: Box::new(var("b")),
            },
        )];

        rewrite_minmax(&mut body);

        match &body[0] {
            Stmt::Assign { value, .. } => match value {
                Expr::Call { func, .. } => assert_eq!(func, "Math.min"),
                other => panic!("Expected Call, got: {other:?}"),
            },
            other => panic!("Expected Assign, got: {other:?}"),
        }
    }

    #[test]
    fn minmax_rewrite_le_max() {
        let mut body = vec![assign(
            var("x"),
            Expr::Ternary {
                cond: Box::new(Expr::Cmp {
                    kind: CmpKind::Le,
                    lhs: Box::new(var("a")),
                    rhs: Box::new(var("b")),
                }),
                then_val: Box::new(var("b")),
                else_val: Box::new(var("a")),
            },
        )];

        rewrite_minmax(&mut body);

        match &body[0] {
            Stmt::Assign { value, .. } => match value {
                Expr::Call { func, .. } => assert_eq!(func, "Math.max"),
                other => panic!("Expected Call, got: {other:?}"),
            },
            other => panic!("Expected Assign, got: {other:?}"),
        }
    }

    #[test]
    fn minmax_no_rewrite_mismatched_operands() {
        let mut body = vec![assign(
            var("x"),
            Expr::Ternary {
                cond: Box::new(Expr::Cmp {
                    kind: CmpKind::Ge,
                    lhs: Box::new(var("a")),
                    rhs: Box::new(var("b")),
                }),
                then_val: Box::new(var("c")),
                else_val: Box::new(var("d")),
            },
        )];

        rewrite_minmax(&mut body);
        assert!(matches!(
            &body[0],
            Stmt::Assign {
                value: Expr::Ternary { .. },
                ..
            }
        ));
    }

    #[test]
    fn minmax_no_rewrite_eq() {
        let mut body = vec![assign(
            var("x"),
            Expr::Ternary {
                cond: Box::new(Expr::Cmp {
                    kind: CmpKind::Eq,
                    lhs: Box::new(var("a")),
                    rhs: Box::new(var("b")),
                }),
                then_val: Box::new(var("a")),
                else_val: Box::new(var("b")),
            },
        )];

        rewrite_minmax(&mut body);
        assert!(matches!(
            &body[0],
            Stmt::Assign {
                value: Expr::Ternary { .. },
                ..
            }
        ));
    }

    #[test]
    fn combined_ternary_then_minmax() {
        let mut body = vec![Stmt::If {
            cond: Expr::Cmp {
                kind: CmpKind::Ge,
                lhs: Box::new(var("a")),
                rhs: Box::new(var("b")),
            },
            then_body: vec![assign(var("x"), var("a"))],
            else_body: vec![assign(var("x"), var("b"))],
        }];

        rewrite_ternary(&mut body);
        rewrite_minmax(&mut body);

        match &body[0] {
            Stmt::Assign { value, .. } => match value {
                Expr::Call { func, args } => {
                    assert_eq!(func, "Math.max");
                    assert_eq!(args[0], var("a"));
                    assert_eq!(args[1], var("b"));
                }
                other => panic!("Expected Call, got: {other:?}"),
            },
            other => panic!("Expected Assign, got: {other:?}"),
        }
    }

    #[test]
    fn minmax_with_expressions() {
        let a_plus_1 = Expr::Call {
            func: "add_i32".to_string(),
            args: vec![var("a"), int(1)],
        };
        let b_times_2 = Expr::Call {
            func: "mul_i32".to_string(),
            args: vec![var("b"), int(2)],
        };

        let mut body = vec![assign(
            var("x"),
            Expr::Ternary {
                cond: Box::new(Expr::Cmp {
                    kind: CmpKind::Ge,
                    lhs: Box::new(a_plus_1.clone()),
                    rhs: Box::new(b_times_2.clone()),
                }),
                then_val: Box::new(a_plus_1),
                else_val: Box::new(b_times_2),
            },
        )];

        rewrite_minmax(&mut body);

        match &body[0] {
            Stmt::Assign { value, .. } => match value {
                Expr::Call { func, .. } => assert_eq!(func, "Math.max"),
                other => panic!("Expected Call, got: {other:?}"),
            },
            other => panic!("Expected Assign, got: {other:?}"),
        }
    }

    #[test]
    fn ternary_with_passthrough_branch() {
        use super::super::cleanup::eliminate_self_assigns;

        let mut body = vec![Stmt::If {
            cond: var("c"),
            then_body: vec![assign(var("x"), int(1))],
            else_body: vec![assign(var("x"), var("x"))],
        }];

        rewrite_ternary(&mut body);
        assert!(matches!(&body[0], Stmt::If { .. }), "Should remain If");

        eliminate_self_assigns(&mut body);

        assert_eq!(body.len(), 1);
        match &body[0] {
            Stmt::If {
                cond,
                then_body,
                else_body,
            } => {
                assert_eq!(*cond, var("c"));
                assert_eq!(then_body.len(), 1);
                assert!(matches!(&then_body[0], Stmt::Assign { target, value }
                    if *target == var("x") && *value == int(1)));
                assert!(else_body.is_empty());
            }
            other => panic!("Expected If, got: {other:?}"),
        }
    }

    #[test]
    fn lower_output_nodes_rewrites_harlowe_h() {
        let mut body = vec![Stmt::Expr(Expr::SystemCall {
            system: "Harlowe.H".into(),
            method: "text".into(),
            args: vec![str_lit("hello")],
        })];
        lower_output_nodes(&mut body, "Harlowe.H", "h");
        match &body[0] {
            Stmt::Expr(Expr::MethodCall {
                receiver,
                method,
                args,
            }) => {
                assert_eq!(**receiver, var("h"));
                assert_eq!(method, "text");
                assert_eq!(args.len(), 1);
                assert_eq!(args[0], str_lit("hello"));
            }
            other => panic!("Expected MethodCall h.text, got: {other:?}"),
        }
    }

    #[test]
    fn lower_output_nodes_harlowe_h_no_args() {
        let mut body = vec![Stmt::Expr(Expr::SystemCall {
            system: "Harlowe.H".into(),
            method: "br".into(),
            args: vec![],
        })];
        lower_output_nodes(&mut body, "Harlowe.H", "h");
        match &body[0] {
            Stmt::Expr(Expr::MethodCall {
                receiver,
                method,
                args,
            }) => {
                assert_eq!(**receiver, var("h"));
                assert_eq!(method, "br");
                assert!(args.is_empty());
            }
            other => panic!("Expected MethodCall h.br, got: {other:?}"),
        }
    }

    #[test]
    fn lower_output_nodes_ignores_other_systems() {
        let mut body = vec![Stmt::Expr(Expr::SystemCall {
            system: "Harlowe.State".into(),
            method: "get".into(),
            args: vec![str_lit("x")],
        })];
        lower_output_nodes(&mut body, "Harlowe.H", "h");
        match &body[0] {
            Stmt::Expr(Expr::SystemCall { system, method, .. }) => {
                assert_eq!(system, "Harlowe.State");
                assert_eq!(method, "get");
            }
            other => panic!("Expected SystemCall passthrough, got: {other:?}"),
        }
    }

    #[test]
    fn loop_to_while_leading_break_guard() {
        let mut body = vec![Stmt::Loop {
            body: vec![
                Stmt::If {
                    cond: var("done"),
                    then_body: vec![Stmt::Break],
                    else_body: vec![],
                },
                assign(var("x"), int(1)),
            ],
        }];

        rewrite_loop_to_while(&mut body);

        match &body[0] {
            Stmt::While { cond, body: wb } => {
                // Condition should be negated: !done
                assert!(
                    matches!(cond, Expr::Not(_)),
                    "Expected negated cond, got: {cond:?}"
                );
                assert_eq!(wb.len(), 1, "Body should contain the rest stmt");
            }
            other => panic!("Expected While, got: {other:?}"),
        }
    }

    /// `while(true) { if (cond) {{ }} else {{ break; }} ...rest }` → `while (cond) { ...rest }`
    #[test]
    fn loop_to_while_empty_then_break_else_guard() {
        let mut body = vec![Stmt::Loop {
            body: vec![
                Stmt::If {
                    cond: var("running"),
                    then_body: vec![],
                    else_body: vec![Stmt::Break],
                },
                assign(var("y"), int(2)),
            ],
        }];

        rewrite_loop_to_while(&mut body);

        match &body[0] {
            Stmt::While { cond, body: wb } => {
                assert_eq!(*cond, var("running"), "Condition should be unchanged");
                assert_eq!(wb.len(), 1, "Body should contain the rest stmt");
            }
            other => panic!("Expected While, got: {other:?}"),
        }
    }

    /// `loop { if (a < b) break; ... }` becomes `while (!(a < b))`, not
    /// `while (a >= b)` (wrong for NaN); `==` still flips to `!=`.
    #[test]
    fn loop_to_while_keeps_ordered_negation() {
        let cmp = |kind| Expr::Cmp {
            kind,
            lhs: Box::new(var("a")),
            rhs: Box::new(var("b")),
        };
        for (kind, expected) in [
            (CmpKind::Lt, Expr::Not(Box::new(cmp(CmpKind::Lt)))),
            (CmpKind::Eq, cmp(CmpKind::Ne)),
        ] {
            let mut body = vec![Stmt::Loop {
                body: vec![
                    Stmt::If {
                        cond: cmp(kind),
                        then_body: vec![Stmt::Break],
                        else_body: vec![],
                    },
                    assign(var("y"), int(2)),
                ],
            }];
            rewrite_loop_to_while(&mut body);
            match &body[0] {
                Stmt::While { cond, .. } => assert_eq!(*cond, expected),
                other => panic!("Expected While, got: {other:?}"),
            }
        }
    }

    /// A `Loop` with no leading guard must not be rewritten.
    #[test]
    fn loop_to_while_no_guard_unchanged() {
        let mut body = vec![Stmt::Loop {
            body: vec![assign(var("x"), int(0))],
        }];

        rewrite_loop_to_while(&mut body);

        assert!(
            matches!(&body[0], Stmt::Loop { .. }),
            "Should remain a Loop"
        );
    }

    /// An empty `Loop` must not be rewritten.
    #[test]
    fn loop_to_while_empty_unchanged() {
        let mut body = vec![Stmt::Loop { body: vec![] }];

        rewrite_loop_to_while(&mut body);

        assert!(
            matches!(&body[0], Stmt::Loop { .. }),
            "Empty Loop should remain unchanged"
        );
    }

    /// The pass must recurse into nested loops.
    #[test]
    fn loop_to_while_recurses_into_nested() {
        let mut body = vec![Stmt::While {
            cond: var("outer"),
            body: vec![Stmt::Loop {
                body: vec![
                    Stmt::If {
                        cond: var("inner_done"),
                        then_body: vec![Stmt::Break],
                        else_body: vec![],
                    },
                    assign(var("z"), int(3)),
                ],
            }],
        }];

        rewrite_loop_to_while(&mut body);

        match &body[0] {
            Stmt::While {
                body: outer_body, ..
            } => {
                assert!(
                    matches!(&outer_body[0], Stmt::While { .. }),
                    "Inner Loop should have been rewritten to While: {outer_body:?}"
                );
            }
            other => panic!("Expected outer While, got: {other:?}"),
        }
    }
}
