//! A file built from typed values alone has correct VARI/FUNC reference chains.
//!
//! The values name the instructions that mention each variable and function
//! (`VariableEntry::references`, `FunctionEntry::references`) and nothing else: the
//! operand words of those instructions in the CODE bytes are written as zero, and no
//! count, head or next-occurrence offset is computed by the test. `Form::to_bytes` must
//! recompute them as UndertaleModTool's `SerializeReferenceChain` does
//! (`UndertaleCode.cs:400-465`): the distance to the next occurrence in the low 27 bits,
//! the instruction's own `ReferenceType` in the top 5 bits, and in the last occurrence the
//! `NameStringID` instead of the distance (`:543-633`).

use datawin::bytecode::decode::{Instruction, Operand};
use datawin::bytecode::encode;
use datawin::bytecode::opcode::Opcode;
use datawin::bytecode::types::{DataType, VariableRef};
use datawin::chunk::{ChunkData, ChunkSlice};
use datawin::chunks::code::{Code, CodeBody, CodeEntry, CodeHeader, CodeRef};
use datawin::chunks::func::{Func, FuncBody, FunctionEntry};
use datawin::chunks::strg::Strg;
use datawin::chunks::vari::{Vari, VariBody, VariCounts, VariableEntry, VariableScope};
use datawin::context::ParseCx;
use datawin::form::Form;
use datawin::{Branch, BytecodeVersion, ChunkIndex, Error, FormatVersion, RuntimeVersion};

fn version(major: u32, minor: u32) -> FormatVersion {
    FormatVersion::new(
        BytecodeVersion(17),
        RuntimeVersion::new(major, minor, 0, 0),
        Branch::Post2022,
    )
}

fn ins(offset: usize, opcode: Opcode, type1: DataType, operand: Operand) -> Instruction {
    Instruction {
        offset,
        opcode,
        type1,
        type2: DataType::Double,
        operand,
    }
}

/// A variable operand with chain word zero and the given reference type bits.
fn var(ref_type: u8) -> Operand {
    Operand::Variable {
        var_ref: VariableRef {
            variable_id: 0,
            ref_type,
        },
        instance: -1,
    }
}

fn call(argc: u16) -> Operand {
    Operand::Call {
        function_id: 0,
        argc,
    }
}

fn at(entry: u32, offset: u32) -> CodeRef {
    CodeRef { entry, offset }
}

/// The strings, in order: their indices are the `NameStringID`s the chains end with.
const X: u32 = 1;
const Y: u32 = 2;
const F: u32 = 3;
const G: u32 = 4;
const H: u32 = 5;
/// The script asset a `break` reference to `h` names: what the last word of `h`'s chain
/// holds, not `h`'s string index.
const SCRIPT_H: u32 = 7;

fn strg() -> Strg {
    let mut s = Strg::new();
    for text in ["", "x", "y", "f", "g", "h", "gml_Script_a", "gml_Script_b"] {
        s.push(text);
    }
    s
}

/// Two root entries, every chained operand word zero.
///
/// ```text
/// entry 0 (36 bytes)             entry 1 (44 bytes)
///  0 push.v x                     0 push.v x  [type bits 0xA0]
///  8 push.v y  [type bits 0x80]   8 call g
/// 16 call f                      16 break pushref h
/// 24 pop.v x                     24 call f
/// 32 ret                         32 push.v y
///                                40 ret
/// ```
fn code() -> Code {
    let name_a = datawin::StringRef(6);
    let name_b = datawin::StringRef(7);
    let entry0 = encode::encode(&[
        ins(0, Opcode::Push, DataType::Variable, var(0)),
        ins(8, Opcode::Push, DataType::Variable, var(0x80)),
        ins(16, Opcode::Call, DataType::Int32, call(1)),
        ins(24, Opcode::Pop, DataType::Variable, var(0)),
        ins(32, Opcode::Ret, DataType::Double, Operand::None),
    ])
    .unwrap();
    let entry1 = encode::encode(&[
        ins(0, Opcode::Push, DataType::Variable, var(0xA0)),
        ins(8, Opcode::Call, DataType::Int32, call(0)),
        ins(
            16,
            Opcode::Break,
            DataType::Int32,
            Operand::Break {
                signal: (-11i16) as u16,
                extra: Some(0),
            },
        ),
        ins(24, Opcode::Call, DataType::Int32, call(2)),
        ins(32, Opcode::Push, DataType::Variable, var(0)),
        ins(40, Opcode::Ret, DataType::Double, Operand::None),
    ])
    .unwrap();
    assert_eq!((entry0.len(), entry1.len()), (36, 44));
    let header = Some(CodeHeader {
        locals_count: 0,
        args_count: 0,
        weird_local_flag: false,
        offset: 0,
    });
    Code {
        entries: Some(vec![
            CodeEntry {
                name: name_a,
                header,
                body: CodeBody::Root(entry0),
            },
            CodeEntry {
                name: name_b,
                header,
                body: CodeBody::Root(entry1),
            },
        ]),
    }
}

fn vari() -> Vari {
    let entry = |name: u32, references: Vec<CodeRef>| VariableEntry {
        name: datawin::StringRef(name),
        scope: Some(VariableScope {
            instance_type: -1,
            var_id: name as i32,
        }),
        references,
        name_string_id: None,
    };
    Vari {
        body: Some(VariBody {
            counts: Some(VariCounts {
                instance_var_count: 2,
                instance_var_count_max: 2,
                max_local_var_count: 0,
            }),
            variables: vec![
                entry(X, vec![at(0, 0), at(0, 24), at(1, 0)]),
                entry(Y, vec![at(0, 8), at(1, 32)]),
            ],
        }),
    }
}

fn func() -> Func {
    let entry = |name: u32, references: Vec<CodeRef>, name_string_id| FunctionEntry {
        name: datawin::StringRef(name),
        references,
        name_string_id,
    };
    Func {
        body: Some(FuncBody {
            functions: vec![
                entry(F, vec![at(0, 16), at(1, 24)], None),
                entry(G, vec![at(1, 8)], None),
                // A script reference: its last word is the script's asset id.
                entry(H, vec![at(1, 16)], Some(SCRIPT_H)),
            ],
            code_locals: vec![],
        }),
    }
}

fn build(v: FormatVersion) -> Vec<u8> {
    let mut form = Form::new(v);
    form.push(strg());
    form.push(code());
    form.push(vari());
    form.push(func());
    form.to_bytes().unwrap()
}

fn slice_of(index: &ChunkIndex, magic: &[u8; 4]) -> ChunkSlice {
    let e = index.find(magic).unwrap();
    ChunkSlice {
        start: e.data_offset(),
        end: e.data_offset() + e.size,
    }
}

/// The operand word that follows the instruction at `offset` of entry `entry`.
fn operand_word(code: &Code, entry: usize, offset: usize) -> u32 {
    let CodeBody::Root(bytes) = &code.entries()[entry].body else {
        panic!("entry {entry} is not a root");
    };
    u32::from_le_bytes(bytes[offset + 4..offset + 8].try_into().unwrap())
}

/// The distance between two instructions: entry 0 is 36 bytes long and entry 1's blob
/// follows it directly.
const ENTRY0_LEN: u32 = 36;

fn check_words(code: &Code, script_asset: u32) {
    let w = |entry, offset| operand_word(code, entry, offset);
    // x: e0@0 -> e0@24 -> e1@0 (last). The last push has type bits 0xA0.
    assert_eq!(w(0, 0), 24);
    assert_eq!(w(0, 24), ENTRY0_LEN - 24);
    assert_eq!(w(1, 0), X | (0xA0 << 24));
    // y: e0@8 -> e1@32 (last). The first push has type bits 0x80, which stay.
    assert_eq!(w(0, 8), (ENTRY0_LEN - 8 + 32) | (0x80 << 24));
    assert_eq!(w(1, 32), Y);
    // f: e0@16 -> e1@24 (last).
    assert_eq!(w(0, 16), ENTRY0_LEN - 16 + 24);
    assert_eq!(w(1, 24), F);
    // g: e1@8 only.
    assert_eq!(w(1, 8), G);
    // h: e1@16 only, a `break`: the script asset id and the script asset type.
    assert_eq!(w(1, 16), SCRIPT_H | (script_asset << 24));
}

#[test]
fn chains_are_computed_for_a_file_built_from_typed_values() {
    // 2024.4 renumbered the asset types: a script is 5 from then on, 6 before
    // (`AdaptAssetTypeId`, UndertaleCode.cs:1317-1366).
    for (v, script_asset) in [(version(2024, 4), 5), (version(2023, 8), 6)] {
        let file = build(v);
        let index = ChunkIndex::parse(&file).unwrap();
        let cx = ParseCx::new(&file, &index, v);

        // The CODE bytes now hold the chain.
        let code = Code::parse(&cx, slice_of(&index, b"CODE")).unwrap();
        check_words(&code, script_asset);

        // The heads and counts parse back to the values that were put in, which is
        // `ParseReferenceChain` walking the words above.
        assert_eq!(Vari::parse(&cx, slice_of(&index, b"VARI")).unwrap(), vari());
        assert_eq!(Func::parse(&cx, slice_of(&index, b"FUNC")).unwrap(), func());

        // And the occurrence counts and heads on disk are the lengths and first elements.
        let vari_at = slice_of(&index, b"VARI").start;
        let word = |at: usize| u32::from_le_bytes(file[at..at + 4].try_into().unwrap());
        // Header (12), then x: name, type, id, occurrences, first address.
        assert_eq!(word(vari_at + 12 + 12), 3);
        assert_eq!(word(vari_at + 12 + 32), 2);
        let first_x = word(vari_at + 12 + 16);
        assert_eq!(
            cx.code_ref(first_x).unwrap(),
            at(0, 0),
            "x's head is the first push"
        );

        // Writing what was parsed gives the same bytes: the chains are stable.
        let mut again = Form::new(v);
        again.push(strg());
        again.push(Code::parse(&cx, slice_of(&index, b"CODE")).unwrap());
        again.push(Vari::parse(&cx, slice_of(&index, b"VARI")).unwrap());
        again.push(Func::parse(&cx, slice_of(&index, b"FUNC")).unwrap());
        assert_eq!(again.to_bytes().unwrap(), file);
    }
}

/// The chain words are derived from the references, so moving an instruction moves the
/// distances without the caller touching a word.
#[test]
fn growing_an_entry_changes_the_distances() {
    let v = version(2024, 4);
    let mut form = Form::new(v);
    form.push(strg());
    let mut c = code();
    let CodeBody::Root(bytes) = &mut c.entries.as_mut().unwrap()[0].body else {
        unreachable!()
    };
    // A `popz.v` after the `ret`, 4 bytes.
    bytes.extend_from_slice(&0x9E05_0000u32.to_le_bytes());
    form.push(c);
    form.push(vari());
    form.push(func());
    let file = form.to_bytes().unwrap();
    let index = ChunkIndex::parse(&file).unwrap();
    let cx = ParseCx::new(&file, &index, v);
    let code = Code::parse(&cx, slice_of(&index, b"CODE")).unwrap();
    // e0@24 -> e1@0 is now 40 - 24.
    assert_eq!(operand_word(&code, 0, 24), 40 - 24);
    assert_eq!(operand_word(&code, 0, 8), (40 - 8 + 32) | (0x80 << 24));
    assert_eq!(operand_word(&code, 0, 16), 40 - 16 + 24);
    assert_eq!(Vari::parse(&cx, slice_of(&index, b"VARI")).unwrap(), vari());
}

/// What the writer cannot make into a chain it refuses, instead of writing a file that
/// UndertaleModTool would not read back the same.
#[test]
fn unusable_references_are_refused() {
    let v = version(2024, 4);
    let build = |vari: Vari, func: Func| {
        let mut form = Form::new(v);
        form.push(strg());
        form.push(code());
        form.push(vari);
        form.push(func);
        form.to_bytes()
    };
    let text = |r: Result<Vec<u8>, Error>| r.unwrap_err().to_string();
    let with_x = |references: Vec<CodeRef>| {
        let mut vari = vari();
        vari.body.as_mut().unwrap().variables[0].references = references;
        vari
    };

    // Out of code order.
    let t = text(build(with_x(vec![at(1, 0), at(0, 0)]), func()));
    assert!(t.contains("is not after"), "{t}");
    // Not an instruction start (inside the first push.v).
    let t = text(build(with_x(vec![at(0, 4)]), func()));
    assert!(t.contains("not the start of an instruction"), "{t}");
    // An instruction this crate does not chain through (the ret).
    let t = text(build(with_x(vec![at(0, 32)]), func()));
    assert!(t.contains("unsourced restriction"), "{t}");
    // An instruction that both a variable and a function claim.
    let mut func_claims = func();
    func_claims.body.as_mut().unwrap().functions[1].references = vec![at(0, 0)];
    let t = text(build(vari(), func_claims));
    assert!(t.contains("both reference"), "{t}");
    // An entry that has no bytes.
    let t = text(build(with_x(vec![at(5, 0)]), func()));
    assert!(t.contains("never defined"), "{t}");
    // A `name_string_id` for an owner nothing references.
    let mut orphan = vari();
    orphan.body.as_mut().unwrap().variables[0].references = vec![];
    orphan.body.as_mut().unwrap().variables[0].name_string_id = Some(1);
    let t = text(build(orphan, func()));
    assert!(t.contains("nothing on disk holds it"), "{t}");
}
