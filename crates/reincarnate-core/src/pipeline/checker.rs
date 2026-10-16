use std::path::PathBuf;

use crate::error::CoreError;

/// A single diagnostic from a language-level type checker.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Diagnostic {
    pub file: String,
    pub line: u32,
    pub col: u32,
    pub code: DiagnosticCode,
    pub severity: Severity,
    pub message: String,
}

/// Diagnostic code — either a pipeline-internal code or an external checker code.
#[derive(Debug, Clone, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum DiagnosticCode {
    /// Reincarnate pipeline diagnostic.
    Rc(RcDiagnostic),
    /// External checker code (e.g. "TS2304" from tsc).
    External(String),
}

impl std::fmt::Display for DiagnosticCode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DiagnosticCode::Rc(rc) => write!(f, "{rc}"),
            DiagnosticCode::External(s) => write!(f, "{s}"),
        }
    }
}

/// Pipeline-internal diagnostic codes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum RcDiagnostic {
    /// Duplicate case value in switch or sequential if-chain.
    DuplicateCase,
    /// Duplicate key in object literal.
    DuplicateObjectKey,
    /// Function in `function_modules` without a `function_signatures` entry.
    MissingFunctionSignature,
    /// Global variable has conflicting concrete write-site types.
    ///
    /// Currently never emitted: the write-site inference that produced it was
    /// replaced by the HM solver in 485325d5, which does not report conflicts
    /// (it silently rebinds the conflicting var to `Type::Value`; see TODO.md).
    WriteConflict,

    // -- Inference failure diagnostics (RC1xxx) --------------------------------
    /// A `Type::Value` value whose arena var was never bound. Currently
    /// unreachable: `collect_function` pre-binds every `Value`-typed value's var
    /// to `Value`, so the solver's Step 8 never sees an unbound one.
    InferenceNoConstraints,
    /// Two or more concrete types were unified and conflicted.
    ///
    /// Currently never emitted (emission removed in 7d2ea71f); `unify`
    /// rebinds conflicts to `Type::Value` without a diagnostic.
    InferenceConflict,
    /// A HasField or Callable constraint couldn't resolve because the
    /// object/callee type never became concrete. Currently never emitted.
    InferenceUnresolvedDeferred,
    /// A function parameter has no call sites providing type info.
    /// Currently never emitted.
    InferenceNoCallers,
    /// Emitted by the solver's Step 8 for every value whose type is
    /// `Type::Value` after solving (excluding Alloc/Load results), which
    /// includes values the frontend declared `Value` (genuinely dynamic).
    InferenceInheritedUnknown,

    /// A call to a stub function survived all transforms — the stub's argument
    /// types could not be inferred, so overload selection could not replace it.
    CalledStub,

    /// A `Type::InferVar` (HM solver unification variable) was found in
    /// `func.value_types`, `func.sig`, or `module.types` after inference
    /// completed. InferVars must never persist past the inference phase —
    /// their presence means inference could not resolve that location.
    EscapedTypeVar,
}

impl std::fmt::Display for RcDiagnostic {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let code = match self {
            RcDiagnostic::DuplicateCase => "RC0001",
            RcDiagnostic::DuplicateObjectKey => "RC0002",
            RcDiagnostic::MissingFunctionSignature => "RC0003",
            RcDiagnostic::WriteConflict => "RC0004",
            RcDiagnostic::InferenceNoConstraints => "RC1001",
            RcDiagnostic::InferenceConflict => "RC1002",
            RcDiagnostic::InferenceUnresolvedDeferred => "RC1003",
            RcDiagnostic::InferenceNoCallers => "RC1004",
            RcDiagnostic::InferenceInheritedUnknown => "RC1005",
            RcDiagnostic::CalledStub => "RC0005",
            RcDiagnostic::EscapedTypeVar => "RC0006",
        };
        write!(f, "{code}")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum Severity {
    Error,
    Warning,
}

/// Input to a checker — the output directory to typecheck.
pub struct CheckerInput {
    pub output_dir: PathBuf,
}

/// Output from a checker.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct CheckerOutput {
    pub diagnostics: Vec<Diagnostic>,
    pub summary: CheckSummary,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct CheckSummary {
    pub output_dir: String,
    pub total_errors: usize,
    pub total_warnings: usize,
    /// Error codes sorted by count descending.
    pub by_code: Vec<(DiagnosticCode, usize)>,
    /// Unique messages sorted by count descending: (message, code, count).
    #[serde(default)]
    pub by_message: Vec<(String, DiagnosticCode, usize)>,
}

/// Checker trait — validates emitted code using an external type checker.
pub trait Checker {
    fn name(&self) -> &str;
    fn check(&self, input: CheckerInput) -> Result<CheckerOutput, CoreError>;
}
