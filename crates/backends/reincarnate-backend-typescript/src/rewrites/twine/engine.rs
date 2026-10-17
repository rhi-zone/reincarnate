//! Harlowe.Engine JsExpr → JsExpr rewrites.
//!
//! Eliminates megamorphic dispatch in `math()` by resolving the dispatch string
//! at compile time:
//!
//! - `math("round", x)` → `Math.round(x)` (JS built-in)
//! - `not(x)` → `!x` (JS operator)

use crate::js_ast::JsExpr;
use crate::rewrites::take_arg;
use reincarnate_core::error::CoreError;
use reincarnate_core::ir::value::Constant;

/// Try to rewrite a `Harlowe.Engine.*` SystemCall.
pub(super) fn try_rewrite(
    method: &str,
    args: &mut Vec<JsExpr>,
) -> Result<Option<JsExpr>, CoreError> {
    match method {
        "not" => try_rewrite_not(args).map(Some),
        "math" => try_rewrite_math(args),
        _ => Ok(None),
    }
}

/// `not(x)` → `!x`
fn try_rewrite_not(args: &mut Vec<JsExpr>) -> Result<JsExpr, CoreError> {
    if args.len() != 1 {
        return Err(CoreError::Project(format!(
            "Harlowe.Engine.not: expected exactly 1 argument, got {}",
            args.len()
        )));
    }
    Ok(JsExpr::Not(Box::new(take_arg(args, "Harlowe.Engine.not")?)))
}

/// Extract the first argument as a string literal, returning the string
/// and the remaining args.
fn extract_dispatch_name(args: &mut Vec<JsExpr>) -> Option<String> {
    if args.is_empty() {
        return None;
    }
    match &args[0] {
        JsExpr::Literal(Constant::String(s)) => {
            let name = s.clone();
            args.remove(0);
            Some(name)
        }
        _ => None,
    }
}

/// Build `Math.{method}(args...)`.
fn math_call(method: &str, args: Vec<JsExpr>) -> JsExpr {
    JsExpr::Call {
        callee: Box::new(JsExpr::Field {
            object: Box::new(JsExpr::Var("Math".into())),
            field: method.into(),
        }),
        args,
    }
}

/// `math("round", x)` → `Math.round(x)`, etc.
fn try_rewrite_math(args: &mut Vec<JsExpr>) -> Result<Option<JsExpr>, CoreError> {
    let Some(name) = extract_dispatch_name(args) else {
        return Ok(None);
    };
    let remaining = std::mem::take(args);

    match name.as_str() {
        // Single-arg Math methods
        "round" | "floor" | "ceil" | "abs" | "sqrt" | "sin" | "cos" | "tan" | "log" | "log10"
        | "log2" | "exp" | "sign" | "trunc" => Ok(Some(math_call(&name, remaining))),
        // Two-arg: Math.pow(a, b)
        "pow" => Ok(Some(math_call("pow", remaining))),
        // Variadic: Math.min(...) / Math.max(...)
        "min" | "max" => Ok(Some(math_call(&name, remaining))),
        // clamp(x, lo, hi) → Math.min(Math.max(x, lo), hi)
        "clamp" if remaining.len() == 3 => {
            let mut it = remaining.into_iter();
            let (Some(x), Some(lo), Some(hi)) = (it.next(), it.next(), it.next()) else {
                return Err(CoreError::Project(
                    "Harlowe.Engine.math clamp: three arguments vanished".into(),
                ));
            };
            let inner = math_call("max", vec![x, lo]);
            Ok(Some(math_call("min", vec![inner, hi])))
        }
        // lerp → leave as SystemCall (can't inline without duplicating `a`).
        // clamp with a wrong argument count is left to the runtime `math()`.
        // Re-insert the name as first arg and return None so the
        // SystemCall is preserved as-is.
        "lerp" | "clamp" => {
            let mut restored = vec![JsExpr::Literal(Constant::String(name))];
            restored.extend(remaining);
            *args = restored;
            Ok(None)
        }
        other => Err(CoreError::Project(format!(
            "Harlowe.Engine.math: unhandled math function `{other}`"
        ))),
    }
}

#[cfg(test)]
mod tests {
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

    fn engine_call(method: &str, args: Vec<JsExpr>) -> JsExpr {
        JsExpr::SystemCall {
            system: "Harlowe.Engine".into(),
            method: method.into(),
            args,
        }
    }

    fn str_lit(s: &str) -> JsExpr {
        JsExpr::Literal(Constant::String(s.into()))
    }

    fn var(name: &str) -> JsExpr {
        JsExpr::Var(name.into())
    }

    // --- Phase 1: not + math ---

    #[test]
    fn rewrite_not() {
        let expr = engine_call("not", vec![var("x")]);
        let func = super::super::rewrite_twine_function(func_with_expr(expr)).unwrap();
        match extract_expr(&func) {
            JsExpr::Not(inner) => {
                assert!(matches!(inner.as_ref(), JsExpr::Var(n) if n == "x"));
            }
            other => panic!("expected Not, got {other:?}"),
        }
    }

    #[test]
    fn rewrite_math_round() {
        let expr = engine_call("math", vec![str_lit("round"), var("x")]);
        let func = super::super::rewrite_twine_function(func_with_expr(expr)).unwrap();
        match extract_expr(&func) {
            JsExpr::Call { callee, args } => {
                match callee.as_ref() {
                    JsExpr::Field { object, field } => {
                        assert!(matches!(object.as_ref(), JsExpr::Var(n) if n == "Math"));
                        assert_eq!(field, "round");
                    }
                    other => panic!("expected Field, got {other:?}"),
                }
                assert_eq!(args.len(), 1);
                assert!(matches!(&args[0], JsExpr::Var(n) if n == "x"));
            }
            other => panic!("expected Call, got {other:?}"),
        }
    }

    #[test]
    fn rewrite_math_min() {
        let expr = engine_call("math", vec![str_lit("min"), var("a"), var("b")]);
        let func = super::super::rewrite_twine_function(func_with_expr(expr)).unwrap();
        match extract_expr(&func) {
            JsExpr::Call { callee, args } => {
                match callee.as_ref() {
                    JsExpr::Field { object, field } => {
                        assert!(matches!(object.as_ref(), JsExpr::Var(n) if n == "Math"));
                        assert_eq!(field, "min");
                    }
                    other => panic!("expected Field, got {other:?}"),
                }
                assert_eq!(args.len(), 2);
            }
            other => panic!("expected Call, got {other:?}"),
        }
    }

    #[test]
    fn rewrite_math_clamp() {
        let expr = engine_call(
            "math",
            vec![str_lit("clamp"), var("x"), var("lo"), var("hi")],
        );
        let func = super::super::rewrite_twine_function(func_with_expr(expr)).unwrap();
        // clamp(x, lo, hi) → Math.min(Math.max(x, lo), hi)
        match extract_expr(&func) {
            JsExpr::Call { callee, args } => {
                // Outer: Math.min(inner, hi)
                match callee.as_ref() {
                    JsExpr::Field { field, .. } => assert_eq!(field, "min"),
                    other => panic!("expected Field(min), got {other:?}"),
                }
                assert_eq!(args.len(), 2);
                // Inner: Math.max(x, lo)
                match &args[0] {
                    JsExpr::Call { callee, args } => {
                        match callee.as_ref() {
                            JsExpr::Field { field, .. } => assert_eq!(field, "max"),
                            other => panic!("expected Field(max), got {other:?}"),
                        }
                        assert_eq!(args.len(), 2);
                    }
                    other => panic!("expected inner Call, got {other:?}"),
                }
            }
            other => panic!("expected Call, got {other:?}"),
        }
    }

    #[test]
    fn rewrite_math_lerp_passthrough() {
        let expr = engine_call("math", vec![str_lit("lerp"), var("a"), var("b"), var("t")]);
        let func = super::super::rewrite_twine_function(func_with_expr(expr)).unwrap();
        // lerp should NOT be rewritten — stays as SystemCall
        match extract_expr(&func) {
            JsExpr::SystemCall { system, method, .. } => {
                assert_eq!(system, "Harlowe.Engine");
                assert_eq!(method, "math");
            }
            other => panic!("expected SystemCall passthrough, got {other:?}"),
        }
    }

    #[test]
    fn unknown_math_is_a_hard_error() {
        let expr = engine_call("math", vec![str_lit("??"), var("x")]);
        let err = super::super::rewrite_twine_function(func_with_expr(expr)).unwrap_err();
        assert!(
            err.to_string().contains("unhandled math function"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn rewrite_math_trunc() {
        let expr = engine_call("math", vec![str_lit("trunc"), var("x")]);
        let func = super::super::rewrite_twine_function(func_with_expr(expr)).unwrap();
        match extract_expr(&func) {
            JsExpr::Call { callee, args } => {
                match callee.as_ref() {
                    JsExpr::Field { object, field } => {
                        assert!(matches!(object.as_ref(), JsExpr::Var(n) if n == "Math"));
                        assert_eq!(field, "trunc");
                    }
                    other => panic!("expected Field, got {other:?}"),
                }
                assert_eq!(args.len(), 1);
            }
            other => panic!("expected Call, got {other:?}"),
        }
    }
}
