use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::pipeline::checker::{Diagnostic, DiagnosticCode, RcDiagnostic, Severity};

use super::EngineOrigin;

/// Describes an engine-specific runtime package.
///
/// Loaded from `runtime.json` inside the runtime source directory.
/// The backend uses this to generate imports and scaffold code
/// without hardcoding engine-specific paths.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuntimeConfig {
    /// The engine whose games this runtime runs.
    pub engine: EngineOrigin,
    /// How the external functions of the IR are called in this runtime, by
    /// the name of the declared function. A function that is neither here nor
    /// in `function_modules` has no implementation, and a program that calls it
    /// is refused.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub function_bindings: BTreeMap<String, FunctionBinding>,
    /// Scaffold configuration for the main entry point file.
    pub scaffold: ScaffoldConfig,
    /// Per-class-file imports (e.g. class registration helpers).
    /// When `None`, no class preamble is emitted.
    #[serde(default)]
    pub class_preamble: Option<ImportGroup>,
    /// External type definitions (runtime-provided classes/interfaces).
    /// Keyed by short type name (e.g. `"DisplayObject"`).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub type_definitions: BTreeMap<String, ExternalTypeDef>,
    /// External function signatures (free functions, not methods on types).
    /// Keyed by function name (e.g. `"irandom_range"`).
    /// Used by transforms to infer return types for calls to runtime-provided
    /// functions that aren't methods on any class.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub function_signatures: BTreeMap<String, ExternalMethodSig>,
    /// Per-module export lists for import validation.
    /// Maps module path (e.g. `"flash/display"`) to the names it exports.
    /// Used to reject generated imports that reference names a module does not export.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub module_exports: BTreeMap<String, Vec<String>>,
    /// Maps runtime-provided free functions to their module paths.
    /// Used by the emitter to generate import statements for `Call` ops
    /// that reference runtime stdlib functions (e.g. `floor` → `gamemaker/math`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub function_modules: Vec<ImportGroup>,
    /// The type of the runtime object, for a runtime whose type the frontend
    /// does not declare as an external import.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub runtime_type: Option<RuntimeType>,
}

impl RuntimeConfig {
    /// Validate internal consistency, returning all diagnostics found.
    ///
    /// Uses the pipeline diagnostic system so callers can aggregate these
    /// with other diagnostics and present them uniformly.
    pub fn validate(&self) -> Vec<Diagnostic> {
        let mut diagnostics = Vec::new();

        for group in &self.function_modules {
            for name in &group.names {
                if !self.function_signatures.contains_key(name) {
                    diagnostics.push(Diagnostic {
                        file: "runtime.json".to_string(),
                        line: 0,
                        col: 0,
                        code: DiagnosticCode::Rc(RcDiagnostic::MissingFunctionSignature),
                        severity: Severity::Error,
                        message: format!(
                            "function `{name}` is in function_modules but has no \
                             function_signatures entry (type inference will be incomplete)"
                        ),
                    });
                }
            }
        }

        diagnostics
    }
}

/// Where a runtime implements an external function. The backend writes the call
/// around these names and refuses one that is not an identifier.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FunctionBinding {
    /// A method of the first argument, called with the rest: the names lead
    /// from that argument to it (`["Output", "text"]` is
    /// `arg0.Output.text(...)`).
    Method(Vec<String>),
    /// A function of the target's global scope: the names lead from that scope
    /// to it (`["Math", "round"]`).
    Global(Vec<String>),
}

/// The type of the runtime object that emitted code is handed, e.g.
/// `{ "name": "GameRuntime", "path": "gamemaker/runtime" }`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuntimeType {
    /// Type name (e.g. `"GameRuntime"`).
    pub name: String,
    /// Module path relative to runtime root (e.g. `"gamemaker/runtime"`).
    pub path: String,
}

/// Configuration for the generated entry point (`main.ts`).
///
/// It holds names and paths, never target-language code: the backend writes the
/// code around them and refuses a name that is not an identifier.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ScaffoldConfig {
    /// Additional imports for the entry point file.
    #[serde(default)]
    pub imports: Vec<ImportGroup>,
    /// The entry point of a project that the runtime starts with a call, in
    /// place of the standard `requestAnimationFrame` loop.
    #[serde(default)]
    pub entry: Option<EntryConfig>,
    /// npm dependencies to include in the generated package.json.
    /// e.g. `{ "jquery": "^3.7.0" }`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub dependencies: BTreeMap<String, String>,
    /// npm devDependencies to include in the generated package.json.
    /// e.g. `{ "@types/jquery": "^3.5.0" }`.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub dev_dependencies: BTreeMap<String, String>,
}

/// A runtime that is started by creating it with an imported factory function
/// and calling one of its methods: `const _rt = factory(); _rt.method(args);`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EntryConfig {
    /// The imported function that creates the runtime (e.g.
    /// `"createSugarCubeRuntime"`).
    pub factory: String,
    /// The method of the runtime that starts the project (e.g. `"start"`).
    pub method: String,
    /// The arguments of that method, in order.
    #[serde(default)]
    pub args: Vec<EntryArg>,
}

/// A value the backend knows about the project, passed to the start method.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EntryArg {
    /// An array of all emitted class names.
    Classes,
    /// The map from passage display names to their functions.
    Passages,
    /// The map from passage display names to their tags.
    PassageTags,
    /// The display name of the start passage, as a string.
    StartPassage,
    /// The name of the class of the `ConstructClass` entry point.
    RootClass,
}

/// A group of named imports from a single path.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImportGroup {
    pub names: Vec<String>,
    pub path: String,
    /// When `true`, these functions are stateful (close over mutable runtime state)
    /// and should be destructured from the runtime instance instead of imported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stateful: Option<bool>,
}

/// Describes an external (runtime-provided) type's members.
///
/// Used by transforms to continue type inference through external types
/// (e.g. `DisplayObject.visible → Bool`) and by the backend to validate
/// member accesses against known runtime APIs.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExternalTypeDef {
    /// Parent type name, if any (e.g. `"EventDispatcher"` for `DisplayObject`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extends: Option<String>,
    /// When true, instances may have arbitrary dynamic fields beyond those
    /// listed in `fields`/`methods`. Suppresses "has no member" warnings.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub open: bool,
    /// Instance fields: field name → type notation string.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub fields: BTreeMap<String, String>,
    /// Instance methods: method name → signature.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub methods: BTreeMap<String, ExternalMethodSig>,
}

/// Signature of an external method.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ExternalMethodSig {
    /// Parameter types as type notation strings.
    #[serde(default)]
    pub params: Vec<String>,
    /// Return type as a type notation string.
    pub returns: String,
}
