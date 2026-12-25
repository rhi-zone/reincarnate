//! The translation checked against every typed case of the runner probe
//! results (`docs/gamemaker-runner-probes/results/*.tsv`).
//!
//! Each row of a result file is one probe case run on one real VM runner:
//! `runner`, `case id`, `description`, `output`. A `v` operand is the literal
//! converted to Variable, so its type is known to the translator. For every
//! row that is one instruction on literals, this test
//!
//! 1. rebuilds the instructions of the case from its id (`arith.add.i.i
//!    2147483647i 1i` is `push.i 2147483647; push.i 1; add.i.i`),
//! 2. translates them for the bytecode version of the runner that produced the
//!    row,
//! 3. when the runner printed a value: either refuses (a refusal is allowed,
//!    never a different answer), or emits the function as TypeScript, runs it
//!    under `bun` and requires the same value the runner printed;
//! 4. when the runner raised an error or stopped: requires a refusal, whose
//!    text quotes the error the runner showed when its dialog could be read.
//!
//! A row is cited by its file and its case id (the second column), which stay
//! the same when rows are added to a file.

use std::path::Path;

use super::tests::{conv_inst, make_ctx, pushi, ret_inst};
use super::*;
use datawin::bytecode::encode::encode;
use reincarnate_backend_typescript::emit::emit_module_to_string;
use reincarnate_core::ir::builder::ModuleBuilder;
use reincarnate_core::pipeline::{DebugConfig, LoweringConfig};
use reincarnate_core::typecheck::check_module;

/// A literal operand of a probe case.
#[derive(Debug, Clone, PartialEq)]
enum Literal {
    Int32(i32),
    Int64(i64),
    Double(f64),
    Bool(bool),
    Str(String),
}

#[derive(Debug, Clone)]
struct Row {
    runner: String,
    case: String,
    output: String,
}

/// The instruction a case runs, with its operand types as `type1`, `type2`.
#[derive(Debug, Clone)]
struct Case {
    opcode: Opcode,
    comparison: Option<datawin::bytecode::types::ComparisonKind>,
    type1: DataType,
    type2: DataType,
    operands: Vec<Literal>,
}

fn data_type(letter: &str) -> Option<DataType> {
    Some(match letter {
        "i" => DataType::Int32,
        "l" => DataType::Int64,
        "d" => DataType::Double,
        "s" => DataType::String,
        "b" => DataType::Bool,
        "v" => DataType::Variable,
        _ => return None,
    })
}

/// Split the operands of a case id: tokens are separated by spaces, a token
/// starting with a quote runs to the next quote.
fn tokens(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut chars = text.chars().peekable();
    while let Some(&c) = chars.peek() {
        if c == ' ' {
            chars.next();
            continue;
        }
        let mut token = String::new();
        if c == '"' {
            token.push(chars.next().unwrap());
            while let Some(c) = chars.next() {
                token.push(c);
                if c == '\\' {
                    if let Some(escaped) = chars.next() {
                        token.push(escaped);
                    }
                } else if c == '"' {
                    break;
                }
            }
        }
        while let Some(&c) = chars.peek() {
            if c == ' ' {
                break;
            }
            token.push(chars.next().unwrap());
        }
        out.push(token);
    }
    out
}

/// The text of a string literal written with Rust's `{:?}` escapes.
fn unescape(text: &str) -> Option<String> {
    let mut out = String::new();
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next()? {
            'n' => out.push('\n'),
            't' => out.push('\t'),
            'r' => out.push('\r'),
            '0' => out.push('\0'),
            '\\' => out.push('\\'),
            '"' => out.push('"'),
            '\'' => out.push('\''),
            // A byte the probe wrote into the string table that may not be UTF-8
            // (`nonascii` rows). The IR reads a string a unit at a time and every
            // unit of 128 or more is the same to it, so the byte stands as the
            // character of that number: the check compares the runner with the
            // conversion on a string of one unit per byte.
            'x' => {
                let hex: String = [chars.next()?, chars.next()?].iter().collect();
                out.push(char::from_u32(u32::from_str_radix(&hex, 16).ok()?)?);
            }
            'u' => {
                if chars.next()? != '{' {
                    return None;
                }
                let mut hex = String::new();
                loop {
                    match chars.next()? {
                        '}' => break,
                        h => hex.push(h),
                    }
                }
                out.push(char::from_u32(u32::from_str_radix(&hex, 16).ok()?)?);
            }
            _ => return None,
        }
    }
    Some(out)
}

fn literal(token: &str) -> Option<Literal> {
    // `@d` and the like name the type the probe read the result back as.
    let token = match token.rfind('@') {
        Some(i) if !token.starts_with('"') || token[..i].ends_with('"') => &token[..i],
        _ => token,
    };
    if let Some(inner) = token.strip_prefix('"') {
        return unescape(inner.strip_suffix('"')?).map(Literal::Str);
    }
    if let Some(bits) = token.strip_prefix("d0x") {
        return u64::from_str_radix(bits, 16)
            .ok()
            .map(|b| Literal::Double(f64::from_bits(b)));
    }
    match token {
        "trueb" => return Some(Literal::Bool(true)),
        "falseb" => return Some(Literal::Bool(false)),
        _ => {}
    }
    if let Some(n) = token.strip_suffix('L') {
        return n.parse().ok().map(Literal::Int64);
    }
    if let Some(n) = token.strip_suffix('i') {
        if let Ok(n) = n.parse() {
            return Some(Literal::Int32(n));
        }
    }
    match token {
        "NaN" => Some(Literal::Double(f64::NAN)),
        "inf" => Some(Literal::Double(f64::INFINITY)),
        "-inf" => Some(Literal::Double(f64::NEG_INFINITY)),
        _ => token.parse().ok().map(Literal::Double),
    }
}

/// Rebuild the instruction of a case from its id, or `None` for a case this
/// test does not run (a call, a probe of the data file, ...).
fn parse_case(id: &str) -> Option<Case> {
    use datawin::bytecode::types::ComparisonKind;
    let (head, rest) = id.split_once(' ').unwrap_or((id, ""));
    // A string read back with `@s` is the only sensible reading of a
    // concatenation; `@d` of a number. The other readings of the same
    // instruction are the same case.
    let read_back = rest.rsplit_once('@').map(|(_, r)| r);
    let parts: Vec<&str> = head.split('.').collect();
    let group = *parts.first()?;
    let (opcode, comparison, t1, t2) = match group {
        "arith" | "str" | "rem" | "remx" | "mod" | "shift" | "shiftc" | "shiftbig"
        | "shiftsweep" | "mixed" | "div"
            if parts.len() == 4 =>
        {
            let opcode = match parts[1] {
                "add" => Opcode::Add,
                "sub" => Opcode::Sub,
                "mul" => Opcode::Mul,
                "div" => Opcode::Div,
                "rem" => Opcode::Rem,
                "mod" => Opcode::Mod,
                "shl" => Opcode::Shl,
                "shr" => Opcode::Shr,
                _ => return None,
            };
            (opcode, None, parts[2], parts[3])
        }
        "mixed" if parts.len() == 3 && parts[1] == "neg" => (Opcode::Neg, None, parts[2], "d"),
        "cmp" | "cmpx" | "mixed" if parts.len() == 5 => {
            let kind = match parts[2] {
                "Less" => ComparisonKind::Less,
                "LessEqual" => ComparisonKind::LessEqual,
                "Equal" => ComparisonKind::Equal,
                "NotEqual" => ComparisonKind::NotEqual,
                "GreaterEqual" => ComparisonKind::GreaterEqual,
                "Greater" => ComparisonKind::Greater,
                _ => return None,
            };
            (Opcode::Cmp, Some(kind), parts[3], parts[4])
        }
        "convs" | "convsx" | "convbx" | "nonascii" | "tostr" | "tostrx" | "tostrt" | "tol"
        | "toi" | "other"
            if parts.len() == 4 =>
        {
            (Opcode::Conv, None, parts[2], parts[3])
        }
        _ => return None,
    };
    let (type1, type2) = (data_type(t1)?, data_type(t2)?);
    let operands: Vec<Literal> = tokens(rest)
        .iter()
        .map(|t| literal(t))
        .collect::<Option<_>>()?;
    if group == "str" {
        // Keep the one reading of the result that is a value of the
        // operation: a Variable if an operand is one, else a String for the
        // concatenation and a Double otherwise.
        let concatenation = opcode == Opcode::Add
            && operands
                .iter()
                .all(|operand| matches!(operand, Literal::Str(_)));
        let variable = type1 == DataType::Variable || type2 == DataType::Variable;
        let wanted = if variable {
            "v"
        } else if concatenation {
            "s"
        } else {
            "d"
        };
        if read_back != Some(wanted) {
            return None;
        }
    }
    let expected = match opcode {
        Opcode::Conv | Opcode::Neg => 1,
        _ => 2,
    };
    (operands.len() == expected).then_some(Case {
        opcode,
        comparison,
        type1,
        type2,
        operands,
    })
}

fn rows(file: &str) -> Vec<Row> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../docs/gamemaker-runner-probes/results")
        .join(file);
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    text.lines()
        .filter_map(|line| {
            let f: Vec<&str> = line.split('\t').collect();
            (f.len() >= 4).then(|| Row {
                runner: f[0].to_string(),
                case: f[1].to_string(),
                output: f[3].to_string(),
            })
        })
        .collect()
}

/// The instructions of a case: the operands pushed in order, the instruction,
/// `ret`. A String operand is index `n` of the returned table.
fn instructions(case: &Case) -> (Vec<Instruction>, Vec<String>) {
    let mut out = Vec::new();
    let mut strings = Vec::new();
    // `type1` is the last operand pushed, except that `Conv` has only one.
    let types = match case.operands.len() {
        1 => vec![case.type1],
        _ => vec![case.type2, case.type1],
    };
    for (lit, ty) in case.operands.iter().zip(types) {
        let push = |ty: DataType, operand: Operand| Instruction {
            offset: 0,
            opcode: Opcode::Push,
            type1: ty,
            type2: DataType::Double,
            operand,
        };
        match lit {
            Literal::Int32(n) => out.push(push(DataType::Int32, Operand::Int32(*n))),
            Literal::Int64(n) => out.push(push(DataType::Int64, Operand::Int64(*n))),
            Literal::Double(n) => out.push(push(DataType::Double, Operand::Double(*n))),
            Literal::Bool(b) => {
                out.push(pushi(i16::from(*b)));
                out.push(conv_inst(DataType::Int32, DataType::Bool));
            }
            Literal::Str(s) => {
                out.push(push(
                    DataType::String,
                    Operand::StringIndex(strings.len() as u32),
                ));
                strings.push(s.clone());
            }
        }
        if ty == DataType::Variable {
            let from = match lit {
                Literal::Int32(_) => DataType::Int32,
                Literal::Int64(_) => DataType::Int64,
                Literal::Double(_) => DataType::Double,
                Literal::Bool(_) => DataType::Bool,
                Literal::Str(_) => DataType::String,
            };
            out.push(conv_inst(from, DataType::Variable));
        }
    }
    out.push(Instruction {
        offset: 0,
        opcode: case.opcode,
        type1: case.type1,
        type2: case.type2,
        operand: match case.comparison {
            Some(kind) => Operand::Comparison(kind),
            None => Operand::None,
        },
    });
    out.push(ret_inst());
    (out, strings)
}

/// The value the runner printed, from its `output` column: the text before
/// ` | `, or, when a Real was read back a second time as `%g`
/// (`value | kind | %g`), that reading, which has the digits the print cut.
fn printed_value(output: &str) -> &str {
    let mut parts = output.split(" | ");
    let first = parts.next().unwrap_or(output);
    parts.nth(1).unwrap_or(first)
}

/// A number as the runners print it, with the C library's spellings of a NaN
/// and an infinity.
fn parse_c_number(text: &str) -> Option<f64> {
    let lower = text.to_ascii_lowercase();
    let (negative, body) = match lower.strip_prefix('-') {
        Some(rest) => (true, rest.to_string()),
        None => (false, lower),
    };
    let body = body.split('(').next().unwrap_or("").to_string();
    match body.as_str() {
        // The Windows bytecode 15 runner prints two decimals of `1.#INF`.
        "1.#inf" | "1.#j" | "inf" => Some(if negative {
            f64::NEG_INFINITY
        } else {
            f64::INFINITY
        }),
        "1.#qnan" | "1.#ind" | "1.#snan" | "nan" => Some(f64::NAN),
        _ => text.parse().ok(),
    }
}

fn is_error(output: &str) -> bool {
    output.starts_with("STOPPED") || output.contains("dialog")
}

/// The error text a readable dialog shows, if any.
fn dialog_text(output: &str) -> Option<String> {
    let after = output.split("dialog:").nth(1)?;
    let text = after
        .split(" / ")
        .map(str::trim)
        .find(|part| part.contains(" :: ") || part.starts_with("unable to convert"))?;
    Some(placeholder(&text.replace("\\\"", "\"")))
}

/// `unable to convert string "x" to float` with the string replaced by the
/// placeholder the refusals use: a refusal cannot know the string.
fn placeholder(text: &str) -> String {
    match (text.find("string \""), text.rfind("\" to ")) {
        (Some(start), Some(end)) if start + 8 <= end => {
            format!("{}<the string>{}", &text[..start + 8], &text[end..])
        }
        _ => text.to_string(),
    }
}

/// The runtime the scripts of these tests run on: the `rt` of [`run_all`].
pub(crate) fn runtime_config() -> reincarnate_core::project::RuntimeConfig {
    serde_json::from_value(serde_json::json!({
        "engine": "GameMaker",
        "scaffold": {},
        "function_bindings": {
            "math_get_epsilon": { "method": ["math_get_epsilon"] },
        },
    }))
    .expect("the runtime config is valid")
}

/// What running a translated case printed.
fn run_all(name: &str, module_source: &str, count: usize) -> Vec<String> {
    let mut script = module_source.replace("export function", "function");
    script
        .push_str("\nconst rt = { math_get_epsilon: () => 0.00001 };\nconst out: string[] = [];\n");
    for i in 0..count {
        script.push_str(&format!(
            "try {{ const r: unknown = c{i}(rt); out.push(typeof r === 'bigint' ? 'L' + r : typeof r === 'boolean' ? 'B' + (r ? 1 : 0) : typeof r === 'string' ? 'S' + r : 'N' + (Object.is(r, -0) ? '-0' : String(r))); }} catch (e) {{ out.push('E' + String(e)); }}\n"
        ));
    }
    script.push_str("console.log(out.join('\\n'));\n");
    let dir =
        std::env::temp_dir().join(format!("gml-runner-results-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("cases.ts");
    std::fs::write(&file, &script).unwrap();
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
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(str::to_string)
        .collect()
}

/// Whether a value the translated code produced is the value the runner
/// printed. The runner prints a whole number with its digits and any other
/// number with two decimals, a Boolean as 1 or 0.
fn same_value(got: &str, printed: &str) -> bool {
    let (tag, value) = got.split_at(1);
    match tag {
        "B" | "S" | "L" => value == printed,
        "N" => match (value.parse::<f64>(), parse_c_number(printed)) {
            (Ok(a), Some(b)) if a.is_nan() || b.is_nan() => a.is_nan() && b.is_nan(),
            (Ok(a), Some(b)) if a == b => true,
            // A number that is not whole is printed with two decimals, and
            // `%g` has six digits.
            (Ok(a), Some(b)) => {
                (printed.contains('.') && (a - b).abs() <= 0.005 + f64::EPSILON)
                    || (a - b).abs() <= 5e-6 * a.abs().max(b.abs())
            }
            _ => false,
        },
        _ => false,
    }
}

/// How the cases of one result file fared.
#[derive(Debug, Default)]
struct Outcome {
    /// Cases translated, run, and equal to the runner's value.
    matched: usize,
    /// Value cases refused.
    refused_values: usize,
    /// The ids of the value cases refused.
    refused_value_ids: Vec<String>,
    /// Error cases refused.
    refused_errors: usize,
    /// Cases translated and run whose value differs from the runner's, or
    /// error cases translated.
    wrong: Vec<String>,
    /// Refusals whose text is not the translator's "is not translated".
    odd_refusals: Vec<String>,
    /// Error cases whose refusal does not quote the dialog text.
    unquoted: Vec<String>,
}

fn check_file(file: &str) -> Outcome {
    let rows = rows(file);
    let runner = rows.first().expect("rows").runner.clone();
    let bytecode: u8 = runner[2..4].parse().expect("runner id bcNN-...");
    // The bytecode 16 runner is Undertale's Linux build; the `bc15-linux`
    // runners are VA-11 Hall-A and 12 is Better Than 6 for Linux; the others
    // are Windows runners.
    let platform = if runner.contains("linux") || runner.starts_with("bc16") {
        super::runner::Platform::Linux
    } else {
        super::runner::Platform::Windows
    };
    let mut outcome = Outcome::default();

    let mut mb = ModuleBuilder::new("runner_results");
    let rt_type_id = mb.intern_type("GameRuntime");
    let rt_ty = Type::Instance(rt_type_id, vec![]);
    crate::register_gml_builtins(&mut mb, rt_type_id).unwrap();
    crate::register_gml_syscall_intrinsics(mb.module_mut(), rt_ty.clone()).unwrap();
    crate::register_gml_operator_builtins(mb.module_mut(), rt_ty).unwrap();
    let registry = mb.runtime_registry().clone();

    // (case id, printed value or the error output, translated function index)
    let mut translated: Vec<(String, String)> = Vec::new();
    for row in &rows {
        let Some(case) = parse_case(&row.case) else {
            continue;
        };
        let (insts, strings) = instructions(&case);
        let bytecode_bytes = encode(&insts).expect("encode");
        let vars: Vec<(String, i32)> = vec![];
        let vari_ref_map: HashMap<CodeRef, usize> = HashMap::new();
        let fn_names: HashMap<u32, String> = HashMap::new();
        let func_ref_map: HashMap<CodeRef, usize> = HashMap::new();
        let obj_names: Vec<String> = vec![];
        let script_names: HashSet<String> = HashSet::new();
        let mut ctx = make_ctx(
            false,
            0,
            &vars,
            &vari_ref_map,
            &func_ref_map,
            &obj_names,
            &fn_names,
            &script_names,
            &registry,
        );
        ctx.bytecode_version = datawin::BytecodeVersion(bytecode);
        ctx.platform = Some(platform);
        ctx.string_table = &strings;
        let error_row = is_error(&row.output);
        let id = format!("{file} `{}`", row.case);
        match translate_code_entry(&bytecode_bytes, &format!("c{}", translated.len()), &ctx) {
            Err(message) => {
                if !message.contains("is not translated") {
                    outcome.odd_refusals.push(format!("{id}: {message}"));
                }
                if error_row {
                    outcome.refused_errors += 1;
                    if let Some(text) = dialog_text(&row.output) {
                        if !message.contains(&text) {
                            outcome.unquoted.push(format!(
                                "{id}: the refusal does not quote `{text}`: {message}"
                            ));
                        }
                    }
                } else {
                    outcome.refused_values += 1;
                    outcome.refused_value_ids.push(id);
                }
            }
            Ok((mut func, _)) => {
                // The function returns the one value the case leaves on the
                // stack; its type is that value's.
                let returned = func
                    .blocks
                    .values()
                    .find_map(|block| match block.terminator {
                        reincarnate_core::ir::inst::Terminator::Return(Some(v)) => Some(v),
                        _ => None,
                    });
                if let Some(v) = returned {
                    func.sig.return_ty = func.value_types[v].clone();
                }
                if error_row {
                    outcome.wrong.push(format!(
                        "{id}: the runner answers `{}` and the case was translated",
                        row.output
                    ));
                    continue;
                }
                mb.add_function(func).unwrap();
                translated.push((id, printed_value(&row.output).to_string()));
            }
        }
    }
    if translated.is_empty() {
        return outcome;
    }
    let mut module = mb.build();
    crate::register_gml_backend_primitives(&mut module).unwrap();
    crate::runtime_bodies::register_operator_bodies(&mut module).unwrap();
    let pipeline = reincarnate_core::transforms::build_pipeline(
        &reincarnate_core::pipeline::PassConfig::default(),
    )
    .unwrap();
    let module = pipeline
        .run(module)
        .unwrap_or_else(|e| panic!("{file}: transforms: {e}"));
    let module = check_module(module).unwrap_or_else(|e| panic!("{file}: {e}"));
    let source = emit_module_to_string(
        module,
        &LoweringConfig::default(),
        Some(&runtime_config()),
        &DebugConfig::none(),
    )
    .unwrap_or_else(|e| panic!("{file}: emit: {e}"));
    let got = run_all(file, &source, translated.len());
    assert_eq!(got.len(), translated.len(), "{file}: one line per case");
    for ((id, printed), got) in translated.iter().zip(got) {
        if same_value(&got, printed) {
            outcome.matched += 1;
        } else {
            outcome.wrong.push(format!(
                "{id}: the runner printed `{printed}`, the translation gives `{got}`"
            ));
        }
    }
    outcome
}

/// `min_matched` and `min_error_refusals` guard against the test silently
/// checking fewer cases (a result file gaining rows only raises the counts).
fn check(file: &str, min_matched: usize, min_error_refusals: usize) -> Outcome {
    let outcome = check_file(file);
    println!(
        "{file}: {} matched, {} value cases refused, {} error cases refused",
        outcome.matched, outcome.refused_values, outcome.refused_errors
    );
    for id in &outcome.refused_value_ids {
        println!("  refused (value): {id}");
    }
    assert!(
        outcome.wrong.is_empty(),
        "wrong:\n{}",
        outcome.wrong.join("\n")
    );
    assert!(
        outcome.odd_refusals.is_empty(),
        "refusals that are not translator refusals:\n{}",
        outcome.odd_refusals.join("\n")
    );
    assert!(
        outcome.unquoted.is_empty(),
        "refusals that do not quote the runner's error:\n{}",
        outcome.unquoted.join("\n")
    );
    assert!(
        outcome.matched >= min_matched,
        "{file}: only {} cases matched, expected at least {min_matched}",
        outcome.matched
    );
    assert!(
        outcome.refused_errors >= min_error_refusals,
        "{file}: only {} error cases refused, expected at least {min_error_refusals}",
        outcome.refused_errors
    );
    outcome
}

#[test]
fn bytecode_15_windows_runner_results() {
    check("bc15-1.0.0.1255.tsv", 12900, 54);
}

#[test]
fn bytecode_15_linux_1757_runner_results() {
    check("bc15-linux-1.0.0.1757.tsv", 11700, 12);
}

#[test]
fn bytecode_15_linux_1763_runner_results() {
    check("bc15-linux-1.0.0.1763.tsv", 11700, 12);
}

#[test]
fn bytecode_16_runner_results() {
    check("bc16-1.0.0.1539.tsv", 13300, 54);
}

#[test]
fn bytecode_17_2023_8_runner_results() {
    check("bc17-2023.8.tsv", 2960, 1429);
}

#[test]
fn bytecode_17_2024_4_runner_results() {
    check("bc17-2024.4.tsv", 3080, 1438);
}

#[test]
fn bytecode_17_2024_11_runner_results() {
    check("bc17-2024.11.tsv", 2960, 3852);
}

#[test]
fn bytecode_17_2024_13_runner_results() {
    check("bc17-2024.13.tsv", 3080, 3852);
}

/// The `nonascii` rows of one result file explained by one rule, on every runner: a conversion
/// reads the ASCII prefix of the string, which ends at the first byte of 128 or more or at a
/// NUL (a byte the probe wrote that may not be UTF-8 is a character of that number in
/// `unescape`, so "a character of 128 or more" is the same thing). Bytecode 15 and 16 and the
/// bytecode 17 runners up to 2024.4 give the answer (a value, or a runtime error) of the prefix
/// as a string of its own, which is in the file too; a Bool is 1 exactly when the C string is
/// `true` on bytecode 15 and 16. The bytecode 17 runners from 2024.11 raise an error for a string
/// that is not entirely a number, so for any string with such a character before its NUL. This
/// is the rule the IR bodies follow (`c_library.rs`); the bytecode 17 conversions are refused,
/// so for them only this fit stands.
fn non_ascii_rule(file: &str, strict: bool, c_bool: bool) {
    let mut by_string = std::collections::HashMap::new();
    let mut checked = 0usize;
    let mut disagreements = Vec::new();
    let all: Vec<(String, char, String, String)> = rows(file)
        .into_iter()
        .filter_map(|row| {
            let rest = row.case.strip_prefix("nonascii.conv.s.")?;
            let (kind, text) = rest.split_once(' ')?;
            let text = unescape(text.strip_prefix('"')?.strip_suffix('"')?)?;
            let kind = kind.chars().next()?;
            Some((row.case.clone(), kind, text, row.output))
        })
        .collect();
    let value = |output: &str| -> String {
        if is_error(output) {
            "error".to_string()
        } else {
            printed_value(output).to_string()
        }
    };
    for (_, kind, text, output) in &all {
        by_string.insert((*kind, text.clone()), value(output));
    }
    let prefix = |text: &str| -> String {
        text.chars()
            .take_while(|&c| c != '\0' && (c as u32) < 128)
            .collect()
    };
    for (id, kind, text, output) in &all {
        let prefix = prefix(text);
        let before_nul = text.split('\0').next().unwrap_or("");
        let expected = if *kind == 'b' && c_bool {
            Some(if before_nul == "true" { "1" } else { "0" }.to_string())
        } else if strict {
            if before_nul.chars().any(|c| (c as u32) >= 128) {
                Some("error".to_string())
            } else if prefix == *text {
                continue;
            } else {
                by_string.get(&(*kind, prefix.clone())).cloned()
            }
        } else {
            by_string.get(&(*kind, prefix.clone())).cloned()
        };
        let Some(expected) = expected else {
            disagreements.push(format!("{file} `{id}`: no row for the prefix {prefix:?}"));
            continue;
        };
        checked += 1;
        if value(output) != expected {
            disagreements.push(format!(
                "{file} `{id}`: the runner gave `{}`, the rule `{expected}`",
                value(output)
            ));
        }
    }
    assert!(
        disagreements.is_empty(),
        "{} of {checked} points:\n{}",
        disagreements.len(),
        disagreements[..disagreements.len().min(20)].join("\n")
    );
    assert!(checked >= 3000, "{file}: only {checked} points");
}

#[test]
fn non_ascii_rule_bytecode_15_and_16() {
    for file in [
        "bc15-1.0.0.1255.tsv",
        "bc15-linux-1.0.0.1757.tsv",
        "bc15-linux-1.0.0.1763.tsv",
        "bc16-1.0.0.1539.tsv",
    ] {
        non_ascii_rule(file, false, true);
    }
}

#[test]
fn non_ascii_rule_bytecode_17() {
    non_ascii_rule("bc17-2023.8.tsv", false, false);
    non_ascii_rule("bc17-2024.4.tsv", false, false);
    non_ascii_rule("bc17-2024.11.tsv", true, false);
    non_ascii_rule("bc17-2024.13.tsv", true, false);
}
