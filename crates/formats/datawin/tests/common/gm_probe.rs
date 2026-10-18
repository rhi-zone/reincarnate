//! Probe data files for the real GameMaker VM runner.
//!
//! A probe is a `data.win` built from typed chunks alone (`Form`, `FormWriter`): a game with
//! one room, no objects and no assets, whose room creation code runs the instructions under
//! test and prints what they leave on the stack with `show_debug_message`. It is not a
//! modified game file. The instruction encodings follow what Underanalyzer's compiler emits
//! (`Compiler/Nodes/BinaryChainNode.cs:419-474`, :548-607, commit 4ff50a86): for `a OP b` it
//! pushes `a`, then `b`, then emits `OP` with `type1` the type of `b` (the top of the stack)
//! and `type2` the type of `a`; `Conv` has `type1` the source type and `type2` the
//! destination; the result type of a binary operation is `BinaryResultWith`
//! (`VMDataTypeExtensions.cs`).
//!
//! A test file declares this module with `#[path = "common/gm_probe.rs"] mod gm_probe;`.

use datawin::bytecode::decode::{Instruction, Operand};
use datawin::bytecode::encode;
use datawin::bytecode::opcode::Opcode;
use datawin::bytecode::types::{ComparisonKind, DataType};
use datawin::chunks::agrp::Agrp;
use datawin::chunks::audo::Audo;
use datawin::chunks::bgnd::Bgnd;
use datawin::chunks::code::{Code, CodeBody, CodeEntry, CodeHeader, CodeRef};
use datawin::chunks::dafl::Dafl;
use datawin::chunks::embi::Embi;
use datawin::chunks::extn::Extn;
use datawin::chunks::feat::Feat;
use datawin::chunks::feds::Feds;
use datawin::chunks::font::Font;
use datawin::chunks::func::{CodeLocals, Func, FuncBody, FunctionEntry};
use datawin::chunks::gen8::{FunctionClassification, Gen8, Gms2Info, InfoFlags};
use datawin::chunks::lang::Lang;
use datawin::chunks::objt::Objt;
use datawin::chunks::optn::{OptionsFlags, Optn, OptnFormat};
use datawin::chunks::path::Path;
use datawin::chunks::psem::Psem;
use datawin::chunks::psys::Psys;
use datawin::chunks::room::{Room, RoomEntry};
use datawin::chunks::scpt::Scpt;
use datawin::chunks::seqn::Seqn;
use datawin::chunks::shdr::Shdr;
use datawin::chunks::sond::Sond;
use datawin::chunks::sprt::Sprt;
use datawin::chunks::strg::Strg;
use datawin::chunks::tags::Tags;
use datawin::chunks::tgin::Tgin;
use datawin::chunks::tmln::Tmln;
use datawin::chunks::tpag::Tpag;
use datawin::chunks::txtr::Txtr;
use datawin::chunks::vari::{Vari, VariBody, VariCounts};
use datawin::form::{Form, FormChunk};
use datawin::{Branch, BytecodeVersion, FormatVersion, RuntimeVersion, StringRef};

use DataType as T;

/// One instruction of a probe, before offsets and table indices are known.
#[derive(Clone, Debug)]
pub enum I {
    /// `push.d`
    PushD(f64),
    /// `push.i` (Int32 operand)
    PushI32(i32),
    /// `push.l`
    PushI64(i64),
    /// `push.s`
    PushS(String),
    /// `pushi.e` (Int16, no operand word)
    PushI16(i16),
    /// `push.<f|b>` with its one operand word (Float or Boolean data type)
    PushWord(T, u32),
    /// `conv.<from>.<to>`
    Conv(T, T),
    /// A binary operation: `type1` (the right operand's type), then `type2` (the left's).
    Bin(Opcode, T, T),
    /// `cmp.<type1>.<type2>` with the comparison kind
    Cmp(ComparisonKind, T, T),
    /// `call.i <function> argc`
    Call(&'static str, u16),
    /// `popz.v`
    Popz,
    /// `exit.i`
    Exit,
}

/// A probe case: instructions that leave one value of `result` on the stack.
#[derive(Clone, Debug)]
pub struct Case {
    pub id: String,
    /// What it asks, for the report.
    pub what: String,
    pub code: Vec<I>,
    /// The stack type the value is left in.
    pub result: T,
}

/// A literal operand of a case.
#[derive(Clone, Debug)]
pub enum V {
    D(f64),
    /// An Int32 stack value: `pushi.e` if it fits in 16 bits, else `push.i`.
    I(i32),
    L(i64),
    S(&'static str),
    /// A Boolean stack value: `pushi.e 0|1`, then `conv.i.b`.
    B(bool),
}

impl V {
    fn ty(&self) -> T {
        match self {
            V::D(_) => T::Double,
            V::I(_) => T::Int32,
            V::L(_) => T::Int64,
            V::S(_) => T::String,
            V::B(_) => T::Bool,
        }
    }

    /// The instructions that push it.
    fn push(&self, variable: bool) -> Vec<I> {
        let mut out = match self {
            V::D(d) => vec![I::PushD(*d)],
            V::I(i) => match i16::try_from(*i) {
                Ok(s) => vec![I::PushI16(s)],
                Err(_) => vec![I::PushI32(*i)],
            },
            V::L(l) => vec![I::PushI64(*l)],
            V::S(s) => vec![I::PushS((*s).to_owned())],
            V::B(b) => vec![I::PushI16(i16::from(*b)), I::Conv(T::Int32, T::Bool)],
        };
        if variable {
            out.push(I::Conv(self.ty(), T::Variable));
        }
        out
    }

    fn show(&self) -> String {
        match self {
            V::D(d) => format!("{d:?}"),
            V::I(i) => format!("{i}i"),
            V::L(l) => format!("{l}L"),
            V::S(s) => format!("{s:?}"),
            V::B(b) => format!("{b}b"),
        }
    }
}

fn tname(t: T) -> &'static str {
    match t {
        T::Double => "d",
        T::Float => "f",
        T::Int32 => "i",
        T::Int64 => "l",
        T::Bool => "b",
        T::Variable => "v",
        T::String => "s",
        T::Int16 => "e",
        T::Raw(_) => "?",
    }
}

fn opname(op: Opcode) -> String {
    format!("{op:?}").to_lowercase()
}

/// A binary operation on two literals. With `variable` both are converted to Variable first,
/// so the operation is `op.v.v`. `result` is the stack type left; `None` takes Underanalyzer's
/// `BinaryResultWith` (`VMDataTypeExtensions.cs:20-62`).
pub fn bin(tag: &str, op: Opcode, a: V, b: V, variable: bool, result: Option<T>) -> Case {
    let (ta, tb) = if variable {
        (T::Variable, T::Variable)
    } else {
        (a.ty(), b.ty())
    };
    let mut code = a.push(variable);
    code.extend(b.push(variable));
    code.push(I::Bin(op, tb, ta));
    let result = result.unwrap_or_else(|| binary_result(op, ta, tb));
    Case {
        id: format!(
            "{tag}.{}.{}.{} {} {}",
            opname(op),
            tname(tb),
            tname(ta),
            a.show(),
            b.show()
        ),
        what: format!(
            "{} {} {} as {}.{}.{}",
            a.show(),
            opname(op),
            b.show(),
            opname(op),
            tname(tb),
            tname(ta)
        ),
        code,
        result,
    }
}

/// `Underanalyzer.VMDataTypeExtensions.BinaryResultWith` for `type1 = left`, `type2 = right`.
fn binary_result(op: Opcode, left: T, right: T) -> T {
    let string = left == T::String || right == T::String;
    match op {
        Opcode::Sub
        | Opcode::Div
        | Opcode::Mod
        | Opcode::And
        | Opcode::Or
        | Opcode::Xor
        | Opcode::Shl
        | Opcode::Shr
            if string =>
        {
            return T::Double;
        }
        Opcode::Rem if (left == T::String && right != T::Variable) || right == T::String => {
            return T::Double;
        }
        Opcode::Cmp => return T::Bool,
        _ => {}
    }
    let bias = |t: T| match t {
        T::Int32 | T::Bool | T::String => 0,
        T::Double | T::Int64 => 1,
        _ => 2,
    };
    if bias(left) == bias(right) {
        if left.as_u8() <= right.as_u8() {
            left
        } else {
            right
        }
    } else if bias(left) > bias(right) {
        left
    } else {
        right
    }
}

/// A comparison of two literals, `a <kind> b`, as `cmp.<tb>.<ta>`.
pub fn cmp(tag: &str, kind: ComparisonKind, a: V, b: V, variable: bool) -> Case {
    let (ta, tb) = if variable {
        (T::Variable, T::Variable)
    } else {
        (a.ty(), b.ty())
    };
    let mut code = a.push(variable);
    code.extend(b.push(variable));
    code.push(I::Cmp(kind, tb, ta));
    Case {
        id: format!(
            "{tag}.cmp.{kind:?}.{}.{} {} {}",
            tname(tb),
            tname(ta),
            a.show(),
            b.show()
        ),
        what: format!(
            "{} {kind:?} {} as cmp.{}.{}",
            a.show(),
            b.show(),
            tname(tb),
            tname(ta)
        ),
        code,
        result: T::Bool,
    }
}

/// `conv.<from>.<to>` of a literal; `variable` first converts the literal to Variable, so
/// the instruction is `conv.v.<to>`.
pub fn conv(tag: &str, a: V, to: T, variable: bool) -> Case {
    let from = if variable { T::Variable } else { a.ty() };
    let mut code = a.push(variable);
    code.push(I::Conv(from, to));
    Case {
        id: format!("{tag}.conv.{}.{} {}", tname(from), tname(to), a.show()),
        what: format!("{} as conv.{}.{}", a.show(), tname(from), tname(to)),
        code,
        result: to,
    }
}

// ---------------------------------------------------------------------------
// Runners
// ---------------------------------------------------------------------------

/// The version a runner's data files carry.
pub fn version(bytecode: u8, major: u32, minor: u32, release: u32, build: u32) -> FormatVersion {
    FormatVersion::new(
        BytecodeVersion(bytecode),
        RuntimeVersion::new(major, minor, release, build),
        if major >= 2 {
            Branch::Post2022
        } else {
            Branch::Pre2022
        },
    )
}

// ---------------------------------------------------------------------------
// Assembly
// ---------------------------------------------------------------------------

struct Strings {
    strg: Strg,
    seen: Vec<(String, StringRef)>,
}

impl Strings {
    fn new() -> Self {
        Self {
            strg: Strg::new(),
            seen: Vec::new(),
        }
    }
    fn get(&mut self, text: &str) -> StringRef {
        if let Some((_, r)) = self.seen.iter().find(|(t, _)| t == text) {
            return *r;
        }
        let r = self.strg.push(text);
        self.seen.push((text.to_owned(), r));
        r
    }
}

struct Asm {
    out: Vec<Instruction>,
    offset: usize,
    /// Function names in first-use order; the id of a function is its index.
    functions: Vec<&'static str>,
    /// (function id, offset) of each call.
    calls: Vec<(usize, u32)>,
}

impl Asm {
    fn emit(&mut self, opcode: Opcode, type1: T, type2: T, operand: Operand) {
        let ins = Instruction {
            offset: self.offset,
            opcode,
            type1,
            type2,
            operand,
        };
        self.offset += encode::encode(std::slice::from_ref(&ins))
            .expect("an instruction of a probe encodes")
            .len();
        self.out.push(ins);
    }

    fn function(&mut self, name: &'static str) -> usize {
        match self.functions.iter().position(|f| *f == name) {
            Some(i) => i,
            None => {
                self.functions.push(name);
                self.functions.len() - 1
            }
        }
    }

    fn add(&mut self, st: &mut Strings, i: &I) {
        match i {
            I::PushD(d) => self.emit(Opcode::Push, T::Double, T::Double, Operand::Double(*d)),
            I::PushI32(v) => self.emit(Opcode::Push, T::Int32, T::Double, Operand::Int32(*v)),
            I::PushI64(v) => self.emit(Opcode::Push, T::Int64, T::Double, Operand::Int64(*v)),
            I::PushS(s) => {
                let r = st.get(s);
                self.emit(
                    Opcode::Push,
                    T::String,
                    T::Double,
                    Operand::StringIndex(r.0),
                );
            }
            I::PushWord(ty, w) => self.emit(Opcode::Push, *ty, T::Double, Operand::Word(*w)),
            I::PushI16(v) => self.emit(Opcode::PushI, T::Int16, T::Double, Operand::Int16(*v)),
            I::Conv(from, to) => self.emit(Opcode::Conv, *from, *to, Operand::None),
            I::Bin(op, t1, t2) => self.emit(*op, *t1, *t2, Operand::None),
            I::Cmp(kind, t1, t2) => self.emit(Opcode::Cmp, *t1, *t2, Operand::Comparison(*kind)),
            I::Call(name, argc) => {
                let id = self.function(name);
                self.calls.push((id, self.offset as u32));
                self.emit(
                    Opcode::Call,
                    T::Int32,
                    T::Double,
                    Operand::Call {
                        function_id: id as u32,
                        argc: *argc,
                    },
                );
            }
            I::Popz => self.emit(Opcode::Popz, T::Variable, T::Double, Operand::None),
            I::Exit => self.emit(Opcode::Exit, T::Int32, T::Double, Operand::None),
        }
    }
}

/// Which built-in reports the kind of a value: `typeof` exists from GameMaker 2.3 on.
fn kind_report(version: FormatVersion) -> Vec<I> {
    if version.is_gms2() {
        vec![I::Call("typeof", 1)]
    } else {
        // `is_real`'s result is printed; see `program`.
        vec![I::Call("is_real", 1)]
    }
}

/// A string argument for a call: calls take Variable values, so the string is converted.
fn marker(text: String) -> Vec<I> {
    vec![I::PushS(text), I::Conv(T::String, T::Variable)]
}

/// The instructions of the whole program: for each case a begin marker, the value printed,
/// the kind of the value printed, and an end marker; then `game_end`.
pub fn program_of(version: FormatVersion, cases: &[Case]) -> Vec<I> {
    let print = |code: Vec<I>| {
        let mut v = code;
        v.push(I::Call("show_debug_message", 1));
        v.push(I::Popz);
        v
    };
    let mut out = Vec::new();
    for c in cases {
        out.extend(print(marker(format!("[[{}]]", c.id))));
        let mut value = c.code.clone();
        value.push(I::Conv(c.result, T::Variable));
        out.extend(print(value.clone()));
        let mut kind = value;
        kind.extend(kind_report(version));
        out.extend(print(kind));
        out.extend(print(marker(format!("[[/{}]]", c.id))));
    }
    out.extend(print(marker("[[END]]".to_owned())));
    out.push(I::Call("game_end", 0));
    out.push(I::Popz);
    out.push(I::Exit);
    out
}

fn gen8(version: FormatVersion, names: [StringRef; 4]) -> Gen8 {
    let [filename, config, name, display_name] = names;
    let gms2 = version.is_gms2().then_some(Gms2Info {
        info_timestamp_offset: true,
        fps: 30.0,
        allow_statistics: false,
        game_guid: [0; 16],
    });
    Gen8 {
        is_debug_disabled: true,
        bytecode_version: version.bytecode,
        padding: 0,
        filename,
        config,
        last_obj: 100_000,
        last_tile: 10_000_000,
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
        default_window_width: 320,
        default_window_height: 240,
        info: InfoFlags::empty(),
        license_crc32: 0,
        license_md5: [0; 16],
        timestamp: 1_500_000_000,
        display_name,
        active_targets: 0,
        function_classifications: FunctionClassification::empty(),
        steam_app_id: 0,
        debugger_port: (version.bytecode.0 >= 14).then_some(0),
        room_order: vec![0],
        gms2,
    }
}

/// The probe data file for `version` that runs `cases` in order.
pub fn build(version: FormatVersion, cases: &[Case]) -> Vec<u8> {
    build_program(version, &program_of(version, cases))
}

/// The probe data file for `version` whose room creation code is `instructions`.
pub fn build_program(version: FormatVersion, instructions: &[I]) -> Vec<u8> {
    build_omitting(version, instructions, &[])
}

/// A [`Form`] that leaves out the chunks named in `omit`.
struct Chunks {
    form: Form,
    omit: Vec<[u8; 4]>,
}

impl Chunks {
    fn push<T: FormChunk>(&mut self, chunk: T) {
        if !self.omit.contains(&T::MAGIC) {
            self.form.push(chunk);
        }
    }
}

/// [`build_program`] without the chunks whose magic is in `omit`, to find which a runner needs.
pub fn build_omitting(version: FormatVersion, instructions: &[I], omit: &[[u8; 4]]) -> Vec<u8> {
    let mut st = Strings::new();
    let empty = st.get("");
    let game = st.get("probe");
    let room_name = st.get("room0");
    let code_name = st.get(if version.bytecode.0 >= 16 {
        "gml_Room_room0_Create"
    } else {
        "gml_RoomCC_room0_0"
    });
    let mut asm = Asm {
        out: Vec::new(),
        offset: 0,
        functions: Vec::new(),
        calls: Vec::new(),
    };
    for i in instructions {
        asm.add(&mut st, i);
    }
    let bytes = encode::encode(&asm.out).expect("the probe program encodes");

    let mut form = Chunks {
        form: Form::new(version),
        omit: omit.to_vec(),
    };
    form.push(gen8(version, [game, empty, game, game]));
    form.push(Optn {
        format: OptnFormat::Modern {
            shader_extension_version: 2,
        },
        // Errors are written and abort the game; none is displayed in a dialog.
        info: OptionsFlags::WRITE_ERRORS | OptionsFlags::ABORT_ERRORS,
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
        constants: Vec::new(),
    });
    form.push(Lang {
        unknown1: 1,
        entry_ids: Vec::new(),
        languages: Vec::new(),
    });
    form.push(Extn {
        extensions: Vec::new(),
        product_id_data: Vec::new(),
    });
    form.push(Sond { sounds: Vec::new() });
    form.push(Agrp { groups: Vec::new() });
    form.push(Sprt {
        sprites: Vec::new(),
    });
    form.push(Bgnd {
        backgrounds: Vec::new(),
        aligned: true,
    });
    form.push(Path { paths: Vec::new() });
    form.push(Scpt {
        scripts: Vec::new(),
    });
    form.push(Shdr {
        shaders: Vec::new(),
    });
    form.push(Font {
        fonts: Vec::new(),
        padding: None,
    });
    form.push(Tmln {
        timelines: Vec::new(),
    });
    form.push(Objt {
        objects: Vec::new(),
    });
    if version.is_gms2() {
        form.push(Feds {
            effects: Vec::new(),
        });
        form.push(datawin::chunks::acrv::Acrv { curves: Vec::new() });
        form.push(Seqn {
            sequences: Vec::new(),
            empty_chunk: false,
        });
        form.push(Tags {
            tags: Vec::new(),
            asset_tags: Vec::new(),
        });
    }
    form.push(Room {
        rooms: vec![Some(RoomEntry {
            name: room_name,
            caption: (!version.is_gms2()).then_some(empty),
            width: 320,
            height: 240,
            speed: 30,
            persistent: false,
            background_color: 0,
            draw_background_color: true,
            creation_code_id: 0,
            flags: 0,
            backgrounds: Vec::new(),
            views: Vec::new(),
            objects: Vec::new(),
            tiles: Vec::new(),
            instance_creation_order_ids: version.is_at_least(2024, 13, 0, 0).then_some(Vec::new()),
            physics_world: false,
            physics_top: 0,
            physics_left: 0,
            physics_right: 0,
            physics_bottom: 0,
            physics_gravity_x: 0.0,
            physics_gravity_y: 10.0,
            physics_pixels_to_meters: 0.1,
            layers: version.is_gms2().then_some(Vec::new()),
            sequences: version.is_at_least(2, 3, 0, 0).then_some(Vec::new()),
        })],
    });
    form.push(Dafl);
    if version.is_gms2() {
        form.push(Embi { images: Vec::new() });
        form.push(Psem {
            emitters: Vec::new(),
        });
        form.push(Psys {
            systems: Vec::new(),
        });
    }
    form.push(Tpag {
        items: Vec::new(),
        padded_to_4: true,
    });
    if version.is_gms2() {
        form.push(Tgin { groups: Vec::new() });
    }
    form.push(Code {
        entries: Some(vec![CodeEntry {
            name: code_name,
            header: Some(CodeHeader {
                locals_count: 0,
                args_count: 0,
                weird_local_flag: false,
                offset: 0,
            }),
            body: CodeBody::Root(bytes),
        }]),
    });
    form.push(Vari {
        body: Some(VariBody {
            counts: Some(VariCounts {
                instance_var_count: 0,
                instance_var_count_max: 0,
                max_local_var_count: 0,
            }),
            variables: Vec::new(),
        }),
    });
    let mut functions: Vec<FunctionEntry> = asm
        .functions
        .iter()
        .map(|name| FunctionEntry {
            name: st.get(name),
            references: Vec::new(),
            name_string_id: None,
        })
        .collect();
    for (id, offset) in &asm.calls {
        functions[*id].references.push(CodeRef {
            entry: 0,
            offset: *offset,
        });
    }
    form.push(Func {
        body: Some(FuncBody {
            functions,
            // The list is gone from 2024.8 (`FUNC` in `datawin`).
            code_locals: if version.is_at_least(2024, 8, 0, 0) {
                Vec::new()
            } else {
                vec![CodeLocals {
                    name: code_name,
                    locals: Vec::new(),
                }]
            },
        }),
    });
    if version.is_gms2() {
        form.push(Feat { flags: Vec::new() });
    }
    form.push(st.strg);
    form.push(Txtr {
        textures: Vec::new(),
    });
    form.push(Audo {
        entries: Vec::new(),
    });
    let bytes = form.form.to_bytes().expect("the probe serializes");
    // Parsing recovers a GameMaker 2 version from what the file contains (`detect`); a probe
    // has no assets, so for a version above the earliest it recovers a lower one, and the
    // round trip below only holds where the probe's bytes decide the version.
    if omit.is_empty() && (version.runtime == RuntimeVersion::new(2, 0, 0, 0) || !version.is_gms2())
    {
        let parsed = Form::parse(&bytes).expect("the probe parses");
        assert_eq!(
            parsed.to_bytes().expect("the parsed probe serializes"),
            bytes
        );
    }
    bytes
}

// ---------------------------------------------------------------------------
// Push operand size
// ---------------------------------------------------------------------------

/// The word `pushi.e 111`, and `pushi.e 222` is the instruction after it.
pub const W1: u32 = 0x840F_0000 | 111;

/// The id of a push probe: the type pushed and the types popped after it.
pub fn push_probe_id(data_type: T, pops: &[T]) -> String {
    let pops: String = pops.iter().map(|p| tname(*p)).collect();
    format!("push.{}.pop.{pops}", tname(data_type))
}

/// A probe for the stack a push of `data_type` (Float or Bool) leaves in the runner.
///
/// The push is followed by `pushi.e 222` and the printing calls. If the runner gives the push
/// a one-word operand, `W1` is consumed by it and `pushi.e 222` runs; otherwise `W1` (which is
/// the word of `pushi.e 111`) runs as an instruction first. The values it then prints, popped
/// as the types in `pops` (Int32, Int64 or Double), show how many bytes the push left and what
/// they are:
///
/// ```text
/// pushi.e 1001; pushi.e 1000      the sentinels
/// push.<type> W1
/// pushi.e 222
/// (conv.<pop>.v; call show_debug_message; popz) for each pop
/// ```
pub fn push_probe(version: FormatVersion, data_type: T, pops: &[T]) -> Vec<u8> {
    let name = push_probe_id(data_type, pops);
    let mut program = marker(format!("[[{name}]]"));
    program.push(I::Call("show_debug_message", 1));
    program.push(I::Popz);
    program.extend([
        I::PushI16(1001),
        I::PushI16(1000),
        I::PushWord(data_type, W1),
        I::PushI16(222),
    ]);
    for pop in pops {
        program.extend([
            I::Conv(*pop, T::Variable),
            I::Call("show_debug_message", 1),
            I::Popz,
        ]);
    }
    program.extend(marker(format!("[[/{name}]]")));
    program.push(I::Call("show_debug_message", 1));
    program.push(I::Popz);
    program.extend(marker("[[END]]".to_owned()));
    program.push(I::Call("show_debug_message", 1));
    program.push(I::Popz);
    program.push(I::Call("game_end", 0));
    program.push(I::Popz);
    program.push(I::Exit);
    build_program(version, &program)
}

// ---------------------------------------------------------------------------
// The disputed cases
// ---------------------------------------------------------------------------

/// `case` once for each stack type in `results`, for an operation whose result type the
/// compiler model does not settle.
fn each_result(case: Case, results: &[T]) -> Vec<Case> {
    let mut seen: Vec<T> = Vec::new();
    results
        .iter()
        .filter(|r| {
            let new = !seen.contains(r);
            seen.push(**r);
            new
        })
        .map(|r| Case {
            id: format!("{}@{}", case.id, tname(*r)),
            what: format!("{}; value read as {}", case.what, tname(*r)),
            code: case.code.clone(),
            result: *r,
        })
        .collect()
}

/// Every case of TODO.md's "GameMaker bytecode operators refused because a source does not
/// establish them", each as the typed instruction and, where an operand type can be Variable,
/// as the Variable instruction.
pub fn disputed_cases() -> Vec<Case> {
    use Opcode as O;
    let mut out = Vec::new();
    let both = |f: &dyn Fn(bool) -> Vec<Case>| -> Vec<Case> {
        let mut v = f(false);
        v.extend(f(true));
        v
    };

    // `div` (Rem).
    for (a, b) in [
        (V::D(7.0), V::D(0.5)),
        (V::D(1099511627776.0), V::I(3)),
        (V::D(1099511627776.0), V::D(3.0)),
        (V::I(-7), V::I(2)),
        (V::D(-7.0), V::D(2.0)),
        (V::L(-7), V::L(2)),
        (V::I(5), V::I(0)),
        (V::D(5.0), V::D(0.0)),
        (V::I(7), V::D(0.5)),
        (V::D(7.0), V::I(2)),
        (V::I(7), V::I(2)),
        (V::B(true), V::I(1)),
    ] {
        out.extend(both(&|v| {
            vec![bin("rem", O::Rem, a.clone(), b.clone(), v, None)]
        }));
    }
    // `mod` (Mod).
    for (a, b) in [
        (V::D(-7.0), V::D(2.0)),
        (V::I(-7), V::I(2)),
        (V::D(5.0), V::D(0.0)),
        (V::I(5), V::I(0)),
        (V::D(7.5), V::D(2.0)),
    ] {
        out.extend(both(&|v| {
            vec![bin("mod", O::Mod, a.clone(), b.clone(), v, None)]
        }));
    }
    // Overflow and wraparound of integer arithmetic.
    for (op, a, b) in [
        (O::Add, V::I(2147483647), V::I(1)),
        (O::Add, V::I(32767), V::I(1)),
        (O::Sub, V::I(-2147483648), V::I(1)),
        (O::Mul, V::I(65536), V::I(65536)),
        (O::Add, V::L(i64::MAX), V::L(1)),
        (O::Mul, V::L(4294967296), V::L(4294967296)),
        (O::Add, V::B(true), V::I(1)),
        (O::Add, V::B(true), V::B(true)),
        (O::Add, V::I(1), V::L(2)),
        (O::Add, V::D(0.5), V::I(1)),
        (O::Sub, V::L(5), V::L(7)),
    ] {
        out.extend(both(&|v| {
            vec![bin("arith", op, a.clone(), b.clone(), v, None)]
        }));
    }
    // String operands of arithmetic other than `+`.
    for (op, a, b) in [
        (O::Sub, V::S("5"), V::I(2)),
        (O::Sub, V::S("abc"), V::I(2)),
        (O::Sub, V::I(2), V::S("5")),
        (O::Sub, V::S("5"), V::D(2.0)),
        (O::Mul, V::I(3), V::S("ab")),
        (O::Mul, V::S("ab"), V::I(3)),
        (O::Mul, V::I(3), V::S("4")),
        (O::Mul, V::D(3.0), V::S("4")),
        (O::Mul, V::S("4"), V::D(3.0)),
        (O::Add, V::S("5"), V::I(2)),
        (O::Add, V::I(2), V::S("5")),
        (O::Add, V::D(2.0), V::S("5")),
        (O::Add, V::S("a"), V::S("b")),
        (O::Add, V::S("5"), V::S("2")),
        (O::Sub, V::S("5"), V::S("2")),
        (O::Rem, V::S("7"), V::I(2)),
        (O::Rem, V::I(7), V::S("2")),
    ] {
        for v in [false, true] {
            let c = bin("str", op, a.clone(), b.clone(), v, None);
            let model = c.result;
            out.extend(each_result(c, &[model, T::Double, T::Variable, T::String]));
        }
    }
    // Comparisons of unlike kinds.
    for (kind, a, b) in [
        (ComparisonKind::Less, V::I(5), V::S("abc")),
        (ComparisonKind::Less, V::S("abc"), V::I(5)),
        (ComparisonKind::Equal, V::S("5"), V::I(5)),
        (ComparisonKind::Equal, V::I(5), V::S("5")),
        (ComparisonKind::Equal, V::S("5"), V::D(5.0)),
        (ComparisonKind::Equal, V::S("abc"), V::I(0)),
        (ComparisonKind::Less, V::S("5"), V::I(10)),
        (ComparisonKind::Less, V::I(10), V::S("5")),
        (ComparisonKind::Equal, V::S("abc"), V::S("abc")),
        (ComparisonKind::Less, V::S("abc"), V::S("abd")),
        (ComparisonKind::Less, V::S("B"), V::S("a")),
        (ComparisonKind::Equal, V::B(true), V::I(1)),
        (ComparisonKind::Equal, V::B(true), V::B(true)),
        (ComparisonKind::Equal, V::L(5), V::L(5)),
        (ComparisonKind::Equal, V::L(5), V::I(5)),
        (ComparisonKind::Equal, V::L(5), V::D(5.0)),
        (ComparisonKind::Less, V::L(-1), V::I(0)),
        (ComparisonKind::Equal, V::D(1.0), V::D(1.0 + 1e-12)),
        (ComparisonKind::Equal, V::D(1.0), V::D(1.0 + 1e-10)),
        (ComparisonKind::Equal, V::D(1.0), V::D(1.0 + 1e-6)),
        (ComparisonKind::Equal, V::D(1.0), V::D(1.0 + 1e-5)),
        (ComparisonKind::Less, V::D(1.0), V::D(1.0 + 1e-6)),
        (ComparisonKind::Equal, V::D(f64::NAN), V::D(f64::NAN)),
        (ComparisonKind::NotEqual, V::D(f64::NAN), V::D(f64::NAN)),
        (
            ComparisonKind::Equal,
            V::D(f64::INFINITY),
            V::D(f64::INFINITY),
        ),
    ] {
        out.extend(both(&|v| vec![cmp("cmp", kind, a.clone(), b.clone(), v)]));
    }
    // Conv from String.
    for text in [
        "12abc", " 12", "0x10", "0", "abc", "", "1.5", "-5", "1e3", "12 ", "+3", ".5", "$FF",
    ] {
        for to in [T::Double, T::Int32, T::Bool] {
            out.extend(both(&|v| vec![conv("convs", V::S(text), to, v)]));
        }
    }
    // Conv to String.
    for d in [
        0.5,
        0.125,
        3_000_000_000.0,
        1e20,
        1.0,
        100.0,
        -0.5,
        1e-7,
        0.1,
        123456789.123,
        9007199254740993.0,
        1e15,
        1e16,
        f64::NAN,
        f64::INFINITY,
    ] {
        out.extend(both(&|v| vec![conv("tostr", V::D(d), T::String, v)]));
    }
    for i in [5, -7, 2147483647, 0] {
        out.extend(both(&|v| vec![conv("tostr", V::I(i), T::String, v)]));
    }
    for l in [5i64, i64::MAX, i64::MIN] {
        out.extend(both(&|v| vec![conv("tostr", V::L(l), T::String, v)]));
    }
    for b in [true, false] {
        out.extend(both(&|v| vec![conv("tostr", V::B(b), T::String, v)]));
    }
    // Shifts.
    for (op, a, b) in [
        (O::Shr, V::L(-5), V::L(1)),
        (O::Shr, V::L(5), V::L(1)),
        (O::Shr, V::L(-1), V::L(63)),
        (O::Shr, V::L(-8), V::L(1)),
        (O::Shr, V::L(-5), V::L(64)),
        (O::Shr, V::I(-5), V::I(1)),
        (O::Shr, V::L(-5), V::I(1)),
        (O::Shl, V::L(1), V::L(40)),
        (O::Shl, V::L(1), V::L(63)),
        (O::Shl, V::L(1), V::L(64)),
        (O::Shl, V::L(1), V::L(65)),
        (O::Shl, V::I(1), V::I(40)),
        (O::Shl, V::I(1), V::I(31)),
    ] {
        out.extend(both(&|v| {
            vec![bin("shift", op, a.clone(), b.clone(), v, None)]
        }));
    }
    // Shift counts around and beyond the word size, and negative ones.
    for op in [O::Shl, O::Shr] {
        for n in [
            31i64, 32, 33, 63, 64, 65, 127, 128, 129, -1, -2, -63, -64, -65,
        ] {
            let a = if op == O::Shl { 1 } else { -8 };
            out.extend(both(&|v| {
                vec![bin("shiftc", op, V::L(a), V::L(n), v, None)]
            }));
        }
    }
    // Counts of 2^31 and above, which a 32-bit narrowing of the count would change.
    for op in [O::Shl, O::Shr] {
        for n in [
            1i64 << 31,
            (1 << 31) + 1,
            1 << 32,
            (1 << 32) + 1,
            i64::MAX,
            -(1 << 31),
            i64::MIN,
        ] {
            let a = if op == O::Shl { 1 } else { -8 };
            out.extend(both(&|v| {
                vec![bin("shiftbig", op, V::L(a), V::L(n), v, None)]
            }));
        }
    }
    // A sweep of shift counts: every count from -130 to 130, then each power of two and its
    // neighbours from 2^5 to 2^63, both signs. Typed operands only.
    {
        let mut counts: Vec<i64> = (-130..=130).collect();
        for k in 5..=63u32 {
            for d in [-1i128, 0, 1] {
                for sign in [1i128, -1] {
                    let n = sign * ((1i128 << k) + d);
                    if let Ok(n) = i64::try_from(n) {
                        if !counts.contains(&n) {
                            counts.push(n);
                        }
                    }
                }
            }
        }
        for op in [O::Shl, O::Shr] {
            for &n in &counts {
                let a = if op == O::Shl { 1 } else { -8 };
                out.push(bin("shiftsweep", op, V::L(a), V::L(n), false, None));
            }
        }
    }
    // Real to Int64 and to Int32.
    for d in [
        1e19,
        -1e19,
        9223372036854775808.0,
        -9223372036854775808.0,
        1e300,
        f64::NAN,
        f64::INFINITY,
        f64::NEG_INFINITY,
        1.5,
        -1.5,
        0.99,
        4294967296.5,
    ] {
        out.extend(both(&|v| vec![conv("tol", V::D(d), T::Int64, v)]));
    }
    for d in [
        3e9,
        -3e9,
        2147483648.0,
        -2147483649.0,
        4294967296.0,
        1e20,
        f64::NAN,
        f64::INFINITY,
        2147483647.5,
        -0.5,
        1.9,
        -1.9,
    ] {
        out.extend(both(&|v| vec![conv("toi", V::D(d), T::Int32, v)]));
    }
    // Other Conv pairs the bitwise rules and Int64 storage reach.
    for (a, to) in [
        (V::L(5), T::Double),
        (V::L(i64::MAX), T::Double),
        (V::L(i64::MAX), T::Int32),
        (V::I(5), T::Int64),
        (V::I(-5), T::Int64),
        (V::B(true), T::Double),
        (V::B(true), T::Int32),
        (V::I(7), T::Bool),
        (V::D(0.5), T::Bool),
        (V::D(0.0), T::Bool),
        (V::D(-1.0), T::Bool),
    ] {
        out.extend(both(&|v| vec![conv("other", a.clone(), to, v)]));
    }
    out
}
