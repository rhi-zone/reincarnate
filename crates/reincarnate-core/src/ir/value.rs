use serde::{Deserialize, Serialize};

use crate::define_entity;

use super::ty::Type;

define_entity!(ValueId);

/// A compile-time constant.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Constant {
    Null,
    Bool(bool),
    /// A 32-bit integer (`Type::Int(32)`): a JavaScript `number` holds it
    /// exactly.
    Int(i32),
    /// A 64-bit integer (`Type::Int(64)`): only a JavaScript `bigint` holds
    /// every value exactly.
    Int64(i64),
    UInt(u64),
    Float(f64),
    String(String),
}

impl Eq for Constant {}

impl std::hash::Hash for Constant {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        // Use the discriminant to distinguish variants.
        std::mem::discriminant(self).hash(state);
        match self {
            Constant::Null => {}
            Constant::Bool(b) => b.hash(state),
            Constant::Int(i) => i.hash(state),
            Constant::Int64(i) => i.hash(state),
            Constant::UInt(u) => u.hash(state),
            // Hash floats by bit representation so the impl is consistent with
            // PartialEq for non-NaN values.  NaN constants are not valid in
            // function default signatures so this edge case does not arise.
            Constant::Float(f) => f.to_bits().hash(state),
            Constant::String(s) => s.hash(state),
        }
    }
}

impl Constant {
    /// Infer the type of this constant.
    pub fn ty(&self) -> Type {
        match self {
            Constant::Null => Type::Option(Box::new(Type::Value)),
            Constant::Bool(_) => Type::Bool,
            Constant::Int(_) => Type::Int(32),
            Constant::Int64(_) => Type::Int(64),
            Constant::UInt(_) => Type::UInt(64),
            Constant::Float(_) => Type::Float(64),
            Constant::String(_) => Type::String,
        }
    }

    /// Whether this constant is a value of the scalar type `ty`.
    ///
    /// Wider than [`Constant::ty`], which gives one type: `Int` holds the
    /// integers of 8, 16 and 32 bits and `UInt` the unsigned ones of every
    /// width, so the value must also be in the range of `ty`. `Null` is a value
    /// of no scalar type.
    pub fn has_type(&self, ty: &Type) -> bool {
        match (self, ty) {
            (Constant::Bool(_), Type::Bool)
            | (Constant::String(_), Type::String)
            | (Constant::Int64(_), Type::Int(64))
            | (Constant::Float(_), Type::Float(64)) => true,
            (Constant::Int(v), Type::Int(8)) => i8::try_from(*v).is_ok(),
            (Constant::Int(v), Type::Int(16)) => i16::try_from(*v).is_ok(),
            (Constant::Int(_), Type::Int(32)) => true,
            (Constant::UInt(v), Type::UInt(8)) => u8::try_from(*v).is_ok(),
            (Constant::UInt(v), Type::UInt(16)) => u16::try_from(*v).is_ok(),
            (Constant::UInt(v), Type::UInt(32)) => u32::try_from(*v).is_ok(),
            (Constant::UInt(_), Type::UInt(64)) => true,
            (Constant::Float(v), Type::Float(32)) => v.is_nan() || f64::from(*v as f32) == *v,
            _ => false,
        }
    }
}
