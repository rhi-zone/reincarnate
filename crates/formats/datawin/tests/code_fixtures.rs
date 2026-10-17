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
use datawin::chunks::code::{Code, CodeBody, CodeEntry, CodeHeader};
use datawin::chunks::func::{
    CodeLocals, Func, FuncBody, FunctionEntry, FunctionReference, LocalVar,
};
use datawin::chunks::strg::Strg;
use datawin::chunks::vari::{Reference, Vari, VariBody, VariCounts, VariableEntry, VariableScope};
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
                    references: Some(Reference {
                        occurrences: 3,
                        first_address: 0x3000,
                    }),
                },
                VariableEntry {
                    name: BB,
                    scope: Some(VariableScope {
                        instance_type: -7,
                        var_id: 0,
                    }),
                    references: None,
                },
            ],
        }),
    };
    // UndertaleChunks.cs:1766-1771 header; UndertaleVariable.cs:42-55 entries: name,
    // instance type (int), var id, occurrences, first address (-1 without occurrences).
    let golden = words(&[
        10,
        20,
        30,
        P_A,
        neg(-1),
        5,
        3,
        0x3000,
        P_BB,
        neg(-7),
        0,
        0,
        0xFFFF_FFFF,
    ]);
    (value, golden)
}

#[test]
fn vari_bytecode_15_16_17() {
    let (value, golden) = vari_v15();
    for v in [v15(), v16(), v17_2_3(), v17_2024_8()] {
        check(v, &value, &golden);
    }
}

/// Bytecode 14: no header and 12-byte entries (UndertaleChunks.cs:1788-1797, 1812-1818).
#[test]
fn vari_bytecode_14() {
    let value = Vari {
        body: Some(VariBody {
            counts: None,
            variables: vec![
                VariableEntry {
                    name: A,
                    scope: None,
                    references: Some(Reference {
                        occurrences: 3,
                        first_address: 0x3000,
                    }),
                },
                VariableEntry {
                    name: BB,
                    scope: None,
                    references: None,
                },
            ],
        }),
    };
    let golden = words(&[P_A, 3, 0x3000, P_BB, 0, 0xFFFF_FFFF]);
    check(v14(), &value, &golden);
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
    assert_eq!(
        parse::<Vari>(v17_2_3(), &[(b"VARI", golden)]).unwrap(),
        value
    );
}

#[test]
fn vari_parse_errors() {
    let (_, golden) = vari_v15();
    // A non-zero byte in the tail.
    let mut tail = golden.clone();
    tail.extend_from_slice(&[0, 9, 0, 0]);
    assert!(parse::<Vari>(v15(), &[(b"VARI", tail)]).is_err());
    // No occurrences but an address (UndertaleVariable.cs:74-75).
    let mut bad = golden.clone();
    bad[48..52].copy_from_slice(&5u32.to_le_bytes());
    assert!(parse::<Vari>(v15(), &[(b"VARI", bad)]).is_err());
    // Occurrences but no address.
    let mut bad = golden.clone();
    bad[28..32].copy_from_slice(&0xFFFF_FFFFu32.to_le_bytes());
    assert!(parse::<Vari>(v15(), &[(b"VARI", bad)]).is_err());
    // An instance type that does not fit UMT's `short` enum.
    let mut bad = golden.clone();
    bad[16..20].copy_from_slice(&0x1_0000u32.to_le_bytes());
    assert!(parse::<Vari>(v15(), &[(b"VARI", bad)]).is_err());
    // Bytecode outside 14..=17.
    let err = parse::<Vari>(version(13, (1, 0, 0, 0)), &[(b"VARI", golden)]).unwrap_err();
    assert!(matches!(err, Error::UnsupportedVersion { .. }), "{err}");
}

#[test]
fn vari_serialize_refusals() {
    let (value, _) = vari_v15();
    // Header and scope in a bytecode 14 file.
    assert!(serialize(v14(), &value).is_err());
    // No header in a bytecode 15 file.
    let mut headerless = value.clone();
    headerless.body.as_mut().unwrap().counts = None;
    assert!(serialize(v15(), &headerless).is_err());
    // No scope in a bytecode 15 file.
    let mut scopeless = value.clone();
    scopeless.body.as_mut().unwrap().variables[0].scope = None;
    assert!(serialize(v15(), &scopeless).is_err());
    // A chain of length 0.
    let mut zero = value.clone();
    zero.body.as_mut().unwrap().variables[0].references = Some(Reference {
        occurrences: 0,
        first_address: 1,
    });
    assert!(serialize(v15(), &zero).is_err());
    let err = serialize(version(18, (1, 0, 0, 0)), &value).unwrap_err();
    assert!(matches!(err, Error::UnsupportedVersion { .. }), "{err}");
}

// ---------------------------------------------------------------------------------
// FUNC
// ---------------------------------------------------------------------------------

fn func_value(first_address: u32, with_locals: bool) -> Func {
    Func {
        body: Some(FuncBody {
            functions: vec![
                FunctionEntry {
                    name: A,
                    references: Some(FunctionReference {
                        occurrences: 2,
                        first_address,
                    }),
                },
                FunctionEntry {
                    name: BB,
                    references: None,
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

/// Before 2.3 the address word is the instruction's own address; code locals follow
/// (UndertaleChunks.cs:1900-1901, UndertaleFunction.cs:45-59, 138-146).
#[test]
fn func_bytecode_15_16_before_2_3() {
    let golden = words(&[
        2,
        P_A,
        2,
        0x2000,
        P_BB,
        0,
        0xFFFF_FFFF,
        1,
        // code locals: count of locals, name, then (index, name) pairs
        1,
        P_CCC,
        0,
        P_DDDD,
    ]);
    for v in [v15(), v16()] {
        check(v, &func_value(0x2000, true), &golden);
    }
}

/// From 2.3 the word points at the operand, 4 bytes past the instruction
/// (UndertaleFunction.cs:52-55, 68-71).
#[test]
fn func_from_2_3_address_points_at_the_operand() {
    let golden = words(&[
        2,
        P_A,
        2,
        0x2004,
        P_BB,
        0,
        0xFFFF_FFFF,
        1,
        1,
        P_CCC,
        0,
        P_DDDD,
    ]);
    check(v17_2_3(), &func_value(0x2000, true), &golden);
    // 2.2.2 is still before the change: the runtime comparison is `IsVersionAtLeast(2, 3)`.
    let v = version(17, (2, 2, 2, 302));
    let bytes = serialize(v, &func_value(0x2000, true)).unwrap();
    assert_eq!(&bytes[12..16], &0x2000u32.to_le_bytes());
}

/// 2024.8 removed the code locals list (UndertaleChunks.cs:1900-1901).
#[test]
fn func_2024_8_has_no_code_locals() {
    let golden = words(&[2, P_A, 2, 0x2004, P_BB, 0, 0xFFFF_FFFF]);
    check(v17_2024_8(), &func_value(0x2000, false), &golden);
    // A value that has code locals cannot be written there.
    assert!(serialize(v17_2024_8(), &func_value(0x2000, true)).is_err());
}

/// Bytecode 14: a flat list without a count, no code locals (UndertaleChunks.cs:1892-1896,
/// 1919-1927).
#[test]
fn func_bytecode_14_flat_list() {
    let value = func_value(0x2000, false);
    let golden = words(&[P_A, 2, 0x2000, P_BB, 0, 0xFFFF_FFFF]);
    check(v14(), &value, &golden);
    assert!(serialize(v14(), &func_value(0x2000, true)).is_err());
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
    let golden = words(&[2, P_A, 2, 0x2000, P_BB, 0, 0xFFFF_FFFF, 0]);
    // Tail padding is ignored, a non-zero tail is not.
    let mut padded = golden.clone();
    padded.extend_from_slice(&[0; 8]);
    assert!(parse::<Func>(v15(), &[(b"FUNC", padded)]).is_ok());
    let mut dirty = golden.clone();
    dirty.extend_from_slice(&[0, 0, 1, 0]);
    assert!(parse::<Func>(v15(), &[(b"FUNC", dirty)]).is_err());
    // No occurrences but an address (UndertaleFunction.cs:74-78).
    let mut bad = golden.clone();
    bad[24..28].copy_from_slice(&5u32.to_le_bytes());
    assert!(parse::<Func>(v15(), &[(b"FUNC", bad)]).is_err());
    // Occurrences with a null address word (and one that underflows after the 2.3 -4).
    let mut bad = golden.clone();
    bad[12..16].copy_from_slice(&0u32.to_le_bytes());
    assert!(parse::<Func>(v15(), &[(b"FUNC", bad.clone())]).is_err());
    assert!(parse::<Func>(v17_2_3(), &[(b"FUNC", bad)]).is_err());
    // A function count larger than the chunk.
    let mut big = golden.clone();
    big[0..4].copy_from_slice(&1000u32.to_le_bytes());
    assert!(parse::<Func>(v15(), &[(b"FUNC", big)]).is_err());
    let err = parse::<Func>(version(18, (1, 0, 0, 0)), &[(b"FUNC", golden)]).unwrap_err();
    assert!(matches!(err, Error::UnsupportedVersion { .. }), "{err}");
}

#[test]
fn func_serialize_refusals() {
    let mut zero = func_value(0x2000, true);
    zero.body.as_mut().unwrap().functions[0].references = Some(FunctionReference {
        occurrences: 0,
        first_address: 1,
    });
    assert!(serialize(v15(), &zero).is_err());
    let mut overflow = func_value(u32::MAX - 2, true);
    assert!(serialize(v17_2_3(), &overflow).is_err());
    overflow.body.as_mut().unwrap().functions[0].references = None;
    assert!(serialize(v17_2_3(), &overflow).is_ok());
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
