//! The type relations the checker decides with: which types are usable in the
//! IR, when a value of one type may stand where another is expected, and which
//! conversions are defined.

use std::fmt;

use crate::entity::EntityRef;
use crate::ir::func::CaptureMode;
use crate::ir::module::TypeDecl;
use crate::ir::ty::FunctionSig;
use crate::ir::{Constant, Module, Type, TypeId};

use super::Rule;

/// Why a type cannot appear in checked IR.
pub(super) struct TypeDefect {
    pub rule: Rule,
    pub reason: String,
}

fn defect(rule: Rule, reason: impl Into<String>) -> Option<TypeDefect> {
    Some(TypeDefect {
        rule,
        reason: reason.into(),
    })
}

/// The first reason `ty` cannot be the type of a value, field, global or
/// parameter, or `None` if it can.
pub(super) fn value_type_defect(module: &Module, ty: &Type) -> Option<TypeDefect> {
    match ty {
        Type::Void => defect(
            Rule::OperandType,
            "`void` is the absence of a value, not the type of one",
        ),
        _ => type_defect(module, ty),
    }
}

/// As [`value_type_defect`], but `Void` itself is allowed: the type of a call
/// result, a return or a coroutine's yield and return.
pub(super) fn type_defect(module: &Module, ty: &Type) -> Option<TypeDefect> {
    let value = |t: &Type| value_type_defect(module, t);
    match ty {
        Type::Value => defect(Rule::DynamicValue, "it contains the dynamic type `Value`"),
        Type::InferVar(_) => defect(
            Rule::UnresolvedType,
            "it contains an unresolved type variable",
        ),
        Type::Void | Type::Bool | Type::String => None,
        // The widths that have constants (`Constant`) and conversions.
        Type::Int(8 | 16 | 32 | 64) | Type::UInt(8 | 16 | 32 | 64) | Type::Float(32 | 64) => None,
        Type::Int(_) | Type::UInt(_) | Type::Float(_) => defect(
            Rule::Unestablished,
            "nothing defines a number of this width",
        ),
        Type::Array(elem) => value(elem),
        Type::Map(k, v) => value(k).or_else(|| value(v)),
        Type::Option(inner) => value(inner),
        Type::Tuple(elems) => elems.iter().find_map(value),
        Type::Instance(id, args) => named_type_defect(module, *id)
            .or_else(|| args.iter().find_map(value))
            .or_else(|| {
                if args.is_empty() {
                    None
                } else {
                    defect(
                        Rule::Unestablished,
                        "no type declaration says how many type arguments it takes, so these cannot be checked",
                    )
                }
            }),
        Type::ClassRef(id) => named_type_defect(module, *id),
        Type::Function(sig) => sig
            .params
            .iter()
            .find_map(value)
            .or_else(|| type_defect(module, &sig.return_ty)),
        Type::Coroutine {
            yield_ty,
            return_ty,
        } => type_defect(module, yield_ty).or_else(|| type_defect(module, return_ty)),
        Type::Union(members) => {
            if members.is_empty() {
                return defect(Rule::Malformed, "a union of no types has no values");
            }
            members.iter().find_map(value)
        }
    }
}

fn named_type_defect(module: &Module, id: TypeId) -> Option<TypeDefect> {
    if module.types.get(id).is_some() {
        None
    } else {
        defect(
            Rule::Malformed,
            format!("type id {} is not declared in the module", id.index()),
        )
    }
}

/// `id` and its ancestors, nearest first. Each type appears once even if the
/// declared parents form a cycle.
pub(super) fn ancestry(module: &Module, id: TypeId) -> Vec<TypeId> {
    let mut chain = Vec::new();
    let mut next = Some(id);
    while let Some(id) = next {
        if chain.contains(&id) {
            break;
        }
        chain.push(id);
        next = match module.types.get(id) {
            Some(TypeDecl::Object { parent, .. }) => *parent,
            Some(TypeDecl::Enum { .. }) | None => None,
        };
    }
    chain
}

/// Whether null is a value of `ty`.
fn admits_null(ty: &Type) -> bool {
    match ty {
        Type::Option(_) => true,
        Type::Union(members) => members.iter().any(admits_null),
        _ => false,
    }
}

/// Whether every value of type `actual` may stand where `expected` is wanted,
/// with no conversion.
///
/// This is the subsumption of `docs/design/type-inference.md` section 3 without
/// its `T <= Value` case, since `Value` is refused everywhere. `Array` and `Map`
/// are invariant, functions are contravariant in parameters and covariant in the
/// result. A union is accepted only if every member is.
pub(super) fn accepts(module: &Module, expected: &Type, actual: &Type) -> bool {
    if expected == actual {
        return true;
    }
    match (expected, actual) {
        (_, Type::Union(members)) => members.iter().all(|m| accepts(module, expected, m)),
        (_, Type::Option(inner)) => admits_null(expected) && accepts(module, expected, inner),
        (Type::Option(inner), _) => accepts(module, inner, actual),
        (Type::Union(members), _) => members.iter().any(|m| accepts(module, m, actual)),
        (Type::Instance(want, want_args), Type::Instance(have, have_args)) => {
            want_args.is_empty() && have_args.is_empty() && ancestry(module, *have).contains(want)
        }
        (Type::Array(a), Type::Array(b)) => same_type(module, a, b),
        (Type::Map(ak, av), Type::Map(bk, bv)) => {
            same_type(module, ak, bk) && same_type(module, av, bv)
        }
        (Type::Tuple(a), Type::Tuple(b)) => {
            a.len() == b.len() && a.iter().zip(b).all(|(a, b)| same_type(module, a, b))
        }
        (Type::Function(want), Type::Function(have)) => function_accepts(module, want, have),
        _ => false,
    }
}

/// Whether a function of signature `have` can be called wherever `want` can.
fn function_accepts(module: &Module, want: &FunctionSig, have: &FunctionSig) -> bool {
    let optional = |sig: &FunctionSig, i: usize| matches!(sig.defaults.get(i), Some(Some(_)));
    want.params.len() == have.params.len()
        && want.has_rest_param == have.has_rest_param
        && want
            .params
            .iter()
            .zip(&have.params)
            .all(|(w, h)| accepts(module, h, w))
        && (0..want.params.len()).all(|i| !optional(want, i) || optional(have, i))
        && accepts(module, &want.return_ty, &have.return_ty)
}

/// Whether two types have the same values: equal up to the order and nesting
/// of union members.
pub(super) fn same_type(module: &Module, a: &Type, b: &Type) -> bool {
    a == b || (accepts(module, a, b) && accepts(module, b, a))
}

/// The type of a value that is one of `a` or `b`: the wider of the two if one
/// accepts the other, otherwise their union.
pub(super) fn join(module: &Module, a: &Type, b: &Type) -> Type {
    if accepts(module, a, b) {
        return a.clone();
    }
    if accepts(module, b, a) {
        return b.clone();
    }
    let mut members: Vec<Type> = Vec::new();
    for ty in [a, b] {
        match ty {
            Type::Union(inner) => members.extend(inner.iter().cloned()),
            other => members.push(other.clone()),
        }
    }
    Type::Union(members)
}

/// Whether `c` may be given for a location of type `ty` (a default value, an
/// initializer).
pub(super) fn constant_accepted(ty: &Type, c: &Constant) -> bool {
    match ty {
        Type::Option(inner) => matches!(c, Constant::Null) || constant_accepted(inner, c),
        Type::Union(members) => members.iter().any(|m| constant_accepted(m, c)),
        _ => c.has_type(ty),
    }
}

/// A scalar: a type whose values `cmp_*` and `Switch` compare by value.
pub(super) fn is_scalar(ty: &Type) -> bool {
    matches!(
        ty,
        Type::Bool | Type::Int(_) | Type::UInt(_) | Type::Float(_) | Type::String
    )
}

/// The types a value of type `ty` may have at run time, `None` standing for
/// null.
pub(super) fn alternatives(ty: &Type) -> Vec<Option<&Type>> {
    match ty {
        Type::Union(members) => members.iter().flat_map(alternatives).collect(),
        Type::Option(inner) => {
            let mut all = alternatives(inner);
            all.push(None);
            all
        }
        other => vec![Some(other)],
    }
}

/// Whether `Coerce` from the scalar `from` to the scalar `to` has a defined
/// result.
///
/// A pair is listed only if constant folding (`transforms/const_fold.rs`,
/// `fold_cast`) and the emission of the conversion
/// (`print_int_coerce` in the TypeScript backend) give the same value for every
/// operand, or, where folding leaves the pair alone, if the emission is
/// documented and does not depend on the target language. The pairs left out:
///
/// - to `UInt(32)` from a signed integer or a float: folding `-1` gives
///   2^64 - 1 (from an integer) or 0 (from a float), emission gives 2^32 - 1;
/// - from `UInt(64)` to any other integer type: folding takes the low bits,
///   emission holds the operand as a double;
/// - a narrowing to 8 or 16 bits: folding wraps, emission does nothing;
/// - to `Int(64)` from a float: documented as undefined;
/// - to or from `Float(32)`: folding does not round to 32 bits;
/// - from a string, and from a float or `Bool` to a string: only the target
///   language's own conversion says what the result is.
fn scalar_coercion_defined(from: &Type, to: &Type) -> bool {
    use Type::{Bool, Float, Int, String, UInt};
    match (from, to) {
        (Int(64), Int(32) | UInt(32) | Float(64) | Bool | String) => true,
        (Int(8 | 16 | 32) | UInt(8 | 16 | 32) | Bool, Int(64) | Float(64)) => true,
        (Int(8 | 16) | UInt(8 | 16 | 32) | Float(64) | Bool, Int(32)) => true,
        (UInt(8 | 16) | Bool, UInt(32)) => true,
        (UInt(64), Float(64)) => true,
        (Int(8 | 16 | 32) | UInt(_) | Float(64), Bool) => true,
        // Decimal digits, with a `-` for a negative number.
        (Int(8 | 16 | 32) | UInt(8 | 16 | 32), String) => true,
        // Every operand is a value of the wider type.
        (Int(8), Int(16)) | (UInt(8), Int(16) | UInt(16)) => true,
        (UInt(8 | 16 | 32), UInt(64)) => true,
        _ => false,
    }
}

/// The first alternative of `from` with no defined `Coerce` to `to`, or `None`
/// if the conversion is defined for every value.
pub(super) fn undefined_coercion<'t>(
    module: &Module,
    from: &'t Type,
    to: &Type,
) -> Option<Option<&'t Type>> {
    if accepts(module, to, from) {
        return None;
    }
    alternatives(from).into_iter().find(|alt| match alt {
        Some(alt) => !accepts(module, to, alt) && !scalar_coercion_defined(alt, to),
        None => !admits_null(to),
    })
}

/// A type as shown in a refusal, with the names of the module's types.
pub(super) struct TypeName<'a>(pub &'a Module, pub &'a Type);

impl fmt::Display for TypeName<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let module = self.0;
        let sub = |ty| TypeName(module, ty);
        let list = |f: &mut fmt::Formatter<'_>, types: &[Type], sep: &str| {
            for (i, ty) in types.iter().enumerate() {
                if i > 0 {
                    f.write_str(sep)?;
                }
                write!(f, "{}", TypeName(module, ty))?;
            }
            Ok(())
        };
        let named = |f: &mut fmt::Formatter<'_>, id: TypeId| match module
            .types
            .get(id)
            .and_then(|decl| decl.name())
        {
            Some(name) => f.write_str(name),
            None => write!(f, "type#{}", id.index()),
        };
        match self.1 {
            Type::Void => f.write_str("Void"),
            Type::Bool => f.write_str("Bool"),
            Type::Int(w) => write!(f, "Int({w})"),
            Type::UInt(w) => write!(f, "UInt({w})"),
            Type::Float(w) => write!(f, "Float({w})"),
            Type::String => f.write_str("String"),
            Type::Value => f.write_str("Value"),
            Type::InferVar(id) => write!(f, "InferVar({})", id.index()),
            Type::Array(elem) => write!(f, "Array({})", sub(elem)),
            Type::Map(k, v) => write!(f, "Map({}, {})", sub(k), sub(v)),
            Type::Option(inner) => write!(f, "Option({})", sub(inner)),
            Type::Tuple(elems) => {
                f.write_str("Tuple(")?;
                list(f, elems, ", ")?;
                f.write_str(")")
            }
            Type::Union(members) => {
                f.write_str("Union(")?;
                list(f, members, " | ")?;
                f.write_str(")")
            }
            Type::Instance(id, args) => {
                named(f, *id)?;
                if !args.is_empty() {
                    f.write_str("<")?;
                    list(f, args, ", ")?;
                    f.write_str(">")?;
                }
                Ok(())
            }
            Type::ClassRef(id) => {
                f.write_str("ClassRef(")?;
                named(f, *id)?;
                f.write_str(")")
            }
            Type::Function(sig) => {
                f.write_str("Function(")?;
                list(f, &sig.params, ", ")?;
                write!(f, ") -> {}", sub(&sig.return_ty))
            }
            Type::Coroutine {
                yield_ty,
                return_ty,
            } => write!(f, "Coroutine({}, {})", sub(yield_ty), sub(return_ty)),
        }
    }
}

/// Whether a capture mode has a representation in the IR's types.
pub(super) fn capture_representable(mode: CaptureMode) -> bool {
    match mode {
        CaptureMode::ByValue => true,
        CaptureMode::ByRef => false,
    }
}
