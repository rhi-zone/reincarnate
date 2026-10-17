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

    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    #[error("JSON error: {0}")]
    Json(#[from] serde_json::Error),
}
