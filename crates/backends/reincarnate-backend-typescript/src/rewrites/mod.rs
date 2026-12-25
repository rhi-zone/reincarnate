//! Engine-specific rewrite modules.
//!
//! GameMaker only: its instance access, `with` and `new` are calls of runtime
//! functions that the runtime does not implement, which `gamemaker` turns into
//! native JS constructs. It runs when the runtime config is GameMaker's.

pub mod gamemaker;

use reincarnate_core::error::CoreError;

use crate::js_ast::JsExpr;

/// Pop an argument from a runtime call's argument list.
/// Fails with a descriptive error if the list is empty.
pub(crate) fn take_arg(args: &mut Vec<JsExpr>, call_name: &str) -> Result<JsExpr, CoreError> {
    args.pop().ok_or_else(|| {
        CoreError::Project(format!(
            "{call_name}: argument list exhausted (no more arguments to pop)"
        ))
    })
}
