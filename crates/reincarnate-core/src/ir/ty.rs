use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Arc;

use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::define_entity;

define_entity!(TypeVarId);
define_entity!(TypeId);

/// Source of distinct [`Type::InferVar`] ids for one module.
///
/// Every untyped location gets its own [`TypeVarId`], so two placeholders
/// compare equal only if they are the same variable. The ids are unique within
/// the module that owns the allocator: the type solver reasons over the whole
/// module (type-inference.md section 4.1), and passes such as the inliner move
/// types between functions, so function-local ids would collide.
///
/// This is per-module state, not global state: each [`Module`](super::Module)
/// owns one, and independent modules allocate independently.
///
/// Cloning a `TypeVarAllocator` yields a handle to the *same* counter. That is
/// how a [`FunctionBuilder`](super::builder::FunctionBuilder) built outside the
/// module (frontends translate function bodies before adding them) draws ids
/// from the module it will be added to. It is deliberately not independent: an
/// independent copy would re-issue ids already in use.
///
/// A serialized allocator is its next unissued id, so a deserialized module
/// keeps issuing ids that do not collide with those already in the IR.
#[derive(Debug, Clone)]
pub struct TypeVarAllocator {
    next: Arc<AtomicU32>,
}

impl TypeVarAllocator {
    /// An allocator that has issued no ids. Use the one a [`Module`](super::Module)
    /// or [`ModuleBuilder`](super::builder::ModuleBuilder) owns for anything
    /// that ends up in that module; a fresh one is only for code that builds
    /// IR in isolation (tests).
    // No `Default`: a defaulted allocator would restart at 0 anywhere a
    // struct is built with `..Default::default()`, which is how a second
    // id space would slip into a module unnoticed.
    #[allow(clippy::new_without_default)]
    pub fn new() -> Self {
        Self {
            next: Arc::new(AtomicU32::new(0)),
        }
    }

    /// Issue an id never issued by this allocator (or any handle to it).
    ///
    /// # Panics
    /// Panics if `u32::MAX` ids have been issued: wrapping would silently
    /// re-issue an id in use.
    pub fn fresh_id(&self) -> TypeVarId {
        use crate::entity::EntityRef;
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        assert!(id != u32::MAX, "TypeVarAllocator exhausted");
        TypeVarId::new(id)
    }

    /// An untyped placeholder, [`Type::InferVar`] with an id no other
    /// placeholder from this allocator has. Distinct from [`Type::Value`], the
    /// honest, concrete type of a genuinely-dynamic value.
    pub fn fresh_var(&self) -> Type {
        Type::InferVar(self.fresh_id())
    }
}

impl Serialize for TypeVarAllocator {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.next.load(Ordering::Relaxed).serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for TypeVarAllocator {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(Self {
            next: Arc::new(AtomicU32::new(u32::deserialize(deserializer)?)),
        })
    }
}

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
    /// Instance of a named type (struct/class or enum), referenced by stable ID,
    /// with the type arguments of a generic class (type-inference.md section 3).
    ///
    /// This is the canonical interned form used throughout the IR and transforms.
    /// Enum types are also represented as `Instance(TypeId, [])` pointing to a
    /// `TypeDecl::Enum` entry.
    ///
    /// The arguments are empty for a non-generic type. Two instances are equal
    /// only if their ids and all their arguments are equal (arguments are not
    /// compared up to subsumption). Nothing yet declares how many arguments a
    /// `TypeDecl` takes, so the arity of `args` is not checked (TODO.md).
    Instance(TypeId, Vec<Type>),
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
    /// type this" as `InferVar`. Each such location has its own id, issued by
    /// the module's [`TypeVarAllocator`]; two `InferVar`s are equal only if
    /// they are the same variable.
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
    /// Returns true for heap-allocated reference types where `GetField`/`GetIndex`
    /// returns a live reference — mutations through the result propagate back to the
    /// source. All backends must preserve this contract.
    pub fn is_reference_type(&self) -> bool {
        matches!(
            self,
            Type::Array(_) | Type::Map(_, _) | Type::Instance(..) | Type::Coroutine { .. }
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

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;
    use crate::ir::builder::{FunctionBuilder, ModuleBuilder};
    use crate::ir::func::Visibility;

    #[test]
    fn every_fresh_var_is_distinct() {
        let alloc = TypeVarAllocator::new();
        let vars: HashSet<Type> = (0..100).map(|_| alloc.fresh_var()).collect();
        assert_eq!(vars.len(), 100);
        assert_ne!(alloc.fresh_var(), alloc.fresh_var());
    }

    #[test]
    fn clones_draw_from_the_same_counter() {
        let alloc = TypeVarAllocator::new();
        let handle = alloc.clone();
        let a = alloc.fresh_var();
        let b = handle.fresh_var();
        let c = alloc.fresh_var();
        assert_eq!(
            [&a, &b, &c].into_iter().collect::<HashSet<_>>().len(),
            3,
            "a handle must not re-issue an id the original issued"
        );
    }

    #[test]
    fn separate_allocators_are_independent() {
        // No shared state: a second allocator is not advanced by the first.
        let a = TypeVarAllocator::new();
        let b = TypeVarAllocator::new();
        a.fresh_var();
        a.fresh_var();
        assert_eq!(b.fresh_var(), TypeVarAllocator::new().fresh_var());
    }

    #[test]
    fn serialized_allocator_resumes_without_reissuing() {
        let alloc = TypeVarAllocator::new();
        let issued: Vec<Type> = (0..5).map(|_| alloc.fresh_var()).collect();
        let json = serde_json::to_string(&alloc).unwrap();
        let restored: TypeVarAllocator = serde_json::from_str(&json).unwrap();
        let next = restored.fresh_var();
        assert!(!issued.contains(&next));
    }

    /// The module's builders, its signature types and its own `fresh_var` all
    /// draw from one counter, so no two placeholders in a module are equal.
    #[test]
    fn module_functions_and_signatures_share_one_id_space() {
        let mb = ModuleBuilder::new("m");
        let sig_var = mb.fresh_var();
        let sig = FunctionSig {
            params: vec![sig_var.clone()],
            return_ty: mb.fresh_var(),
            ..Default::default()
        };
        let mut f = FunctionBuilder::new("f", sig.clone(), Visibility::Public, mb.type_vars());
        let mut g = FunctionBuilder::new("g", sig, Visibility::Public, mb.type_vars());
        let in_f = f.fresh_var();
        let in_g = g.fresh_var();
        let in_module = mb.fresh_var();
        let all = [sig_var, in_f, in_g, in_module];
        assert_eq!(all.iter().collect::<HashSet<_>>().len(), all.len());
    }

    #[test]
    fn independent_modules_do_not_share_ids() {
        let a = ModuleBuilder::new("a");
        let b = ModuleBuilder::new("b");
        a.fresh_var();
        a.fresh_var();
        assert_eq!(b.fresh_var(), ModuleBuilder::new("c").fresh_var());
    }

    /// A deserialized module keeps allocating past the ids already in its IR.
    #[test]
    fn deserialized_module_does_not_reissue_ids() {
        let mb = ModuleBuilder::new("m");
        let before: Vec<Type> = (0..3).map(|_| mb.fresh_var()).collect();
        let module = mb.build();
        let json = serde_json::to_string(&module).unwrap();
        let restored: crate::ir::Module = serde_json::from_str(&json).unwrap();
        assert!(!before.contains(&restored.fresh_var()));
    }
}
