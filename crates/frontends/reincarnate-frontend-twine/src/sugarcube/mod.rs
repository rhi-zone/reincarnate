//! SugarCube story format parser and IR lowering.
//!
//! SugarCube (v2.x) uses a macro DSL with `<<macro>>` syntax, TwineScript
//! expressions (a JS superset with `is`, `isnot`, `to`, `not` keywords),
//! and `[[link|passage]]` shorthand navigation.

pub mod ast;
pub mod macros;
pub mod parser;
pub mod preprocess;
mod runtime_fns;
pub mod translate;
mod types;

use ast::PassageAst;

/// Parse the source of a passage of SugarCube `version` (`2.36.1`) into an AST.
///
/// Errors are accumulated in `PassageAst.errors` rather than aborting —
/// a single broken passage must not prevent parsing the other 9,999.
pub fn parse_passage(source: &str, version: &str) -> PassageAst {
    parser::parse(source, parser::Dialect::of_version(version))
}
