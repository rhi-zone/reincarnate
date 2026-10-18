//! Lowering of the core builtins that are C library conversions between
//! numbers and strings: `format_g_f64` (`printf("%.*g")`), `strtod_f64`
//! (`strtod`) and `atoi_i32` (`atoi`).
//!
//! Each becomes an immediately called arrow function, because JavaScript has
//! no single expression for them and the emitter has no module-level helper
//! mechanism. The statement bodies are built here from the AST, not printed
//! from a string.

use reincarnate_core::ir::value::Constant;
use reincarnate_core::ir::{CmpKind, Type};

use crate::js_ast::{BinOp, JsExpr, JsStmt, UnaryOp};

fn var(name: &str) -> JsExpr {
    JsExpr::Var(name.to_string())
}

fn string(value: &str) -> JsExpr {
    JsExpr::Literal(Constant::String(value.to_string()))
}

fn int(value: i32) -> JsExpr {
    JsExpr::Literal(Constant::Int(value))
}

fn call(callee: JsExpr, args: Vec<JsExpr>) -> JsExpr {
    JsExpr::Call {
        callee: Box::new(callee),
        args,
    }
}

fn method(object: JsExpr, name: &str, args: Vec<JsExpr>) -> JsExpr {
    call(
        JsExpr::Field {
            object: Box::new(object),
            field: name.to_string(),
        },
        args,
    )
}

fn global_method(object: &str, name: &str, args: Vec<JsExpr>) -> JsExpr {
    method(var(object), name, args)
}

fn binary(op: BinOp, lhs: JsExpr, rhs: JsExpr) -> JsExpr {
    JsExpr::Binary {
        op,
        lhs: Box::new(lhs),
        rhs: Box::new(rhs),
    }
}

fn cmp(kind: CmpKind, lhs: JsExpr, rhs: JsExpr) -> JsExpr {
    JsExpr::Cmp {
        kind,
        lhs: Box::new(lhs),
        rhs: Box::new(rhs),
    }
}

fn ternary(cond: JsExpr, then_val: JsExpr, else_val: JsExpr) -> JsExpr {
    JsExpr::Ternary {
        cond: Box::new(cond),
        then_val: Box::new(then_val),
        else_val: Box::new(else_val),
    }
}

fn constant(name: &str, init: JsExpr) -> JsStmt {
    JsStmt::VarDecl {
        name: name.to_string(),
        ty: None,
        init: Some(init),
        mutable: false,
    }
}

fn mutable(name: &str, init: JsExpr) -> JsStmt {
    JsStmt::VarDecl {
        name: name.to_string(),
        ty: None,
        init: Some(init),
        mutable: true,
    }
}

fn assign(name: &str, value: JsExpr) -> JsStmt {
    JsStmt::Assign {
        target: var(name),
        value,
    }
}

fn ret(value: JsExpr) -> JsStmt {
    JsStmt::Return(Some(value))
}

fn if_then(cond: JsExpr, then_body: Vec<JsStmt>) -> JsStmt {
    JsStmt::If {
        cond,
        then_body,
        else_body: Vec::new(),
    }
}

/// `arrow(args)` where `arrow` is `(params) => { body }`.
fn immediately_called(
    params: Vec<(&str, Type)>,
    return_ty: Type,
    body: Vec<JsStmt>,
    args: Vec<JsExpr>,
) -> JsExpr {
    call(
        JsExpr::ArrowFunction {
            params: params
                .into_iter()
                .map(|(name, ty)| (name.to_string(), ty))
                .collect(),
            return_ty,
            body,
            has_rest_param: false,
            cast_as: None,
            infer_param_types: false,
        },
        args,
    )
}

/// The characters C's `isspace` accepts in the "C" locale.
const C_SPACE: &str = r"[ \t\n\v\f\r]";

/// `s.replace(/\.?0+$/, "")` guarded by `s.includes(".")`: the trailing zeros
/// of a decimal fraction and then the point, if nothing is left after it.
fn strip_fraction_zeros(name: &str) -> JsStmt {
    if_then(
        method(var(name), "includes", vec![string(".")]),
        vec![assign(
            name,
            method(
                var(name),
                "replace",
                vec![JsExpr::Regex(r"/\.?0+$/".to_string()), string("")],
            ),
        )],
    )
}

/// `printf("%.*g", precision, x)` for a finite `x`, with the exponent written
/// with at least `min_exp_digits` digits.
pub(crate) fn format_g(x: JsExpr, precision: JsExpr, min_exp_digits: JsExpr) -> JsExpr {
    let exponent_form = vec![
        mutable("m", method(var("e"), "slice", vec![int(0), var("i")])),
        strip_fraction_zeros("m"),
        ret(binary(
            BinOp::Add,
            binary(
                BinOp::Add,
                binary(BinOp::Add, var("m"), string("e")),
                ternary(cmp(CmpKind::Lt, var("X"), int(0)), string("-"), string("+")),
            ),
            method(
                call(
                    var("String"),
                    vec![global_method("Math", "abs", vec![var("X")])],
                ),
                "padStart",
                vec![var("w"), string("0")],
            ),
        )),
    ];
    let body = vec![
        if_then(
            global_method(
                "Object",
                "is",
                vec![
                    var("x"),
                    JsExpr::Unary {
                        op: UnaryOp::Neg,
                        expr: Box::new(int(0)),
                    },
                ],
            ),
            vec![ret(string("-0"))],
        ),
        constant(
            "e",
            method(
                var("x"),
                "toExponential",
                vec![binary(BinOp::Sub, var("p"), int(1))],
            ),
        ),
        constant("i", method(var("e"), "indexOf", vec![string("e")])),
        constant(
            "X",
            call(
                var("Number"),
                vec![method(
                    var("e"),
                    "slice",
                    vec![binary(BinOp::Add, var("i"), int(1))],
                )],
            ),
        ),
        JsStmt::If {
            cond: JsExpr::LogicalOr {
                lhs: Box::new(cmp(CmpKind::Lt, var("X"), int(-4))),
                rhs: Box::new(cmp(CmpKind::Ge, var("X"), var("p"))),
            },
            then_body: exponent_form,
            else_body: Vec::new(),
        },
        mutable(
            "f",
            method(
                var("x"),
                "toFixed",
                vec![binary(
                    BinOp::Sub,
                    binary(BinOp::Sub, var("p"), int(1)),
                    var("X"),
                )],
            ),
        ),
        strip_fraction_zeros("f"),
        ret(var("f")),
    ];
    immediately_called(
        vec![
            ("x", Type::Float(64)),
            ("p", Type::Int(32)),
            ("w", Type::Int(32)),
        ],
        Type::String,
        body,
        vec![x, precision, min_exp_digits],
    )
}

/// `strtod(s)`: the longest prefix of `s` after C white space that is a
/// decimal floating-point number (digits with an optional point and an
/// optional exponent), or, when `hex` is true and it comes first, a
/// hexadecimal integer `0x...`; 0 when there is none.
pub(crate) fn strtod(s: JsExpr, hex: JsExpr) -> JsExpr {
    let hex_regex = format!("/^{C_SPACE}*([+-]?)0[xX]([0-9a-fA-F]+)/");
    let decimal_regex =
        format!(r"/^{C_SPACE}*[+-]?(?:[0-9]+\.?[0-9]*|\.[0-9]+)(?:[eE][+-]?[0-9]+)?/");
    let index = |name: &str, i: i32| JsExpr::Index {
        collection: Box::new(var(name)),
        index: Box::new(int(i)),
    };
    let hex_branch = vec![
        constant(
            "h",
            method(JsExpr::Regex(hex_regex), "exec", vec![var("s")]),
        ),
        if_then(
            cmp(CmpKind::Ne, var("h"), JsExpr::Literal(Constant::Null)),
            vec![
                constant(
                    "v",
                    call(
                        var("Number"),
                        vec![binary(BinOp::Add, string("0x"), index("h", 2))],
                    ),
                ),
                ret(ternary(
                    JsExpr::StrictEq {
                        lhs: Box::new(index("h", 1)),
                        rhs: Box::new(string("-")),
                    },
                    JsExpr::Unary {
                        op: UnaryOp::Neg,
                        expr: Box::new(var("v")),
                    },
                    var("v"),
                )),
            ],
        ),
    ];
    let body = vec![
        if_then(var("hex"), hex_branch),
        constant(
            "m",
            method(JsExpr::Regex(decimal_regex), "exec", vec![var("s")]),
        ),
        ret(ternary(
            cmp(CmpKind::Eq, var("m"), JsExpr::Literal(Constant::Null)),
            JsExpr::Literal(Constant::Float(0.0)),
            call(var("Number"), vec![index("m", 0)]),
        )),
    ];
    immediately_called(
        vec![("s", Type::String), ("hex", Type::Bool)],
        Type::Float(64),
        body,
        vec![s, hex],
    )
}

/// `atoi(s)`: optional C white space, an optional sign and decimal digits, or
/// 0 when there are none, clamped to the 32-bit signed range.
pub(crate) fn atoi(s: JsExpr) -> JsExpr {
    let regex = format!("/^{C_SPACE}*[+-]?[0-9]+/");
    let body = vec![
        constant("m", method(JsExpr::Regex(regex), "exec", vec![var("s")])),
        if_then(
            cmp(CmpKind::Eq, var("m"), JsExpr::Literal(Constant::Null)),
            vec![ret(int(0))],
        ),
        ret(binary(
            BinOp::BitOr,
            global_method(
                "Math",
                "max",
                vec![
                    int(i32::MIN),
                    global_method(
                        "Math",
                        "min",
                        vec![
                            int(i32::MAX),
                            call(
                                var("Number"),
                                vec![JsExpr::Index {
                                    collection: Box::new(var("m")),
                                    index: Box::new(int(0)),
                                }],
                            ),
                        ],
                    ),
                ],
            ),
            int(0),
        )),
    ];
    immediately_called(vec![("s", Type::String)], Type::Int(32), body, vec![s])
}
