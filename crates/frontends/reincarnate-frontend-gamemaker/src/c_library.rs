//! Conversions between numbers and strings that follow the C library of the
//! runner, as IR bodies built from the core string primitives
//! (`string_length_str`, `string_code_unit_at_str`, `string_slice_str`,
//! `concat_str`) and the conversions between a number and its decimal digits
//! (`format_e_f64`, `parse_f64_str`).
//!
//! The functions the translated code calls are shared runtime functions
//! (`attach_shared_runtime_body`), each emitted once:
//!
//! `real_to_string_{old_windows,c99}_f64(x) -> String`: `Conv` Double to String,
//! C `%g` with six significant digits (`tostr.conv.d.s`, `tostrx.conv.d.s` and
//! `tostrt.conv.d.s` rows):
//! - `old_windows` is the Windows bytecode 15 runner: the 17-digit expansion
//!   rounded half up, three-digit exponents (`3e+009`), `1.#QNAN`, `1.#INF`,
//!   `-1.#INF`.
//! - `c99` is the Linux bytecode 15 and 16 runners (glibc) and the Windows
//!   bytecode 17 runners (universal C runtime): the exact value rounded to even,
//!   two-digit exponents, `nan`, `inf`, `-inf`.
//!
//! The runners print the sign of a NaN (`-1.#IND`, `-nan`, `-nan(ind)` for the x86
//! default NaN, which `0/0` produces); the IR does not carry it, so the translation
//! calls these only for an operand that cannot be a NaN.
//!
//! `string_to_real_{old_windows,c99}_f64(s) -> Float64`: `Conv` String to Double,
//! C `strtod` (`convs.conv.s.d` and `convsx.conv.s.d` rows), decimal with a `d`
//! exponent on Windows, the C99 grammar on Linux.
//!
//! `string_to_bool_c(s) -> Bool`: `Conv` String to Bool on bytecode 15 and 16,
//! the C string up to the first NUL equal to `true` (`convbx.conv.s.b` and
//! `nonascii` rows).
//!
//! `string_to_int_f64(s) -> Float64`: `Conv` String to Int32, C `atoi` clamped to
//! 32 bits (`convsx.conv.s.i` rows, all four runners).
//!
//! Strings the conversions read are read one unit at a time, through
//! `c_library_unit_at`. A unit of 128 or more is any character that is not ASCII;
//! what a unit is (a byte, a UTF-16 code unit) is the backend's, and the
//! conversions do not depend on it: such a unit is not C white space, a sign, a
//! digit, a point or a letter, so it ends what is being read. This is
//! established, not assumed: the `nonascii` rows (`docs/gamemaker-runner-probes.md`)
//! put every byte 0x80 to 0xFF (alone, so invalid UTF-8 or a truncated lead
//! byte), every lead byte with valid continuation bytes, overlong forms of ASCII
//! characters, surrogates, values above U+10FFFF, and code points of every
//! general category and of every UTF-8 length before, inside and after a number,
//! and on all eight runners (the bytecode 15 and 16 ones on 8832 points each) a
//! string gives what its ASCII prefix gives, the prefix ending at the first byte
//! of 128 or more or at a NUL (a NUL ends the C string).

use reincarnate_core::error::CoreError;
use reincarnate_core::ir::builder::FunctionBuilder;
use reincarnate_core::ir::inst::CmpKind;
use reincarnate_core::ir::module::Module;
use reincarnate_core::ir::ty::{FunctionSig, Type};
use reincarnate_core::ir::value::ValueId;

pub(crate) type Built<T> = Result<T, CoreError>;
pub(crate) type B<'a> = &'a mut FunctionBuilder;

const INT: Type = Type::Int(32);
const INT64: Type = Type::Int(64);
const FLOAT: Type = Type::Float(64);
const STR: Type = Type::String;
const BOOL: Type = Type::Bool;

/// The largest exponent the readers keep; a larger one saturates, and no
/// exponent that large leaves the range of a double.
const EXPONENT_CAP: i32 = 1_000_000;

/// Every function of this module: its name, parameter types and return type.
/// `register` creates the stubs, `attach` the bodies.
const FUNCTIONS: &[(&str, &[Type], Type)] = &[
    ("c_library_unit_at", &[STR, INT], INT),
    ("c_library_skip_space", &[STR, INT], INT),
    ("c_library_digits_end", &[STR, INT, BOOL], INT),
    ("c_library_mantissa_end", &[STR, INT, BOOL], INT),
    ("c_library_exponent_end", &[STR, INT, INT, INT], INT),
    ("c_library_hex_digit_value", &[INT], INT),
    ("c_library_exponent_value", &[STR, INT, INT], INT),
    ("c_library_decimal_value", &[STR, INT, BOOL, BOOL], FLOAT),
    ("c_library_hex_value", &[STR, INT, INT, BOOL], FLOAT),
    ("c_library_strtod", &[STR, BOOL], FLOAT),
    ("c_library_zeros", &[INT], STR),
    ("c_library_zero_pad", &[STR, INT], STR),
    ("c_library_decimal", &[INT], STR),
    ("c_library_trim_zeros_end", &[STR, INT, INT], INT),
    ("c_library_increment_digits", &[STR], STR),
    ("c_library_exponential_digits", &[STR, INT], STR),
    ("c_library_exponential_exponent", &[STR, INT], INT),
    ("c_library_format_g", &[FLOAT, INT, INT, INT], STR),
    ("real_to_string_c99_f64", &[FLOAT], STR),
    ("real_to_string_old_windows_f64", &[FLOAT], STR),
    ("string_to_real_c99_f64", &[STR], FLOAT),
    ("string_to_real_old_windows_f64", &[STR], FLOAT),
    ("string_to_int_f64", &[STR], FLOAT),
    ("string_to_bool_c", &[STR], BOOL),
];

/// Register the stub of every function of this module.
pub(crate) fn register(module: &mut Module) -> Result<(), CoreError> {
    for (name, params, ret) in FUNCTIONS {
        module.register_runtime(
            *name,
            FunctionSig {
                params: params.to_vec(),
                return_ty: ret.clone(),
                ..Default::default()
            },
        )?;
    }
    Ok(())
}

/// Attach the IR body of every function of this module.
pub(crate) fn attach(module: &mut Module) -> Result<(), CoreError> {
    shared(module, "c_library_unit_at", |b| {
        let (s, i) = (b.param(0), b.param(1));
        let length = string_length(b, s)?;
        let end = b.cmp(CmpKind::Ge, i, length);
        guard(b, end, |b| Ok(b.const_int(-1)))?;
        let c = code_unit_at(b, s, i)?;
        b.ret(Some(c));
        Ok(())
    })?;

    // The position of the first unit at or after `i` that is not C white space.
    shared(module, "c_library_skip_space", |b| {
        let (s, i) = (b.param(0), b.param(1));
        let end = while_loop(
            b,
            &[INT],
            &[i],
            |b, state| {
                let c = unit_at(b, s, state[0])?;
                let space = eq_const(b, c, 32);
                let tab_to_return = in_range(b, c, 9, 13);
                Ok(b.bool_or(space, tab_to_return))
            },
            |b, state| Ok(vec![add_const(b, state[0], 1)?]),
        )?;
        b.ret(Some(end[0]));
        Ok(())
    })?;

    // The position of the first unit at or after `i` that is not a digit
    // (a hexadecimal digit when `hex`).
    shared(module, "c_library_digits_end", |b| {
        let (s, i, hex) = (b.param(0), b.param(1), b.param(2));
        let end = while_loop(
            b,
            &[INT],
            &[i],
            |b, state| {
                let c = unit_at(b, s, state[0])?;
                is_digit(b, c, hex)
            },
            |b, state| Ok(vec![add_const(b, state[0], 1)?]),
        )?;
        b.ret(Some(end[0]));
        Ok(())
    })?;

    // The end of the longest `digits [. [digits]] | . digits` that starts at
    // `i` (hexadecimal digits when `hex`), `i` when there is none.
    shared(module, "c_library_mantissa_end", |b| {
        let (s, i, hex) = (b.param(0), b.param(1), b.param(2));
        let whole_end = call(b, "c_library_digits_end", &[s, i, hex], INT)?;
        let point = unit_at(b, s, whole_end)?;
        let has_point = eq_const(b, point, 46);
        let after_point = add_const(b, whole_end, 1)?;
        let fraction_start = b.select(has_point, after_point, whole_end, INT);
        let fraction_end = call(b, "c_library_digits_end", &[s, fraction_start, hex], INT)?;
        let whole = b.cmp(CmpKind::Gt, whole_end, i);
        let fraction = b.cmp(CmpKind::Gt, fraction_end, fraction_start);
        let any = b.bool_or(whole, fraction);
        let end = b.select(any, fraction_end, i, INT);
        b.ret(Some(end));
        Ok(())
    })?;

    // `m` is the end of a mantissa: the end of the `letter [+-] digits` that
    // follows (the letter in either case, or `alt` in either case when `alt` is
    // not 0), `m` when there is none. `letter` and `alt` are lower case.
    shared(module, "c_library_exponent_end", |b| {
        let (s, m, letter, alt) = (b.param(0), b.param(1), b.param(2), b.param(3));
        let u = unit_at(b, s, m)?;
        let lower = or_const(b, u, 32);
        let is_letter = b.cmp(CmpKind::Eq, lower, letter);
        let none = b.const_int(0);
        let alt_set = b.cmp(CmpKind::Ne, alt, none);
        let is_alt = b.cmp(CmpKind::Eq, lower, alt);
        let is_alt = b.bool_and(alt_set, is_alt);
        let present = b.bool_or(is_letter, is_alt);
        let result = branch(
            b,
            present,
            &[INT],
            |b| {
                let sign_at = add_const(b, m, 1)?;
                let sign = unit_at(b, s, sign_at)?;
                let plus = eq_const(b, sign, 43);
                let minus = eq_const(b, sign, 45);
                let signed = b.bool_or(plus, minus);
                let after_sign = add_const(b, sign_at, 1)?;
                let start = b.select(signed, after_sign, sign_at, INT);
                let no = b.const_bool(false);
                let end = call(b, "c_library_digits_end", &[s, start, no], INT)?;
                let digits = b.cmp(CmpKind::Gt, end, start);
                Ok(vec![b.select(digits, end, m, INT)])
            },
            |_| Ok(vec![m]),
        )?;
        b.ret(Some(result[0]));
        Ok(())
    })?;

    // The value of a hexadecimal digit, -1 for any other unit.
    shared(module, "c_library_hex_digit_value", |b| {
        let c = b.param(0);
        let decimal = in_range(b, c, 48, 57);
        let lower = or_const(b, c, 32);
        let letter = in_range(b, lower, 97, 102);
        let from_decimal = add_const(b, c, -48)?;
        let from_letter = add_const(b, lower, -87)?;
        let none = b.const_int(-1);
        let other = b.select(letter, from_letter, none, INT);
        let value = b.select(decimal, from_decimal, other, INT);
        b.ret(Some(value));
        Ok(())
    })?;

    // The value of the exponent in `s[m..e]`, which is `letter [+-] digits` (see
    // `c_library_exponent_end`), saturated at +-EXPONENT_CAP.
    shared(module, "c_library_exponent_value", |b| {
        let (s, m, e) = (b.param(0), b.param(1), b.param(2));
        let sign_at = add_const(b, m, 1)?;
        let sign = code_unit_at(b, s, sign_at)?;
        let minus = eq_const(b, sign, 45);
        let plus = eq_const(b, sign, 43);
        let signed = b.bool_or(minus, plus);
        let after_sign = add_const(b, sign_at, 1)?;
        let start = b.select(signed, after_sign, sign_at, INT);
        let zero = b.const_int(0);
        let state = while_loop(
            b,
            &[INT, INT],
            &[start, zero],
            |b, state| Ok(b.cmp(CmpKind::Lt, state[0], e)),
            |b, state| {
                let c = code_unit_at(b, s, state[0])?;
                let digit = add_const(b, c, -48)?;
                let ten = b.const_int(10);
                let scaled = call(b, "mul_i32", &[state[1], ten], INT)?;
                let next = call(b, "add_i32", &[scaled, digit], INT)?;
                let cap = b.const_int(EXPONENT_CAP);
                let over = b.cmp(CmpKind::Gt, next, cap);
                let kept = b.select(over, cap, next, INT);
                Ok(vec![add_const(b, state[0], 1)?, kept])
            },
        )?;
        let zero = b.const_int(0);
        let negated = call(b, "sub_i32", &[zero, state[1]], INT)?;
        let value = b.select(minus, negated, state[1], INT);
        b.ret(Some(value));
        Ok(())
    })?;

    // `strtod` of the decimal number at `i` (no sign): 0 when there is none; the
    // exponent letter is `e`, or `e` or `d` when `msvc`.
    shared(module, "c_library_decimal_value", |b| {
        let (s, i, neg, msvc) = (b.param(0), b.param(1), b.param(2), b.param(3));
        let no = b.const_bool(false);
        let m = call(b, "c_library_mantissa_end", &[s, i, no], INT)?;
        let none = b.cmp(CmpKind::Eq, m, i);
        guard(b, none, |b| Ok(b.const_float(0.0)))?;
        let letter = b.const_int(101);
        let d = b.const_int(100);
        let zero = b.const_int(0);
        let alt = b.select(msvc, d, zero, INT);
        let e = call(b, "c_library_exponent_end", &[s, m, letter, alt], INT)?;
        let mantissa = slice(b, s, i, m)?;
        let has_exponent = b.cmp(CmpKind::Gt, e, m);
        let text = branch(
            b,
            has_exponent,
            &[STR],
            |b| {
                let digits_from = add_const(b, m, 1)?;
                let exponent = slice(b, s, digits_from, e)?;
                let marker = b.const_string("e");
                let with_marker = concat(b, mantissa, marker)?;
                Ok(vec![concat(b, with_marker, exponent)?])
            },
            |_| Ok(vec![mantissa]),
        )?;
        let parsed = b.try_call_named("parse_f64_str", &[text[0]], FLOAT)?;
        let negated = b.neg(parsed)?;
        let value = b.select(neg, negated, parsed, FLOAT);
        b.ret(Some(value));
        Ok(())
    })?;

    // `strtod` of the hexadecimal mantissa `s[i..end]` (digits and at most one
    // point, after `0x`) and its `p` exponent: the first 15 significant digits
    // are read exactly into 60 bits, a nonzero digit after them sets the lowest
    // bit (so the one rounding of the conversion to a double is the correct
    // one), and the digits' place values are carried in the exponent.
    shared(module, "c_library_hex_value", |b| {
        let (s, i, end, neg) = (b.param(0), b.param(1), b.param(2), b.param(3));
        let zero64 = b.const_int64(0);
        let zero = b.const_int(0);
        let no = b.const_bool(false);
        let state = while_loop(
            b,
            &[INT, INT64, INT, INT, BOOL, BOOL],
            &[i, zero64, zero, zero, no, no],
            |b, state| Ok(b.cmp(CmpKind::Lt, state[0], end)),
            |b, state| {
                let (at, acc, significant, scale, seen_point, sticky) =
                    (state[0], state[1], state[2], state[3], state[4], state[5]);
                let c = code_unit_at(b, s, at)?;
                let is_point = eq_const(b, c, 46);
                let digit = call(b, "c_library_hex_digit_value", &[c], INT)?;
                let fifteen = b.const_int(15);
                let full = b.cmp(CmpKind::Ge, significant, fifteen);
                // A digit that fits: acc = acc * 16 + digit.
                let four = b.const_int64(4);
                let shifted = call(b, "shl_i64", &[acc, four], INT64)?;
                let digit64 = b.coerce(digit, INT64);
                let appended = call(b, "bitor_i64", &[shifted, digit64], INT64)?;
                let acc_next = b.select(full, acc, appended, INT64);
                let zero64 = b.const_int64(0);
                let started = b.cmp(CmpKind::Ne, acc_next, zero64);
                let one = b.const_int(1);
                let zero = b.const_int(0);
                let counted = b.select(started, one, zero, INT);
                let significant_added = call(b, "add_i32", &[significant, counted], INT)?;
                let significant_next = b.select(full, significant, significant_added, INT);
                // A fraction digit that fits lowers the place value by 4 bits; an
                // integer digit that does not fit raises it.
                let minus4 = b.const_int(-4);
                let plus4 = b.const_int(4);
                let fraction_step = b.select(full, zero, minus4, INT);
                let whole_step = b.select(full, plus4, zero, INT);
                let step = b.select(seen_point, fraction_step, whole_step, INT);
                let scale_added = call(b, "add_i32", &[scale, step], INT)?;
                let nonzero = b.cmp(CmpKind::Ne, digit, zero);
                let lost = b.bool_and(full, nonzero);
                let sticky_next = b.bool_or(sticky, lost);
                // A point changes nothing but the place value of what follows.
                let acc_out = b.select(is_point, acc, acc_next, INT64);
                let significant_out = b.select(is_point, significant, significant_next, INT);
                let scale_out = b.select(is_point, scale, scale_added, INT);
                let sticky_out = b.select(is_point, sticky, sticky_next, BOOL);
                let seen_out = b.bool_or(seen_point, is_point);
                Ok(vec![
                    add_const(b, at, 1)?,
                    acc_out,
                    significant_out,
                    scale_out,
                    seen_out,
                    sticky_out,
                ])
            },
        )?;
        let (acc, scale, sticky) = (state[1], state[3], state[5]);
        let one64 = b.const_int64(1);
        let marked = call(b, "bitor_i64", &[acc, one64], INT64)?;
        let acc = b.select(sticky, marked, acc, INT64);
        let p = b.const_int(112);
        let none = b.const_int(0);
        let e = call(b, "c_library_exponent_end", &[s, end, p, none], INT)?;
        let has_exponent = b.cmp(CmpKind::Gt, e, end);
        let exponent = branch(
            b,
            has_exponent,
            &[INT],
            |b| {
                Ok(vec![call(
                    b,
                    "c_library_exponent_value",
                    &[s, end, e],
                    INT,
                )?])
            },
            |b| Ok(vec![b.const_int(0)]),
        )?;
        let places = call(b, "add_i32", &[exponent[0], scale], INT)?;
        // 2^places in two factors, each of which is a double, so that a
        // mantissa below 2^60 and a power that is out of range alone do not
        // spoil a result that is in range.
        let one = b.const_int(1);
        let half = b.shr(places, one);
        let rest = call(b, "sub_i32", &[places, half], INT)?;
        let two = b.const_float(2.0);
        let half_f = b.coerce(half, FLOAT);
        let rest_f = b.coerce(rest, FLOAT);
        let first = b.try_call_named("pow_f64", &[two, half_f], FLOAT)?;
        let second = b.try_call_named("pow_f64", &[two, rest_f], FLOAT)?;
        let mantissa = b.coerce(acc, FLOAT);
        let scaled = b.mul(mantissa, first)?;
        let value = b.mul(scaled, second)?;
        // A mantissa of 0 is 0 whatever the exponent.
        let zero64 = b.const_int64(0);
        let is_zero = b.cmp(CmpKind::Eq, acc, zero64);
        let zero_f = b.const_float(0.0);
        let value = b.select(is_zero, zero_f, value, FLOAT);
        let negated = b.neg(value)?;
        let signed = b.select(neg, negated, value, FLOAT);
        b.ret(Some(signed));
        Ok(())
    })?;

    // `strtod`: the longest prefix after C white space that is a number, 0 when
    // there is none. With `msvc` the Windows C runtime's grammar (decimal, a `d`
    // exponent), else C99's (decimal, hexadecimal floating point, `inf`,
    // `infinity`, `nan`, `nan(...)` in any case; the sign of a NaN is not
    // carried).
    shared(module, "c_library_strtod", |b| {
        let (s, msvc) = (b.param(0), b.param(1));
        let zero = b.const_int(0);
        let start = call(b, "c_library_skip_space", &[s, zero], INT)?;
        let first = unit_at(b, s, start)?;
        let minus = eq_const(b, first, 45);
        let plus = eq_const(b, first, 43);
        let signed = b.bool_or(minus, plus);
        let after_sign = add_const(b, start, 1)?;
        let i = b.select(signed, after_sign, start, INT);
        guard(b, msvc, |b| {
            let yes = b.const_bool(true);
            call(b, "c_library_decimal_value", &[s, i, minus, yes], FLOAT)
        })?;
        // Hexadecimal: `0x`, then a mantissa.
        let c0 = unit_at(b, s, i)?;
        let zero_digit = eq_const(b, c0, 48);
        let prefix = branch(
            b,
            zero_digit,
            &[BOOL],
            |b| {
                let next_at = add_const(b, i, 1)?;
                let next = unit_at(b, s, next_at)?;
                let lower = or_const(b, next, 32);
                Ok(vec![eq_const(b, lower, 120)])
            },
            |b| Ok(vec![b.const_bool(false)]),
        )?;
        let digits_at = add_const(b, i, 2)?;
        let hex_end = branch(
            b,
            prefix[0],
            &[INT],
            |b| {
                let yes = b.const_bool(true);
                Ok(vec![call(
                    b,
                    "c_library_mantissa_end",
                    &[s, digits_at, yes],
                    INT,
                )?])
            },
            |_| Ok(vec![digits_at]),
        )?;
        let hex = b.cmp(CmpKind::Gt, hex_end[0], digits_at);
        guard(b, hex, |b| {
            call(
                b,
                "c_library_hex_value",
                &[s, digits_at, hex_end[0], minus],
                FLOAT,
            )
        })?;
        // `inf` and `nan`, in any case; what follows does not matter.
        let lower0 = or_const(b, c0, 32);
        let starts_i = eq_const(b, lower0, 105);
        let starts_n = eq_const(b, lower0, 110);
        let spelled = |b: B, at: i32, letter: i32| -> Built<ValueId> {
            let position = add_const(b, i, at)?;
            let unit = unit_at(b, s, position)?;
            let lower = or_const(b, unit, 32);
            Ok(eq_const(b, lower, letter))
        };
        let infinite = branch(
            b,
            starts_i,
            &[BOOL],
            |b| {
                let n = spelled(b, 1, 110)?;
                let f = spelled(b, 2, 102)?;
                Ok(vec![b.bool_and(n, f)])
            },
            |b| Ok(vec![b.const_bool(false)]),
        )?;
        guard(b, infinite[0], |b| {
            let infinity = b.const_float(f64::INFINITY);
            let negative = b.const_float(f64::NEG_INFINITY);
            Ok(b.select(minus, negative, infinity, FLOAT))
        })?;
        let not_a_number = branch(
            b,
            starts_n,
            &[BOOL],
            |b| {
                let a = spelled(b, 1, 97)?;
                let n = spelled(b, 2, 110)?;
                Ok(vec![b.bool_and(a, n)])
            },
            |b| Ok(vec![b.const_bool(false)]),
        )?;
        guard(b, not_a_number[0], |b| Ok(b.const_float(f64::NAN)))?;
        let no = b.const_bool(false);
        let value = call(b, "c_library_decimal_value", &[s, i, minus, no], FLOAT)?;
        b.ret(Some(value));
        Ok(())
    })?;

    // `n` zeros.
    shared(module, "c_library_zeros", |b| {
        let n = b.param(0);
        let zero = b.const_int(0);
        let empty = b.const_string("");
        let state = while_loop(
            b,
            &[INT, STR],
            &[zero, empty],
            |b, state| Ok(b.cmp(CmpKind::Lt, state[0], n)),
            |b, state| {
                let digit = b.const_string("0");
                Ok(vec![
                    add_const(b, state[0], 1)?,
                    concat(b, state[1], digit)?,
                ])
            },
        )?;
        b.ret(Some(state[1]));
        Ok(())
    })?;

    // `s` with zeros in front of it up to `width` units.
    shared(module, "c_library_zero_pad", |b| {
        let (s, width) = (b.param(0), b.param(1));
        let state = while_loop(
            b,
            &[STR],
            &[s],
            |b, state| {
                let length = string_length(b, state[0])?;
                Ok(b.cmp(CmpKind::Lt, length, width))
            },
            |b, state| {
                let digit = b.const_string("0");
                Ok(vec![concat(b, digit, state[0])?])
            },
        )?;
        b.ret(Some(state[0]));
        Ok(())
    })?;

    // `n >= 0` in decimal.
    shared(module, "c_library_decimal", |b| {
        let n = b.param(0);
        let empty = b.const_string("");
        let state = while_loop(
            b,
            &[INT, STR],
            &[n, empty],
            |b, state| Ok(gt_const(b, state[0], 0)),
            |b, state| {
                // n / 10 and n % 10 through a double: n is below 2^31.
                let as_float = b.coerce(state[0], FLOAT);
                let ten = b.const_float(10.0);
                let quotient = b.div(as_float, ten)?;
                let whole = b.try_call_named("floor_f64", &[quotient], FLOAT)?;
                let q = b.coerce(whole, INT);
                let ten = b.const_int(10);
                let product = call(b, "mul_i32", &[q, ten], INT)?;
                let remainder = call(b, "sub_i32", &[state[0], product], INT)?;
                let digit = digit_string(b, remainder)?;
                Ok(vec![q, concat(b, digit, state[1])?])
            },
        )?;
        let length = string_length(b, state[1])?;
        let none = eq_const(b, length, 0);
        let zero = b.const_string("0");
        let text = b.select(none, zero, state[1], STR);
        b.ret(Some(text));
        Ok(())
    })?;

    // The end of `s[start..end]` without its trailing zeros.
    shared(module, "c_library_trim_zeros_end", |b| {
        let (s, start, end) = (b.param(0), b.param(1), b.param(2));
        let state = while_loop(
            b,
            &[INT],
            &[end],
            |b, state| {
                let more = b.cmp(CmpKind::Gt, state[0], start);
                let zero = branch(
                    b,
                    more,
                    &[BOOL],
                    |b| {
                        let last = add_const(b, state[0], -1)?;
                        let c = code_unit_at(b, s, last)?;
                        Ok(vec![eq_const(b, c, 48)])
                    },
                    |b| Ok(vec![b.const_bool(false)]),
                )?;
                Ok(zero[0])
            },
            |b, state| Ok(vec![add_const(b, state[0], -1)?]),
        )?;
        b.ret(Some(state[0]));
        Ok(())
    })?;

    // The digit string `d` plus one unit in its last place: as long as `d`, or
    // one longer (`1` and zeros) when every digit was a 9.
    shared(module, "c_library_increment_digits", |b| {
        let d = b.param(0);
        let length = string_length(b, d)?;
        let last = add_const(b, length, -1)?;
        let state = while_loop(
            b,
            &[INT],
            &[last],
            |b, state| {
                let inside = ge_const(b, state[0], 0);
                let nine = branch(
                    b,
                    inside,
                    &[BOOL],
                    |b| {
                        let c = code_unit_at(b, d, state[0])?;
                        Ok(vec![eq_const(b, c, 57)])
                    },
                    |b| Ok(vec![b.const_bool(false)]),
                )?;
                Ok(nine[0])
            },
            |b, state| Ok(vec![add_const(b, state[0], -1)?]),
        )?;
        let at = state[0];
        let carried_out = lt_const(b, at, 0);
        let text = branch(
            b,
            carried_out,
            &[STR],
            |b| {
                let one = b.const_string("1");
                let zeros = call(b, "c_library_zeros", &[length], STR)?;
                Ok(vec![concat(b, one, zeros)?])
            },
            |b| {
                let c = code_unit_at(b, d, at)?;
                let next = add_const(b, c, -47)?;
                let digit = digit_string(b, next)?;
                let before = b.const_int(0);
                let head = slice(b, d, before, at)?;
                let kept = concat(b, head, digit)?;
                let after = add_const(b, at, 1)?;
                let rest = call(b, "sub_i32", &[length, after], INT)?;
                let zeros = call(b, "c_library_zeros", &[rest], STR)?;
                Ok(vec![concat(b, kept, zeros)?])
            },
        )?;
        b.ret(Some(text[0]));
        Ok(())
    })?;

    // The digits of `e`, a `format_e_f64` result with `f` fraction digits.
    shared(module, "c_library_exponential_digits", |b| {
        let (e, f) = (b.param(0), b.param(1));
        let fraction = gt_const(b, f, 0);
        let zero = b.const_int(0);
        let one = b.const_int(1);
        let first = slice(b, e, zero, one)?;
        let text = branch(
            b,
            fraction,
            &[STR],
            |b| {
                let two = b.const_int(2);
                let end = call(b, "add_i32", &[f, two], INT)?;
                let rest = slice(b, e, two, end)?;
                Ok(vec![concat(b, first, rest)?])
            },
            |_| Ok(vec![first]),
        )?;
        b.ret(Some(text[0]));
        Ok(())
    })?;

    // The decimal exponent of `e`, a `format_e_f64` result with `f` fraction
    // digits.
    shared(module, "c_library_exponential_exponent", |b| {
        let (e, f) = (b.param(0), b.param(1));
        let fraction = gt_const(b, f, 0);
        let with_point = add_const(b, f, 2)?;
        let one = b.const_int(1);
        let letter = b.select(fraction, with_point, one, INT);
        let length = string_length(b, e)?;
        // `exponent_value` reads `letter [+-] digits`; here the letter is `e`.
        let value = call(b, "c_library_exponent_value", &[e, letter, length], INT)?;
        b.ret(Some(value));
        Ok(())
    })?;

    // `printf("%.*g", precision, x)` for a finite `x`, with the exponent written
    // with at least `exponent_digits` digits (2 or 3), rounded as `rounding`
    // says: 0 rounds the exact value of `x` (ties to even, as glibc and the
    // universal C runtime do), 1 first writes `x` with 17 significant digits and
    // rounds that expansion half up (the Windows C runtime before the universal
    // C runtime; `precision` is then at most 16). `precision` is in 1..=100.
    // A negative `x` is the digits of `-x` with a `-` in front; `-0` is `-0`.
    shared(module, "c_library_format_g", |b| {
        let (x, p, width, rounding) = (b.param(0), b.param(1), b.param(2), b.param(3));
        let zero = b.const_float(0.0);
        let is_zero = b.cmp(CmpKind::Eq, x, zero);
        let one = b.const_float(1.0);
        let reciprocal = b.div(one, x)?;
        let below = b.cmp(CmpKind::Lt, reciprocal, zero);
        let negative_zero = b.bool_and(is_zero, below);
        guard(b, negative_zero, |b| Ok(b.const_string("-0")))?;
        let negative = b.cmp(CmpKind::Lt, x, zero);
        let flipped = b.neg(x)?;
        let a = b.select(negative, flipped, x, FLOAT);

        // The `p` significant digits of `a` and the decimal exponent of the first.
        let nearest = eq_const(b, rounding, 1);
        let rounded = branch(
            b,
            nearest,
            &[STR, INT],
            |b| {
                // 17 digits, rounded half up at `p`.
                let sixteen = b.const_int(16);
                let e = b.try_call_named("format_e_f64", &[a, sixteen], STR)?;
                let digits = call(b, "c_library_exponential_digits", &[e, sixteen], STR)?;
                let exponent = call(b, "c_library_exponential_exponent", &[e, sixteen], INT)?;
                let zero = b.const_int(0);
                let head = slice(b, digits, zero, p)?;
                let next = code_unit_at(b, digits, p)?;
                let up = ge_const(b, next, 53);
                let result = branch(
                    b,
                    up,
                    &[STR, INT],
                    |b| round_up(b, head, p, exponent),
                    |_| Ok(vec![head, exponent]),
                )?;
                Ok(result)
            },
            |b| {
                // The exact value: the digits after `p` decide, and an exact tie
                // (a 5 and then zeros, in the 101 digits `format_e_f64` gives
                // at most) goes to the even digit.
                let hundred = b.const_int(100);
                let t = b.try_call_named("format_e_f64", &[a, hundred], STR)?;
                let digits = call(b, "c_library_exponential_digits", &[t, hundred], STR)?;
                let exponent = call(b, "c_library_exponential_exponent", &[t, hundred], INT)?;
                let zero = b.const_int(0);
                let head = slice(b, digits, zero, p)?;
                let next = code_unit_at(b, digits, p)?;
                let five = eq_const(b, next, 53);
                let after = add_const(b, p, 1)?;
                let length = string_length(b, digits)?;
                let end = call(b, "c_library_trim_zeros_end", &[digits, after, length], INT)?;
                let rest_zero = b.cmp(CmpKind::Eq, end, after);
                let tie = b.bool_and(five, rest_zero);
                branch(
                    b,
                    tie,
                    &[STR, INT],
                    |b| {
                        let last_at = add_const(b, p, -1)?;
                        let last = code_unit_at(b, head, last_at)?;
                        let one = b.const_int(1);
                        let low = b.bit_and(last, one);
                        let odd = b.cmp(CmpKind::Eq, low, one);
                        branch(
                            b,
                            odd,
                            &[STR, INT],
                            |b| round_up(b, head, p, exponent),
                            |_| Ok(vec![head, exponent]),
                        )
                    },
                    |b| {
                        let fraction = add_const(b, p, -1)?;
                        let e = b.try_call_named("format_e_f64", &[a, fraction], STR)?;
                        let digits = call(b, "c_library_exponential_digits", &[e, fraction], STR)?;
                        let exponent =
                            call(b, "c_library_exponential_exponent", &[e, fraction], INT)?;
                        Ok(vec![digits, exponent])
                    },
                )
            },
        )?;
        let (d, exponent) = (rounded[0], rounded[1]);

        // The layout of `%g`: the exponent form below 1e-4 and from 10^p on,
        // the fixed form between, with no trailing zeros after the point.
        let below = lt_const(b, exponent, -4);
        let above = b.cmp(CmpKind::Ge, exponent, p);
        let scientific = b.bool_or(below, above);
        let text = branch(
            b,
            scientific,
            &[STR],
            |b| {
                let zero = b.const_int(0);
                let one = b.const_int(1);
                let end = call(b, "c_library_trim_zeros_end", &[d, one, p], INT)?;
                let first = slice(b, d, zero, one)?;
                let has_fraction = b.cmp(CmpKind::Gt, end, one);
                let mantissa = branch(
                    b,
                    has_fraction,
                    &[STR],
                    |b| {
                        let point = b.const_string(".");
                        let head = concat(b, first, point)?;
                        let rest = slice(b, d, one, end)?;
                        Ok(vec![concat(b, head, rest)?])
                    },
                    |_| Ok(vec![first]),
                )?;
                let negative_exponent = lt_const(b, exponent, 0);
                let minus = b.const_string("-");
                let plus = b.const_string("+");
                let sign = b.select(negative_exponent, minus, plus, STR);
                let zero = b.const_int(0);
                let flipped = call(b, "sub_i32", &[zero, exponent], INT)?;
                let magnitude = b.select(negative_exponent, flipped, exponent, INT);
                let digits = call(b, "c_library_decimal", &[magnitude], STR)?;
                let padded = call(b, "c_library_zero_pad", &[digits, width], STR)?;
                let letter = b.const_string("e");
                let with_letter = concat(b, mantissa[0], letter)?;
                let with_sign = concat(b, with_letter, sign)?;
                Ok(vec![concat(b, with_sign, padded)?])
            },
            |b| {
                let whole = ge_const(b, exponent, 0);
                branch(
                    b,
                    whole,
                    &[STR],
                    |b| {
                        let zero = b.const_int(0);
                        let integer_end = add_const(b, exponent, 1)?;
                        let integer = slice(b, d, zero, integer_end)?;
                        let end = call(b, "c_library_trim_zeros_end", &[d, integer_end, p], INT)?;
                        let has_fraction = b.cmp(CmpKind::Gt, end, integer_end);
                        branch(
                            b,
                            has_fraction,
                            &[STR],
                            |b| {
                                let point = b.const_string(".");
                                let head = concat(b, integer, point)?;
                                let rest = slice(b, d, integer_end, end)?;
                                Ok(vec![concat(b, head, rest)?])
                            },
                            |_| Ok(vec![integer]),
                        )
                    },
                    |b| {
                        let zero = b.const_int(0);
                        let end = call(b, "c_library_trim_zeros_end", &[d, zero, p], INT)?;
                        let leading = b.const_int(-1);
                        let minus_exponent = call(b, "sub_i32", &[leading, exponent], INT)?;
                        let zeros = call(b, "c_library_zeros", &[minus_exponent], STR)?;
                        let point = b.const_string("0.");
                        let head = concat(b, point, zeros)?;
                        let rest = slice(b, d, zero, end)?;
                        Ok(vec![concat(b, head, rest)?])
                    },
                )
            },
        )?;
        let minus = b.const_string("-");
        let none = b.const_string("");
        let sign = b.select(negative, minus, none, STR);
        let result = concat(b, sign, text[0])?;
        b.ret(Some(result));
        Ok(())
    })?;

    for (name, exponent_digits, rounding, nan, inf) in [
        ("real_to_string_c99_f64", 2, 0, "nan", "inf"),
        ("real_to_string_old_windows_f64", 3, 1, "1.#QNAN", "1.#INF"),
    ] {
        shared(module, name, |b| {
            let x = b.param(0);
            // Only a NaN differs from itself, and `x - x` is 0 exactly for a
            // finite `x` (an infinity gives a NaN).
            let same = b.cmp(CmpKind::Eq, x, x);
            let is_nan = b.not(same);
            let difference = b.sub(x, x)?;
            let zero = b.const_float(0.0);
            let finite = b.cmp(CmpKind::Eq, difference, zero);
            let positive = b.cmp(CmpKind::Gt, x, zero);
            let precision = b.const_int(6);
            let digits = b.const_int(exponent_digits);
            let rounding = b.const_int(rounding);
            let formatted = call(
                b,
                "c_library_format_g",
                &[x, precision, digits, rounding],
                STR,
            )?;
            let positive_inf = b.const_string(inf);
            let negative_inf = b.const_string(format!("-{inf}"));
            let infinity = b.select(positive, positive_inf, negative_inf, STR);
            let number_or_inf = b.select(finite, formatted, infinity, STR);
            let nan_string = b.const_string(nan);
            let result = b.select(is_nan, nan_string, number_or_inf, STR);
            b.ret(Some(result));
            Ok(())
        })?;
    }

    for (name, msvc) in [
        ("string_to_real_c99_f64", false),
        ("string_to_real_old_windows_f64", true),
    ] {
        shared(module, name, |b| {
            let s = b.param(0);
            let msvc = b.const_bool(msvc);
            let value = call(b, "c_library_strtod", &[s, msvc], FLOAT)?;
            b.ret(Some(value));
            Ok(())
        })?;
    }

    // `atoi`: C white space, a sign, decimal digits, 0 when there are none,
    // clamped to the 32-bit range. The digits are summed as doubles, which are
    // exact to 2^53, and the sum stops growing at 2^32.
    // `Conv` String to Bool on bytecode 15 and 16: the runner compares the C
    // string, which ends at the first NUL, with `true` (`nonascii` row
    // `"true\0"` is 1; `"\0true"` and `"tr\0ue"` are 0).
    shared(module, "string_to_bool_c", |b| {
        let s = b.param(0);
        let zero = b.const_int(0);
        let end = while_loop(
            b,
            &[INT],
            &[zero],
            |b, state| {
                let c = unit_at(b, s, state[0])?;
                Ok(gt_const(b, c, 0))
            },
            |b, state| Ok(vec![add_const(b, state[0], 1)?]),
        )?;
        let head = slice(b, s, zero, end[0])?;
        let truth = b.const_string("true");
        let is_true = b.cmp(CmpKind::Eq, head, truth);
        b.ret(Some(is_true));
        Ok(())
    })?;

    shared(module, "string_to_int_f64", |b| {
        let s = b.param(0);
        let zero = b.const_int(0);
        let start = call(b, "c_library_skip_space", &[s, zero], INT)?;
        let first = unit_at(b, s, start)?;
        let minus = eq_const(b, first, 45);
        let plus = eq_const(b, first, 43);
        let signed = b.bool_or(minus, plus);
        let after_sign = add_const(b, start, 1)?;
        let i = b.select(signed, after_sign, start, INT);
        let no = b.const_bool(false);
        let end = call(b, "c_library_digits_end", &[s, i, no], INT)?;
        let none = b.cmp(CmpKind::Eq, end, i);
        guard(b, none, |b| Ok(b.const_float(0.0)))?;
        let zero_f = b.const_float(0.0);
        let state = while_loop(
            b,
            &[INT, FLOAT],
            &[i, zero_f],
            |b, state| Ok(b.cmp(CmpKind::Lt, state[0], end)),
            |b, state| {
                let c = code_unit_at(b, s, state[0])?;
                let digit = add_const(b, c, -48)?;
                let digit = b.coerce(digit, FLOAT);
                let ten = b.const_float(10.0);
                let scaled = b.mul(state[1], ten)?;
                let sum = b.add(scaled, digit)?;
                let cap = b.const_float(4294967296.0);
                let capped = b.try_call_named("min_f64", &[sum, cap], FLOAT)?;
                Ok(vec![add_const(b, state[0], 1)?, capped])
            },
        )?;
        let below = b.const_float(2147483648.0);
        let above = b.const_float(2147483647.0);
        let limit = b.select(minus, below, above, FLOAT);
        let magnitude = b.try_call_named("min_f64", &[state[1], limit], FLOAT)?;
        let zero_f = b.const_float(0.0);
        let negated = b.sub(zero_f, magnitude)?;
        let value = b.select(minus, negated, magnitude, FLOAT);
        b.ret(Some(value));
        Ok(())
    })?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Building blocks over the builder
// ---------------------------------------------------------------------------

/// Attach `build` as the shared body of the registered function `name`.
fn shared<F>(module: &mut Module, name: &str, build: F) -> Result<(), CoreError>
where
    F: FnOnce(B) -> Built<()>,
{
    let (params, ret) = FUNCTIONS
        .iter()
        .find(|(n, _, _)| *n == name)
        .map(|(_, params, ret)| (*params, ret.clone()))
        .ok_or_else(|| CoreError::Project(format!("c_library: `{name}` is not declared")))?;
    module.attach_shared_runtime_body(name, params, ret, build)
}

pub(crate) fn call(b: B, name: &str, args: &[ValueId], ty: Type) -> Built<ValueId> {
    b.try_call_named(name, args, ty)
}

pub(crate) fn string_length(b: B, s: ValueId) -> Built<ValueId> {
    b.try_call_named("string_length_str", &[s], INT)
}

pub(crate) fn code_unit_at(b: B, s: ValueId, i: ValueId) -> Built<ValueId> {
    b.try_call_named("string_code_unit_at_str", &[s, i], INT)
}

/// The unit at `i` of `s` for the readers: -1 past the end.
fn unit_at(b: B, s: ValueId, i: ValueId) -> Built<ValueId> {
    b.try_call_named("c_library_unit_at", &[s, i], INT)
}

pub(crate) fn slice(b: B, s: ValueId, start: ValueId, end: ValueId) -> Built<ValueId> {
    b.try_call_named("string_slice_str", &[s, start, end], STR)
}

pub(crate) fn concat(b: B, a: ValueId, c: ValueId) -> Built<ValueId> {
    b.try_call_named("concat_str", &[a, c], STR)
}

/// The decimal digit `v` (0 to 9) as a string.
fn digit_string(b: B, v: ValueId) -> Built<ValueId> {
    let digits = b.const_string("0123456789");
    let next = add_const(b, v, 1)?;
    slice(b, digits, v, next)
}

pub(crate) fn add_const(b: B, v: ValueId, k: i32) -> Built<ValueId> {
    let k = b.const_int(k);
    b.try_call_named("add_i32", &[v, k], INT)
}

pub(crate) fn eq_const(b: B, v: ValueId, k: i32) -> ValueId {
    let k = b.const_int(k);
    b.cmp(CmpKind::Eq, v, k)
}

pub(crate) fn gt_const(b: B, v: ValueId, k: i32) -> ValueId {
    let k = b.const_int(k);
    b.cmp(CmpKind::Gt, v, k)
}

pub(crate) fn ge_const(b: B, v: ValueId, k: i32) -> ValueId {
    let k = b.const_int(k);
    b.cmp(CmpKind::Ge, v, k)
}

pub(crate) fn lt_const(b: B, v: ValueId, k: i32) -> ValueId {
    let k = b.const_int(k);
    b.cmp(CmpKind::Lt, v, k)
}

pub(crate) fn or_const(b: B, v: ValueId, k: i32) -> ValueId {
    let k = b.const_int(k);
    b.bit_or(v, k)
}

pub(crate) fn in_range(b: B, v: ValueId, low: i32, high: i32) -> ValueId {
    let at_least = ge_const(b, v, low);
    let high = b.const_int(high);
    let at_most = b.cmp(CmpKind::Le, v, high);
    b.bool_and(at_least, at_most)
}

/// Whether the unit `c` is a digit, a hexadecimal digit when `hex`.
fn is_digit(b: B, c: ValueId, hex: ValueId) -> Built<ValueId> {
    let decimal = in_range(b, c, 48, 57);
    let value = call(b, "c_library_hex_digit_value", &[c], INT)?;
    let hexadecimal = ge_const(b, value, 0);
    Ok(b.select(hex, hexadecimal, decimal, BOOL))
}

/// `digits` (`p` of them) plus one unit in the last place, and the decimal
/// exponent `exponent` of the first digit, moved up by one when the sum has a
/// digit more.
fn round_up(b: B, digits: ValueId, p: ValueId, exponent: ValueId) -> Built<Vec<ValueId>> {
    let incremented = call(b, "c_library_increment_digits", &[digits], STR)?;
    let length = string_length(b, incremented)?;
    let carry = b.cmp(CmpKind::Gt, length, p);
    let zero = b.const_int(0);
    let trimmed = slice(b, incremented, zero, p)?;
    let result = b.select(carry, trimmed, incremented, STR);
    let raised = add_const(b, exponent, 1)?;
    let exponent = b.select(carry, raised, exponent, INT);
    Ok(vec![result, exponent])
}

/// `if cond { return then(b) }`: the code after it runs when `cond` is false.
pub(crate) fn guard<F>(b: B, cond: ValueId, then: F) -> Built<()>
where
    F: FnOnce(B) -> Built<ValueId>,
{
    let returning = b.create_block();
    let continuing = b.create_block();
    b.br_if(cond, returning, &[], continuing, &[])?;
    b.switch_to_block(returning);
    let value = then(b)?;
    b.ret(Some(value));
    b.switch_to_block(continuing);
    Ok(())
}

/// `if cond { then } else { otherwise }`, each giving the values (of types
/// `tys`) that the join block receives and returns.
pub(crate) fn branch<T, E>(
    b: B,
    cond: ValueId,
    tys: &[Type],
    then: T,
    otherwise: E,
) -> Built<Vec<ValueId>>
where
    T: FnOnce(B) -> Built<Vec<ValueId>>,
    E: FnOnce(B) -> Built<Vec<ValueId>>,
{
    let then_block = b.create_block();
    let else_block = b.create_block();
    let (join, values) = b.create_block_with_params(tys);
    b.br_if(cond, then_block, &[], else_block, &[])?;
    b.switch_to_block(then_block);
    let given = then(b)?;
    b.br(join, &given)?;
    b.switch_to_block(else_block);
    let given = otherwise(b)?;
    b.br(join, &given)?;
    b.switch_to_block(join);
    Ok(values)
}

/// `while cond(state) { state = body(state) }` over `state` of types `tys`
/// starting from `init`; gives the state when `cond` is false.
pub(crate) fn while_loop<C, L>(
    b: B,
    tys: &[Type],
    init: &[ValueId],
    cond: C,
    body: L,
) -> Built<Vec<ValueId>>
where
    C: FnOnce(B, &[ValueId]) -> Built<ValueId>,
    L: FnOnce(B, &[ValueId]) -> Built<Vec<ValueId>>,
{
    let (header, state) = b.create_block_with_params(tys);
    let body_block = b.create_block();
    let exit = b.create_block();
    b.br(header, init)?;
    b.switch_to_block(header);
    let go = cond(b, &state)?;
    b.br_if(go, body_block, &[], exit, &[])?;
    b.switch_to_block(body_block);
    let next = body(b, &state)?;
    b.br(header, &next)?;
    // The header dominates the exit, so the state there is the header's.
    b.switch_to_block(exit);
    Ok(state)
}

#[cfg(test)]
mod tests {
    use reincarnate_backend_typescript::emit::emit_module_to_string;
    use reincarnate_core::ir::builder::ModuleBuilder;
    use reincarnate_core::ir::ty::Type;
    use reincarnate_core::pipeline::{DebugConfig, LoweringConfig, PassConfig};
    use reincarnate_core::typecheck::check_module;

    /// The module of the GML frontend emitted as TypeScript, with `script`
    /// appended, run under `bun`; what the script prints.
    fn run(script: &str) -> String {
        let mut mb = ModuleBuilder::new("c_library");
        let rt_type_id = mb.intern_type("GameRuntime");
        let rt_ty = Type::Instance(rt_type_id, vec![]);
        crate::register_gml_builtins(&mut mb, rt_type_id).unwrap();
        crate::register_gml_syscall_intrinsics(mb.module_mut(), rt_ty.clone()).unwrap();
        crate::register_gml_operator_builtins(mb.module_mut(), rt_ty).unwrap();
        let mut module = mb.build();
        crate::register_gml_backend_primitives(&mut module).unwrap();
        crate::runtime_bodies::register_operator_bodies(&mut module).unwrap();
        let pipeline = reincarnate_core::transforms::build_pipeline(&PassConfig::default())
            .expect("the default pipeline builds");
        let module = pipeline.run(module).expect("the passes run");
        let module = check_module(module).unwrap_or_else(|e| panic!("{e}"));
        let source = emit_module_to_string(
            module,
            &LoweringConfig::default(),
            None,
            &DebugConfig::none(),
        )
        .expect("the module emits");
        let code = format!(
            "{}\n{script}",
            source.replace("export function", "function")
        );
        static RUNS: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let run = RUNS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("gml-c-library-{}-{run}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("c_library.ts");
        std::fs::write(&file, &code).unwrap();
        let output = std::process::Command::new("bun")
            .arg("run")
            .arg(&file)
            .output()
            .expect("bun is required for this test");
        let _ = std::fs::remove_dir_all(&dir);
        assert!(
            output.status.success(),
            "bun failed:\n{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8_lossy(&output.stdout).trim().to_string()
    }

    /// `c_library_format_g` is `printf("%.*g")`: the values the real runners
    /// printed for `Conv` Double to String
    /// (`docs/gamemaker-runner-probes/results/*.tsv`, cases `tostr.conv.d.s`
    /// and `tostrt.conv.d.s`).
    ///
    /// - Windows bytecode 15 (`bc15-1.0.0.1255.tsv`): three-digit exponents,
    ///   the 17-digit expansion rounded half up (`rounding` 1);
    /// - Linux bytecode 15 and 16 (`bc15-linux-*.tsv`, `bc16-1.0.0.1539.tsv`)
    ///   and Windows bytecode 17: two-digit exponents, the exact value rounded
    ///   to even (`rounding` 0).
    #[test]
    fn format_g_prints_what_the_runners_print() {
        // (value, exponent digits, rounding, printed)
        let cases: [(f64, i32, i32, &str); 28] = [
            (0.5, 2, 0, "0.5"),
            (0.125, 2, 0, "0.125"),
            (3e9, 2, 0, "3e+09"),
            (3e9, 3, 1, "3e+009"),
            (1e20, 2, 0, "1e+20"),
            (1e20, 3, 1, "1e+020"),
            (1.0, 2, 0, "1"),
            (100.0, 2, 0, "100"),
            (-0.5, 2, 0, "-0.5"),
            (1e-7, 2, 0, "1e-07"),
            (1e-7, 3, 1, "1e-007"),
            (0.1, 2, 0, "0.1"),
            (123456789.123, 2, 0, "1.23457e+08"),
            (9007199254740992.0, 3, 1, "9.0072e+015"),
            (9007199254740992.0, 2, 0, "9.0072e+15"),
            (1e15, 2, 0, "1e+15"),
            (1e16, 3, 1, "1e+016"),
            // Exact ties and values just below them: the Windows rule rounds the
            // 17-digit expansion half up, the others the exact value to even.
            (12345.65, 3, 1, "12345.7"),
            (12345.65, 2, 0, "12345.6"),
            (100000.5, 3, 1, "100001"),
            (100000.5, 2, 0, "100000"),
            (100002.5, 3, 1, "100003"),
            (100002.5, 2, 0, "100002"),
            (1234565.0, 3, 1, "1.23457e+006"),
            (1234565.0, 2, 0, "1.23456e+06"),
            (999999.5, 2, 0, "1e+06"),
            (0.0001, 2, 0, "0.0001"),
            (0.00001, 2, 0, "1e-05"),
        ];
        let calls: Vec<String> = cases
            .iter()
            .map(|(x, w, m, _)| format!("c_library_format_g({x:e}, 6, {w}, {m})"))
            .collect();
        let printed = run(&format!("console.log([{}].join('|'));", calls.join(", ")));
        let expected: Vec<&str> = cases.iter().map(|c| c.3).collect();
        assert_eq!(printed, expected.join("|"));
    }

    /// `-0` is `-0`, `0` is `0`, 100000 and 999999 are fixed, and the
    /// conversions spell a NaN and an infinity as the runners do.
    #[test]
    fn format_g_switches_to_the_exponent_form_at_the_c_thresholds() {
        let printed = run(
            "console.log([100000, 999999, 123456.7, -0, 0, -123456789].map((x) => c_library_format_g(x, 6, 2, 0)).join('|'));\n\
             console.log([NaN, Infinity, -Infinity].map(real_to_string_c99_f64).join('|'));\n\
             console.log([NaN, Infinity, -Infinity].map(real_to_string_old_windows_f64).join('|'));",
        );
        assert_eq!(
            printed,
            "100000|999999|123457|-0|0|-1.23457e+08\nnan|inf|-inf\n1.#QNAN|1.#INF|-1.#INF"
        );
    }

    /// `string_to_real_*` and `string_to_int_f64` read the longest numeric
    /// prefix and give 0 when there is none (`convs.conv.s.d`,
    /// `convs.conv.s.i`, `convsx.conv.s.d` and `convsx.conv.s.i` rows). The
    /// Windows C runtime reads a `d` exponent and nothing else beyond decimal;
    /// the C99 grammar reads hexadecimal floats and the `inf`/`nan` spellings.
    #[test]
    fn string_conversions_read_a_prefix() {
        let strings = [
            "12abc",
            " 12",
            "0x10",
            "0",
            "abc",
            "",
            "1.5",
            "-5",
            "1e3",
            "12 ",
            "+3",
            ".5",
            "$FF",
            "1d3",
            "0x1p3",
            "0x1.8",
            "0x.8",
            "0x1.8p1",
            "inf",
            "-INF",
            "infinity",
            "infin",
            "nan",
            "-nan(0x1)",
            "nane",
            "1e",
            ".e3",
            "1e400",
            "0x",
            "0xg",
        ];
        let list = strings
            .iter()
            .map(|s| format!("{s:?}"))
            .collect::<Vec<_>>()
            .join(", ");
        let printed = run(&format!(
            "const s = [{list}];\n\
             console.log(s.map(string_to_real_old_windows_f64).join('|'));\n\
             console.log(s.map(string_to_real_c99_f64).join('|'));\n\
             console.log(s.map(string_to_int_f64).join('|'));\n\
             console.log([\"99999999999\", \"-99999999999\", \"-0\"].map(string_to_int_f64).join('|'));\n\
             console.log(Object.is(string_to_int_f64(\"-0\"), 0));"
        ));
        let lines: Vec<&str> = printed.lines().collect();
        assert_eq!(
            lines[0],
            "12|12|0|0|0|0|1.5|-5|1000|12|3|0.5|0|1000|0|0|0|0|0|0|0|0|0|0|0|1|0|Infinity|0|0"
        );
        // Hexadecimal with a point and a `p` exponent, `inf` and `nan` in any
        // case: only the C99 grammar. `0x10` is 16 here, and `1d3` is 1.
        assert_eq!(
            lines[1],
            "12|12|16|0|0|0|1.5|-5|1000|12|3|0.5|0|1|8|1.5|0.5|3|Infinity|-Infinity|Infinity|Infinity|NaN|NaN|NaN|1|0|Infinity|0|0"
        );
        assert_eq!(
            lines[2],
            "12|12|0|0|0|0|1|-5|1|12|3|0|0|1|0|0|0|0|0|0|0|0|0|0|0|1|0|1|0|0"
        );
        assert_eq!(lines[3], "2147483647|-2147483648|0");
        assert_eq!(lines[4], "true");
    }

    /// A character that is not ASCII is neither C white space, a sign, a digit,
    /// a point nor a letter: it ends what is read (the probes' NBSP, U+2000,
    /// U+3000 and the full-width digits, `convsx` rows).
    #[test]
    fn a_character_that_is_not_ascii_ends_what_is_read() {
        let printed = run(
            "const s = [\"\\u00a012\", \"12\\u00a0\", \"\\u2000\\u2000-3.5\\u2000\", \"\\u300012\", \"\\uff11\\uff12\", \"1\\u00e9\", \"0x1\\u00e9\", \"1e\\u00e9\"];\n\
             for (const f of [string_to_real_old_windows_f64, string_to_real_c99_f64, string_to_int_f64]) console.log(s.map(f).join('|'));",
        );
        assert_eq!(
            printed,
            "0|12|0|0|0|1|0|1\n0|12|0|0|0|1|1|1\n0|12|0|0|0|1|0|1"
        );
    }

    /// The assignments of one loop iteration are a parallel copy: the sum reads
    /// the old index, whichever order the two are assigned in.
    #[test]
    fn the_digits_of_a_string_are_summed_in_order() {
        let printed = run(
            "console.log([\"123456789\", \"00012\", \"2147483648\", \"-2147483649\", \"4294967297\"].map(string_to_int_f64).join('|'));",
        );
        assert_eq!(printed, "123456789|12|2147483647|-2147483648|2147483647");
    }
}
