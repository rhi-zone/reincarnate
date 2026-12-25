//! IR bodies of GML functions whose arguments and result are numbers and strings and that read no
//! state of the game, written from what the real runners return.
//!
//! The source of every rule here is the `fn.` rows of
//! `docs/gamemaker-runner-probes/results/*.functions.tsv` (`docs/gamemaker-runner-probes.md`,
//! "Functions of numbers and strings"); the checker (`translate/function_results.rs`) compares each
//! body, emitted, with every row. The runners differ, so a body is attached for the runner the input
//! belongs to ([`MeasuredRunner`]), and only for a runner that was run. A function whose behavior there is
//! not known, or not one the IR can express, keeps no body and a program that calls it is refused.
//!
//! What these bodies do not reproduce, because the runners' result is not a function of the
//! arguments or is not a value the IR has:
//!
//! - **A character above U+FFFF on bytecode 15 and 16.** Those runners decode UTF-8 sequences of four
//!   bytes as if they had three, and read past the end of a string that ends in one. The bodies treat
//!   it as one character, as the bytecode 17 runners do.
//! - **`string_copy` from a position after the end, on bytecode 16 and Linux bytecode 15**, which
//!   returns the memory after the string. The body returns `""`.
//! - **A result that is not UTF-8** (`chr` of a number that is not a character), for which U+FFFD
//!   stands.
//! - **Arguments that stop the runner**: `string_copy` from 2^31 - 1 (bytecode 15 and 16) and
//!   `string_format` of a number or width with hundreds of digits.
//! - **The sign of a NaN**, which `string_format` prints and the IR does not carry.

use datawin::RuntimeVersion;
use reincarnate_core::error::CoreError;
use reincarnate_core::ir::inst::CmpKind;
use reincarnate_core::ir::module::Module;
use reincarnate_core::ir::ty::{FunctionSig, Type};
use reincarnate_core::ir::value::ValueId;

use crate::c_library::{
    add_const, branch, call, code_unit_at, concat, eq_const, ge_const, gt_const, guard, in_range,
    lt_const, or_const, slice, string_length, while_loop, Built, B,
};
use crate::translate::runner::{self, Platform, Target};

mod numbers;

const INT: Type = Type::Int(32);
const FLOAT: Type = Type::Float(64);
const STR: Type = Type::String;
const BOOL: Type = Type::Bool;

/// A runner whose functions were run. The input has to establish the exact runtime: a build next to a
/// measured one may differ from it, as 1.0.0.1757 and 1.0.0.1763 do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MeasuredRunner {
    /// Windows, bytecode 15: 1.0.0.466 and 1.0.0.1255.
    Windows15 { build: u32 },
    /// Linux, bytecode 15: 1.0.0.1757 and 1.0.0.1763.
    Linux15 { build: u32 },
    /// Linux, bytecode 16: 1.0.0.1539.
    Linux16,
    /// Windows, bytecode 17: a runtime of [`runner::is_measured_windows_17`].
    Windows17 { runtime: RuntimeVersion },
}

impl MeasuredRunner {
    fn of(target: Target) -> Option<MeasuredRunner> {
        let runtime = target.runtime?;
        let build = match runtime {
            RuntimeVersion {
                major: 1,
                minor: 0,
                release: 0,
                build,
            } => Some(build),
            _ => None,
        };
        match (target.bytecode.0, target.platform?, build) {
            (15, Platform::Windows, Some(build @ (466 | 1255))) => {
                Some(MeasuredRunner::Windows15 { build })
            }
            (15, Platform::Linux, Some(build @ (1757 | 1763))) => {
                Some(MeasuredRunner::Linux15 { build })
            }
            (16, Platform::Linux, Some(1539)) => Some(MeasuredRunner::Linux16),
            (17, Platform::Windows, None) => runner::is_measured_windows_17(runtime)
                .then_some(MeasuredRunner::Windows17 { runtime }),
            _ => None,
        }
    }

    fn is_17(self) -> bool {
        matches!(self, MeasuredRunner::Windows17 { .. })
    }

    /// Whether this is the bytecode 17 runtime `major`.`minor` or a later one.
    fn is_17_from(self, major: u32, minor: u32) -> bool {
        matches!(self, MeasuredRunner::Windows17 { runtime } if (runtime.major, runtime.minor) >= (major, minor))
    }

    /// Whether this is a runtime before 2023: the bytecode 17 ones keep many rules of bytecode 16.
    fn is_before_2023(self) -> bool {
        !self.is_17_from(2023, 1)
    }

    /// Whether this is 2022.1, whose sine, cosine and tangent are many units in the last place from the
    /// exact ones and whose number format rounds 0.5 up; those have no body (TODO.md).
    fn is_2022_1(self) -> bool {
        self.is_17() && !self.is_17_from(2022, 2)
    }

    fn is_linux(self) -> bool {
        matches!(
            self,
            MeasuredRunner::Linux15 { .. } | MeasuredRunner::Linux16
        )
    }

    fn is_windows_15(self) -> bool {
        matches!(self, MeasuredRunner::Windows15 { .. })
    }

    /// Whether a function reads an argument that is a NaN or an infinity as 0.
    fn reads_non_finite_as_zero(self) -> bool {
        matches!(
            self,
            MeasuredRunner::Windows15 { .. } | MeasuredRunner::Linux15 { .. }
        )
    }

    /// Whether a function that computes in doubles also reads a NaN or an infinity as 0.
    fn reads_non_finite_real_as_zero(self) -> bool {
        self.is_466_or_1757()
    }

    /// Whether this is one of the two earliest builds, which share rules the later ones changed.
    fn is_466_or_1757(self) -> bool {
        matches!(
            self,
            MeasuredRunner::Windows15 { build: 466 } | MeasuredRunner::Linux15 { build: 1757 }
        )
    }
}

/// Attach the body of every function of this module whose behavior on the runner of `target` is
/// known.
pub(crate) fn attach(module: &mut Module, target: Target) -> Result<(), CoreError> {
    let Some(runner) = MeasuredRunner::of(target) else {
        return Ok(());
    };
    attach_conversions(module, runner)?;
    attach_rounding(module, runner)?;
    attach_positions(module, runner)?;
    attach_searches(module, runner)?;
    attach_characters(module, runner)?;
    if !runner.is_2022_1() {
        attach_formatting(module, runner)?;
    }
    attach_colors(module, runner)?;
    attach_geometry(module, runner)?;
    attach_filenames(module, runner)?;
    numbers::attach(module, runner)?;
    if runner.is_17() || runner == MeasuredRunner::Linux16 {
        attach_hash_to_newline(module, runner)?;
    }
    if runner.is_17() {
        attach_later_searches(module, runner)?;
        attach_units(module)?;
    }
    Ok(())
}

/// Give the GML function `name`, which is registered, the shared body `build`.
fn body<F>(module: &mut Module, name: &str, params: &[Type], ret: Type, build: F) -> Built<()>
where
    F: FnOnce(B) -> Built<()>,
{
    module.attach_shared_runtime_body(name, params, ret, build)
}

/// As [`body`], inlined where it is called: for one that is an expression.
fn inline_body<F>(
    module: &mut Module,
    name: &str,
    params: &[Type],
    ret: Type,
    build: F,
) -> Built<()>
where
    F: FnOnce(B) -> Built<()>,
{
    module.attach_runtime_body(name, params, ret, build)
}

/// Register `name`, a function only the bodies of this module call, with the shared body `build`.
fn helper<F>(module: &mut Module, name: &str, params: &[Type], ret: Type, build: F) -> Built<()>
where
    F: FnOnce(B) -> Built<()>,
{
    module.register_runtime(
        name,
        FunctionSig {
            params: params.to_vec(),
            return_ty: ret.clone(),
            ..Default::default()
        },
    )?;
    body(module, name, params, ret, build)
}

// ---------------------------------------------------------------------------
// Building blocks
// ---------------------------------------------------------------------------

fn float_op(b: B, name: &str, args: &[ValueId]) -> Built<ValueId> {
    b.try_call_named(name, args, FLOAT)
}

/// `x` rounded to a single.
fn single(b: B, x: ValueId) -> Built<ValueId> {
    float_op(b, "round_f64_f32", &[x])
}

fn single_add(b: B, x: ValueId, y: ValueId) -> Built<ValueId> {
    let sum = b.add(x, y)?;
    single(b, sum)
}

fn single_sub(b: B, x: ValueId, y: ValueId) -> Built<ValueId> {
    let difference = b.sub(x, y)?;
    single(b, difference)
}

fn single_mul(b: B, x: ValueId, y: ValueId) -> Built<ValueId> {
    let product = b.mul(x, y)?;
    single(b, product)
}

fn single_div(b: B, x: ValueId, y: ValueId) -> Built<ValueId> {
    let quotient = b.div(x, y)?;
    single(b, quotient)
}

/// Whether `x` is neither a NaN nor an infinity: only then is `x - x` 0.
fn is_finite(b: B, x: ValueId) -> Built<ValueId> {
    let difference = b.sub(x, x)?;
    let zero = b.const_float(0.0);
    Ok(b.cmp(CmpKind::Eq, difference, zero))
}

/// The smaller of two integers.
fn min_int(b: B, x: ValueId, y: ValueId) -> ValueId {
    let less = b.cmp(CmpKind::Lt, x, y);
    b.select(less, x, y, INT)
}

/// `x`, or 0 when it is negative.
fn at_least_zero(b: B, x: ValueId) -> ValueId {
    let negative = lt_const(b, x, 0);
    let zero = b.const_int(0);
    b.select(negative, zero, x, INT)
}

fn add_int(b: B, x: ValueId, y: ValueId) -> Built<ValueId> {
    call(b, "add_i32", &[x, y], INT)
}

fn sub_int(b: B, x: ValueId, y: ValueId) -> Built<ValueId> {
    call(b, "sub_i32", &[x, y], INT)
}

/// The number argument `x` as the runner converts it to a 32-bit integer.
fn to_int(b: B, x: ValueId) -> Built<ValueId> {
    call(b, "runner_argument_i32", &[x], INT)
}

fn character_count(b: B, s: ValueId) -> Built<ValueId> {
    call(b, "string_character_count_str", &[s], INT)
}

fn characters(b: B, s: ValueId, start: ValueId, end: ValueId) -> Built<ValueId> {
    call(b, "string_character_slice_str", &[s, start, end], STR)
}

fn index_of(b: B, s: ValueId, sub: ValueId, from: ValueId) -> Built<ValueId> {
    call(b, "string_index_of_str", &[s, sub, from], INT)
}

fn is_empty(b: B, s: ValueId) -> ValueId {
    let empty = b.const_string("");
    b.cmp(CmpKind::Eq, s, empty)
}

/// The number of characters of `s` before its unit position `at`.
fn characters_before(b: B, s: ValueId, at: ValueId) -> Built<ValueId> {
    let zero = b.const_int(0);
    let before = slice(b, s, zero, at)?;
    character_count(b, before)
}

// ---------------------------------------------------------------------------
// Conversions of arguments, and rounding
// ---------------------------------------------------------------------------

/// `runner_argument_i32(x)`: a number argument read as a 32-bit integer.
///
/// - Bytecode 15: a NaN and an infinity are 0; a number whose truncation is outside the 32-bit range
///   is -2^31.
/// - Bytecode 16: the same, but a NaN and an infinity are -2^31.
/// - Bytecode 17: the low 32 bits of the truncation, and 0 for a NaN, an infinity and a number outside
///   the 64-bit range (the conversion to 64 bits gives -2^63, whose low 32 bits are 0).
fn attach_conversions(module: &mut Module, runner: MeasuredRunner) -> Built<()> {
    helper(module, "runner_argument_i32", &[FLOAT], INT, |b| {
        let x = b.param(0);
        // A comparison with a NaN is false, so a NaN is out of range.
        let (low, high) = if runner.is_17() {
            (-9223372036854775808.0, 9223372036854775808.0)
        } else {
            (-2147483648.0, 2147483648.0)
        };
        let whole = float_op(b, "trunc_f64", &[x])?;
        let low = b.const_float(low);
        let high = b.const_float(high);
        let at_least = b.cmp(CmpKind::Ge, whole, low);
        let below = b.cmp(CmpKind::Lt, whole, high);
        let in_range = b.bool_and(at_least, below);
        let zero = b.const_float(0.0);
        let otherwise = if runner.is_17() {
            zero
        } else if runner.reads_non_finite_as_zero() {
            let finite = is_finite(b, x)?;
            let min = b.const_float(-2147483648.0);
            b.select(finite, min, zero, FLOAT)
        } else {
            b.const_float(-2147483648.0)
        };
        let kept = b.select(in_range, whole, otherwise, FLOAT);
        // The conversion to 32 bits keeps the low ones.
        let result = b.coerce(kept, INT);
        b.ret(Some(result));
        Ok(())
    })
}

/// `runner_round_f64(x)`: a finite `x` rounded to the nearest whole number, a tie to the even one.
/// No result is `-0`.
fn attach_rounding(module: &mut Module, runner: MeasuredRunner) -> Built<()> {
    helper(module, "runner_round_f64", &[FLOAT], FLOAT, |b| {
        let x = b.param(0);
        let below = float_op(b, "floor_f64", &[x])?;
        let fraction = b.sub(x, below)?;
        let half = b.const_float(0.5);
        let one = b.const_float(1.0);
        let two = b.const_float(2.0);
        let zero = b.const_float(0.0);
        let above = b.add(below, one)?;
        let up = b.cmp(CmpKind::Gt, fraction, half);
        let tie = b.cmp(CmpKind::Eq, fraction, half);
        let remainder = b.rem(below, two)?;
        let odd = b.cmp(CmpKind::Ne, remainder, zero);
        let tie_up = b.bool_and(tie, odd);
        let up = b.bool_or(up, tie_up);
        let rounded = b.select(up, above, below, FLOAT);
        let result = b.add(rounded, zero)?;
        b.ret(Some(result));
        Ok(())
    })?;
    body(module, "round", &[FLOAT], FLOAT, |b| {
        let x = b.param(0);
        if !runner.is_before_2023() {
            let finite = is_finite(b, x)?;
            let infinite_or_nan = b.not(finite);
            guard(b, infinite_or_nan, |_| Ok(x))?;
        }
        let rounded = float_op(b, "runner_round_f64", &[x])?;
        // A result outside the integers it is converted to: 32 bits before bytecode 17, 64 bits there.
        let (low, high) = if runner.is_17() {
            (-9223372036854775808.0, 9223372036854775808.0)
        } else {
            (-2147483648.0, 2147483648.0)
        };
        let low = b.const_float(low);
        let high = b.const_float(high);
        let at_least = b.cmp(CmpKind::Ge, rounded, low);
        let below = b.cmp(CmpKind::Lt, rounded, high);
        let in_range = b.bool_and(at_least, below);
        let otherwise = if runner.is_17() {
            // 2^63 is -2^63, and what is further out is 0.
            let limit = b.cmp(CmpKind::Eq, rounded, high);
            let zero = b.const_float(0.0);
            b.select(limit, low, zero, FLOAT)
        } else if runner.reads_non_finite_real_as_zero() {
            let finite = is_finite(b, x)?;
            let zero = b.const_float(0.0);
            b.select(finite, low, zero, FLOAT)
        } else {
            low
        };
        let result = b.select(in_range, rounded, otherwise, FLOAT);
        b.ret(Some(result));
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// Strings by position
// ---------------------------------------------------------------------------

/// The index from 0 of the character at the position `x` (from 1), as the runner computes it: the
/// position less 1, wrapping, or 0 when that is negative. So a position below 1 is the first
/// character, and -2^31 is the largest index.
fn wrapped_index(b: B, x: ValueId) -> Built<ValueId> {
    let position = to_int(b, x)?;
    let index = add_const(b, position, -1)?;
    Ok(at_least_zero(b, index))
}

/// As [`wrapped_index`], but -2^31 is the first character.
fn clamped_index(b: B, x: ValueId) -> Built<ValueId> {
    let position = to_int(b, x)?;
    let one = b.const_int(1);
    let below = b.cmp(CmpKind::Lt, position, one);
    let position = b.select(below, one, position, INT);
    add_const(b, position, -1)
}

fn attach_positions(module: &mut Module, runner: MeasuredRunner) -> Built<()> {
    let linux = runner.is_linux();

    body(module, "string_length", &[STR], FLOAT, |b| {
        let s = b.param(0);
        let count = character_count(b, s)?;
        let count = b.coerce(count, FLOAT);
        b.ret(Some(count));
        Ok(())
    })?;

    body(module, "string_char_at", &[STR, FLOAT], STR, |b| {
        let (s, x) = (b.param(0), b.param(1));
        let index = wrapped_index(b, x)?;
        // The index saturates: one past the largest is that one, where no string has a character.
        let end = next_index(b, index)?;
        let result = characters(b, s, index, end)?;
        b.ret(Some(result));
        Ok(())
    })?;

    // The code point at the position; after the last character -1, and on bytecode 17 the position
    // just after it is the NUL that ends the string.
    body(module, "string_ord_at", &[STR, FLOAT], FLOAT, |b| {
        let (s, x) = (b.param(0), b.param(1));
        let index = if linux {
            clamped_index(b, x)?
        } else {
            wrapped_index(b, x)?
        };
        let end = next_index(b, index)?;
        let character = characters(b, s, index, end)?;
        let missing = is_empty(b, character);
        guard(b, missing, |b| {
            let none = b.const_float(-1.0);
            if runner.is_before_2023() {
                return Ok(none);
            }
            let length = character_count(b, s)?;
            let at_end = b.cmp(CmpKind::Eq, index, length);
            let nul = b.const_float(0.0);
            Ok(b.select(at_end, nul, none, FLOAT))
        })?;
        let start = b.const_int(0);
        let point = call(b, "string_code_point_at_str", &[character, start], INT)?;
        let point = b.coerce(point, FLOAT);
        b.ret(Some(point));
        Ok(())
    })?;

    // Builds 466 and 1757 end a copy that reaches the end of the string with a second NUL, which cuts
    // off whatever is appended to it; the IR's strings are not NUL-terminated.
    if !runner.is_466_or_1757() {
        body(module, "string_copy", &[STR, FLOAT, FLOAT], STR, |b| {
            let (s, x, n) = (b.param(0), b.param(1), b.param(2));
            let start = if runner.is_before_2023() {
                clamped_index(b, x)?
            } else {
                wrapped_index(b, x)?
            };
            let count = to_int(b, n)?;
            let count = at_least_zero(b, count);
            let length = character_count(b, s)?;
            let start = min_int(b, start, length);
            let rest = sub_int(b, length, start)?;
            let count = min_int(b, count, rest);
            let end = add_int(b, start, count)?;
            let result = characters(b, s, start, end)?;
            b.ret(Some(result));
            Ok(())
        })?;
    }

    body(module, "string_insert", &[STR, STR, FLOAT], STR, |b| {
        let (inserted, s, x) = (b.param(0), b.param(1), b.param(2));
        let index = if linux {
            clamped_index(b, x)?
        } else {
            wrapped_index(b, x)?
        };
        let length = character_count(b, s)?;
        let index = min_int(b, index, length);
        let zero = b.const_int(0);
        let before = characters(b, s, zero, index)?;
        let after = characters(b, s, index, length)?;
        let head = concat(b, before, inserted)?;
        let result = concat(b, head, after)?;
        b.ret(Some(result));
        Ok(())
    })?;

    if !runner.is_17() {
        attach_string_delete_before_17(module)
    } else if runner.is_17_from(2024, 4) {
        attach_string_delete_2024(module, runner)
    } else {
        attach_string_delete_to_2023_11(module)
    }
}

/// The index after `index`, which is not negative; the largest index is followed by itself.
fn next_index(b: B, index: ValueId) -> Built<ValueId> {
    let last = eq_const(b, index, i32::MAX);
    let next = add_const(b, index, 1)?;
    Ok(b.select(last, index, next, INT))
}

/// `string_delete` on bytecode 15 and 16. A start outside the string deletes nothing; a count below 1
/// gives the end of the string alone, from the character `1 - count` before the start on.
fn attach_string_delete_before_17(module: &mut Module) -> Built<()> {
    body(module, "string_delete", &[STR, FLOAT, FLOAT], STR, |b| {
        let (s, x, n) = (b.param(0), b.param(1), b.param(2));
        let position = to_int(b, x)?;
        let length = character_count(b, s)?;
        let before = lt_const(b, position, 1);
        let after = b.cmp(CmpKind::Gt, position, length);
        let outside = b.bool_or(before, after);
        guard(b, outside, |_| Ok(s))?;
        let start = add_const(b, position, -1)?;
        let count = to_int(b, n)?;
        let backward = lt_const(b, count, 1);
        guard(b, backward, |b| {
            let from = add_int(b, start, count)?;
            let from = at_least_zero(b, from);
            characters(b, s, from, length)
        })?;
        let rest = sub_int(b, length, start)?;
        let count = min_int(b, count, rest);
        let end = add_int(b, start, count)?;
        let result = without(b, s, start, end, length)?;
        b.ret(Some(result));
        Ok(())
    })
}

/// `string_delete` of the bytecode 17 runtimes up to 2023.11, which deletes nothing for a position
/// outside the string or a count below 1.
fn attach_string_delete_to_2023_11(module: &mut Module) -> Built<()> {
    body(module, "string_delete", &[STR, FLOAT, FLOAT], STR, |b| {
        let (s, x, n) = (b.param(0), b.param(1), b.param(2));
        let position = to_int(b, x)?;
        let count = to_int(b, n)?;
        let length = character_count(b, s)?;
        let before = lt_const(b, position, 1);
        let after = b.cmp(CmpKind::Gt, position, length);
        let nothing = lt_const(b, count, 1);
        let outside = b.bool_or(before, after);
        let unchanged = b.bool_or(outside, nothing);
        guard(b, unchanged, |_| Ok(s))?;
        let start = add_const(b, position, -1)?;
        let rest = sub_int(b, length, start)?;
        let count = min_int(b, count, rest);
        let end = add_int(b, start, count)?;
        let result = without(b, s, start, end, length)?;
        b.ret(Some(result));
        Ok(())
    })
}

/// `string_delete` of the runtimes from 2024.4 on. A negative position counts from the end (-1 is
/// the last character) and 0 is the first character. A position outside the string deletes nothing
/// from 2024.14 on; before, one in front of the string is its first character and one after it its
/// last, or up to 2024.4 the end of the string. A negative count deletes backward from the position,
/// that character included.
fn attach_string_delete_2024(module: &mut Module, runner: MeasuredRunner) -> Built<()> {
    body(module, "string_delete", &[STR, FLOAT, FLOAT], STR, |b| {
        let (s, x, n) = (b.param(0), b.param(1), b.param(2));
        let position = to_int(b, x)?;
        let count = to_int(b, n)?;
        let length = character_count(b, s)?;
        let nothing = eq_const(b, count, 0);
        let empty = eq_const(b, length, 0);
        let unchanged = b.bool_or(nothing, empty);
        guard(b, unchanged, |_| Ok(s))?;
        let from_end = lt_const(b, position, 0);
        let counted_from_end = add_int(b, length, position)?;
        let counted_from_start = add_const(b, position, -1)?;
        if runner.is_17_from(2024, 14) {
            let in_front = lt_const(b, counted_from_end, 0);
            let in_front = b.bool_and(from_end, in_front);
            let after = b.cmp(CmpKind::Ge, counted_from_start, length);
            let outside = b.bool_or(in_front, after);
            guard(b, outside, |_| Ok(s))?;
        }
        let index = b.select(from_end, counted_from_end, counted_from_start, INT);
        let index = at_least_zero(b, index);
        let last = if runner.is_17_from(2024, 11) {
            add_const(b, length, -1)?
        } else {
            length
        };
        let index = min_int(b, index, last);
        let backward = lt_const(b, count, 0);
        let after_index = add_const(b, index, 1)?;
        let first = add_int(b, after_index, count)?;
        let first = at_least_zero(b, first);
        let rest = sub_int(b, length, index)?;
        let deleted = min_int(b, count, rest);
        let end = add_int(b, index, deleted)?;
        let start = b.select(backward, first, index, INT);
        let end = b.select(backward, after_index, end, INT);
        let result = without(b, s, start, end, length)?;
        b.ret(Some(result));
        Ok(())
    })
}

/// `s`, which has `length` characters, without those from `start` up to `end`.
fn without(b: B, s: ValueId, start: ValueId, end: ValueId, length: ValueId) -> Built<ValueId> {
    let zero = b.const_int(0);
    let before = characters(b, s, zero, start)?;
    let after = characters(b, s, end, length)?;
    concat(b, before, after)
}

// ---------------------------------------------------------------------------
// Strings by content
// ---------------------------------------------------------------------------

fn attach_searches(module: &mut Module, runner: MeasuredRunner) -> Built<()> {
    // The position of the first occurrence, 0 when there is none; an empty string is found at 1 on
    // bytecode 17 and not found before.
    body(module, "string_pos", &[STR, STR], FLOAT, |b| {
        let (sub, s) = (b.param(0), b.param(1));
        if runner.is_before_2023() {
            let nothing = is_empty(b, sub);
            guard(b, nothing, |b| Ok(b.const_float(0.0)))?;
        }
        let zero = b.const_int(0);
        let at = index_of(b, s, sub, zero)?;
        let missing = lt_const(b, at, 0);
        guard(b, missing, |b| Ok(b.const_float(0.0)))?;
        let before = characters_before(b, s, at)?;
        let position = add_const(b, before, 1)?;
        let position = b.coerce(position, FLOAT);
        b.ret(Some(position));
        Ok(())
    })?;

    // Occurrences that overlap all count, and an empty string occurs before every character.
    body(module, "string_count", &[STR, STR], FLOAT, |b| {
        let (sub, s) = (b.param(0), b.param(1));
        let nothing = is_empty(b, sub);
        guard(b, nothing, |b| {
            let count = character_count(b, s)?;
            Ok(b.coerce(count, FLOAT))
        })?;
        let zero = b.const_int(0);
        let first = index_of(b, s, sub, zero)?;
        let state = while_loop(
            b,
            &[INT, INT],
            &[first, zero],
            |b, state| Ok(ge_const(b, state[0], 0)),
            |b, state| {
                let after = add_const(b, state[0], 1)?;
                Ok(vec![
                    index_of(b, s, sub, after)?,
                    add_const(b, state[1], 1)?,
                ])
            },
        )?;
        let count = b.coerce(state[1], FLOAT);
        b.ret(Some(count));
        Ok(())
    })?;

    body(module, "string_replace", &[STR, STR, STR], STR, |b| {
        let (s, sub, new) = (b.param(0), b.param(1), b.param(2));
        let nothing = is_empty(b, sub);
        guard(b, nothing, |_| Ok(s))?;
        let zero = b.const_int(0);
        let at = index_of(b, s, sub, zero)?;
        let missing = lt_const(b, at, 0);
        guard(b, missing, |_| Ok(s))?;
        let before = slice(b, s, zero, at)?;
        let width = string_length(b, sub)?;
        let end = add_int(b, at, width)?;
        let length = string_length(b, s)?;
        let after = slice(b, s, end, length)?;
        let head = concat(b, before, new)?;
        let result = concat(b, head, after)?;
        b.ret(Some(result));
        Ok(())
    })?;

    body(module, "string_replace_all", &[STR, STR, STR], STR, |b| {
        let (s, sub, new) = (b.param(0), b.param(1), b.param(2));
        let nothing = is_empty(b, sub);
        guard(b, nothing, |_| Ok(s))?;
        let zero = b.const_int(0);
        let empty = b.const_string("");
        let width = string_length(b, sub)?;
        let first = index_of(b, s, sub, zero)?;
        // The occurrence, the end of the last one, and the result up to there.
        let state = while_loop(
            b,
            &[INT, INT, STR],
            &[first, zero, empty],
            |b, state| Ok(ge_const(b, state[0], 0)),
            |b, state| {
                let kept = slice(b, s, state[1], state[0])?;
                let head = concat(b, state[2], kept)?;
                let replaced = concat(b, head, new)?;
                let end = add_int(b, state[0], width)?;
                Ok(vec![index_of(b, s, sub, end)?, end, replaced])
            },
        )?;
        let length = string_length(b, s)?;
        let rest = slice(b, s, state[1], length)?;
        let result = concat(b, state[2], rest)?;
        b.ret(Some(result));
        Ok(())
    })
}

/// The searches that exist on the bytecode 17 runners only.
/// `#` is a line break, CR and LF. `\#` is a `#`, before 2023 with its backslash.
fn attach_hash_to_newline(module: &mut Module, runner: MeasuredRunner) -> Built<()> {
    body(module, "string_hash_to_newline", &[STR], STR, |b| {
        let s = b.param(0);
        let zero = b.const_int(0);
        let empty = b.const_string("");
        let hash = b.const_string("#");
        let backslash = b.const_string("\\");
        let newline = b.const_string("\r\n");
        let first = index_of(b, s, hash, zero)?;
        // The `#`, the end of the last one, and the result up to there.
        let state = while_loop(
            b,
            &[INT, INT, STR],
            &[first, zero, empty],
            |b, state| Ok(ge_const(b, state[0], 0)),
            |b, state| {
                let before = add_const(b, state[0], -1)?;
                let before = at_least_zero(b, before);
                let previous = slice(b, s, before, state[0])?;
                let escaped = b.cmp(CmpKind::Eq, previous, backslash);
                let end = if runner.is_before_2023() {
                    state[0]
                } else {
                    b.select(escaped, before, state[0], INT)
                };
                let replacement = b.select(escaped, hash, newline, STR);
                let kept = slice(b, s, state[1], end)?;
                let head = concat(b, state[2], kept)?;
                let replaced = concat(b, head, replacement)?;
                let after = add_const(b, state[0], 1)?;
                Ok(vec![index_of(b, s, hash, after)?, after, replaced])
            },
        )?;
        let length = string_length(b, s)?;
        let rest = slice(b, s, state[1], length)?;
        let result = concat(b, state[2], rest)?;
        b.ret(Some(result));
        Ok(())
    })
}

fn attach_later_searches(module: &mut Module, runner: MeasuredRunner) -> Built<()> {
    body(module, "string_starts_with", &[STR, STR], BOOL, |b| {
        let (s, sub) = (b.param(0), b.param(1));
        let length = string_length(b, s)?;
        let width = string_length(b, sub)?;
        let end = min_int(b, width, length);
        let zero = b.const_int(0);
        let head = slice(b, s, zero, end)?;
        let result = b.cmp(CmpKind::Eq, head, sub);
        b.ret(Some(result));
        Ok(())
    })?;

    body(module, "string_ends_with", &[STR, STR], BOOL, |b| {
        let (s, sub) = (b.param(0), b.param(1));
        let length = string_length(b, s)?;
        let width = string_length(b, sub)?;
        let start = sub_int(b, length, width)?;
        let start = at_least_zero(b, start);
        let tail = slice(b, s, start, length)?;
        let result = b.cmp(CmpKind::Eq, tail, sub);
        b.ret(Some(result));
        Ok(())
    })?;

    // The unit position of the last occurrence of a `sub` that is not empty at or before the unit
    // position `limit`, -1 when there is none.
    helper(module, "runner_last_index_of", &[STR, STR, INT], INT, |b| {
        let (s, sub, limit) = (b.param(0), b.param(1), b.param(2));
        let zero = b.const_int(0);
        let none = b.const_int(-1);
        let first = index_of(b, s, sub, zero)?;
        let state = while_loop(
            b,
            &[INT, INT],
            &[first, none],
            |b, state| {
                let found = ge_const(b, state[0], 0);
                let before = b.cmp(CmpKind::Le, state[0], limit);
                Ok(b.bool_and(found, before))
            },
            |b, state| {
                let after = add_const(b, state[0], 1)?;
                Ok(vec![index_of(b, s, sub, after)?, state[0]])
            },
        )?;
        b.ret(Some(state[1]));
        Ok(())
    })?;

    body(module, "string_last_pos", &[STR, STR], FLOAT, |b| {
        let (sub, s) = (b.param(0), b.param(1));
        let nothing = is_empty(b, sub);
        guard(b, nothing, |b| {
            let count = character_count(b, s)?;
            Ok(b.coerce(count, FLOAT))
        })?;
        let length = string_length(b, s)?;
        let at = call(b, "runner_last_index_of", &[s, sub, length], INT)?;
        let missing = lt_const(b, at, 0);
        guard(b, missing, |b| Ok(b.const_float(0.0)))?;
        let before = characters_before(b, s, at)?;
        let position = add_const(b, before, 1)?;
        let position = b.coerce(position, FLOAT);
        b.ret(Some(position));
        Ok(())
    })?;

    // The searches from a position follow other rules in 2022 (TODO.md).
    if runner.is_before_2023() {
        return Ok(());
    }

    // A search from a position on: nothing from a negative one, position 0 is 1, and an empty string
    // is found where the search starts, also after the end.
    body(module, "string_pos_ext", &[STR, STR, FLOAT], FLOAT, |b| {
        let (sub, s, x) = (b.param(0), b.param(1), b.param(2));
        let position = to_int(b, x)?;
        let negative = lt_const(b, position, 0);
        guard(b, negative, |b| Ok(b.const_float(0.0)))?;
        let one = b.const_int(1);
        let is_zero = eq_const(b, position, 0);
        let position = b.select(is_zero, one, position, INT);
        let nothing = is_empty(b, sub);
        guard(b, nothing, |b| Ok(b.coerce(position, FLOAT)))?;
        let start = add_const(b, position, -1)?;
        let zero = b.const_int(0);
        let skipped = characters(b, s, zero, start)?;
        let from = string_length(b, skipped)?;
        let at = index_of(b, s, sub, from)?;
        let missing = lt_const(b, at, 0);
        guard(b, missing, |b| Ok(b.const_float(0.0)))?;
        let before = characters_before(b, s, at)?;
        let found = add_const(b, before, 1)?;
        let found = b.coerce(found, FLOAT);
        b.ret(Some(found));
        Ok(())
    })?;

    // A search back from a position. The runner starts at the end of the string when the position is
    // after it, but counts from the position, so what it finds is as much further on.
    body(
        module,
        "string_last_pos_ext",
        &[STR, STR, FLOAT],
        FLOAT,
        |b| {
            let (sub, s, x) = (b.param(0), b.param(1), b.param(2));
            let position = to_int(b, x)?;
            let outside = lt_const(b, position, 1);
            guard(b, outside, |b| Ok(b.const_float(0.0)))?;
            let nothing = is_empty(b, sub);
            guard(b, nothing, |b| Ok(b.coerce(position, FLOAT)))?;
            let index = add_const(b, position, -1)?;
            let zero = b.const_int(0);
            let head = characters(b, s, zero, index)?;
            let limit = string_length(b, head)?;
            let at = call(b, "runner_last_index_of", &[s, sub, limit], INT)?;
            let missing = lt_const(b, at, 0);
            guard(b, missing, |b| Ok(b.const_float(0.0)))?;
            let before = characters_before(b, s, at)?;
            let found = add_const(b, before, 1)?;
            let length = character_count(b, s)?;
            let beyond = sub_int(b, index, length)?;
            let beyond = at_least_zero(b, beyond);
            let result = add_int(b, found, beyond)?;
            let result = b.coerce(result, FLOAT);
            b.ret(Some(result));
            Ok(())
        },
    )
}

// ---------------------------------------------------------------------------
// Characters
// ---------------------------------------------------------------------------

fn attach_characters(module: &mut Module, runner: MeasuredRunner) -> Built<()> {
    // The code point of the first character, 0 for an empty string.
    body(module, "ord", &[STR], FLOAT, |b| {
        let s = b.param(0);
        let empty = is_empty(b, s);
        guard(b, empty, |b| Ok(b.const_float(0.0)))?;
        let zero = b.const_int(0);
        let point = call(b, "string_code_point_at_str", &[s, zero], INT)?;
        let point = b.coerce(point, FLOAT);
        b.ret(Some(point));
        Ok(())
    })?;

    // The runners before 2023 write a number below 128 as its low 7 bits, and those before bytecode 17 one
    // from 2048 on as its low 16 bits in three bytes; number 0 is the empty string.
    body(module, "chr", &[FLOAT], STR, |b| {
        let x = b.param(0);
        let number = to_int(b, x)?;
        let point = if runner.is_before_2023() {
            let negative = lt_const(b, number, 0);
            let seven_bits = b.const_int(0x7f);
            let low = b.bit_and(number, seven_bits);
            let high = if runner.is_17() {
                number
            } else {
                let sixteen_bits = b.const_int(0xffff);
                b.bit_and(number, sixteen_bits)
            };
            b.select(negative, low, high, INT)
        } else {
            number
        };
        let nul = eq_const(b, number, 0);
        let low_nul = eq_const(b, point, 0);
        let in_seven_bits = lt_const(b, number, 128);
        let low_nul = b.bool_and(low_nul, in_seven_bits);
        let empty = b.bool_or(nul, low_nul);
        guard(b, empty, |b| Ok(b.const_string("")))?;
        // What is not a character has no UTF-8 encoding: a surrogate, a number above U+10FFFF, and,
        // before bytecode 17, a number below 2048 written in three bytes.
        let surrogate = in_range(b, point, 0xd800, 0xdfff);
        let character = in_range(b, point, 1, 0x10ffff);
        let not_a_character = b.not(character);
        let mut invalid = b.bool_or(surrogate, not_a_character);
        if !runner.is_17() {
            let three_bytes = ge_const(b, number, 0x800);
            let short = lt_const(b, point, 0x800);
            let overlong = b.bool_and(three_bytes, short);
            invalid = b.bool_or(invalid, overlong);
        }
        guard(b, invalid, |b| Ok(b.const_string("\u{fffd}")))?;
        let result = call(b, "string_from_code_point_i32", &[point], STR)?;
        b.ret(Some(result));
        Ok(())
    })?;

    // Only the ASCII digits and letters are kept, so the units of any other character are dropped one
    // by one.
    type Kept = fn(B, ValueId) -> ValueId;
    let digit: Kept = |b, c| in_range(b, c, 48, 57);
    let letter: Kept = |b, c| {
        let lower = or_const(b, c, 32);
        in_range(b, lower, 97, 122)
    };
    let digit_or_letter: Kept = |b, c| {
        let digit = in_range(b, c, 48, 57);
        let lower = or_const(b, c, 32);
        let letter = in_range(b, lower, 97, 122);
        b.bool_or(digit, letter)
    };
    for (name, kept) in [
        ("string_digits", digit),
        ("string_letters", letter),
        ("string_lettersdigits", digit_or_letter),
    ] {
        body(module, name, &[STR], STR, |b| {
            let s = b.param(0);
            let zero = b.const_int(0);
            let empty = b.const_string("");
            let length = string_length(b, s)?;
            let state = while_loop(
                b,
                &[INT, STR],
                &[zero, empty],
                |b, state| Ok(b.cmp(CmpKind::Lt, state[0], length)),
                |b, state| {
                    let c = code_unit_at(b, s, state[0])?;
                    let next = add_const(b, state[0], 1)?;
                    let keep = kept(b, c);
                    let result = branch(
                        b,
                        keep,
                        &[STR],
                        |b| {
                            let character = slice(b, s, state[0], next)?;
                            Ok(vec![concat(b, state[1], character)?])
                        },
                        |_| Ok(vec![state[1]]),
                    )?;
                    Ok(vec![next, result[0]])
                },
            )?;
            b.ret(Some(state[1]));
            Ok(())
        })?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Formatting
// ---------------------------------------------------------------------------

/// `string_format(x, total, decimals)`, which the runners before bytecode 17 do with `printf` of a
/// format they write out first, `%{total + decimals}.0{decimals}f`: a negative width pads on the
/// right, and with a negative number of decimals the format is not valid and the C library prints what
/// it does with that. The bytecode 17 runners take a negative argument as 0 and count the point too.
///
/// The Windows bytecode 15 runner's C library has the 17 digits of the number and zeros after them.
fn attach_formatting(module: &mut Module, runner: MeasuredRunner) -> Built<()> {
    // `s` padded with spaces to `width` units: before it, or after it when `width` is negative.
    helper(module, "runner_pad", &[STR, INT], STR, |b| {
        let (s, width) = (b.param(0), b.param(1));
        let length = string_length(b, s)?;
        let zero = b.const_int(0);
        let flipped = sub_int(b, zero, width)?;
        let after = lt_const(b, width, 0);
        let columns = b.select(after, flipped, width, INT);
        let space = b.const_string(" ");
        let state = while_loop(
            b,
            &[STR, INT],
            &[s, length],
            |b, state| Ok(b.cmp(CmpKind::Lt, state[1], columns)),
            |b, state| {
                let right = concat(b, state[0], space)?;
                let left = concat(b, space, state[0])?;
                Ok(vec![
                    b.select(after, right, left, STR),
                    add_const(b, state[1], 1)?,
                ])
            },
        )?;
        b.ret(Some(state[0]));
        Ok(())
    })?;

    // The number whose digits are `digits`, the last `decimals` of them after the point.
    helper(module, "runner_place_point", &[STR, INT], STR, |b| {
        let (digits, decimals) = (b.param(0), b.param(1));
        let width = add_const(b, decimals, 1)?;
        let digits = call(b, "c_library_zero_pad", &[digits, width], STR)?;
        let whole = eq_const(b, decimals, 0);
        guard(b, whole, |_| Ok(digits))?;
        let length = string_length(b, digits)?;
        let at = sub_int(b, length, decimals)?;
        let zero = b.const_int(0);
        let integer = slice(b, digits, zero, at)?;
        let fraction = slice(b, digits, at, length)?;
        let point = b.const_string(".");
        let head = concat(b, integer, point)?;
        let result = concat(b, head, fraction)?;
        b.ret(Some(result));
        Ok(())
    })?;

    if runner.is_windows_15() {
        attach_format_of_17_digits(module)?;
    } else {
        attach_format_of_all_digits(module)?;
    }

    body(module, "string_format", &[FLOAT, FLOAT, FLOAT], STR, |b| {
        let x = numbers::real_param(b, 0, runner)?;
        let (total, decimals) = (b.param(1), b.param(2));
        let zero = b.const_float(0.0);
        let one = b.const_float(1.0);
        let total = to_int(b, total)?;
        let decimals = to_int(b, decimals)?;
        let (width, decimals) = if runner.is_17() {
            let total = at_least_zero(b, total);
            let decimals = at_least_zero(b, decimals);
            let fraction = gt_const(b, decimals, 0);
            let digits = add_int(b, total, decimals)?;
            let with_point = add_const(b, digits, 1)?;
            (b.select(fraction, with_point, digits, INT), decimals)
        } else {
            let width = add_int(b, total, decimals)?;
            let invalid = lt_const(b, decimals, 0);
            guard(b, invalid, |b| {
                let decimals = b.coerce(decimals, STR);
                let letter = b.const_string("f");
                let tail = concat(b, decimals, letter)?;
                if runner.is_windows_15() {
                    return Ok(tail);
                }
                let percent = b.const_string("%");
                let point = b.const_string(".0");
                let width = b.coerce(width, STR);
                let head = concat(b, percent, width)?;
                let head = concat(b, head, point)?;
                concat(b, head, tail)
            })?;
            (width, decimals)
        };
        let below = b.cmp(CmpKind::Lt, x, zero);
        let is_zero = b.cmp(CmpKind::Eq, x, zero);
        let reciprocal = b.div(one, x)?;
        let reciprocal_below = b.cmp(CmpKind::Lt, reciprocal, zero);
        let negative_zero = b.bool_and(is_zero, reciprocal_below);
        let negative = b.bool_or(below, negative_zero);
        let magnitude = float_op(b, "abs_f64", &[x])?;
        let minus = b.const_string("-");
        let none = b.const_string("");
        let sign = b.select(negative, minus, none, STR);
        if !runner.reads_non_finite_real_as_zero() {
            let finite = is_finite(b, x)?;
            let not_finite = b.not(finite);
            guard(b, not_finite, |b| {
                let same = b.cmp(CmpKind::Eq, x, x);
                let text = if runner.is_windows_15() {
                    call(b, "runner_format_not_finite", &[same, decimals], STR)?
                } else {
                    let infinity = b.const_string("inf");
                    let nan = b.const_string("nan");
                    b.select(same, infinity, nan, STR)
                };
                let text = concat(b, sign, text)?;
                call(b, "runner_pad", &[text, width], STR)
            })?;
        }
        let text = call(b, "runner_format_f", &[magnitude, decimals], STR)?;
        let text = concat(b, sign, text)?;
        let result = call(b, "runner_pad", &[text, width], STR)?;
        b.ret(Some(result));
        Ok(())
    })
}

/// `runner_format_f(x, decimals)` of the Windows C runtime of bytecode 15, for a finite `x` that is
/// not negative: the 17 significant digits of `x` rounded half up, and zeros where they end.
fn attach_format_of_17_digits(module: &mut Module) -> Built<()> {
    helper(module, "runner_format_f", &[FLOAT, INT], STR, |b| {
        let (x, decimals) = (b.param(0), b.param(1));
        let sixteen = b.const_int(16);
        let e = call(b, "format_e_f64", &[x, sixteen], STR)?;
        let digits = call(b, "c_library_exponential_digits", &[e, sixteen], STR)?;
        let exponent = call(b, "c_library_exponential_exponent", &[e, sixteen], INT)?;
        // How many of the digits the result has.
        let before_point = add_const(b, exponent, 1)?;
        let count = add_int(b, before_point, decimals)?;
        let none = lt_const(b, count, 0);
        guard(b, none, |b| {
            let zero = b.const_string("0");
            call(b, "runner_place_point", &[zero, decimals], STR)
        })?;
        let all = ge_const(b, count, 17);
        guard(b, all, |b| {
            let missing = add_const(b, count, -17)?;
            let zeros = call(b, "c_library_zeros", &[missing], STR)?;
            let digits = concat(b, digits, zeros)?;
            call(b, "runner_place_point", &[digits, decimals], STR)
        })?;
        let zero = b.const_int(0);
        let kept = slice(b, digits, zero, count)?;
        let next = code_unit_at(b, digits, count)?;
        let up = ge_const(b, next, 53);
        let kept = branch(
            b,
            up,
            &[STR],
            |b| Ok(vec![call(b, "c_library_increment_digits", &[kept], STR)?]),
            |_| Ok(vec![kept]),
        )?;
        let result = call(b, "runner_place_point", &[kept[0], decimals], STR)?;
        b.ret(Some(result));
        Ok(())
    })?;

    // An infinity (`infinite`) or a NaN: the C runtime has the digits `1#INF` or `1#QNAN` for it, and
    // rounds them as it does digits, a letter counting as more than 5 and going up to the next.
    helper(module, "runner_format_not_finite", &[BOOL, INT], STR, |b| {
        let (infinite, decimals) = (b.param(0), b.param(1));
        let zero = b.const_int(0);
        let infinity = b.const_string("#INF");
        let nan = b.const_string("#QNAN");
        let plain = b.select(infinite, infinity, nan, STR);
        // The unit at `n` is the last of `n + 1` when it is rounded up.
        let infinity = b.const_string("$JO");
        let nan = b.const_string("$ROB");
        let raised = b.select(infinite, infinity, nan, STR);
        let length = string_length(b, plain)?;
        let whole = eq_const(b, decimals, 0);
        guard(b, whole, |b| Ok(b.const_string("1")))?;
        let one = b.const_string("1.");
        let cut = b.cmp(CmpKind::Lt, decimals, length);
        guard(b, cut, |b| {
            let last = add_const(b, decimals, -1)?;
            let head = slice(b, plain, zero, last)?;
            let tail = slice(b, raised, last, decimals)?;
            let head = concat(b, one, head)?;
            concat(b, head, tail)
        })?;
        let missing = sub_int(b, decimals, length)?;
        let zeros = call(b, "c_library_zeros", &[missing], STR)?;
        let head = concat(b, one, plain)?;
        let result = concat(b, head, zeros)?;
        b.ret(Some(result));
        Ok(())
    })
}

/// `runner_format_f(x, decimals)` of glibc and the universal C runtime, for a finite `x` that is not
/// negative: the exact value of `x` rounded, a tie to the even digit.
fn attach_format_of_all_digits(module: &mut Module) -> Built<()> {
    // The product of the number whose digits are `digits` and `factor`, at most 2^16.
    helper(module, "runner_multiply_digits", &[STR, FLOAT], STR, |b| {
        let (digits, factor) = (b.param(0), b.param(1));
        let length = string_length(b, digits)?;
        let none = b.const_float(0.0);
        let empty = b.const_string("");
        let state = while_loop(
            b,
            &[INT, FLOAT, STR],
            &[length, none, empty],
            |b, state| {
                let some = gt_const(b, state[0], 0);
                let carry = b.cmp(CmpKind::Gt, state[1], none);
                Ok(b.bool_or(some, carry))
            },
            |b, state| {
                let some = gt_const(b, state[0], 0);
                let sum = branch(
                    b,
                    some,
                    &[INT, FLOAT],
                    |b| {
                        let at = add_const(b, state[0], -1)?;
                        let c = code_unit_at(b, digits, at)?;
                        let digit = add_const(b, c, -48)?;
                        let digit = b.coerce(digit, FLOAT);
                        let product = b.mul(digit, factor)?;
                        Ok(vec![at, b.add(product, state[1])?])
                    },
                    |_| Ok(vec![state[0], state[1]]),
                )?;
                let ten = b.const_float(10.0);
                let low = b.rem(sum[1], ten)?;
                let tenth = b.div(sum[1], ten)?;
                let carry = float_op(b, "floor_f64", &[tenth])?;
                let zero = b.const_int(0);
                let digit = call(b, "format_f_f64", &[low, zero], STR)?;
                Ok(vec![sum[0], carry, concat(b, digit, state[2])?])
            },
        )?;
        b.ret(Some(state[2]));
        Ok(())
    })?;

    helper(module, "runner_format_f", &[FLOAT, INT], STR, |b| {
        let (x, decimals) = (b.param(0), b.param(1));
        // `format_f_f64` is defined below 10^21 and up to 100 decimals.
        let limit = b.const_float(1e21);
        let large = b.cmp(CmpKind::Ge, x, limit);
        guard(b, large, |b| {
            // An integer that is a multiple of 2^17, so a division by 2^16 is exact.
            let top = b.const_float(2f64.powi(69));
            let step = b.const_float(65536.0);
            let zero = b.const_int(0);
            let state = while_loop(
                b,
                &[FLOAT, INT],
                &[x, zero],
                |b, state| Ok(b.cmp(CmpKind::Ge, state[0], top)),
                |b, state| Ok(vec![b.div(state[0], step)?, add_const(b, state[1], 1)?]),
            )?;
            let digits = call(b, "format_f_f64", &[state[0], zero], STR)?;

            let state = while_loop(
                b,
                &[STR, INT],
                &[digits, state[1]],
                |b, state| Ok(gt_const(b, state[1], 0)),
                |b, state| {
                    Ok(vec![
                        call(b, "runner_multiply_digits", &[state[0], step], STR)?,
                        add_const(b, state[1], -1)?,
                    ])
                },
            )?;
            let zeros = call(b, "c_library_zeros", &[decimals], STR)?;
            let digits = concat(b, state[0], zeros)?;
            call(b, "runner_place_point", &[digits, decimals], STR)
        })?;
        let long = gt_const(b, decimals, 100);
        guard(b, long, |b| format_many_decimals(b, x, decimals))?;

        // `x` is halfway between two results exactly when `x * 2^(decimals + 1)` is an odd integer.
        // `format_f_f64` gives the upper one then; the lower one, a unit in the last digit below it, is
        // the even one when that digit is odd.
        let text = call(b, "format_f_f64", &[x, decimals], STR)?;
        let one = b.const_float(1.0);
        let two = b.const_float(2.0);
        let decimals_float = b.coerce(decimals, FLOAT);
        let exponent = b.add(decimals_float, one)?;
        let scale = float_op(b, "pow_f64", &[two, exponent])?;
        let scaled = b.mul(x, scale)?;
        let remainder = b.rem(scaled, two)?;
        let not_halfway = b.cmp(CmpKind::Ne, remainder, one);
        guard(b, not_halfway, |_| Ok(text))?;
        let length = string_length(b, text)?;
        let last_at = add_const(b, length, -1)?;
        let last = code_unit_at(b, text, last_at)?;
        let bit = b.const_int(1);
        let low = b.bit_and(last, bit);
        let even = eq_const(b, low, 0);
        guard(b, even, |_| Ok(text))?;
        let zero = b.const_int(0);
        let head = slice(b, text, zero, last_at)?;
        let digit = add_const(b, last, -49)?;
        let digit = b.coerce(digit, STR);
        let text = concat(b, head, digit)?;
        b.ret(Some(text));
        Ok(())
    })
}

/// `x`, below 10^21, with more than 100 decimals: the digits of `x * 2^k`, the first integer among
/// them, times `5^k` are those of `x * 10^k`.
fn format_many_decimals(b: B, x: ValueId, decimals: ValueId) -> Built<ValueId> {
    let zero = b.const_int(0);
    let two = b.const_float(2.0);
    let state = while_loop(
        b,
        &[FLOAT, INT],
        &[x, zero],
        |b, state| {
            let whole = float_op(b, "floor_f64", &[state[0]])?;
            Ok(b.cmp(CmpKind::Ne, whole, state[0]))
        },
        |b, state| Ok(vec![b.mul(state[0], two)?, add_const(b, state[1], 1)?]),
    )?;
    let places = state[1];
    let digits = call(b, "format_f_f64", &[state[0], zero], STR)?;
    let five = b.const_float(5.0);
    let state = while_loop(
        b,
        &[STR, INT],
        &[digits, places],
        |b, state| Ok(gt_const(b, state[1], 0)),
        |b, state| {
            Ok(vec![
                call(b, "runner_multiply_digits", &[state[0], five], STR)?,
                add_const(b, state[1], -1)?,
            ])
        },
    )?;
    let digits = state[0];
    let extra = sub_int(b, places, decimals)?;
    let fits = lt_const(b, extra, 1);
    let kept = branch(
        b,
        fits,
        &[STR],
        |b| {
            let missing = sub_int(b, decimals, places)?;
            let zeros = call(b, "c_library_zeros", &[missing], STR)?;
            Ok(vec![concat(b, digits, zeros)?])
        },
        |b| {
            // A digit before the ones cut off, so that there is a last one that is kept. The last one
            // cut off is a 5, so what is cut off is halfway only when it is that alone.
            let width = add_const(b, extra, 1)?;
            let digits = call(b, "c_library_zero_pad", &[digits, width], STR)?;
            let length = string_length(b, digits)?;
            let cut = sub_int(b, length, extra)?;
            let head = slice(b, digits, zero, cut)?;
            let last = add_const(b, cut, -1)?;
            let last = code_unit_at(b, digits, last)?;
            let one = b.const_int(1);
            let odd = b.bit_and(last, one);
            let odd = eq_const(b, odd, 1);
            let next = code_unit_at(b, digits, cut)?;
            let above = gt_const(b, next, 53);
            let five = eq_const(b, next, 53);
            let more = gt_const(b, extra, 1);
            let past_half = b.bool_or(more, odd);
            let from_five = b.bool_and(five, past_half);
            let up = b.bool_or(above, from_five);
            branch(
                b,
                up,
                &[STR],
                |b| Ok(vec![call(b, "c_library_increment_digits", &[head], STR)?]),
                |_| Ok(vec![head]),
            )
        },
    )?;
    call(b, "runner_place_point", &[kept[0], decimals], STR)
}

// ---------------------------------------------------------------------------
// Colors
// ---------------------------------------------------------------------------

/// The channel of the color `c` that starts at bit `shift`, 0 to 255.
fn channel(b: B, c: ValueId, shift: i32) -> ValueId {
    let shift = b.const_int(shift);
    let shifted = b.shr(c, shift);
    let mask = b.const_int(0xff);
    b.bit_and(shifted, mask)
}

/// The channels red, green and blue of the color argument `x`.
fn channels(b: B, x: ValueId) -> Built<[ValueId; 3]> {
    let c = to_int(b, x)?;
    Ok([channel(b, c, 0), channel(b, c, 8), channel(b, c, 16)])
}

/// The color with these channels, each an integer from 0 to 255.
fn color(b: B, [red, green, blue]: [ValueId; 3]) -> ValueId {
    let eight = b.const_int(8);
    let sixteen = b.const_int(16);
    let green = b.shl(green, eight);
    let blue = b.shl(blue, sixteen);
    let low = b.bit_or(red, green);
    let c = b.bit_or(low, blue);
    b.coerce(c, FLOAT)
}

/// The channels of the color argument `x` as singles from 0 to 1, their maximum and its difference
/// from their minimum.
fn unit_channels(b: B, x: ValueId) -> Built<([ValueId; 3], ValueId, ValueId)> {
    let mut units = [x; 3];
    for (unit, channel) in units.iter_mut().zip(channels(b, x)?) {
        let channel = b.coerce(channel, FLOAT);
        let full = b.const_float(255.0);
        *unit = single_div(b, channel, full)?;
    }
    let [r, g, blue] = units;
    let max = float_op(b, "max_f64", &[r, g])?;
    let max = float_op(b, "max_f64", &[max, blue])?;
    let min = float_op(b, "min_f64", &[r, g])?;
    let min = float_op(b, "min_f64", &[min, blue])?;
    let range = single_sub(b, max, min)?;
    Ok((units, max, range))
}

/// `x`, which is not negative, on bytecode 17 and rounded half up before.
fn color_component(b: B, x: ValueId, runner: MeasuredRunner) -> Built<ValueId> {
    if runner.is_17() {
        return Ok(x);
    }
    let half = b.const_float(0.5);
    let raised = b.add(x, half)?;
    float_op(b, "floor_f64", &[raised])
}

fn attach_colors(module: &mut Module, runner: MeasuredRunner) -> Built<()> {
    body(module, "color_get_value", &[FLOAT], FLOAT, |b| {
        let x = b.param(0);
        let [red, green, blue] = channels(b, x)?.map(|c| b.coerce(c, FLOAT));
        let max = float_op(b, "max_f64", &[red, green])?;
        let max = float_op(b, "max_f64", &[max, blue])?;
        b.ret(Some(max));
        Ok(())
    })?;

    // 255 * (max - min) / max.
    body(module, "color_get_saturation", &[FLOAT], FLOAT, |b| {
        let x = b.param(0);
        let (_, max, range) = unit_channels(b, x)?;
        let zero = b.const_float(0.0);
        let black = b.cmp(CmpKind::Eq, max, zero);
        guard(b, black, |b| Ok(b.const_float(0.0)))?;
        let ratio = single_div(b, range, max)?;
        let full = b.const_float(255.0);
        let saturation = single_mul(b, ratio, full)?;
        let result = color_component(b, saturation, runner)?;
        b.ret(Some(result));
        Ok(())
    })?;

    // The angle of the color in the hexagon of hues, 0 to 360 scaled to 0 to 255. The Windows bytecode
    // 15 runner computes in the wider registers of the x87 unit and rounds only what it stores.
    body(module, "color_get_hue", &[FLOAT], FLOAT, |b| {
        let x = b.param(0);
        let ([red, green, blue], max, range) = unit_channels(b, x)?;
        let zero = b.const_float(0.0);
        let gray = b.cmp(CmpKind::Eq, range, zero);
        guard(b, gray, |b| Ok(b.const_float(0.0)))?;
        let x87 = runner.is_windows_15();
        // The difference of the two channels after the largest, and the angle of the largest.
        let is_red = b.cmp(CmpKind::Eq, red, max);
        let is_green = b.cmp(CmpKind::Eq, green, max);
        let first = b.select(is_green, blue, red, FLOAT);
        let first = b.select(is_red, green, first, FLOAT);
        let second = b.select(is_green, red, green, FLOAT);
        let second = b.select(is_red, blue, second, FLOAT);
        let two = b.const_float(120.0);
        let four = b.const_float(240.0);
        let base = b.select(is_green, two, four, FLOAT);
        let base = b.select(is_red, zero, base, FLOAT);
        let difference = b.sub(first, second)?;
        let sixty = b.const_float(60.0);
        let turn = b.const_float(360.0);
        let full = b.const_float(255.0);
        let offset = if x87 {
            let scaled = b.mul(difference, sixty)?;
            b.div(scaled, range)?
        } else {
            let difference = single(b, difference)?;
            let scaled = single_mul(b, difference, sixty)?;
            single_div(b, scaled, range)?
        };
        let angle = single_add(b, base, offset)?;
        let negative = b.cmp(CmpKind::Lt, angle, zero);
        let turned = single_add(b, angle, turn)?;
        let angle = b.select(negative, turned, angle, FLOAT);
        let hue = if x87 {
            let scaled = b.mul(angle, full)?;
            b.div(scaled, turn)?
        } else {
            let scaled = single_mul(b, angle, full)?;
            single_div(b, scaled, turn)?
        };
        let result = color_component(b, hue, runner)?;
        b.ret(Some(result));
        Ok(())
    })?;

    attach_make_color_hsv(module, runner)?;

    // Each channel is mixed on its own and keeps its low 8 bits, so an amount outside 0 to 1 wraps.
    body(module, "merge_color", &[FLOAT, FLOAT, FLOAT], FLOAT, |b| {
        let (x, y, amount) = (b.param(0), b.param(1), b.param(2));
        let finite = is_finite(b, amount)?;
        let zero = b.const_float(0.0);
        if !runner.reads_non_finite_as_zero() {
            let not_finite = b.not(finite);
            guard(b, not_finite, |_| Ok(zero))?;
        }
        let amount = b.select(finite, amount, zero, FLOAT);
        let amount = single(b, amount)?;
        let one = b.const_float(1.0);
        let from = channels(b, x)?.map(|c| b.coerce(c, FLOAT));
        let to = channels(b, y)?.map(|c| b.coerce(c, FLOAT));
        let mut mixed = from;
        let rest = single_sub(b, one, amount)?;
        for ((mixed, from), to) in mixed.iter_mut().zip(from).zip(to) {
            let sum = if runner.is_windows_15() {
                let from = b.mul(from, rest)?;
                let to = b.mul(to, amount)?;
                b.add(from, to)?
            } else {
                let from = single_mul(b, from, rest)?;
                let to = single_mul(b, to, amount)?;
                single_add(b, from, to)?
            };
            let rounded = float_op(b, "runner_round_f64", &[sum])?;
            let rounded = b.coerce(rounded, INT);
            *mixed = channel(b, rounded, 0);
        }
        let result = color(b, mixed);
        b.ret(Some(result));
        Ok(())
    })
}

/// `make_color_hsv`. Before bytecode 17 each component is an integer of which the low 8 bits count; on
/// bytecode 17 it is a number held in 0 to 255.
fn attach_make_color_hsv(module: &mut Module, runner: MeasuredRunner) -> Built<()> {
    helper(module, "runner_color_byte", &[FLOAT], INT, |b| {
        let x = b.param(0);
        // A NaN is 0: the conversion to an integer drops it.
        let half = b.const_float(0.5);
        let raised = single_add(b, x, half)?;
        let whole = float_op(b, "floor_f64", &[raised])?;
        let zero = b.const_float(0.0);
        let number = b.cmp(CmpKind::Ge, whole, zero);
        let kept = b.select(number, whole, zero, FLOAT);
        let result = b.coerce(kept, INT);
        b.ret(Some(result));
        Ok(())
    })?;
    body(
        module,
        "make_color_hsv",
        &[FLOAT, FLOAT, FLOAT],
        FLOAT,
        |b| {
            let mut components = [b.param(0), b.param(1), b.param(2)];
            for component in &mut components {
                *component = if runner.is_17() {
                    let zero = b.const_float(0.0);
                    let full = b.const_float(255.0);
                    let low = float_op(b, "max_f64", &[*component, zero])?;
                    float_op(b, "min_f64", &[low, full])?
                } else {
                    let whole = to_int(b, *component)?;
                    let low = channel(b, whole, 0);
                    b.coerce(low, FLOAT)
                };
            }
            let [hue, saturation, value] = components;
            let value = single(b, value)?;
            let full = b.const_float(255.0);
            let saturation = single_div(b, saturation, full)?;
            let turn = b.const_float(360.0);
            let sixty = b.const_float(60.0);
            let six = b.const_float(6.0);
            let zero = b.const_float(0.0);
            let one = b.const_float(1.0);
            // The hue in sixths of a turn: the sixth and the place in it.
            let angle = single_mul(b, hue, turn)?;
            let angle = single_div(b, angle, full)?;
            let sixths = single_div(b, angle, sixty)?;
            let whole_turn = b.cmp(CmpKind::Ge, sixths, six);
            let sixths = b.select(whole_turn, zero, sixths, FLOAT);
            let sixth = float_op(b, "floor_f64", &[sixths])?;
            let place = single_sub(b, sixths, sixth)?;
            let mut lowered = [saturation; 3];
            let from_place = single_mul(b, saturation, place)?;
            let rest = single_sub(b, one, place)?;
            let to_place = single_mul(b, saturation, rest)?;
            for (lowered, part) in lowered.iter_mut().zip([saturation, from_place, to_place]) {
                let kept = single_sub(b, one, part)?;
                let level = single_mul(b, value, kept)?;
                *lowered = call(b, "runner_color_byte", &[level], INT)?;
            }
            let [low, falling, rising] = lowered;
            let high = call(b, "runner_color_byte", &[value], INT)?;
            // The last sixth is also what a hue that is a NaN gives.
            let mut channels = [high, low, falling];
            for (number, sixth_channels) in [
                (0.0, [high, rising, low]),
                (1.0, [falling, high, low]),
                (2.0, [low, high, rising]),
                (3.0, [low, falling, high]),
                (4.0, [rising, low, high]),
            ] {
                let number = b.const_float(number);
                let here = b.cmp(CmpKind::Eq, sixth, number);
                for (channel, sixth_channel) in channels.iter_mut().zip(sixth_channels) {
                    *channel = b.select(here, sixth_channel, *channel, INT);
                }
            }
            let result = color(b, channels);
            b.ret(Some(result));
            Ok(())
        },
    )
}

// ---------------------------------------------------------------------------
// Geometry
// ---------------------------------------------------------------------------

/// Parameter `i` as the geometry functions read it: a single, a NaN and an infinity 0 on bytecode 15.
fn single_param(b: B, i: usize, runner: MeasuredRunner) -> Built<ValueId> {
    let x = b.param(i);
    let rounded = single(b, x)?;
    if !runner.reads_non_finite_as_zero() {
        return Ok(rounded);
    }
    let finite = is_finite(b, x)?;
    let zero = b.const_float(0.0);
    Ok(b.select(finite, rounded, zero, FLOAT))
}

fn attach_geometry(module: &mut Module, runner: MeasuredRunner) -> Built<()> {
    // The square of the distance from a point to the center, compared with the square of the radius:
    // 0 when the nearest point of the rectangle is outside the circle, 1 when every corner is inside,
    // else 2.
    helper(
        module,
        "runner_squared_distance",
        &[FLOAT, FLOAT, FLOAT, FLOAT],
        FLOAT,
        |b| {
            let (x, y, cx, cy) = (b.param(0), b.param(1), b.param(2), b.param(3));
            let dx = single_sub(b, x, cx)?;
            let dy = single_sub(b, y, cy)?;
            let xx = single_mul(b, dx, dx)?;
            let yy = single_mul(b, dy, dy)?;
            let sum = single_add(b, xx, yy)?;
            b.ret(Some(sum));
            Ok(())
        },
    )?;
    let floats = vec![FLOAT; 7];
    body(module, "rectangle_in_circle", &floats, FLOAT, |b| {
        let mut p = [b.param(0); 7];
        for (i, value) in p.iter_mut().enumerate() {
            *value = single_param(b, i, runner)?;
        }
        let [x1, y1, x2, y2, cx, cy, radius] = p;
        let squared = single_mul(b, radius, radius)?;
        // The second corner wins when the corners are the wrong way round.
        let mut nearest = |c: ValueId, low: ValueId, high: ValueId| {
            let after = b.cmp(CmpKind::Gt, c, low);
            let raised = b.select(after, c, low, FLOAT);
            let before = b.cmp(CmpKind::Lt, raised, high);
            b.select(before, raised, high, FLOAT)
        };
        let x = nearest(cx, x1, x2);
        let y = nearest(cy, y1, y2);
        let distance = call(b, "runner_squared_distance", &[x, y, cx, cy], FLOAT)?;
        let touches = b.cmp(CmpKind::Le, distance, squared);
        let outside = b.not(touches);
        guard(b, outside, |b| Ok(b.const_float(0.0)))?;
        let mut inside = b.const_bool(true);
        for (x, y) in [(x1, y1), (x2, y1), (x1, y2), (x2, y2)] {
            let distance = call(b, "runner_squared_distance", &[x, y, cx, cy], FLOAT)?;
            let corner = b.cmp(CmpKind::Le, distance, squared);
            inside = b.bool_and(inside, corner);
        }
        let one = b.const_float(1.0);
        let two = b.const_float(2.0);
        let result = b.select(inside, one, two, FLOAT);
        b.ret(Some(result));
        Ok(())
    })?;

    // The dot product over the product of the lengths. The Windows bytecode 15 runner rounds to a
    // single only the squared lengths and the lengths.
    for (name, size) in [
        ("dot_product_normalised", 2),
        ("dot_product_3d_normalised", 3),
    ] {
        let floats = vec![FLOAT; 2 * size];
        body(module, name, &floats, FLOAT, |b| {
            let mut p = vec![b.param(0); 2 * size];
            for (i, value) in p.iter_mut().enumerate() {
                *value = single_param(b, i, runner)?;
            }
            let (u, v) = p.split_at(size);
            let x87 = runner.is_windows_15();
            let product = |b: B, u: &[ValueId], v: &[ValueId]| -> Built<ValueId> {
                let mut sum = None;
                for (x, y) in u.iter().zip(v) {
                    let part = b.mul(*x, *y)?;
                    let part = if x87 { part } else { single(b, part)? };
                    sum = Some(match sum {
                        None => part,
                        Some(sum) if x87 => b.add(sum, part)?,
                        Some(sum) => single_add(b, sum, part)?,
                    });
                }
                sum.ok_or_else(|| CoreError::Project("a vector of no components".to_owned()))
            };
            let dot = product(b, u, v)?;
            let mut lengths = [dot; 2];
            for (length, vector) in lengths.iter_mut().zip([u, v]) {
                let squared = product(b, vector, vector)?;
                let squared = single(b, squared)?;
                let root = float_op(b, "sqrt_f64", &[squared])?;
                *length = single(b, root)?;
            }
            let scale = b.mul(lengths[0], lengths[1])?;
            let result = if x87 {
                b.div(dot, scale)?
            } else {
                let scale = single(b, scale)?;
                single_div(b, dot, scale)?
            };
            b.ret(Some(result));
            Ok(())
        })?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// File names
// ---------------------------------------------------------------------------

fn attach_filenames(module: &mut Module, runner: MeasuredRunner) -> Built<()> {
    // The unit position after the last `mark` in `s`, 0 when there is none. `mark` is one unit.
    helper(module, "runner_after_last", &[STR, INT], INT, |b| {
        let (s, mark) = (b.param(0), b.param(1));
        let length = string_length(b, s)?;
        let end = while_loop(
            b,
            &[INT],
            &[length],
            |b, state| {
                let some = gt_const(b, state[0], 0);
                let different = branch(
                    b,
                    some,
                    &[BOOL],
                    |b| {
                        let before = add_const(b, state[0], -1)?;
                        let c = code_unit_at(b, s, before)?;
                        Ok(vec![b.cmp(CmpKind::Ne, c, mark)])
                    },
                    |b| Ok(vec![b.const_bool(false)]),
                )?;
                Ok(different[0])
            },
            |b, state| Ok(vec![add_const(b, state[0], -1)?]),
        )?;
        b.ret(Some(end[0]));
        Ok(())
    })?;

    // What follows the last separator. The bytecode 15 runners look for `/` only when there is no
    // `\`.
    let bytecode_15 = matches!(
        runner,
        MeasuredRunner::Windows15 { .. } | MeasuredRunner::Linux15 { .. }
    );
    body(module, "filename_name", &[STR], STR, |b| {
        let s = b.param(0);
        let backslash = b.const_int(92);
        let slash = b.const_int(47);
        let after_backslash = call(b, "runner_after_last", &[s, backslash], INT)?;
        let after_slash = call(b, "runner_after_last", &[s, slash], INT)?;
        let backslash_wins = if bytecode_15 {
            gt_const(b, after_backslash, 0)
        } else {
            b.cmp(CmpKind::Gt, after_backslash, after_slash)
        };
        let start = b.select(backslash_wins, after_backslash, after_slash, INT);
        let length = string_length(b, s)?;
        let name = slice(b, s, start, length)?;
        b.ret(Some(name));
        Ok(())
    })?;

    // From the last point on, `""` when there is none. Only the Windows bytecode 15 runner looks in
    // the name alone, so on the others a point in a directory counts. Linux build 1763 stops on most
    // names.
    if runner != (MeasuredRunner::Linux15 { build: 1763 }) {
        body(module, "filename_ext", &[STR], STR, |b| {
            let mut s = b.param(0);
            if runner.is_windows_15() {
                s = call(b, "filename_name", &[s], STR)?;
            }
            let point = b.const_int(46);
            let after = call(b, "runner_after_last", &[s, point], INT)?;
            let none = eq_const(b, after, 0);
            guard(b, none, |b| Ok(b.const_string("")))?;
            let start = add_const(b, after, -1)?;
            let length = string_length(b, s)?;
            let extension = slice(b, s, start, length)?;
            b.ret(Some(extension));
            Ok(())
        })?;
    }

    // The runners before bytecode 17 return an empty string or stop. A new extension with no point is
    // given one only when the name has no extension to replace.
    if runner.is_17() {
        body(module, "filename_change_ext", &[STR, STR], STR, |b| {
            let (s, new) = (b.param(0), b.param(1));
            let point = b.const_int(46);
            let after = call(b, "runner_after_last", &[s, point], INT)?;
            let replaces = gt_const(b, after, 0);
            guard(b, replaces, |b| {
                let end = add_const(b, after, -1)?;
                let zero = b.const_int(0);
                let stem = slice(b, s, zero, end)?;
                concat(b, stem, new)
            })?;
            let nothing = is_empty(b, new);
            guard(b, nothing, |_| Ok(s))?;
            let zero = b.const_int(0);
            let first = code_unit_at(b, new, zero)?;
            let has_point = eq_const(b, first, 46);
            let none = b.const_string("");
            let point = b.const_string(".");
            let separator = b.select(has_point, none, point, STR);
            let head = concat(b, s, separator)?;
            let result = concat(b, head, new)?;
            b.ret(Some(result));
            Ok(())
        })?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Units of sound and time (bytecode 17)
// ---------------------------------------------------------------------------

fn attach_units(module: &mut Module) -> Built<()> {
    body(module, "db_to_lin", &[FLOAT], FLOAT, |b| {
        let x = b.param(0);
        let twenty = b.const_float(20.0);
        let ten = b.const_float(10.0);
        let exponent = b.div(x, twenty)?;
        let result = float_op(b, "pow_f64", &[ten, exponent])?;
        b.ret(Some(result));
        Ok(())
    })?;
    // `lin_to_db` is 20 times the logarithm rounded correctly, which `log10_f64` does not promise: 44
    // of 217 results are a unit in the last place off. It has no body.
    for name in ["time_bpm_to_seconds", "time_seconds_to_bpm"] {
        body(module, name, &[FLOAT], FLOAT, |b| {
            let x = b.param(0);
            let zero = b.const_float(0.0);
            let sixty = b.const_float(60.0);
            let infinity = b.const_float(f64::INFINITY);
            let positive = b.cmp(CmpKind::Gt, x, zero);
            let quotient = b.div(sixty, x)?;
            let result = b.select(positive, quotient, infinity, FLOAT);
            b.ret(Some(result));
            Ok(())
        })?;
    }
    Ok(())
}
