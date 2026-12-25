use std::collections::{BTreeMap, HashMap, HashSet};

use serde::{Deserialize, Serialize};

use crate::entity::PrimaryMap;
use crate::pipeline::Diagnostic;
use crate::project::{ExternalMethodSig, ExternalTypeDef};

use super::block::{Block, BlockId};
use super::func::{FuncId, Function, Implementation, InlineHint, MethodKind, Visibility};
use super::inst::Terminator;
use super::name_table::NameTable;
use super::primitive::Primitive;
use super::ty::{FunctionSig, Type, TypeId, TypeVarAllocator};
use super::value::Constant;

/// Describes how the application is started.
///
/// Engine-agnostic: each frontend maps its own entry mechanism to the
/// appropriate variant.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum EntryPoint {
    /// Construct this class to start the application.
    /// Flash document class, Java Applet, RPG Maker Scene_Boot, etc.
    ConstructClass(String),
    /// Call this function to start the application.
    /// VB6 Sub Main, Director startMovie, Ren'Py label start, etc.
    CallFunction(FuncId),
}

/// An instance field in a struct or class.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FieldDef {
    pub name: String,
    pub ty: Type,
    pub default: Option<Constant>,
}

/// A struct definition.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StructDef {
    pub name: String,
    #[serde(default)]
    pub namespace: Vec<String>,
    pub fields: Vec<FieldDef>,
    pub visibility: Visibility,
}

/// A lightweight helper for interning named types without borrowing the full [`Module`].
///
/// Obtained via [`Module::type_interner_mut`].  Useful when another field of
/// `Module` is already mutably borrowed (e.g. iterating `module.functions` while
/// also needing to intern new type names).
pub struct TypeInterner<'a> {
    types: &'a mut PrimaryMap<TypeId, TypeDecl>,
    type_names: &'a mut HashMap<String, TypeId>,
    name_table_type_names: &'a mut PrimaryMap<TypeId, Option<String>>,
}

impl<'a> TypeInterner<'a> {
    /// Construct an interner from raw mutable references to the three type-index fields.
    ///
    /// Useful when the caller has already split the `Module` borrow (e.g. via
    /// `std::mem::take`) and cannot call `Module::type_interner_mut`.
    pub fn from_parts(
        types: &'a mut PrimaryMap<TypeId, TypeDecl>,
        type_names: &'a mut HashMap<String, TypeId>,
        name_table_type_names: &'a mut PrimaryMap<TypeId, Option<String>>,
    ) -> Self {
        Self {
            types,
            type_names,
            name_table_type_names,
        }
    }

    /// Get or create a [`TypeId`] for the given named Object type.
    pub fn intern(&mut self, name: &str) -> TypeId {
        if let Some(&id) = self.type_names.get(name) {
            return id;
        }
        let id = self.types.push(TypeDecl::Object {
            name: Some(name.to_string()),
            namespace: Vec::new(),
            visibility: Visibility::Public,
            parent: None,
            fields: Vec::new(),
            methods: Vec::new(),
            class_ref: None,
        });
        self.name_table_type_names.push(Some(name.to_string()));
        self.type_names.insert(name.to_string(), id);
        id
    }

    /// Get or create and return `Type::Instance(id)`.
    pub fn instance(&mut self, name: &str) -> Type {
        Type::Instance(self.intern(name), vec![])
    }

    /// Get or create a `TypeDecl::Object` for the static side of a class, and
    /// return `Type::ClassRef(id)`.
    ///
    /// The static-side TypeDecl has the same name as the class but is stored
    /// under a mangled key `"classref::NAME"` to avoid colliding with the
    /// instance-side entry.
    pub fn classref(&mut self, name: &str) -> Type {
        let key = format!("classref::{name}");
        if let Some(&id) = self.type_names.get(&key) {
            return Type::ClassRef(id);
        }
        let id = self.types.push(TypeDecl::Object {
            name: Some(name.to_string()),
            namespace: Vec::new(),
            visibility: Visibility::Public,
            parent: None,
            fields: Vec::new(),
            methods: Vec::new(),
            class_ref: None,
        });
        self.name_table_type_names.push(Some(name.to_string()));
        self.type_names.insert(key, id);
        Type::ClassRef(id)
    }

    /// Look up a TypeId by name without creating.
    pub fn find(&self, name: &str) -> Option<TypeId> {
        self.type_names.get(name).copied()
    }

    /// Check if a TypeId exists (is a valid interned id).
    pub fn contains_id(&self, id: TypeId) -> bool {
        self.types.get(id).is_some()
    }
}

fn default_visibility() -> Visibility {
    Visibility::Public
}
fn is_public_visibility(v: &Visibility) -> bool {
    *v == Visibility::Public
}

/// A type declaration stored in the module's type arena.
///
/// Referenced by [`TypeId`] in [`Type::Instance`] and [`Type::ClassRef`] variants.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum TypeDecl {
    /// A struct or class type (instance side).
    Object {
        /// Short or qualified name of the type (e.g. `"MyClass"`, `"objects::Obj1"`).
        name: Option<String>,
        /// Namespace segments (e.g. `["objects"]`).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        namespace: Vec<String>,
        /// Visibility of this type.
        #[serde(
            default = "default_visibility",
            skip_serializing_if = "is_public_visibility"
        )]
        visibility: Visibility,
        /// Superclass TypeId, if any (instance-side inheritance).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        parent: Option<TypeId>,
        /// Instance fields.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        fields: Vec<FieldDef>,
        /// Instance method FuncIds (into module.funcs).
        ///
        /// Not populated: no frontend or core code pushes to it, so it is
        /// always empty (TODO.md).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        methods: Vec<FuncId>,
        /// TypeId of the static-side TypeDecl::Object for this class.
        ///
        /// Not populated: no frontend or core code sets it, so it is always
        /// `None`, for classes as well as pure structs (TODO.md).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        class_ref: Option<TypeId>,
    },
    /// An enum type.
    Enum {
        /// Name of the enum (e.g. `"CockTypesEnum"`).
        name: Option<String>,
        /// Enum variants.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        variants: Vec<EnumVariant>,
    },
}

impl TypeDecl {
    /// Return the name of this type declaration, if any.
    pub fn name(&self) -> Option<&str> {
        match self {
            TypeDecl::Object { name, .. } => name.as_deref(),
            TypeDecl::Enum { name, .. } => name.as_deref(),
        }
    }

    /// Return the namespace of an Object TypeDecl, or an empty slice for enums.
    pub fn namespace(&self) -> &[String] {
        match self {
            TypeDecl::Object { namespace, .. } => namespace,
            TypeDecl::Enum { .. } => &[],
        }
    }

    /// Return the visibility of an Object TypeDecl, or Public for enums.
    pub fn visibility(&self) -> Visibility {
        match self {
            TypeDecl::Object { visibility, .. } => *visibility,
            TypeDecl::Enum { .. } => Visibility::Public,
        }
    }

    /// Return the fields of an Object TypeDecl, or an empty slice for enums.
    pub fn fields(&self) -> &[FieldDef] {
        match self {
            TypeDecl::Object { fields, .. } => fields,
            TypeDecl::Enum { .. } => &[],
        }
    }
}

/// An enum variant.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EnumVariant {
    pub name: String,
    pub fields: Vec<Type>,
}

/// An enum definition.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EnumDef {
    pub name: String,
    pub variants: Vec<EnumVariant>,
    pub visibility: Visibility,
}

/// A global variable.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Global {
    pub name: String,
    pub ty: Type,
    pub visibility: Visibility,
    pub mutable: bool,
    /// Optional compile-time default value (from script trait Slot/Const).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub init: Option<Constant>,
}

/// An import from another module.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Import {
    pub module: String,
    pub name: String,
    pub alias: Option<String>,
}

/// An import of an external runtime type (e.g. a Flash stdlib class).
///
/// Populated by frontends so the backend can emit import statements without
/// engine-specific namespace parsing.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExternalImport {
    /// Short name used in generated code (e.g. `"MovieClip"`).
    pub short_name: String,
    /// Module path relative to the runtime directory root
    /// (e.g. `"flash/display"`, `"flash/runtime"`).
    pub module_path: String,
}

/// A static (class-level) field from a Slot/Const trait.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StaticField {
    pub name: String,
    pub ty: Type,
    pub default: Option<Constant>,
    pub is_const: bool,
}

/// An abstract member declaration on an interface class.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AbstractMember {
    pub name: String,
    pub return_ty: Type,
    pub params: Vec<Type>,
    pub kind: MethodKind,
}

/// Groups a struct (fields) with its methods into a class.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ClassDef {
    /// Short class name (e.g. `"Phouka"`).
    pub name: String,
    /// Namespace segments (e.g. `["classes", "Scenes", "Areas", "Bog"]`).
    pub namespace: Vec<String>,
    /// TypeId of the instance-side `TypeDecl::Object` for this class.
    pub type_id: TypeId,
    /// Method `FuncId`s belonging to this class.
    pub methods: Vec<FuncId>,
    /// Superclass qualified name, if any.
    pub super_class: Option<String>,
    pub visibility: Visibility,
    /// Static (class-level) fields from Slot/Const traits on the Class object.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub static_fields: Vec<StaticField>,
    /// Whether this class is an interface (emitted as `abstract class`).
    #[serde(default)]
    pub is_interface: bool,
    /// Abstract member declarations for interface classes.
    /// Emitted as `abstract get/set name(): Type;` in TypeScript.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub abstract_members: Vec<AbstractMember>,
    /// AS3 `dynamic` class — allows arbitrary property access via `[]`.
    /// When true the TypeScript backend emits index signatures.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub is_dynamic: bool,
    /// All instance fields are zero-initialized before the constructor runs
    /// (true for AS3, false for GML/Twine).  When true the TypeScript backend
    /// emits `!` (definite-assignment assertion) on un-initialized fields.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub zero_initialized: bool,
}

/// A module — the top-level compilation unit.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Module {
    pub name: String,
    /// Centralized name storage for IR symbols.
    #[serde(default)]
    pub name_table: NameTable,
    pub functions: PrimaryMap<FuncId, Function>,
    /// Type declaration arena: maps [`TypeId`] → [`TypeDecl`].
    /// Serializes as a plain Vec (via `PrimaryMap`'s `serde(transparent)` impl).
    #[serde(default, skip_serializing_if = "PrimaryMap::is_empty")]
    pub types: PrimaryMap<TypeId, TypeDecl>,
    /// Name → TypeId reverse index. Not serialized, and nothing rebuilds it
    /// after deserialization, so a deserialized module has an empty index
    /// (TODO.md). Instance-side entries are keyed by plain name, static-side
    /// entries by `"classref::Name"`.
    #[serde(skip)]
    pub type_names: HashMap<String, TypeId>,
    pub enums: Vec<EnumDef>,
    pub globals: Vec<Global>,
    pub imports: Vec<Import>,
    #[serde(default)]
    pub classes: Vec<ClassDef>,
    /// How to start the application (set by frontends that know the answer).
    #[serde(default)]
    pub entry_point: Option<EntryPoint>,
    /// External runtime imports, keyed by qualified name (e.g.
    /// `"flash.display::MovieClip"`).  Populated by frontends so the backend
    /// can emit import statements without engine-specific parsing.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub external_imports: BTreeMap<String, ExternalImport>,
    /// External type definitions from the runtime package.
    /// Populated by the CLI before running transforms.
    /// Skipped during serialization to avoid bloating IR JSON output.
    #[serde(default, skip_serializing)]
    pub external_type_defs: BTreeMap<String, ExternalTypeDef>,
    /// External function signatures from the runtime package.
    /// Maps function name → signature for free functions (not methods on types).
    #[serde(default, skip_serializing)]
    pub external_function_sigs: BTreeMap<String, ExternalMethodSig>,
    /// Registry mapping stdlib/builtin function names to their `FuncId` in
    /// `module.functions`.
    ///
    /// Populated by frontends via [`Module::register_runtime`] before
    /// translation.  Runtime functions are real `Function` entries (with an
    /// empty stub body).
    ///
    /// The linear emitter dispatches on exact name membership to map each
    /// core builtin to its target-language operator instead of emitting a
    /// function call.
    ///
    /// Not serialised — rebuilt by the frontend on every run.
    #[serde(skip)]
    pub runtime_registry: HashMap<String, FuncId>,
    /// Passage names: original display name → sanitized function name.
    /// Populated by the Twine frontend so the scaffold can build a passage
    /// registry mapping names to callable functions.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub passage_names: BTreeMap<String, String>,
    /// Passage tags: display name → list of tags.
    /// Populated by the Twine frontend so the scaffold can emit a tag
    /// registry for runtime use (nobr, widget, special passages, etc.).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub passage_tags: BTreeMap<String, Vec<String>>,
    /// Diagnostics accumulated during compilation (transforms, backend, etc.).
    ///
    /// These include warnings about the source program (e.g. game-author bugs
    /// like duplicate switch cases) and error-severity diagnostics for
    /// compiler-internal failures. They are merged with
    /// external checker diagnostics (e.g. TypeScript errors) in the CLI.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub diagnostics: Vec<Diagnostic>,
    /// Set by frontends that define a GameRuntime type.
    /// Used by backends to identify which function calls are runtime method calls.
    #[serde(skip)]
    pub runtime_type_id: Option<TypeId>,
    /// Function name -> id, for duplicate detection. Not serialized; rebuilt
    /// on demand when it is out of step with `functions`.
    #[serde(skip)]
    func_index: HashMap<String, FuncId>,
    /// Source of distinct [`Type::InferVar`] ids for everything in this module.
    /// Required on deserialization: a missing counter would restart at 0 and
    /// re-issue ids already present in the IR.
    pub type_vars: TypeVarAllocator,
}

impl Module {
    /// Look up the name of a function by its `FuncId`.
    ///
    /// # Panics
    /// Panics if the `FuncId` is not in the name table.
    pub fn func_name(&self, id: FuncId) -> &str {
        self.name_table.func_name(id)
    }

    /// The core primitive that `id` declares, if it declares one.
    pub fn primitive(&self, id: FuncId) -> Option<Primitive> {
        match self.functions.get(id)?.implementation {
            Implementation::Primitive(primitive) => Some(primitive),
            Implementation::Body | Implementation::External => None,
        }
    }

    /// The declarations of the core primitives, whose calls have no side
    /// effects.
    pub fn primitive_fids(&self) -> HashSet<FuncId> {
        self.functions
            .keys()
            .filter(|&id| self.primitive(id).is_some())
            .collect()
    }

    /// Rebuild the `NameTable` from the `name` fields on `Function` structs.
    ///
    /// Called after deserialization (which populates `Function::name` but not
    /// the `NameTable`) and after any direct mutation of `functions` that
    /// bypasses `ModuleBuilder`.
    pub fn rebuild_name_table(&mut self) {
        self.name_table.func_names = PrimaryMap::new();
        for (_id, func) in self.functions.iter() {
            self.name_table.func_names.push(func.name.clone());
        }
        self.func_index.clear();
        self.sync_func_index();
    }

    /// Bring `func_index` in step with `functions` (a no-op when it already is).
    fn sync_func_index(&mut self) {
        if self.func_index.len() != self.functions.len() {
            self.func_index = self
                .functions
                .iter()
                .map(|(id, f)| (f.name.clone(), id))
                .collect();
        }
    }

    /// Append `func` to the module without checking its name for a duplicate.
    /// Only for [`Module::register_core_builtins`] (distinct literal names into
    /// an empty module); everything else uses [`Module::push_function`].
    fn push_function_unchecked(&mut self, func: Function) -> FuncId {
        let name = func.name.clone();
        self.name_table.func_names.push(name.clone());
        let id = self.functions.push(func);
        self.func_index.insert(name, id);
        id
    }

    /// Append `func` to the module and return its id.
    ///
    /// # Errors
    /// Returns [`CoreError::Project`](crate::error::CoreError::Project) if a
    /// function with the same name already exists, or if the name table is out
    /// of step with the function arena.
    pub fn push_function(&mut self, func: Function) -> Result<FuncId, crate::error::CoreError> {
        if self.name_table.func_names.len() != self.functions.len() {
            return Err(crate::error::CoreError::Project(format!(
                "adding function `{}`: the name table has {} entries for {} functions",
                func.name,
                self.name_table.func_names.len(),
                self.functions.len()
            )));
        }
        self.sync_func_index();
        if self.func_index.contains_key(&func.name) {
            return Err(crate::error::CoreError::Project(format!(
                "function `{}` is already defined in module `{}`",
                func.name, self.name
            )));
        }
        Ok(self.push_function_unchecked(func))
    }

    /// Replace the function at `id` with `func`, which must carry the same name.
    ///
    /// # Errors
    /// Returns [`CoreError::Project`](crate::error::CoreError::Project) if `id`
    /// is not a function of this module or its name differs from `func.name`.
    pub fn replace_function(
        &mut self,
        id: FuncId,
        func: Function,
    ) -> Result<(), crate::error::CoreError> {
        let Some(existing) = self.functions.get(id) else {
            return Err(crate::error::CoreError::Project(format!(
                "replace_function: {id:?} is not a function of module `{}` (replacing `{}`)",
                self.name, func.name
            )));
        };
        if existing.name != func.name {
            return Err(crate::error::CoreError::Project(format!(
                "replace_function: {id:?} is `{}` but the replacement is `{}`",
                existing.name, func.name
            )));
        }
        self.functions[id] = func;
        Ok(())
    }

    /// Get or create a [`TypeId`] for a named Object type.
    ///
    /// If a type with this name already exists, returns its `TypeId`.
    /// Otherwise, allocates a new `TypeDecl::Object` with empty fields and returns the new id.
    pub fn intern_type(&mut self, name: &str) -> TypeId {
        if let Some(&id) = self.type_names.get(name) {
            return id;
        }
        let id = self.types.push(TypeDecl::Object {
            name: Some(name.to_string()),
            namespace: Vec::new(),
            visibility: Visibility::Public,
            parent: None,
            fields: Vec::new(),
            methods: Vec::new(),
            class_ref: None,
        });
        self.name_table.type_names.push(Some(name.to_string()));
        self.type_names.insert(name.to_string(), id);
        id
    }

    /// Get or create a [`TypeId`] for a named Enum type.
    ///
    /// If an entry with this name already exists, returns its `TypeId` (reuses it
    /// even if the existing entry is an Object — callers should be consistent).
    /// Otherwise, allocates a new `TypeDecl::Enum` and returns the new id.
    pub fn intern_enum(&mut self, name: &str, variants: Vec<EnumVariant>) -> TypeId {
        if let Some(&id) = self.type_names.get(name) {
            return id;
        }
        let id = self.types.push(TypeDecl::Enum {
            name: Some(name.to_string()),
            variants,
        });
        self.name_table.type_names.push(Some(name.to_string()));
        self.type_names.insert(name.to_string(), id);
        id
    }

    /// Get or create a [`TypeId`] and return `Type::Instance(id)`.
    ///
    /// Convenience wrapper around `intern_type`.
    pub fn intern_type_instance(&mut self, name: &str) -> Type {
        Type::Instance(self.intern_type(name), vec![])
    }

    /// Get or create a static-side `TypeDecl::Object` for a class and return
    /// `Type::ClassRef(id)`.
    ///
    /// The static-side TypeDecl is stored under the key `"classref::NAME"` so
    /// it does not collide with the instance-side entry.
    pub fn intern_type_classref(&mut self, name: &str) -> Type {
        let key = format!("classref::{name}");
        if let Some(&id) = self.type_names.get(&key) {
            return Type::ClassRef(id);
        }
        let id = self.types.push(TypeDecl::Object {
            name: Some(name.to_string()),
            namespace: Vec::new(),
            visibility: Visibility::Public,
            parent: None,
            fields: Vec::new(),
            methods: Vec::new(),
            class_ref: None,
        });
        self.name_table.type_names.push(Some(name.to_string()));
        self.type_names.insert(key, id);
        Type::ClassRef(id)
    }

    /// Look up the optional name of a type by its `TypeId`.
    ///
    /// Returns `None` if the type is anonymous or the ID is not in the NameTable.
    pub fn type_name_opt(&self, id: TypeId) -> Option<&str> {
        self.name_table.type_name(id)
    }

    /// Find a `TypeId` by name without creating a new entry.
    pub fn find_type(&self, name: &str) -> Option<TypeId> {
        self.type_names.get(name).copied()
    }

    /// Borrow the type arena fields for use as a split borrow.
    ///
    /// Returns a `TypeInterner` backed by the module's type arena and name index.
    /// This allows callers that already hold a mutable borrow on another field of
    /// `Module` (e.g. `functions`) to still intern types without conflicting borrows.
    pub fn type_interner_mut(&mut self) -> TypeInterner<'_> {
        TypeInterner {
            types: &mut self.types,
            type_names: &mut self.type_names,
            name_table_type_names: &mut self.name_table.type_names,
        }
    }

    /// Number of core builtin stubs pre-registered in every new [`Module`].
    ///
    /// `Module::new()` calls `register_core_builtins()` which populates this
    /// many entries at the start of `module.functions`.  Test helpers that
    /// add a single user function and then retrieve it by index should use
    /// `FuncId::new(Self::NUM_CORE_BUILTINS)` instead of `FuncId::new(0)`.
    ///
    /// Breakdown: 5 arith ops (f64) = 5, add_i32 = 1, concat_str = 1,
    /// neg_f64 = 1, not/and/or bool = 3, 6 bitwise ops × 1 type (i32) = 6, bitnot × 1 = 1 → 18.
    /// Math single-arg f64 = 16, math binary f64 = 5 → 39, string ops = 1
    /// (string_split_str), array ops = 3
    /// (array_length_arr, array_contains_arr, string_join_arr) → 43.
    /// `is_array_unknown` was removed: array membership is expressed as
    /// `Op::TypeCheck(x, Type::Array(...))`, which the TypeScript backend lowers
    /// to `Array.isArray(x)`.  Naming a named builtin for what the IR already
    /// expresses structurally is a Law 2 violation.
    /// select = 1 (select) → 44.
    /// Comparison ops = 6 (cmp_eq, cmp_ne, cmp_lt, cmp_le, cmp_ge, cmp_gt) → 50.
    /// Wrapping 32-bit `sub_i32` and `mul_i32` → 52.
    /// 64-bit `bitand_i64`, `bitor_i64`, `bitxor_i64`, `shl_i64`, `bitnot_i64` → 57.
    /// `shr_i64`, `add_i64`, `sub_i64`, `mul_i64`, `div_i64`, `trunc_f64_i64` → 63.
    /// `string_length_str`, `string_code_unit_at_str`, `string_slice_str`,
    /// `format_e_f64`, `parse_f64_str` → 68.
    /// `string_character_count_str`, `string_character_slice_str`,
    /// `string_code_point_at_str`, `string_from_code_point_i32`,
    /// `string_index_of_str`, `round_f64_f32`, `format_f_f64` → 75.
    /// Polymorphic `_any` stubs are GML-specific and registered by the GML frontend,
    /// not by `register_core_builtins`, so they are not counted here.
    pub const NUM_CORE_BUILTINS: u32 = 75;

    pub fn new(name: String) -> Self {
        Self::with_core_funcs(name).0
    }

    /// Build a module with the core builtins registered, also returning their ids.
    pub(super) fn with_core_funcs(name: String) -> (Self, CoreFuncs) {
        let mut module = Self {
            name,
            name_table: NameTable::new(),
            functions: PrimaryMap::new(),
            types: PrimaryMap::new(),
            type_names: HashMap::new(),
            enums: Vec::new(),
            globals: Vec::new(),
            imports: Vec::new(),
            classes: Vec::new(),
            entry_point: None,
            external_imports: BTreeMap::new(),
            external_type_defs: BTreeMap::new(),
            external_function_sigs: BTreeMap::new(),
            runtime_registry: HashMap::new(),
            passage_names: BTreeMap::new(),
            passage_tags: BTreeMap::new(),
            diagnostics: Vec::new(),
            runtime_type_id: None,
            func_index: HashMap::new(),
            type_vars: TypeVarAllocator::new(),
        };
        let core = module.register_core_builtins();
        (module, core)
    }

    /// Register core arithmetic, bitwise, boolean, and string builtins that
    /// all frontends share.  The linear emitter dispatches on exact name
    /// membership to lower each call to a native target-language operator.
    fn register_core_builtins(&mut self) -> CoreFuncs {
        // Helper: binary sig (ty, ty) -> ty.
        let bin = |ty: Type| FunctionSig {
            params: vec![ty.clone(), ty.clone()],
            return_ty: ty,
            ..Default::default()
        };
        // Helper: unary sig (ty,) -> ty.
        let un = |ty: Type| FunctionSig {
            params: vec![ty.clone()],
            return_ty: ty,
            ..Default::default()
        };
        let f64t = Type::Float(64);
        let reg = |m: &mut Self, primitive: Primitive, sig: FunctionSig| -> FuncId {
            m.push_declaration(primitive.name(), sig, Implementation::Primitive(primitive))
        };

        // Arithmetic: add, sub, mul, div, rem — f64 only (no source's f32 arithmetic is
        // representable as a plain f64 operation).
        let add_f64 = reg(self, Primitive::AddF64, bin(f64t.clone()));
        let sub_f64 = reg(self, Primitive::SubF64, bin(f64t.clone()));
        let mul_f64 = reg(self, Primitive::MulF64, bin(f64t.clone()));
        let div_f64 = reg(self, Primitive::DivF64, bin(f64t.clone()));
        let rem_f64 = reg(self, Primitive::RemF64, bin(f64t.clone()));
        // Wrapping 32-bit addition: only called explicitly by name (the
        // arithmetic helpers refuse Int(32) operands).
        reg(self, Primitive::AddI32, bin(Type::Int(32)));
        // Wrapping 32-bit subtraction and multiplication: the two's-complement
        // result modulo 2^32 of two int32 operands (the multiplication is exact
        // in 32 bits, not a double product rounded and then wrapped).
        reg(self, Primitive::SubI32, bin(Type::Int(32)));
        reg(self, Primitive::MulI32, bin(Type::Int(32)));
        // String concatenation
        reg(self, Primitive::ConcatStr, bin(Type::String));

        // Negation: neg — f64
        let neg_f64 = reg(self, Primitive::NegF64, un(f64t.clone()));

        // Boolean
        let not_bool = reg(self, Primitive::NotBool, un(Type::Bool));
        let and_bool = reg(self, Primitive::AndBool, bin(Type::Bool));
        let or_bool = reg(self, Primitive::OrBool, bin(Type::Bool));

        // Bitwise: bitand, bitor, bitxor, shl, shr, lshr — i32 operands only.
        // Float(64) operands are a GML-specific behaviour (bitwise on Reals via
        // implicit ToInt32 coercion).  The GML frontend coerces Float(64) → Int(32)
        // before emitting these ops and coerces the Int(32) result back to Float(64).
        let bitand = reg(self, Primitive::BitandI32, bin(Type::Int(32)));
        let bitor = reg(self, Primitive::BitorI32, bin(Type::Int(32)));
        let bitxor = reg(self, Primitive::BitxorI32, bin(Type::Int(32)));
        let shl = reg(self, Primitive::ShlI32, bin(Type::Int(32)));
        let shr = reg(self, Primitive::ShrI32, bin(Type::Int(32)));
        // Logical (zero-filling) right shift of the 32-bit pattern: the count is
        // the low 5 bits of the right operand and the result is the unsigned
        // 32-bit value, so its type is `UInt(32)` (`-1 lshr 0` is 4294967295).
        let lshr = reg(
            self,
            Primitive::LshrI32,
            FunctionSig {
                params: vec![Type::Int(32), Type::Int(32)],
                return_ty: Type::UInt(32),
                ..Default::default()
            },
        );

        // Bitwise NOT — i32 only (same rationale as above).
        let bitnot = reg(self, Primitive::BitnotI32, un(Type::Int(32)));

        // 64-bit bitwise operations on `Int(64)` operands, exact in the full
        // 64 bits (no ToInt32 narrowing). `shl_i64` takes the count as the
        // low 6 bits of its right operand (two's complement, so a negative
        // count is masked too) and wraps the result to 64 bits.
        reg(self, Primitive::BitandI64, bin(Type::Int(64)));
        reg(self, Primitive::BitorI64, bin(Type::Int(64)));
        reg(self, Primitive::BitxorI64, bin(Type::Int(64)));
        reg(self, Primitive::ShlI64, bin(Type::Int(64)));
        reg(self, Primitive::BitnotI64, un(Type::Int(64)));
        // Arithmetic right shift of a signed 64-bit integer: the sign bit is
        // copied into the vacated bits, and the count is the low 6 bits of the
        // right operand (two's complement, so a negative count is masked too).
        // The result is always in range, so it needs no wrapping.
        reg(self, Primitive::ShrI64, bin(Type::Int(64)));
        // Wrapping 64-bit addition, subtraction and multiplication: the
        // two's-complement result modulo 2^64 of two `Int(64)` operands.
        reg(self, Primitive::AddI64, bin(Type::Int(64)));
        reg(self, Primitive::SubI64, bin(Type::Int(64)));
        reg(self, Primitive::MulI64, bin(Type::Int(64)));
        // Signed 64-bit division, truncating toward zero, wrapped to 64 bits
        // (`i64::MIN / -1` is `i64::MIN`). The divisor must not be zero: the
        // result is not defined, and a bigint division by zero throws.
        reg(self, Primitive::DivI64, bin(Type::Int(64)));
        // Truncation of a finite `Float(64)` toward zero to an `Int(64)`. The
        // caller guarantees that the operand is finite and that its truncation
        // is within the 64-bit signed range; the result for any other operand
        // is not defined (a bigint conversion of one throws).
        reg(
            self,
            Primitive::TruncF64I64,
            FunctionSig {
                params: vec![Type::Float(64)],
                return_ty: Type::Int(64),
                ..Default::default()
            },
        );

        // String primitives. A string is a sequence of units; for a string of
        // ASCII characters only, a unit is a character and every backend agrees
        // on the positions. For any other string what a unit is (a UTF-16 code
        // unit, a byte) is the backend's, so a caller that must not depend on
        // it reads a unit of 128 or more only as "not an ASCII character".
        //
        // `string_length_str(s)` is the number of units of `s`.
        reg(
            self,
            Primitive::StringLengthStr,
            FunctionSig {
                params: vec![Type::String],
                return_ty: Type::Int(32),
                ..Default::default()
            },
        );
        // `string_code_unit_at_str(s, i)` is the code of the unit at position
        // `i` of `s` (the ASCII code for an ASCII character). The position must
        // be in `0..string_length_str(s)`: the result for any other is not
        // defined.
        reg(
            self,
            Primitive::StringCodeUnitAtStr,
            FunctionSig {
                params: vec![Type::String, Type::Int(32)],
                return_ty: Type::Int(32),
                ..Default::default()
            },
        );
        // `string_slice_str(s, start, end)` is the units of `s` from `start` up
        // to, not including, `end`. The positions must satisfy
        // `0 <= start <= end <= string_length_str(s)`: the result for any other
        // is not defined.
        reg(
            self,
            Primitive::StringSliceStr,
            FunctionSig {
                params: vec![Type::String, Type::Int(32), Type::Int(32)],
                return_ty: Type::String,
                ..Default::default()
            },
        );

        // Characters: a character is one Unicode code point, whatever number of
        // units the backend stores it in, so these agree on every backend for
        // every string that is well-formed Unicode.
        //
        // `string_character_count_str(s)` is the number of characters of `s`.
        reg(
            self,
            Primitive::StringCharacterCountStr,
            FunctionSig {
                params: vec![Type::String],
                return_ty: Type::Int(32),
                ..Default::default()
            },
        );
        // `string_character_slice_str(s, start, end)` is the characters of `s`
        // from the one at position `start` (the first is 0) up to, not including,
        // the one at `end`; the positions past the last character hold none.
        // They must satisfy `0 <= start <= end`: the result for any other is not
        // defined.
        reg(
            self,
            Primitive::StringCharacterSliceStr,
            FunctionSig {
                params: vec![Type::String, Type::Int(32), Type::Int(32)],
                return_ty: Type::String,
                ..Default::default()
            },
        );
        // `string_code_point_at_str(s, i)` is the code point of the character
        // that starts at the unit position `i` of `s`. A character must start
        // there: the result for any other position is not defined.
        reg(
            self,
            Primitive::StringCodePointAtStr,
            FunctionSig {
                params: vec![Type::String, Type::Int(32)],
                return_ty: Type::Int(32),
                ..Default::default()
            },
        );
        // `string_from_code_point_i32(c)` is the string of the one character
        // `c`, which must be a Unicode scalar value (`0..=0x10FFFF` without
        // `0xD800..=0xDFFF`): the result for any other is not defined.
        reg(
            self,
            Primitive::StringFromCodePointI32,
            FunctionSig {
                params: vec![Type::Int(32)],
                return_ty: Type::String,
                ..Default::default()
            },
        );
        // `string_index_of_str(s, sub, from)` is the first unit position at or
        // after `from` where `sub` occurs in `s`, -1 when there is none. `from`
        // must be in `0..=string_length_str(s)`; an empty `sub` occurs at `from`.
        reg(
            self,
            Primitive::StringIndexOfStr,
            FunctionSig {
                params: vec![Type::String, Type::String, Type::Int(32)],
                return_ty: Type::Int(32),
                ..Default::default()
            },
        );

        // `round_f64_f32(x)` is `x` rounded to the nearest IEEE 754 single (ties to
        // even), as a double. A sum, difference, product, quotient or square root
        // of singles computed in doubles and rounded by it is the correctly
        // rounded single, so arithmetic in singles needs no other operation.
        reg(self, Primitive::RoundF64F32, un(Type::Float(64)));

        // Conversions between a number and its decimal digits.
        //
        // `format_e_f64(x, fraction_digits)` writes a finite `x >= 0` with
        // `fraction_digits + 1` significant decimal digits, rounded from the
        // exact value of `x`, a tie (the exact value halfway between two
        // results) away from zero: the first digit, then `.` and the other
        // `fraction_digits` digits unless there are none, then `e`, the sign of
        // the decimal exponent (`+` or `-`) and the exponent in decimal with no
        // leading zeros (`1.5e+3`, `3e-7`, and `0.00e+0` for 0).
        // `fraction_digits` must be in `0..=100`; the result for any other
        // argument is not defined.
        reg(
            self,
            Primitive::FormatEF64,
            FunctionSig {
                params: vec![Type::Float(64), Type::Int(32)],
                return_ty: Type::String,
                ..Default::default()
            },
        );
        // `format_f_f64(x, fraction_digits)` writes a finite `x` with
        // `0 <= x < 10^21` as its integer digits (`0` when it has none), then,
        // unless `fraction_digits` is 0, `.` and that many digits, rounded from the
        // exact value of `x`, a tie away from zero (`2.5` with 0 is `3`).
        // `fraction_digits` must be in `0..=100`; the result for any other
        // argument is not defined.
        reg(
            self,
            Primitive::FormatFF64,
            FunctionSig {
                params: vec![Type::Float(64), Type::Int(32)],
                return_ty: Type::String,
                ..Default::default()
            },
        );
        // `parse_f64_str(s)` is the `Float(64)` nearest to the decimal number
        // `s` (ties to even; infinity beyond the range, 0 below it). `s` must be
        // digits, optionally a `.` and digits (`1`, `1.`, `1.5`, `.5`; at least
        // one digit), optionally followed by `e` or `E`, an optional sign and
        // digits (`1e5`, `1.5E-3`); the result for any other string is not
        // defined.
        reg(
            self,
            Primitive::ParseF64Str,
            FunctionSig {
                params: vec![Type::String],
                return_ty: Type::Float(64),
                ..Default::default()
            },
        );

        // Math: single-argument f64 → f64.
        for op in [
            Primitive::SinF64,
            Primitive::CosF64,
            Primitive::TanF64,
            Primitive::AsinF64,
            Primitive::AcosF64,
            Primitive::AtanF64,
            Primitive::SqrtF64,
            Primitive::ExpF64,
            Primitive::LnF64,
            Primitive::Log2F64,
            Primitive::Log10F64,
            Primitive::AbsF64,
            Primitive::FloorF64,
            Primitive::CeilF64,
            Primitive::TruncF64,
            Primitive::SignF64,
        ] {
            reg(self, op, un(Type::Float(64)));
        }

        // Math: two-argument (f64, f64) → f64.
        for op in [
            Primitive::Atan2F64,
            Primitive::PowF64,
            Primitive::HypotF64,
            Primitive::MinF64,
            Primitive::MaxF64,
        ] {
            reg(self, op, bin(Type::Float(64)));
        }

        // string_split: (String, String) -> Array(String)  [s, sep]
        reg(
            self,
            Primitive::StringSplitStr,
            FunctionSig {
                params: vec![Type::String, Type::String],
                return_ty: Type::Array(Box::new(Type::String)),
                ..Default::default()
            },
        );
        // array_length: (Array(Value)) -> Float(64)
        reg(
            self,
            Primitive::ArrayLengthArr,
            FunctionSig {
                params: vec![Type::Array(Box::new(Type::Value))],
                return_ty: Type::Float(64),
                ..Default::default()
            },
        );
        // array_contains: (Array(Value), Value) -> Bool
        reg(
            self,
            Primitive::ArrayContainsArr,
            FunctionSig {
                params: vec![Type::Array(Box::new(Type::Value)), Type::Value],
                return_ty: Type::Bool,
                ..Default::default()
            },
        );
        // string_join_arr: (Array(String), String) -> String  — emit as arr.join(sep)
        reg(
            self,
            Primitive::StringJoinArr,
            FunctionSig {
                params: vec![Type::Array(Box::new(Type::String)), Type::String],
                return_ty: Type::String,
                ..Default::default()
            },
        );
        // select: (Bool, Value, Value) -> Value  — emit as cond ? on_true : on_false
        let select = reg(
            self,
            Primitive::Select,
            FunctionSig {
                params: vec![Type::Bool, Type::Value, Type::Value],
                return_ty: Type::Value,
                ..Default::default()
            },
        );

        // Comparison: cmp_eq, cmp_ne, cmp_lt, cmp_le, cmp_ge, cmp_gt
        // Parameters are (Value, Value) → Bool so the signature accepts
        // any comparable value without constraining the operand types.
        let cmp_sig = || FunctionSig {
            params: vec![Type::Value, Type::Value],
            return_ty: Type::Bool,
            ..Default::default()
        };
        let cmp_eq = reg(self, Primitive::CmpEq, cmp_sig());
        let cmp_ne = reg(self, Primitive::CmpNe, cmp_sig());
        let cmp_lt = reg(self, Primitive::CmpLt, cmp_sig());
        let cmp_le = reg(self, Primitive::CmpLe, cmp_sig());
        let cmp_ge = reg(self, Primitive::CmpGe, cmp_sig());
        let cmp_gt = reg(self, Primitive::CmpGt, cmp_sig());

        CoreFuncs {
            add_f64,
            sub_f64,
            mul_f64,
            div_f64,
            rem_f64,
            neg_f64,
            not_bool,
            and_bool,
            or_bool,
            bitand,
            bitor,
            bitxor,
            shl,
            shr,
            lshr,
            bitnot,
            select,
            cmp_eq,
            cmp_ne,
            cmp_lt,
            cmp_le,
            cmp_ge,
            cmp_gt,
        }
    }

    /// Register a runtime/builtin function (e.g. `"add_f64"`).
    ///
    /// Creates a stub `Function` with the given name and signature and an
    /// empty entry block (`Terminator::Return(None)`), pushes it into
    /// `module.functions` and `name_table.func_names`, and records the
    /// name → `FuncId` mapping in `runtime_registry`.
    ///
    /// Frontends call this before translation to declare typed arithmetic,
    /// logic, and stdlib builtins they will emit as `Op::Call`.
    ///
    /// The linear emitter dispatches on the core primitives to emit the corresponding target-language operator
    /// rather than a function call.
    ///
    /// # Errors
    /// Returns [`CoreError::Project`](crate::error::CoreError::Project) if
    /// `name` is already in the runtime registry (as a function or an alias);
    /// the existing registration is left untouched.
    pub fn register_runtime(
        &mut self,
        name: impl Into<String>,
        sig: FunctionSig,
    ) -> Result<FuncId, crate::error::CoreError> {
        let name = name.into();
        if self.runtime_registry.contains_key(&name) {
            return Err(crate::error::CoreError::Project(format!(
                "register_runtime: '{name}' is already registered"
            )));
        }
        self.sync_func_index();
        if self.func_index.contains_key(&name) {
            return Err(crate::error::CoreError::Project(format!(
                "register_runtime: '{name}' is already defined as a function"
            )));
        }
        Ok(self.push_declaration(name, sig, Implementation::External))
    }

    /// Push a declaration without checking the registry for a duplicate.
    ///
    /// Only for [`Module::register_core_builtins`], which registers distinct
    /// literal names into an empty registry (the `core_builtin_count` test
    /// asserts every one of them landed); every other caller goes through
    /// [`Module::register_runtime`].
    fn push_declaration(
        &mut self,
        name: impl Into<String>,
        sig: FunctionSig,
        implementation: Implementation,
    ) -> FuncId {
        let name = name.into();
        let entry_block = Block {
            params: Vec::new(),
            insts: Vec::new(),
            terminator: Terminator::Return(None),
        };
        let mut blocks: crate::entity::PrimaryMap<BlockId, Block> =
            crate::entity::PrimaryMap::new();
        let entry = blocks.push(entry_block);
        let func = Function {
            name: name.clone(),
            sig,
            visibility: Visibility::Public,
            namespace: Vec::new(),
            class: None,
            method_kind: MethodKind::Free,
            blocks,
            insts: crate::entity::PrimaryMap::new(),
            value_types: crate::entity::PrimaryMap::new(),
            entry,
            coroutine: None,
            value_names: HashMap::new(),
            capture_params: Vec::new(),
            implementation,
            inline_hint: InlineHint::Default,
        };
        let id = self.push_function_unchecked(func);
        self.runtime_registry.insert(name, id);
        id
    }

    /// Attach an IR body to a runtime stub previously created by
    /// [`register_runtime`].
    ///
    /// Builds a full `Function` with a [`FunctionBuilder`] pre-loaded with this
    /// module's runtime registry (so `call_named` and the arithmetic helpers
    /// resolve), calls `build` to populate it, then copies the resulting
    /// `blocks`, `insts`, `value_types`, and `entry` into the stub in-place and
    /// sets `inline_hint = InlineHint::Always`.  The stub's `name`, `sig`,
    /// `visibility`, and registry entry are left untouched.
    ///
    /// This is the required mechanism for frontend runtime-library bodies:
    /// each frontend defines its runtime library in IR once and every backend
    /// emits it, avoiding M×N reimplementations.
    ///
    /// [`register_runtime`]: Module::register_runtime
    /// [`FunctionBuilder`]: super::builder::FunctionBuilder
    ///
    /// # Errors
    /// Returns [`CoreError::Project`] if `name` is not in the runtime registry
    /// (the stub must be registered before its body is attached), or whatever
    /// error `build` returns.
    pub fn attach_runtime_body<F>(
        &mut self,
        name: &str,
        params: &[Type],
        return_ty: Type,
        build: F,
    ) -> Result<(), crate::error::CoreError>
    where
        F: FnOnce(&mut super::builder::FunctionBuilder) -> Result<(), crate::error::CoreError>,
    {
        self.attach_runtime_body_hinted(name, params, return_ty, InlineHint::Always, build)
    }

    /// [`attach_runtime_body`] for a function that is emitted once as a shared
    /// runtime function and called, never inlined (`InlineHint::Never`): for
    /// bodies too large to repeat at every call site.
    ///
    /// [`attach_runtime_body`]: Module::attach_runtime_body
    pub fn attach_shared_runtime_body<F>(
        &mut self,
        name: &str,
        params: &[Type],
        return_ty: Type,
        build: F,
    ) -> Result<(), crate::error::CoreError>
    where
        F: FnOnce(&mut super::builder::FunctionBuilder) -> Result<(), crate::error::CoreError>,
    {
        self.attach_runtime_body_hinted(name, params, return_ty, InlineHint::Never, build)
    }

    fn attach_runtime_body_hinted<F>(
        &mut self,
        name: &str,
        params: &[Type],
        return_ty: Type,
        hint: InlineHint,
        build: F,
    ) -> Result<(), crate::error::CoreError>
    where
        F: FnOnce(&mut super::builder::FunctionBuilder) -> Result<(), crate::error::CoreError>,
    {
        let fid = self.lookup_runtime(name).ok_or_else(|| {
            crate::error::CoreError::Project(format!(
                "attach_runtime_body: '{name}' not in runtime registry"
            ))
        })?;
        let sig = FunctionSig {
            params: params.to_vec(),
            return_ty,
            defaults: vec![],
            has_rest_param: false,
        };
        let mut b =
            super::builder::FunctionBuilder::new(name, sig, Visibility::Public, &self.type_vars);
        b.set_registry(self.runtime_registry.clone());
        build(&mut b)?;
        let built = b.build();
        let stub = &mut self.functions[fid];
        stub.blocks = built.blocks;
        stub.insts = built.insts;
        stub.value_types = built.value_types;
        stub.entry = built.entry;
        stub.implementation = Implementation::Body;
        stub.inline_hint = hint;
        Ok(())
    }

    /// Register an alias name for an already-registered runtime function.
    ///
    /// Inserts `alias → fid` into the runtime registry without creating a new
    /// `Function` entry.  Use this for alternate spellings of the same function
    /// (e.g. `color_get_red` → same `FuncId` as `colour_get_red`).
    ///
    /// # Errors
    /// Returns [`CoreError::Project`](crate::error::CoreError::Project) if
    /// `alias` is already registered for a different function.
    pub fn register_alias(
        &mut self,
        alias: impl Into<String>,
        fid: FuncId,
    ) -> Result<(), crate::error::CoreError> {
        let alias = alias.into();
        match self.runtime_registry.get(&alias) {
            Some(&prev) if prev != fid => Err(crate::error::CoreError::Project(format!(
                "register_alias: '{alias}' is already registered for a different function"
            ))),
            Some(_) => Ok(()),
            None => {
                self.runtime_registry.insert(alias, fid);
                Ok(())
            }
        }
    }

    /// Look up the `FuncId` of a previously registered runtime function.
    ///
    /// Returns `None` if no runtime function with this name has been registered.
    pub fn lookup_runtime(&self, name: &str) -> Option<FuncId> {
        self.runtime_registry.get(name).copied()
    }

    /// Return an untyped placeholder for use by frontends that do not know a
    /// value's type. Each call returns a distinct variable, drawn from the
    /// module's [`TypeVarAllocator`]; it must not survive
    /// the pipeline (RC0006). Distinct from [`Type::Value`], the honest type of a genuinely-dynamic
    /// value, which is concrete and pre-binds.
    pub fn fresh_var(&self) -> Type {
        self.type_vars.fresh_var()
    }
}

/// The `FuncId`s of the core builtins the builder's arithmetic, bitwise,
/// boolean, comparison and select helpers emit.
///
/// Core registers these unconditionally and in a fixed order in every
/// [`Module`], so the ids are the same in every module. They are captured at
/// registration, so there is no name lookup that could miss.
#[derive(Debug, Clone, Copy)]
pub(super) struct CoreFuncs {
    pub add_f64: FuncId,
    pub sub_f64: FuncId,
    pub mul_f64: FuncId,
    pub div_f64: FuncId,
    pub rem_f64: FuncId,
    pub neg_f64: FuncId,
    pub not_bool: FuncId,
    pub and_bool: FuncId,
    pub or_bool: FuncId,
    pub bitand: FuncId,
    pub bitor: FuncId,
    pub bitxor: FuncId,
    pub shl: FuncId,
    pub shr: FuncId,
    pub lshr: FuncId,
    pub bitnot: FuncId,
    pub select: FuncId,
    pub cmp_eq: FuncId,
    pub cmp_ne: FuncId,
    pub cmp_lt: FuncId,
    pub cmp_le: FuncId,
    pub cmp_ge: FuncId,
    pub cmp_gt: FuncId,
}
