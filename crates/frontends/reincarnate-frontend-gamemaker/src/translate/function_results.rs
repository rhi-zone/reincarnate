//! The bodies of `function_bodies.rs` checked against every result of the runners
//! (`docs/gamemaker-runner-probes/results/*.functions.tsv`).
//!
//! A row is one call: `runner`, `fn.name arguments`, `call`, and what the call returned:
//! `<text> | kind | length in bytes` for a string, `text | kind | bits of the double` for a number.
//! For each runner, the module is built for the target the runner belongs to, emitted as TypeScript
//! and run under `bun`, and every call has to return the same bits or the same text. A row is left
//! out only for a reason of [`exclusion`], which looks at the arguments alone, and the functions with
//! no body on the runner are exactly the ones the test names. Two differences are allowed and
//! counted: a result of [`TRANSCENDENTAL`] may be some units in the last place off, and where one of
//! [`DOMAIN`] stops the runner the body has to return a NaN.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use datawin::{BytecodeVersion, RuntimeVersion};
use reincarnate_backend_typescript::emit::emit_module_to_string;
use reincarnate_core::ir::builder::ModuleBuilder;
use reincarnate_core::ir::func::InlineHint;
use reincarnate_core::ir::module::Module;
use reincarnate_core::ir::ty::{FunctionSig, Type};
use reincarnate_core::pipeline::{DebugConfig, LoweringConfig, PassConfig};
use reincarnate_core::typecheck::check_module;

use crate::run_typescript::run_typescript;

use super::runner::{Platform, Target};
use super::runner_results::{literal, rows, runtime_config, tokens, Literal};

/// Why the result of a call is not one a body can reproduce, from its arguments; `None` when it has
/// to match. The reasons are explained in `function_bodies.rs`.
fn exclusion(target: Target, name: &str, args: &[Literal]) -> Option<&'static str> {
    let before_17 = target.bytecode.0 < 17;
    let number = |i: usize| match args.get(i) {
        Some(Literal::Double(x)) => *x,
        other => panic!("{name}: argument {i} is {other:?}"),
    };
    // Every other argument of a formatting is small.
    const FAR: f64 = 1e9;
    match (name, args) {
        (_, args)
            if before_17
                && args
                    .iter()
                    .any(|a| matches!(a, Literal::Str(s) if s.chars().any(|c| c > '\u{ffff}'))) =>
        {
            Some(ASTRAL)
        }
        ("string_copy", [Literal::Str(s), ..]) => {
            let mut start = number(1).trunc();
            if !before_17 && start.abs() < 9223372036854775808.0 {
                start = f64::from(start as i64 as i32);
            }
            let before_2023 = target.runtime < Some(RuntimeVersion::new(2023, 0, 0, 0));
            (before_2023 && start.is_finite() && start - 1.0 > s.chars().count() as f64)
                .then_some(COPY)
        }
        ("string_format", _) => {
            let to_2024_11 = target.runtime < Some(RuntimeVersion::new(2024, 13, 0, 0));
            if to_2024_11 && number(0).is_finite() && number(0).abs() >= 1e200 {
                return Some(DIGITS);
            }
            // Bytecode 16 reads a NaN and an infinity as -2^31, the others as 0.
            let read = |x: f64| match (x.is_finite(), target.bytecode.0 == 16) {
                (true, _) => x,
                (false, true) => -2147483648.0,
                (false, false) => 0.0,
            };
            let (total, decimals) = (read(number(1)), read(number(2)));
            // A negative number of decimals is not a format before bytecode 17, whatever its size.
            let literal = before_17 && decimals <= -1.0;
            let far_width = total.abs() >= FAR;
            let far_decimals = decimals.abs() >= FAR;
            (!literal && (far_width || far_decimals)).then_some(WIDTH)
        }
        ("sin" | "cos" | "tan" | "dsin" | "dcos" | "dtan", _) => {
            let windows_15 = target.bytecode.0 == 15 && target.platform == Some(Platform::Windows);
            (windows_15 && number(0).is_finite() && number(0).abs() >= 1e15).then_some(FAR_ANGLE)
        }
        _ => None,
    }
}

/// Functions whose result comes from the mathematics of the C library in the runner and of the
/// engine under `bun`, neither of which rounds it correctly.
const TRANSCENDENTAL: [&str; 20] = [
    "arccos",
    "arcsin",
    "arctan",
    "arctan2",
    "cos",
    "darccos",
    "darcsin",
    "darctan",
    "darctan2",
    "dcos",
    "dsin",
    "dtan",
    "exp",
    "lengthdir_x",
    "lengthdir_y",
    "log10",
    "log2",
    "power",
    "sin",
    "tan",
];

/// Functions that stop the runner for an argument outside their domain.
const DOMAIN: [&str; 5] = ["arccos", "arcsin", "darccos", "darcsin", "sqrt"];

/// Prints each result as [`difference`] reads it.
const SHOW: &str = "const out: string[] = [];\n\
         function show(v: number | boolean | string): void {\n\
           if (typeof v === \"string\") {\n\
             out.push(\"s:\" + Array.from(v, (c) => c.codePointAt(0)!.toString(16) + \",\").join(\"\"));\n\
             return;\n\
           }\n\
           const view = new DataView(new ArrayBuffer(8));\n\
           view.setFloat64(0, Number(v));\n\
           out.push(\"n:\" + view.getBigInt64(0));\n\
         }\n";

/// `s` as a TypeScript string literal.
fn quoted(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else {
            write!(out, "\\u{{{:x}}}", c as u32).unwrap();
        }
    }
    out.push('"');
    out
}

/// The text and the length in bytes of a string result.
fn string_result(output: &str) -> Option<(&str, usize)> {
    let (rest, length) = output.rsplit_once(" | ")?;
    let (text, _kind) = rest.rsplit_once(" | ")?;
    let text = text.strip_prefix('<')?.strip_suffix('>')?;
    Some((text, length.parse().ok()?))
}

const OUT_OF_BOUNDS: &str = "string_delete :: index is not within the string bounds. | ";

/// How the result of an emitted call compares with the runner's.
#[derive(Debug, PartialEq)]
enum Comparison {
    Same,
    /// This many units in the last place off, of a single if both results are singles.
    Off(u64),
    /// A NaN where the runner stops.
    NanForStop,
    Different(String),
}

/// More units in the last place off than this is another result.
const FARTHEST: u64 = 64;

/// Compares `got`, which the emitted call printed, with the runner's `output`.
fn compare(target: Target, output: &str, got: &str) -> Comparison {
    let same_or = |same: bool, got: String| match same {
        true => Comparison::Same,
        false => Comparison::Different(got),
    };
    // Runtime 2024.14 also writes this to the debug output, each time the call is made.
    let output = &output.replace(OUT_OF_BOUNDS, "");
    if let Some(got) = got.strip_prefix("s:") {
        let got: String = got
            .split_terminator(',')
            .map(|c| char::from_u32(u32::from_str_radix(c, 16).unwrap()).unwrap())
            .collect();
        // The harness prints a line break as ` | `, and the length tells CR and LF from one of them.
        let printed = got.replace("\r\n", " | ");
        let same = string_result(output) == Some((printed.as_str(), got.len()));
        return same_or(same, got);
    }
    let bits = got.strip_prefix("n:").unwrap_or_else(|| panic!("{got}"));
    let bits: i64 = bits.parse().unwrap();
    let got = f64::from_bits(bits as u64);
    if output.starts_with("STOPPED") && got.is_nan() {
        return Comparison::NanForStop;
    }
    let expected_bits = output
        .rsplit_once(" | ")
        .and_then(|(_, bits)| bits.parse::<i64>().ok());
    let (Some(expected_bits), false) = (expected_bits, output.starts_with('<')) else {
        return Comparison::Different(format!("{got:?}"));
    };
    // The sign and payload of a NaN are not values of the IR. Builds 466 and 1757 print the bits, an
    // integer, rounded to a double.
    let rounded_bits = [466, 1757]
        .map(|build| Some(RuntimeVersion::new(1, 0, 0, build)))
        .contains(&target.runtime);
    let same = expected_bits == bits
        || (f64::from_bits(expected_bits as u64).is_nan() && got.is_nan())
        || (rounded_bits && expected_bits as f64 == bits as f64);
    let expected = f64::from_bits(expected_bits as u64);
    let single = |x: f64| x == f64::from(x as f32);
    let units = if single(expected) && single(got) {
        let bits = |x: f64| i64::from((x as f32).to_bits() as i32);
        bits(expected).abs_diff(bits(got))
    } else {
        expected_bits.abs_diff(bits)
    };
    if !same && (1..=FARTHEST).contains(&units) {
        return Comparison::Off(units);
    }
    same_or(same, format!("{got:?}"))
}

/// The module of the frontend with the bodies under test and those they call; the other runtime
/// bodies need the runtime's own modules to run.
fn module_for(target: Target) -> Module {
    let mut mb = ModuleBuilder::new("function_results");
    let rt_type_id = mb.intern_type("GameRuntime");
    let rt_ty = Type::Instance(rt_type_id, vec![]);
    crate::register_gml_builtins(&mut mb, rt_type_id).unwrap();
    crate::register_gml_syscall_intrinsics(mb.module_mut(), rt_ty.clone()).unwrap();
    crate::register_gml_operator_builtins(mb.module_mut(), rt_ty).unwrap();
    let mut module = mb.build();
    crate::register_gml_backend_primitives(&mut module).unwrap();
    crate::runtime_bodies::register_operator_bodies(&mut module).unwrap();
    crate::function_bodies::attach(&mut module, target).unwrap();
    if target.bytecode.0 == 17 {
        crate::runtime_bodies::attach_body_is_nan(&mut module).unwrap();
        crate::runtime_bodies::attach_body_is_infinity(&mut module).unwrap();
    }
    // Every body is emitted as a function to call, the ones that are inlined in a program too.
    for func in module.functions.values_mut() {
        if func.inline_hint == InlineHint::Always {
            func.inline_hint = InlineHint::Never;
        }
    }
    // Declared with `Value` (TODO.md), so the types the body has are not the declared ones.
    for (name, params, return_ty) in [
        ("is_nan", 1, Type::Bool),
        ("is_infinity", 1, Type::Bool),
        ("matrix_build", 9, Type::Array(Box::new(Type::Float(64)))),
    ] {
        let func = module.lookup_runtime(name).unwrap();
        module.functions[func].sig = FunctionSig {
            params: vec![Type::Float(64); params],
            return_ty,
            ..Default::default()
        };
    }
    module
}

/// `module` as TypeScript.
fn emit(module: Module) -> String {
    let pipeline = reincarnate_core::transforms::build_pipeline(&PassConfig::default()).unwrap();
    let module = pipeline.run(module).unwrap();
    emit_module_to_string(
        check_module(module).unwrap_or_else(|e| panic!("{e}")),
        &LoweringConfig::default(),
        Some(&runtime_config()),
        &DebugConfig::none(),
    )
    .unwrap()
}

struct Expected<'a> {
    /// Probed functions with no body on this runner, besides [`REFUSED`].
    also_refused: &'a [&'a str],
    /// Results of [`TRANSCENDENTAL`] some units in the last place off: how many, and how far the farthest.
    off: &'a [(&'a str, usize, u64)],
    /// Calls that stop the runner and return a NaN here.
    stopped: usize,
    /// Rows left out, by reason.
    excluded: &'a [(&'a str, usize)],
    /// `chr` of a number that is not a character: the runner returns bytes that are not UTF-8 and the
    /// body U+FFFD.
    not_utf8: usize,
    matched: usize,
}

fn check(file: &str, target: Target, expected: Expected) {
    let rows = rows(file);
    let module = module_for(target);
    // The name the function is emitted under when it has a body; `name` may be an alias.
    let emitted = |name: &str| {
        let name = match name {
            "max" => "runner_max_f64",
            "min" => "runner_min_f64",
            "mean" => "runner_sum_f64",
            name => name,
        };
        let func = module.lookup_runtime(name).expect("a registered function");
        let func = &module.functions[func];
        func.has_body().then(|| func.name.clone())
    };
    let mut refused = BTreeSet::new();
    let mut excluded: BTreeMap<&str, usize> = BTreeMap::new();
    let mut calls = Vec::new();
    for row in &rows {
        let Some(case) = row.case.strip_prefix("fn.") else {
            continue;
        };
        let (name, args) = case.split_once(' ').unwrap_or((case, ""));
        let Some(emitted) = emitted(name) else {
            refused.insert(name.to_owned());
            continue;
        };
        // An element of an array result.
        let (args, element) = match args.rsplit_once(" [") {
            Some((args, element)) => (args, Some(element.trim_end_matches(']'))),
            None => (args, None),
        };
        let args: Vec<Literal> = tokens(args)
            .iter()
            .map(|t| literal(t).unwrap_or_else(|| panic!("{file} `{case}`: argument {t}")))
            .collect();
        if let Some(reason) = exclusion(target, name, &args) {
            *excluded.entry(reason).or_default() += 1;
            continue;
        }
        calls.push((row, name, emitted, args, element));
    }

    let mut script = String::from(SHOW);
    for (_, name, emitted, args, element) in &calls {
        let args: Vec<String> = args
            .iter()
            .map(|a| match a {
                Literal::Str(s) => quoted(s),
                Literal::Double(x) if x.is_nan() => "NaN".to_owned(),
                Literal::Double(x) if x.is_infinite() && *x > 0.0 => "Infinity".to_owned(),
                Literal::Double(x) if x.is_infinite() => "-Infinity".to_owned(),
                Literal::Double(x) => format!("{x:?}"),
                other => panic!("{file}: {name} of {other:?}"),
            })
            .collect();
        // As a call is translated (`translate/ops.rs`).
        let fold = |first: &str, rest: &[String]| {
            rest.iter()
                .fold(first.to_owned(), |x, y| format!("{emitted}({x}, {y})"))
        };
        let call = match *name {
            "max" | "min" => fold(&args[0], &args[1..]),
            "mean" => format!("{} / {}", fold("0", &args), args.len()),
            _ => format!("{emitted}({})", args.join(", ")),
        };
        let element = element.map_or(String::new(), |i| format!("[{i}]!"));
        writeln!(script, "show({call}{element});").unwrap();
    }
    script.push_str("console.log(out.join(\"\\n\"));\n");

    let source = emit(module);
    let printed = run_typescript(&format!("{source}\n{script}"));
    let printed: Vec<&str> = printed.lines().collect();
    assert_eq!(printed.len(), calls.len(), "{file}: one line for each call");

    let mut wrong = Vec::new();
    let mut not_utf8 = 0;
    let mut matched = 0;
    let mut stopped = 0;
    let mut off: BTreeMap<&str, (usize, u64)> = BTreeMap::new();
    for ((row, name, ..), got) in calls.iter().zip(printed) {
        if *name == "chr" && got == "s:fffd," {
            // The harness reads the bytes with U+FFFD for each that is not UTF-8.
            let invalid = string_result(&row.output)
                .is_some_and(|(text, _)| text.starts_with('\u{fffd}') && text != "\u{fffd}");
            if invalid {
                not_utf8 += 1;
                continue;
            }
        }
        match compare(target, &row.output, got) {
            Comparison::Same => matched += 1,
            Comparison::Off(units) if TRANSCENDENTAL.contains(name) => {
                let (count, farthest) = off.entry(name).or_default();
                *count += 1;
                *farthest = units.max(*farthest);
            }
            Comparison::NanForStop if DOMAIN.contains(name) => stopped += 1,
            other => wrong.push(format!(
                "{}: the runner {}, the body {other:?}",
                row.case, row.output
            )),
        }
    }
    println!("{file}: {matched} matched, {not_utf8} not UTF-8, {stopped} stopped, off {off:?}, excluded {excluded:?}, refused {refused:?}");
    assert!(
        wrong.is_empty(),
        "{file}: {} of {} wrong:\n{}",
        wrong.len(),
        calls.len(),
        wrong[..wrong.len().min(60)].join("\n")
    );
    let names: BTreeSet<String> = REFUSED
        .iter()
        .chain(expected.also_refused)
        .map(|n| (*n).to_owned())
        .collect();
    assert_eq!(refused, names, "{file}: the functions with no body");
    let reasons: BTreeMap<&str, usize> = expected.excluded.iter().copied().collect();
    assert_eq!(excluded, reasons, "{file}: the rows left out");
    let allowed: BTreeMap<&str, (usize, u64)> = expected
        .off
        .iter()
        .map(|(name, count, farthest)| (*name, (*count, *farthest)))
        .collect();
    assert_eq!(off, allowed, "{file}: the results some units off");
    assert_eq!(
        (matched, not_utf8, stopped),
        (expected.matched, expected.not_utf8, expected.stopped),
        "{file}: the rows that match"
    );
}

fn target(bytecode: u8, platform: Platform, runtime: RuntimeVersion) -> Target {
    Target {
        bytecode: BytecodeVersion(bytecode),
        platform: Some(platform),
        runtime: Some(runtime),
    }
}

const ASTRAL: &str = "a character above U+FFFF before bytecode 17";
const COPY: &str = "a copy from after the end";
const DIGITS: &str = "a formatted number of more than 200 digits";
const FAR_ANGLE: &str = "an angle of 10^15 or more on Windows bytecode 15";
const WIDTH: &str = "a formatted width of 10^9 or more";

/// The probed functions with no body on any runner (docs/gamemaker-runner-probes.md, "Functions of
/// numbers and strings", has the reason for each).
const REFUSED: [&str; 10] = [
    "ansi_char",
    "base64_decode",
    "base64_encode",
    "filename_dir",
    "filename_drive",
    "filename_path",
    "rectangle_in_triangle",
    "string_byte_at",
    "string_lower",
    "string_upper",
];

#[test]
fn windows_bytecode_15_466_functions() {
    check(
        "bc15-1.0.0.466.functions.tsv",
        target(15, Platform::Windows, RuntimeVersion::new(1, 0, 0, 466)),
        Expected {
            also_refused: &["filename_change_ext", "string_copy"],
            off: &[("cos", 2, 1), ("sin", 2, 13), ("tan", 2, 13)],
            stopped: 47,
            excluded: &[(ASTRAL, 454), (DIGITS, 11), (WIDTH, 4), (FAR_ANGLE, 30)],
            not_utf8: 3,
            matched: 22807,
        },
    );
}

#[test]
fn windows_bytecode_15_1255_functions() {
    check(
        "bc15-1.0.0.1255.functions.tsv",
        target(15, Platform::Windows, RuntimeVersion::new(1, 0, 0, 1255)),
        Expected {
            also_refused: &["filename_change_ext"],
            off: &[
                ("cos", 2, 1),
                ("log10", 12, 1),
                ("power", 9, 6),
                ("sin", 2, 13),
                ("tan", 2, 13),
            ],
            stopped: 49,
            excluded: &[
                (ASTRAL, 762),
                (COPY, 211),
                (DIGITS, 11),
                (WIDTH, 4),
                (FAR_ANGLE, 30),
            ],
            not_utf8: 3,
            matched: 23183,
        },
    );
}

#[test]
fn linux_bytecode_15_1757_functions() {
    check(
        "bc15-linux-1.0.0.1757.functions.tsv",
        target(15, Platform::Linux, RuntimeVersion::new(1, 0, 0, 1757)),
        Expected {
            also_refused: &["filename_change_ext", "string_copy"],
            off: &[
                ("dcos", 2, 1),
                ("dsin", 2, 1),
                ("lengthdir_x", 2, 1),
                ("sin", 3, 1),
            ],
            stopped: 47,
            excluded: &[(ASTRAL, 454), (DIGITS, 11), (WIDTH, 4)],
            not_utf8: 3,
            matched: 22834,
        },
    );
}

#[test]
fn linux_bytecode_15_1763_functions() {
    check(
        "bc15-linux-1.0.0.1763.functions.tsv",
        target(15, Platform::Linux, RuntimeVersion::new(1, 0, 0, 1763)),
        Expected {
            also_refused: &["filename_change_ext", "filename_ext"],
            off: &[
                ("dcos", 2, 1),
                ("dsin", 2, 1),
                ("exp", 1, 1),
                ("lengthdir_x", 2, 1),
                ("log10", 12, 1),
                ("power", 9, 6),
                ("sin", 3, 1),
            ],
            stopped: 49,
            excluded: &[(ASTRAL, 762), (COPY, 211), (DIGITS, 11), (WIDTH, 4)],
            not_utf8: 3,
            matched: 23180,
        },
    );
}

#[test]
fn linux_bytecode_16_functions() {
    check(
        "bc16-1.0.0.1539.functions.tsv",
        target(16, Platform::Linux, RuntimeVersion::new(1, 0, 0, 1539)),
        Expected {
            also_refused: &["filename_change_ext"],
            off: &[
                ("dcos", 2, 1),
                ("dsin", 2, 1),
                ("exp", 1, 1),
                ("lengthdir_x", 2, 1),
                ("log10", 12, 1),
                ("power", 9, 6),
                ("sin", 3, 1),
            ],
            stopped: 57,
            excluded: &[(ASTRAL, 762), (COPY, 211), (DIGITS, 11), (WIDTH, 7)],
            not_utf8: 3,
            matched: 23207,
        },
    );
}

#[test]
fn windows_2022_1_functions() {
    check(
        "bc17-2022.1.functions.tsv",
        target(17, Platform::Windows, RuntimeVersion::new(2022, 1, 1, 483)),
        Expected {
            also_refused: &[
                "cos",
                "dcos",
                "dsin",
                "dtan",
                "sin",
                "string_format",
                "string_last_pos_ext",
                "string_pos_ext",
                "tan",
            ],
            off: &[("arctan", 1, 1), ("log10", 12, 1), ("power", 9, 6)],
            stopped: 37,
            excluded: &[(COPY, 198)],
            not_utf8: 2,
            matched: 22996,
        },
    );
}

#[test]
fn windows_2022_11_functions() {
    check(
        "bc17-2022.11.functions.tsv",
        target(17, Platform::Windows, RuntimeVersion::new(2022, 11, 1, 75)),
        Expected {
            also_refused: &["string_last_pos_ext", "string_pos_ext"],
            off: &[
                ("arccos", 8, 1),
                ("arcsin", 5, 1),
                ("arctan", 3, 1),
                ("arctan2", 1, 1),
                ("cos", 3, 1),
                ("darccos", 4, 3),
                ("darcsin", 3, 3),
                ("darctan", 1, 1),
                ("dcos", 1, 1),
                ("dsin", 1, 1),
                ("dtan", 2, 1),
                ("log10", 12, 1),
                ("log2", 1, 2),
                ("power", 8, 6),
                ("sin", 5, 1),
                ("tan", 5, 1),
            ],
            stopped: 37,
            excluded: &[(COPY, 198), (DIGITS, 11), (WIDTH, 6)],
            not_utf8: 2,
            matched: 24874,
        },
    );
}

#[test]
fn windows_2023_11_functions() {
    check(
        "bc17-2023.8.functions.tsv",
        target(17, Platform::Windows, RuntimeVersion::new(2023, 11, 1, 160)),
        Expected {
            also_refused: &["lin_to_db"],
            off: &[
                ("arccos", 8, 1),
                ("arcsin", 5, 1),
                ("arctan", 3, 1),
                ("arctan2", 1, 1),
                ("cos", 3, 1),
                ("darccos", 4, 3),
                ("darcsin", 3, 3),
                ("darctan", 1, 1),
                ("dcos", 1, 1),
                ("dsin", 1, 1),
                ("dtan", 2, 1),
                ("log10", 12, 1),
                ("log2", 1, 2),
                ("power", 8, 6),
                ("sin", 5, 1),
                ("tan", 5, 1),
            ],
            stopped: 37,
            excluded: &[(DIGITS, 11), (WIDTH, 6)],
            not_utf8: 4,
            matched: 25732,
        },
    );
}

#[test]
fn windows_2024_4_0_functions() {
    check(
        "bc17-2024.4.0.functions.tsv",
        target(17, Platform::Windows, RuntimeVersion::new(2024, 4, 0, 168)),
        Expected {
            also_refused: &["lin_to_db"],
            off: &[
                ("arccos", 8, 1),
                ("arcsin", 5, 1),
                ("arctan", 3, 1),
                ("arctan2", 1, 1),
                ("cos", 3, 1),
                ("darccos", 4, 3),
                ("darcsin", 3, 3),
                ("darctan", 1, 1),
                ("dcos", 1, 1),
                ("dsin", 1, 1),
                ("dtan", 2, 1),
                ("log10", 12, 1),
                ("log2", 1, 2),
                ("power", 8, 6),
                ("sin", 5, 1),
                ("tan", 5, 1),
            ],
            stopped: 33,
            excluded: &[(DIGITS, 11), (WIDTH, 6)],
            not_utf8: 4,
            matched: 25736,
        },
    );
}

#[test]
fn windows_2024_4_1_functions() {
    check(
        "bc17-2024.4.functions.tsv",
        target(17, Platform::Windows, RuntimeVersion::new(2024, 4, 1, 201)),
        Expected {
            also_refused: &["lin_to_db"],
            off: &[
                ("arccos", 8, 1),
                ("arcsin", 5, 1),
                ("arctan", 3, 1),
                ("arctan2", 1, 1),
                ("cos", 3, 1),
                ("darccos", 4, 3),
                ("darcsin", 3, 3),
                ("darctan", 1, 1),
                ("dcos", 1, 1),
                ("dsin", 1, 1),
                ("dtan", 2, 1),
                ("log10", 12, 1),
                ("log2", 1, 2),
                ("power", 8, 6),
                ("sin", 5, 1),
                ("tan", 5, 1),
            ],
            stopped: 33,
            excluded: &[(DIGITS, 11), (WIDTH, 6)],
            not_utf8: 4,
            matched: 25736,
        },
    );
}

#[test]
fn windows_2024_11_functions() {
    check(
        "bc17-2024.11.functions.tsv",
        target(17, Platform::Windows, RuntimeVersion::new(2024, 11, 0, 226)),
        Expected {
            also_refused: &["lin_to_db"],
            off: &[
                ("arccos", 8, 1),
                ("arcsin", 5, 1),
                ("arctan", 3, 1),
                ("arctan2", 1, 1),
                ("cos", 3, 1),
                ("darccos", 4, 3),
                ("darcsin", 3, 3),
                ("darctan", 1, 1),
                ("dcos", 1, 1),
                ("dsin", 1, 1),
                ("dtan", 2, 1),
                ("log10", 12, 1),
                ("log2", 1, 2),
                ("power", 8, 6),
                ("sin", 5, 1),
                ("tan", 5, 1),
            ],
            stopped: 33,
            excluded: &[(DIGITS, 11), (WIDTH, 6)],
            not_utf8: 4,
            matched: 25736,
        },
    );
}

#[test]
fn windows_2024_13_functions() {
    check(
        "bc17-2024.13.functions.tsv",
        target(17, Platform::Windows, RuntimeVersion::new(2024, 13, 1, 242)),
        Expected {
            also_refused: &["lin_to_db"],
            off: &[
                ("arccos", 8, 1),
                ("arcsin", 5, 1),
                ("arctan", 3, 1),
                ("arctan2", 1, 1),
                ("cos", 3, 1),
                ("darccos", 4, 3),
                ("darcsin", 3, 3),
                ("darctan", 1, 1),
                ("dcos", 1, 1),
                ("dsin", 1, 1),
                ("dtan", 2, 1),
                ("log10", 12, 1),
                ("log2", 1, 2),
                ("power", 8, 6),
                ("sin", 5, 1),
                ("tan", 5, 1),
            ],
            stopped: 33,
            excluded: &[(WIDTH, 6)],
            not_utf8: 4,
            matched: 25747,
        },
    );
}

#[test]
fn windows_2024_14_functions() {
    check(
        "bc17-2024.14.functions.tsv",
        target(17, Platform::Windows, RuntimeVersion::new(2024, 14, 2, 256)),
        Expected {
            also_refused: &["lin_to_db"],
            off: &[
                ("arccos", 10, 1),
                ("arcsin", 5, 1),
                ("arctan", 3, 1),
                ("arctan2", 1, 1),
                ("cos", 3, 1),
                ("darccos", 3, 3),
                ("darcsin", 3, 3),
                ("darctan", 1, 1),
                ("dcos", 1, 1),
                ("dsin", 1, 1),
                ("dtan", 2, 1),
                ("log10", 12, 1),
                ("log2", 1, 2),
                ("power", 8, 6),
                ("sin", 5, 1),
                ("tan", 5, 1),
            ],
            stopped: 33,
            excluded: &[(WIDTH, 6)],
            not_utf8: 4,
            matched: 25746,
        },
    );
}

/// The runs have no result of 100 decimals or more and few of more than 21 digits, where the bodies
/// compute the digits another way: there Rust's formatting, which is exact with ties to even as glibc's
/// is, stands in for a runner.
#[test]
fn long_formats_have_the_exact_digits() {
    let bytecode_16 = target(16, Platform::Linux, RuntimeVersion::new(1, 0, 0, 1539));
    let mut script = String::from(SHOW);
    let mut expected = Vec::new();
    // Values of every size, halves of the last place among them: 2^-101 has 101 decimals, the last a 5.
    let values = [
        0.0,
        0.1,
        1.0 / 3.0,
        2f64.powi(-1),
        2f64.powi(-3),
        3.0 * 2f64.powi(-3),
        2f64.powi(-101),
        3.0 * 2f64.powi(-101),
        2f64.powi(-102),
        5.0 * 2f64.powi(-103),
        1e-100,
        f64::from_bits(1),
        f64::MIN_POSITIVE,
        123_456_789.123_456_79,
        4503599627370497.5,
        9007199254740993.0,
        999999999999999900000.0,
        1e21,
        1.2345678901234567e21,
        1e23,
        2f64.powi(69),
        2f64.powi(100),
        1e100,
        1.7976931348623157e308,
    ];
    for x in values {
        for decimals in [0, 1, 2, 17, 21, 99, 100, 101, 102, 103, 120, 400, 1100] {
            writeln!(script, "show(string_format({x:e}, 0, {decimals}));").unwrap();
            expected.push(format!("{x:.decimals$}"));
        }
    }
    script.push_str("console.log(out.join(\"\\n\"));\n");
    let source = emit(module_for(bytecode_16));
    let printed = run_typescript(&format!("{source}\n{script}"));
    let printed: Vec<&str> = printed.lines().collect();
    assert_eq!(printed.len(), expected.len());
    for (got, expected) in printed.iter().zip(&expected) {
        let output = format!("<{expected}> | 0 | {}", expected.len());
        assert_eq!(
            compare(bytecode_16, &output, got),
            Comparison::Same,
            "{expected}"
        );
    }
}
