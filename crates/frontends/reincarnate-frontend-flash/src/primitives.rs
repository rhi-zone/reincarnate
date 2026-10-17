//! Backend primitives the AVM2 translation calls: functions with no IR body
//! that each backend lowers to its native construct.
//!
//! Each one is an ECMAScript abstract operation applied to arbitrary values,
//! and each can run user code through `ToPrimitive` (`valueOf`/`toString`), so
//! none can be written in IR: the IR has no `ToPrimitive`. Both parameters are
//! `Value` because either operand may hold any value. Every semantic rule is
//! cited from "Adobe ActionScript Virtual Machine 2 (AVM2) Overview" (the
//! Overview), which defers to ECMA-262 3rd edition (ES3) and adds to it ECMA-357
//! (E4X) behavior for XML and XMLList operands.

use reincarnate_core::error::CoreError;
use reincarnate_core::ir::{FunctionSig, ModuleBuilder, Type};

/// `add_val(a, b) -> Value`: the Overview's `add`: number addition when
/// both are Numbers; otherwise, when either is a String or Date, concatenation
/// of the `ToString` values; otherwise `ToPrimitive` of both and then
/// concatenation if either primitive is a String, else `ToNumber` addition
/// (ES3 11.6.1). The result is a Number or a String, so it is `Value`.
pub const ADD: &str = "add_val";
/// `loose_eq_val(a, b) -> Bool`: abstract equality (Overview `equals`,
/// `ifeq`; ES3 11.9.3, extended by ECMA-357 11.5.1 for XML).
pub const LOOSE_EQ: &str = "loose_eq_val";
/// `loose_ne_val(a, b) -> Bool`: the negation of [`LOOSE_EQ`] (Overview `ifne`:
/// jump "if the result of the comparison is false").
pub const LOOSE_NE: &str = "loose_ne_val";
/// `strict_eq_val(a, b) -> Bool`: strict equality (Overview `strictequals`;
/// ES3 11.9.6).
pub const STRICT_EQ: &str = "strict_eq_val";
/// `strict_ne_val(a, b) -> Bool`: the negation of [`STRICT_EQ`] (Overview
/// `ifstrictne`: jump "if the result of the comparison is false").
pub const STRICT_NE: &str = "strict_ne_val";
/// `lt_val(a, b) -> Bool`: `a < b` by the abstract relational comparison
/// (ES3 11.8.5), true only when that comparison yields true (Overview
/// `lessthan`).
pub const LT: &str = "lt_val";
/// `le_val(a, b) -> Bool`: true when `b < a` yields false, so false when it
/// yields undefined (Overview `lessequals`).
pub const LE: &str = "le_val";
/// `gt_val(a, b) -> Bool`: true only when `b < a` yields true (Overview
/// `greaterthan`).
pub const GT: &str = "gt_val";
/// `ge_val(a, b) -> Bool`: true when `a < b` yields false, so false when it
/// yields undefined (Overview `greaterequals`).
pub const GE: &str = "ge_val";

/// Register the primitives on a module under construction.
pub fn register_primitives(mb: &mut ModuleBuilder) -> Result<(), CoreError> {
    let sig = |return_ty: Type| FunctionSig {
        params: vec![Type::Value, Type::Value],
        return_ty,
        ..Default::default()
    };
    mb.register_runtime(ADD, sig(Type::Value))?;
    for name in [LOOSE_EQ, LOOSE_NE, STRICT_EQ, STRICT_NE, LT, LE, GT, GE] {
        mb.register_runtime(name, sig(Type::Bool))?;
    }
    Ok(())
}
