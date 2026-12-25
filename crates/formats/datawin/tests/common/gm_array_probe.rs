//! Probe cases for array elements outside the array: what a read gives or raises, and what a
//! write does to the length and to the elements it skips.
//!
//! The program runs the code of a case twice (`gm_probe::program_of`), so every case first sets the
//! global `a` to a real, which drops the array of the run before it.

use super::gm_probe::{conv, Case, I, V};
use datawin::bytecode::types::DataType as T;
use datawin::FormatVersion;

/// The instance field of an array reference: global.
const GLOBAL: i16 = -5;
/// Reference type of an element of a variable that holds an array.
const ELEMENT: u8 = 0x00;
/// Reference types of an element that is itself an array, for `pushaf` and for `popaf`.
const NESTED_READ: u8 = 0x10;
const NESTED_WRITE: u8 = 0x90;
const PLAIN: u8 = 0xA0;

fn case(id: &str, what: &str, code: Vec<I>) -> Case {
    Case {
        id: format!("array.{id}"),
        what: what.to_owned(),
        code,
        result: T::Variable,
        ..conv("", V::I(0), T::Double, false)
    }
}

/// `a = 5`
fn scalar() -> Vec<I> {
    vec![I::PushI16(5), I::PopGlobal(T::Int32, "a", PLAIN)]
}

fn index(i: i32) -> I {
    match i16::try_from(i) {
        Ok(s) => I::PushI16(s),
        Err(_) => I::PushI32(i),
    }
}

/// `a[i] = value`
fn write(i: i32, value: i16) -> Vec<I> {
    vec![
        I::PushI16(value),
        I::PushI16(GLOBAL),
        index(i),
        I::PopGlobal(T::Int32, "a", ELEMENT),
    ]
}

/// `a[i]`
fn read(i: i32) -> Vec<I> {
    vec![I::PushI16(GLOBAL), index(i), I::PushGlobal("a", ELEMENT)]
}

/// `a[i]` with the index converted to Int32 from a Double in a Variable, as the compiler does.
fn read_at(i: f64) -> Vec<I> {
    vec![
        I::PushI16(GLOBAL),
        I::PushD(i),
        I::Conv(T::Double, T::Variable),
        I::Conv(T::Variable, T::Int32),
        I::PushGlobal("a", ELEMENT),
    ]
}

/// `a = 5; a[0] = 10; a[1] = 20; a[2] = 30`
fn three() -> Vec<I> {
    [scalar(), write(0, 10), write(1, 20), write(2, 30)].concat()
}

/// `name(a)`
fn of_array(name: &'static str) -> Vec<I> {
    vec![I::PushGlobal("a", PLAIN), I::Call(name, 1)]
}

pub fn cases(version: FormatVersion) -> Vec<Case> {
    let gms2 = version.is_gms2();
    let length = || {
        of_array(if gms2 {
            "array_length"
        } else {
            "array_length_1d"
        })
    };
    let undefined = |value: Vec<I>| [value, vec![I::Call("is_undefined", 1)]].concat();
    let mut out = Vec::new();
    let mut add = |id: &str, what: &str, parts: &[Vec<I>]| {
        out.push(case(id, what, parts.concat()));
    };

    for i in [0, 2, 3, 100, 31999, 32000, -1, -32000] {
        add(
            &format!("read {i}"),
            "an element of [10, 20, 30]",
            &[three(), read(i)],
        );
    }
    for i in [2.9, -0.5, -1.0] {
        add(
            &format!("read {i:?}"),
            "an element of [10, 20, 30], the index a real",
            &[three(), read_at(i)],
        );
    }
    for i in [0, 1, -1] {
        add(
            &format!("read_real {i}"),
            "a = 5; a[i]",
            &[scalar(), read(i)],
        );
    }

    for i in [3, 5, 32000] {
        let grown = || [three(), write(i, 7)].concat();
        add(
            &format!("write {i}.length"),
            "a = [10, 20, 30]; a[i] = 7; the length of a",
            &[grown(), length()],
        );
        add(
            &format!("write {i}.last"),
            "a = [10, 20, 30]; a[i] = 7; a[i]",
            &[grown(), read(i)],
        );
    }
    for i in [3, 4] {
        let grown = || [three(), write(5, 7)].concat();
        add(
            &format!("write 5.skipped {i}"),
            "a = [10, 20, 30]; a[5] = 7; an element between",
            &[grown(), read(i)],
        );
        add(
            &format!("write 5.skipped {i}.is_undefined"),
            "is_undefined of the element between",
            &[undefined([grown(), read(i)].concat())],
        );
    }
    add(
        "write -1.length",
        "a = [10, 20, 30]; a[-1] = 7; the length of a",
        &[three(), write(-1, 7), length()],
    );
    add(
        "write -1.first",
        "a = [10, 20, 30]; a[-1] = 7; a[0]",
        &[three(), write(-1, 7), read(0)],
    );
    add(
        "write_real 2.length",
        "a = 5; a[2] = 7; the length of a",
        &[scalar(), write(2, 7), length()],
    );
    for i in [0, 1, 2] {
        add(
            &format!("write_real 2.read {i}"),
            "a = 5; a[2] = 7; a[i]",
            &[scalar(), write(2, 7), read(i)],
        );
    }

    if gms2 {
        let number = |n: i32| V::I(n).push(true);
        let array = || vec![I::PushGlobal("a", PLAIN)];
        for i in [3, -1] {
            add(
                &format!("array_get {i}"),
                "a = [10, 20, 30]; array_get(a, i)",
                &[three(), number(i), array(), vec![I::Call("array_get", 2)]],
            );
            for (part, then) in [("length", length()), ("first", read(0))] {
                add(
                    &format!("array_set {i}.{part}"),
                    "a = [10, 20, 30]; array_set(a, i, 7)",
                    &[
                        three(),
                        number(7),
                        number(i),
                        array(),
                        vec![I::Call("array_set", 3), I::Popz],
                        then,
                    ],
                );
            }
        }
        add(
            "array_resize 5.read 4",
            "a = [10, 20, 30]; array_resize(a, 5); a[4]",
            &[
                three(),
                number(5),
                array(),
                vec![I::Call("array_resize", 2), I::Popz],
                read(4),
            ],
        );
        add(
            "array_create 3.read 1",
            "a = array_create(3); a[1]",
            &[
                number(3),
                vec![
                    I::Call("array_create", 1),
                    I::PopGlobal(T::Variable, "a", PLAIN),
                ],
                read(1),
            ],
        );

        // `a[0][i]`: the inner array is an operand of `pushaf` and `popaf`.
        let nested = || {
            [
                three(),
                array(),
                vec![I::PopGlobal(T::Variable, "b", PLAIN)],
                scalar(),
                vec![
                    I::PushGlobal("b", PLAIN),
                    I::PushI16(GLOBAL),
                    I::PushI16(0),
                    I::PopGlobal(T::Variable, "a", ELEMENT),
                ],
            ]
            .concat()
        };
        let inner_read = |i: i32| {
            vec![
                I::PushI16(GLOBAL),
                I::PushI16(0),
                I::PushGlobal("a", NESTED_READ),
                index(i),
                I::Break(-2),
            ]
        };
        let inner_write = |i: i32| {
            vec![
                I::PushI16(7),
                I::Conv(T::Int32, T::Variable),
                I::PushI16(GLOBAL),
                I::PushI16(0),
                I::PushGlobal("a", NESTED_WRITE),
                index(i),
                I::Break(-3),
            ]
        };
        for i in [2, 3, -1] {
            add(
                &format!("nested_read {i}"),
                "a = [[10, 20, 30]]; a[0][i]",
                &[nested(), inner_read(i)],
            );
        }
        for (i, then) in [(5, 5), (5, 4), (-1, 0)] {
            add(
                &format!("nested_write {i}.read {then}"),
                "a = [[10, 20, 30]]; a[0][i] = 7; a[0][j]",
                &[nested(), inner_write(i), inner_read(then)],
            );
        }
    }
    out
}
