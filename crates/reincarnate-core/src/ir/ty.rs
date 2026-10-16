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
    /// Inference-internal unification variable, owned by the HM solver's `TypeVarArena`.
    ///
    /// INVARIANT: never persisted past inference. It must not remain in `module.types`
    /// or `func.value_types` after inference completes. The solver's write-back leaves
    /// an unresolved `InferVar` in place (it is never lowered to `Type::Value`) so that
    /// `ValidateNoEscapedTypeVars` reports it as RC0006. Before inference, frontends
    /// spell solvable placeholders as `InferVar` via [`Type::fresh_var`] and
    /// genuinely-dynamic values as `Value`.
    InferVar(TypeVarId),
    /// Union of distinct concrete types.
    Union(Vec<Type>),
    /// The honest type of a genuinely-dynamic value whose source-language type cannot
    /// be statically determined. Each backend presents it idiomatically (the
    /// TypeScript backend emits `unknown`).
    Value,
}

impl Type {
    /// Returns a solvable inference placeholder: [`Type::InferVar`] with a fixed
    /// id (`0`).
    ///
    /// The id is not an arena variable. For a value's type, the constraint
    /// collector matches the *variant* (`is_concrete(InferVar) == false`),
    /// leaves the value free, and allocates a fresh arena var keyed by
    /// `ValueId`. A placeholder pushed raw into the shared arena instead resolves
    /// as arena var 0 (the first global's var, since the solver allocates globals
    /// first). Placeholders in persisted field, global and `Function` types still
    /// reach the arena that way (see TODO.md). This is the single
    /// canonical producer of the frontend-side placeholder; [`ModuleBuilder`] and
    /// [`FunctionBuilder`] `fresh_var()` and frontend signature construction all
    /// route through it. Distinct from [`Type::Value`], the honest, concrete type
    /// of a genuinely-dynamic value, which pre-binds rather than staying free.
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
    /// Lower bounds for parameters (parallel vec, `None` = no lower bound).
    ///
    /// When the solver cannot narrow a parameter via call-site inference,
    /// it falls back to this lower bound.  Used for ownerless GML scripts
    /// whose `self` param should default to `GMLObject` rather than `unknown`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub param_lower_bounds: Vec<Option<Type>>,
}

impl Default for FunctionSig {
    fn default() -> Self {
        Self {
            params: Vec::new(),
            return_ty: Type::Void,
            defaults: Vec::new(),
            has_rest_param: false,
            param_lower_bounds: Vec::new(),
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
