//! SugarCube-specific JsExpr → JsExpr rewrites.
//!
//! Converts `SugarCube.Engine.*` SystemCall nodes into native JavaScript
//! constructs: `new`, `typeof`, `delete`, `in`, `Math.pow`, `String()`,
//! null-checks (`def`/`ndef`/`is_nullish`).

use reincarnate_core::error::CoreError;
use reincarnate_core::ir::value::Constant;
use reincarnate_core::ir::CmpKind;

use crate::js_ast::{BinOp, JsExpr, UnaryOp};
use crate::rewrites::take_arg;

/// Fails if a method this module rewrites is called with an argument count
/// the frontend never emits. The runtime has no function to pass such a call to.
fn check_arity(method: &str, n_args: usize) -> Result<(), CoreError> {
    let ok = match method {
        "typeof" | "delete" | "def" | "ndef" | "is_nullish" | "to_string" | "to_numeric"
        | "neg" => n_args == 1,
        "in" | "pow" | "loose_eq" | "loose_ne" | "add" | "sub" | "mul" | "div" | "rem" => {
            n_args == 2
        }
        "new" => n_args >= 1,
        _ => true,
    };
    if !ok {
        return Err(CoreError::Project(format!(
            "SugarCube.Engine.{method}: unexpected argument count {n_args}"
        )));
    }
    Ok(())
}

/// Try to rewrite a `SugarCube.Engine.*` SystemCall.
pub(super) fn try_rewrite(
    method: &str,
    args: &mut Vec<JsExpr>,
) -> Result<Option<JsExpr>, CoreError> {
    check_arity(method, args.len())?;
    Ok(match method {
        // new(callee, ...args) → new callee(...args)
        "new" => {
            let mut a = std::mem::take(args);
            let callee = a.remove(0);
            Some(JsExpr::New {
                callee: Box::new(callee),
                args: a,
            })
        }

        // typeof(v) → typeof v
        "typeof" => {
            let v = take_arg(args, "SugarCube.Engine.typeof")?;
            Some(JsExpr::TypeOf(Box::new(v)))
        }

        // delete(expr) → delete expr
        "delete" => {
            let v = take_arg(args, "SugarCube.Engine.delete")?;
            match v {
                JsExpr::Field { object, field } => Some(JsExpr::Delete {
                    object,
                    key: Box::new(JsExpr::Literal(Constant::String(field))),
                }),
                JsExpr::Index { collection, index } => Some(JsExpr::Delete {
                    object: collection,
                    key: index,
                }),
                other => {
                    return Err(CoreError::Project(format!(
                        "SugarCube.Engine.delete: operand must be a property or index access, \
                         got {other:?}"
                    )))
                }
            }
        }

        // in(key, obj) → key in obj
        "in" => {
            let obj = take_arg(args, "SugarCube.Engine.in")?;
            let key = take_arg(args, "SugarCube.Engine.in")?;
            Some(JsExpr::In {
                key: Box::new(key),
                object: Box::new(obj),
            })
        }

        // The other arithmetic methods are JavaScript's operators.
        "add" | "sub" | "mul" | "div" | "rem" => {
            let rhs = take_arg(args, "SugarCube.Engine arithmetic")?;
            let lhs = take_arg(args, "SugarCube.Engine arithmetic")?;
            Some(JsExpr::Binary {
                op: match method {
                    "add" => BinOp::Add,
                    "sub" => BinOp::Sub,
                    "mul" => BinOp::Mul,
                    "div" => BinOp::Div,
                    _ => BinOp::Rem,
                },
                lhs: Box::new(lhs),
                rhs: Box::new(rhs),
            })
        }
        "neg" => {
            let v = take_arg(args, "SugarCube.Engine.neg")?;
            Some(JsExpr::Unary {
                op: UnaryOp::Neg,
                expr: Box::new(v),
            })
        }

        // pow(a, b) → Math.pow(a, b), which is `a ** b` for Numbers (ECMA-262 defines both
        // by Number::exponentiate). The IR has no type for a BigInt, so none is emitted.
        "pow" => {
            let b = take_arg(args, "SugarCube.Engine.pow")?;
            let a = take_arg(args, "SugarCube.Engine.pow")?;
            Some(JsExpr::Call {
                callee: Box::new(JsExpr::Field {
                    object: Box::new(JsExpr::Var("Math".into())),
                    field: "pow".into(),
                }),
                args: vec![a, b],
            })
        }

        // def(v) → v != null (loose inequality)
        "def" => {
            let v = take_arg(args, "SugarCube.Engine.def")?;
            Some(JsExpr::Cmp {
                kind: CmpKind::Ne,
                lhs: Box::new(v),
                rhs: Box::new(JsExpr::Literal(Constant::Null)),
            })
        }

        // ndef(v) → v == null (loose equality)
        "ndef" => {
            let v = take_arg(args, "SugarCube.Engine.ndef")?;
            Some(JsExpr::Cmp {
                kind: CmpKind::Eq,
                lhs: Box::new(v),
                rhs: Box::new(JsExpr::Literal(Constant::Null)),
            })
        }

        // is_nullish(v) → v == null (loose equality, matches null and undefined)
        "is_nullish" => {
            let v = take_arg(args, "SugarCube.Engine.is_nullish")?;
            Some(JsExpr::Cmp {
                kind: CmpKind::Eq,
                lhs: Box::new(v),
                rhs: Box::new(JsExpr::Literal(Constant::Null)),
            })
        }

        // to_string(v) → String(v)
        "to_string" => {
            let v = take_arg(args, "SugarCube.Engine.to_string")?;
            Some(JsExpr::Call {
                callee: Box::new(JsExpr::Var("String".into())),
                args: vec![v],
            })
        }

        // to_numeric(v) → Number(v). `ToNumeric` differs for a BigInt only, whose type the
        // IR does not have, so that a value of one is never emitted.
        "to_numeric" => {
            let v = take_arg(args, "SugarCube.Engine.to_numeric")?;
            Some(JsExpr::Call {
                callee: Box::new(JsExpr::Var("Number".into())),
                args: vec![v],
            })
        }

        // loose_eq(a, b) → a == b (JavaScript coercing equality)
        "loose_eq" => {
            let b = take_arg(args, "SugarCube.Engine.loose_eq")?;
            let a = take_arg(args, "SugarCube.Engine.loose_eq")?;
            Some(JsExpr::LooseEq {
                lhs: Box::new(a),
                rhs: Box::new(b),
            })
        }

        // loose_ne(a, b) → a != b (JavaScript coercing inequality)
        "loose_ne" => {
            let b = take_arg(args, "SugarCube.Engine.loose_ne")?;
            let a = take_arg(args, "SugarCube.Engine.loose_ne")?;
            Some(JsExpr::LooseNe {
                lhs: Box::new(a),
                rhs: Box::new(b),
            })
        }

        // Everything else passes through to the runtime via the SystemCall
        // fallback in the printer.
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::js_ast::{JsExpr, JsFunction, JsStmt};
    use reincarnate_core::ir::value::Constant;
    use reincarnate_core::ir::{MethodKind, Type, Visibility};

    fn func_with_expr(expr: JsExpr) -> JsFunction {
        JsFunction {
            name: "test".into(),
            params: vec![],
            param_defaults: vec![],
            return_ty: Type::Void,
            body: vec![JsStmt::Expr(expr)],
            is_generator: false,
            visibility: Visibility::Public,
            method_kind: MethodKind::Free,
            has_rest_param: false,
            num_capture_params: 0,
            capture_modes: vec![],
        }
    }

    fn extract_expr(func: &JsFunction) -> &JsExpr {
        match &func.body[0] {
            JsStmt::Expr(e) => e,
            _ => panic!("expected Expr statement"),
        }
    }

    #[test]
    fn rewrite_new() {
        let expr = JsExpr::SystemCall {
            system: "SugarCube.Engine".into(),
            method: "new".into(),
            args: vec![
                JsExpr::Var("Date".into()),
                JsExpr::Literal(Constant::Int(2025)),
            ],
        };
        let func = super::super::rewrite_twine_function(func_with_expr(expr)).unwrap();
        assert!(matches!(extract_expr(&func), JsExpr::New { .. }));
    }

    #[test]
    fn arithmetic_is_rewritten_to_operators() {
        let call = |method: &str, args: &[&str]| JsExpr::SystemCall {
            system: "SugarCube.Engine".into(),
            method: method.into(),
            args: args.iter().map(|a| JsExpr::Var((*a).into())).collect(),
        };
        let rewrite = |expr| super::super::rewrite_twine_function(func_with_expr(expr)).unwrap();
        for (method, expected) in [
            ("add", BinOp::Add),
            ("sub", BinOp::Sub),
            ("mul", BinOp::Mul),
            ("div", BinOp::Div),
            ("rem", BinOp::Rem),
        ] {
            let func = rewrite(call(method, &["a", "b"]));
            let JsExpr::Binary { op, lhs, rhs } = extract_expr(&func) else {
                panic!("{method}: {:?}", extract_expr(&func));
            };
            assert_eq!(*op, expected);
            assert!(matches!(&**lhs, JsExpr::Var(v) if v == "a"));
            assert!(matches!(&**rhs, JsExpr::Var(v) if v == "b"));
        }
        assert!(matches!(
            extract_expr(&rewrite(call("neg", &["a"]))),
            JsExpr::Unary {
                op: UnaryOp::Neg,
                ..
            }
        ));
        assert!(matches!(
            extract_expr(&rewrite(call("to_numeric", &["a"]))),
            JsExpr::Call { callee, .. } if matches!(&**callee, JsExpr::Var(v) if v == "Number")
        ));
    }

    #[test]
    fn rewrite_typeof() {
        let expr = JsExpr::SystemCall {
            system: "SugarCube.Engine".into(),
            method: "typeof".into(),
            args: vec![JsExpr::Var("x".into())],
        };
        let func = super::super::rewrite_twine_function(func_with_expr(expr)).unwrap();
        assert!(matches!(extract_expr(&func), JsExpr::TypeOf(_)));
    }

    #[test]
    fn rewrite_def_ndef() {
        let def = JsExpr::SystemCall {
            system: "SugarCube.Engine".into(),
            method: "def".into(),
            args: vec![JsExpr::Var("x".into())],
        };
        let func = super::super::rewrite_twine_function(func_with_expr(def)).unwrap();
        assert!(matches!(
            extract_expr(&func),
            JsExpr::Cmp {
                kind: CmpKind::Ne,
                ..
            }
        ));

        let ndef = JsExpr::SystemCall {
            system: "SugarCube.Engine".into(),
            method: "ndef".into(),
            args: vec![JsExpr::Var("x".into())],
        };
        let func = super::super::rewrite_twine_function(func_with_expr(ndef)).unwrap();
        assert!(matches!(
            extract_expr(&func),
            JsExpr::Cmp {
                kind: CmpKind::Eq,
                ..
            }
        ));
    }

    #[test]
    fn rewrite_pow() {
        let expr = JsExpr::SystemCall {
            system: "SugarCube.Engine".into(),
            method: "pow".into(),
            args: vec![JsExpr::Var("a".into()), JsExpr::Var("b".into())],
        };
        let func = super::super::rewrite_twine_function(func_with_expr(expr)).unwrap();
        assert!(matches!(extract_expr(&func), JsExpr::Call { .. }));
    }

    #[test]
    fn rewrite_in() {
        let expr = JsExpr::SystemCall {
            system: "SugarCube.Engine".into(),
            method: "in".into(),
            args: vec![
                JsExpr::Literal(Constant::String("key".into())),
                JsExpr::Var("obj".into()),
            ],
        };
        let func = super::super::rewrite_twine_function(func_with_expr(expr)).unwrap();
        assert!(matches!(extract_expr(&func), JsExpr::In { .. }));
    }

    #[test]
    fn passthrough_state_get() {
        let expr = JsExpr::SystemCall {
            system: "SugarCube.State".into(),
            method: "get".into(),
            args: vec![JsExpr::Literal(Constant::String("name".into()))],
        };
        let func = super::super::rewrite_twine_function(func_with_expr(expr)).unwrap();
        assert!(matches!(extract_expr(&func), JsExpr::SystemCall { .. }));
    }

    #[test]
    fn passthrough_engine_eval() {
        let expr = JsExpr::SystemCall {
            system: "SugarCube.Engine".into(),
            method: "eval".into(),
            args: vec![JsExpr::Literal(Constant::String("code".into()))],
        };
        let func = super::super::rewrite_twine_function(func_with_expr(expr)).unwrap();
        assert!(matches!(extract_expr(&func), JsExpr::SystemCall { .. }));
    }

    #[test]
    fn rewrite_to_string() {
        let expr = JsExpr::SystemCall {
            system: "SugarCube.Engine".into(),
            method: "to_string".into(),
            args: vec![JsExpr::Var("x".into())],
        };
        let func = super::super::rewrite_twine_function(func_with_expr(expr)).unwrap();
        match extract_expr(&func) {
            JsExpr::Call { callee, args } => {
                assert!(matches!(callee.as_ref(), JsExpr::Var(n) if n == "String"));
                assert_eq!(args.len(), 1);
            }
            other => panic!("expected Call, got {other:?}"),
        }
    }

    #[test]
    fn rewrite_delete_field() {
        let expr = JsExpr::SystemCall {
            system: "SugarCube.Engine".into(),
            method: "delete".into(),
            args: vec![JsExpr::Field {
                object: Box::new(JsExpr::Var("obj".into())),
                field: "prop".into(),
            }],
        };
        let func = super::super::rewrite_twine_function(func_with_expr(expr)).unwrap();
        assert!(matches!(extract_expr(&func), JsExpr::Delete { .. }));
    }

    #[test]
    fn rewrite_is_nullish() {
        let expr = JsExpr::SystemCall {
            system: "SugarCube.Engine".into(),
            method: "is_nullish".into(),
            args: vec![JsExpr::Var("x".into())],
        };
        let func = super::super::rewrite_twine_function(func_with_expr(expr)).unwrap();
        assert!(matches!(
            extract_expr(&func),
            JsExpr::Cmp {
                kind: CmpKind::Eq,
                ..
            }
        ));
    }

    #[test]
    fn wrong_arity_is_a_hard_error() {
        let expr = JsExpr::SystemCall {
            system: "SugarCube.Engine".into(),
            method: "typeof".into(),
            args: vec![],
        };
        let err = super::super::rewrite_twine_function(func_with_expr(expr)).unwrap_err();
        assert!(
            err.to_string().contains("unexpected argument count"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn delete_of_non_member_is_a_hard_error() {
        let expr = JsExpr::SystemCall {
            system: "SugarCube.Engine".into(),
            method: "delete".into(),
            args: vec![JsExpr::Var("x".into())],
        };
        let err = super::super::rewrite_twine_function(func_with_expr(expr)).unwrap_err();
        assert!(
            err.to_string()
                .contains("operand must be a property or index access"),
            "unexpected error: {err}"
        );
    }
}
