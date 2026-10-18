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

fn strict_eq(lhs: JsExpr, rhs: JsExpr) -> JsExpr {
    JsExpr::StrictEq {
        lhs: Box::new(lhs),
        rhs: Box::new(rhs),
    }
}

fn index(object: JsExpr, i: i32) -> JsExpr {
    JsExpr::Index {
        collection: Box::new(object),
        index: Box::new(int(i)),
    }
}

fn if_else(cond: JsExpr, then_body: Vec<JsStmt>, else_body: Vec<JsStmt>) -> JsStmt {
    JsStmt::If {
        cond,
        then_body,
        else_body,
    }
}

fn add(lhs: JsExpr, rhs: JsExpr) -> JsExpr {
    binary(BinOp::Add, lhs, rhs)
}

fn neg(expr: JsExpr) -> JsExpr {
    JsExpr::Unary {
        op: UnaryOp::Neg,
        expr: Box::new(expr),
    }
}

/// `d = (BigInt(d.slice(0, p)) + BigInt(1)).toString()`, a carry into one more
/// digit moving the decimal exponent: the digits `d` (`p` of them) and the
/// exponent `X` after adding one unit in the last place.
fn increment_digits() -> Vec<JsStmt> {
    vec![
        constant(
            "n",
            method(
                add(
                    call(
                        var("BigInt"),
                        vec![method(var("d"), "slice", vec![int(0), var("p")])],
                    ),
                    call(var("BigInt"), vec![int(1)]),
                ),
                "toString",
                vec![],
            ),
        ),
        if_else(
            cmp(
                CmpKind::Gt,
                JsExpr::Field {
                    object: Box::new(var("n")),
                    field: "length".to_string(),
                },
                var("p"),
            ),
            vec![
                assign("d", method(var("n"), "slice", vec![int(0), var("p")])),
                assign("X", add(var("X"), int(1))),
            ],
            vec![assign("d", var("n"))],
        ),
    ]
}

/// `printf("%.*g", precision, x)` for a finite `x`, with the exponent written
/// with at least `min_exp_digits` digits, rounded as `rounding` says (see the
/// `format_g_f64` core builtin).
///
/// The decimal digits and exponent are found first (`toExponential` of the
/// exact value, with the one exact tie it rounds away from zero corrected for
/// ties to even; or the 17-digit expansion rounded half up), then laid out as
/// `%g` does.
pub(crate) fn format_g(
    x: JsExpr,
    precision: JsExpr,
    min_exp_digits: JsExpr,
    rounding: JsExpr,
) -> JsExpr {
    let exact_tie = vec![
        constant("t", method(var("a"), "toExponential", vec![int(100)])),
        constant("j", method(var("t"), "indexOf", vec![string("e")])),
        constant(
            "td",
            method(
                method(var("t"), "slice", vec![int(0), var("j")]),
                "replace",
                vec![string("."), string("")],
            ),
        ),
        if_then(
            JsExpr::LogicalAnd {
                lhs: Box::new(strict_eq(
                    method(var("td"), "charAt", vec![var("p")]),
                    string("5"),
                )),
                rhs: Box::new(method(
                    JsExpr::Regex("/^0*$/".to_string()),
                    "test",
                    vec![method(var("td"), "slice", vec![add(var("p"), int(1))])],
                )),
            },
            {
                let mut tie = vec![
                    assign("d", method(var("td"), "slice", vec![int(0), var("p")])),
                    assign(
                        "X",
                        call(
                            var("Number"),
                            vec![method(var("t"), "slice", vec![add(var("j"), int(1))])],
                        ),
                    ),
                ];
                tie.push(if_then(
                    strict_eq(
                        binary(
                            BinOp::Rem,
                            binary(
                                BinOp::Sub,
                                method(
                                    var("d"),
                                    "charCodeAt",
                                    vec![binary(BinOp::Sub, var("p"), int(1))],
                                ),
                                int(48),
                            ),
                            int(2),
                        ),
                        int(1),
                    ),
                    increment_digits(),
                ));
                tie
            },
        ),
    ];
    let half_up = vec![if_else(
        cmp(
            CmpKind::Ge,
            method(var("d"), "charCodeAt", vec![var("p")]),
            int(53),
        ),
        increment_digits(),
        vec![assign(
            "d",
            method(var("d"), "slice", vec![int(0), var("p")]),
        )],
    )];
    let layout = vec![
        mutable("out", string("")),
        if_else(
            JsExpr::LogicalOr {
                lhs: Box::new(cmp(CmpKind::Lt, var("X"), int(-4))),
                rhs: Box::new(cmp(CmpKind::Ge, var("X"), var("p"))),
            },
            vec![
                assign(
                    "out",
                    add(
                        add(method(var("d"), "slice", vec![int(0), int(1)]), string(".")),
                        method(var("d"), "slice", vec![int(1)]),
                    ),
                ),
                assign(
                    "out",
                    method(
                        var("out"),
                        "replace",
                        vec![JsExpr::Regex(r"/\.?0*$/".to_string()), string("")],
                    ),
                ),
                assign(
                    "out",
                    add(
                        add(
                            add(var("out"), string("e")),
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
                    ),
                ),
            ],
            vec![if_else(
                cmp(CmpKind::Ge, var("X"), int(0)),
                vec![
                    assign(
                        "out",
                        add(
                            add(
                                method(var("d"), "slice", vec![int(0), add(var("X"), int(1))]),
                                string("."),
                            ),
                            method(var("d"), "slice", vec![add(var("X"), int(1))]),
                        ),
                    ),
                    assign(
                        "out",
                        method(
                            var("out"),
                            "replace",
                            vec![JsExpr::Regex(r"/\.?0*$/".to_string()), string("")],
                        ),
                    ),
                ],
                vec![
                    assign(
                        "out",
                        add(
                            add(
                                string("0."),
                                method(
                                    string("0"),
                                    "repeat",
                                    vec![binary(BinOp::Sub, neg(var("X")), int(1))],
                                ),
                            ),
                            var("d"),
                        ),
                    ),
                    assign(
                        "out",
                        method(
                            var("out"),
                            "replace",
                            vec![JsExpr::Regex(r"/\.?0*$/".to_string()), string("")],
                        ),
                    ),
                ],
            )],
        ),
        ret(add(
            ternary(var("neg"), string("-"), string("")),
            var("out"),
        )),
    ];
    let mut body = vec![
        if_then(
            global_method("Object", "is", vec![var("x"), neg(int(0))]),
            vec![ret(string("-0"))],
        ),
        constant("neg", cmp(CmpKind::Lt, var("x"), int(0))),
        constant("a", ternary(var("neg"), neg(var("x")), var("x"))),
        constant(
            "e",
            method(
                var("a"),
                "toExponential",
                vec![ternary(
                    strict_eq(var("m"), int(1)),
                    int(16),
                    binary(BinOp::Sub, var("p"), int(1)),
                )],
            ),
        ),
        constant("i", method(var("e"), "indexOf", vec![string("e")])),
        mutable(
            "d",
            method(
                method(var("e"), "slice", vec![int(0), var("i")]),
                "replace",
                vec![string("."), string("")],
            ),
        ),
        mutable(
            "X",
            call(
                var("Number"),
                vec![method(var("e"), "slice", vec![add(var("i"), int(1))])],
            ),
        ),
    ];
    body.push(if_else(strict_eq(var("m"), int(1)), half_up, exact_tie));
    body.extend(layout);
    immediately_called(
        vec![
            ("x", Type::Float(64)),
            ("p", Type::Int(32)),
            ("w", Type::Int(32)),
            ("m", Type::Int(32)),
        ],
        Type::String,
        body,
        vec![x, precision, min_exp_digits, rounding],
    )
}

/// `strtod(s)` (see the `strtod_f64` core builtin): the C99 grammar when `msvc`
/// is false, the Windows C runtime's when it is true.
pub(crate) fn strtod(s: JsExpr, msvc: JsExpr) -> JsExpr {
    let decimal = |exponent: &str| {
        format!(r"/^{C_SPACE}*[+-]?(?:[0-9]+\.?[0-9]*|\.[0-9]+)(?:[{exponent}][+-]?[0-9]+)?/")
    };
    let msvc_branch = vec![
        constant(
            "m",
            method(JsExpr::Regex(decimal("eEdD")), "exec", vec![var("s")]),
        ),
        ret(ternary(
            cmp(CmpKind::Eq, var("m"), JsExpr::Literal(Constant::Null)),
            JsExpr::Literal(Constant::Float(0.0)),
            call(
                var("Number"),
                vec![method(
                    index(var("m"), 0),
                    "replace",
                    vec![JsExpr::Regex("/[dD]/".to_string()), string("e")],
                )],
            ),
        )),
    ];
    let hex_regex = format!(
        "/^{C_SPACE}*([+-]?)0[xX](?:([0-9a-fA-F]+)(?:\\.([0-9a-fA-F]*))?|\\.([0-9a-fA-F]+))(?:[pP]([+-]?[0-9]+))?/"
    );
    let or_empty = |e: JsExpr| JsExpr::LogicalOr {
        lhs: Box::new(e),
        rhs: Box::new(string("")),
    };
    let hex_branch = vec![
        constant(
            "fraction",
            or_empty(JsExpr::LogicalOr {
                lhs: Box::new(index(var("h"), 3)),
                rhs: Box::new(index(var("h"), 4)),
            }),
        ),
        constant(
            "mantissa",
            call(
                var("BigInt"),
                vec![add(
                    add(string("0x"), or_empty(index(var("h"), 2))),
                    var("fraction"),
                )],
            ),
        ),
        constant(
            "scale",
            binary(
                BinOp::Sub,
                call(
                    var("Number"),
                    vec![JsExpr::LogicalOr {
                        lhs: Box::new(index(var("h"), 5)),
                        rhs: Box::new(string("0")),
                    }],
                ),
                binary(
                    BinOp::Mul,
                    int(4),
                    JsExpr::Field {
                        object: Box::new(var("fraction")),
                        field: "length".to_string(),
                    },
                ),
            ),
        ),
        constant(
            "v",
            binary(
                BinOp::Mul,
                call(var("Number"), vec![var("mantissa")]),
                global_method("Math", "pow", vec![int(2), var("scale")]),
            ),
        ),
        ret(ternary(
            strict_eq(index(var("h"), 1), string("-")),
            neg(var("v")),
            var("v"),
        )),
    ];
    let special_regex =
        format!("/^{C_SPACE}*([+-]?)(?:(inf(?:inity)?)|(nan(?:\\([0-9A-Za-z_]*\\))?))/i");
    let special_branch = vec![
        if_then(
            index(var("f"), 2),
            vec![ret(ternary(
                strict_eq(index(var("f"), 1), string("-")),
                neg(var("Infinity")),
                var("Infinity"),
            ))],
        ),
        ret(var("NaN")),
    ];
    let body = vec![
        if_then(var("msvc"), msvc_branch),
        constant(
            "h",
            method(JsExpr::Regex(hex_regex), "exec", vec![var("s")]),
        ),
        if_then(
            cmp(CmpKind::Ne, var("h"), JsExpr::Literal(Constant::Null)),
            hex_branch,
        ),
        constant(
            "f",
            method(JsExpr::Regex(special_regex), "exec", vec![var("s")]),
        ),
        if_then(
            cmp(CmpKind::Ne, var("f"), JsExpr::Literal(Constant::Null)),
            special_branch,
        ),
        constant(
            "m",
            method(JsExpr::Regex(decimal("eE")), "exec", vec![var("s")]),
        ),
        ret(ternary(
            cmp(CmpKind::Eq, var("m"), JsExpr::Literal(Constant::Null)),
            JsExpr::Literal(Constant::Float(0.0)),
            call(var("Number"), vec![index(var("m"), 0)]),
        )),
    ];
    immediately_called(
        vec![("s", Type::String), ("msvc", Type::Bool)],
        Type::Float(64),
        body,
        vec![s, msvc],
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
