//! Bodies of the arithmetic, trigonometry, points, rectangles, color channels and matrices.
//!
//! Many compute in singles, before bytecode 17 the trigonometric ones too: each `single*` is a point
//! where the runner stores one. The Windows bytecode 15 runners keep what they do not store in the wider
//! registers of the x87 unit, so they round at fewer points than the others.
//!
//! What these bodies do not reproduce, besides what `function_bodies.rs` lists:
//!
//! - **An argument outside the domain.** `sqrt`, `arcsin`, `arccos`, `darcsin` and `darccos` stop the
//!   runner with an error; the body returns a NaN, since the IR cannot raise one (TODO.md).
//! - **The last bit of a transcendental function.** Neither the runner's C library nor the target's
//!   mathematics rounds these correctly, so a double result may be a unit in the last place off.
//! - **An angle of 10^15 or more on Windows bytecode 15**, which the x87 unit reduces with an
//!   approximation of pi.

use std::f64::consts::{LN_2, PI};

use super::*;

/// Attach `name` inlined where the arguments are read as they are, else as a function of its own, since
/// each argument is then a test.
fn expression<F>(
    module: &mut Module,
    runner: MeasuredRunner,
    name: &str,
    params: &[Type],
    ret: Type,
    build: F,
) -> Built<()>
where
    F: FnOnce(B) -> Built<()>,
{
    if runner.reads_non_finite_real_as_zero() {
        body(module, name, params, ret, build)
    } else {
        inline_body(module, name, params, ret, build)
    }
}

/// How far outside its domain an argument is still accepted on bytecode 17 (by `sqrt` from
/// 2024 on), and how far from 0 a trigonometric result is 0 before 2023.
const TOLERANCE: f64 = 0.00001;

/// `arccos(-1)` on Linux.
const ARCCOS_OF_MINUS_ONE: f64 = f64::from_bits(4614256656614686720);

pub(super) fn attach(module: &mut Module, runner: MeasuredRunner) -> Built<()> {
    attach_arithmetic(module, runner)?;
    attach_trigonometry(module, runner)?;
    attach_points(module, runner)?;
    attach_rectangles(module, runner)?;
    attach_channels(module, runner)?;
    attach_matrix(module, runner)
}

/// The number argument `i` of a function that computes in doubles.
pub(super) fn real_param(b: B, i: usize, runner: MeasuredRunner) -> Built<ValueId> {
    let x = b.param(i);
    if !runner.reads_non_finite_real_as_zero() {
        return Ok(x);
    }
    let finite = is_finite(b, x)?;
    let zero = b.const_float(0.0);
    Ok(b.select(finite, x, zero, FLOAT))
}

fn single_params<const N: usize>(b: B, runner: MeasuredRunner) -> Built<[ValueId; N]> {
    let mut p = [b.param(0); N];
    for (i, value) in p.iter_mut().enumerate() {
        *value = single_param(b, i, runner)?;
    }
    Ok(p)
}

/// An intermediate result in singles, which the Windows bytecode 15 runners do not round.
fn stored(b: B, x: ValueId, runner: MeasuredRunner) -> Built<ValueId> {
    if runner.is_windows_15() {
        Ok(x)
    } else {
        single(b, x)
    }
}

fn compare_const(b: B, kind: CmpKind, x: ValueId, k: f64) -> ValueId {
    let k = b.const_float(k);
    b.cmp(kind, x, k)
}

// ---------------------------------------------------------------------------
// Arithmetic
// ---------------------------------------------------------------------------

fn attach_arithmetic(module: &mut Module, runner: MeasuredRunner) -> Built<()> {
    for (name, builtin) in [
        ("abs", "abs_f64"),
        ("floor", "floor_f64"),
        ("ceil", "ceil_f64"),
        ("exp", "exp_f64"),
        ("ln", "ln_f64"),
        ("log10", "log10_f64"),
    ] {
        expression(module, runner, name, &[FLOAT], FLOAT, |b| {
            let x = real_param(b, 0, runner)?;
            let result = float_op(b, builtin, &[x])?;
            b.ret(Some(result));
            Ok(())
        })?;
    }
    expression(module, runner, "sqr", &[FLOAT], FLOAT, |b| {
        let x = real_param(b, 0, runner)?;
        let result = b.mul(x, x)?;
        b.ret(Some(result));
        Ok(())
    })?;
    // -1 for a NaN, and 0 for a negative zero.
    body(module, "sign", &[FLOAT], FLOAT, |b| {
        let x = real_param(b, 0, runner)?;
        let one = b.const_float(1.0);
        let zero = b.const_float(0.0);
        let minus_one = b.const_float(-1.0);
        let positive = b.cmp(CmpKind::Gt, x, zero);
        let none = b.cmp(CmpKind::Eq, x, zero);
        let result = b.select(none, zero, minus_one, FLOAT);
        let result = b.select(positive, one, result, FLOAT);
        b.ret(Some(result));
        Ok(())
    })?;
    // The remainder of the division by 1 has the sign of `x`, a zero too; that of an infinity is a
    // NaN where the runner gives a zero.
    body(module, "frac", &[FLOAT], FLOAT, |b| {
        let x = real_param(b, 0, runner)?;
        let one = b.const_float(1.0);
        let remainder = b.rem(x, one)?;
        let size = float_op(b, "abs_f64", &[x])?;
        let infinite = compare_const(b, CmpKind::Eq, size, f64::INFINITY);
        let zero = b.div(one, x)?;
        let result = b.select(infinite, zero, remainder, FLOAT);
        b.ret(Some(result));
        Ok(())
    })?;
    body(module, "sqrt", &[FLOAT], FLOAT, |b| {
        let x = real_param(b, 0, runner)?;
        let root = float_op(b, "sqrt_f64", &[x])?;
        let result = if runner.is_17_from(2024, 1) {
            let zero = b.const_float(0.0);
            let above = compare_const(b, CmpKind::Ge, x, -TOLERANCE);
            let negative = b.cmp(CmpKind::Le, x, zero);
            let near = b.bool_and(above, negative);
            b.select(near, zero, root, FLOAT)
        } else {
            root
        };
        b.ret(Some(result));
        Ok(())
    })?;
    expression(module, runner, "log2", &[FLOAT], FLOAT, |b| {
        let x = real_param(b, 0, runner)?;
        let logarithm = float_op(b, "ln_f64", &[x])?;
        let ln_2 = b.const_float(LN_2);
        let result = b.div(logarithm, ln_2)?;
        b.ret(Some(result));
        Ok(())
    })?;
    expression(module, runner, "logn", &[FLOAT, FLOAT], FLOAT, |b| {
        let (n, x) = (real_param(b, 0, runner)?, real_param(b, 1, runner)?);
        let logarithm = float_op(b, "ln_f64", &[x])?;
        let base = float_op(b, "ln_f64", &[n])?;
        let result = b.div(logarithm, base)?;
        b.ret(Some(result));
        Ok(())
    })?;
    // 1 to the power of anything is 1, and -1 to that of an infinity, where `pow_f64` gives a NaN for a NaN and an infinity. A NaN to the
    // power of 0 is 1 too, but on Windows bytecode 15 every NaN gives a NaN.
    body(module, "power", &[FLOAT, FLOAT], FLOAT, |b| {
        let (x, y) = (real_param(b, 0, runner)?, real_param(b, 1, runner)?);
        let power = float_op(b, "pow_f64", &[x, y])?;
        let one = b.const_float(1.0);
        let of_one = b.cmp(CmpKind::Eq, x, one);
        let of_minus_one = compare_const(b, CmpKind::Eq, x, -1.0);
        let size = float_op(b, "abs_f64", &[y])?;
        let infinite = compare_const(b, CmpKind::Eq, size, f64::INFINITY);
        let of_minus_one = b.bool_and(of_minus_one, infinite);
        let of_one = b.bool_or(of_one, of_minus_one);
        let mut result = b.select(of_one, one, power, FLOAT);
        if runner.is_windows_15() {
            let x_is_number = b.cmp(CmpKind::Eq, x, x);
            let y_is_number = b.cmp(CmpKind::Eq, y, y);
            let numbers = b.bool_and(x_is_number, y_is_number);
            let nan = b.const_float(f64::NAN);
            result = b.select(numbers, result, nan, FLOAT);
        }
        b.ret(Some(result));
        Ok(())
    })?;
    // A comparison with a NaN is false, so a NaN limit does not limit.
    body(module, "clamp", &[FLOAT, FLOAT, FLOAT], FLOAT, |b| {
        let x = real_param(b, 0, runner)?;
        let (low, high) = (real_param(b, 1, runner)?, real_param(b, 2, runner)?);
        let below = b.cmp(CmpKind::Lt, x, low);
        let raised = b.select(below, low, x, FLOAT);
        let above = b.cmp(CmpKind::Gt, raised, high);
        let result = b.select(above, high, raised, FLOAT);
        b.ret(Some(result));
        Ok(())
    })?;
    expression(module, runner, "lerp", &[FLOAT, FLOAT, FLOAT], FLOAT, |b| {
        let (x, y) = (real_param(b, 0, runner)?, real_param(b, 1, runner)?);
        let amount = real_param(b, 2, runner)?;
        let range = b.sub(y, x)?;
        let part = b.mul(range, amount)?;
        let result = b.add(x, part)?;
        b.ret(Some(result));
        Ok(())
    })?;
    attach_folds(module, runner)
}

/// The function `max`, `min` and `mean` apply to what they have so far and the next argument; the
/// translation of a call folds them over its arguments.
fn attach_folds(module: &mut Module, runner: MeasuredRunner) -> Built<()> {
    for (name, kind) in [
        ("runner_max_f64", CmpKind::Gt),
        ("runner_min_f64", CmpKind::Lt),
    ] {
        body(module, name, &[FLOAT, FLOAT], FLOAT, |b| {
            let (so_far, next) = (b.param(0), b.param(1));
            // Build 466 compares a NaN and an infinity as 0, and returns them.
            let (x, y) = (real_param(b, 0, runner)?, real_param(b, 1, runner)?);
            let further = b.cmp(kind, y, x);
            let result = b.select(further, next, so_far, FLOAT);
            b.ret(Some(result));
            Ok(())
        })?;
    }
    // The sum starts at 0, so that of negative zeros is 0.
    expression(
        module,
        runner,
        "runner_sum_f64",
        &[FLOAT, FLOAT],
        FLOAT,
        |b| {
            let (so_far, next) = (b.param(0), real_param(b, 1, runner)?);
            let sum = b.add(so_far, next)?;
            b.ret(Some(sum));
            Ok(())
        },
    )
}

// ---------------------------------------------------------------------------
// Trigonometry
// ---------------------------------------------------------------------------

/// The angle `degrees`, a single, in radians as the runner rounds it.
fn single_radians(b: B, degrees: ValueId, runner: MeasuredRunner) -> Built<ValueId> {
    let pi = b.const_float(f64::from(std::f32::consts::PI));
    let half_turn = b.const_float(180.0);
    let product = b.mul(degrees, pi)?;
    let product = stored(b, product, runner)?;
    single_div(b, product, half_turn)
}

/// `x`, a single, or 0 when it is within [`TOLERANCE`] of it.
fn near_zero_as_zero(b: B, x: ValueId) -> Built<ValueId> {
    let size = float_op(b, "abs_f64", &[x])?;
    let near = compare_const(b, CmpKind::Lt, size, TOLERANCE);
    let zero = b.const_float(0.0);
    Ok(b.select(near, zero, x, FLOAT))
}

/// The functions of bytecode 17, which compute in doubles; the runtimes of 2022 return 0 for a result
/// near it.
fn attach_trigonometry(module: &mut Module, runner: MeasuredRunner) -> Built<()> {
    if !runner.is_17() {
        return attach_single_trigonometry(module, runner);
    }
    for (name, factor, divisor) in [("degtorad", PI, 180.0), ("radtodeg", 180.0, PI)] {
        expression(module, runner, name, &[FLOAT], FLOAT, |b| {
            let x = real_param(b, 0, runner)?;
            let result = scaled(b, x, factor, divisor)?;
            b.ret(Some(result));
            Ok(())
        })?;
    }
    for (name, builtin, degrees) in [
        ("sin", "sin_f64", false),
        ("cos", "cos_f64", false),
        ("tan", "tan_f64", false),
        ("dsin", "sin_f64", true),
        ("dcos", "cos_f64", true),
        ("dtan", "tan_f64", true),
    ] {
        if runner.is_2022_1() {
            break;
        }
        expression(module, runner, name, &[FLOAT], FLOAT, |b| {
            let mut x = real_param(b, 0, runner)?;
            if degrees {
                x = scaled(b, x, PI, 180.0)?;
            }
            let result = float_op(b, builtin, &[x])?;
            let result = if runner.is_before_2023() {
                near_zero_as_zero(b, result)?
            } else {
                result
            };
            b.ret(Some(result));
            Ok(())
        })?;
    }
    // `x`, or 1 with its sign when it is outside -1 to 1 by no more than the tolerance.
    helper(module, "runner_near_domain", &[FLOAT], FLOAT, |b| {
        let x = b.param(0);
        let size = float_op(b, "abs_f64", &[x])?;
        let outside = compare_const(b, CmpKind::Gt, size, 1.0);
        let near = compare_const(b, CmpKind::Le, size, 1.0 + TOLERANCE);
        let near = b.bool_and(outside, near);
        let limit = float_op(b, "sign_f64", &[x])?;
        let result = b.select(near, limit, x, FLOAT);
        b.ret(Some(result));
        Ok(())
    })?;
    for (name, builtin, degrees) in [
        ("arcsin", "asin_f64", false),
        ("arccos", "acos_f64", false),
        ("darcsin", "asin_f64", true),
        ("darccos", "acos_f64", true),
    ] {
        body(module, name, &[FLOAT], FLOAT, |b| {
            let x = real_param(b, 0, runner)?;
            let mut x = float_op(b, "runner_near_domain", &[x])?;
            // Of the four only `arcsin` reads its argument as a single.
            if name == "arcsin" {
                x = single(b, x)?;
            }
            let mut result = float_op(b, builtin, &[x])?;
            if degrees {
                result = scaled(b, result, 180.0, PI)?;
            }
            let result = if runner.is_before_2023() {
                near_zero_as_zero(b, result)?
            } else {
                result
            };
            b.ret(Some(result));
            Ok(())
        })?;
    }
    for (name, degrees) in [("arctan", false), ("darctan", true)] {
        expression(module, runner, name, &[FLOAT], FLOAT, |b| {
            let x = real_param(b, 0, runner)?;
            let mut result = float_op(b, "atan_f64", &[x])?;
            if degrees {
                result = scaled(b, result, 180.0, PI)?;
            }
            let result = if runner.is_before_2023() {
                near_zero_as_zero(b, result)?
            } else {
                result
            };
            b.ret(Some(result));
            Ok(())
        })?;
    }
    for (name, degrees) in [("arctan2", false), ("darctan2", true)] {
        expression(module, runner, name, &[FLOAT, FLOAT], FLOAT, |b| {
            let (y, x) = (real_param(b, 0, runner)?, real_param(b, 1, runner)?);
            let mut result = float_op(b, "atan2_f64", &[y, x])?;
            if degrees {
                result = scaled(b, result, 180.0, PI)?;
            }
            let result = if runner.is_before_2023() {
                near_zero_as_zero(b, result)?
            } else {
                result
            };
            b.ret(Some(result));
            Ok(())
        })?;
    }
    Ok(())
}

/// `x * factor / divisor`: the runner multiplies first, which rounds differently from a multiplication
/// by the quotient.
fn scaled(b: B, x: ValueId, factor: f64, divisor: f64) -> Built<ValueId> {
    let factor = b.const_float(factor);
    let divisor = b.const_float(divisor);
    let product = b.mul(x, factor)?;
    b.div(product, divisor)
}

/// The functions of bytecode 15 and 16, which compute in singles and return 0 for a result near it.
fn attach_single_trigonometry(module: &mut Module, runner: MeasuredRunner) -> Built<()> {
    let pi = f64::from(std::f32::consts::PI);
    for (name, factor, divisor) in [("degtorad", pi, 180.0), ("radtodeg", 180.0, pi)] {
        body(module, name, &[FLOAT], FLOAT, |b| {
            let x = real_param(b, 0, runner)?;
            let result = scaled(b, x, factor, divisor)?;
            b.ret(Some(result));
            Ok(())
        })?;
    }
    for (name, builtin, degrees) in [
        ("sin", "sin_f64", false),
        ("cos", "cos_f64", false),
        ("tan", "tan_f64", false),
        ("dsin", "sin_f64", true),
        ("dcos", "cos_f64", true),
        ("dtan", "tan_f64", true),
    ] {
        body(module, name, &[FLOAT], FLOAT, |b| {
            let mut x = single_param(b, 0, runner)?;
            if degrees {
                x = single_radians(b, x, runner)?;
            }
            let result = float_op(b, builtin, &[x])?;
            let result = single(b, result)?;
            let result = near_zero_as_zero(b, result)?;
            b.ret(Some(result));
            Ok(())
        })?;
    }
    let degrees_of = |b: B, radians: ValueId| -> Built<ValueId> {
        let half_turn = b.const_float(180.0);
        let pi = b.const_float(pi);
        let product = b.mul(radians, half_turn)?;
        let product = stored(b, product, runner)?;
        single_div(b, product, pi)
    };
    for (name, builtin, degrees) in [
        ("arcsin", "asin_f64", false),
        ("arccos", "acos_f64", false),
        ("arctan", "atan_f64", false),
        ("darcsin", "asin_f64", true),
        ("darccos", "acos_f64", true),
        ("darctan", "atan_f64", true),
    ] {
        body(module, name, &[FLOAT], FLOAT, |b| {
            let x = single_param(b, 0, runner)?;
            let result = float_op(b, builtin, &[x])?;
            let mut result = single(b, result)?;
            if name == "arccos" && runner.is_linux() {
                // What its `acosf` returns is no single.
                let left = compare_const(b, CmpKind::Eq, x, -1.0);
                let half_turn = b.const_float(ARCCOS_OF_MINUS_ONE);
                result = b.select(left, half_turn, result, FLOAT);
            }
            if degrees {
                result = degrees_of(b, result)?;
            }
            let result = near_zero_as_zero(b, result)?;
            b.ret(Some(result));
            Ok(())
        })?;
    }
    for (name, degrees) in [("arctan2", false), ("darctan2", true)] {
        body(module, name, &[FLOAT, FLOAT], FLOAT, |b| {
            let [y, x] = single_params(b, runner)?;
            let mut result = float_op(b, "atan2_f64", &[y, x])?;
            // Two infinities, of singles, have no angle on Windows.
            if runner.is_windows_15() {
                let size_y = float_op(b, "abs_f64", &[y])?;
                let size_x = float_op(b, "abs_f64", &[x])?;
                let infinite_y = compare_const(b, CmpKind::Eq, size_y, f64::INFINITY);
                let infinite_x = compare_const(b, CmpKind::Eq, size_x, f64::INFINITY);
                let undefined = b.bool_and(infinite_y, infinite_x);
                let nan = b.const_float(f64::NAN);
                result = b.select(undefined, nan, result, FLOAT);
            }
            let mut result = single(b, result)?;
            if degrees {
                result = degrees_of(b, result)?;
            }
            let result = near_zero_as_zero(b, result)?;
            b.ret(Some(result));
            Ok(())
        })?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Points
// ---------------------------------------------------------------------------

/// The square of the distance of two points given by singles.
fn squared_distance(
    b: B,
    from: &[ValueId],
    to: &[ValueId],
    runner: MeasuredRunner,
) -> Built<ValueId> {
    let mut sum = None;
    for (from, to) in from.iter().zip(to) {
        let side = single_sub(b, *to, *from)?;
        let square = b.mul(side, side)?;
        let square = stored(b, square, runner)?;
        sum = Some(match sum {
            None => square,
            Some(sum) => {
                let sum = b.add(sum, square)?;
                stored(b, sum, runner)?
            }
        });
    }
    let sum = sum.ok_or_else(|| CoreError::Project("a point of no coordinates".to_owned()))?;
    if runner.is_windows_15() {
        single(b, sum)
    } else {
        Ok(sum)
    }
}

/// The square root `point_distance` and `point_distance_3d` return.
fn distance(b: B, squared: ValueId, runner: MeasuredRunner) -> Built<ValueId> {
    let root = float_op(b, "sqrt_f64", &[squared])?;
    if runner.is_linux() {
        // Not rounded to a single.
        Ok(root)
    } else {
        single(b, root)
    }
}

fn attach_points(module: &mut Module, runner: MeasuredRunner) -> Built<()> {
    body(module, "point_distance", &[FLOAT; 4], FLOAT, |b| {
        let p: [ValueId; 4] = single_params(b, runner)?;
        let squared = squared_distance(b, &p[..2], &p[2..], runner)?;
        let result = distance(b, squared, runner)?;
        b.ret(Some(result));
        Ok(())
    })?;
    body(module, "point_distance_3d", &[FLOAT; 6], FLOAT, |b| {
        let p: [ValueId; 6] = single_params(b, runner)?;
        let squared = squared_distance(b, &p[..3], &p[3..], runner)?;
        let result = distance(b, squared, runner)?;
        b.ret(Some(result));
        Ok(())
    })?;
    // 0 is to the right and the angle grows counterclockwise with y pointing down, from 0 to 360.
    body(module, "point_direction", &[FLOAT; 4], FLOAT, |b| {
        let [x1, y1, x2, y2] = single_params(b, runner)?;
        let dx = single_sub(b, x2, x1)?;
        let dy = single_sub(b, y2, y1)?;
        let zero = b.const_float(0.0);
        let vertical = b.cmp(CmpKind::Eq, dx, zero);
        guard(b, vertical, |b| {
            let down = compare_const(b, CmpKind::Gt, dy, 0.0);
            let up = compare_const(b, CmpKind::Lt, dy, 0.0);
            let below = b.const_float(270.0);
            let above = b.const_float(90.0);
            let result = b.select(up, above, zero, FLOAT);
            Ok(b.select(down, below, result, FLOAT))
        })?;
        let angle = float_op(b, "atan2_f64", &[dy, dx])?;
        let angle = single(b, angle)?;
        let half_turn = b.const_float(180.0);
        let pi = b.const_float(f64::from(std::f32::consts::PI));
        let product = b.mul(angle, half_turn)?;
        let product = stored(b, product, runner)?;
        let degrees = single_div(b, product, pi)?;
        let clockwise = b.cmp(CmpKind::Gt, degrees, zero);
        let turn = b.const_float(360.0);
        let rest = single_sub(b, turn, degrees)?;
        // A negative zero to the right.
        let negated = b.neg(degrees)?;
        let result = b.select(clockwise, rest, negated, FLOAT);
        b.ret(Some(result));
        Ok(())
    })?;
    // From -180 to 180, by the remainder of the division by 360.
    body(module, "angle_difference", &[FLOAT; 2], FLOAT, |b| {
        let [to, from] = single_params(b, runner)?;
        let turn = b.const_float(360.0);
        let shift = b.const_float(540.0);
        let half_turn = b.const_float(180.0);
        let difference = single_sub(b, to, from)?;
        let difference = b.rem(difference, turn)?;
        let shifted = single_add(b, difference, shift)?;
        let shifted = b.rem(shifted, turn)?;
        let result = single_sub(b, shifted, half_turn)?;
        b.ret(Some(result));
        Ok(())
    })?;
    // A component within 0.0001 of 0 is 0, whatever the length.
    for (name, builtin) in [("lengthdir_x", "cos_f64"), ("lengthdir_y", "sin_f64")] {
        body(module, name, &[FLOAT; 2], FLOAT, |b| {
            let [length, direction] = single_params(b, runner)?;
            let radians = single_radians(b, direction, runner)?;
            let part = float_op(b, builtin, &[radians])?;
            let part = single(b, part)?;
            let mut result = single_mul(b, length, part)?;
            if name == "lengthdir_y" {
                result = b.neg(result)?;
            }
            let size = float_op(b, "abs_f64", &[result])?;
            let near = compare_const(b, CmpKind::Lt, size, 0.0001);
            // Keeps the sign.
            let zero = b.const_float(0.0);
            let zero = b.mul(result, zero)?;
            let result = b.select(near, zero, result, FLOAT);
            b.ret(Some(result));
            Ok(())
        })?;
    }
    for (name, size) in [("dot_product", 2), ("dot_product_3d", 3)] {
        expression(module, runner, name, &vec![FLOAT; 2 * size], FLOAT, |b| {
            let mut p = Vec::new();
            for i in 0..2 * size {
                p.push(real_param(b, i, runner)?);
            }
            // Build 466 multiplies the first argument with the second and the third with the fourth.
            if name == "dot_product" && runner == (MeasuredRunner::Windows15 { build: 466 }) {
                p.swap(1, 2);
            }
            let mut sum = b.mul(p[0], p[size])?;
            for i in 1..size {
                let product = b.mul(p[i], p[size + i])?;
                sum = b.add(sum, product)?;
            }
            b.ret(Some(sum));
            Ok(())
        })?;
    }
    body(module, "point_in_circle", &[FLOAT; 5], BOOL, |b| {
        let [x, y, cx, cy, radius] = single_params(b, runner)?;
        let squared = if runner.is_windows_15() {
            // Unlike `point_distance`, which stores the sides.
            let dx = b.sub(x, cx)?;
            let dy = b.sub(y, cy)?;
            let xx = b.mul(dx, dx)?;
            let yy = b.mul(dy, dy)?;
            let sum = b.add(xx, yy)?;
            single(b, sum)?
        } else {
            squared_distance(b, &[x, y], &[cx, cy], runner)?
        };
        let root = float_op(b, "sqrt_f64", &[squared])?;
        let result = single(b, root)?;
        let result = b.cmp(CmpKind::Le, result, radius);
        b.ret(Some(result));
        Ok(())
    })?;
    // By the barycentric coordinates of the point; an edge between the second and the third corner is
    // outside, the other two are inside. A triangle of no area has none.
    body(module, "point_in_triangle", &[FLOAT; 8], BOOL, |b| {
        let singles = !runner.is_17_from(2024, 1);
        let mut p = [b.param(0); 8];
        for (i, value) in p.iter_mut().enumerate() {
            *value = if singles {
                single_param(b, i, runner)?
            } else {
                real_param(b, i, runner)?
            };
        }
        let round = |b: B, x: ValueId| if singles { single(b, x) } else { Ok(x) };
        let [px, py, x1, y1, x2, y2, x3, y3] = p;
        let mut side = |x: ValueId, y: ValueId| -> Built<(ValueId, ValueId)> {
            let dx = b.sub(x, x1)?;
            let dy = b.sub(y, y1)?;
            Ok((round(b, dx)?, round(b, dy)?))
        };
        let (third, second, point) = (side(x3, y3)?, side(x2, y2)?, side(px, py)?);
        // `p * q - r * s` or `p * q + r * s`.
        let products = |b: B, [p, q, r, s]: [ValueId; 4], minus: bool| -> Built<ValueId> {
            let first = b.mul(p, q)?;
            let first = round(b, first)?;
            let second = b.mul(r, s)?;
            let second = round(b, second)?;
            let result = if minus {
                b.sub(first, second)?
            } else {
                b.add(first, second)?
            };
            round(b, result)
        };
        let mut dot =
            |u: (ValueId, ValueId), v: (ValueId, ValueId)| products(b, [u.0, v.0, u.1, v.1], false);
        let d00 = dot(third, third)?;
        let d01 = dot(third, second)?;
        let d02 = dot(third, point)?;
        let d11 = dot(second, second)?;
        let d12 = dot(second, point)?;
        let one = b.const_float(1.0);
        let area = products(b, [d00, d11, d01, d01], true)?;
        let inverse = b.div(one, area)?;
        let inverse = round(b, inverse)?;
        let u = products(b, [d11, d02, d01, d12], true)?;
        let u = b.mul(u, inverse)?;
        let u = round(b, u)?;
        let v = products(b, [d00, d12, d01, d02], true)?;
        let v = b.mul(v, inverse)?;
        let v = round(b, v)?;
        let sum = b.add(u, v)?;
        let sum = round(b, sum)?;
        let u_inside = compare_const(b, CmpKind::Ge, u, 0.0);
        let v_inside = compare_const(b, CmpKind::Ge, v, 0.0);
        let below = b.cmp(CmpKind::Lt, sum, one);
        let inside = b.bool_and(u_inside, v_inside);
        let result = b.bool_and(inside, below);
        b.ret(Some(result));
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// Rectangles
// ---------------------------------------------------------------------------

fn between(b: B, x: ValueId, low: ValueId, high: ValueId) -> ValueId {
    let from = b.cmp(CmpKind::Ge, x, low);
    let to = b.cmp(CmpKind::Le, x, high);
    b.bool_and(from, to)
}

fn attach_rectangles(module: &mut Module, runner: MeasuredRunner) -> Built<()> {
    body(module, "point_in_rectangle", &[FLOAT; 6], BOOL, |b| {
        let [x, y, x1, y1, x2, y2] = single_params(b, runner)?;
        let inside_x = between(b, x, x1, x2);
        let inside_y = between(b, y, y1, y2);
        let result = b.bool_and(inside_x, inside_y);
        b.ret(Some(result));
        Ok(())
    })?;
    // 1 when the first rectangle is inside the second, 2 when they only overlap, else 0. The corners
    // of both may come in any order.
    body(module, "rectangle_in_rectangle", &[FLOAT; 8], FLOAT, |b| {
        let p: [ValueId; 8] = single_params(b, runner)?;
        let mut axes = Vec::new();
        for axis in 0..2 {
            let mut ordered = |from: ValueId, to: ValueId| {
                let swapped = b.cmp(CmpKind::Gt, from, to);
                let low = b.select(swapped, to, from, FLOAT);
                (low, b.select(swapped, from, to, FLOAT))
            };
            let (s1, s2) = ordered(p[axis], p[axis + 2]);
            let (d1, d2) = ordered(p[axis + 4], p[axis + 6]);
            // Asked of each end on its own: a NaN end is between nothing.
            let low_inside = between(b, s1, d1, d2);
            let high_inside = between(b, s2, d1, d2);
            let low_around = between(b, d1, s1, s2);
            let high_around = between(b, d2, s1, s2);
            let inside = b.bool_and(low_inside, high_inside);
            let either = b.bool_or(low_inside, high_inside);
            let around = b.bool_or(low_around, high_around);
            axes.push((inside, b.bool_or(either, around)));
        }
        let inside = b.bool_and(axes[0].0, axes[1].0);
        let overlap = b.bool_and(axes[0].1, axes[1].1);
        let (zero, one, two) = (b.const_float(0.0), b.const_float(1.0), b.const_float(2.0));
        let result = b.select(overlap, two, zero, FLOAT);
        let result = b.select(inside, one, result, FLOAT);
        b.ret(Some(result));
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// Color channels
// ---------------------------------------------------------------------------

fn attach_channels(module: &mut Module, runner: MeasuredRunner) -> Built<()> {
    for (name, shift) in [
        ("color_get_red", 0),
        ("color_get_green", 8),
        ("color_get_blue", 16),
    ] {
        body(module, name, &[FLOAT], FLOAT, |b| {
            let x = b.param(0);
            let c = to_int(b, x)?;
            let result = if !runner.is_17() {
                // A signed division and remainder: a channel of a negative color is negative.
                let c = b.coerce(c, FLOAT);
                let quotient = scaled(b, c, 1.0, f64::from(1 << shift))?;
                let quotient = float_op(b, "trunc_f64", &[quotient])?;
                let size = b.const_float(256.0);
                let remainder = b.rem(quotient, size)?;
                let zero = b.const_float(0.0);
                b.add(remainder, zero)?
            } else {
                let result = channel(b, c, shift);
                b.coerce(result, FLOAT)
            };
            b.ret(Some(result));
            Ok(())
        })?;
    }
    // The channels are added, not masked: one over 255 carries into the next.
    body(module, "make_color_rgb", &[FLOAT; 3], FLOAT, |b| {
        let mut result = b.const_int(0);
        for (i, shift) in [0, 8, 16].into_iter().enumerate() {
            let x = b.param(i);
            let channel = to_int(b, x)?;
            let shift = b.const_int(shift);
            let part = b.shl(channel, shift);
            result = add_int(b, result, part)?;
        }
        let result = b.coerce(result, FLOAT);
        b.ret(Some(result));
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// Matrices
// ---------------------------------------------------------------------------

/// The product of the rotations about y, x and z, with its columns scaled, and the translation: row by
/// row, in singles.
fn attach_matrix(module: &mut Module, runner: MeasuredRunner) -> Built<()> {
    let element = Type::Float(64);
    let matrix = Type::Array(Box::new(element.clone()));
    inline_body(module, "matrix_build", &[FLOAT; 9], matrix, |b| {
        let p: [ValueId; 9] = single_params(b, runner)?;
        let degree = b.const_float(f64::from((PI / 180.0) as f32));
        let mut turns = Vec::new();
        for angle in &p[3..6] {
            let radians = single_mul(b, *angle, degree)?;
            let sine = float_op(b, "sin_f64", &[radians])?;
            let cosine = float_op(b, "cos_f64", &[radians])?;
            turns.push((single(b, sine)?, single(b, cosine)?));
        }
        let [(sx, cx), (sy, cy), (sz, cz)] = turns[..] else {
            unreachable!("three angles")
        };
        // `p * q + r * (s * t)`, with the sign of the first product.
        let element_of = |b: B, minus: bool, [p, q, r, s, t]: [ValueId; 5]| -> Built<ValueId> {
            let first = b.mul(p, q)?;
            let first = stored(b, first, runner)?;
            let first = if minus { b.neg(first)? } else { first };
            let inner = single_mul(b, s, t)?;
            let second = b.mul(r, inner)?;
            let second = stored(b, second, runner)?;
            let sum = b.add(first, second)?;
            stored(b, sum, runner)
        };
        let product = |b: B, x: ValueId, y: ValueId| -> Built<ValueId> {
            let product = b.mul(x, y)?;
            stored(b, product, runner)
        };
        let mut rotation = vec![
            element_of(b, false, [cy, cz, sy, sx, sz])?,
            element_of(b, true, [cy, sz, sy, sx, cz])?,
        ];
        rotation.push(product(b, sy, cx)?);
        rotation.push(product(b, cx, sz)?);
        rotation.push(product(b, cx, cz)?);
        rotation.push(b.neg(sx)?);
        rotation.push(element_of(b, true, [sy, cz, cy, sx, sz])?);
        rotation.push(element_of(b, false, [sy, sz, cy, sx, cz])?);
        rotation.push(product(b, cy, cx)?);
        let zero = b.const_float(0.0);
        let one = b.const_float(1.0);
        let mut elements = Vec::new();
        for row in rotation.chunks(3) {
            for (x, scale) in row.iter().zip(&p[6..]) {
                elements.push(single_mul(b, *x, *scale)?);
            }
            elements.push(zero);
        }
        elements.extend([p[0], p[1], p[2], one]);
        let result = b.array_init(&elements, element);
        b.ret(Some(result));
        Ok(())
    })
}
