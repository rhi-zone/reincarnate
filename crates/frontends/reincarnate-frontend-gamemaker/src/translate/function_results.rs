//! The bodies of `function_bodies.rs` checked against every result of the runners
//! (`docs/gamemaker-runner-probes/results/*.functions.tsv`).
//!
//! A row is one call: `runner`, `fn.name arguments`, `call`, and what the call returned:
//! `<text> | kind | length in bytes` for a string, `text | kind | bits of the double` for a number.
//! For each runner, the module is built for the target the runner belongs to, emitted as TypeScript
//! and run under `bun`, and every call has to return the same bits or the same text. A row is left
//! out only for a reason of [`exclusion`], which looks at the arguments alone, and the functions with
//! no body on the runner are exactly the ones the test names.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use datawin::{BytecodeVersion, RuntimeVersion};
use reincarnate_backend_typescript::emit::emit_module_to_string;
use reincarnate_core::ir::builder::ModuleBuilder;
use reincarnate_core::ir::module::Module;
use reincarnate_core::ir::ty::Type;
use reincarnate_core::pipeline::{DebugConfig, LoweringConfig, PassConfig};
use reincarnate_core::typecheck::check_module;

use super::runner::{Platform, Target};
use super::runner_results::{literal, rows, tokens, Literal};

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
            let start = number(1).trunc();
            (before_17 && start.is_finite() && start - 1.0 > s.chars().count() as f64)
                .then_some(COPY)
        }
        ("string_format", _) => {
            let to_2024_11 = target.runtime < RuntimeVersion::new(2024, 13, 0, 0);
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
        _ => None,
    }
}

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

/// What is wrong with `got`, which the emitted call printed, against the runner's `output`.
fn difference(output: &str, got: &str) -> Option<String> {
    if let Some(got) = got.strip_prefix("s:") {
        let got: String = got
            .split_terminator(',')
            .map(|c| char::from_u32(u32::from_str_radix(c, 16).unwrap()).unwrap())
            .collect();
        let same = string_result(output) == Some((got.as_str(), got.len()));
        return (!same).then_some(got);
    }
    let bits = got.strip_prefix("n:").unwrap_or_else(|| panic!("{got}"));
    let bits: i64 = bits.parse().unwrap();
    let got = f64::from_bits(bits as u64);
    let expected = output
        .rsplit_once(" | ")
        .and_then(|(_, bits)| bits.parse::<i64>().ok())
        .map(|bits| f64::from_bits(bits as u64));
    // The sign and payload of a NaN are not values of the IR.
    let same = match expected {
        Some(expected) => {
            expected.to_bits() == got.to_bits() || (expected.is_nan() && got.is_nan())
        }
        None => false,
    };
    (!same || output.starts_with('<')).then(|| format!("{got:?}"))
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
    module
}

/// `module` as TypeScript.
fn emit(module: Module) -> String {
    let pipeline = reincarnate_core::transforms::build_pipeline(&PassConfig::default()).unwrap();
    let module = pipeline.run(module).unwrap();
    emit_module_to_string(
        check_module(module).unwrap_or_else(|e| panic!("{e}")),
        &LoweringConfig::default(),
        None,
        &DebugConfig::none(),
    )
    .unwrap()
}

struct Expected<'a> {
    /// Probed functions with no body on this runner, besides [`REFUSED`].
    also_refused: &'a [&'a str],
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
        let func = module.lookup_runtime(name).expect("a registered function");
        let func = &module.functions[func];
        func.inline_hint.has_body().then(|| func.name.clone())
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
        let args: Vec<Literal> = tokens(args)
            .iter()
            .map(|t| literal(t).unwrap_or_else(|| panic!("{file} `{case}`: argument {t}")))
            .collect();
        if let Some(reason) = exclusion(target, name, &args) {
            *excluded.entry(reason).or_default() += 1;
            continue;
        }
        calls.push((row, emitted, args));
    }

    let mut script = String::from(SHOW);
    for (_, name, args) in &calls {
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
        writeln!(script, "show({name}({}));", args.join(", ")).unwrap();
    }
    script.push_str("console.log(out.join(\"\\n\"));\n");

    let source = emit(module);
    let printed = run(file, &format!("{source}\n{script}"));
    let printed: Vec<&str> = printed.lines().collect();
    assert_eq!(printed.len(), calls.len(), "{file}: one line for each call");

    let mut wrong = Vec::new();
    let mut not_utf8 = 0;
    let mut matched = 0;
    for ((row, name, _), got) in calls.iter().zip(printed) {
        if name == "chr" && got == "s:fffd," {
            // The harness reads the bytes with U+FFFD for each that is not UTF-8.
            let invalid = string_result(&row.output)
                .is_some_and(|(text, _)| text.starts_with('\u{fffd}') && text != "\u{fffd}");
            if invalid {
                not_utf8 += 1;
                continue;
            }
        }
        match difference(&row.output, got) {
            None => matched += 1,
            Some(got) => wrong.push(format!(
                "{}: the runner {}, the body {got}",
                row.case, row.output
            )),
        }
    }
    println!("{file}: {matched} matched, {not_utf8} not UTF-8, excluded {excluded:?}, refused {refused:?}");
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
    assert_eq!(
        (matched, not_utf8),
        (expected.matched, expected.not_utf8),
        "{file}: the rows that match"
    );
}

/// Run `code` under `bun` and give what it prints.
fn run(name: &str, code: &str) -> String {
    let dir = std::env::temp_dir().join(format!(
        "gml-function-results-{}-{name}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("functions.ts");
    std::fs::write(&file, code).unwrap();
    let output = std::process::Command::new("bun")
        .arg("run")
        .arg(&file)
        .output()
        .expect("bun is required for this test");
    let _ = std::fs::remove_dir_all(&dir);
    assert!(
        output.status.success(),
        "{name}: bun failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

fn target(bytecode: u8, platform: Platform, runtime: RuntimeVersion) -> Target {
    Target {
        bytecode: BytecodeVersion(bytecode),
        platform: Some(platform),
        runtime,
    }
}

const ASTRAL: &str = "a character above U+FFFF before bytecode 17";
const COPY: &str = "a copy from after the end";
const DIGITS: &str = "a formatted number of more than 200 digits";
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
fn windows_bytecode_15_functions() {
    check(
        "bc15-1.0.0.1255.functions.tsv",
        target(15, Platform::Windows, RuntimeVersion::new(1, 0, 0, 1255)),
        Expected {
            also_refused: &["filename_change_ext"],
            excluded: &[(ASTRAL, 732), (COPY, 211), (DIGITS, 11), (WIDTH, 4)],
            not_utf8: 3,
            matched: 10044,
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
            excluded: &[(ASTRAL, 430), (DIGITS, 11), (WIDTH, 4)],
            not_utf8: 3,
            matched: 9651,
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
            excluded: &[(ASTRAL, 732), (COPY, 211), (DIGITS, 11), (WIDTH, 4)],
            not_utf8: 3,
            matched: 10015,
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
            excluded: &[(ASTRAL, 732), (COPY, 211), (DIGITS, 11), (WIDTH, 7)],
            not_utf8: 3,
            matched: 10041,
        },
    );
}

#[test]
fn windows_2023_8_functions() {
    check(
        "bc17-2023.8.functions.tsv",
        target(17, Platform::Windows, RuntimeVersion::new(2023, 8, 0, 0)),
        Expected {
            also_refused: &["lin_to_db", "string_delete"],
            excluded: &[(DIGITS, 11), (WIDTH, 6)],
            not_utf8: 4,
            matched: 11390,
        },
    );
}

#[test]
fn windows_2024_4_functions() {
    check(
        "bc17-2024.4.functions.tsv",
        target(17, Platform::Windows, RuntimeVersion::new(2024, 4, 0, 0)),
        Expected {
            also_refused: &["lin_to_db", "string_delete"],
            excluded: &[(DIGITS, 11), (WIDTH, 6)],
            not_utf8: 4,
            matched: 11390,
        },
    );
}

#[test]
fn windows_2024_11_functions() {
    check(
        "bc17-2024.11.functions.tsv",
        target(17, Platform::Windows, RuntimeVersion::new(2024, 11, 0, 0)),
        Expected {
            also_refused: &["lin_to_db"],
            excluded: &[(DIGITS, 11), (WIDTH, 6)],
            not_utf8: 4,
            matched: 12296,
        },
    );
}

#[test]
fn windows_2024_13_functions() {
    check(
        "bc17-2024.13.functions.tsv",
        target(17, Platform::Windows, RuntimeVersion::new(2024, 13, 0, 0)),
        Expected {
            also_refused: &["lin_to_db"],
            excluded: &[(WIDTH, 6)],
            not_utf8: 4,
            matched: 12307,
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
    let printed = run("long-formats", &format!("{source}\n{script}"));
    let printed: Vec<&str> = printed.lines().collect();
    assert_eq!(printed.len(), expected.len());
    for (got, expected) in printed.iter().zip(&expected) {
        let output = format!("<{expected}> | 0 | {}", expected.len());
        assert_eq!(difference(&output, got), None, "{expected}");
    }
}
