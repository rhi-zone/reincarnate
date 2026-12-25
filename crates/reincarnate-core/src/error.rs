use std::path::PathBuf;

/// Core error type for the reincarnate framework.
#[derive(Debug, thiserror::Error)]
pub enum CoreError {
    #[error("parse error in {file}: {message}")]
    Parse { file: PathBuf, message: String },

    #[error("translation error in {file}: {message}")]
    Translate { file: PathBuf, message: String },

    #[error("unresolved import: {module}::{name}")]
    UnresolvedImport { module: String, name: String },

    #[error("project error: {0}")]
    Project(String),

    #[error(
        "inference left {} location(s) unresolved; refusing to emit:\n  {}",
        .locations.len(),
        .locations.join("\n  ")
    )]
    UnresolvedInference { locations: Vec<String> },

    #[error(
        "in `{function}`: values named `{name}` share one variable but have different types ({types})"
    )]
    ConflictingNameTypes {
        function: String,
        name: String,
        types: String,
    },

    #[error("in `{function}`: cannot lower: {message}")]
    UnsupportedLowering { function: String, message: String },

    #[error("in `{function}`: call to `{name}` has no entry in the function registry")]
    UnresolvedBuiltin { function: String, name: String },

    #[error("in `{function}`: `{op}` has no core builtin for operand type {ty}")]
    UnsupportedOperandType {
        function: String,
        op: String,
        ty: String,
    },

    #[error(
        "in `{function}`: {edge} to {target} passes {args} argument(s) but the block has {params} parameter(s)"
    )]
    BranchArgCountMismatch {
        function: String,
        edge: String,
        target: String,
        args: usize,
        params: usize,
    },

    #[error(
        "module `{module}` is ill-typed in {} place(s); refusing to emit:\n  {}",
        .refusals.len(),
        .refusals.iter().map(ToString::to_string).collect::<Vec<_>>().join("\n  ")
    )]
    IllTyped {
        module: String,
        refusals: Vec<crate::typecheck::Refusal>,
    },

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),
}
