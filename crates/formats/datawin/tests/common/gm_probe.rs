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

use std::collections::HashMap;

use datawin::bytecode::decode::{Instruction, Operand};
use datawin::bytecode::encode;
use datawin::bytecode::opcode::Opcode;
use datawin::bytecode::types::{ComparisonKind, DataType, VariableRef};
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
use datawin::chunks::objt::{ObjectEntry, Objt, PhysicsShape};
use datawin::chunks::optn::{OptionsFlags, Optn, OptnFormat};
use datawin::chunks::path::Path;
use datawin::chunks::psem::Psem;
use datawin::chunks::psys::Psys;
use datawin::chunks::room::{room_flags, Room, RoomEntry};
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
use datawin::chunks::vari::{Vari, VariBody, VariCounts, VariableEntry, VariableScope};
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
    /// `push.s` of a string whose bytes are not (all) UTF-8: the string table holds a
    /// placeholder of the same length that `patch_raw_strings` overwrites in the built file,
    /// because `Strg` holds `String`s.
    PushRaw(Vec<u8>),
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
    /// `dup.<type>` with its operand (sizes in units of the type).
    Dup(T, u16),
    /// `push.v` of the built-in variable `name`, with the reference type byte and the instance
    /// field of the instruction.
    PushVar(&'static str, u8, i16),
    /// `pop.<type1>.v` to the built-in variable `name`, as [`I::PushVar`].
    PopVar(T, &'static str, u8, i16),
    /// `push.v` of the global variable `name`, with the reference type byte. An array reference
    /// (`ref_type` other than 0xA0) takes the instance and the Int32 index from the stack.
    PushGlobal(&'static str, u8),
    /// `pop.v.<source>` to the global variable `name`, as [`I::PushGlobal`]; an array reference has
    /// the index on top, then the instance, then the value.
    PopGlobal(T, &'static str, u8),
    /// `break.e` with this signal.
    Break(i16),
    /// The index of the probe's object. A program that uses it has one object, `obj_probe`, with
    /// no events; every other probe has none.
    PushObject,
    /// `pushenv` with a body of this many instructions before its `popenv`.
    PushEnv(usize),
    /// `popenv` back to the first of this many body instructions.
    PopEnv(usize),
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
    /// What is printed of the value besides itself and its kind.
    pub readback: Readback,
}

/// A second reading of a case's value, because the runner's own printing of a non-whole real
/// keeps two decimals only and of a string does not show where it ends.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Readback {
    None,
    /// A Double result as a string (`conv.d.s`, six significant digits).
    G,
    /// The 64 bits of a number a call returned: `conv.v.d` leaves the double's 8 bytes on the
    /// stack and `conv.l.v` reads them as an Int64 (an instruction reads the stack by its own type
    /// nibble: `push.f.pop` rows).
    Bits,
    /// A string a call returned, printed between `<` and `>` in place of the plain value, then
    /// its `string_byte_length`.
    Bytes,
}

/// A literal operand of a case.
#[derive(Clone, Debug)]
pub enum V {
    D(f64),
    /// A Double given by its bits, to tell NaNs and zeros apart.
    DBits(u64),
    /// An Int32 stack value: `pushi.e` if it fits in 16 bits, else `push.i`.
    I(i32),
    L(i64),
    S(&'static str),
    /// A String stack value built at run time.
    Str(String),
    /// A String stack value whose bytes are not UTF-8 (see [`I::PushRaw`]).
    Raw(Vec<u8>),
    /// A Boolean stack value: `pushi.e 0|1`, then `conv.i.b`.
    B(bool),
}

impl V {
    pub fn ty(&self) -> T {
        match self {
            V::D(_) | V::DBits(_) => T::Double,
            V::I(_) => T::Int32,
            V::L(_) => T::Int64,
            V::S(_) | V::Str(_) | V::Raw(_) => T::String,
            V::B(_) => T::Bool,
        }
    }

    /// The instructions that push it.
    pub fn push(&self, variable: bool) -> Vec<I> {
        let mut out = match self {
            V::D(d) => vec![I::PushD(*d)],
            V::DBits(b) => vec![I::PushD(f64::from_bits(*b))],
            V::I(i) => match i16::try_from(*i) {
                Ok(s) => vec![I::PushI16(s)],
                Err(_) => vec![I::PushI32(*i)],
            },
            V::L(l) => vec![I::PushI64(*l)],
            V::S(s) => vec![I::PushS((*s).to_owned())],
            V::Str(s) => vec![I::PushS(s.clone())],
            V::Raw(b) => vec![I::PushRaw(b.clone())],
            V::B(b) => vec![I::PushI16(i16::from(*b)), I::Conv(T::Int32, T::Bool)],
        };
        if variable {
            out.push(I::Conv(self.ty(), T::Variable));
        }
        out
    }

    /// [`V::show`] without the shortening of a long string.
    fn show_whole(&self) -> String {
        match self {
            V::Str(s) => format!("\"{}\"", s.escape_default()),
            _ => self.show(),
        }
    }

    pub fn show(&self) -> String {
        match self {
            V::D(d) => format!("{d:?}"),
            V::DBits(b) => format!("d{b:#018x}"),
            V::I(i) => format!("{i}i"),
            V::L(l) => format!("{l}L"),
            V::S(s) => format!("\"{}\"", s.escape_default()),
            V::Str(s) => {
                // Long strings are shown by their length and ends: the id is a line.
                if s.chars().count() > 24 {
                    let head: String = s.chars().take(8).collect();
                    let tail: String = s
                        .chars()
                        .rev()
                        .take(8)
                        .collect::<Vec<_>>()
                        .into_iter()
                        .rev()
                        .collect();
                    format!(
                        "\"{}..{}\"({} chars)",
                        head.escape_default(),
                        tail.escape_default(),
                        s.chars().count()
                    )
                } else {
                    format!("\"{}\"", s.escape_default())
                }
            }
            V::Raw(bytes) => {
                // Each byte on its own: ASCII as Rust escapes it, the others as `\xNN`.
                let mut out = String::from("\"");
                for &b in bytes {
                    if b.is_ascii() {
                        out.extend(char::from(b).escape_default());
                    } else {
                        out.push_str(&format!("\\x{b:02x}"));
                    }
                }
                out.push('"');
                out
            }
            V::B(b) => format!("{b}b"),
        }
    }
}

pub fn tname(t: T) -> &'static str {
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
        readback: Readback::None,
    }
}

/// `Underanalyzer.VMDataTypeExtensions.BinaryResultWith` for `type1 = left`, `type2 = right`.
pub fn binary_result(op: Opcode, left: T, right: T) -> T {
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
        readback: Readback::None,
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
        readback: Readback::None,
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
    seen: HashMap<String, StringRef>,
    /// Strings whose bytes replace a placeholder after the file is built.
    raw: Vec<(StringRef, Vec<u8>)>,
}

impl Strings {
    fn new() -> Self {
        Self {
            strg: Strg::new(),
            seen: HashMap::new(),
            raw: Vec::new(),
        }
    }
    /// A string of exactly `bytes`, which `patch_raw_strings` writes into the built file: the
    /// table holds `x` repeated for now.
    fn get_raw(&mut self, bytes: &[u8]) -> StringRef {
        if let Some((r, _)) = self.raw.iter().find(|(_, b)| b == bytes) {
            return *r;
        }
        let r = self.strg.push("x".repeat(bytes.len()));
        self.raw.push((r, bytes.to_vec()));
        r
    }
    fn get(&mut self, text: &str) -> StringRef {
        if let Some(r) = self.seen.get(text) {
            return *r;
        }
        let r = self.strg.push(text);
        self.seen.insert(text.to_owned(), r);
        r
    }
}

/// Where a variable of a probe lives.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Scope {
    Builtin,
    Global,
}

struct Asm {
    out: Vec<Instruction>,
    offset: usize,
    /// Function names in first-use order; the id of a function is its index.
    functions: Vec<&'static str>,
    /// (function id, offset) of each call.
    calls: Vec<(usize, u32)>,
    /// The variables in first-use order.
    variables: Vec<(&'static str, Scope)>,
    /// (index in `variables`, offset) of each reference.
    variable_references: Vec<(usize, u32)>,
    /// (index in `out` of a branch, index in `out` of its target).
    branches: Vec<(usize, usize)>,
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

    /// The operand of a reference to the variable `name` by the next instruction.
    fn variable(
        &mut self,
        name: &'static str,
        scope: Scope,
        ref_type: u8,
        instance: i16,
    ) -> Operand {
        let id = match self.variables.iter().position(|v| *v == (name, scope)) {
            Some(i) => i,
            None => {
                self.variables.push((name, scope));
                self.variables.len() - 1
            }
        };
        self.variable_references.push((id, self.offset as u32));
        // The id is a link of the VARI reference chain, which `Vari` writes.
        let var_ref = VariableRef {
            variable_id: 0,
            ref_type,
        };
        Operand::Variable { var_ref, instance }
    }

    /// Give every branch its byte offset.
    fn resolve_branches(&mut self) {
        for (from, to) in std::mem::take(&mut self.branches) {
            let distance = self.out[to].offset as i32 - self.out[from].offset as i32;
            self.out[from].operand = Operand::Branch(distance);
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
            I::PushRaw(b) => {
                let r = st.get_raw(b);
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
            I::Dup(ty, n) => self.emit(Opcode::Dup, *ty, T::Double, Operand::Dup(*n)),
            I::PushVar(name, ref_type, instance) => {
                let operand = self.variable(name, Scope::Builtin, *ref_type, *instance);
                self.emit(Opcode::Push, T::Variable, T::Double, operand);
            }
            I::PopVar(type1, name, ref_type, instance) => {
                let operand = self.variable(name, Scope::Builtin, *ref_type, *instance);
                self.emit(Opcode::Pop, *type1, T::Variable, operand);
            }
            I::PushGlobal(name, ref_type) => {
                let operand =
                    self.variable(name, Scope::Global, *ref_type, global_instance(*ref_type));
                self.emit(Opcode::Push, T::Variable, T::Double, operand);
            }
            I::PopGlobal(source, name, ref_type) => {
                let operand =
                    self.variable(name, Scope::Global, *ref_type, global_instance(*ref_type));
                self.emit(Opcode::Pop, T::Variable, *source, operand);
            }
            I::Break(signal) => self.emit(
                Opcode::Break,
                T::Int16,
                T::Double,
                Operand::Break {
                    signal: *signal as u16,
                    extra: None,
                },
            ),
            I::PushObject => self.emit(Opcode::PushI, T::Int16, T::Double, Operand::Int16(0)),
            I::PushEnv(body) => {
                let at = self.out.len();
                self.branches.push((at, at + 1 + body));
                self.emit(Opcode::PushEnv, T::Double, T::Double, Operand::Branch(0));
            }
            I::PopEnv(body) => {
                let at = self.out.len();
                self.branches.push((at, at - body));
                self.emit(Opcode::PopEnv, T::Double, T::Double, Operand::Branch(0));
            }
            I::Exit => self.emit(Opcode::Exit, T::Int32, T::Double, Operand::None),
        }
    }
}

/// The instance field of an instruction that names a global variable: global (-5), or 0 where the
/// instance is on the stack, as in every array reference of the local games.
fn global_instance(ref_type: u8) -> i16 {
    if ref_type == 0xA0 {
        -5
    } else {
        0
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
        if c.readback == Readback::Bytes {
            let mut quoted = vec![I::PushS("<".to_owned())];
            quoted.extend(c.code.iter().cloned());
            quoted.extend([
                I::Conv(c.result, T::String),
                I::Bin(Opcode::Add, T::String, T::String),
                I::PushS(">".to_owned()),
                I::Bin(Opcode::Add, T::String, T::String),
                I::Conv(T::String, T::Variable),
            ]);
            out.extend(print(quoted));
        } else {
            out.extend(print(value.clone()));
        }
        let mut kind = value;
        kind.extend(kind_report(version));
        out.extend(print(kind));
        match c.readback {
            Readback::G if c.result == T::Double => {
                let mut g = c.code.clone();
                g.push(I::Conv(T::Double, T::String));
                g.push(I::Conv(T::String, T::Variable));
                out.extend(print(g));
            }
            Readback::Bits => {
                let mut bits = c.code.clone();
                bits.push(I::Conv(c.result, T::Double));
                bits.push(I::Conv(T::Int64, T::Variable));
                out.extend(print(bits));
            }
            Readback::Bytes => {
                let mut length = c.code.clone();
                length.push(I::Call("string_byte_length", 1));
                out.extend(print(length));
            }
            Readback::G | Readback::None => {}
        }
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
    build_omitting(version, instructions, version_omits(version))
}

/// Chunks a runner of this version cannot take. The 1.0.0.466 Windows runner (Bounty) and the
/// 1.0.0.1757 Linux runner (VA-11 Hall-A), whose own data files have no LANG, print `unknown Chunk
/// LANG` and then `Failed to load the game`.
fn version_omits(version: FormatVersion) -> &'static [[u8; 4]] {
    if version.bytecode.0 == 15 && matches!(version.runtime.build, 466 | 1757) {
        const LANG: [[u8; 4]; 1] = [*b"LANG"];
        &LANG
    } else {
        &[]
    }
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
        variables: Vec::new(),
        variable_references: Vec::new(),
        branches: Vec::new(),
    };
    for i in instructions {
        asm.add(&mut st, i);
    }
    asm.resolve_branches();
    let object = instructions
        .iter()
        .any(|i| matches!(i, I::PushObject))
        .then(|| probe_object(version, st.get("obj_probe")));
    let raws = std::mem::take(&mut st.raw);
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
        objects: object.iter().cloned().map(Some).collect(),
    });
    // The GameMaker 2 chunks, each from the version `datawin` accepts it in.
    if version.is_at_least(2022, 1, 0, 0) {
        form.push(Feds {
            effects: Vec::new(),
        });
    }
    if version.is_at_least(2, 3, 1, 0) {
        form.push(datawin::chunks::acrv::Acrv { curves: Vec::new() });
    }
    if version.is_at_least(2, 3, 0, 0) {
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
            // The probes without an object run without flags; creating an instance in a room
            // without these is a null pointer fault of the 2023.8 runner.
            flags: match object {
                Some(_) if version.is_at_least(2024, 13, 0, 0) => {
                    room_flags::IS_GMS2 | room_flags::IS_GMS2_3 | room_flags::IS_GM2024_13
                }
                Some(_) if version.is_gms2() => room_flags::IS_GMS2 | room_flags::IS_GMS2_3,
                _ => 0,
            },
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
    if version.is_at_least(2022, 2, 0, 0) {
        form.push(Embi { images: Vec::new() });
    }
    if version.is_at_least(2023, 2, 0, 0) {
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
    if version.is_at_least(2022, 9, 0, 0) {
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
    let variables: Vec<VariableEntry> = asm
        .variables
        .iter()
        .enumerate()
        .map(|(id, (name, scope))| VariableEntry {
            name: st.get(name),
            scope: Some(match scope {
                // `self`, id -6.
                Scope::Builtin => VariableScope {
                    instance_type: -1,
                    var_id: -6,
                },
                // Any id below the counts of the header that no other variable has.
                Scope::Global => VariableScope {
                    instance_type: -5,
                    var_id: id as i32,
                },
            }),
            references: asm
                .variable_references
                .iter()
                .filter(|(variable, _)| *variable == id)
                .map(|&(_, offset)| CodeRef { entry: 0, offset })
                .collect(),
            name_string_id: None,
        })
        .collect();
    form.push(Vari {
        body: Some(VariBody {
            counts: Some(VariCounts {
                instance_var_count: variables.len() as u32,
                instance_var_count_max: variables.len() as u32,
                max_local_var_count: 0,
            }),
            variables,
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
    if version.is_at_least(2022, 8, 0, 0) {
        form.push(Feat { flags: Vec::new() });
    }
    form.push(st.strg);
    form.push(Txtr {
        textures: Vec::new(),
    });
    form.push(Audo {
        entries: Vec::new(),
    });
    let mut bytes = form.form.to_bytes().expect("the probe serializes");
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
    patch_raw_strings(&mut bytes, &raws);
    bytes
}

/// An object with no sprite and no events.
fn probe_object(version: FormatVersion, name: StringRef) -> ObjectEntry {
    ObjectEntry {
        name,
        sprite_index: -1,
        visible: true,
        managed: version.is_at_least(2022, 5, 0, 0).then_some(false),
        solid: false,
        depth: 0,
        persistent: false,
        parent_index: -100,
        mask_index: -1,
        physics_enabled: false,
        physics_sensor: false,
        physics_shape: PhysicsShape::Circle,
        physics_density: 0.5,
        physics_restitution: 0.1,
        physics_group: 0,
        physics_linear_damping: 0.1,
        physics_angular_damping: 0.1,
        physics_vertices: Vec::new(),
        physics_friction: 0.2,
        physics_awake: true,
        physics_kinematic: false,
        // An empty list for each event type: 15 since GameMaker 2.3, 12 before
        // (`EventType`, UndertaleGameObject.cs).
        events: vec![Vec::new(); if version.is_gms2() { 15 } else { 12 }],
    }
}

/// Overwrite the placeholder of each string in `raws` with its bytes. The `STRG` chunk is a
/// count, then the absolute offset of each string, each string a `u32` length, its bytes and a
/// NUL (`datawin::chunks::strg`); the placeholder has the length of the bytes.
fn patch_raw_strings(bytes: &mut [u8], raws: &[(StringRef, Vec<u8>)]) {
    if raws.is_empty() {
        return;
    }
    let word = |b: &[u8], at: usize| u32::from_le_bytes(b[at..at + 4].try_into().unwrap()) as usize;
    let mut at = 8;
    while &bytes[at..at + 4] != b"STRG" {
        at += 8 + word(bytes, at + 4);
    }
    let data = at + 8;
    for (r, raw) in raws {
        let object = word(bytes, data + 4 + 4 * r.index());
        assert_eq!(
            word(bytes, object),
            raw.len(),
            "the placeholder has the length of the bytes"
        );
        bytes[object + 4..object + 4 + raw.len()].copy_from_slice(raw);
    }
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

/// A call of the built-in function `name`. The arguments are pushed last to first, each converted
/// to Variable, as GameMaker's compiler does.
pub fn call(name: &'static str, args: &[V], readback: Readback) -> Case {
    let mut code = Vec::new();
    for a in args.iter().rev() {
        code.extend(a.push(true));
    }
    code.push(I::Call(name, args.len() as u16));
    let shown: Vec<String> = args.iter().map(V::show_whole).collect();
    Case {
        id: format!("fn.{name} {}", shown.join(" ")),
        // The id is the call; it is not written twice.
        what: "call".to_owned(),
        code,
        result: T::Variable,
        readback,
    }
}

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
            readback: Readback::None,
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

// ---------------------------------------------------------------------------
// Points the translation follows but the first probes did not cover
// ---------------------------------------------------------------------------

const NEG_NAN: u64 = 0xFFF8_0000_0000_0000;

/// `Rem` dividends across signs and magnitudes; `NaN` and `-NaN` among them.
fn rem_dividends() -> Vec<V> {
    let mut v: Vec<V> = [
        0.0,
        -0.0,
        0.5,
        -0.5,
        1.5,
        -1.5,
        7.9,
        -7.9,
        2147483647.5,
        -2147483648.5,
        4294967296.0,
        4294967297.5,
        1000000000000000.5,
        9007199254740991.0,
        9007199254740992.0,
        -9007199254740992.0,
        9007199254740994.0,
        -9007199254740994.0,
        18014398509481984.0,
        1e18,
        -1e18,
        9223372036854775808.0,
        1e19,
        -1e19,
        1e300,
        -1e300,
        f64::NAN,
        f64::INFINITY,
        f64::NEG_INFINITY,
    ]
    .into_iter()
    .map(V::D)
    .collect();
    v.push(V::DBits(NEG_NAN));
    v
}

/// Strings for the Conv-from-String sweep.
fn conversion_strings() -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    // Plain numbers and signs.
    for s in [
        "0", "1", "-1", "+1", "12", "-12", "+12", "007", "-007", "1.5", "-1.5", "+1.5", ".5",
        "-.5", "+.5", "5.", "-5.", ".", "-.", "+", "-", "++1", "+-1", "-+1", "--1", "+ 1", "- 1",
        "-0", "-0.0", "0.0", "00012", "1.5.5", "1..5", "1,5", "1_000",
    ] {
        out.push(s.to_owned());
    }
    // White space of every kind, before and after.
    for (name, c) in [
        ("sp", ' '),
        ("tab", '\t'),
        ("lf", '\n'),
        ("vt", '\u{b}'),
        ("ff", '\u{c}'),
        ("cr", '\r'),
        ("nbsp", '\u{a0}'),
        ("u2000", '\u{2000}'),
        ("u2003", '\u{2003}'),
        ("u3000", '\u{3000}'),
        ("zwsp", '\u{200b}'),
        ("nel", '\u{85}'),
        ("bom", '\u{feff}'),
    ] {
        let _ = name;
        out.push(format!("{c}12"));
        out.push(format!("12{c}"));
        out.push(format!("{c}{c}-3.5{c}"));
    }
    out.push("1 2".to_owned());
    out.push("  \t\n 7".to_owned());
    out.push("   ".to_owned());
    // Exponents.
    for s in [
        "1e3",
        "1E3",
        "1e+3",
        "1e-3",
        "1e0003",
        "1e",
        "1e+",
        "1e-",
        "1.e3",
        ".e3",
        "1e3.5",
        "1e3e3",
        "e3",
        "1e400",
        "-1e400",
        "1e-400",
        "1e308",
        "1.7976931348623157e308",
        "5e-324",
        "2.2250738585072014e-308",
        "1d3",
        "1f",
        "1.5f",
        "1.5l",
        "0e0",
        "1e1000000000000",
    ] {
        out.push(s.to_owned());
    }
    // Radix prefixes.
    for s in [
        "0x10",
        "0X10",
        "-0x10",
        "+0x10",
        "0x",
        "0xg",
        "0x1g",
        "0x1p3",
        "0x1.8",
        "0x.8",
        "0x1.8p1",
        "0xFFFFFFFF",
        "0xFFFFFFFFFF",
        "0xFFFFFFFFFFFFFFFFFF",
        "0x7FFFFFFF",
        "0x80000000",
        "$10",
        "$FF",
        "$",
        "-$FF",
        "#FF",
        "&H10",
        "010",
        "0o10",
        "0O10",
        "09",
        "0b101",
        "0B101",
        "0b",
        "0b2",
        "0x 10",
        " 0x10",
        "0x10 ",
    ] {
        out.push(s.to_owned());
    }
    // inf / nan spellings.
    for s in [
        "inf",
        "Inf",
        "INF",
        "-inf",
        "+inf",
        "infinity",
        "Infinity",
        "INFINITY",
        "-infinity",
        "infin",
        "nan",
        "NaN",
        "NAN",
        "-nan",
        "+nan",
        "nan(0x1)",
        "nan()",
        "1.#INF",
        "1.#QNAN",
        "1.#IND",
        "-1.#INF",
        "nane",
        "infx",
        "i",
        "n",
    ] {
        out.push(s.to_owned());
    }
    // Integers around the 32 and 64 bit limits.
    for s in [
        "2147483646",
        "2147483647",
        "2147483648",
        "2147483649",
        "-2147483647",
        "-2147483648",
        "-2147483649",
        "4294967295",
        "4294967296",
        "4294967297",
        "9223372036854775806",
        "9223372036854775807",
        "9223372036854775808",
        "-9223372036854775808",
        "-9223372036854775809",
        "18446744073709551615",
        "18446744073709551616",
        "2147483647.9",
        "-2147483648.9",
        "2147483648.5",
    ] {
        out.push(s.to_owned());
    }
    // Very long digit strings and long fractions.
    out.push("1".repeat(20));
    out.push("1".repeat(40));
    out.push("9".repeat(400));
    out.push(format!("{}1", "0".repeat(50)));
    out.push(format!("1{}", "0".repeat(30)));
    out.push(format!("0.{}1", "0".repeat(50)));
    out.push(format!("{}.{}", "1".repeat(30), "1".repeat(30)));
    out.push(format!("{}e-300", "1".repeat(40)));
    out.push("0.30000000000000004".to_owned());
    out.push("0.1".to_owned());
    out.push("123456789012345678".to_owned());
    out.push("4.9e-324".to_owned());
    // Text.
    for s in [
        "", " ", "abc", "1abc", "abc1", "12abc", "12 abc", "a12", "1a2", "true", "false", "-abc",
        "one", "\"1\"", "'1'", "(1)", "[1]", "1;", "1:2", "1/2", "1*2", "1+2", "1-2", "--",
    ] {
        out.push(s.to_owned());
    }
    // Unicode digits and look-alikes.
    for s in [
        "\u{661}\u{662}\u{663}",
        "\u{ff11}\u{ff12}\u{ff13}",
        "\u{b2}",
        "\u{bd}",
        "\u{2460}",
        "\u{96f}",
        "\u{e51}",
        "1\u{661}",
        "\u{661}1",
        "\u{2212}5",
        "\u{ff0b}5",
        "1\u{ff0e}5",
        "1\u{66b}5",
        "\u{6f1}",
        "\u{1d7d9}",
        "1\u{301}",
        "\u{4e00}",
    ] {
        out.push(s.to_owned());
    }
    out
}

/// Strings for Conv String to Bool.
fn bool_strings() -> Vec<String> {
    let mut out: Vec<String> = [
        "1",
        "0",
        "-1",
        "2",
        "10",
        "0.5",
        "0.6",
        "0.51",
        "0.49",
        "1.0",
        "1.5",
        "0.0",
        "-0.0",
        "true",
        "false",
        "TRUE",
        "True",
        "t",
        "T",
        "yes",
        "no",
        "y",
        "a",
        "abc",
        "x1",
        "1x",
        "  1",
        "1  ",
        "true1",
        "1e5",
        "1e-5",
        "0x1",
        "0x10",
        ".5",
        ".51",
        "+1",
        "+0.6",
        "-0.6",
        "",
        " ",
        "nan",
        "inf",
        "12abc",
        "\u{ff11}",
        "\u{661}",
        "00001",
        "0.0000001",
        "100000000000",
        "-100",
        "\"1\"",
        "on",
        "off",
        "null",
        "undefined",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();
    out.push("1".repeat(40));
    out
}

/// Real values for Conv Double to String.
fn to_string_values() -> Vec<V> {
    let mut v: Vec<V> = [
        f64::NEG_INFINITY,
        f64::INFINITY,
        -0.0,
        0.0,
        f64::NAN,
        0.5e-5,
        0.5,
        1.5,
        2.5,
        3.5,
        0.125,
        0.375,
        100000.5,
        100001.5,
        100002.5,
        100003.5,
        1234565.0,
        1234575.0,
        -1234565.0,
        999999.5,
        9999995.0,
        99999.95,
        0.00099999950,
        1e-5,
        9.999995e-5,
        9.99999e-5,
        0.0001,
        0.00012345649,
        0.000123456500001,
        123456.0,
        1234567.0,
        1e5,
        1e6,
        999999.0,
        1e100,
        -1e-100,
        5e-324,
        1.7976931348623157e308,
        9223372036854775808.0,
        0.1,
        0.2,
        0.30000000000000004,
        1.0 / 3.0,
        2.0 / 3.0,
        123456789.0,
        1e15,
        1e16,
        12345.65,
        1.000005,
        1.0000005,
        1.0000015,
        1.00000250,
        0.5000005,
    ]
    .into_iter()
    .map(V::D)
    .collect();
    v.push(V::DBits(NEG_NAN));
    v.push(V::DBits(0x7FF8_0000_0000_0001));
    v.push(V::DBits(0x7FF0_0000_0000_0001));
    v.push(V::DBits(0xFFF0_0000_0000_0001));
    v
}

/// The points the translation follows beyond the first probes: `Rem` dividends, NaN and
/// infinity comparisons, a wide String conversion sweep, String to Bool and the spelling of
/// Real to String. Ids start `remx`, `cmpx`, `convsx`, `convbx`, `tostrx`.
pub fn speculation_cases() -> Vec<Case> {
    use Opcode as O;
    let mut out = Vec::new();

    // Rem: dividends against divisors of magnitude at least 1.
    let divisors_d: Vec<f64> = vec![
        1.0,
        -1.0,
        2.0,
        -2.0,
        3.0,
        7.5,
        -7.5,
        10.0,
        1.9,
        2147483647.0,
        2147483648.0,
        -2147483648.0,
        4294967296.0,
        9007199254740992.0,
        1e18,
    ];
    for a in rem_dividends() {
        for &c in &divisors_d {
            out.push(bin("remx", O::Rem, a.clone(), V::D(c), false, None));
        }
        for c in [1, -1, 3, -7] {
            out.push(bin("remx", O::Rem, a.clone(), V::I(c), false, None));
        }
        for c in [1.0, -1.0, 3.0, 7.5, 4294967296.0] {
            out.push(bin("remx", O::Rem, a.clone(), V::D(c), true, None));
        }
    }
    for (a, c) in [
        (V::I(i32::MIN), V::I(-1)),
        (V::I(i32::MIN), V::I(1)),
        (V::I(i32::MAX), V::I(-1)),
        (V::I(-7), V::I(-2)),
        (V::I(-7), V::D(2.0)),
        (V::I(i32::MIN), V::D(-1.0)),
        (V::L(i64::MIN), V::L(-1)),
        (V::L(i64::MIN), V::L(1)),
        (V::L(i64::MAX), V::L(-1)),
        (V::L(-9223372036854775807), V::L(2)),
        (V::L(7), V::L(-2)),
        (V::L(i64::MIN), V::I(-1)),
        (V::I(i32::MIN), V::L(-1)),
    ] {
        out.push(bin("remx", O::Rem, a.clone(), c.clone(), false, None));
        out.push(bin("remx", O::Rem, a, c, true, None));
    }

    // Comparisons of NaN and infinity.
    let specials = [
        V::D(f64::NAN),
        V::DBits(NEG_NAN),
        V::D(f64::INFINITY),
        V::D(f64::NEG_INFINITY),
        V::D(1.0),
        V::D(0.0),
        V::D(-0.0),
    ];
    use ComparisonKind as K;
    let kinds = [
        K::Equal,
        K::NotEqual,
        K::Less,
        K::LessEqual,
        K::GreaterEqual,
        K::Greater,
    ];
    for kind in kinds {
        for a in &specials {
            for b in &specials {
                out.push(cmp("cmpx", kind, a.clone(), b.clone(), false));
                out.push(cmp("cmpx", kind, a.clone(), b.clone(), true));
            }
        }
        for (a, b) in [
            (V::D(f64::NAN), V::I(1)),
            (V::I(1), V::D(f64::NAN)),
            (V::D(f64::INFINITY), V::I(1)),
            (V::L(1), V::D(f64::INFINITY)),
            (V::D(f64::NAN), V::L(1)),
        ] {
            out.push(cmp("cmpx", kind, a, b, false));
        }
    }

    // Conv String to Double and Int32.
    for (i, s) in conversion_strings().into_iter().enumerate() {
        for to in [T::Double, T::Int32] {
            out.push(conv("convsx", V::Str(s.clone()), to, false));
            if i % 4 == 0 {
                out.push(conv("convsx", V::Str(s.clone()), to, true));
            }
        }
    }
    // Conv String to Bool.
    for s in bool_strings() {
        out.push(conv("convbx", V::Str(s.clone()), T::Bool, false));
        out.push(conv("convbx", V::Str(s), T::Bool, true));
    }
    // Conv Double to String, values written with a 5 as the seventh significant digit, whose
    // double is on one side or the other of the decimal tie.
    for v in tie_values() {
        out.push(conv("tostrt", v, T::String, false));
    }
    // Conv Double to String.
    for v in to_string_values() {
        out.push(conv("tostrx", v.clone(), T::String, false));
        out.push(conv("tostrx", v, T::String, true));
    }
    for c in &mut out {
        if c.id.starts_with("convsx") && c.result == T::Double {
            c.readback = Readback::G;
        }
    }
    out
}

/// Decimal numbers with seven significant digits ending in 5, at several magnitudes and signs:
/// `d.dddd d5` up to `ddddd.d5` and `0.d..5`, so that rounding to six digits decides a tie in
/// decimal that the double is slightly above, slightly below or exactly on.
fn tie_values() -> Vec<V> {
    let prefixes = [
        "123456", "123455", "999999", "100000", "654321", "246802", "135791", "500000", "999995",
        "314159", "271828", "777777",
    ];
    let mut out = Vec::new();
    for p in prefixes {
        for point in 1..=6usize {
            let text = format!("{}.{}5", &p[..point], &p[point..]);
            out.push(V::D(text.parse().expect("a decimal")));
        }
        for text in [
            format!("0.000{p}5"),
            format!("{p}50"),
            format!("{p}500"),
            format!("0.{p}5"),
        ] {
            out.push(V::D(text.parse().expect("a decimal")));
        }
    }
    for v in [
        -12345.65, -0.1234565, -999999.5, 0.15, 0.25, 0.35, 2.675, 1.005,
    ] {
        out.push(V::D(v));
    }
    out
}

// ---------------------------------------------------------------------------
// Characters that are not ASCII in a String conversion (`nonascii` rows)
// ---------------------------------------------------------------------------

/// A group of characters of one kind, for the report, and whether the full set of positions is
/// probed for it (the characters a number reader could treat specially: white space, signs,
/// digits, points, exponent letters, format controls).
struct Group {
    name: &'static str,
    full: bool,
    units: Vec<Vec<u8>>,
}

fn utf8(cp: u32) -> Vec<u8> {
    char::from_u32(cp)
        .unwrap_or_else(|| panic!("U+{cp:04X} is not a scalar value"))
        .to_string()
        .into_bytes()
}

fn chars(name: &'static str, full: bool, cps: &[u32]) -> Group {
    Group {
        name,
        full,
        units: cps.iter().map(|&c| utf8(c)).collect(),
    }
}

fn range(a: u32, b: u32) -> Vec<u32> {
    (a..=b).collect()
}

/// The strings of the non-ASCII sweep: every byte 0x80 to 0xFF on its own (invalid UTF-8 for
/// 0x80 to 0xC1 and 0xF5 to 0xFF, a truncated sequence for a lead byte), every lead byte with
/// valid continuation bytes, invalid sequences, and code points of every general category and
/// of every UTF-8 length.
fn non_ascii_groups() -> Vec<Group> {
    let mut g = Vec::new();
    g.push(Group {
        name: "byte",
        full: true,
        units: (0x80..=0xFFu8).map(|b| vec![b]).collect(),
    });
    // A lead byte with valid continuation bytes: the 2-, 3- and 4-byte forms.
    let mut leads = Vec::new();
    for l in 0xC2..=0xDFu8 {
        leads.push(vec![l, 0x80]);
    }
    leads.push(vec![0xE0, 0xA0, 0x80]);
    for l in 0xE1..=0xEFu8 {
        leads.push(vec![l, 0x80, 0x80]);
    }
    leads.push(vec![0xF0, 0x90, 0x80, 0x80]);
    for l in 0xF1..=0xF4u8 {
        leads.push(vec![l, 0x80, 0x80, 0x80]);
    }
    g.push(Group {
        name: "lead",
        full: true,
        units: leads,
    });
    g.push(Group {
        name: "invalid",
        full: true,
        units: vec![
            // Truncated.
            vec![0xE2, 0x80],
            vec![0xF0, 0x9F, 0x98],
            // Continuation bytes only.
            vec![0x80, 0x80],
            vec![0xBF, 0xBF],
            // Overlong forms, of non-ASCII and of ASCII characters.
            vec![0xC0, 0x80],
            vec![0xC0, 0xAF],
            vec![0xC1, 0xBF],
            vec![0xE0, 0x80, 0x80],
            vec![0xF0, 0x80, 0x80, 0x80],
            vec![0xC0, 0xB1],
            vec![0xC0, 0xB0],
            vec![0xC0, 0xAD],
            vec![0xC0, 0xAB],
            vec![0xC0, 0xAE],
            vec![0xC0, 0xA0],
            vec![0xC1, 0xA5],
            vec![0xE0, 0x80, 0xB1],
            vec![0xF0, 0x80, 0x80, 0xB1],
            // Surrogates and values above U+10FFFF.
            vec![0xED, 0xA0, 0x80],
            vec![0xED, 0xBF, 0xBF],
            vec![0xF4, 0x90, 0x80, 0x80],
            vec![0xF5, 0x80, 0x80, 0x80],
            vec![0xF7, 0xBF, 0xBF, 0xBF],
            // The 5- and 6-byte forms of the original UTF-8.
            vec![0xF8, 0x88, 0x80, 0x80, 0x80],
            vec![0xFC, 0x84, 0x80, 0x80, 0x80, 0x80],
        ],
    });
    // Code points by general category.
    g.push(chars(
        "Cc",
        true,
        &[0x00, 0x01, 0x1F, 0x7F, 0x80, 0x85, 0x8D, 0x9F],
    ));
    let mut zs = vec![0xA0, 0x1680];
    zs.extend(range(0x2000, 0x200A));
    zs.extend([0x202F, 0x205F, 0x3000]);
    g.push(chars("Zs", true, &zs));
    g.push(chars("Zl", true, &[0x2028]));
    g.push(chars("Zp", true, &[0x2029]));
    let mut cf = vec![0xAD, 0x600, 0x61C, 0x6DD, 0x70F, 0x180E];
    cf.extend(range(0x200B, 0x200F));
    cf.extend(range(0x202A, 0x202E));
    cf.extend(range(0x2060, 0x2064));
    cf.extend(range(0x2066, 0x2069));
    cf.extend([0xFEFF, 0xFFF9, 0xFFFB, 0x110BD, 0x1D173, 0xE0001, 0xE0020]);
    g.push(chars("Cf", true, &cf));
    g.push(chars(
        "Nd",
        true,
        &[
            0x660, 0x669, 0x6F0, 0x7C0, 0x966, 0x9E6, 0xE50, 0xF20, 0x1040, 0x17E0, 0x1810, 0xFF10,
            0xFF11, 0xFF19, 0x1D7CE, 0x1D7FF, 0x104A0, 0x11066, 0x1E950,
        ],
    ));
    g.push(chars(
        "No",
        true,
        &[
            0xB2, 0xB3, 0xB9, 0xBC, 0xBD, 0x2070, 0x2074, 0x2080, 0x2189, 0x2460, 0x2776, 0x3220,
            0x10107, 0x1F100,
        ],
    ));
    g.push(chars(
        "Nl",
        true,
        &[0x16EE, 0x2160, 0x2169, 0x3007, 0x3021, 0x10140],
    ));
    // Signs and points: Pd, Sm, Po and So characters a reader could take for `+`, `-`, `.`.
    g.push(chars(
        "sign",
        true,
        &[
            0xB1, 0x207A, 0x207B, 0x208A, 0x208B, 0x2212, 0x2213, 0x2795, 0x2796, 0xFF0B, 0xFF0D,
            0xFE62, 0xFE63, 0x2010, 0x2011, 0x2012, 0x2013, 0x2014, 0x2015, 0x58A, 0xFE58, 0x1428,
            0x2043,
        ],
    ));
    g.push(chars(
        "point",
        true,
        &[
            0xB7, 0x66B, 0x66C, 0x2024, 0x2026, 0x3002, 0xFF0E, 0xFF0C, 0xFE52, 0x2219, 0x22C5,
        ],
    ));
    // Letters that could be read as the letters of a number (`e`, `x`, `d`, `i`, `n`, `f`, `t`).
    g.push(chars(
        "letter",
        true,
        &[
            0xFF25, 0xFF45, 0x212F, 0x2147, 0xFF58, 0xFF24, 0xFF44, 0xFF49, 0xFF4E, 0xFF46, 0xFF54,
            0x131, 0x130, 0x17F, 0x212A, 0x1D41E, 0x1D452, 0x221E,
        ],
    ));
    // The other categories, one to a few representatives each, with 2-, 3- and 4-byte forms.
    let rest: &[(&'static str, &[u32])] = &[
        ("Lu", &[0xC9, 0x391, 0x410, 0x1E9E, 0x1D400]),
        ("Ll", &[0xE9, 0x3B1, 0x430, 0x1D41A]),
        ("Lt", &[0x1C5, 0x1F88]),
        ("Lm", &[0x2B0, 0x2C6, 0x3005, 0xFF9E]),
        (
            "Lo",
            &[0x5D0, 0x627, 0xE01, 0x1100, 0x3042, 0x4E00, 0xAC00, 0x20000],
        ),
        ("Mn", &[0x300, 0x301, 0x64B, 0x93C, 0xFE00, 0xE0100]),
        ("Mc", &[0x903, 0x9BE]),
        ("Me", &[0x488, 0x20DD]),
        ("Pc", &[0x203F, 0x2040, 0xFF3F]),
        ("Ps", &[0x2045, 0x300C, 0xFF08]),
        ("Pe", &[0x2046, 0x300D, 0xFF09]),
        ("Pi", &[0xAB, 0x2018, 0x201C]),
        ("Pf", &[0xBB, 0x2019, 0x201D]),
        ("Po", &[0xA1, 0x2022, 0x3001, 0xFF1A]),
        ("Sm", &[0xD7, 0xF7, 0x2044, 0x2211, 0x2260, 0xFF1C]),
        ("Sc", &[0xA2, 0x20AC, 0xFF04]),
        ("Sk", &[0xA8, 0xFF3E, 0x1F3FB]),
        ("So", &[0xA9, 0x2603, 0x3004, 0x1F600, 0x1F4A9]),
        ("Co", &[0xE000, 0xF8FF, 0xF0000, 0x10FFFD]),
        (
            "Cn",
            &[0x378, 0xFFFE, 0xFFFF, 0x1FFFE, 0x2FFFF, 0xE0080, 0x10FFFF],
        ),
        ("other", &[0xFFFC, 0xFFFD]),
    ];
    for (name, cps) in rest {
        g.push(chars(name, false, cps));
    }
    g
}

fn cat(parts: &[&[u8]]) -> Vec<u8> {
    parts.concat()
}

/// A string probe value of `bytes`: a `Str` when they are UTF-8, a `Raw` when they are not.
fn text_of(bytes: Vec<u8>) -> V {
    match String::from_utf8(bytes) {
        Ok(s) => V::Str(s),
        Err(e) => V::Raw(e.into_bytes()),
    }
}

/// How much of the sweep to run. A bytecode 17 runner raises an error for most of these strings
/// and every error costs a restart of the runner, so `Reduced` leaves out the positions after a
/// sign, at a fraction and at an exponent, the Bool conversions, and the Int32 conversions of the
/// bytes and the byte sequences; the other runners run `Full`.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Profile {
    Full,
    Reduced,
    /// Only the ASCII prefixes of the strings of `Full`: the part before the first byte of 128 or
    /// more (or the first NUL), which is what a reader that stops there sees.
    Prefixes,
    /// Only the Bool conversions of `X12`, `12X` and `1X2`, for every character: what a
    /// bytecode 17 runner reads as a number is converted to Bool too.
    Bools,
}

/// Every non-ASCII character of `non_ascii_groups` in leading, embedded and trailing position
/// around a valid number, converted to Double and Int32 (`atoi`); for the groups a number
/// reader could treat specially also after a sign, at a fraction, at an exponent, and converted
/// to Bool. Ids start with `nonascii`.
pub fn non_ascii_cases(profile: Profile) -> Vec<Case> {
    if profile == Profile::Prefixes {
        return non_ascii_prefixes();
    }
    if profile == Profile::Bools {
        let mut out = Vec::new();
        for group in non_ascii_groups() {
            for x in &group.units {
                let x = x.as_slice();
                for b in [cat(&[x, b"12"]), cat(&[b"12", x]), cat(&[b"1", x, b"2"])] {
                    let mut c = conv("nonascii", text_of(b), T::Bool, false);
                    if out.iter().any(|o: &Case| o.id == c.id) {
                        continue;
                    }
                    c.what = format!("[{}] {}", group.name, c.what);
                    out.push(c);
                }
            }
        }
        out.extend(non_ascii_prefixes());
        return out;
    }
    let mut out = non_ascii_controls();
    out.extend(non_ascii_prefixes());
    for group in non_ascii_groups() {
        for x in &group.units {
            let x = x.as_slice();
            let mut numbers: Vec<Vec<u8>> =
                vec![cat(&[x, b"12"]), cat(&[b"12", x]), cat(&[b"1", x, b"2"])];
            let mut bools: Vec<Vec<u8>> = Vec::new();
            if group.full && profile == Profile::Full {
                numbers.extend([
                    cat(&[x, b"-12"]),
                    cat(&[b"-", x, b"12"]),
                    cat(&[b"1.", x, b"5"]),
                    cat(&[b"1e", x, b"3"]),
                    cat(&[b"1e-", x, b"3"]),
                    cat(&[b"0x", x, b"1"]),
                ]);
                bools.extend([
                    cat(&[x, b"true"]),
                    cat(&[b"true", x]),
                    cat(&[b"tr", x, b"ue"]),
                    cat(&[x, b"12"]),
                    cat(&[b"12", x]),
                    cat(&[b"1", x, b"2"]),
                ]);
            }
            let mut group_cases = Vec::new();
            for n in numbers {
                // The reduced profile converts to Double only for the bytes and the
                // sequences, whose every run costs a restart on a bytecode 17 runner.
                let reduced_double_only = profile == Profile::Reduced
                    && matches!(group.name, "byte" | "lead" | "invalid");
                for to in [T::Double, T::Int32] {
                    if reduced_double_only && to == T::Int32 {
                        continue;
                    }
                    group_cases.push(conv("nonascii", text_of(n.clone()), to, false));
                }
            }
            for b in bools {
                group_cases.push(conv("nonascii", text_of(b), T::Bool, false));
            }
            for mut c in group_cases {
                // The same string can be in two groups (U+FF0D is a sign and a dash).
                if out.iter().any(|o: &Case| o.id == c.id) {
                    continue;
                }
                c.what = format!("[{}] {}", group.name, c.what);
                if c.result == T::Double {
                    c.readback = Readback::G;
                }
                out.push(c);
            }
        }
    }
    out
}

/// Controls: the bytes of a string reach the runner as they were written into the string
/// table, and how the runner counts them (`string_length`, `ord`). Ids start with
/// `nonasciictl`.
fn non_ascii_controls() -> Vec<Case> {
    let strings: Vec<Vec<u8>> = vec![
        b"a".to_vec(),
        vec![0x80],
        vec![0xE9],
        vec![0xFF],
        vec![0xC3, 0xA9],
        vec![0xE2, 0x82, 0xAC],
        vec![0xF0, 0x9F, 0x98, 0x80],
        vec![0xC0, 0xB1],
        vec![0x31, 0xC3, 0xA9, 0x32],
    ];
    let mut out = Vec::new();
    for bytes in strings {
        let v = text_of(bytes);
        let mut length = v.push(true);
        length.push(I::Call("string_length", 1));
        out.push(Case {
            id: format!("nonasciictl.length {}", v.show()),
            what: format!("string_length of {}", v.show()),
            code: length,
            result: T::Variable,
            readback: Readback::None,
        });
        let mut ord = v.push(true);
        ord.push(I::Call("ord", 1));
        out.push(Case {
            id: format!("nonasciictl.ord {}", v.show()),
            what: format!("ord of {}", v.show()),
            code: ord,
            result: T::Variable,
            readback: Readback::None,
        });
    }
    out
}

/// The ASCII prefixes of the strings of the full sweep, converted the same ways: if a reader
/// stops at the first byte of 128 or more, a string and its prefix give the same answer.
fn non_ascii_prefixes() -> Vec<Case> {
    use std::collections::BTreeSet;
    let mut numbers = BTreeSet::new();
    let mut bools = BTreeSet::new();
    let prefix = |b: &[u8]| -> Vec<u8> {
        b.iter()
            .copied()
            .take_while(|&c| c != 0 && c < 0x80)
            .collect()
    };
    for group in non_ascii_groups() {
        for x in &group.units {
            let x = x.as_slice();
            for n in [
                cat(&[x, b"12"]),
                cat(&[b"12", x]),
                cat(&[b"1", x, b"2"]),
                cat(&[x, b"-12"]),
                cat(&[b"-", x, b"12"]),
                cat(&[b"1.", x, b"5"]),
                cat(&[b"1e", x, b"3"]),
                cat(&[b"1e-", x, b"3"]),
                cat(&[b"0x", x, b"1"]),
            ] {
                numbers.insert(prefix(&n));
            }
            for b in [
                cat(&[x, b"true"]),
                cat(&[b"true", x]),
                cat(&[b"tr", x, b"ue"]),
                cat(&[x, b"12"]),
                cat(&[b"12", x]),
                cat(&[b"1", x, b"2"]),
            ] {
                bools.insert(prefix(&b));
            }
        }
    }
    let mut out = Vec::new();
    for n in numbers {
        for to in [T::Double, T::Int32] {
            let mut c = conv("nonascii", text_of(n.clone()), to, false);
            c.what = format!("[prefix] {}", c.what);
            if to == T::Double {
                c.readback = Readback::G;
            }
            out.push(c);
        }
    }
    for b in bools {
        let mut c = conv("nonascii", text_of(b), T::Bool, false);
        c.what = format!("[prefix] {}", c.what);
        out.push(c);
    }
    out
}
