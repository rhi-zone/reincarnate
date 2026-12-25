//! Probe cases that call built-in functions whose arguments and result are numbers and strings
//! and that read no state of the game. The results are what the IR bodies of the GameMaker frontend
//! (`function_bodies`) are checked against.

use std::f64::consts::PI;

use super::gm_probe::{call, Case, Readback, I, V};

/// The built-in function a case of [`cases`] calls.
pub fn name_of(case: &Case) -> &'static str {
    case.code
        .iter()
        .find_map(|i| match i {
            I::Call(name, _) => Some(*name),
            _ => None,
        })
        .expect("a function case has a call")
}

/// The functions `cases` call, each once, in order.
pub fn names(cases: &[Case]) -> Vec<&'static str> {
    let mut out: Vec<&'static str> = Vec::new();
    for c in cases {
        if !out.contains(&name_of(c)) {
            out.push(name_of(c));
        }
    }
    out
}

fn s(text: &str) -> V {
    V::Str(text.to_owned())
}

fn num(name: &'static str, args: &[V]) -> Case {
    call(name, args, Readback::Bits)
}

fn text(name: &'static str, args: &[V]) -> Case {
    call(name, args, Readback::Bytes)
}

/// Strings of every UTF-8 length, with characters before, between and after ASCII ones.
const TEXTS: [&str; 10] = [
    "",
    "a",
    "hello",
    "h\u{e9}llo",
    "\u{65e5}\u{672c}\u{8a9e}",
    "a\u{1f600}b\u{1f600}",
    "\u{e9}",
    "e\u{301}x",
    "aXbXc",
    "  x  ",
];

/// Positions and counts: around 0 and 1, fractions on both sides of a half, beyond any length,
/// around the limits of the integers they may be converted to, and not finite.
const POSITIONS: [f64; 31] = [
    -1e10,
    -2147483649.0,
    -2.0,
    -1.0,
    -0.6,
    -0.5,
    0.0,
    0.4,
    0.5,
    0.6,
    1.0,
    1.4,
    1.5,
    1.6,
    2.0,
    2.5,
    2.6,
    3.0,
    3.5,
    4.0,
    5.0,
    6.0,
    7.0,
    100.0,
    2147483647.0,
    2147483648.0,
    4294967297.0,
    1e19,
    f64::NAN,
    f64::INFINITY,
    f64::NEG_INFINITY,
];

/// A few positions, for functions of two of them.
const FEW: [f64; 16] = [
    -2.0,
    -1.0,
    0.0,
    0.5,
    1.0,
    1.5,
    2.0,
    2.5,
    3.0,
    4.0,
    5.0,
    6.0,
    100.0,
    2147483647.0,
    4294967297.0,
    f64::NAN,
];

/// (text, sub): empty, missing, repeated, overlapping, longer than the text, not ASCII, and
/// differing in case.
const PAIRS: [(&str, &str); 26] = [
    ("", ""),
    ("", "a"),
    ("a", ""),
    ("a", "a"),
    ("abc", "abcd"),
    ("hello", "l"),
    ("hello", "ll"),
    ("hello", "lo"),
    ("hello", "he"),
    ("hello", "hello"),
    ("hello", "z"),
    ("hello", ""),
    ("hello", "L"),
    ("aaaa", "a"),
    ("aaaa", "aa"),
    ("aaaaa", "aa"),
    ("ababab", "aba"),
    ("aab", "ab"),
    ("h\u{e9}llo", "l"),
    ("h\u{e9}ll\u{e9}", "\u{e9}"),
    ("h\u{e9}llo", "\u{e8}"),
    ("\u{65e5}\u{672c}\u{65e5}", "\u{65e5}"),
    ("\u{65e5}\u{672c}\u{65e5}", "\u{672c}\u{65e5}"),
    ("a\u{1f600}b\u{1f600}", "\u{1f600}"),
    ("a\u{1f600}b\u{1f600}", "b"),
    ("a.b.c", "."),
];

/// Every case, grouped by function.
pub fn cases() -> Vec<Case> {
    let mut out = Vec::new();
    rounding(&mut out);
    positions(&mut out);
    searches(&mut out);
    characters(&mut out);
    formatting(&mut out);
    colors(&mut out);
    geometry(&mut out);
    random_geometry(&mut out);
    units(&mut out);
    filenames(&mut out);
    base64(&mut out);
    out
}

fn rounding(out: &mut Vec<Case>) {
    let half_below = 0.5 - f64::EPSILON / 4.0;
    for x in [
        0.0,
        0.3,
        half_below,
        0.5,
        0.7,
        1.0,
        1.4,
        1.5,
        2.5,
        3.5,
        4.5,
        1e-300,
        99999.5,
        1000000.5,
        2147483646.5,
        2147483647.0,
        2147483647.4,
        2147483647.5,
        2147483648.0,
        2147483648.5,
        2147483649.5,
        4294967295.5,
        4294967296.5,
        4503599627370494.5,
        4503599627370495.5,
        4503599627370497.0,
        9007199254740991.0,
        9007199254740994.0,
        9223372036854774784.0,
        9223372036854775808.0,
        1e19,
        1e300,
        f64::INFINITY,
    ] {
        out.push(num("round", &[V::D(x)]));
        out.push(num("round", &[V::D(-x)]));
    }
    out.push(num("round", &[V::D(f64::NAN)]));
}

fn positions(out: &mut Vec<Case>) {
    for t in TEXTS {
        out.push(num("string_length", &[s(t)]));
        for i in POSITIONS {
            out.push(text("string_char_at", &[s(t), V::D(i)]));
            out.push(num("string_ord_at", &[s(t), V::D(i)]));
            out.push(num("string_byte_at", &[s(t), V::D(i)]));
        }
    }
    for t in ["", "hello", "h\u{e9}\u{1f600}lo"] {
        for i in POSITIONS {
            out.push(text("string_copy", &[s(t), V::D(i), V::D(2.0)]));
            out.push(text("string_copy", &[s(t), V::D(2.0), V::D(i)]));
            out.push(text("string_delete", &[s(t), V::D(i), V::D(2.0)]));
            out.push(text("string_delete", &[s(t), V::D(2.0), V::D(i)]));
            out.push(text("string_insert", &[s("<\u{e9}>"), s(t), V::D(i)]));
        }
        // The start 2^31 - 1 stops the bytecode 15 Windows runner in `string_copy` whatever the
        // count; it is among `POSITIONS`, once for each text.
        for i in FEW.into_iter().filter(|i| *i != 2147483647.0) {
            for n in FEW {
                out.push(text("string_copy", &[s(t), V::D(i), V::D(n)]));
                out.push(text("string_delete", &[s(t), V::D(i), V::D(n)]));
            }
        }
    }
    for i in [0.0, 1.0, 3.0, 9.0] {
        out.push(text("string_insert", &[s(""), s("ab"), V::D(i)]));
        out.push(text("string_insert", &[s("x"), s(""), V::D(i)]));
    }
}

fn searches(out: &mut Vec<Case>) {
    for (t, sub) in PAIRS {
        for name in ["string_pos", "string_last_pos", "string_count"] {
            out.push(num(name, &[s(sub), s(t)]));
        }
        for name in ["string_starts_with", "string_ends_with"] {
            out.push(num(name, &[s(t), s(sub)]));
        }
        for new in ["", "-", "XY", "\u{e9}", sub, &format!("{sub}{sub}")] {
            out.push(text("string_replace", &[s(t), s(sub), s(new)]));
            out.push(text("string_replace_all", &[s(t), s(sub), s(new)]));
        }
    }
    for (t, sub) in [
        ("", ""),
        ("", "a"),
        ("hello", ""),
        ("hello", "l"),
        ("aaaa", "aa"),
        ("h\u{e9}ll\u{e9}l", "l"),
        ("a\u{1f600}b\u{1f600}", "\u{1f600}"),
    ] {
        for i in POSITIONS {
            out.push(num("string_pos_ext", &[s(sub), s(t), V::D(i)]));
            out.push(num("string_last_pos_ext", &[s(sub), s(t), V::D(i)]));
        }
    }
}

fn characters(out: &mut Vec<Case>) {
    for x in [
        0.0,
        1.0,
        9.0,
        31.0,
        32.0,
        65.0,
        65.4,
        65.5,
        65.6,
        66.5,
        126.0,
        127.0,
        128.0,
        129.0,
        159.0,
        160.0,
        233.0,
        255.0,
        256.0,
        321.0,
        2047.0,
        2048.0,
        12354.0,
        55295.0,
        57344.0,
        65533.0,
        65535.0,
        65536.0,
        128512.0,
        1114111.0,
        1114112.0,
        2097152.0,
        4294967361.0,
        -1.0,
        -191.0,
        -0.4,
        f64::NAN,
        f64::INFINITY,
    ] {
        out.push(text("chr", &[V::D(x)]));
        out.push(text("ansi_char", &[V::D(x)]));
    }
    for t in TEXTS {
        out.push(num("ord", &[s(t)]));
    }
    for t in [
        "\u{7f}",
        "\u{80}",
        "\u{7ff}",
        "\u{800}",
        "\u{ffff}",
        "\u{10000}",
        "\u{10ffff}",
    ] {
        out.push(num("ord", &[s(t)]));
    }
    let filters = [
        "string_upper",
        "string_lower",
        "string_digits",
        "string_letters",
        "string_lettersdigits",
    ];
    // Every ASCII character except NUL, tab and the line ends, in runs.
    let ascii: Vec<char> = (1u8..128)
        .map(char::from)
        .filter(|c| !matches!(c, '\t' | '\n' | '\r'))
        .collect();
    for run in ascii.chunks(16) {
        let run: String = run.iter().collect();
        for name in filters {
            out.push(text(name, &[s(&run)]));
        }
    }
    for t in [
        "",
        "abc",
        "a1B2-\u{e9}\u{c9}3 z",
        "\u{1f600}x\u{10400}\u{10428}",
    ] {
        for name in filters {
            out.push(text(name, &[s(t)]));
        }
    }
    // Characters that are not ASCII, in runs of 32: Latin, Greek and Cyrillic, and the digits of
    // other scripts (Arabic, Devanagari, superscript, circled, full width).
    let blocks = [
        0x80..0x250,
        0x370..0x530,
        0x660..0x680,
        0x960..0x980,
        0x2070..0x2090,
        0x2460..0x2480,
        0xff00..0xff60u32,
    ];
    for block in blocks {
        let chars: Vec<char> = block.filter_map(char::from_u32).collect();
        for run in chars.chunks(32) {
            let run: String = run.iter().collect();
            for name in filters {
                out.push(text(name, &[s(&run)]));
            }
        }
    }
}

fn formatting(out: &mut Vec<Case>) {
    for x in [
        0.0,
        -0.0,
        0.5,
        1.5,
        2.5,
        -0.5,
        -0.04,
        0.05,
        0.15,
        0.25,
        0.35,
        1.005,
        2.675,
        9.995,
        123.456,
        -123.456,
        PI,
        1e-7,
        99999.99999,
        1234567890123.0,
        1e15,
        1e16,
        1e20,
        123456789012345680000.0,
        1e300,
        f64::NAN,
        f64::INFINITY,
        f64::NEG_INFINITY,
    ] {
        for (total, decimals) in [
            (0.0, 0.0),
            (1.0, 0.0),
            (5.0, 0.0),
            (0.0, 1.0),
            (3.0, 1.0),
            (0.0, 2.0),
            (5.0, 2.0),
            (10.0, 3.0),
            (0.0, 10.0),
            (3.0, 17.0),
            (0.0, 25.0),
        ] {
            out.push(text(
                "string_format",
                &[V::D(x), V::D(total), V::D(decimals)],
            ));
        }
    }
    for i in POSITIONS.into_iter().filter(|i| !(100.0..1e18).contains(i)) {
        out.push(text("string_format", &[V::D(-1.25), V::D(i), V::D(1.0)]));
        out.push(text("string_format", &[V::D(-1.25), V::D(4.0), V::D(i)]));
    }
    // A negative total or number of decimals, wider than the number.
    for (total, decimals) in [
        (-12.0, 0.0),
        (-12.0, 2.0),
        (-3.0, 5.0),
        (12.0, -2.0),
        (-12.0, -2.0),
    ] {
        for x in [0.0, -1.25, 99.996] {
            out.push(text(
                "string_format",
                &[V::D(x), V::D(total), V::D(decimals)],
            ));
        }
    }
    // Numbers of every size, with digits that round and that end in a tie.
    let mut random = Random(1);
    for i in 0..200 {
        let digits = (random.unit() * 1e9).floor();
        let scale = 10f64.powi(i % 24 - 12);
        let x = if i % 3 == 0 {
            (digits + 0.5) / 1024.0
        } else {
            digits * scale
        };
        let x = if i % 2 == 0 { x } else { -x };
        let decimals = f64::from(i % 7);
        out.push(text("string_format", &[V::D(x), V::D(8.0), V::D(decimals)]));
    }
}

/// A fixed sequence of numbers (the constants are Knuth's MMIX generator's), so that the cases are
/// the same in every run.
struct Random(u64);

impl Random {
    /// The next number, at least 0 and below 1, with 32 bits.
    fn unit(&mut self) -> f64 {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (self.0 >> 32) as f64 / 4294967296.0
    }

    /// A color with every channel random.
    fn color(&mut self) -> f64 {
        (self.unit() * 16777216.0).floor()
    }
}

fn colors(out: &mut Vec<Case>) {
    let mut colors: Vec<f64> = vec![
        16777215.0,
        16777216.0,
        4294967295.0,
        4294967296.0,
        -1.0,
        255.4,
        255.5,
        255.6,
        1e19,
        f64::NAN,
        f64::INFINITY,
    ];
    // Every pairing of these channel values.
    let channel = [0u32, 1, 2, 63, 127, 128, 200, 254, 255];
    for r in channel {
        for g in channel {
            for b in channel {
                colors.push(f64::from(r | g << 8 | b << 16));
            }
        }
    }
    for c in &colors {
        for name in ["color_get_hue", "color_get_saturation", "color_get_value"] {
            out.push(num(name, &[V::D(*c)]));
        }
    }
    for h in [
        0.0, 1.0, 20.0, 42.0, 42.5, 43.0, 85.0, 100.0, 127.5, 128.0, 170.0, 200.0, 212.0, 213.0,
        254.0, 255.0,
    ] {
        for sat in [0.0, 1.0, 100.0, 127.5, 254.0, 255.0] {
            for v in [0.0, 1.0, 100.0, 127.5, 254.0, 255.0] {
                out.push(num("make_color_hsv", &[V::D(h), V::D(sat), V::D(v)]));
            }
        }
    }
    for x in [
        -256.0,
        -1.0,
        -0.5,
        0.4,
        0.5,
        0.6,
        255.5,
        256.0,
        300.0,
        1000.0,
        4294967297.0,
        f64::NAN,
        f64::INFINITY,
    ] {
        out.push(num("make_color_hsv", &[V::D(x), V::D(200.0), V::D(100.0)]));
        out.push(num("make_color_hsv", &[V::D(100.0), V::D(x), V::D(100.0)]));
        out.push(num("make_color_hsv", &[V::D(100.0), V::D(200.0), V::D(x)]));
    }
    for (a, b) in [
        (0.0, 16777215.0),
        (16777215.0, 0.0),
        (255.0, 16711680.0),
        (1193046.0, 11259375.0),
        (4294967295.0, 0.0),
        (-1.0, 0.0),
        (16777216.0, 1.0),
        (100.6, 200.5),
    ] {
        for t in [
            -1.0,
            -0.1,
            0.0,
            0.1,
            0.25,
            0.3,
            0.33,
            0.499,
            0.5,
            0.501,
            0.7,
            0.75,
            0.9,
            0.999,
            1.0,
            1.1,
            2.0,
            300.0,
            f64::NAN,
            f64::INFINITY,
        ] {
            out.push(num("merge_color", &[V::D(a), V::D(b), V::D(t)]));
        }
    }
    let mut random = Random(2);
    for i in 0..600 {
        let c = random.color();
        for name in ["color_get_hue", "color_get_saturation"] {
            out.push(num(name, &[V::D(c)]));
        }
        let hsv = [random.unit(), random.unit(), random.unit()].map(|x| x * 256.0);
        let hsv = if i % 2 == 0 { hsv.map(f64::floor) } else { hsv };
        out.push(num("make_color_hsv", &hsv.map(V::D)));
        let t = if i % 2 == 0 {
            random.unit()
        } else {
            f64::from(i % 20) / 20.0
        };
        out.push(num(
            "merge_color",
            &[V::D(random.color()), V::D(random.color()), V::D(t)],
        ));
    }
}

fn geometry(out: &mut Vec<Case>) {
    let d = |v: &[f64]| -> Vec<V> { v.iter().map(|x| V::D(*x)).collect() };
    // Rectangles in every relation to the circle at (10, 10) of radius 5.
    let edges = [0.0, 5.0, 6.0, 7.0, 10.0, 13.0, 14.0, 15.0, 20.0];
    for x1 in edges {
        for x2 in edges {
            for (y1, y2) in [
                (0.0, 20.0),
                (0.0, 5.0),
                (7.0, 13.0),
                (6.0, 7.0),
                (13.0, 7.0),
                (15.0, 20.0),
                (10.0, 10.0),
                (14.0, 14.5),
            ] {
                out.push(num(
                    "rectangle_in_circle",
                    &d(&[x1, y1, x2, y2, 10.0, 10.0, 5.0]),
                ));
                out.push(num(
                    "rectangle_in_triangle",
                    &d(&[x1, y1, x2, y2, 0.0, 0.0, 20.0, 0.0, 10.0, 20.0]),
                ));
            }
        }
    }
    for radius in [0.0, -5.0, f64::NAN, f64::INFINITY] {
        out.push(num(
            "rectangle_in_circle",
            &d(&[8.0, 8.0, 12.0, 12.0, 10.0, 10.0, radius]),
        ));
        out.push(num(
            "rectangle_in_circle",
            &d(&[10.0, 10.0, 10.0, 10.0, 10.0, 10.0, radius]),
        ));
        out.push(num(
            "rectangle_in_circle",
            &d(&[8.0, radius, 12.0, 12.0, 10.0, 10.0, 5.0]),
        ));
        out.push(num(
            "rectangle_in_triangle",
            &d(&[8.0, radius, 12.0, 12.0, 0.0, 0.0, 20.0, 0.0, 10.0, 20.0]),
        ));
    }
    // Triangles inside the rectangle, crossing it with no corner inside, of the other
    // orientation, and with no area.
    for t in [
        [6.0, 6.0, 9.0, 6.0, 7.0, 9.0],
        [-10.0, 7.0, 30.0, 7.0, 30.0, 8.0],
        [10.0, 20.0, 20.0, 0.0, 0.0, 0.0],
        [7.0, 7.0, 7.0, 7.0, 7.0, 7.0],
        [0.0, 0.0, 10.0, 10.0, 20.0, 20.0],
        [100.0, 100.0, 110.0, 100.0, 100.0, 110.0],
        [0.0, 0.0, 14.0, 0.0, 0.0, 14.0],
        [0.0, 0.0, 100.0, 0.0, 0.0, 100.0],
    ] {
        for r in [
            [5.0, 5.0, 10.0, 10.0],
            [10.0, 10.0, 5.0, 5.0],
            [0.0, 0.0, 20.0, 20.0],
            [7.0, 7.0, 7.0, 7.0],
        ] {
            let mut v = r.to_vec();
            v.extend(t);
            out.push(num("rectangle_in_triangle", &d(&v)));
        }
    }
    let vectors = [
        [0.0, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [0.0, -2.0, 0.0],
        [3.0, 4.0, 0.0],
        [-1.0, 1.0, 1.0],
        [0.1, 0.2, 0.3],
        [1e200, 1e200, 0.0],
        [1e-200, 0.0, 1e-200],
        [1e30, 1.0, 1.0],
        [f64::INFINITY, 1.0, 0.0],
        [f64::NAN, 1.0, 0.0],
    ];
    for a in vectors {
        for b in vectors {
            out.push(num("dot_product_normalised", &d(&[a[0], a[1], b[0], b[1]])));
            out.push(num(
                "dot_product_3d_normalised",
                &d(&[a[0], a[1], a[2], b[0], b[1], b[2]]),
            ));
        }
    }
}

/// Coordinates that are not whole, and vectors of every direction and length.
fn random_geometry(out: &mut Vec<Case>) {
    let mut random = Random(3);
    for _ in 0..300 {
        let rectangle = [(); 4].map(|()| random.unit() * 20.0);
        let mut circle = rectangle.to_vec();
        circle.extend([
            random.unit() * 20.0,
            random.unit() * 20.0,
            random.unit() * 12.0,
        ]);
        out.push(num(
            "rectangle_in_circle",
            &circle.into_iter().map(V::D).collect::<Vec<_>>(),
        ));
        let vectors = [(); 6].map(|()| (random.unit() - 0.5) * 100.0);
        out.push(num("dot_product_3d_normalised", &vectors.map(V::D)));
        out.push(num(
            "dot_product_normalised",
            &[vectors[0], vectors[1], vectors[2], vectors[3]].map(V::D),
        ));
    }
}

fn units(out: &mut Vec<Case>) {
    for x in [
        0.0,
        -0.0,
        0.1,
        0.25,
        0.5,
        1.0,
        2.0,
        3.0,
        6.0,
        7.0,
        10.0,
        20.0,
        60.0,
        90.0,
        120.0,
        133.7,
        1e10,
        1e-10,
        1e300,
        -1.0,
        -3.0,
        -6.0,
        -20.0,
        -60.0,
        -1000.0,
        f64::NAN,
        f64::INFINITY,
        f64::NEG_INFINITY,
    ] {
        for name in [
            "db_to_lin",
            "lin_to_db",
            "time_bpm_to_seconds",
            "time_seconds_to_bpm",
        ] {
            out.push(num(name, &[V::D(x)]));
        }
    }
    let mut random = Random(4);
    for _ in 0..200 {
        let x = random.unit();
        out.push(num("db_to_lin", &[V::D(x * 100.0 - 80.0)]));
        out.push(num("lin_to_db", &[V::D(x * 2.0)]));
        out.push(num("time_bpm_to_seconds", &[V::D(x * 300.0)]));
        out.push(num("time_seconds_to_bpm", &[V::D(x * 10.0)]));
    }
}

fn filenames(out: &mut Vec<Case>) {
    for f in [
        "",
        ".",
        "..",
        "/",
        "\\",
        "a",
        "a.txt",
        "a.tar.gz",
        ".hidden",
        "a.",
        "dir/a.txt",
        "dir\\a.txt",
        "dir/sub\\a.txt",
        "dir\\sub/a.txt",
        "dir.d/a",
        "dir.d\\a",
        "dir/",
        "dir\\",
        "/a.txt",
        "\\a.txt",
        "//host/a.txt",
        "\\\\host\\share\\a.txt",
        "C:",
        "C:a.txt",
        "C:\\a.txt",
        "C:/dir/a.txt",
        "C:\\dir\\sub\\a.b.c",
        "d\u{ef}r/\u{e9}.t\u{e9}",
        "\u{e9}:\\a.txt",
    ] {
        for name in [
            "filename_name",
            "filename_path",
            "filename_dir",
            "filename_drive",
            "filename_ext",
        ] {
            out.push(text(name, &[s(f)]));
        }
        for new in ["", ".png", "png", "."] {
            out.push(text("filename_change_ext", &[s(f), s(new)]));
        }
    }
}

fn base64(out: &mut Vec<Case>) {
    for t in [
        "",
        "a",
        "ab",
        "abc",
        "abcd",
        "~~~???",
        "\u{e9}",
        "\u{65e5}\u{672c}",
        "a\u{1f600}",
        "\u{1}\u{7f}",
        "The quick brown fox jumps over the lazy dog, twice: The quick brown fox jumps over the lazy dog.",
    ] {
        out.push(text("base64_encode", &[s(t)]));
    }
    for t in [
        "", "YQ==", "YWI=", "YWJj", "YWJjZA==", "YQ", "YWI", "YWJjZA", "Y", "=", "====",
        "YQ==YQ==", "Y Q==", "YW Jj", "YWJj!", "!YWJj", "YW-_", "YW+/", "fn5+Pz8/", "w6k=",
        "5pel5pys", "8J+YgA==",
    ] {
        out.push(text("base64_decode", &[s(t)]));
    }
}
