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
