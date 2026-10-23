//! Flash/AVM2-specific JsExpr → JsExpr rewrite pass.
//!
//! The Flash frontend emits exactly two system calls: `Flash.Class.constructSuper`
//! (only as `constructSuper(this)` in the constructor of a class whose
//! superclass is `Object`) and `Flash.Object.newObject` (only with string
//! constant keys). Both are resolved here; any other system call that survives
//! lowering is an error, never printed as an unresolved call.

use reincarnate_core::ir::Constant;

use crate::js_ast::{JsExpr, JsFunction, JsStmt};

/// The system calls this pass resolves completely; they need no runtime
/// module, so no import is emitted for them.
pub const RESOLVED_SYSTEMS: [&str; 2] = ["Flash.Class", "Flash.Object"];

/// Rewrite a lowered JS function, resolving the Flash system calls.
///
/// `class_has_superclass` is whether the emitted class has an `extends`
/// clause. The frontend only emits `constructSuper` for `Object`-derived
/// classes, whose constructor call has no effect and is dropped; reaching one
/// in a class with a superclass (or outside a class) is an error.
pub fn rewrite_flash_function(
    mut func: JsFunction,
    class_has_superclass: bool,
) -> Result<JsFunction, String> {
    func.body = rewrite_stmts(std::mem::take(&mut func.body), class_has_superclass)
        .map_err(|e| format!("{}: {e}", func.name))?;
    Ok(func)
}

fn rewrite_stmts(stmts: Vec<JsStmt>, has_super: bool) -> Result<Vec<JsStmt>, String> {
    let mut out = Vec::with_capacity(stmts.len());
    for stmt in stmts {
        if let Some(stmt) = rewrite_stmt(stmt, has_super)? {
            out.push(stmt);
        }
    }
    Ok(out)
}

fn is_construct_super(expr: &JsExpr) -> Option<&[JsExpr]> {
    match expr {
        JsExpr::SystemCall {
            system,
            method,
            args,
        } if system == "Flash.Class" && method == "constructSuper" => Some(args),
        _ => None,
    }
}

/// Rewrite one statement; `None` drops it.
fn rewrite_stmt(stmt: JsStmt, has_super: bool) -> Result<Option<JsStmt>, String> {
    if let JsStmt::Expr(expr) = &stmt {
        if let Some(args) = is_construct_super(expr) {
            if has_super {
                return Err("constructSuper in a class that has a superclass".to_string());
            }
            if !matches!(args, [JsExpr::This]) {
                return Err(format!(
                    "constructSuper must be called with `this` alone, got {args:?}"
                ));
            }
            return Ok(None);
        }
    }
    let r = |e| rewrite_expr(e, has_super);
    let rs = |s| rewrite_stmts(s, has_super);
    Ok(Some(match stmt {
        JsStmt::VarDecl {
            name,
            ty,
            init,
            mutable,
        } => JsStmt::VarDecl {
            name,
            ty,
            init: init.map(r).transpose()?,
            mutable,
        },
        JsStmt::Assign { target, value } => JsStmt::Assign {
            target: r(target)?,
            value: r(value)?,
        },
        JsStmt::CompoundAssign { target, op, value } => JsStmt::CompoundAssign {
            target: r(target)?,
            op,
            value: r(value)?,
        },
        JsStmt::Expr(expr) => JsStmt::Expr(r(expr)?),
        JsStmt::If {
            cond,
            then_body,
            else_body,
        } => JsStmt::If {
            cond: r(cond)?,
            then_body: rs(then_body)?,
            else_body: rs(else_body)?,
        },
        JsStmt::While { cond, body } => JsStmt::While {
            cond: r(cond)?,
            body: rs(body)?,
        },
        JsStmt::For {
            init,
            cond,
            update,
            body,
        } => JsStmt::For {
            init: rs(init)?,
            cond: r(cond)?,
            update: rs(update)?,
            body: rs(body)?,
        },
        JsStmt::Loop { body } => JsStmt::Loop { body: rs(body)? },
        JsStmt::ForOf {
            binding,
            declare,
            binding_ty,
            iterable,
            body,
        } => JsStmt::ForOf {
            binding,
            declare,
            binding_ty,
            iterable: r(iterable)?,
            body: rs(body)?,
        },
        JsStmt::Return(expr) => JsStmt::Return(expr.map(r).transpose()?),
        JsStmt::Throw(expr) => JsStmt::Throw(r(expr)?),
        JsStmt::Break | JsStmt::Continue | JsStmt::LabeledBreak { .. } => stmt,
        JsStmt::Switch {
            value,
            cases,
            default_body,
        } => JsStmt::Switch {
            value: r(value)?,
            cases: cases
                .into_iter()
                .map(|(c, body)| Ok((r(c)?, rs(body)?)))
                .collect::<Result<_, String>>()?,
            default_body: rs(default_body)?,
        },
    }))
}

fn rewrite_all(exprs: Vec<JsExpr>, has_super: bool) -> Result<Vec<JsExpr>, String> {
    exprs
        .into_iter()
        .map(|e| rewrite_expr(e, has_super))
        .collect()
}

fn rewrite_expr(expr: JsExpr, has_super: bool) -> Result<JsExpr, String> {
    let b = |e: Box<JsExpr>| rewrite_expr(*e, has_super).map(Box::new);
    Ok(match expr {
        JsExpr::SystemCall {
            system,
            method,
            args,
        } => {
            // newObject(k1, v1, k2, v2, ...) → { k1: v1, k2: v2, ... }. Duplicate
            // keys are left in place for the `dedup_object_keys` pass.
            if system == "Flash.Object" && method == "newObject" && args.len() % 2 == 0 {
                let mut pairs = Vec::with_capacity(args.len() / 2);
                let mut it = args.into_iter();
                while let (Some(key), Some(value)) = (it.next(), it.next()) {
                    let JsExpr::Literal(Constant::String(key)) = key else {
                        return Err(format!(
                            "Flash.Object.newObject: key {key:?} is not a string literal"
                        ));
                    };
                    pairs.push((key, rewrite_expr(value, has_super)?));
                }
                return Ok(JsExpr::ObjectInit(pairs));
            }
            return Err(format!(
                "unresolved Flash system call {system}.{method} with {} argument(s)",
                args.len()
            ));
        }
        JsExpr::Literal(_) | JsExpr::Var(_) | JsExpr::This => expr,
        JsExpr::Binary { op, lhs, rhs } => JsExpr::Binary {
            op,
            lhs: b(lhs)?,
            rhs: b(rhs)?,
        },
        JsExpr::Unary { op, expr } => JsExpr::Unary { op, expr: b(expr)? },
        JsExpr::Cmp { kind, lhs, rhs } => JsExpr::Cmp {
            kind,
            lhs: b(lhs)?,
            rhs: b(rhs)?,
        },
        JsExpr::Field { object, field } => JsExpr::Field {
            object: b(object)?,
            field,
        },
        JsExpr::Index { collection, index } => JsExpr::Index {
            collection: b(collection)?,
            index: b(index)?,
        },
        JsExpr::Call { callee, args } => JsExpr::Call {
            callee: b(callee)?,
            args: rewrite_all(args, has_super)?,
        },
        JsExpr::Ternary {
            cond,
            then_val,
            else_val,
        } => JsExpr::Ternary {
            cond: b(cond)?,
            then_val: b(then_val)?,
            else_val: b(else_val)?,
        },
        JsExpr::LogicalOr { lhs, rhs } => JsExpr::LogicalOr {
            lhs: b(lhs)?,
            rhs: b(rhs)?,
        },
        JsExpr::LogicalAnd { lhs, rhs } => JsExpr::LogicalAnd {
            lhs: b(lhs)?,
            rhs: b(rhs)?,
        },
        JsExpr::Cast {
            expr,
            from,
            ty,
            kind,
        } => JsExpr::Cast {
            expr: b(expr)?,
            from,
            ty,
            kind,
        },
        JsExpr::TypeCheck {
            expr,
            ty,
            use_instanceof,
        } => JsExpr::TypeCheck {
            expr: b(expr)?,
            ty,
            use_instanceof,
        },
        JsExpr::ArrayInit(elems) => JsExpr::ArrayInit(rewrite_all(elems, has_super)?),
        JsExpr::ObjectInit(pairs) => JsExpr::ObjectInit(
            pairs
                .into_iter()
                .map(|(k, v)| Ok((k, rewrite_expr(v, has_super)?)))
                .collect::<Result<_, String>>()?,
        ),
        JsExpr::TupleInit(elems) => JsExpr::TupleInit(rewrite_all(elems, has_super)?),
        JsExpr::Not(e) => JsExpr::Not(b(e)?),
        JsExpr::PostIncrement(e) => JsExpr::PostIncrement(b(e)?),
        JsExpr::Spread(e) => JsExpr::Spread(b(e)?),
        JsExpr::GeneratorCreate { func, args } => JsExpr::GeneratorCreate {
            func,
            args: rewrite_all(args, has_super)?,
        },
        JsExpr::GeneratorResume(e) => JsExpr::GeneratorResume(b(e)?),
        JsExpr::Yield(v) => JsExpr::Yield(v.map(b).transpose()?),
        JsExpr::New { callee, args } => JsExpr::New {
            callee: b(callee)?,
            args: rewrite_all(args, has_super)?,
        },
        JsExpr::TypeOf(e) => JsExpr::TypeOf(b(e)?),
        JsExpr::In { key, object } => JsExpr::In {
            key: b(key)?,
            object: b(object)?,
        },
        JsExpr::Delete { object, key } => JsExpr::Delete {
            object: b(object)?,
            key: b(key)?,
        },
        JsExpr::SuperCall { args } => JsExpr::SuperCall {
            args: rewrite_all(args, has_super)?,
        },
        JsExpr::SuperMethodCall { method, args } => JsExpr::SuperMethodCall {
            method,
            args: rewrite_all(args, has_super)?,
        },
        JsExpr::Assign { lhs, rhs } => JsExpr::Assign {
            lhs: b(lhs)?,
            rhs: b(rhs)?,
        },
        JsExpr::LooseEq { lhs, rhs } => JsExpr::LooseEq {
            lhs: b(lhs)?,
            rhs: b(rhs)?,
        },
        JsExpr::LooseNe { lhs, rhs } => JsExpr::LooseNe {
            lhs: b(lhs)?,
            rhs: b(rhs)?,
        },
        JsExpr::StrictEq { lhs, rhs } => JsExpr::StrictEq {
            lhs: b(lhs)?,
            rhs: b(rhs)?,
        },
        JsExpr::StrictNe { lhs, rhs } => JsExpr::StrictNe {
            lhs: b(lhs)?,
            rhs: b(rhs)?,
        },
        JsExpr::NonNull(e) => JsExpr::NonNull(b(e)?),
        JsExpr::NullCoalesceAssign { target, value } => JsExpr::NullCoalesceAssign {
            target: b(target)?,
            value: b(value)?,
        },
        JsExpr::ArrowFunction {
            params,
            return_ty,
            body,
            has_rest_param,
            infer_param_types,
        } => JsExpr::ArrowFunction {
            params,
            return_ty,
            body: rewrite_stmts(body, has_super)?,
            has_rest_param,
            infer_param_types,
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn func(body: Vec<JsStmt>) -> JsFunction {
        JsFunction {
            name: "C::new".into(),
            params: vec![],
            param_defaults: vec![],
            return_ty: reincarnate_core::ir::Type::Void,
            body,
            is_generator: false,
            visibility: reincarnate_core::ir::Visibility::Public,
            method_kind: reincarnate_core::ir::MethodKind::Constructor,
            has_rest_param: false,
            num_capture_params: 0,
            capture_modes: vec![],
        }
    }

    fn syscall(system: &str, method: &str, args: Vec<JsExpr>) -> JsExpr {
        JsExpr::SystemCall {
            system: system.into(),
            method: method.into(),
            args,
        }
    }

    #[test]
    fn construct_super_of_object_is_dropped() {
        let f = func(vec![JsStmt::Expr(syscall(
            "Flash.Class",
            "constructSuper",
            vec![JsExpr::This],
        ))]);
        assert!(rewrite_flash_function(f, false).unwrap().body.is_empty());
    }

    #[test]
    fn construct_super_with_a_superclass_is_an_error() {
        let f = func(vec![JsStmt::Expr(syscall(
            "Flash.Class",
            "constructSuper",
            vec![JsExpr::This],
        ))]);
        assert!(rewrite_flash_function(f, true).is_err());
    }

    #[test]
    fn construct_super_with_arguments_is_an_error() {
        let f = func(vec![JsStmt::Expr(syscall(
            "Flash.Class",
            "constructSuper",
            vec![JsExpr::This, JsExpr::Literal(Constant::Int(1))],
        ))]);
        assert!(rewrite_flash_function(f, false).is_err());
    }

    #[test]
    fn new_object_becomes_an_object_literal() {
        let f = func(vec![JsStmt::Return(Some(syscall(
            "Flash.Object",
            "newObject",
            vec![
                JsExpr::Literal(Constant::String("x".into())),
                JsExpr::Literal(Constant::Int(1)),
            ],
        )))]);
        let body = rewrite_flash_function(f, false).unwrap().body;
        assert_eq!(
            body,
            vec![JsStmt::Return(Some(JsExpr::ObjectInit(vec![(
                "x".into(),
                JsExpr::Literal(Constant::Int(1))
            )])))]
        );
    }

    #[test]
    fn new_object_with_a_non_string_key_is_an_error() {
        let f = func(vec![JsStmt::Expr(syscall(
            "Flash.Object",
            "newObject",
            vec![JsExpr::Var("k".into()), JsExpr::Literal(Constant::Int(1))],
        ))]);
        assert!(rewrite_flash_function(f, false).is_err());
    }

    #[test]
    fn other_system_calls_are_errors() {
        let f = func(vec![JsStmt::Expr(syscall(
            "Flash.Scope",
            "findPropStrict",
            vec![],
        ))]);
        assert!(rewrite_flash_function(f, false)
            .unwrap_err()
            .contains("unresolved Flash system call"));
    }
}
