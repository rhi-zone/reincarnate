//! Harlowe story format parser and IR lowering.
//!
//! Harlowe uses a hook-based macro syntax with `(macro:)` calls and
//! `[hook]` content blocks. Its expression language is distinct from
//! JavaScript — it uses `is`, `is not`, `contains`, `is in`, etc.

pub mod ast;
pub mod expr;
mod html;
pub mod lexer;
pub mod macros;
mod markup;
pub mod parser;
mod runtime_fns;
pub mod translate;

use ast::PassageAst;

/// The version of the Harlowe story format a story was made with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct FormatVersion {
    major: u32,
    minor: u32,
    patch: u32,
}

impl FormatVersion {
    pub const fn new(major: u32, minor: u32, patch: u32) -> Self {
        Self {
            major,
            minor,
            patch,
        }
    }

    /// Parse the `format-version` of a story, such as `3.3.5`.
    pub fn parse(version: &str) -> Option<Self> {
        let mut parts = version.split('.').map(|part| part.parse().ok());
        let version = Self::new(parts.next()??, parts.next()??, parts.next()??);
        parts.next().is_none().then_some(version)
    }
}

/// Parse a single passage of a story made with `version` of Harlowe into an AST.
pub fn parse_passage(source: &str, version: FormatVersion) -> PassageAst {
    parser::parse(source, version)
}
