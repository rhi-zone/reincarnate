use serde::{Deserialize, Serialize};

use crate::define_entity;

define_entity!(TypeVarId);
define_entity!(TypeId);

/// A resolved type in the IR.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum Type {
    /// Void / unit.
    Void,
    /// Boolean.
    Bool,
    /// Signed integer with bit width.
    Int(u8),
    /// Unsigned integer with bit width.
    UInt(u8),
    /// Floating point with bit width (32 or 64).
    Float(u8),
    /// UTF-8 string.
    String,
    /// Array of a uniform element type.
    Array(Box<Type>),
    /// Associative map.
    Map(Box<Type>, Box<Type>),
    /// Optional / nullable.
    Option(Box<Type>),
    /// Tuple of types.
    Tuple(Vec<Type>),
    /// Instance of a named type (struct/class or enum), referenced by stable ID.
    ///
    /// This is the canonical interned form used throughout the IR and transforms.
    /// Enum types are also represented as `Instance(TypeId)` pointing to a
    /// `TypeDecl::Enum` entry.
    Instance(TypeId),
    /// Class constructor reference — the class itself, not an instance.
    /// TypeScript: `typeof ClassName`. The TypeId references a `TypeDecl::Object`
    /// entry in `module.types` that describes the static side.
    ClassRef(TypeId),
    /// Function type.
    Function(Box<FunctionSig>),
    /// Coroutine that yields a type and returns a type.
    Coroutine {
        yield_ty: Box<Type>,
        return_ty: Box<Type>,
    },
    /// A location that has no type yet. Frontends spell "the source does not
    /// type this" as `InferVar`.
    ///
    /// INVARIANT: never persists past the pipeline. `ValidateNoEscapedTypeVars`
    /// reports every surviving `InferVar` as RC0006 and stops the pipeline
    /// before emit. It is never lowered to [`Type::Value`].
    InferVar(TypeVarId),
    /// Union of distinct concrete types.
    Union(Vec<Type>),
    /// The honest type of a genuinely-dynamic value whose source-language type cannot
    /// be statically determined. Each backend presents it idiomatically (the
    /// TypeScript backend emits `unknown`).
    Value,
}

impl Type {
    /// Returns an untyped placeholder: [`Type::InferVar`] with a fixed id (`0`).
    ///
    /// The id does not identify a variable: every placeholder from this
    /// function compares equal to every other. Distinct from [`Type::Value`],
    /// the honest, concrete type of a genuinely-dynamic value.
    pub fn fresh_var() -> Type {
        use crate::entity::EntityRef;
        Type::InferVar(TypeVarId::new(0))
    }

    /// Returns true for heap-allocated reference types where `GetField`/`GetIndex`
    /// returns a live reference — mutations through the result propagate back to the
    /// source. All backends must preserve this contract.
    pub fn is_reference_type(&self) -> bool {
        matches!(
            self,
            Type::Array(_) | Type::Map(_, _) | Type::Instance(_) | Type::Coroutine { .. }
        )
    }
}

/// Function signature.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct FunctionSig {
    pub params: Vec<Type>,
    pub return_ty: Type,
    /// Default values for parameters (parallel vec, `None` = no default).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub defaults: Vec<Option<super::value::Constant>>,
    /// Whether the last parameter is a rest/variadic parameter (`...args`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub has_rest_param: bool,
}

impl Default for FunctionSig {
    fn default() -> Self {
        Self {
            params: Vec::new(),
            return_ty: Type::Void,
            defaults: Vec::new(),
            has_rest_param: false,
        }
    }
}

/// Parse a type notation string (from `runtime.json` type_definitions) into an IR `Type`.
///
/// | Notation      | IR Type               |
/// |---------------|-----------------------|
/// | `"number"`    | `Type::Float(64)`     |
/// | `"int"`       | `Type::Int(32)`       |
/// | `"uint"`      | `Type::UInt(32)`      |
/// | `"boolean"`   | `Type::Bool`          |
/// | `"string"`    | `Type::String`        |
/// | `"void"`      | `Type::Void`          |
/// | `"*"`         | `Type::Value`       |
/// | `"Function"`  | `Type::Value`       |
/// | `"Array"`     | `Type::Array(Value)`  |
/// | `"classref"`  | `Type::Value`       |
/// | `"ClassName"` | `Type::Value`       |
///
/// Note: named struct/class types return `Type::Value` because `TypeId`s are
/// not available at parse time — callers that need real `TypeId`s must use the
/// module's `intern_type` directly.
pub fn parse_type_notation(s: &str) -> Type {
    match s {
        "number" => Type::Float(64),
        "int" => Type::Int(32),
        "uint" => Type::UInt(32),
        "boolean" => Type::Bool,
        "string" => Type::String,
        "void" => Type::Void,
        // "classref" marks a GML integer object-index parameter in runtime.json.
        // It has no IR equivalent — the backend rewrite resolves integer literals
        // to class-name Var references; in the IR the parameter type is Value.
        "*" | "any" | "dynamic" | "Function" | "Object" | "Class" | "classref" => Type::Value,
        "Array" => Type::Array(Box::new(Type::Value)),
        name if name.ends_with("[]") => {
            let elem = &name[..name.len() - 2];
            Type::Array(Box::new(parse_type_notation(elem)))
        }
        // Named struct/class types: callers must use module.intern_type(name) directly.
        _name => Type::Value,
    }
}

/// Constraint generated during type inference.
#[derive(Debug, Clone)]
pub enum TypeConstraint {
    /// Two types must be equal.
    Equal(Type, Type),
    /// A type variable must be a subtype of a concrete type.
    Subtype { sub: Type, sup: Type },
    /// A type must have a specific field.
    HasField {
        ty: Type,
        field: String,
        field_ty: Type,
    },
    /// A type must be callable with given args and return type.
    Callable {
        ty: Type,
        args: Vec<Type>,
        ret: Type,
    },
    /// A type must support indexing: container[index_ty] = elem_ty.
    HasIndex {
        container: Type,
        index_ty: Type,
        elem_ty: Type,
    },
}
