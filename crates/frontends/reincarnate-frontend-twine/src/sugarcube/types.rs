//! The types JavaScript determines for a result, from the types of its inputs.
//!
//! Each function returns `None` where the inputs do not settle the type. The
//! rules are those of ECMA-262; the names SugarCube adds to JavaScript's
//! built-in objects are cited where they are listed. The translator refuses
//! story JavaScript and `<<script>>`, so nothing replaces a built-in.

use reincarnate_core::ir::Type;

/// Whether every value of the type is a primitive other than a BigInt. (No IR
/// type holds a BigInt, so a type that is a variable or `Value` may be one.)
fn is_known_primitive(ty: &Type) -> bool {
    is_number(ty) || matches!(ty, Type::Bool | Type::String)
}

fn is_number(ty: &Type) -> bool {
    matches!(ty, Type::Float(_) | Type::Int(_) | Type::UInt(_))
}

/// An operand of a JavaScript operator.
pub struct Operand {
    pub ty: Type,
    /// Whether it is the constant `null`, whose IR type says nothing.
    pub is_null: bool,
}

impl Operand {
    /// Whether `ToNumeric` of the operand is a Number, or throws.
    fn is_not_bigint(&self) -> bool {
        self.is_null || is_known_primitive(&self.ty)
    }
}

/// What `ToNumeric` does to an operand.
#[derive(Debug, PartialEq, Eq)]
pub enum Numeric {
    /// Nothing: it is a Number.
    Number,
    /// It makes it a Number.
    Converted,
    /// The result may be a BigInt.
    Unknown,
}

pub fn to_numeric(operand: &Operand) -> Numeric {
    if is_number(&operand.ty) {
        Numeric::Number
    } else if operand.is_not_bigint() {
        Numeric::Converted
    } else {
        Numeric::Unknown
    }
}

/// `-`, `*`, `/`, `%` and `**` (ECMA-262 `ApplyStringOrNumericBinaryOperator`).
///
/// Both operands go through `ToNumeric`, and a Number mixed with a BigInt
/// throws, so one operand that is no BigInt makes the result a Number. With
/// neither known the result may be a BigInt: a BigInt literal is refused, but a
/// value of one is reachable through the globals a story may name (for example
/// `x.constructor.constructor("return 1n")()`).
pub fn arithmetic(lhs: &Operand, rhs: &Operand) -> Option<Type> {
    (lhs.is_not_bigint() || rhs.is_not_bigint()).then_some(Type::Float(64))
}

/// Unary `-`: `ToNumeric`, then the negation of a Number or a BigInt.
pub fn negation(operand: &Operand) -> Option<Type> {
    operand.is_not_bigint().then_some(Type::Float(64))
}

/// `+`: concatenation if either operand is a String after `ToPrimitive`,
/// otherwise numeric addition. A String operand alone settles the first; the
/// second needs both to be known.
pub fn addition(lhs: &Operand, rhs: &Operand) -> Option<Type> {
    if lhs.ty == Type::String || rhs.ty == Type::String {
        Some(Type::String)
    } else {
        (lhs.is_not_bigint() && rhs.is_not_bigint()).then_some(Type::Float(64))
    }
}

/// The type of a value that is one of two, or `None` if either is unknown.
pub fn either(a: &Operand, b: &Operand) -> Option<Type> {
    if a.ty == b.ty {
        return Some(a.ty.clone());
    }
    if a.is_null || b.is_null {
        let other = if a.is_null { &b.ty } else { &a.ty };
        return is_settled(other).then(|| match other {
            Type::Option(_) => other.clone(),
            _ => Type::Option(Box::new(other.clone())),
        });
    }
    if !is_settled(&a.ty) || !is_settled(&b.ty) {
        return None;
    }
    let mut members = Vec::new();
    for ty in [&a.ty, &b.ty] {
        match ty {
            Type::Union(types) => members.extend(types.iter().cloned()),
            _ => members.push(ty.clone()),
        }
    }
    let mut distinct: Vec<Type> = Vec::new();
    for ty in members {
        if !distinct.contains(&ty) {
            distinct.push(ty);
        }
    }
    Some(Type::Union(distinct))
}

/// Whether the type is one this module produces from known inputs.
fn is_settled(ty: &Type) -> bool {
    match ty {
        Type::Option(inner) => is_settled(inner),
        Type::Union(types) => types.iter().all(is_settled),
        _ => is_known_primitive(ty),
    }
}

/// The type of a property that is not a method.
pub fn property(receiver: &Type, name: &str) -> Option<Type> {
    (name == "length" && matches!(receiver, Type::Array(_) | Type::String))
        .then_some(Type::Float(64))
}

/// The result of calling a global the runtime resolves.
pub fn global_call(name: &str) -> Option<Type> {
    Some(match name {
        "isNaN" | "isFinite" => Type::Bool,
        // `Number(x)` converts a BigInt to a Number.
        "Number" | "parseInt" | "parseFloat" => Type::Float(64),
        "String" => Type::String,
        // SugarCube `visited`: 0, or the smallest `count` of the passages.
        "visited" => Type::Float(64),
        _ => return None,
    })
}

/// The result of calling a function property of a global the runtime resolves.
pub fn global_method_call(global: &str, name: &str) -> Option<Type> {
    Some(match (global, name) {
        // Every function property of `Math` returns a Number (ECMA-262, "The
        // Math Object"), as do the ones SugarCube adds (`clamp`, `easeInOut`).
        (
            "Math",
            "abs" | "acos" | "acosh" | "asin" | "asinh" | "atan" | "atan2" | "atanh" | "cbrt"
            | "ceil" | "clamp" | "clz32" | "cos" | "cosh" | "easeInOut" | "exp" | "expm1" | "floor"
            | "fround" | "hypot" | "imul" | "log" | "log10" | "log1p" | "log2" | "max" | "min"
            | "pow" | "random" | "round" | "sign" | "sin" | "sinh" | "sqrt" | "tan" | "tanh"
            | "trunc",
        ) => Type::Float(64),
        ("Array", "isArray") => Type::Bool,
        ("Number", "isFinite" | "isInteger" | "isNaN" | "isSafeInteger") => Type::Bool,
        ("Number", "parseFloat" | "parseInt") => Type::Float(64),
        ("Date", "now" | "parse" | "UTC") => Type::Float(64),
        ("String", "fromCharCode" | "fromCodePoint" | "raw") => Type::String,
        _ => return None,
    })
}

/// The result of calling a method of a value whose type is known.
pub fn method_call(receiver: &Type, name: &str) -> Option<Type> {
    Some(match receiver {
        Type::Array(_) => match name {
            // `includesAll` and `includesAny` are SugarCube's.
            "every" | "includes" | "includesAll" | "includesAny" | "some" => Type::Bool,
            "indexOf" | "lastIndexOf" | "push" | "unshift" => Type::Float(64),
            "join" => Type::String,
            _ => return None,
        },
        Type::String => match name {
            "endsWith" | "includes" | "startsWith" => Type::Bool,
            "charCodeAt" | "indexOf" | "lastIndexOf" | "localeCompare" => Type::Float(64),
            "charAt" | "concat" | "normalize" | "padEnd" | "padStart" | "repeat" | "replace"
            | "replaceAll" | "slice" | "substr" | "substring" | "toLowerCase" | "toString"
            | "toUpperCase" | "trim" | "trimEnd" | "trimStart" => Type::String,
            _ => return None,
        },
        ty if is_number(ty) => match name {
            "toExponential" | "toFixed" | "toPrecision" | "toString" => Type::String,
            _ => return None,
        },
        _ => return None,
    })
}
