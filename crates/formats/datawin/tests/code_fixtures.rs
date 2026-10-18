//! Hand-built fixtures for the CODE, VARI and FUNC chunks.
//!
//! Every golden byte sequence below was derived by hand from UndertaleModTool's
//! layout (cited in `src/chunks/{code,vari,func}.rs`), not produced by this crate's
//! serializer. The files have a STRG chunk first, laid out by `FormWriter`:
//!
//! ```text
//! offset  16  STRG content: u32 count = 4
//!         20  u32 pointers[4]
//!         36  "a"    entry (u32 len, bytes, NUL), characters at 40
//!         44  "bb"   characters at 48
//!         52  "ccc"  characters at 56
//!         60  "dddd" characters at 64
//!         ..  zero padding to 0x80 (UndertaleChunkSTRG, UndertaleChunks.cs:1967-1972)
//!        128  next chunk header, so its content starts at 136
//! ```
//!
//! The strings are referenced as StringRef(0..4) = pointers 40, 48, 56, 64. The chunk
//! under test starts at 136, which fixes every absolute pointer in the goldens.
//! Where a probe reads absolute alignment, the chunks are laid out by hand.

use datawin::chunk::{ChunkData, ChunkSlice};
use datawin::chunks::code::{Code, CodeBody, CodeEntry, CodeHeader, CodeRef};
use datawin::chunks::func::{CodeLocals, Func, FuncBody, FunctionEntry, LocalVar};
use datawin::chunks::strg::Strg;
use datawin::chunks::vari::{Vari, VariBody, VariCounts, VariableEntry, VariableScope};
use datawin::context::ParseCx;
use datawin::writer::{assemble_form, FormWriter, OutputChunk};
use datawin::{
    Branch, BytecodeVersion, ChunkIndex, Error, FormatVersion, RuntimeVersion, StringRef,
};

const A: StringRef = StringRef(0);
const BB: StringRef = StringRef(1);
const CCC: StringRef = StringRef(2);
const DDDD: StringRef = StringRef(3);

/// Character-data addresses of the four strings in the STRG chunk described above.
const P_A: u32 = 40;
const P_BB: u32 = 48;
const P_CCC: u32 = 56;
const P_DDDD: u32 = 64;

/// Absolute start of the content of the chunk after STRG.
const C: u32 = 136;

fn version(bytecode: u8, runtime: (u32, u32, u32, u32)) -> FormatVersion {
    FormatVersion::new(
        BytecodeVersion(bytecode),
        RuntimeVersion::new(runtime.0, runtime.1, runtime.2, runtime.3),
        Branch::Pre2022,
    )
}

/// Bytecode 14 (GMS1 era).
fn v14() -> FormatVersion {
    version(14, (1, 0, 0, 0))
}
/// Bytecode 15 (GMS 1.4).
fn v15() -> FormatVersion {
    version(15, (1, 0, 0, 0))
}
/// Bytecode 16 (GMS 1.4.9999), before 2.3.
fn v16() -> FormatVersion {
    version(16, (1, 0, 0, 9999))
}
/// Bytecode 17, GMS 2.3.
fn v17_2_3() -> FormatVersion {
    version(17, (2, 3, 0, 0))
}
/// Bytecode 17, 2024.8: no code locals.
fn v17_2024_8() -> FormatVersion {
    version(17, (2024, 8, 0, 0))
}

fn strg() -> Strg {
    let mut s = Strg::new();
    assert_eq!(s.push("a"), A);
    assert_eq!(s.push("bb"), BB);
    assert_eq!(s.push("ccc"), CCC);
    assert_eq!(s.push("dddd"), DDDD);
    s
}

/// Little-endian bytes of `words`.
fn words(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|w| w.to_le_bytes()).collect()
}

/// The two's complement word of a negative or positive i32.
fn neg(v: i32) -> u32 {
    v as u32
}

/// STRG content as `FormWriter` lays it out, for building files by hand.
fn strg_content() -> Vec<u8> {
    let mut w = FormWriter::new(v15(), 1);
    w.push(&strg()).unwrap();
    let file = w.finish().unwrap();
    let index = ChunkIndex::parse(&file).unwrap();
    let e = index.find(b"STRG").unwrap();
    assert_eq!(e.data_offset(), 16);
    file[e.data_offset()..e.data_offset() + e.size].to_vec()
}

/// A file with STRG first and then the given chunks, byte for byte as given (the sizes
/// are the lengths of the contents, so a golden that includes padding keeps it).
fn raw_file(chunks: &[(&[u8; 4], Vec<u8>)]) -> Vec<u8> {
    let mut out = vec![OutputChunk {
        magic: *b"STRG",
        data: strg_content(),
    }];
    for (magic, data) in chunks {
        out.push(OutputChunk {
            magic: **magic,
            data: data.clone(),
        });
    }
    assemble_form(&out).unwrap()
}

fn slice_of(index: &ChunkIndex, magic: &[u8; 4]) -> ChunkSlice {
    let e = index.find(magic).unwrap();
    ChunkSlice {
        start: e.data_offset(),
        end: e.data_offset() + e.size,
    }
}

/// Parse chunk `T` out of a file with STRG, then `chunks`, under `v`.
fn parse<T: ChunkData>(v: FormatVersion, chunks: &[(&[u8; 4], Vec<u8>)]) -> datawin::Result<T> {
    let file = raw_file(chunks);
    let index = ChunkIndex::parse(&file).unwrap();
    let cx = ParseCx::new(&file, &index, v);
    T::parse(&cx, slice_of(&index, &T::MAGIC))
}

/// Serialize `value` after a STRG chunk with `FormWriter` and return its content.
fn serialize<T: ChunkData>(v: FormatVersion, value: &T) -> datawin::Result<Vec<u8>> {
    let mut w = FormWriter::new(v, 1);
    w.push(&strg()).unwrap();
    w.push(value)?;
    let file = w.finish()?;
    let index = ChunkIndex::parse(&file).unwrap();
    let s = slice_of(&index, &T::MAGIC);
    assert_eq!(
        s.start, C as usize,
        "the chunk under test must start at {C}"
    );
    Ok(file[s.start..s.end].to_vec())
}

/// Assert both directions for one golden: `value` serializes to `golden`, and `golden`
/// parses to `value`.
fn check<T: ChunkData + std::fmt::Debug + PartialEq>(v: FormatVersion, value: &T, golden: &[u8]) {
    let bytes = serialize(v, value).unwrap();
    assert_eq!(bytes, golden, "serialized bytes differ from the golden");
    let parsed: T = parse(v, &[(&T::MAGIC, golden.to_vec())]).unwrap();
    assert_eq!(&parsed, value, "parsed golden differs from the value");
}

fn is_unsupported(e: &Error) -> bool {
    matches!(e, Error::Unsupported { .. })
}

fn root(bytes: &[u8]) -> CodeBody {
    CodeBody::Root(bytes.to_vec())
}

fn header(
    locals_count: u16,
    args_count: u16,
    weird_local_flag: bool,
    offset: u32,
) -> Option<CodeHeader> {
    Some(CodeHeader {
        locals_count,
        args_count,
        weird_local_flag,
        offset,
    })
}

// ---------------------------------------------------------------------------------
// CODE
// ---------------------------------------------------------------------------------

/// Bytecode 15: three root entries, one with an empty blob, with the weird-local flag.
///
/// ```text
/// 136 count 3          140 ptrs: 164 184 204        152 blob0 (8)   160 blob1 (0)
/// 160 blob2 (4)        164 entry0   184 entry1   204 entry2   224 end
/// ```
/// An entry's relative address is the blob address minus the address of that field
/// (entry + 12): entry0 152-176 = -24, entry1 160-196 = -36, entry2 160-216 = -56
/// (UndertaleCode.cs:1622-1623). The empty root's blob address is the position at which its
/// (empty) blob would have been written (UndertaleCode.cs:1578-1584).
fn code_v15() -> (Code, Vec<u8>) {
    let value = Code {
        entries: Some(vec![
            CodeEntry {
                name: A,
                header: header(1, 2, false, 0),
                body: root(&[1, 2, 3, 4, 5, 6, 7, 8]),
            },
            CodeEntry {
                name: BB,
                header: header(0, 0, false, 0),
                body: root(&[]),
            },
            CodeEntry {
                name: CCC,
                header: header(5, 3, true, 0),
                body: root(&[9, 10, 11, 12]),
            },
        ]),
    };
    let golden = words(&[
        3,
        164,
        184,
        204,
        0x0403_0201,
        0x0807_0605,
        0x0C0B_0A09,
        // entry0: name, length, locals | args << 16, relative address, offset
        P_A,
        8,
        0x0002_0001,
        neg(-24),
        0,
        // entry1
        P_BB,
        0,
        0,
        neg(-36),
        0,
        // entry2: args word 0x8003 = 3 | weird flag
        P_CCC,
        4,
        0x8003_0005,
        neg(-56),
        0,
    ]);
    assert_eq!(golden.len(), 224 - C as usize);
    (value, golden)
}

#[test]
fn code_bytecode_15_16_roots() {
    let (value, golden) = code_v15();
    check(v15(), &value, &golden);
    // Bytecode 16 has the same layout (UndertaleCode.cs:1588-1626 has no 15/16 split).
    check(v16(), &value, &golden);
}

/// Bytecode 17: two children sharing the first root's blob, then another root.
///
/// ```text
/// 136 count 4   140 ptrs: 172 192 212 232   156 blob R (12)   168 blob R2 (4)
/// 172 entry0 (R)   192 entry1 (child, offset 4)   212 entry2 (child, offset 8)
/// 232 entry3 (R2)  252 end
/// ```
/// Relative addresses: 156-184 = -28, 156-204 = -48, 156-224 = -68, 168-244 = -76.
/// A child's length is its root's blob length (UndertaleCode.cs:1568-1573).
fn code_v17_children() -> (Code, Vec<u8>) {
    let value = Code {
        entries: Some(vec![
            CodeEntry {
                name: A,
                header: header(1, 0, false, 0),
                body: root(&[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12]),
            },
            CodeEntry {
                name: BB,
                header: header(2, 1, false, 4),
                body: CodeBody::Child,
            },
            CodeEntry {
                name: CCC,
                header: header(0, 0, true, 8),
                body: CodeBody::Child,
            },
            CodeEntry {
                name: DDDD,
                header: header(0, 0, false, 0),
                body: root(&[13, 14, 15, 16]),
            },
        ]),
    };
    let golden = words(&[
        4,
        172,
        192,
        212,
        232,
        0x0403_0201,
        0x0807_0605,
        0x0C0B_0A09,
        0x100F_0E0D,
        P_A,
        12,
        0x0000_0001,
        neg(-28),
        0,
        P_BB,
        12,
        0x0001_0002,
        neg(-48),
        4,
        P_CCC,
        12,
        0x8000_0000,
        neg(-68),
        8,
        P_DDDD,
        4,
        0,
        neg(-76),
        0,
    ]);
    assert_eq!(golden.len(), 252 - C as usize);
    (value, golden)
}

#[test]
fn code_bytecode_17_children_share_the_root_blob() {
    let (value, golden) = code_v17_children();
    check(v17_2_3(), &value, &golden);
    check(v17_2024_8(), &value, &golden);

    let code = &value;
    assert_eq!(code.entry_length(1), Some(12));
    assert_eq!(code.blob(2), code.blob(0));
    assert_eq!(
        code.entry_bytecode(1).unwrap(),
        &[5, 6, 7, 8, 9, 10, 11, 12]
    );
    assert_eq!(code.entry_bytecode(2).unwrap(), &[9, 10, 11, 12]);
    assert_eq!(code.entry_bytecode(3).unwrap(), &[13, 14, 15, 16]);
}

/// Bytecode 14: no blobs, each entry is `name, length, bytes` after the pointer list
/// (UndertaleCode.cs:1601-1614).
///
/// ```text
/// 136 count 2   140 ptrs: 148 164   148 entry0 (8 + 8)   164 entry1 (8 + 4)   176 end
/// ```
#[test]
fn code_bytecode_14_inline() {
    let value = Code {
        entries: Some(vec![
            CodeEntry {
                name: A,
                header: None,
                body: root(&[1, 2, 3, 4, 5, 6, 7, 8]),
            },
            CodeEntry {
                name: BB,
                header: None,
                body: root(&[9, 10, 11, 12]),
            },
        ]),
    };
    let golden = words(&[
        2,
        148,
        164,
        P_A,
        8,
        0x0403_0201,
        0x0807_0605,
        P_BB,
        4,
        0x0C0B_0A09,
    ]);
    assert_eq!(golden.len(), 176 - C as usize);
    check(v14(), &value, &golden);
}

/// A zero-length chunk is YYC (`List = null`, UndertaleChunks.cs:1706-1710), distinct from
/// a four-byte chunk with count 0.
#[test]
fn code_yyc_and_empty_are_distinct() {
    for v in [v14(), v15(), v17_2_3()] {
        check(v, &Code { entries: None }, &[]);
        check(
            v,
            &Code {
                entries: Some(vec![]),
            },
            &words(&[0]),
        );
    }
    let yyc = Code { entries: None };
    assert!(yyc.is_yyc());
    assert!(yyc.entries().is_empty());
}

/// Trailing alignment padding is not part of the value.
#[test]
fn code_parse_ignores_chunk_padding() {
    let (value, mut golden) = code_v15();
    golden.extend_from_slice(&[0; 8]);
    let parsed: Code = parse(v15(), &[(b"CODE", golden)]).unwrap();
    assert_eq!(parsed, value);
}

#[test]
fn code_parse_rejects_what_no_field_accounts_for() {
    let (_, golden) = code_v15();

    // A non-zero byte after the last entry.
    let mut tail = golden.clone();
    tail.extend_from_slice(&[0, 0, 7, 0]);
    assert!(parse::<Code>(v15(), &[(b"CODE", tail)]).is_err());

    // An entry's blob address that is not where the writer would have put it
    // (entry0's relative address moved by 4).
    let mut moved = golden.clone();
    let rel0 = (164 - C as usize) + 12;
    moved[rel0..rel0 + 4].copy_from_slice(&neg(-20).to_le_bytes());
    assert!(parse::<Code>(v15(), &[(b"CODE", moved)]).is_err());

    // A pointer that is not where the entries are laid out.
    let mut ptr = golden.clone();
    ptr[8..12].copy_from_slice(&186u32.to_le_bytes());
    assert!(parse::<Code>(v15(), &[(b"CODE", ptr)]).is_err());

    // A count larger than the chunk.
    let mut count = golden.clone();
    count[0..4].copy_from_slice(&1000u32.to_le_bytes());
    assert!(parse::<Code>(v15(), &[(b"CODE", count)]).is_err());
}

/// A child must share the blob of the nearest preceding root, which is what UMT's writer
/// produces (UndertaleCode.cs:1568-1573). Here the third entry claims the first root's
/// blob after a second root was written.
#[test]
fn code_parse_rejects_child_of_a_farther_root() {
    // 136 count 3   140 ptrs: 160 180 200   152 blob R (4)   156 blob R2 (4)
    // 160 entry0   180 entry1   200 entry2   220 end
    let golden = words(&[
        3,
        160,
        180,
        200,
        0x0403_0201,
        0x0807_0605,
        P_A,
        4,
        0,
        neg(152 - 172),
        0,
        P_BB,
        4,
        0,
        neg(156 - 192),
        0,
        // length 4 at the first root's blob again
        P_CCC,
        4,
        0,
        neg(152 - 212),
        4,
    ]);
    assert!(parse::<Code>(v17_2_3(), &[(b"CODE", golden)]).is_err());
}

#[test]
fn code_refusals() {
    // Null entry pointer: the reader accepts it, the writer cannot write it.
    let null = words(&[1, 0]);
    let err = parse::<Code>(v17_2_3(), &[(b"CODE", null)]).unwrap_err();
    assert!(is_unsupported(&err), "{err}");

    // Bytecode versions outside 14..=17.
    for bc in [13, 18] {
        let v = version(bc, (1, 0, 0, 0));
        let err = parse::<Code>(v, &[(b"CODE", words(&[0]))]).unwrap_err();
        assert!(matches!(err, Error::UnsupportedVersion { .. }), "{err}");
        let err = serialize(
            v,
            &Code {
                entries: Some(vec![]),
            },
        )
        .unwrap_err();
        assert!(matches!(err, Error::UnsupportedVersion { .. }), "{err}");
    }

    let entry = |header, body| CodeEntry {
        name: A,
        header,
        body,
    };
    let reject = |v: FormatVersion, entries: Vec<CodeEntry>| {
        serialize(
            v,
            &Code {
                entries: Some(entries),
            },
        )
        .unwrap_err()
    };
    // A child with no root before it.
    reject(
        v17_2_3(),
        vec![entry(header(0, 0, false, 4), CodeBody::Child)],
    );
    // A child after an empty root (UMT would write length 0 and read it back as a root).
    reject(
        v17_2_3(),
        vec![
            entry(header(0, 0, false, 0), root(&[])),
            entry(header(0, 0, false, 4), CodeBody::Child),
        ],
    );
    // Header fields in a bytecode 14 file, and none in a bytecode 15 file.
    reject(
        v14(),
        vec![entry(header(0, 0, false, 0), root(&[1, 2, 3, 4]))],
    );
    reject(v15(), vec![entry(None, root(&[1, 2, 3, 4]))]);
    // A child in a bytecode 14 file.
    reject(v14(), vec![entry(None, CodeBody::Child)]);
    // args_count with the flag bit set.
    reject(v15(), vec![entry(header(0, 0x8000, false, 0), root(&[]))]);
}

// ---------------------------------------------------------------------------------
// CODE: version probes
// ---------------------------------------------------------------------------------

/// A bytecode 15+ CODE chunk with one root entry, as it would be written starting at
/// absolute address `start`.
fn single_root_code(start: u32, bytecode: &[u8]) -> Vec<u8> {
    let len = bytecode.len() as u32;
    let blob = start + 8;
    let entry = blob + len;
    let rel = blob as i64 - (entry as i64 + 12);
    let mut out = words(&[1, entry]);
    out.extend_from_slice(bytecode);
    out.extend(words(&[P_A, len, 0, rel as i32 as u32, 0]));
    out
}

/// A bytecode 14 CODE chunk with one entry.
fn single_inline_code(bytecode: &[u8]) -> Vec<u8> {
    let mut out = words(&[1, C + 8, P_A, bytecode.len() as u32]);
    out.extend_from_slice(bytecode);
    out
}

/// Run CODE's probes over a file with STRG, `before`, CODE, then return the version.
fn probe_code(
    v: FormatVersion,
    before: &[(&[u8; 4], Vec<u8>)],
    bytecode: &[u8],
) -> datawin::Result<FormatVersion> {
    let mut start = C;
    for (_, data) in before {
        start += 8 + data.len() as u32;
    }
    let code = if v.bytecode.0 <= 14 {
        single_inline_code(bytecode)
    } else {
        single_root_code(start, bytecode)
    };
    probe_chunks(v, before, &[(b"CODE", code)])
}

fn probe_chunks(
    v: FormatVersion,
    before: &[(&[u8; 4], Vec<u8>)],
    code: &[(&[u8; 4], Vec<u8>)],
) -> datawin::Result<FormatVersion> {
    let all: Vec<_> = before.iter().chain(code).cloned().collect();
    let file = raw_file(&all);
    let index = ChunkIndex::parse(&file).unwrap();
    let cx = ParseCx::new(&file, &index, v);
    Code::detect_version(&cx, slice_of(&index, b"CODE"))?;
    Ok(cx.version())
}

fn runtime(v: FormatVersion) -> (u32, u32, u32, u32) {
    (
        v.runtime.major,
        v.runtime.minor,
        v.runtime.release,
        v.runtime.build,
    )
}

/// `dup.e` (dup with type1 Int16) implies 2024.14.4 (UndertaleCode.cs:709-716).
#[test]
fn code_probe_dup_e() {
    // Dup = 0x86, type1 Int16 = 0xF in the third byte: 0x860F0000.
    let dup_e = words(&[0x860F_0000]);
    let v = probe_code(v17_2_3(), &[], &dup_e).unwrap();
    assert_eq!(runtime(v), (2024, 14, 4, 0));
    // Guarded by !IsVersionAtLeast(2024, 14, 4): a later version is not lowered.
    let later = version(17, (2024, 14, 5, 0));
    assert_eq!(
        runtime(probe_code(later, &[], &dup_e).unwrap()),
        (2024, 14, 5, 0)
    );
    // A plain dup (type1 Int32) does not.
    let dup = words(&[0x8602_0000]);
    assert_eq!(
        runtime(probe_code(v17_2_3(), &[], &dup).unwrap()),
        (2, 3, 0, 0)
    );
    // In bytecode 14 the opcode is 0x82, converted to dup (UndertaleCode.cs:119-153).
    let old_dup_e = words(&[0x820F_0000]);
    assert_eq!(
        runtime(probe_code(v14(), &[], &old_dup_e).unwrap()),
        (2024, 14, 4, 0)
    );
}

/// A `break` with an Int32 argument implies 2023.8 (UndertaleCode.cs:791-795 and, in the
/// count pass, :904-909); the argument is the second word.
#[test]
fn code_probe_break_with_argument() {
    // Break = 0xFF, type1 Int32 = 2; signal 0; argument 0 (resource type 0: not 2024.4).
    let brk = words(&[0xFF02_0000, 0]);
    let v = probe_code(v17_2_3(), &[], &brk).unwrap();
    assert_eq!(runtime(v), (2023, 8, 0, 0));
    // Already 2023.8 or later: unchanged.
    let later = version(17, (2023, 9, 0, 0));
    assert_eq!(
        runtime(probe_code(later, &[], &brk).unwrap()),
        (2023, 9, 0, 0)
    );
    // A break whose type is not Int32 has no argument and implies nothing: signal -1,
    // type Int16.
    let no_arg = words(&[0xFF0F_FFFF]);
    assert_eq!(
        runtime(probe_code(v17_2_3(), &[], &no_arg).unwrap()),
        (2, 3, 0, 0)
    );
}

/// `chknullish` (break signal -10) implies 2.3.7 (UndertaleCode.cs:811-815).
#[test]
fn code_probe_chknullish() {
    let chk = words(&[0xFF0F_FFF6]);
    let v = probe_code(version(17, (2, 3, 0, 0)), &[], &chk).unwrap();
    assert_eq!(runtime(v), (2, 3, 7, 0));
    assert_eq!(
        runtime(probe_code(version(17, (2, 3, 7, 0)), &[], &chk).unwrap()),
        (2, 3, 7, 0)
    );
    assert_eq!(
        runtime(probe_code(version(17, (2022, 1, 0, 0)), &[], &chk).unwrap()),
        (2022, 1, 0, 0)
    );
}

/// The 2024.4 asset check (UndertaleCode.cs:797-802, 1367-1397): the argument is
/// `type << 24 | id`; an id that does not exist in the old numbering implies 2024.4.
#[test]
fn code_probe_asset_types_2024_4() {
    // A SCPT chunk before CODE with two scripts (only the count word matters).
    let scpt = (b"SCPT", words(&[2, 0xAAAA, 0xBBBB]));
    let arg = |ty: u32, id: u32| words(&[0xFF02_0000, ty << 24 | id]);
    let at_least = |bytecode: Vec<u8>, before: &[(&[u8; 4], Vec<u8>)]| {
        runtime(probe_code(v17_2_3(), before, &bytecode).unwrap())
    };

    // Script 5 does not exist among 2 scripts: 2024.4.
    assert_eq!(
        at_least(arg(6, 5), &[(scpt.0, scpt.1.clone())]),
        (2024, 4, 0, 0)
    );
    // Script 1 does: only 2023.8 from the argument itself.
    assert_eq!(
        at_least(arg(6, 1), &[(scpt.0, scpt.1.clone())]),
        (2023, 8, 0, 0)
    );
    // Type 9 used to be unused: always 2024.4.
    assert_eq!(at_least(arg(9, 0), &[]), (2024, 4, 0, 0));
    // Types 0-3 and 12 and unknown types cannot tell.
    for ty in [0, 3, 12, 14, 200] {
        assert_eq!(at_least(arg(ty, 0xFFFF), &[]), (2023, 8, 0, 0), "type {ty}");
    }
    // A negative type (high bit of the argument set) is none of the cases.
    assert_eq!(
        at_least(words(&[0xFF02_0000, 0xFA00_0001]), &[]),
        (2023, 8, 0, 0)
    );

    // A list chunk that follows CODE has not been read when UMT reaches CODE: count 0.
    let after = (b"SCPT", scpt.1.clone());
    let with_after = probe_chunks(
        v17_2_3(),
        &[],
        &[
            (b"CODE", single_root_code(C, &arg(6, 0))),
            (after.0, after.1),
        ],
    )
    .unwrap();
    assert_eq!(runtime(with_after), (2024, 4, 0, 0));

    // A missing chunk is a null list in UMT: it throws, so does this.
    let err = probe_code(v17_2_3(), &[], &arg(6, 0)).unwrap_err();
    assert!(matches!(err, Error::Parse { .. }), "{err}");
    let err = probe_code(v17_2_3(), &[], &arg(4, 0)).unwrap_err();
    assert!(matches!(err, Error::Parse { .. }), "{err}");

    // SEQN and PSYS carry align-to-4 padding and a version word before the list
    // (UndertaleChunks.cs:2476-2534, 2823-2867). Content starts at 136, already aligned.
    let seqn = (b"SEQN", words(&[1, 3, 0, 0, 0]));
    assert_eq!(
        at_least(arg(11, 2), &[(seqn.0, seqn.1.clone())]),
        (2023, 8, 0, 0)
    );
    assert_eq!(at_least(arg(11, 3), &[(seqn.0, seqn.1)]), (2024, 4, 0, 0));
    let psys = (b"PSYS", words(&[1, 1, 0]));
    assert_eq!(
        at_least(arg(13, 0), &[(psys.0, psys.1.clone())]),
        (2023, 8, 0, 0)
    );
    assert_eq!(at_least(arg(13, 1), &[(psys.0, psys.1)]), (2024, 4, 0, 0));

    // BGND drops null pointers before 2024.11 (UndertaleChunkTypes.cs:290-326): two
    // slots, one null, gives a count of 1.
    let bgnd = (b"BGND", words(&[2, 0x1000, 0]));
    assert_eq!(
        at_least(arg(4, 0), &[(bgnd.0, bgnd.1.clone())]),
        (2023, 8, 0, 0)
    );
    assert_eq!(at_least(arg(4, 1), &[(bgnd.0, bgnd.1)]), (2024, 4, 0, 0));
}

/// A null entry pointer implies 2024.11 on GMS2 data (UndertaleLists.cs:508-521) before the
/// parser refuses the chunk.
#[test]
fn code_probe_null_entry_pointer() {
    let null = words(&[1, 0]);
    let v = probe_chunks(v17_2_3(), &[], &[(b"CODE", null.clone())]).unwrap();
    assert_eq!(runtime(v), (2024, 11, 0, 0));
    // Not on GMS1 data (UMT only warns there).
    let v = probe_chunks(v15(), &[], &[(b"CODE", null)]).unwrap();
    assert_eq!(runtime(v), (1, 0, 0, 0));
}

#[test]
fn code_probe_on_yyc_chunk_and_unknown_opcode() {
    let v = probe_chunks(v17_2_3(), &[], &[(b"CODE", vec![])]).unwrap();
    assert_eq!(runtime(v), (2, 3, 0, 0));
    // An opcode UMT's GetInstructionType rejects.
    let err = probe_code(v17_2_3(), &[], &words(&[0x0100_0000])).unwrap_err();
    assert!(matches!(err, Error::Parse { .. }), "{err}");
}

// ---------------------------------------------------------------------------------
// CODE the reference chains of VARI and FUNC point into
// ---------------------------------------------------------------------------------
//
// VARI and FUNC list the instructions of a chain as `CodeRef`s (root entry index, byte offset
// in its bytes); the writer resolves the head to a file offset and recomputes the chain words
// in the CODE bytes, so the tests below always lay out a CODE chunk first.
// The instructions are real (UndertaleInstruction.GetInstructionType, UndertaleCode.cs:82-113):
//
//   push.v   0xC005FFFF + operand   8 bytes   (type1 Variable = 5, instance self = -1)
//   call.i   0xD9020001 + operand   8 bytes   (type1 Int32 = 2, one argument)
//   popz.v   0x9E050000             4 bytes
//
// and the operand words of the chains are the ones `SerializeReferenceChain` writes
// (UndertaleCode.cs:439-444): the distance between the two instructions' operand
// addresses, i.e. between the instructions, in the low 27 bits, and for the last
// occurrence the index of the owner's name (`NameStringID`, UndertaleCode.cs:543-587;
// the owners are named below). The chains are:
//
//   variable A (push.v): entry0 @0 -> entry1 @8        (occurrences 2, name "a" = 0)
//   variable B (push.v): entry1 @16                    (occurrences 1, name "ccc" = 2)
//   function X (call):   entry0 @8                     (occurrences 1, name "a" = 0)
//   function Y (call):   entry1 @0                     (occurrences 1, name "bb" = 1)

const HEAD_A: CodeRef = CodeRef {
    entry: 0,
    offset: 0,
};
const HEAD_B: CodeRef = CodeRef {
    entry: 1,
    offset: 16,
};
const HEAD_X: CodeRef = CodeRef {
    entry: 0,
    offset: 8,
};
const HEAD_Y: CodeRef = CodeRef {
    entry: 1,
    offset: 0,
};
/// The last occurrence of variable A.
const LAST_A: CodeRef = CodeRef {
    entry: 1,
    offset: 8,
};

const PUSH_V: u32 = 0xC005_FFFF;
const CALL_1: u32 = 0xD902_0001;
const CALL_2: u32 = 0xD902_0002;
const POPZ_V: u32 = 0x9E05_0000;

/// Bytecode 15-17 CODE with two root entries, content at 136.
///
/// ```text
/// 136 count 2   140 ptrs: 192 212
/// 148 blob0 (20): push.v A, call X, popz.v        168 blob1 (24): call Y, push.v A, push.v B
/// 192 entry0   212 entry1   232 end
/// ```
/// Relative addresses are the blob address minus the address of that field (entry + 12):
/// 148 - 204 = -56, 168 - 224 = -56 (UndertaleCode.cs:1622-1623). Variable A's first operand
/// is the distance from entry0 @0 to entry1 @8: 20 + 8 = 28.
fn refs_code() -> (Code, Vec<u8>) {
    let value = Code {
        entries: Some(vec![
            CodeEntry {
                name: A,
                header: header(0, 0, false, 0),
                body: root(&words(&[PUSH_V, 28, CALL_1, 0, POPZ_V])),
            },
            CodeEntry {
                name: BB,
                header: header(0, 0, false, 0),
                body: root(&words(&[CALL_2, 1, PUSH_V, 0, PUSH_V, 2])),
            },
        ]),
    };
    let golden = words(&[
        2,
        192,
        212, //
        PUSH_V,
        28,
        CALL_1,
        0,
        POPZ_V, //
        CALL_2,
        1,
        PUSH_V,
        0,
        PUSH_V,
        2, //
        P_A,
        20,
        0,
        neg(-56),
        0, //
        P_BB,
        24,
        0,
        neg(-56),
        0,
    ]);
    assert_eq!(golden.len(), 232 - C as usize);
    (value, golden)
}

/// The same CODE after entry0 grew by one `popz.v` at its end, which moves blob1 and
/// everything after it by 4 and changes variable A's first operand to 24 + 8 = 32.
///
/// ```text
/// 148 blob0 (24)   172 blob1 (24)   196 entry0   216 entry1   236 end
/// ```
/// 148 - 208 = -60, 172 - 228 = -56.
fn refs_code_grown() -> (Code, Vec<u8>) {
    let value = Code {
        entries: Some(vec![
            CodeEntry {
                name: A,
                header: header(0, 0, false, 0),
                body: root(&words(&[PUSH_V, 32, CALL_1, 0, POPZ_V, POPZ_V])),
            },
            CodeEntry {
                name: BB,
                header: header(0, 0, false, 0),
                body: root(&words(&[CALL_2, 1, PUSH_V, 0, PUSH_V, 2])),
            },
        ]),
    };
    let golden = words(&[
        2,
        196,
        216, //
        PUSH_V,
        32,
        CALL_1,
        0,
        POPZ_V,
        POPZ_V, //
        CALL_2,
        1,
        PUSH_V,
        0,
        PUSH_V,
        2, //
        P_A,
        24,
        0,
        neg(-60),
        0, //
        P_BB,
        24,
        0,
        neg(-56),
        0,
    ]);
    assert_eq!(golden.len(), 236 - C as usize);
    (value, golden)
}

/// Bytecode 14: the entries' bytes are inline after `name, length`, and the opcodes are the
/// old ones (`ConvertOldKindToNewKind`, UndertaleCode.cs:119-153: call is 0xDA).
///
/// ```text
/// 136 count 2   140 ptrs: 148 172
/// 148 entry0: name, 16, push.v A @156, call X @164       172 entry1: name, 8, push.v A @180
/// 188 end
/// ```
/// Variable A: entry0 @0 -> entry1 @0, 24 apart.
fn refs_code_14() -> (Code, Vec<u8>) {
    let call_old = 0xDA02_0001;
    let value = Code {
        entries: Some(vec![
            CodeEntry {
                name: A,
                header: None,
                body: root(&words(&[PUSH_V, 24, call_old, 0])),
            },
            CodeEntry {
                name: BB,
                header: None,
                body: root(&words(&[PUSH_V, 0])),
            },
        ]),
    };
    let golden = words(&[
        2, 148, 172, //
        P_A, 16, PUSH_V, 24, call_old, 0, //
        P_BB, 8, PUSH_V, 0,
    ]);
    assert_eq!(golden.len(), 188 - C as usize);
    (value, golden)
}

/// Bytecode 17 with a child: entry1 shares entry0's blob and starts executing at offset 8,
/// the `call.i`.
///
/// ```text
/// 136 count 2   140 ptrs: 168 188   148 blob (20)   168 entry0   188 entry1 (child)   208 end
/// ```
/// 148 - 180 = -32, 148 - 200 = -52 (UndertaleCode.cs:1568-1573, 1622-1623).
fn refs_code_child() -> (Code, Vec<u8>) {
    let value = Code {
        entries: Some(vec![
            CodeEntry {
                name: A,
                header: header(0, 0, false, 0),
                body: root(&words(&[PUSH_V, 0, CALL_1, 0, POPZ_V])),
            },
            CodeEntry {
                name: BB,
                header: header(0, 0, false, 8),
                body: CodeBody::Child,
            },
        ]),
    };
    let golden = words(&[
        2,
        168,
        188, //
        PUSH_V,
        0,
        CALL_1,
        0,
        POPZ_V, //
        P_A,
        20,
        0,
        neg(-32),
        0, //
        P_BB,
        20,
        0,
        neg(-52),
        8,
    ]);
    assert_eq!(golden.len(), 208 - C as usize);
    (value, golden)
}

/// Serialize `code`, then `value`, after STRG with `FormWriter`: the contents of both and
/// the file offset `value` starts at.
fn serialize_after_code<T: ChunkData>(
    v: FormatVersion,
    code: &Code,
    value: &T,
) -> datawin::Result<(Vec<u8>, Vec<u8>, usize)> {
    let mut w = FormWriter::new(v, 1);
    w.push(&strg()).unwrap();
    w.push(code)?;
    w.push(value)?;
    let file = w.finish()?;
    let index = ChunkIndex::parse(&file).unwrap();
    let c = slice_of(&index, b"CODE");
    let s = slice_of(&index, &T::MAGIC);
    Ok((
        file[c.start..c.end].to_vec(),
        file[s.start..s.end].to_vec(),
        s.start,
    ))
}

/// Both directions for a chunk whose pointers go into CODE: with `code` before it,
/// `value` serializes to `golden` (and `code` to `code_golden`), and the file made of the
/// two goldens parses to `value`. `at` is the file offset the golden's chunk starts at.
fn check_after_code<T: ChunkData + std::fmt::Debug + PartialEq>(
    v: FormatVersion,
    (code, code_golden): &(Code, Vec<u8>),
    value: &T,
    golden: &[u8],
    at: usize,
) {
    let (code_bytes, bytes, start) = serialize_after_code(v, code, value).unwrap();
    assert_eq!(
        &code_bytes, code_golden,
        "serialized CODE differs from its golden"
    );
    assert_eq!(
        start, at,
        "the chunk under test is not where the golden assumes"
    );
    assert_eq!(bytes, golden, "serialized bytes differ from the golden");
    let parsed: T = parse(
        v,
        &[(b"CODE", code_golden.clone()), (&T::MAGIC, golden.to_vec())],
    )
    .unwrap();
    assert_eq!(&parsed, value, "parsed golden differs from the value");
}

/// Parse `T` out of a file with CODE (`code_golden`) before it and `golden` as itself.
fn parse_after_code<T: ChunkData>(
    v: FormatVersion,
    code_golden: &[u8],
    golden: Vec<u8>,
) -> datawin::Result<T> {
    parse(v, &[(b"CODE", code_golden.to_vec()), (&T::MAGIC, golden)])
}

fn error_text<T>(r: datawin::Result<T>) -> String {
    match r {
        Ok(_) => panic!("expected an error"),
        Err(e) => e.to_string(),
    }
}

/// The address space the references resolve into, queried through the parse context.
#[test]
fn code_ref_and_code_address_are_inverse() {
    let (_, code_golden) = refs_code();
    let file = raw_file(&[(b"CODE", code_golden)]);
    let index = ChunkIndex::parse(&file).unwrap();
    let cx = ParseCx::new(&file, &index, v15());

    // Instruction starts: blob0 at 148 = push.v (148), call (156), popz (164); blob1 at 168
    // = call (168), push.v (176), push.v (184).
    let starts = [
        (148, 0, 0),
        (156, 0, 8),
        (164, 0, 16),
        (168, 1, 0),
        (176, 1, 8),
        (184, 1, 16),
    ];
    for (addr, entry, offset) in starts {
        let r = CodeRef { entry, offset };
        assert_eq!(cx.code_ref(addr).unwrap(), r, "address {addr}");
        assert_eq!(cx.code_address(r).unwrap(), addr, "{r:?}");
    }
    // Inside an instruction, past the last one, in the entry headers, before the blobs, 0.
    for addr in [
        0, 100, 140, 149, 152, 160, 167, 169, 192, 212, 231, 232, 100_000,
    ] {
        let text = error_text(cx.code_ref(addr));
        assert!(
            text.contains("not the start of an instruction"),
            "{addr}: {text}"
        );
    }
    // The inverse refuses offsets outside the blob and entries without bytes.
    for r in [
        CodeRef {
            entry: 0,
            offset: 20,
        },
        CodeRef {
            entry: 1,
            offset: 24,
        },
        CodeRef {
            entry: 2,
            offset: 0,
        },
    ] {
        assert!(cx.code_address(r).is_err(), "{r:?}");
    }
}

/// A child entry has no instructions of its own: an address inside its parent's blob, even
/// in the code the child executes, belongs to the root, and the child's index names nothing.
#[test]
fn code_refs_in_child_code_belong_to_the_root() {
    let (code, code_golden) = refs_code_child();
    let file = raw_file(&[(b"CODE", code_golden)]);
    let index = ChunkIndex::parse(&file).unwrap();
    let cx = ParseCx::new(&file, &index, v17_2_3());
    // 156 is the `call.i` at the child's offset 8.
    assert_eq!(cx.code_ref(156).unwrap(), HEAD_X);
    assert_eq!(cx.code_address(HEAD_X).unwrap(), 156);
    assert!(cx
        .code_address(CodeRef {
            entry: 1,
            offset: 0
        })
        .is_err());
    // `Code::at` gives the bytes from the instruction to the end of the blob.
    assert_eq!(code.at(HEAD_X).unwrap(), words(&[CALL_1, 0, POPZ_V]));
    assert_eq!(
        code.at(CodeRef {
            entry: 1,
            offset: 0
        }),
        None
    );
    assert_eq!(
        code.at(CodeRef {
            entry: 0,
            offset: 20
        }),
        None
    );
    assert_eq!(
        code.at(CodeRef {
            entry: 7,
            offset: 0
        }),
        None
    );
}

// ---------------------------------------------------------------------------------
// VARI
// ---------------------------------------------------------------------------------

fn vari_v15() -> (Vari, Vec<u8>) {
    let value = Vari {
        body: Some(VariBody {
            counts: Some(VariCounts {
                instance_var_count: 10,
                instance_var_count_max: 20,
                max_local_var_count: 30,
            }),
            variables: vec![
                VariableEntry {
                    name: A,
                    scope: Some(VariableScope {
                        instance_type: -1,
                        var_id: 5,
                    }),
                    references: vec![HEAD_A, LAST_A],
                    name_string_id: None,
                },
                VariableEntry {
                    name: BB,
                    scope: Some(VariableScope {
                        instance_type: -7,
                        var_id: 0,
                    }),
                    references: vec![],
                    name_string_id: None,
                },
                VariableEntry {
                    name: CCC,
                    scope: Some(VariableScope {
                        instance_type: -1,
                        var_id: 6,
                    }),
                    references: vec![HEAD_B],
                    name_string_id: None,
                },
            ],
        }),
    };
    // UndertaleChunks.cs:1766-1771 header; UndertaleVariable.cs:42-55 entries: name,
    // instance type (int), var id, occurrences, first address (-1 without occurrences).
    // The heads are the instructions' file offsets with `refs_code()` before this chunk:
    // A = blob0 + 0 = 148, B = blob1 + 16 = 168 + 16 = 184.
    let golden = words(&[
        10,
        20,
        30,
        P_A,
        neg(-1),
        5,
        2,
        148,
        P_BB,
        neg(-7),
        0,
        0,
        0xFFFF_FFFF,
        P_CCC,
        neg(-1),
        6,
        1,
        184,
    ]);
    assert_eq!(golden.len(), 72);
    (value, golden)
}

/// The VARI chunk starts at 240 after `refs_code()` (CODE ends at 232, plus the 8-byte
/// chunk header).
const VARI_AT: usize = 240;

#[test]
fn vari_bytecode_15_16_17() {
    let (value, golden) = vari_v15();
    for v in [v15(), v16(), v17_2_3(), v17_2024_8()] {
        check_after_code(v, &refs_code(), &value, &golden, VARI_AT);
    }
}

/// Bytecode 14: no header and 12-byte entries (UndertaleChunks.cs:1788-1797, 1812-1818),
/// over inline CODE. The VARI chunk starts at 196.
#[test]
fn vari_bytecode_14() {
    let value = Vari {
        body: Some(VariBody {
            counts: None,
            variables: vec![
                VariableEntry {
                    name: A,
                    scope: None,
                    references: vec![
                        HEAD_A,
                        CodeRef {
                            entry: 1,
                            offset: 0,
                        },
                    ],
                    name_string_id: None,
                },
                VariableEntry {
                    name: BB,
                    scope: None,
                    references: vec![],
                    name_string_id: None,
                },
            ],
        }),
    };
    // A = entry0's bytes at 156.
    let golden = words(&[P_A, 2, 156, P_BB, 0, 0xFFFF_FFFF]);
    check_after_code(v14(), &refs_code_14(), &value, &golden, 196);
}

/// The point of symbolic heads: the same VARI value, over a CODE whose first entry grew,
/// serializes with the addresses of where the instructions are now. Variable A is at the
/// start of the first blob and stays at 148; variable B is in the second entry, which moved
/// from 168 to 172: 172 + 16 = 188.
#[test]
fn vari_heads_follow_code_when_an_entry_grows() {
    let (value, golden) = vari_v15();
    let mut grown_golden = golden.clone();
    grown_golden[68..72].copy_from_slice(&188u32.to_le_bytes());
    // The chunk moves with CODE's end (236 + 8).
    check_after_code(v15(), &refs_code_grown(), &value, &grown_golden, 244);
    assert_ne!(grown_golden, golden);
}

#[test]
fn vari_yyc_and_empty_are_distinct() {
    for v in [v14(), v15(), v17_2_3()] {
        check(v, &Vari { body: None }, &[]);
    }
    // A compiled empty table keeps its header in bytecode 15+, and is no bytes at all
    // in bytecode 14 (which UMT reads back as null; the bytes are the same).
    let empty15 = Vari {
        body: Some(VariBody {
            counts: Some(VariCounts {
                instance_var_count: 0,
                instance_var_count_max: 0,
                max_local_var_count: 0,
            }),
            variables: vec![],
        }),
    };
    check(v15(), &empty15, &words(&[0, 0, 0]));
    assert!(Vari { body: None }.variables().is_empty());
}

/// The count is derived from the chunk length; the sub-entry tail is chunk padding.
#[test]
fn vari_parse_ignores_chunk_padding() {
    let (value, mut golden) = vari_v15();
    golden.extend_from_slice(&[0; 12]);
    let (_, code_golden) = refs_code();
    assert_eq!(
        parse_after_code::<Vari>(v17_2_3(), &code_golden, golden).unwrap(),
        value
    );
}

#[test]
fn vari_parse_errors() {
    let (_, golden) = vari_v15();
    let (_, code_golden) = refs_code();
    let p = |bytes: Vec<u8>| parse_after_code::<Vari>(v15(), &code_golden, bytes);
    let set = |at: usize, v: u32| {
        let mut b = golden.clone();
        b[at..at + 4].copy_from_slice(&v.to_le_bytes());
        b
    };
    // Entry A: name 12, type 16, id 20, occurrences 24, first address 28. Entry B: 32.. with
    // occurrences at 44 and first address at 48.
    // A non-zero byte in the tail.
    let mut tail = golden.clone();
    tail.extend_from_slice(&[0, 9, 0, 0]);
    assert!(p(tail).is_err());
    // No occurrences but an address (UndertaleVariable.cs:74-75).
    assert!(p(set(48, 5)).is_err());
    // Occurrences but no address.
    let text = error_text(p(set(28, 0xFFFF_FFFF)));
    assert!(text.contains("not the start of an instruction"), "{text}");
    // Heads that are not the start of an instruction of a root entry: null, inside an
    // instruction (the operand), the entry header area, the chunk's own area, in STRG.
    for bad in [0, 152, 160, 192, 232, 240, 100] {
        let text = error_text(p(set(28, bad)));
        assert!(
            text.contains("not the start of an instruction"),
            "{bad}: {text}"
        );
    }
    // An instance type that does not fit UMT's `short` enum.
    assert!(p(set(16, 0x1_0000)).is_err());
    // Bytecode outside 14..=17.
    let err = parse_after_code::<Vari>(version(13, (1, 0, 0, 0)), &code_golden, golden.clone())
        .unwrap_err();
    assert!(matches!(err, Error::UnsupportedVersion { .. }), "{err}");
    // No CODE chunk to resolve the heads in.
    let err = parse::<Vari>(v15(), &[(b"VARI", golden)]).unwrap_err();
    assert!(
        matches!(err, Error::ChunkNotFound { magic } if &magic == b"CODE"),
        "{err}"
    );
}

/// What `ParseReferenceChain` (UndertaleCode.cs:366-398) accepts but UMT would not write back
/// the same, which the parser refuses instead of dropping: a chain that does not run in code
/// order, a last word that is not what `SerializeReferenceChain` derives from the name, a link
/// onto an instruction that has no operand. The words of `refs_code()`: blob0 starts at content
/// offset 12 (push.v A, operand at 16), blob1 at 32 (its push.v A at 40, operand at 44).
#[test]
fn vari_parse_refuses_chains_umt_would_rewrite() {
    let (_, vari_golden) = vari_v15();
    let (_, code_golden) = refs_code();
    let with_code_word = |at: usize, v: u32| {
        let mut b = code_golden.clone();
        b[at..at + 4].copy_from_slice(&v.to_le_bytes());
        b
    };
    let p = |code: Vec<u8>| parse_after_code::<Vari>(v15(), &code, vari_golden.clone());
    // The link of A's first occurrence goes nowhere: it lands on itself.
    let err = p(with_code_word(16, 0)).unwrap_err();
    assert!(is_unsupported(&err), "{err}");
    assert!(err.to_string().contains("not after"), "{err}");
    // It lands on `popz.v`, an instruction this crate does not chain through.
    let text = error_text(p(with_code_word(16, 16)));
    assert!(text.contains("unsourced restriction"), "{text}");
    // A last word with a bit that `NameStringID` (24 bits) does not hold.
    let err = p(with_code_word(44, 0x0100_0000)).unwrap_err();
    assert!(is_unsupported(&err), "{err}");
    assert!(err.to_string().contains("would not round trip"), "{err}");
    // A last word that is another string: that is the `NameStringID`, not an error
    // (UMT keeps what the file holds), and it comes back out.
    let parsed = p(with_code_word(44, 3)).unwrap();
    assert_eq!(parsed.variables()[0].name_string_id, Some(3));
    assert_eq!(parsed.variables()[2].name_string_id, None);
    let mut value = parsed;
    value.body.as_mut().unwrap().variables[0].name_string_id = Some(3);
    let (code, _) = refs_code();
    let mut code = code;
    code.entries.as_mut().unwrap()[1].body = root(&words(&[CALL_2, 1, PUSH_V, 3, PUSH_V, 2]));
    let (code_bytes, bytes, _) = serialize_after_code(v15(), &code, &value).unwrap();
    assert_eq!(code_bytes[44..48], 3u32.to_le_bytes());
    assert_eq!(bytes, vari_golden);
}

#[test]
fn vari_serialize_refusals() {
    let (value, _) = vari_v15();
    let refs = refs_code();
    // Header and scope in a bytecode 14 file (over bytecode 14 CODE).
    assert!(serialize_after_code(v14(), &refs_code_14().0, &value).is_err());
    // No header in a bytecode 15 file.
    let mut headerless = value.clone();
    headerless.body.as_mut().unwrap().counts = None;
    assert!(serialize_after_code(v15(), &refs.0, &headerless).is_err());
    // No scope in a bytecode 15 file.
    let mut scopeless = value.clone();
    scopeless.body.as_mut().unwrap().variables[0].scope = None;
    assert!(serialize_after_code(v15(), &refs.0, &scopeless).is_err());
    // A variable without references has nothing on disk that could hold a name string id.
    let mut orphan = value.clone();
    orphan.body.as_mut().unwrap().variables[1].name_string_id = Some(3);
    let text = error_text(serialize_after_code(v15(), &refs.0, &orphan));
    assert!(text.contains("nothing on disk holds it"), "{text}");
    // A name string id that UMT could not read back (24 bits, UndertaleCode.cs:393).
    let mut wide = value.clone();
    wide.body.as_mut().unwrap().variables[0].name_string_id = Some(0x100_0000);
    let text = error_text(serialize_after_code(v15(), &refs.0, &wide));
    assert!(text.contains("24 bits"), "{text}");
    // Chains the writer cannot recompute the way UMT does.
    let with = |i: usize, refs: Vec<CodeRef>| {
        let mut v = value.clone();
        v.body.as_mut().unwrap().variables[i].references = refs;
        v
    };
    let refused = |v: Vari, want: &str| {
        let text = error_text(serialize_after_code(v15(), &refs.0, &v));
        assert!(text.contains(want), "{want}: {text}");
    };
    // Out of code order, repeated.
    refused(with(0, vec![LAST_A, HEAD_A]), "is not after");
    refused(with(0, vec![HEAD_A, HEAD_A]), "is not after");
    // One instruction in two chains (variable 2 is B at entry1 @16).
    refused(with(0, vec![HEAD_A, HEAD_B]), "both reference");
    // Inside an instruction (the operand of the push.v), and an instruction without an
    // operand (the popz.v at entry0 @16).
    refused(
        with(
            0,
            vec![CodeRef {
                entry: 0,
                offset: 4,
            }],
        ),
        "not the start of an instruction",
    );
    refused(
        with(
            0,
            vec![CodeRef {
                entry: 0,
                offset: 16,
            }],
        ),
        "unsourced restriction",
    );
    let err = serialize_after_code(version(18, (1, 0, 0, 0)), &refs.0, &value).unwrap_err();
    assert!(matches!(err, Error::UnsupportedVersion { .. }), "{err}");
}

/// Heads the writer cannot resolve are refused by `FormWriter::finish`, not written as
/// garbage.
#[test]
fn vari_heads_that_resolve_to_nothing_are_refused() {
    let (value, _) = vari_v15();
    let with_head = |head: CodeRef| {
        let mut v = value.clone();
        v.body.as_mut().unwrap().variables[0].references = vec![head];
        v.body.as_mut().unwrap().variables[2].references = vec![];
        v
    };
    let refs = refs_code().0;
    // Past the end of the entry's bytes (entry0 has 20) and exactly at the end.
    for offset in [20, 21, 1000] {
        let head = CodeRef { entry: 0, offset };
        let text = error_text(serialize_after_code(v15(), &refs, &with_head(head)));
        assert!(
            text.contains("outside the 20-byte blob"),
            "{offset}: {text}"
        );
    }
    // An entry that does not exist.
    let text = error_text(serialize_after_code(
        v15(),
        &refs,
        &with_head(CodeRef {
            entry: 2,
            offset: 0,
        }),
    ));
    assert!(text.contains("never defined"), "{text}");
    // A child entry has no bytes of its own: its index names nothing, the root's does.
    let (child_code, _) = refs_code_child();
    let text = error_text(serialize_after_code(
        v17_2_3(),
        &child_code,
        &with_head(CodeRef {
            entry: 1,
            offset: 0,
        }),
    ));
    assert!(text.contains("never defined"), "{text}");
    serialize_after_code(v17_2_3(), &child_code, &with_head(HEAD_X)).unwrap();
    // An empty root has no byte to point at.
    let (empty_root, _) = code_v15();
    let text = error_text(serialize_after_code(
        v15(),
        &empty_root,
        &with_head(CodeRef {
            entry: 1,
            offset: 0,
        }),
    ));
    assert!(text.contains("outside the 0-byte blob"), "{text}");
    // No CODE chunk at all.
    let mut w = FormWriter::new(v15(), 1);
    w.push(&strg()).unwrap();
    w.push(&value).unwrap();
    let text = error_text(w.finish());
    assert!(text.contains("never defined"), "{text}");
}

// ---------------------------------------------------------------------------------
// FUNC
// ---------------------------------------------------------------------------------

fn func_value(with_locals: bool) -> Func {
    Func {
        body: Some(FuncBody {
            functions: vec![
                FunctionEntry {
                    name: A,
                    references: vec![HEAD_X],
                    name_string_id: None,
                },
                FunctionEntry {
                    name: BB,
                    references: vec![HEAD_Y],
                    name_string_id: None,
                },
                FunctionEntry {
                    name: CCC,
                    references: vec![],
                    name_string_id: None,
                },
            ],
            code_locals: if with_locals {
                vec![CodeLocals {
                    name: CCC,
                    locals: vec![LocalVar {
                        index: 0,
                        name: DDDD,
                    }],
                }]
            } else {
                vec![]
            },
        }),
    }
}

/// The FUNC chunk starts at 240 after `refs_code()`, like VARI.
const FUNC_AT: usize = 240;

/// The golden FUNC chunk over `refs_code()`: `x` and `y` are the address words of
/// functions X and Y. Code locals (when present) follow the three functions:
/// count 1, then `u32 locals count, u32 name, (u32 index, u32 name)[]`
/// (UndertaleFunction.cs:104-232).
fn func_golden(x: u32, y: u32, with_locals: bool) -> Vec<u8> {
    let mut w = vec![3, P_A, 1, x, P_BB, 1, y, P_CCC, 0, 0xFFFF_FFFF];
    if with_locals {
        w.extend([1, 1, P_CCC, 0, P_DDDD]);
    }
    words(&w)
}

/// Before 2.3 the address word is the instruction's own address; code locals follow
/// (UndertaleChunks.cs:1900-1901, UndertaleFunction.cs:45-59, 138-146). X is blob0 + 8 = 156,
/// Y is blob1 + 0 = 168.
#[test]
fn func_bytecode_15_16_before_2_3() {
    let golden = func_golden(156, 168, true);
    for v in [v15(), v16()] {
        check_after_code(v, &refs_code(), &func_value(true), &golden, FUNC_AT);
    }
}

/// From 2.3 the word points at the operand, 4 bytes past the instruction
/// (UndertaleFunction.cs:52-55, 68-71): 160 and 172. The head is still the instruction.
#[test]
fn func_from_2_3_address_points_at_the_operand() {
    let golden = func_golden(160, 172, true);
    check_after_code(v17_2_3(), &refs_code(), &func_value(true), &golden, FUNC_AT);
    // 2.2.2 is still before the change: the runtime comparison is `IsVersionAtLeast(2, 3)`.
    let v = version(17, (2, 2, 2, 302));
    check_after_code(
        v,
        &refs_code(),
        &func_value(true),
        &func_golden(156, 168, true),
        FUNC_AT,
    );
}

/// The head of a function in code a child executes is the root's instruction; the +4 of
/// 2.3 is applied after resolving. CODE is `refs_code_child()`, FUNC starts at 216.
#[test]
fn func_head_in_child_code_names_the_root() {
    let value = Func {
        body: Some(FuncBody {
            functions: vec![FunctionEntry {
                name: A,
                references: vec![HEAD_X],
                name_string_id: None,
            }],
            code_locals: vec![],
        }),
    };
    // X = blob + 8 = 156, +4 = 160.
    let golden = words(&[1, P_A, 1, 160, 0]);
    check_after_code(v17_2_3(), &refs_code_child(), &value, &golden, 216);
}

/// 2024.8 removed the code locals list (UndertaleChunks.cs:1900-1901).
#[test]
fn func_2024_8_has_no_code_locals() {
    let golden = func_golden(160, 172, false);
    check_after_code(
        v17_2024_8(),
        &refs_code(),
        &func_value(false),
        &golden,
        FUNC_AT,
    );
    // A value that has code locals cannot be written there.
    assert!(serialize_after_code(v17_2024_8(), &refs_code().0, &func_value(true)).is_err());
}

/// The same FUNC value over the grown CODE: Y moved from 168 to 172 (word 176 from 2.3 on),
/// X did not move; the chunk itself starts 4 later, at 244.
#[test]
fn func_heads_follow_code_when_an_entry_grows() {
    let grown = refs_code_grown();
    check_after_code(
        v15(),
        &grown,
        &func_value(true),
        &func_golden(156, 172, true),
        244,
    );
    check_after_code(
        v17_2_3(),
        &grown,
        &func_value(true),
        &func_golden(160, 176, true),
        244,
    );
}

/// Bytecode 14: a flat list without a count, no code locals (UndertaleChunks.cs:1892-1896,
/// 1919-1927), over inline CODE: X is entry0's bytes (156) + 8 = 164 (no operand shift).
#[test]
fn func_bytecode_14_flat_list() {
    let value = Func {
        body: Some(FuncBody {
            functions: vec![
                FunctionEntry {
                    name: A,
                    references: vec![HEAD_X],
                    name_string_id: None,
                },
                FunctionEntry {
                    name: BB,
                    references: vec![],
                    name_string_id: None,
                },
            ],
            code_locals: vec![],
        }),
    };
    let golden = words(&[P_A, 1, 164, P_BB, 0, 0xFFFF_FFFF]);
    check_after_code(v14(), &refs_code_14(), &value, &golden, 196);
    assert!(serialize_after_code(v14(), &refs_code_14().0, &func_value(true)).is_err());
    // An empty chunk is an empty list, not YYC.
    let empty: Func = parse(v14(), &[(b"FUNC", vec![])]).unwrap();
    assert_eq!(
        empty,
        Func {
            body: Some(FuncBody {
                functions: vec![],
                code_locals: vec![]
            })
        }
    );
    assert!(serialize(v14(), &Func { body: None }).is_err());
}

#[test]
fn func_yyc_and_empty_are_distinct() {
    for v in [v15(), v16(), v17_2_3(), v17_2024_8()] {
        check(v, &Func { body: None }, &[]);
    }
    let empty = Func {
        body: Some(FuncBody {
            functions: vec![],
            code_locals: vec![],
        }),
    };
    // Before 2024.8 the empty tables are two counts; from 2024.8 one.
    check(v15(), &empty, &words(&[0, 0]));
    check(v17_2024_8(), &empty, &words(&[0]));
    assert!(Func { body: None }.functions().is_empty());
    assert!(Func { body: None }.code_locals().is_empty());
}

#[test]
fn func_parse_errors() {
    let golden = func_golden(156, 168, true);
    let (_, code_golden) = refs_code();
    let p = |v: FormatVersion, bytes: Vec<u8>| parse_after_code::<Func>(v, &code_golden, bytes);
    let set = |at: usize, v: u32| {
        let mut b = golden.clone();
        b[at..at + 4].copy_from_slice(&v.to_le_bytes());
        b
    };
    // Function X: name 4, occurrences 8, address word 12. Y: 16, 20, 24. Z: 28, 32, 36.
    // Tail padding is ignored, a non-zero tail is not.
    let mut padded = golden.clone();
    padded.extend_from_slice(&[0; 8]);
    assert!(p(v15(), padded).is_ok());
    let mut dirty = golden.clone();
    dirty.extend_from_slice(&[0, 0, 1, 0]);
    assert!(p(v15(), dirty).is_err());
    // No occurrences but an address (UndertaleFunction.cs:74-78).
    assert!(p(v15(), set(36, 5)).is_err());
    // Occurrences with a null address word (and one that underflows after the 2.3 -4).
    assert!(p(v15(), set(12, 0)).is_err());
    assert!(p(v17_2_3(), set(12, 0)).is_err());
    let text = error_text(p(v17_2_3(), set(12, 3)));
    assert!(text.contains("too small"), "{text}");
    // Occurrences with no address (-1).
    assert!(p(v15(), set(12, 0xFFFF_FFFF)).is_err());
    // Words that are not the start of an instruction. Before 2.3 the word is the instruction
    // (156 is, 160 is the operand); from 2.3 it is the operand (160 is, 156 is not).
    assert!(p(v15(), set(12, 156)).is_ok());
    let text = error_text(p(v15(), set(12, 160)));
    assert!(text.contains("not the start of an instruction"), "{text}");
    let golden_2_3 = func_golden(160, 172, true);
    let set_2_3 = |at: usize, v: u32| {
        let mut b = golden_2_3.clone();
        b[at..at + 4].copy_from_slice(&v.to_le_bytes());
        b
    };
    assert!(p(v17_2_3(), golden_2_3.clone()).is_ok());
    let text = error_text(p(v17_2_3(), set_2_3(12, 156)));
    assert!(text.contains("not the start of an instruction"), "{text}");
    // A function count larger than the chunk.
    assert!(p(v15(), set(0, 1000)).is_err());
    let err = p(version(18, (1, 0, 0, 0)), golden.clone()).unwrap_err();
    assert!(matches!(err, Error::UnsupportedVersion { .. }), "{err}");
    // No CODE chunk to resolve the heads in.
    let err = parse::<Func>(v15(), &[(b"FUNC", golden)]).unwrap_err();
    assert!(
        matches!(err, Error::ChunkNotFound { magic } if &magic == b"CODE"),
        "{err}"
    );
}

#[test]
fn func_serialize_refusals() {
    let refs = refs_code().0;
    // The addend of 2.3 does not make an out-of-range head acceptable, nor is it checked
    // as an offset: the blob's end is the limit for the head itself.
    let mut last = func_value(true);
    last.body.as_mut().unwrap().functions[1].references = vec![CodeRef {
        entry: 1,
        offset: 24,
    }];
    let text = error_text(serialize_after_code(v17_2_3(), &refs, &last));
    assert!(text.contains("outside the 24-byte blob"), "{text}");
    // The last byte of the blob is inside it but starts no instruction.
    last.body.as_mut().unwrap().functions[1].references = vec![CodeRef {
        entry: 1,
        offset: 23,
    }];
    let text = error_text(serialize_after_code(v17_2_3(), &refs, &last));
    assert!(text.contains("not the start of an instruction"), "{text}");
    // A variable and a function cannot share an instruction either.
    let mut shared = func_value(true);
    shared.body.as_mut().unwrap().functions[0].references = vec![LAST_A];
    let mut w = FormWriter::new(v17_2_3(), 1);
    w.push(&strg()).unwrap();
    w.push(&refs).unwrap();
    w.push(&vari_v15().0).unwrap();
    w.push(&shared).unwrap();
    let text = error_text(w.finish());
    assert!(text.contains("both reference"), "{text}");
}

/// A complete file from typed values only: STRG, CODE, VARI and FUNC pushed to a
/// `FormWriter`, no file offset anywhere in the typed values. The golden is the four
/// goldens above behind a FORM envelope laid out by `assemble_form`.
///
/// ```text
/// 136 CODE content (96)   232 VARI header   240 VARI content (72)
/// 312 FUNC header   320 FUNC content (60)   380 end
/// ```
#[test]
fn complete_file_from_typed_values() {
    let (code, code_golden) = refs_code();
    let (vari, vari_golden) = vari_v15();
    let func = func_value(true);
    let func_bytes = func_golden(160, 172, true);
    let v = v17_2_3();

    let mut w = FormWriter::new(v, 1);
    w.push(&strg()).unwrap();
    w.push(&code).unwrap();
    w.push(&vari).unwrap();
    w.push(&func).unwrap();
    let file = w.finish().unwrap();

    let expected = raw_file(&[
        (b"CODE", code_golden.clone()),
        (b"VARI", vari_golden.clone()),
        (b"FUNC", func_bytes.clone()),
    ]);
    assert_eq!(file, expected);
    assert_eq!(file.len(), 380);

    // And back: every chunk of the file parses to the typed value.
    let index = ChunkIndex::parse(&file).unwrap();
    let cx = ParseCx::new(&file, &index, v);
    assert_eq!(Code::parse(&cx, slice_of(&index, b"CODE")).unwrap(), code);
    assert_eq!(Vari::parse(&cx, slice_of(&index, b"VARI")).unwrap(), vari);
    assert_eq!(Func::parse(&cx, slice_of(&index, b"FUNC")).unwrap(), func);
}

// ---------------------------------------------------------------------------------
// FUNC: version probe (UndertaleChunks.cs:1831-1883)
// ---------------------------------------------------------------------------------

/// A CODE chunk of `len` bytes starting at 136: a count word, then zeros (alignment
/// padding is all the tail of a count-0 chunk can be). Only CODE's first word, its count,
/// matters to FUNC's probe.
fn code_stub(count: u32, len: usize) -> Vec<u8> {
    let mut out = words(&[count]);
    out.resize(len, 0);
    out
}

/// Run FUNC's probe on a file STRG, CODE (stub, 32 bytes, so FUNC's content starts at 176),
/// FUNC (given content).
fn probe_func(
    v: FormatVersion,
    code: Option<Vec<u8>>,
    func: Vec<u8>,
) -> datawin::Result<FormatVersion> {
    let mut chunks = vec![];
    if let Some(code) = code {
        chunks.push((b"CODE", code));
    }
    chunks.push((b"FUNC", func));
    let file = raw_file(&chunks);
    let index = ChunkIndex::parse(&file).unwrap();
    let cx = ParseCx::new(&file, &index, v);
    Func::detect_version(&cx, slice_of(&index, b"FUNC"))?;
    Ok(cx.version())
}

fn two_functions() -> Vec<u8> {
    words(&[2, P_A, 0, 0xFFFF_FFFF, P_BB, 0, 0xFFFF_FFFF])
}

#[test]
fn func_probe_2024_8() {
    let v = v17_2_3();
    let released = |v: FormatVersion| runtime(v);

    // The chunk ends right after the function list: no code locals at all.
    let one = words(&[1, P_A, 0, 0xFFFF_FFFF]);
    assert_eq!(
        released(probe_func(v, Some(code_stub(1, 32)), one).unwrap()),
        (2024, 8, 0, 0)
    );

    // An empty code locals list (count 0) looks like 4 bytes of padding: without a code
    // entry that is not proof of 2024.8.
    let mut with_locals = two_functions();
    with_locals.extend(words(&[0]));
    assert_eq!(
        released(probe_func(v, Some(code_stub(0, 32)), with_locals.clone()).unwrap()),
        (2, 3, 0, 0)
    );
    // With a code entry the same bytes are taken for padding (UndertaleChunks.cs:1873-1879).
    assert_eq!(
        released(probe_func(v, Some(code_stub(1, 32)), with_locals).unwrap()),
        (2024, 8, 0, 0)
    );
    // A non-empty list can't be padding.
    let mut filled = two_functions();
    filled.extend(words(&[1, 1, P_A, 0, P_BB]));
    assert_eq!(
        released(probe_func(v, Some(code_stub(1, 32)), filled).unwrap()),
        (2, 3, 0, 0)
    );

    // FUNC content starts at 176. Two functions end at 176 + 28 = 204; zero padding to the
    // 16-byte alignment is 4 bytes, which only proves 2024.8 if there is a code entry.
    let mut padded = two_functions();
    padded.extend([0; 4]);
    assert_eq!(
        released(probe_func(v, Some(code_stub(1, 32)), padded.clone()).unwrap()),
        (2024, 8, 0, 0)
    );
    assert_eq!(
        released(probe_func(v, Some(code_stub(0, 32)), padded.clone()).unwrap()),
        (2, 3, 0, 0)
    );
    // A YYC CODE chunk has CodeCount -1.
    assert_eq!(
        released(probe_func(v, Some(vec![]), padded.clone()).unwrap()),
        (2, 3, 0, 0)
    );
    // UMT dereferences the missing CODE chunk there. Without CODE, FUNC's content starts at
    // 136, so 12 zero bytes reach the alignment at 176.
    let mut padded_12 = two_functions();
    padded_12.extend([0; 12]);
    assert!(matches!(
        probe_func(v, None, padded_12).unwrap_err(),
        Error::ChunkNotFound { .. }
    ));

    // A non-zero byte in the padding: it can't be padding.
    let mut dirty = two_functions();
    dirty.extend([0, 0, 7, 0]);
    assert_eq!(
        released(probe_func(v, Some(code_stub(1, 32)), dirty).unwrap()),
        (2, 3, 0, 0)
    );

    // Irrelevant: already 2024.8, bytecode 14, or an empty chunk.
    let later = version(17, (2024, 9, 0, 0));
    assert_eq!(
        released(
            probe_func(
                later,
                Some(code_stub(1, 32)),
                words(&[1, P_A, 0, 0xFFFF_FFFF])
            )
            .unwrap()
        ),
        (2024, 9, 0, 0)
    );
    assert_eq!(
        released(probe_func(v14(), Some(code_stub(1, 32)), words(&[P_A, 0, 0xFFFF_FFFF])).unwrap()),
        (1, 0, 0, 0)
    );
    assert_eq!(
        released(probe_func(v, Some(code_stub(1, 32)), vec![]).unwrap()),
        (2, 3, 0, 0)
    );
}

/// A bytecode 15 CODE chunk with one root entry holding `bytecode`, laid out like
/// `code_v15`'s entries: count at 136, pointer 140, blob at 144, entry at 144 + len.
fn code_with_bytecode(bytecode: &[u8]) -> Vec<u8> {
    let len = bytecode.len() as u32;
    let entry = 144 + len;
    let mut out = words(&[1, entry]);
    out.extend_from_slice(bytecode);
    out.extend(words(&[P_A, len, 0, neg(144 - (entry as i32 + 12)), 0]));
    out
}

/// Run CODE's instruction scan (both UMT passes) over `bytecode`.
fn scan_bytecode(bytecode: &[u8]) -> datawin::Result<()> {
    let file = raw_file(&[(b"CODE", code_with_bytecode(bytecode))]);
    let index = ChunkIndex::parse(&file).unwrap();
    let cx = ParseCx::new(&file, &index, v15());
    Code::detect_version(&cx, slice_of(&index, b"CODE"))
}

/// The instruction scan refuses exactly what `bytecode::decode` refuses: a push whose third
/// byte has bits outside its low nibble unless the low nibble is Int16. UndertaleModTool's
/// reader (UndertaleCode.cs:745) would read no operand for it where its writer and size
/// (:562-596, :1165-1185) count one, so following it would put the scan's instruction
/// starts somewhere `decode` does not.
#[test]
fn scan_refuses_pushes_with_high_nibble_bits_unless_int16() {
    for kind in [0xC0u32, 0xC1, 0xC2, 0xC3, 0x84] {
        for low in [0u32, 2, 3, 5, 6] {
            for high in [2u32, 8] {
                let word = (kind << 24) | (((high << 4) | low) << 16);
                let mut bytes = words(&[word]);
                bytes.extend_from_slice(&[0; 8]);
                let err = scan_bytecode(&bytes).unwrap_err().to_string();
                assert!(
                    err.contains("offset 0x90")
                        && err.contains(":745")
                        && err.contains(":562-596")
                        && err.contains("1165-1185"),
                    "{kind:#x} {high:#x}{low:x}: {err}"
                );
                // The same bytes through `decode` give the same refusal.
                let derr = datawin::bytecode::decode::decode(&bytes)
                    .unwrap_err()
                    .to_string();
                let cited = |s: &str| s.split("contradicts itself").nth(1).map(str::to_owned);
                assert_eq!(cited(&err), cited(&derr), "{kind:#x} {high:#x}{low:x}");
            }
        }
        // Int16 with high bits: no operand on any side, so the scan accepts it.
        let word = (kind << 24) | (0x2F << 16) | 0x1234;
        scan_bytecode(&words(&[word])).unwrap();
        // A plain push of a Variable (high nibble 0) still scans with its operand.
        let word = (kind << 24) | (0x05 << 16);
        scan_bytecode(&words(&[word, 0])).unwrap();
    }
}

/// The scan steps over the one operand word of a push of Float or Boolean, as
/// `bytecode::decode` does (runner measurements, `docs/gamemaker-runner-probes.md`), and refuses a
/// nibble that is no data type.
#[test]
fn scan_handles_float_and_bool_pushes_and_refuses_unknown_nibbles() {
    for kind in [0xC0u32, 0xC1, 0xC2, 0xC3, 0x84] {
        for low in [1u32, 4] {
            let word = (kind << 24) | (low << 16);
            // The operand word, then a `ret`, which must be the next instruction.
            let bytes = words(&[word, 0x1234_5678, 0x9C00_0000]);
            scan_bytecode(&bytes).unwrap();
            let decoded = datawin::bytecode::decode::decode(&bytes).unwrap();
            assert_eq!(decoded.len(), 2, "{kind:#x} {low:x}");
        }
        for low in [7u32, 0xE] {
            let word = (kind << 24) | (low << 16);
            let bytes = words(&[word, 0, 0]);
            let err = scan_bytecode(&bytes).unwrap_err().to_string();
            assert!(
                err.contains("offset 0x90")
                    && err.contains("1165-1185")
                    && err.contains("unestablished"),
                "{kind:#x} {low:x}: {err}"
            );
            let derr = datawin::bytecode::decode::decode(&bytes)
                .unwrap_err()
                .to_string();
            let cited = |s: &str| s.split("contradicts itself").nth(1).map(str::to_owned);
            assert_eq!(cited(&err), cited(&derr), "{kind:#x} {low:x}");
        }
    }
}

/// A file holding Float and Boolean pushes parses and serializes to the same bytes, the pushes
/// keeping their operand word.
#[test]
fn float_and_bool_pushes_survive_a_whole_file_round_trip() {
    use datawin::bytecode::decode::{Instruction, Operand};
    use datawin::bytecode::opcode::Opcode;
    use datawin::bytecode::types::DataType;
    use datawin::chunks::code::{Code, CodeBody, CodeEntry, CodeHeader};
    use datawin::chunks::gen8::{FunctionClassification, Gen8, InfoFlags};
    use datawin::chunks::strg::Strg;
    use datawin::form::Form;
    use datawin::{Branch, BytecodeVersion, FormatVersion, RuntimeVersion};

    let ins = |offset, opcode, type1, operand| Instruction {
        offset,
        opcode,
        type1,
        type2: DataType::Double,
        operand,
    };
    let bytes = datawin::bytecode::encode::encode(&[
        ins(0, Opcode::Push, DataType::Float, Operand::Word(0x3F80_0000)),
        ins(8, Opcode::Push, DataType::Bool, Operand::Word(1)),
        ins(16, Opcode::Ret, DataType::Double, Operand::None),
    ])
    .unwrap();
    let version = FormatVersion::new(
        BytecodeVersion(15),
        RuntimeVersion::new(1, 0, 0, 1255),
        Branch::Pre2022,
    );
    let mut strg = Strg::new();
    let name = strg.push("gml_Script_pushes");
    let mut form = Form::new(version);
    form.push(Gen8 {
        is_debug_disabled: false,
        bytecode_version: version.bytecode,
        padding: 0,
        filename: name,
        config: name,
        last_obj: 0,
        last_tile: 0,
        game_id: 1,
        guid: [0; 16],
        name,
        major: 1,
        minor: 0,
        release: 0,
        build: 1255,
        default_window_width: 640,
        default_window_height: 480,
        info: InfoFlags::empty(),
        license_crc32: 0,
        license_md5: [0; 16],
        timestamp: 0,
        display_name: name,
        active_targets: 0,
        function_classifications: FunctionClassification::empty(),
        steam_app_id: 0,
        debugger_port: Some(0),
        room_order: Vec::new(),
        gms2: None,
    });
    form.push(strg);
    form.push(Code {
        entries: Some(vec![CodeEntry {
            name,
            header: Some(CodeHeader {
                locals_count: 0,
                args_count: 0,
                weird_local_flag: false,
                offset: 0,
            }),
            body: CodeBody::Root(bytes.clone()),
        }]),
    });
    let file = form.to_bytes().unwrap();
    let parsed = Form::parse(&file).unwrap();
    assert_eq!(parsed.to_bytes().unwrap(), file);
    let code = parsed.get::<Code>().unwrap();
    assert!(matches!(&code.entries().first().unwrap().body, CodeBody::Root(b) if *b == bytes));
}
