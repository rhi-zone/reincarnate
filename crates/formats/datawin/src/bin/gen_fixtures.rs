//! Fixture generator for datawin unit tests.
//!
//! Generates small synthetic `data.win`-format binary files **and** paired
//! JSON expected-value files into `tests/fixtures/`. Both are committed to
//! the repo and serve dual purposes:
//!
//!   1. **Regression tests** for the Rust parser (`tests/fixture_tests.rs`).
//!   2. **Reference inputs** for the Kaitai Struct specs:
//!      `game_maker_data.ksy` and `gml_bytecode.ksy`.
//!
//! Every file is built from nothing out of typed values: the chunk structs of
//! `datawin::chunks` are put into a [`Form`], and [`Form::to_bytes`] lays the file
//! out, so no offset, count or size is computed here. Instruction bytes come
//! from `bytecode::encode`. After a file is built it is parsed back with
//! [`Form::parse`], which must find the format version the file was built under and
//! serialize to the same bytes.
//!
//! The JSON files are the cross-language contract:
//!   - Fields without `_` prefix: validated by both the Kaitai Python
//!     validator (`tests/kaitai_validate.py`) and the Rust fixture tests.
//!   - Fields with `_` prefix: Rust-only (resolved strings, decoded operand
//!     values that require full-file context or imperative logic).
//!
//! # Usage
//!
//! ```sh
//! cargo run -p datawin --bin gen_fixtures
//! ```
//!
//! # Kaitai validation workflow
//!
//! ```sh
//! cd crates/formats/datawin
//! ksc -t python game_maker_data.ksy gml_bytecode.ksy
//! pip install kaitaistruct
//! python3 tests/kaitai_validate.py
//! ```
//!
//! Or open a `.bin` file in the interactive Kaitai Web IDE at
//! <https://ide.kaitai.io/> together with the matching `.ksy`.

use datawin::bytecode::decode::{Instruction, Operand};
use datawin::bytecode::opcode::Opcode;
use datawin::bytecode::types::{ComparisonKind, DataType, VariableRef};
use datawin::bytecode::{decode, encode};
use datawin::chunks::audo::{AudioEntry, Audo};
use datawin::chunks::bgnd::{Bgnd, BgndEntry};
use datawin::chunks::code::{Code, CodeBody, CodeEntry, CodeHeader, CodeRef};
use datawin::chunks::extn::{
    ExtArgType, ExtEntry, ExtFunction, ExtInclude, ExtKind, ExtOption, ExtOptionKind, Extn,
};
use datawin::chunks::feat::Feat;
use datawin::chunks::font::{Font, FontEntry, FontSize, Glyph};
use datawin::chunks::func::{
    CodeLocals, Func, FuncBody, FunctionEntry, FunctionReference, LocalVar,
};
use datawin::chunks::gen8::{FunctionClassification, Gen8, Gms2Info, InfoFlags};
use datawin::chunks::glob::{Glob, GlobalInit};
use datawin::chunks::lang::{Lang, Language};
use datawin::chunks::objt::{ObjectEntry, Objt, PhysicsShape};
use datawin::chunks::optn::{OptionConstant, OptionsFlags, Optn, OptnFormat};
use datawin::chunks::room::{Room, RoomEntry};
use datawin::chunks::scpt::{Scpt, ScriptEntry};
use datawin::chunks::seqn::{AnimSpeedType, PlaybackType, Seqn, Sequence};
use datawin::chunks::shdr::{ShaderType, Shdr, ShdrEntry};
use datawin::chunks::sond::{Sond, SoundEntry, SoundGroup, FLAG_REGULAR};
use datawin::chunks::sprt::{SepMaskType, SpriteBody, SpriteEntry, SpriteFrames, Sprt};
use datawin::chunks::strg::Strg;
use datawin::chunks::tpag::{TexturePageItem, Tpag};
use datawin::chunks::txtr::{EmbeddedTexture, TextureData, TextureImage, Txtr};
use datawin::chunks::vari::{Reference, Vari, VariBody, VariCounts, VariableEntry, VariableScope};
use datawin::form::Form;
use datawin::reader::ChunkIndex;
use datawin::version::{Branch, BytecodeVersion, FormatVersion, RuntimeVersion};
use datawin::StringRef;

const FIXTURES_DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures");

type Res<T> = Result<T, Box<dyn std::error::Error>>;

/// Kaitai Struct limitations documented in every JSON file.
const KAITAI_LIMITATIONS: [&str; 5] = [
    "push_body: 'size: 0' placeholder — type1-conditional operand length is not declaratively expressible in Kaitai 0.11",
    "vari_body / func_body in game_maker_data.ksy: stored as raw size-eos blob — version-conditional layout requires cross-chunk GEN8.bytecode_version",
    "string_ref resolution: Kaitai can read the raw u32 offset but cannot follow the STRG pointer without _root._io seek",
    "shared_blob per-entry length: parent length is blob_length; a nested child's length is the target of the `b` preceding it — requires decoding bytecode, not expressible in Kaitai",
    "pointer_list entries: code/scpt/font/room/sprt/tpag/txtr/sond/audo/shdr/bgnd/objt/extn entries require absolute seek — Kaitai stores only count+offset array, not parsed entry structs",
];

fn main() -> Res<()> {
    std::fs::create_dir_all(FIXTURES_DIR)?;

    write_fixture(v15_minimal()?)?;
    write_fixture(v15_bytecode_variety()?)?;
    write_fixture(v17_break_signals()?)?;
    write_fixture(v14_minimal()?)?;
    write_fixture(v15_vari_func()?)?;
    write_fixture(v15_more_opcodes()?)?;
    write_fixture(v15_scpt()?)?;
    write_fixture(v15_shared_blob()?)?;
    write_fixture(v15_simple_chunks()?)?;
    write_fixture(v17_seqn()?)?;
    write_fixture(v15_sond_audo()?)?;
    write_fixture(v15_sprt_tpag_txtr()?)?;
    write_fixture(v15_optn()?)?;
    write_fixture(v15_font()?)?;
    write_fixture(v15_objt()?)?;
    write_fixture(v15_room()?)?;
    write_fixture(extn(15)?)?;
    write_fixture(extn(17)?)?;

    Ok(())
}

// ── JSON ─────────────────────────────────────────────────────────────────────

/// A JSON value. Objects keep their field order.
enum Json {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
    Arr(Vec<Json>),
    Obj(Vec<(String, Json)>),
}

fn n(v: impl Into<i64>) -> Json {
    Json::Int(v.into())
}
fn f(v: f64) -> Json {
    Json::Float(v)
}
fn b(v: bool) -> Json {
    Json::Bool(v)
}
fn s(v: &str) -> Json {
    Json::Str(v.to_owned())
}
fn arr(items: impl IntoIterator<Item = Json>) -> Json {
    Json::Arr(items.into_iter().collect())
}
fn obj<const N: usize>(fields: [(&str, Json); N]) -> Json {
    Json::Obj(fields.into_iter().map(|(k, v)| (k.to_owned(), v)).collect())
}

impl Json {
    fn is_scalar(&self) -> bool {
        !matches!(self, Json::Arr(_) | Json::Obj(_))
    }

    /// The value on one line.
    fn inline(&self) -> String {
        match self {
            Json::Null => "null".into(),
            Json::Bool(v) => v.to_string(),
            Json::Int(v) => v.to_string(),
            // `{:?}` keeps a fractional part ("1.0"), so it stays a float in JSON.
            Json::Float(v) => format!("{v:?}"),
            Json::Str(v) => escape(v),
            Json::Arr(items) => format!(
                "[{}]",
                items
                    .iter()
                    .map(Json::inline)
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
            Json::Obj(fields) => format!(
                "{{{}}}",
                fields
                    .iter()
                    .map(|(k, v)| format!("{}: {}", escape(k), v.inline()))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        }
    }

    /// Pretty-printed. Short containers of scalars stay on one line.
    fn render(&self, indent: usize) -> String {
        let flat = match self {
            Json::Arr(items) => items.iter().all(Json::is_scalar),
            Json::Obj(fields) => fields.iter().all(|(_, v)| v.is_scalar()),
            _ => true,
        };
        let one_line = self.inline();
        if flat && one_line.len() + indent <= 96 {
            return one_line;
        }
        let pad = " ".repeat(indent + 2);
        let end = " ".repeat(indent);
        match self {
            Json::Arr(items) => {
                let body: Vec<String> = items
                    .iter()
                    .map(|v| format!("{pad}{}", v.render(indent + 2)))
                    .collect();
                format!("[\n{}\n{end}]", body.join(",\n"))
            }
            Json::Obj(fields) => {
                let body: Vec<String> = fields
                    .iter()
                    .map(|(k, v)| format!("{pad}{}: {}", escape(k), v.render(indent + 2)))
                    .collect();
                format!("{{\n{}\n{end}}}", body.join(",\n"))
            }
            _ => one_line,
        }
    }
}

fn escape(text: &str) -> String {
    let mut out = String::from('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

// ── Fixtures ─────────────────────────────────────────────────────────────────

/// A finished fixture: the file bytes and its JSON.
struct Built {
    name: &'static str,
    bin: Vec<u8>,
    json: String,
}

fn write_fixture(fixture: Built) -> Res<()> {
    let name = fixture.name;
    std::fs::write(format!("{FIXTURES_DIR}/{name}.bin"), &fixture.bin)?;
    std::fs::write(
        format!("{FIXTURES_DIR}/{name}.json"),
        fixture.json.as_bytes(),
    )?;
    println!(
        "wrote {name}.bin ({} bytes) + {name}.json",
        fixture.bin.len()
    );
    Ok(())
}

/// Serialize `form`, check that parsing the bytes finds the same format version and
/// chunk alignment and serializes to the same bytes, and write the JSON: the common
/// head (derived from the typed GEN8 and STRG of the form) and the `sections`.
fn finish(
    name: &'static str,
    description: &str,
    form: &Form,
    sections: Vec<(&str, Json)>,
) -> Res<Built> {
    let bin = form.to_bytes()?;
    let parsed = Form::parse(&bin)?;
    if parsed.version != form.version || parsed.chunk_alignment != form.chunk_alignment {
        return Err(format!(
            "{name}: built under {:?} (alignment {}), parsed as {:?} (alignment {})",
            form.version, form.chunk_alignment, parsed.version, parsed.chunk_alignment
        )
        .into());
    }
    if parsed.to_bytes()? != bin {
        return Err(format!("{name}: parsing and serializing does not reproduce the file").into());
    }

    let gen8 = form.get::<Gen8>().ok_or("fixture without GEN8")?;
    let strg = form.get::<Strg>().ok_or("fixture without STRG")?;
    let string = |r: StringRef| strg.get(r).map(s);
    let index = ChunkIndex::parse(&bin)?;
    let v = form.version;

    let mut fields: Vec<(&str, Json)> = vec![
        ("_kaitai_limitations", arr(KAITAI_LIMITATIONS.map(s))),
        ("fixture", s(name)),
        ("description", s(description)),
        (
            "_format_version",
            obj([
                ("bytecode", n(v.bytecode.0)),
                (
                    "runtime",
                    s(&format!(
                        "{}.{}.{}.{}",
                        v.runtime.major, v.runtime.minor, v.runtime.release, v.runtime.build
                    )),
                ),
                ("branch", s(&format!("{:?}", v.branch))),
                ("chunk_alignment", n(form.chunk_alignment as i64)),
            ]),
        ),
        ("file_size", n(bin.len() as i64)),
        (
            "chunks",
            arr(index
                .chunks()
                .iter()
                .map(|c| obj([("magic", s(c.magic_str())), ("data_size", n(c.size as i64))]))),
        ),
        (
            "gen8",
            obj([
                ("bytecode_version", n(gen8.bytecode_version.0)),
                ("is_debug_disabled", b(gen8.is_debug_disabled)),
                ("game_id", n(gen8.game_id)),
                ("major", n(gen8.major)),
                ("minor", n(gen8.minor)),
                ("room_count", n(gen8.room_order.len() as i64)),
                ("_filename", string(gen8.filename)?),
                ("_config", string(gen8.config)?),
                ("_name", string(gen8.name)?),
                ("_display_name", string(gen8.display_name)?),
            ]),
        ),
        (
            "strg",
            obj([
                ("count", n(strg.len() as i64)),
                ("_strings", arr(strg.strings.iter().map(|x| s(x)))),
            ]),
        ),
    ];
    fields.extend(sections);
    let body: Vec<String> = fields
        .iter()
        .map(|(k, v)| format!("  {}: {}", escape(k), v.render(2)))
        .collect();
    Ok(Built {
        name,
        bin,
        json: format!("{{\n{}\n}}", body.join(",\n")),
    })
}

// ── Typed building blocks ────────────────────────────────────────────────────

/// A GameMaker Studio 1 version.
fn gms1(bytecode: u8, build: u32) -> FormatVersion {
    FormatVersion::new(
        BytecodeVersion(bytecode),
        RuntimeVersion::new(1, 0, 0, build),
        Branch::Pre2022,
    )
}

/// A GameMaker 2 version (bytecode 17), as detection reports it.
fn gms2(major: u32, minor: u32, release: u32, build: u32, branch: Branch) -> FormatVersion {
    FormatVersion::new(
        BytecodeVersion(17),
        RuntimeVersion::new(major, minor, release, build),
        branch,
    )
}

/// The string table of a fixture: `strings[i]` is the reference of `list[i]`.
struct Strings {
    strg: Strg,
    refs: Vec<StringRef>,
}

impl Strings {
    fn new(list: &[&str]) -> Self {
        let mut strg = Strg::new();
        let refs = list.iter().map(|text| strg.push(*text)).collect();
        Self { strg, refs }
    }
}

impl std::ops::Index<usize> for Strings {
    type Output = StringRef;
    fn index(&self, i: usize) -> &StringRef {
        &self.refs[i]
    }
}

/// GEN8 of a fixture under `version`: window 1024x768, game id 1, everything else
/// zero. A GameMaker 2 file stores 2.0.0.0 and carries the GameMaker 2 tail.
fn gen8(version: FormatVersion, names: [StringRef; 4]) -> Gen8 {
    let [filename, config, name, display_name] = names;
    let gms2 = version.is_gms2().then_some(Gms2Info {
        info_timestamp_offset: true,
        fps: 30.0,
        allow_statistics: false,
        game_guid: [0; 16],
    });
    Gen8 {
        is_debug_disabled: false,
        bytecode_version: version.bytecode,
        padding: 0,
        filename,
        config,
        last_obj: 0,
        last_tile: 0,
        game_id: 1,
        guid: [0; 16],
        name,
        major: if gms2.is_some() { 2 } else { 1 },
        minor: 0,
        release: 0,
        build: if gms2.is_some() {
            0
        } else {
            version.runtime.build
        },
        default_window_width: 1024,
        default_window_height: 768,
        info: InfoFlags::empty(),
        license_crc32: 0,
        license_md5: [0; 16],
        timestamp: 0,
        display_name,
        active_targets: 0,
        function_classifications: FunctionClassification::empty(),
        steam_app_id: 0,
        debugger_port: (version.bytecode.0 >= 14).then_some(0),
        room_order: Vec::new(),
        gms2,
    }
}

/// A form for `version` that starts with GEN8 and STRG.
fn form_with_head(version: FormatVersion, st: Strings, names: [usize; 4]) -> Form {
    let mut form = Form::new(version);
    form.push(gen8(version, names.map(|i| st[i])));
    form.push(st.strg);
    form
}

// ── Bytecode ─────────────────────────────────────────────────────────────────

fn instr(
    offset: usize,
    opcode: Opcode,
    type1: DataType,
    type2: DataType,
    operand: Operand,
) -> Instruction {
    Instruction {
        offset,
        opcode,
        type1,
        type2,
        operand,
    }
}

/// An instruction whose second type is `Double`, which only matters to `Conv`.
fn ins(offset: usize, opcode: Opcode, type1: DataType, operand: Operand) -> Instruction {
    instr(offset, opcode, type1, DataType::Double, operand)
}

fn encode_instructions(instructions: &[Instruction]) -> Res<Vec<u8>> {
    let encoded = encode::encode(instructions)?;
    let decoded = decode::decode(&encoded)?;
    if decoded.len() != instructions.len() {
        return Err("round-trip instruction count mismatch".into());
    }
    for (i, (orig, rt)) in instructions.iter().zip(decoded.iter()).enumerate() {
        if orig.opcode != rt.opcode {
            return Err(format!(
                "instruction {i}: opcode mismatch ({:?} vs {:?})",
                orig.opcode, rt.opcode
            )
            .into());
        }
    }
    Ok(encoded)
}

/// Bytecode 14 bytes for `instructions`. Bytecode 14 differs from the later
/// formats in the opcode byte alone (`UndertaleInstruction.ConvertOldKindToNewKind`,
/// UndertaleCode.cs:119-153), and `bytecode::encode` writes the later numbering, so
/// each instruction is encoded and its opcode byte is replaced by the bytecode 14 one.
/// Only the opcodes whose bytecode 14 number is known to `Opcode::from_v14` can be given.
fn encode_v14(instructions: &[Instruction]) -> Res<Vec<u8>> {
    let mut out = Vec::new();
    for i in instructions {
        let v14: u8 = match i.opcode {
            Opcode::Push => 0xC0,
            Opcode::Call => 0xDA,
            Opcode::Ret => 0x9D,
            other => return Err(format!("no bytecode 14 number given for {other:?}").into()),
        };
        if Opcode::from_v14(v14) != Some(i.opcode) {
            return Err(format!("{v14:#x} is not the bytecode 14 number of {:?}", i.opcode).into());
        }
        let mut bytes = encode::encode(std::slice::from_ref(i))?;
        bytes[3] = v14;
        out.extend(bytes);
    }
    Ok(out)
}

/// A code entry of a bytecode 15+ file with its own bytes.
fn root_entry(name: StringRef, locals_count: u16, args_count: u16, bytes: Vec<u8>) -> CodeEntry {
    CodeEntry {
        name,
        header: Some(CodeHeader {
            locals_count,
            args_count,
            weird_local_flag: false,
            offset: 0,
        }),
        body: CodeBody::Root(bytes),
    }
}

fn code_of(entries: Vec<CodeEntry>) -> Code {
    Code {
        entries: Some(entries),
    }
}

/// A variable operand: the chain word is the distance to the next occurrence, 0 for the last.
fn variable(next_occurrence: u32, instance: i16) -> Operand {
    Operand::Variable {
        var_ref: VariableRef {
            variable_id: next_occurrence,
            ref_type: 0,
        },
        instance,
    }
}

fn ret(offset: usize) -> Instruction {
    ins(offset, Opcode::Ret, DataType::Double, Operand::None)
}

fn code_json(entries: Vec<Json>, extra: Vec<(&str, Json)>) -> Json {
    let mut fields = vec![("count".to_owned(), n(entries.len() as i64))];
    fields.extend(extra.into_iter().map(|(k, v)| (k.to_owned(), v)));
    fields.push(("entries".to_owned(), arr(entries)));
    Json::Obj(fields)
}

// ── Fixture 1: v15_minimal ───────────────────────────────────────────────────

fn v15_minimal() -> Res<Built> {
    let st = Strings::new(&["", "default", "test_game", "gml_Script_test"]);
    let name = st[3];
    let bytecode = encode_instructions(&[
        ins(0, Opcode::PushI, DataType::Int16, Operand::Int16(42)),
        ret(4),
    ])?;
    let mut form = form_with_head(gms1(15, 0), st, [1, 1, 2, 2]);
    form.push(code_of(vec![root_entry(name, 0, 0, bytecode)]));

    finish(
        "v15_minimal",
        "Minimal valid data.win: GEN8 + STRG (4 strings) + CODE (1 function, PushI Int16(42) + Ret)",
        &form,
        vec![(
            "code",
            code_json(
                vec![obj([
                    ("_name", s("gml_Script_test")),
                    ("locals_count", n(0)),
                    ("args_count", n(0)),
                    ("_bc_byte_count", n(8)),
                    (
                        "_instructions",
                        arr([
                            obj([("opcode", s("PushI")), ("type1", s("Int16")), ("_value_i16", n(42))]),
                            obj([("opcode", s("Ret"))]),
                        ]),
                    ),
                ])],
                vec![],
            ),
        )],
    )
}

// ── Fixture 2: v15_bytecode_variety ──────────────────────────────────────────

fn v15_bytecode_variety() -> Res<Built> {
    let st = Strings::new(&["hello", "variety_game", "gml_Script_variety"]);
    let name = st[2];
    let bytecode = encode_instructions(&[
        ins(0, Opcode::Push, DataType::Double, Operand::Double(1.5)),
        ins(12, Opcode::Push, DataType::Int32, Operand::Int32(100)),
        ins(20, Opcode::PushI, DataType::Int16, Operand::Int16(-1)),
        ins(24, Opcode::Push, DataType::String, Operand::StringIndex(0)),
        ins(32, Opcode::Push, DataType::Variable, variable(0, -1)),
        ins(
            40,
            Opcode::Cmp,
            DataType::Double,
            Operand::Comparison(ComparisonKind::Less),
        ),
        ins(44, Opcode::Bf, DataType::Double, Operand::Branch(8)),
        ins(48, Opcode::Dup, DataType::Variable, Operand::Dup(0)),
        ins(
            52,
            Opcode::Call,
            DataType::Int32,
            Operand::Call {
                function_id: 7,
                argc: 0,
            },
        ),
        ret(60),
    ])?;
    let mut form = form_with_head(gms1(15, 0), st, [0, 0, 1, 1]);
    form.push(code_of(vec![root_entry(name, 0, 0, bytecode)]));

    finish(
        "v15_bytecode_variety",
        "Diverse instruction mix: Double, Int32, Int16 (PushI), String, Variable, Cmp, Bf, Dup, Call, Ret",
        &form,
        vec![(
            "code",
            code_json(
                vec![obj([
                    ("_name", s("gml_Script_variety")),
                    ("locals_count", n(0)),
                    ("args_count", n(0)),
                    ("_bc_byte_count", n(64)),
                    (
                        "_instructions",
                        arr([
                            obj([("opcode", s("Push")), ("type1", s("Double")), ("_value_f64", f(1.5))]),
                            obj([("opcode", s("Push")), ("type1", s("Int32")), ("_value_i32", n(100))]),
                            obj([("opcode", s("PushI")), ("type1", s("Int16")), ("_value_i16", n(-1))]),
                            obj([("opcode", s("Push")), ("type1", s("String")), ("_value_string_idx", n(0))]),
                            obj([
                                ("opcode", s("Push")),
                                ("type1", s("Variable")),
                                ("_instance", n(-1)),
                                ("_variable_id", n(0)),
                            ]),
                            obj([("opcode", s("Cmp")), ("type1", s("Double")), ("_cmp", s("Less"))]),
                            obj([("opcode", s("Bf")), ("_branch_bytes", n(8))]),
                            obj([("opcode", s("Dup")), ("type1", s("Variable")), ("_dup_val", n(0))]),
                            obj([("opcode", s("Call")), ("_function_id", n(7)), ("_argc", n(0))]),
                            obj([("opcode", s("Ret"))]),
                        ]),
                    ),
                ])],
                vec![],
            ),
        )],
    )
}

// ── Fixture 3: v17_break_signals ─────────────────────────────────────────────

/// A `break` with an Int32 argument is how UndertaleModTool recognises GameMaker
/// 2023.8 (`UndertaleInstruction.UnserializeChildObjectCount`, UndertaleCode.cs:904-909),
/// so a file with the instructions below is a GameMaker 2023.8 file: bytecode 17, a
/// GameMaker 2 GEN8, and the 2022 LTS branch that detection assigns below 2024.
fn v17_break_signals() -> Res<Built> {
    let st = Strings::new(&["", "break_signals_game", "gml_Script_signals"]);
    let name = st[2];
    let bytecode = encode_instructions(&[
        ins(
            0,
            Opcode::Break,
            DataType::Double,
            Operand::Break {
                signal: 0xFFF6,
                extra: None,
            },
        ),
        ins(
            4,
            Opcode::Break,
            DataType::Double,
            Operand::Break {
                signal: 0xFFFA,
                extra: None,
            },
        ),
        ins(
            8,
            Opcode::Break,
            DataType::Int32,
            Operand::Break {
                signal: 0xFFF5,
                extra: Some(5),
            },
        ),
        ret(16),
    ])?;
    let mut form = form_with_head(gms2(2023, 8, 0, 0, Branch::Lts2022), st, [0, 0, 1, 1]);
    form.push(code_of(vec![root_entry(name, 0, 0, bytecode)]));

    finish(
        "v17_break_signals",
        "GameMaker 2023.8 Break signals: chknullish (0xFFF6), isstaticok (0xFFFA), pushref (0xFFF5, type1=Int32, extra=5)",
        &form,
        vec![(
            "code",
            code_json(
                vec![obj([
                    ("_name", s("gml_Script_signals")),
                    ("locals_count", n(0)),
                    ("args_count", n(0)),
                    ("_bc_byte_count", n(20)),
                    (
                        "_instructions",
                        arr([
                            obj([
                                ("opcode", s("Break")),
                                ("type1", s("Double")),
                                ("_signal", s("0xFFF6")),
                                ("_extra", Json::Null),
                            ]),
                            obj([
                                ("opcode", s("Break")),
                                ("type1", s("Double")),
                                ("_signal", s("0xFFFA")),
                                ("_extra", Json::Null),
                            ]),
                            obj([
                                ("opcode", s("Break")),
                                ("type1", s("Int32")),
                                ("_signal", s("0xFFF5")),
                                ("_extra", n(5)),
                            ]),
                            obj([("opcode", s("Ret"))]),
                        ]),
                    ),
                ])],
                vec![],
            ),
        )],
    )
}

// ── Fixture 4: v14_minimal ───────────────────────────────────────────────────

/// Bytecode 14: CODE entries are `name, length, bytes` one after the other, VARI has no
/// header and 12-byte entries, FUNC is a flat list. The instructions are the bytecode 14
/// numbering (see [`encode_v14`]), and the reference chains of VARI and FUNC point into them:
///
/// ```text
///  0 call.i  gml_Script_init     function init, 1 occurrence
///  8 push.v  x                   variable x, 2 occurrences: this one and the next
/// 16 push.v  x                   (last occurrence: chain word 0)
/// 24 push.v  y                   variable y, 1 occurrence
/// 32 ret
/// ```
fn v14_minimal() -> Res<Built> {
    let st = Strings::new(&["", "v14_game", "gml_Script_init", "x", "y"]);
    let (init, x, y) = (st[2], st[3], st[4]);
    let bytecode = encode_v14(&[
        ins(
            0,
            Opcode::Call,
            DataType::Int32,
            Operand::Call {
                function_id: 0,
                argc: 0,
            },
        ),
        ins(8, Opcode::Push, DataType::Variable, variable(8, -1)),
        ins(16, Opcode::Push, DataType::Variable, variable(0, -1)),
        ins(24, Opcode::Push, DataType::Variable, variable(0, -1)),
        ret(32),
    ])?;
    let bc_len = bytecode.len();
    let reference = |occurrences, offset| Reference {
        occurrences,
        head: CodeRef { entry: 0, offset },
    };
    let mut form = form_with_head(gms1(14, 0), st, [0, 0, 1, 1]);
    form.push(Code {
        entries: Some(vec![CodeEntry {
            name: init,
            header: None,
            body: CodeBody::Root(bytecode),
        }]),
    });
    form.push(Vari {
        body: Some(VariBody {
            counts: None,
            variables: vec![
                VariableEntry {
                    name: x,
                    scope: None,
                    references: Some(reference(2, 8)),
                },
                VariableEntry {
                    name: y,
                    scope: None,
                    references: Some(reference(1, 24)),
                },
            ],
        }),
    });
    form.push(Func {
        body: Some(FuncBody {
            functions: vec![FunctionEntry {
                name: init,
                references: Some(FunctionReference {
                    occurrences: 1,
                    head: CodeRef {
                        entry: 0,
                        offset: 0,
                    },
                }),
            }],
            code_locals: Vec::new(),
        }),
    });

    finish(
        "v14_minimal",
        "BC=14: v14 CODE (simple 8-byte header), VARI (no header, 12-byte entries), FUNC (flat list, no count)",
        &form,
        vec![
            (
                "code",
                code_json(
                    vec![obj([
                        ("_name", s("gml_Script_init")),
                        ("_bc_byte_count", n(bc_len as i64)),
                    ])],
                    vec![(
                        "_format",
                        s("v14: bytecode_offset = ptr + 8 (no extended header)"),
                    )],
                ),
            ),
            (
                "vari",
                obj([
                    ("_format", s("v14: no header, 12-byte entries")),
                    ("count", n(2)),
                    (
                        "entries",
                        arr([
                            obj([
                                ("_name", s("x")),
                                ("occurrences", n(2)),
                                ("_head_code_entry", n(0)),
                                ("_head_offset", n(8)),
                            ]),
                            obj([
                                ("_name", s("y")),
                                ("occurrences", n(1)),
                                ("_head_code_entry", n(0)),
                                ("_head_offset", n(24)),
                            ]),
                        ]),
                    ),
                ]),
            ),
            (
                "func",
                obj([
                    ("_format", s("v14: flat list (no count prefix), 12-byte entries")),
                    ("count", n(1)),
                    (
                        "functions",
                        arr([obj([
                            ("_name", s("gml_Script_init")),
                            ("occurrences", n(1)),
                            ("_head_code_entry", n(0)),
                            ("_head_offset", n(0)),
                        ])]),
                    ),
                ]),
            ),
        ],
    )
}

// ── Fixture 5: v15_vari_func ─────────────────────────────────────────────────

/// BC >= 15 VARI (3-field header + 20-byte entries) and FUNC (count-prefixed functions
/// + the code locals list). The reference chains point into the one code entry:
///
/// ```text
///  0 call.i  my_func        function my_func, 1 occurrence
///  8 popz.v
/// 12 push.v  x              variable x, 1 occurrence
/// 20 ret
/// ```
fn v15_vari_func() -> Res<Built> {
    let st = Strings::new(&["", "vf_game", "gml_Script_vf", "x", "my_func", "i"]);
    let (script, x, my_func, i) = (st[2], st[3], st[4], st[5]);
    let bytecode = encode_instructions(&[
        ins(
            0,
            Opcode::Call,
            DataType::Int32,
            Operand::Call {
                function_id: 0,
                argc: 0,
            },
        ),
        ins(8, Opcode::Popz, DataType::Variable, Operand::None),
        ins(12, Opcode::Push, DataType::Variable, variable(0, -1)),
        ret(20),
    ])?;
    let bc_len = bytecode.len();
    let mut form = form_with_head(gms1(15, 0), st, [0, 0, 1, 1]);
    form.push(code_of(vec![root_entry(script, 1, 0, bytecode)]));
    form.push(Vari {
        body: Some(VariBody {
            counts: Some(VariCounts {
                instance_var_count: 1,
                instance_var_count_max: 1,
                max_local_var_count: 1,
            }),
            variables: vec![VariableEntry {
                name: x,
                scope: Some(VariableScope {
                    instance_type: -1,
                    var_id: 0,
                }),
                references: Some(Reference {
                    occurrences: 1,
                    head: CodeRef {
                        entry: 0,
                        offset: 12,
                    },
                }),
            }],
        }),
    });
    form.push(Func {
        body: Some(FuncBody {
            functions: vec![FunctionEntry {
                name: my_func,
                references: Some(FunctionReference {
                    occurrences: 1,
                    head: CodeRef {
                        entry: 0,
                        offset: 0,
                    },
                }),
            }],
            code_locals: vec![CodeLocals {
                name: script,
                locals: vec![LocalVar { index: 0, name: i }],
            }],
        }),
    });

    finish(
        "v15_vari_func",
        "BC=15 VARI (3-field header + 20-byte entries) and FUNC (count + functions + CodeLocals)",
        &form,
        vec![
            (
                "code",
                code_json(
                    vec![obj([
                        ("_name", s("gml_Script_vf")),
                        ("locals_count", n(1)),
                        ("args_count", n(0)),
                        ("_bc_byte_count", n(bc_len as i64)),
                    ])],
                    vec![],
                ),
            ),
            (
                "vari",
                obj([
                    ("_format", s("v15: 12-byte header + 20-byte entries")),
                    ("instance_var_count", n(1)),
                    ("instance_var_count_max", n(1)),
                    ("max_local_var_count", n(1)),
                    ("count", n(1)),
                    (
                        "entries",
                        arr([obj([
                            ("_name", s("x")),
                            ("instance_type", n(-1)),
                            ("var_id", n(0)),
                            ("occurrences", n(1)),
                            ("_head_code_entry", n(0)),
                            ("_head_offset", n(12)),
                        ])]),
                    ),
                ]),
            ),
            (
                "func",
                obj([
                    ("func_count", n(1)),
                    (
                        "functions",
                        arr([obj([
                            ("_name", s("my_func")),
                            ("occurrences", n(1)),
                            ("_head_code_entry", n(0)),
                            ("_head_offset", n(0)),
                        ])]),
                    ),
                    ("code_locals_count", n(1)),
                    (
                        "code_locals",
                        arr([obj([
                            ("_entry_name", s("gml_Script_vf")),
                            ("var_count", n(1)),
                            ("locals", arr([obj([("index", n(0)), ("_name", s("i"))])])),
                        ])]),
                    ),
                ]),
            ),
        ],
    )
}

// ── Fixture 6: v15_more_opcodes ──────────────────────────────────────────────

/// Opcode variants not covered by the first fixtures:
///   - Push.Int64                          (a 64-bit push)
///   - PushLoc, PushGlb, PushBltn          (scope-qualified push variants)
///   - Pop.Variable                        (variable write)
///   - Backward Bf branch                  (negative 23-bit signed offset)
///
/// `Push.Float` and `Push.Bool` are not here: `bytecode::decode` reads them with a
/// 4-byte operand, but CODE's instruction scan (the version probes, and the positions
/// the heads of VARI and FUNC are checked against) sizes a push of those types as the
/// instruction word alone, so no file holding one parses. The decoder's reading of
/// them is tested without a file (`tests/fixture_tests.rs`).
fn v15_more_opcodes() -> Res<Built> {
    let st = Strings::new(&["", "more_game", "gml_Script_more"]);
    let name = st[2];

    // Instruction layout (byte offsets from function start):
    //  0: Push.Int64  999                   (12 bytes)
    // 12: PushLoc.Variable  Own[var=0]      ( 8 bytes)
    // 20: PushGlb.Variable  Global[var=0]   ( 8 bytes)
    // 28: PushBltn.Variable Builtin[var=0]  ( 8 bytes)
    // 36: Pop.Variable      Own[var=1]      ( 8 bytes)
    // 44: Bf  -44  (backward branch to offset 0)  ( 4 bytes)
    // 48: Ret                               ( 4 bytes)
    // Total: 52 bytes
    let bytecode = encode_instructions(&[
        ins(0, Opcode::Push, DataType::Int64, Operand::Int64(999)),
        ins(12, Opcode::PushLoc, DataType::Variable, variable(0, -1)),
        ins(20, Opcode::PushGlb, DataType::Variable, variable(0, -5)),
        ins(28, Opcode::PushBltn, DataType::Variable, variable(0, -6)),
        ins(36, Opcode::Pop, DataType::Variable, variable(1, -1)),
        // Backward branch: Bf at offset 44 jumping to offset 0 = byte offset -44.
        // The encoder derives the offset bits from the operand alone, so the type
        // nibbles are arbitrary.
        ins(44, Opcode::Bf, DataType::Double, Operand::Branch(-44)),
        ret(48),
    ])?;
    let mut form = form_with_head(gms1(15, 0), st, [0, 0, 1, 1]);
    form.push(code_of(vec![root_entry(name, 0, 0, bytecode)]));

    finish(
        "v15_more_opcodes",
        "Push.Int64, PushLoc/Glb/Bltn (Variable), Pop.Variable, backward Bf branch",
        &form,
        vec![(
            "code",
            code_json(
                vec![obj([
                    ("_name", s("gml_Script_more")),
                    ("locals_count", n(0)),
                    ("args_count", n(0)),
                    ("_bc_byte_count", n(52)),
                    (
                        "_instructions",
                        arr([
                            obj([("opcode", s("Push")), ("type1", s("Int64")), ("_value_i64", n(999))]),
                            obj([
                                ("opcode", s("PushLoc")),
                                ("type1", s("Variable")),
                                ("_instance", n(-1)),
                                ("_variable_id", n(0)),
                            ]),
                            obj([
                                ("opcode", s("PushGlb")),
                                ("type1", s("Variable")),
                                ("_instance", n(-5)),
                                ("_variable_id", n(0)),
                            ]),
                            obj([
                                ("opcode", s("PushBltn")),
                                ("type1", s("Variable")),
                                ("_instance", n(-6)),
                                ("_variable_id", n(0)),
                            ]),
                            obj([
                                ("opcode", s("Pop")),
                                ("type1", s("Variable")),
                                ("_instance", n(-1)),
                                ("_variable_id", n(1)),
                            ]),
                            obj([
                                ("opcode", s("Bf")),
                                ("_branch_bytes", n(-44)),
                                (
                                    "_note",
                                    s("backward branch; type1=Int16, type2=Raw(7) carry upper offset bits"),
                                ),
                            ]),
                            obj([("opcode", s("Ret"))]),
                        ]),
                    ),
                ])],
                vec![],
            ),
        )],
    )
}

// ── Fixture 7: v15_scpt ──────────────────────────────────────────────────────

/// SCPT: a pointer list; each entry has a script name and a CODE entry id.
fn v15_scpt() -> Res<Built> {
    let st = Strings::new(&["", "scpt_game", "gml_Script_foo", "Script_foo"]);
    let (code_name, script_name) = (st[2], st[3]);
    let bytecode = encode_instructions(&[
        ins(0, Opcode::PushI, DataType::Int16, Operand::Int16(0)),
        ret(4),
    ])?;
    let mut form = form_with_head(gms1(15, 0), st, [0, 0, 1, 1]);
    form.push(code_of(vec![root_entry(code_name, 0, 0, bytecode)]));
    form.push(Scpt {
        scripts: vec![Some(ScriptEntry {
            name: script_name,
            code_id: 0,
            is_constructor: false,
        })],
    });

    finish(
        "v15_scpt",
        "SCPT chunk: pointer list of (name_ref, code_id) pairs",
        &form,
        vec![
            (
                "code",
                code_json(
                    vec![obj([
                        ("_name", s("gml_Script_foo")),
                        ("locals_count", n(0)),
                        ("args_count", n(0)),
                    ])],
                    vec![],
                ),
            ),
            (
                "scpt",
                obj([
                    ("count", n(1)),
                    (
                        "entries",
                        arr([obj([
                            ("_name", s("Script_foo")),
                            ("code_id", n(0)),
                            ("_is_constructor", b(false)),
                        ])]),
                    ),
                ]),
            ),
        ],
    )
}

// ── Fixture 8: v15_shared_blob ───────────────────────────────────────────────

/// Two CODE entries (parent + child) sharing one bytecode blob, the way the
/// GameMaker 2.3+ compiler nests a function in its parent's code.
///
/// The blob (16 bytes):
/// ```text
///  0: B +8      parent skips the nested body
///  4: Exit      nested body (child)
///  8: PushI 1   parent continues
/// 12: Ret
/// ```
/// The parent spans the whole blob; the child starts at offset 4 and its length is
/// that of the `b` that skips it.
fn v15_shared_blob() -> Res<Built> {
    let st = Strings::new(&["", "shared_game", "gml_Script_parent", "gml_Script_child"]);
    let (parent, child) = (st[2], st[3]);
    let blob = encode_instructions(&[
        ins(0, Opcode::B, DataType::Double, Operand::Branch(8)),
        ins(4, Opcode::Exit, DataType::Double, Operand::None),
        ins(8, Opcode::PushI, DataType::Int16, Operand::Int16(1)),
        ret(12),
    ])?;
    let parent_len = blob.len();
    let child_offset = 4u32;
    let child_len = 4;
    let mut child_entry = root_entry(child, 0, 0, Vec::new());
    child_entry.body = CodeBody::Child;
    child_entry.header = Some(CodeHeader {
        locals_count: 0,
        args_count: 0,
        weird_local_flag: false,
        offset: child_offset,
    });
    let mut form = form_with_head(gms1(15, 0), st, [0, 0, 1, 1]);
    form.push(code_of(vec![root_entry(parent, 0, 0, blob), child_entry]));

    finish(
        "v15_shared_blob",
        "GMS2.3+ shared blob: child body nested inside the parent's blob; parent spans the whole blob, child length from the skipping branch",
        &form,
        vec![(
            "code",
            code_json(
                vec![
                    obj([
                        ("_name", s("gml_Script_parent")),
                        ("locals_count", n(0)),
                        ("args_count", n(0)),
                        ("_offset_in_blob", n(0)),
                        ("_actual_bc_bytes", n(parent_len as i64)),
                        (
                            "_instructions",
                            arr([
                                obj([("opcode", s("B")), ("_branch_bytes", n(8))]),
                                obj([("opcode", s("Exit"))]),
                                obj([("opcode", s("PushI")), ("type1", s("Int16")), ("_value_i16", n(1))]),
                                obj([("opcode", s("Ret"))]),
                            ]),
                        ),
                    ]),
                    obj([
                        ("_name", s("gml_Script_child")),
                        ("locals_count", n(0)),
                        ("args_count", n(0)),
                        ("_offset_in_blob", n(child_offset)),
                        ("_actual_bc_bytes", n(child_len)),
                        ("_instructions", arr([obj([("opcode", s("Exit"))])])),
                    ]),
                ],
                vec![(
                    "_note",
                    s(&format!(
                        "Both entries have blob_length={parent_len} (whole blob). The parent spans the whole blob; the child is nested at offset {child_offset} and its length is read from the preceding B instruction."
                    )),
                )],
            ),
        )],
    )
}

// ── Fixture 9: v15_simple_chunks ─────────────────────────────────────────────

/// Four more chunks: GLOB, LANG, SHDR, BGND.
///
/// - GLOB: a count and the CODE ids of the global scripts, inline.
/// - LANG: `Unknown1`, the language count, the entry count, the entry identifiers, then
///   per language its name, region and one string per entry identifier.
/// - SHDR: pointer list; an entry is the name, the shader type, six sources, the HLSL11
///   data pointers, the vertex attributes, the entry version and the data slots.
/// - BGND: pointer list; an entry is the name, three booleans, the TPAG item pointer.
fn v15_simple_chunks() -> Res<Built> {
    let st = Strings::new(&[
        "",
        "bg_name",
        "shader_name",
        "English",
        "en",
        "greeting",
        "farewell",
        "Hello",
        "Goodbye",
        "glsl_es_vs",
        "glsl_es_fs",
        "glsl_vs",
        "glsl_fs",
        "hlsl9_vs",
        "hlsl9_fs",
        "in_Position",
        "in_Colour",
        "Japanese",
        "ja",
        "Konnichiwa",
        "Sayonara",
    ]);
    let language = |name, region, entries: [usize; 2]| Language {
        name: st[name],
        region: st[region],
        entries: entries.map(|i| st[i]).to_vec(),
    };
    let lang = Lang {
        unknown1: 1,
        entry_ids: vec![st[5], st[6]],
        languages: vec![language(3, 4, [7, 8]), language(17, 18, [19, 20])],
    };
    let shdr = Shdr {
        shaders: vec![Some(ShdrEntry {
            name: st[2],
            shader_type: ShaderType::GlslEs,
            glsl_es_vertex: st[9],
            glsl_es_fragment: st[10],
            glsl_vertex: st[11],
            glsl_fragment: st[12],
            hlsl9_vertex: st[13],
            hlsl9_fragment: st[14],
            vertex_attributes: vec![st[15], st[16]],
            version: 2,
            hlsl11_vertex: None,
            hlsl11_pixel: None,
            pssl_vertex: None,
            pssl_pixel: None,
            cg_psvita_vertex: None,
            cg_psvita_pixel: None,
            cg_ps3_vertex: None,
            cg_ps3_pixel: None,
        })],
    };
    let bgnd = Bgnd {
        backgrounds: vec![Some(BgndEntry {
            name: st[1],
            transparent: false,
            smooth: false,
            preload: false,
            texture: None,
            tileset: None,
        })],
        aligned: true,
    };
    let mut form = form_with_head(gms1(15, 0), st, [0, 0, 0, 0]);
    form.push(Glob {
        inits: vec![GlobalInit { code_id: 0 }],
    });
    form.push(lang);
    form.push(shdr);
    form.push(bgnd);

    finish(
        "v15_simple_chunks",
        "GLOB (flat script ID list), LANG (languages with their entry strings), SHDR/BGND (pointer lists of full entries)",
        &form,
        vec![
            ("glob", obj([("count", n(1)), ("script_ids", arr([n(0)]))])),
            (
                "_kaitai_divergences",
                arr([s("game_maker_data.ksy lang_body does not describe this LANG layout: it reads word 0 as `entry_count` (the file's Unknown1, here 1; the entry count is word 2, here 2), word 1 as the number of (name, region) pairs, and has no entry identifier list or per-language entry strings. The validator's `lang.entry_count` check therefore fails on this fixture.")]),
            ),
            (
                "lang",
                obj([
                    ("entry_count", n(2)),
                    ("count", n(2)),
                    ("_unknown1", n(1)),
                    ("_entry_ids", arr([s("greeting"), s("farewell")])),
                    (
                        "_languages",
                        arr([
                            obj([
                                ("_name", s("English")),
                                ("_region", s("en")),
                                ("_entries", arr([s("Hello"), s("Goodbye")])),
                            ]),
                            obj([
                                ("_name", s("Japanese")),
                                ("_region", s("ja")),
                                ("_entries", arr([s("Konnichiwa"), s("Sayonara")])),
                            ]),
                        ]),
                    ),
                ]),
            ),
            (
                "shdr",
                obj([
                    ("count", n(1)),
                    (
                        "_entries",
                        arr([obj([
                            ("_name", s("shader_name")),
                            ("_kind", n(0x8000_0001_i64)),
                            ("_glsl_es_vertex", s("glsl_es_vs")),
                            ("_glsl_es_fragment", s("glsl_es_fs")),
                            ("_glsl_vertex", s("glsl_vs")),
                            ("_glsl_fragment", s("glsl_fs")),
                            ("_hlsl9_vertex", s("hlsl9_vs")),
                            ("_hlsl9_fragment", s("hlsl9_fs")),
                            ("_vertex_attributes", arr([s("in_Position"), s("in_Colour")])),
                            ("_version", n(2)),
                        ])]),
                    ),
                ]),
            ),
            (
                "bgnd",
                obj([
                    ("count", n(1)),
                    (
                        "_entries",
                        arr([obj([
                            ("_name", s("bg_name")),
                            ("_transparent", b(false)),
                            ("_smooth", b(false)),
                            ("_preload", b(false)),
                            ("_texture", Json::Null),
                        ])]),
                    ),
                ]),
            ),
        ],
    )
}

// ── Fixture 10: v17_seqn ─────────────────────────────────────────────────────

/// SEQN (GameMaker 2.3+): zero padding to 4 bytes, the version word 1, then a pointer
/// list of sequences, each a full `UndertaleSequence`. A SEQN chunk makes the file a
/// GameMaker 2.3 one (`UndertaleGeneralInfo.TestForCommonGMSVersions`).
fn v17_seqn() -> Res<Built> {
    let st = Strings::new(&["", "seqn_game", "sequence_name"]);
    let name = st[2];
    let mut form = form_with_head(gms2(2, 3, 0, 0, Branch::Pre2022), st, [0, 0, 1, 1]);
    form.push(Seqn {
        sequences: vec![Some(Sequence {
            name: Some(name),
            playback: PlaybackType::LOOP,
            playback_speed: 30.0,
            playback_speed_type: AnimSpeedType::FRAMES_PER_SECOND,
            length: 60.0,
            origin_x: 0,
            origin_y: 0,
            volume: 1.0,
            size: None,
            broadcast_messages: Vec::new(),
            tracks: Vec::new(),
            function_ids: Vec::new(),
            moments: Vec::new(),
        })],
        empty_chunk: false,
    });

    finish(
        "v17_seqn",
        "GameMaker 2.3 SEQN: version word 1 before the pointer list, one sequence with no tracks, keyframes or moments",
        &form,
        vec![(
            "seqn",
            obj([
                ("version", n(1)),
                ("count", n(1)),
                (
                    "_entries",
                    arr([obj([
                        ("_name", s("sequence_name")),
                        ("_playback", n(1)),
                        ("_playback_speed", f(30.0)),
                        ("_playback_speed_type", n(0)),
                        ("_length", f(60.0)),
                        ("_origin_x", n(0)),
                        ("_origin_y", n(0)),
                        ("_volume", f(1.0)),
                    ])]),
                ),
            ]),
        )],
    )
}

// ── Generated media ──────────────────────────────────────────────────────────

fn crc32(data: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &byte in data {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 != 0 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

fn adler32(data: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for &byte in data {
        a = (a + u32::from(byte)) % 65521;
        b = (b + a) % 65521;
    }
    b << 16 | a
}

fn png_chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend((data.len() as u32).to_be_bytes());
    let mut checked = kind.to_vec();
    checked.extend(data);
    out.extend(&checked);
    out.extend(crc32(&checked).to_be_bytes());
}

/// An 8-bit greyscale PNG whose pixel at (x, y) is `pixel(x, y)`: the zlib stream is
/// stored (uncompressed) deflate blocks, so no compressor is needed.
fn png(width: u32, height: u32, pixel: impl Fn(u32, u32) -> u8) -> Vec<u8> {
    let mut raw = Vec::new();
    for y in 0..height {
        raw.push(0); // filter type: none
        raw.extend((0..width).map(|x| pixel(x, y)));
    }
    let mut zlib = vec![0x78, 0x01];
    let blocks: Vec<&[u8]> = raw.chunks(0xFFFF).collect();
    for (i, block) in blocks.iter().enumerate() {
        zlib.push(u8::from(i + 1 == blocks.len()));
        zlib.extend((block.len() as u16).to_le_bytes());
        zlib.extend((!(block.len() as u16)).to_le_bytes());
        zlib.extend(*block);
    }
    zlib.extend(adler32(&raw).to_be_bytes());

    let mut header = Vec::new();
    header.extend(width.to_be_bytes());
    header.extend(height.to_be_bytes());
    header.extend([8, 0, 0, 0, 0]); // 8 bits, greyscale, deflate, adaptive filter, no interlace
    let mut out = vec![137, 80, 78, 71, 13, 10, 26, 10];
    png_chunk(&mut out, b"IHDR", &header);
    png_chunk(&mut out, b"IDAT", &zlib);
    png_chunk(&mut out, b"IEND", &[]);
    out
}

/// A mono 16-bit PCM WAV file at 8 kHz.
fn wav(samples: &[i16]) -> Vec<u8> {
    let data_len = (samples.len() * 2) as u32;
    let mut out = b"RIFF".to_vec();
    out.extend((36 + data_len).to_le_bytes());
    out.extend(b"WAVEfmt ");
    out.extend(16u32.to_le_bytes()); // fmt chunk size
    out.extend(1u16.to_le_bytes()); // PCM
    out.extend(1u16.to_le_bytes()); // channels
    out.extend(8000u32.to_le_bytes()); // sample rate
    out.extend(16000u32.to_le_bytes()); // byte rate
    out.extend(2u16.to_le_bytes()); // block align
    out.extend(16u16.to_le_bytes()); // bits per sample
    out.extend(b"data");
    out.extend(data_len.to_le_bytes());
    for sample in samples {
        out.extend(sample.to_le_bytes());
    }
    out
}

// ── Fixture 11: v15_sond_audo ────────────────────────────────────────────────

/// SOND (a pointer list of 40-byte entries) and AUDO (a pointer list of length-prefixed
/// audio files). The sound has the `Regular` flag, so its fourth-from-last word is the
/// audio group id; the build is that of Undertale (1539), for which the built-in group is 0
/// (`UndertaleData.GetBuiltinSoundGroupID`), so the sound's audio id indexes this AUDO.
fn v15_sond_audo() -> Res<Built> {
    let st = Strings::new(&["", "explosion", ".wav", "explosion.wav"]);
    let sound = SoundEntry {
        name: Some(st[1]),
        flags: FLAG_REGULAR,
        type_name: Some(st[2]),
        file_name: Some(st[3]),
        effects: 0,
        volume: 1.0,
        pitch: 1.0,
        group: SoundGroup::AudioGroup(0),
        audio_id: 0,
        audio_length: None,
    };
    let audio = wav(&[0, 8000, 16000, 8000, 0, -8000, -16000, -8000]);
    let audio_len = audio.len();
    let mut form = form_with_head(gms1(15, 1539), st, [0, 0, 0, 0]);
    form.push(Sond {
        sounds: vec![Some(sound)],
    });
    form.push(Audo {
        entries: vec![Some(AudioEntry { data: audio })],
    });

    finish(
        "v15_sond_audo",
        "SOND (name, flags, type, file, effects, volume, pitch, audio group id, audio id) + AUDO (one 16-bit PCM WAV file)",
        &form,
        vec![
            (
                "sond",
                obj([
                    ("count", n(1)),
                    (
                        "entries",
                        arr([obj([
                            ("_name", s("explosion")),
                            ("flags", n(i64::from(FLAG_REGULAR))),
                            ("_type_name", s(".wav")),
                            ("_file_name", s("explosion.wav")),
                            ("effects", n(0)),
                            ("volume", f(1.0)),
                            ("pitch", f(1.0)),
                            ("group_id", n(0)),
                            ("audio_id", n(0)),
                        ])]),
                    ),
                ]),
            ),
            (
                "audo",
                obj([
                    ("count", n(1)),
                    ("entries", arr([obj([("length", n(audio_len as i64))])])),
                ]),
            ),
        ],
    )
}

// ── Fixture 12: v15_sprt_tpag_txtr ───────────────────────────────────────────

/// The SPRT -> TPAG -> TXTR reference chain.
///
/// - TXTR: two embedded PNG pages (GameMaker Studio 1 entries: `Scaled` and the blob
///   pointer; the blobs follow the pointer list, each aligned to 128 bytes).
/// - TPAG: one item, on texture page 0.
/// - SPRT: one 16x16 sprite with one frame (TPAG item 0) and one collision mask.
fn v15_sprt_tpag_txtr() -> Res<Built> {
    let st = Strings::new(&["", "spr_player"]);
    let name = st[1];
    let page = |image| EmbeddedTexture {
        scaled: 0,
        generated_mips: None,
        group_slot: None,
        data: TextureData::Embedded(TextureImage::Png(image)),
    };
    let page0 = png(16, 16, |x, y| (x * 16 + y) as u8);
    let page1 = png(8, 8, |x, y| if (x + y) % 2 == 0 { 0 } else { 255 });
    let (page0_len, page1_len) = (page0.len(), page1.len());
    let mut form = form_with_head(gms1(15, 0), st, [0, 0, 0, 0]);
    form.push(Txtr {
        textures: vec![page(page0), page(page1)],
    });
    form.push(Tpag {
        items: vec![Some(TexturePageItem {
            source_x: 0,
            source_y: 0,
            source_width: 16,
            source_height: 16,
            target_x: 0,
            target_y: 0,
            target_width: 16,
            target_height: 16,
            render_width: 16,
            render_height: 16,
            texture_page_id: 0,
        })],
        padded_to_4: false,
    });
    form.push(Sprt {
        sprites: vec![Some(SpriteEntry {
            name,
            width: 16,
            height: 16,
            bbox_left: 0,
            bbox_right: 16,
            bbox_bottom: 16,
            bbox_top: 0,
            transparent: false,
            smooth: false,
            preload: false,
            bbox_mode: 0,
            sep_masks: SepMaskType::AxisAlignedRect,
            origin_x: 8,
            origin_y: 8,
            body: SpriteBody::Plain(SpriteFrames {
                tpag_indices: vec![Some(0)],
                // (16 + 7) / 8 * 16 bytes: fully solid.
                masks: vec![vec![0xFF; 32]],
            }),
        })],
    });

    finish(
        "v15_sprt_tpag_txtr",
        "TXTR (2 embedded PNG pages) + TPAG (1 item, 11 fields) + SPRT (1 sprite, frame = TPAG item 0, 1 collision mask)",
        &form,
        vec![
            (
                "_kaitai_divergences",
                arr([s("game_maker_data.ksy sprite_entry ends after the frame pointers; the file's sprite continues with the collision mask count and the masks, padded to 4 bytes (here one 32-byte mask).")]),
            ),
            (
                "txtr",
                obj([
                    ("count", n(2)),
                    (
                        "_entries",
                        arr([
                            obj([
                                ("scaled", n(0)),
                                ("_image", s("png")),
                                ("_image_bytes", n(page0_len as i64)),
                                ("_width", n(16)),
                                ("_height", n(16)),
                            ]),
                            obj([
                                ("scaled", n(0)),
                                ("_image", s("png")),
                                ("_image_bytes", n(page1_len as i64)),
                                ("_width", n(8)),
                                ("_height", n(8)),
                            ]),
                        ]),
                    ),
                ]),
            ),
            (
                "tpag",
                obj([
                    ("count", n(1)),
                    (
                        "entries",
                        arr([obj([
                            ("source_x", n(0)),
                            ("source_y", n(0)),
                            ("source_width", n(16)),
                            ("source_height", n(16)),
                            ("target_x", n(0)),
                            ("target_y", n(0)),
                            ("target_width", n(16)),
                            ("target_height", n(16)),
                            ("render_width", n(16)),
                            ("render_height", n(16)),
                            ("texture_page_id", n(0)),
                        ])]),
                    ),
                ]),
            ),
            (
                "sprt",
                obj([
                    ("count", n(1)),
                    (
                        "entries",
                        arr([obj([
                            ("_name", s("spr_player")),
                            ("width", n(16)),
                            ("height", n(16)),
                            ("origin_x", n(8)),
                            ("origin_y", n(8)),
                            ("tpag_count", n(1)),
                            ("_tpag_indices", arr([n(0)])),
                            ("_mask_count", n(1)),
                        ])]),
                    ),
                ]),
            ),
        ],
    )
}

// ── Fixture 13: v15_optn ─────────────────────────────────────────────────────

/// OPTN in the current layout: `int.MinValue`, the shader extension version, the flags
/// as a `u64`, eleven numeric and image fields, then the constants. The first word is
/// what the Kaitai spec calls `flags`, and the constant count sits at byte 60.
fn v15_optn() -> Res<Built> {
    let st = Strings::new(&["", "my_const", "42"]);
    let constant = OptionConstant {
        name: st[1],
        value: st[2],
    };
    let info = OptionsFlags::INTERPOLATE_PIXELS | OptionsFlags::USE_NEW_AUDIO;
    let mut form = form_with_head(gms1(15, 0), st, [0, 0, 0, 0]);
    form.push(Optn {
        format: OptnFormat::Modern {
            shader_extension_version: 2,
        },
        info,
        scale: -1,
        window_color: 0,
        color_depth: 0,
        resolution: 0,
        frequency: 0,
        vertex_sync: 0,
        priority: 0,
        back_image: None,
        front_image: None,
        load_image: None,
        load_alpha: 255,
        constants: vec![constant],
    });

    finish(
        "v15_optn",
        "OPTN (current layout): int.MinValue marker, shader extension version, u64 flags, numeric fields, flat constant array. All numeric fields directly accessible in Kaitai.",
        &form,
        vec![(
            "optn",
            obj([
                ("flags", n(0x8000_0000_i64)),
                ("constant_count", n(1)),
                ("_shader_extension_version", n(2)),
                ("_info", n(info.bits() as i64)),
                ("_scale", n(-1)),
                ("_load_alpha", n(255)),
                (
                    "constants",
                    arr([obj([("_name", s("my_const")), ("_value", s("42"))])]),
                ),
            ]),
        )],
    )
}

// ── Fixture 14: v15_font ─────────────────────────────────────────────────────

/// FONT: a pointer list of fonts, each a 40-byte header followed by its glyph pointer
/// list and glyphs (14 bytes and the kerning list each); then 512 bytes of padding.
fn v15_font() -> Res<Built> {
    let st = Strings::new(&["", "fnt_main", "Arial"]);
    let (name, display_name) = (st[1], st[2]);
    let mut form = form_with_head(gms1(15, 0), st, [0, 0, 0, 0]);
    form.push(Font {
        fonts: vec![Some(FontEntry {
            name,
            display_name,
            size: FontSize::Integer(12),
            bold: false,
            italic: false,
            range_start: 32,
            charset: 0,
            antialias: 2,
            range_end: 127,
            texture: None,
            scale_x: 1.0,
            scale_y: 1.0,
            ascender_offset: None,
            ascender: None,
            sdf_spread: None,
            line_height: None,
            glyphs: vec![Glyph {
                character: 65,
                x: 10,
                y: 0,
                width: 8,
                height: 12,
                shift: 9,
                offset: 0,
                unknown_always_zero: None,
                kerning: Vec::new(),
            }],
        })],
        padding: None,
    });

    finish(
        "v15_font",
        "FONT: pointer-list → 40-byte header + nested glyph pointer list + 1 glyph (14 bytes + kerning list), then the 512 padding bytes",
        &form,
        vec![
            (
                "_kaitai_divergences",
                arr([s("game_maker_data.ksy glyph is 14 bytes (its last field is called `advance`); the file's glyph is seven 16-bit fields, the last being Offset, and a u16 kerning pair count with its pairs, 16 bytes here. The 512 bytes of padding after the font list (before 2024.14) are not described.")]),
            ),
            (
            "font",
            obj([
                ("count", n(1)),
                (
                    "entries",
                    arr([obj([
                        ("_name", s("fnt_main")),
                        ("_display_name", s("Arial")),
                        ("size", n(12)),
                        ("bold", b(false)),
                        ("italic", b(false)),
                        ("range_start", n(32)),
                        ("charset", n(0)),
                        ("antialias", n(2)),
                        ("range_end", n(127)),
                        ("tpag_ptr", n(0)),
                        ("scale_x", f(1.0)),
                        ("scale_y", f(1.0)),
                        ("glyph_count", n(1)),
                        (
                            "glyphs",
                            arr([obj([
                                ("character", n(65)),
                                ("x", n(10)),
                                ("y", n(0)),
                                ("width", n(8)),
                                ("height", n(12)),
                                ("shift", n(9)),
                                ("offset", n(0)),
                                ("_kerning_count", n(0)),
                            ])]),
                        ),
                    ])]),
                ),
            ]),
            ),
        ],
    )
}

// ── Fixture 15: v15_objt ─────────────────────────────────────────────────────

/// OBJT: a bytecode 15 object (no `Managed` field), no physics vertices, no events.
fn v15_objt() -> Res<Built> {
    let st = Strings::new(&["", "obj_player"]);
    let name = st[1];
    let mut form = form_with_head(gms1(15, 0), st, [0, 0, 0, 0]);
    form.push(Objt {
        objects: vec![Some(ObjectEntry {
            name,
            sprite_index: 0,
            visible: true,
            managed: None,
            solid: false,
            depth: 0,
            persistent: false,
            parent_index: -1,
            mask_index: -1,
            physics_enabled: false,
            physics_sensor: false,
            physics_shape: PhysicsShape::Box,
            physics_density: 0.5,
            physics_restitution: 0.1,
            physics_group: 0,
            physics_linear_damping: 0.1,
            physics_angular_damping: 0.1,
            physics_vertices: Vec::new(),
            physics_friction: 0.2,
            physics_awake: true,
            physics_kinematic: false,
            events: Vec::new(),
        })],
    });

    finish(
        "v15_objt",
        "OBJT: BC=15 entry (no GMS2 _managed field), 0 physics vertices, 0 events — minimal 84-byte entry",
        &form,
        vec![(
            "objt",
            obj([
                ("count", n(1)),
                (
                    "entries",
                    arr([obj([
                        ("_name", s("obj_player")),
                        ("sprite_index", n(0)),
                        ("visible", b(true)),
                        ("solid", b(false)),
                        ("depth", n(0)),
                        ("persistent", b(false)),
                        ("parent_index", n(-1)),
                        ("mask_index", n(-1)),
                        ("physics_enabled", b(false)),
                        ("physics_sensor", b(false)),
                        ("physics_shape", n(1)),
                        ("physics_group", n(0)),
                        ("physics_awake", b(true)),
                        ("physics_kinematic", b(false)),
                        ("vert_count", n(0)),
                        ("event_type_count", n(0)),
                    ])]),
                ),
            ]),
        )],
    )
}

// ── Fixture 16: v15_room ─────────────────────────────────────────────────────

/// ROOM: a GameMaker Studio 1 room with the four sub-lists (backgrounds, views, instances,
/// tiles) empty, and the physics world.
fn v15_room() -> Res<Built> {
    let st = Strings::new(&["", "rm_main"]);
    let (caption, name) = (st[0], st[1]);
    let mut form = form_with_head(gms1(15, 0), st, [0, 0, 0, 0]);
    form.push(Room {
        rooms: vec![Some(RoomEntry {
            name,
            caption: Some(caption),
            width: 640,
            height: 480,
            speed: 60,
            persistent: false,
            background_color: 0,
            draw_background_color: true,
            creation_code_id: -1,
            flags: 0,
            backgrounds: Vec::new(),
            views: Vec::new(),
            objects: Vec::new(),
            tiles: Vec::new(),
            instance_creation_order_ids: None,
            physics_world: false,
            physics_top: 0,
            physics_left: 0,
            physics_right: 0,
            physics_bottom: 0,
            physics_gravity_x: 0.0,
            physics_gravity_y: 10.0,
            physics_pixels_to_meters: 0.1,
            layers: None,
            sequences: None,
        })],
    });

    finish(
        "v15_room",
        "ROOM: GMS1 entry (10 header fields + 4 sub-list pointers + 8 physics fields), the sub-lists empty",
        &form,
        vec![(
            "room",
            obj([
                ("count", n(1)),
                (
                    "entries",
                    arr([obj([
                        ("_name", s("rm_main")),
                        ("_caption", s("")),
                        ("width", n(640)),
                        ("height", n(480)),
                        ("speed", n(60)),
                        ("persistent", b(false)),
                        ("background_color", n(0)),
                        ("draw_background_color", b(true)),
                        ("creation_code_id", n(-1)),
                        ("flags", n(0)),
                        ("physics_world", b(false)),
                        ("physics_gravity_x", f(0.0)),
                        ("physics_gravity_y", f(10.0)),
                        ("object_count", n(0)),
                    ])]),
                ),
            ]),
        )],
    )
}

// ── Fixtures: v15_extn / v17_extn ────────────────────────────────────────────

/// EXTN with one extension, one include file and one function (one argument).
///
/// Bytecode 15 is a GameMaker Studio 1 file with the oldest entry layout: `folder, name,
/// class_name`, the include list inline, no options and no product id block.
///
/// Bytecode 17 is a GameMaker 2023.4 file, the first with the `version` string in the entry:
/// `folder, name, version, class_name, includes_ptr, options_ptr`, both pointers addressing
/// pointer lists elsewhere in the chunk, two options (`appID`/`debug`-shaped: a string option
/// and a boolean option), and one 16-byte product id block per extension. The version is
/// not stored in GEN8, so it is recovered by EXTN's probes (`CheckFor2023_4` sees the
/// string pointer where 2022.6 has the include list pointer, which needs STRG after EXTN)
/// from the 2022.8 that the FEAT chunk implies; hence the chunk order below.
fn extn(bc: u8) -> Res<Built> {
    let st = Strings::new(&[
        "",
        "extn_game",
        "MyExt",
        "1.0.0",
        "my.dll",
        "my_fn",
        "my_native",
        "appID",
        "MTIzNDU=",
        "debug",
        "MA==",
    ]);
    let function = ExtFunction {
        name: st[5],
        id: 1,
        kind: 11,
        return_type: ExtArgType::Real,
        external_name: st[6],
        args: vec![ExtArgType::String],
    };
    let include = ExtInclude {
        filename: st[4],
        final_fn: st[0],
        init_fn: st[0],
        kind: ExtKind::Dll,
        functions: vec![Some(function)],
    };
    let mut entry = ExtEntry {
        folder_name: st[0],
        name: st[2],
        version: None,
        class_name: st[0],
        includes: vec![Some(include)],
        options: Vec::new(),
    };
    let form = if bc >= 17 {
        entry.version = Some(st[3]);
        entry.options = vec![
            Some(ExtOption {
                name: st[7],
                value: st[8],
                kind: ExtOptionKind::String,
            }),
            Some(ExtOption {
                name: st[9],
                value: st[10],
                kind: ExtOptionKind::Boolean,
            }),
        ];
        let version = gms2(2023, 4, 0, 0, Branch::Lts2022);
        let mut form = Form::new(version);
        form.push(gen8(version, [0, 0, 1, 1].map(|i| st[i])));
        form.push(Extn {
            extensions: vec![Some(entry)],
            product_id_data: vec![[0; 16]],
        });
        form.push(Feat { flags: Vec::new() });
        form.push(st.strg);
        form
    } else {
        let mut form = form_with_head(gms1(bc, 0), st, [0, 0, 1, 1]);
        form.push(Extn {
            extensions: vec![Some(entry)],
            product_id_data: Vec::new(),
        });
        form
    };

    let options = if bc >= 17 {
        arr([
            obj([
                ("_name", s("appID")),
                ("_value", s("MTIzNDU=")),
                ("kind", n(2)),
            ]),
            obj([("_name", s("debug")), ("_value", s("MA==")), ("kind", n(0))]),
        ])
    } else {
        arr([])
    };
    let (name, description) = if bc >= 17 {
        (
            "v17_extn",
            "EXTN (GameMaker 2023.4 entry layout): one extension with a version string, one include, one function with one argument, two options, one product id block",
        )
    } else {
        (
            "v15_extn",
            "EXTN (BC15 entry layout): one extension, one include, one function with one argument",
        )
    };
    finish(
        name,
        description,
        &form,
        vec![(
            "extn",
            obj([
                ("count", n(1)),
                (
                    "_entries",
                    arr([obj([
                        ("_name", s("MyExt")),
                        ("_version", if bc >= 17 { s("1.0.0") } else { Json::Null }),
                        (
                            "_includes",
                            arr([obj([
                                ("_filename", s("my.dll")),
                                ("kind", n(1)),
                                (
                                    "_functions",
                                    arr([obj([
                                        ("_name", s("my_fn")),
                                        ("_external_name", s("my_native")),
                                        ("return_type", n(2)),
                                        ("args", arr([n(1)])),
                                    ])]),
                                ),
                            ])]),
                        ),
                        ("_options", options),
                    ])]),
                ),
            ]),
        )],
    )
}
