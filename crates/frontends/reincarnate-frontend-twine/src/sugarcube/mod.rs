//! SugarCube story format parser and IR lowering.
//!
//! SugarCube (v2.x) uses a macro DSL with `<<macro>>` syntax, TwineScript
//! expressions (a JS superset with `is`, `isnot`, `to`, `not` keywords),
//! and `[[link|passage]]` shorthand navigation.

pub mod ast;
pub mod macros;
pub mod parser;
pub mod preprocess;
pub mod translate;
mod types;

use ast::PassageAst;

/// Parse a SugarCube passage source string into an AST.
///
/// Errors are accumulated in `PassageAst.errors` rather than aborting —
/// a single broken passage must not prevent parsing the other 9,999.
pub fn parse_passage(source: &str) -> PassageAst {
    parser::parse(source)
}

/// Name of the `instanceof` backend primitive.
pub(crate) const INSTANCEOF: &str = "instanceof_val";

/// Register the backend primitives SugarCube translation calls: functions with no
/// IR body that each backend lowers to its native construct.
///
/// - `instanceof_val(value, constructor) -> Bool`: JavaScript `value instanceof
///   constructor` — `constructor[Symbol.hasInstance]` when present, otherwise the
///   prototype-chain test, and a TypeError at runtime when `constructor` is not
///   callable. Both operands are dynamic in the source (any value may appear on
///   either side), so both parameters are `Value`.
pub fn register_primitives(
    mb: &mut reincarnate_core::ir::ModuleBuilder,
) -> Result<(), reincarnate_core::error::CoreError> {
    use reincarnate_core::ir::{FunctionSig, Type};
    mb.register_runtime(
        INSTANCEOF,
        FunctionSig {
            params: vec![Type::Value, Type::Value],
            return_ty: Type::Bool,
            ..Default::default()
        },
    )?;
    Ok(())
}
