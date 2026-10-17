//! Fixture tests for the graphics chunks (SPRT, BGND, TPAG, TXTR, TGIN, EMBI,
//! FONT, SHDR).
//!
//! Each layout test builds a typed value by hand, serializes it with
//! `FormWriter` and compares the chunk's bytes with a golden byte sequence that
//! is written out here word by word from UndertaleModTool's layout (commit
//! f43e12c445c37d50dc6244caa12ccab232983f3f; the citations are in the chunk
//! modules and next to each golden). Absolute pointers in the goldens are
//! computed from the layout of the surrounding file by hand (see `Layout`), not
//! taken from the serializer. Every golden is then parsed back.
//!
//! GEN8 and the other chunks owned elsewhere are not involved: tests use an
//! explicit `FormatVersion` and `ParseCx`.

use datawin::chunk::{ChunkData, ChunkSlice};
use datawin::chunks::strg::Strg;
use datawin::chunks::tpag::{TexturePageItem, Tpag};
use datawin::context::ParseCx;
use datawin::error::Error;
use datawin::reader::ChunkIndex;
use datawin::string_table::StringRef;
use datawin::version::{Branch, BytecodeVersion, FormatVersion, RuntimeVersion};
use datawin::writer::{assemble_form, extract_chunks, FormWriter, OutputChunk};

// ---------------------------------------------------------------------------
// Versions
// ---------------------------------------------------------------------------

/// A GameMaker Studio 1 file of the given bytecode version (14, 15 or 16).
fn gms1(bytecode: u8) -> FormatVersion {
    FormatVersion::new(
        BytecodeVersion(bytecode),
        RuntimeVersion::new(1, 0, 0, 1757),
        Branch::Pre2022,
    )
}

/// A bytecode 17 file at the given runtime version and branch.
fn gms2(runtime: (u32, u32, u32, u32), branch: Branch) -> FormatVersion {
    FormatVersion::new(
        BytecodeVersion(17),
        RuntimeVersion::new(runtime.0, runtime.1, runtime.2, runtime.3),
        branch,
    )
}

/// Non-LTS at the given version (`Branch::Post2022`).
fn gm(runtime: (u32, u32, u32, u32)) -> FormatVersion {
    gms2(runtime, Branch::Post2022)
}

/// Pre-2022 branch at the given version (2.x files).
fn gms2_old(runtime: (u32, u32, u32, u32)) -> FormatVersion {
    gms2(runtime, Branch::Pre2022)
}

// ---------------------------------------------------------------------------
// Little-endian byte builder for goldens
// ---------------------------------------------------------------------------

/// Builds a golden byte sequence. `base` is the absolute file offset of the
/// first byte, so that alignment is absolute, as in UndertaleModTool's writer.
struct B {
    base: usize,
    v: Vec<u8>,
}

impl B {
    fn at(base: usize) -> Self {
        Self {
            base,
            v: Vec::new(),
        }
    }
    fn pos(&self) -> usize {
        self.base + self.v.len()
    }
    fn u8(mut self, x: u8) -> Self {
        self.v.push(x);
        self
    }
    fn u16(mut self, x: u16) -> Self {
        self.v.extend_from_slice(&x.to_le_bytes());
        self
    }
    fn i16(mut self, x: i16) -> Self {
        self.v.extend_from_slice(&x.to_le_bytes());
        self
    }
    fn u32(mut self, x: u32) -> Self {
        self.v.extend_from_slice(&x.to_le_bytes());
        self
    }
    fn i32(mut self, x: i32) -> Self {
        self.v.extend_from_slice(&x.to_le_bytes());
        self
    }
    fn i64(mut self, x: i64) -> Self {
        self.v.extend_from_slice(&x.to_le_bytes());
        self
    }
    fn f32(mut self, x: f32) -> Self {
        self.v.extend_from_slice(&x.to_le_bytes());
        self
    }
    fn bytes(mut self, x: &[u8]) -> Self {
        self.v.extend_from_slice(x);
        self
    }
    fn zeros(mut self, n: usize) -> Self {
        self.v.extend(std::iter::repeat_n(0u8, n));
        self
    }
    /// Zero padding to an absolute multiple of `n`.
    fn align(mut self, n: usize) -> Self {
        while !self.pos().is_multiple_of(n) {
            self.v.push(0);
        }
        self
    }
    fn done(self) -> Vec<u8> {
        self.v
    }
}

// ---------------------------------------------------------------------------
// File construction
// ---------------------------------------------------------------------------

/// Strings every fixture file carries, in STRG order.
const STRINGS: [&str; 24] = [
    "alpha",
    "beta",
    "gamma",
    "delta",
    "eps",
    "zeta",
    "eta",
    "theta",
    // Sequence track model names (UndertaleSequence.cs:543-581), indices 8..
    "GMGroupTrack",
    "GMRealTrack",
    "GMGraphicTrack",
    "GMSpriteFramesTrack",
    "GMAnimCurve",
    "GMTextTrack",
    "GMColourTrack",
    "GMAudioTrack",
    "GMBoolTrack",
    "GMStringTrack",
    "GMInstanceTrack",
    "GMSequenceTrack",
    "GMParticleTrack",
    "GMAudioEffectTrack",
    "GMClipMaskTrack",
    "GMAssetTrack",
];

fn strg() -> Strg {
    let mut s = Strg::new();
    for x in STRINGS {
        s.push(x);
    }
    s
}

/// A TPAG chunk of `n` distinct items.
fn tpag(n: usize) -> Tpag {
    Tpag {
        items: (0..n).map(|i| Some(item(i as u16))).collect(),
        padded_to_4: false,
    }
}

fn item(k: u16) -> TexturePageItem {
    TexturePageItem {
        source_x: k,
        source_y: k + 1,
        source_width: k + 2,
        source_height: k + 3,
        target_x: k + 4,
        target_y: k + 5,
        target_width: k + 6,
        target_height: k + 7,
        render_width: k + 8,
        render_height: k + 9,
        texture_page_id: k as i16 + 10,
    }
}

/// Absolute addresses in a fixture file, derived by hand from the documented
/// layouts of STRG (`UndertaleAlignUpdatedListChunk`, strings aligned to 4,
/// each `u32 length, bytes, NUL`; pointers address the characters) and TPAG
/// (`u32 count`, pointers, then 22-byte items back to back).
struct Layout {
    /// Absolute offset of the first content byte of the chunk under test.
    start: usize,
    /// Address stored in a reference to string `i` of [`STRINGS`].
    strings: Vec<u32>,
    /// Address stored in a reference to TPAG item `i`.
    tpag: Vec<u32>,
}

impl Layout {
    fn new(index: &ChunkIndex, tpag_n: usize, start: usize) -> Self {
        let strg_start = index.find(b"STRG").expect("STRG").data_offset();
        let mut pos = strg_start + 4 + 4 * STRINGS.len();
        let mut strings = Vec::new();
        for s in STRINGS {
            pos = pos.next_multiple_of(4);
            strings.push((pos + 4) as u32);
            pos += 4 + s.len() + 1;
        }
        let tpag = match index.find(b"TPAG") {
            Some(e) => (0..tpag_n)
                .map(|i| (e.data_offset() + 4 + 4 * tpag_n + 22 * i) as u32)
                .collect(),
            None => Vec::new(),
        };
        Self {
            start,
            strings,
            tpag,
        }
    }

    fn s(&self, i: usize) -> u32 {
        self.strings[i]
    }

    fn t(&self, i: usize) -> u32 {
        self.tpag[i]
    }

    fn b(&self) -> B {
        B::at(self.start)
    }
}

/// STRG, then (when `tpag_n > 0`) a TPAG of `tpag_n` items, then `value`.
fn typed_file<T: ChunkData>(
    version: FormatVersion,
    align: usize,
    tpag_n: usize,
    value: &T,
) -> (Vec<u8>, Layout) {
    let mut w = FormWriter::new(version, align);
    w.push(&strg()).expect("STRG");
    if tpag_n > 0 {
        w.push(&tpag(tpag_n)).expect("TPAG");
    }
    w.push(value).expect("chunk under test");
    let file = w.finish().expect("finish");
    let index = ChunkIndex::parse(&file).expect("index");
    let start = index.find(&T::MAGIC).expect("chunk").data_offset();
    let layout = Layout::new(&index, tpag_n, start);
    (file, layout)
}

/// STRG, a TPAG of `tpag_n` items (when > 0), then the raw chunk `magic` with
/// the content `content` builds for the chunk's absolute start.
fn raw_file(
    version: FormatVersion,
    align: usize,
    tpag_n: usize,
    magic: [u8; 4],
    content: impl FnOnce(&Layout) -> Vec<u8>,
) -> (Vec<u8>, Layout) {
    let mut w = FormWriter::new(version, align);
    w.push(&strg()).expect("STRG");
    if tpag_n > 0 {
        w.push(&tpag(tpag_n)).expect("TPAG");
    }
    let base = w.finish().expect("finish");
    let index = ChunkIndex::parse(&base).expect("index");
    let mut chunks = extract_chunks(&index, &base).expect("chunks");
    let last = chunks.last_mut().expect("chunks");
    let last_entry = index.chunks().last().expect("chunks");
    let end = last_entry.data_offset() + last_entry.size;
    let padded = if align > 1 {
        end.next_multiple_of(align)
    } else {
        end
    };
    last.data.resize(last.data.len() + (padded - end), 0);
    let start = padded + 8;
    let layout = Layout::new(&index, tpag_n, start);
    chunks.push(OutputChunk {
        magic,
        data: content(&layout),
    });
    (assemble_form(&chunks).expect("assemble"), layout)
}

fn slice_of(index: &ChunkIndex, magic: &[u8; 4]) -> ChunkSlice {
    let e = index.find(magic).expect("chunk");
    ChunkSlice {
        start: e.data_offset(),
        end: e.data_offset() + e.size,
    }
}

/// The content bytes of chunk `magic`.
fn content_of(file: &[u8], magic: &[u8; 4]) -> Vec<u8> {
    let index = ChunkIndex::parse(file).expect("index");
    let s = slice_of(&index, magic);
    file[s.start..s.end].to_vec()
}

/// Parse chunk `T` of `file` at `version`.
fn parse<T: ChunkData>(file: &[u8], version: FormatVersion) -> datawin::Result<T> {
    let index = ChunkIndex::parse(file)?;
    let cx = ParseCx::new(file, &index, version);
    T::parse(&cx, slice_of(&index, &T::MAGIC))
}

/// Run `T::detect_version` of `file` starting at `version`; the version found.
fn detect<T: ChunkData>(file: &[u8], version: FormatVersion) -> datawin::Result<FormatVersion> {
    let index = ChunkIndex::parse(file)?;
    let cx = ParseCx::new(file, &index, version);
    T::detect_version(&cx, slice_of(&index, &T::MAGIC))?;
    Ok(cx.version())
}

/// Serialize `value` at `version`, require the golden bytes `golden` builds,
/// and parse them back to an equal value.
fn check<T: ChunkData + PartialEq + std::fmt::Debug>(
    version: FormatVersion,
    align: usize,
    tpag_n: usize,
    value: &T,
    golden: impl Fn(&Layout) -> Vec<u8>,
) {
    let (file, layout) = typed_file(version, align, tpag_n, value);
    let expected = golden(&layout);
    let got = content_of(&file, &T::MAGIC);
    assert_eq!(
        got, expected,
        "serialized bytes differ from the golden at {:?}",
        version
    );
    // Parse the golden bytes in a file the golden defines.
    let (raw, _) = raw_file(version, align, tpag_n, T::MAGIC, |l| golden(l));
    let parsed = parse::<T>(&raw, version).expect("parse golden");
    assert_eq!(&parsed, value, "parsed golden differs at {:?}", version);
}

/// The error parsing `content` as chunk `T` gives.
fn parse_raw_err<T: ChunkData + std::fmt::Debug>(
    version: FormatVersion,
    align: usize,
    tpag_n: usize,
    content: impl FnOnce(&Layout) -> Vec<u8>,
) -> Error {
    let (raw, _) = raw_file(version, align, tpag_n, T::MAGIC, content);
    parse::<T>(&raw, version).expect_err("parse must fail")
}

fn assert_unsupported(e: &Error, needle: &str) {
    match e {
        Error::Unsupported { message, .. } => {
            assert!(message.contains(needle), "{message:?} lacks {needle:?}")
        }
        e => panic!("expected Unsupported({needle:?}), got {e}"),
    }
}

fn assert_parse_error(e: &Error, needle: &str) {
    match e {
        Error::Parse { message, .. } => {
            assert!(message.contains(needle), "{message:?} lacks {needle:?}")
        }
        e => panic!("expected a parse error containing {needle:?}, got {e}"),
    }
}

/// The four bytecode families a version-independent layout is checked under.
fn all_families() -> [FormatVersion; 4] {
    [gms1(14), gms1(15), gms1(16), gm((2023, 2, 0, 0))]
}

/// Chunk alignment of a family: GMS2 pads chunks to 16.
fn align_of(v: FormatVersion) -> usize {
    if v.pads_chunks() {
        16
    } else {
        1
    }
}

// ===========================================================================
// TPAG (UndertaleChunks.cs:1643-1686, Models/UndertaleTexturePageItem.cs:90-120)
// ===========================================================================

fn item_bytes(b: B, k: u16) -> B {
    let it = item(k);
    b.u16(it.source_x)
        .u16(it.source_y)
        .u16(it.source_width)
        .u16(it.source_height)
        .u16(it.target_x)
        .u16(it.target_y)
        .u16(it.target_width)
        .u16(it.target_height)
        .u16(it.render_width)
        .u16(it.render_height)
        .i16(it.texture_page_id)
}

#[test]
fn tpag_layout_with_a_null_slot_in_every_family() {
    // count, three pointers (the middle one null), then the two present items
    // back to back (UndertaleLists.cs:422-490).
    for v in all_families() {
        // 4 + 12 + 44 = 60 bytes: a multiple of 4, so a parse reads the flag as
        // set (the padding it stands for is empty).
        let value = Tpag {
            items: vec![Some(item(1)), None, Some(item(2))],
            padded_to_4: true,
        };
        check(v, align_of(v), 0, &value, |l| {
            let first = l.start as u32 + 4 + 12;
            let b = l.b().u32(3).u32(first).u32(0).u32(first + 22);
            item_bytes(item_bytes(b, 1), 2).done()
        });
    }
}

#[test]
fn tpag_padding_to_four_bytes_follows_the_flag() {
    // One 22-byte item after count and pointer is 30 bytes; with the
    // IsTPAG4ByteAligned padding the writer adds zeros to the next multiple of
    // 4 of the absolute position (UndertaleChunks.cs:1651-1656).
    let v = gms1(15);
    let mut value = Tpag {
        items: vec![Some(item(7))],
        padded_to_4: true,
    };
    check(v, 1, 0, &value, |l| {
        item_bytes(l.b().u32(1).u32(l.start as u32 + 8), 7)
            .align(4)
            .done()
    });
    value.padded_to_4 = false;
    check(v, 1, 0, &value, |l| {
        item_bytes(l.b().u32(1).u32(l.start as u32 + 8), 7).done()
    });
}

#[test]
fn tpag_parse_takes_the_flag_from_the_chunk_length() {
    // UndertaleChunkTPAG.UnserializeChunk: IsTPAG4ByteAligned is `Length % 4 == 0`
    // (UndertaleChunks.cs:1661-1664).
    let v = gms1(15);
    let (file, _) = raw_file(v, 1, 0, *b"TPAG", |l| {
        item_bytes(l.b().u32(1).u32(l.start as u32 + 8), 3).done()
    });
    assert!(!parse::<Tpag>(&file, v).unwrap().padded_to_4);
    let (file, _) = raw_file(v, 1, 0, *b"TPAG", |l| {
        item_bytes(l.b().u32(1).u32(l.start as u32 + 8), 3)
            .zeros(2)
            .done()
    });
    assert!(parse::<Tpag>(&file, v).unwrap().padded_to_4);
}

#[test]
fn tpag_refuses_a_pointer_that_is_not_where_the_item_is() {
    let e = parse_raw_err::<Tpag>(gms1(15), 1, 0, |l| {
        item_bytes(l.b().u32(1).u32(l.start as u32 + 12), 3)
            .zeros(4)
            .done()
    });
    assert_parse_error(&e, "TPAG object 0");
}

#[test]
fn tpag_refuses_trailing_non_zero_bytes() {
    let e = parse_raw_err::<Tpag>(gms1(15), 1, 0, |l| {
        item_bytes(l.b().u32(1).u32(l.start as u32 + 8), 3)
            .u8(1)
            .done()
    });
    assert_parse_error(&e, "unmodelled non-zero byte");
}

#[test]
fn tpag_null_pointer_means_2024_11_in_gms2_files_only() {
    // UndertalePointerList.UnserializeChildObjectCount (UndertaleLists.cs:600-612).
    let null_slot = |l: &Layout| item_bytes(l.b().u32(2).u32(0).u32(l.start as u32 + 12), 1).done();
    let (f2, _) = raw_file(gm((2023, 2, 0, 0)), 16, 0, *b"TPAG", null_slot);
    assert_eq!(
        detect::<Tpag>(&f2, gm((2023, 2, 0, 0))).unwrap().runtime,
        RuntimeVersion::new(2024, 11, 0, 0)
    );
    // Already newer: unchanged.
    assert_eq!(
        detect::<Tpag>(&f2, gm((2024, 13, 0, 0))).unwrap().runtime,
        RuntimeVersion::new(2024, 13, 0, 0)
    );
    // GMS1: UndertaleModTool only warns, the version stays.
    let (f1, _) = raw_file(gms1(15), 1, 0, *b"TPAG", null_slot);
    assert_eq!(detect::<Tpag>(&f1, gms1(15)).unwrap(), gms1(15));
    // No null pointers: unchanged.
    let (f3, _) = raw_file(gm((2023, 2, 0, 0)), 16, 0, *b"TPAG", |l| {
        item_bytes(l.b().u32(1).u32(l.start as u32 + 8), 1).done()
    });
    assert_eq!(
        detect::<Tpag>(&f3, gm((2023, 2, 0, 0))).unwrap(),
        gm((2023, 2, 0, 0))
    );
}

// ===========================================================================
// EMBI (UndertaleChunks.cs:2243-2274, Models/UndertaleEmbeddedImage.cs:41-52)
// ===========================================================================

use datawin::chunks::embi::{EmbeddedImage, Embi};

fn embi_value() -> Embi {
    Embi {
        images: vec![
            EmbeddedImage {
                name: StringRef(0),
                texture: Some(1),
            },
            EmbeddedImage {
                name: StringRef(2),
                texture: None,
            },
        ],
    }
}

#[test]
fn embi_layout_in_gms2() {
    // u32 version 1, u32 count, then (string pointer, TPAG pointer) per image.
    for v in [
        gms2_old((2, 2, 1, 0)),
        gm((2023, 2, 0, 0)),
        gm((2024, 14, 0, 0)),
    ] {
        check(v, 16, 3, &embi_value(), |l| {
            l.b()
                .u32(1)
                .u32(2)
                .u32(l.s(0))
                .u32(l.t(1))
                .u32(l.s(2))
                .u32(0)
                .done()
        });
    }
}

#[test]
fn embi_empty_list_is_version_and_zero_count() {
    check(gm((2023, 2, 0, 0)), 16, 0, &Embi { images: vec![] }, |l| {
        l.b().u32(1).u32(0).done()
    });
}

#[test]
fn embi_is_refused_before_gms2() {
    let mut w = FormWriter::new(gms1(15), 1);
    w.push(&strg()).unwrap();
    let e = w.push(&embi_value()).unwrap_err();
    assert_unsupported(&e, "GameMaker Studio 2 only");
    let (f, _) = raw_file(gms1(15), 1, 3, *b"EMBI", |l| l.b().u32(1).u32(0).done());
    assert_unsupported(
        &parse::<Embi>(&f, gms1(15)).unwrap_err(),
        "GameMaker Studio 2 only",
    );
}

#[test]
fn embi_refuses_a_version_word_other_than_one() {
    let e = parse_raw_err::<Embi>(gm((2023, 2, 0, 0)), 16, 0, |l| l.b().u32(2).u32(0).done());
    assert_parse_error(&e, "expected EMBI version 1");
}

#[test]
fn embi_refuses_trailing_non_zero_bytes() {
    let e = parse_raw_err::<Embi>(gm((2023, 2, 0, 0)), 16, 0, |l| {
        l.b().u32(1).u32(0).u8(5).done()
    });
    assert_parse_error(&e, "unmodelled non-zero byte");
}

// ===========================================================================
// TGIN (UndertaleChunks.cs:2277-2378, Models/UndertaleTextureGroupInfo.cs:123-176)
// ===========================================================================

use datawin::chunks::tgin::{TextureGroupFiles, TextureGroupInfo, TextureGroupLoadType, Tgin};

fn group(name: usize, files: bool, spine: bool) -> TextureGroupInfo {
    TextureGroupInfo {
        name: StringRef(name as u32),
        files: files.then_some(TextureGroupFiles {
            directory: StringRef(3),
            extension: StringRef(4),
            load_type: TextureGroupLoadType::SeparateGroup,
        }),
        texture_pages: vec![0, 1],
        sprites: vec![5],
        spine_sprites: spine.then(Vec::new),
        fonts: vec![2, 3],
        tilesets: vec![],
    }
}

/// The id lists of `group()`, as bytes (count, ids): texture pages 0, 1;
/// sprites 5; spine sprites (empty, when present); fonts 2, 3; tilesets (empty).
fn group_lists(b: B, spine: bool) -> B {
    let b = b.u32(2).i32(0).i32(1).u32(1).i32(5);
    let b = if spine { b.u32(0) } else { b };
    b.u32(2).i32(2).i32(3).u32(0)
}

#[test]
fn tgin_layout_221() {
    // 2.2.1: name, five list pointers, the lists (UndertaleTextureGroupInfo.cs:134-146).
    let v = gms2_old((2, 2, 1, 0));
    let value = Tgin {
        groups: vec![
            Some(group(1, false, true)),
            None,
            Some(group(2, false, true)),
        ],
    };
    check(v, 16, 0, &value, |l| {
        // version(4) + count(4) + 3 pointers(12) = 20 bytes, then entry 0.
        let e0 = l.start as u32 + 20;
        // Entry: name + 5 pointers = 24 bytes, then lists 12 + 8 + 4 + 12 + 4 = 40.
        let e2 = e0 + 24 + 40;
        let entry = |b: B, at: u32, name: u32| {
            let lists = at + 24;
            let b = b
                .u32(name)
                .u32(lists)
                .u32(lists + 12)
                .u32(lists + 12 + 8)
                .u32(lists + 12 + 8 + 4)
                .u32(lists + 12 + 8 + 4 + 12);
            group_lists(b, true)
        };
        let b = l.b().u32(1).u32(3).u32(e0).u32(0).u32(e2);
        entry(entry(b, e0, l.s(1)), e2, l.s(2)).done()
    });
}

#[test]
fn tgin_layout_2022_9_lts_keeps_the_spine_list() {
    // 2022.9: name, directory, extension, load type, five list pointers.
    let v = gms2((2022, 9, 0, 0), Branch::Lts2022);
    let value = Tgin {
        groups: vec![Some(group(1, true, true))],
    };
    check(v, 16, 0, &value, |l| {
        let e0 = l.start as u32 + 12;
        let lists = e0 + 16 + 20;
        let b = l
            .b()
            .u32(1)
            .u32(1)
            .u32(e0)
            .u32(l.s(1))
            .u32(l.s(3))
            .u32(l.s(4))
            .i32(1)
            .u32(lists)
            .u32(lists + 12)
            .u32(lists + 12 + 8)
            .u32(lists + 12 + 8 + 4)
            .u32(lists + 12 + 8 + 4 + 12);
        group_lists(b, true).done()
    });
}

#[test]
fn tgin_layout_non_lts_2023_1_drops_the_spine_list() {
    // From non-LTS 2023.1 there are four list pointers and no spine list
    // (UndertaleTextureGroupInfo.cs:136, :143).
    for v in [
        gm((2023, 1, 0, 0)),
        gm((2023, 2, 0, 0)),
        gm((2024, 14, 0, 0)),
    ] {
        let value = Tgin {
            groups: vec![Some(group(1, true, false))],
        };
        check(v, 16, 0, &value, |l| {
            let e0 = l.start as u32 + 12;
            let lists = e0 + 16 + 16;
            let b = l
                .b()
                .u32(1)
                .u32(1)
                .u32(e0)
                .u32(l.s(1))
                .u32(l.s(3))
                .u32(l.s(4))
                .i32(1)
                .u32(lists)
                .u32(lists + 12)
                .u32(lists + 12 + 8)
                .u32(lists + 12 + 8 + 12);
            group_lists(b, false).done()
        });
    }
}

#[test]
fn tgin_load_types_round_trip() {
    for (t, word) in [
        (TextureGroupLoadType::InFile, 0i32),
        (TextureGroupLoadType::SeparateGroup, 1),
        (TextureGroupLoadType::SeparateTextures, 2),
    ] {
        let mut g = group(1, true, false);
        g.files.as_mut().unwrap().load_type = t;
        let v = gm((2023, 2, 0, 0));
        let (file, _) = typed_file(
            v,
            16,
            0,
            &Tgin {
                groups: vec![Some(g.clone())],
            },
        );
        let bytes = content_of(&file, b"TGIN");
        // version, count, pointer, name, directory, extension, then the load type.
        assert_eq!(&bytes[24..28], &word.to_le_bytes());
        assert_eq!(
            parse::<Tgin>(&file, v).unwrap().groups[0].as_ref().unwrap(),
            &g
        );
    }
}

#[test]
fn tgin_serialize_refuses_fields_that_do_not_fit_the_version() {
    let w = |v: FormatVersion, g: TextureGroupInfo| {
        let mut w = FormWriter::new(v, 16);
        w.push(&strg()).unwrap();
        w.push(&Tgin {
            groups: vec![Some(g)],
        })
        .unwrap_err()
    };
    // Location fields before 2022.9.
    let e = w(gms2_old((2, 2, 1, 0)), group(1, true, true));
    assert_parse_error(&e, "must be present exactly from 2022.9");
    // Missing location fields at 2022.9.
    let e = w(gm((2022, 9, 0, 0)), group(1, false, false));
    assert_parse_error(&e, "must be present exactly from 2022.9");
    // A spine list in non-LTS 2023.1.
    let e = w(gm((2023, 1, 0, 0)), group(1, true, true));
    assert_parse_error(&e, "spine sprite list");
    // No spine list before.
    let e = w(
        gms2((2022, 9, 0, 0), Branch::Lts2022),
        group(1, true, false),
    );
    assert_parse_error(&e, "spine sprite list");
    // An invalid resource id.
    let mut g = group(1, true, false);
    g.sprites = vec![-2];
    let e = w(gm((2023, 2, 0, 0)), g);
    assert_parse_error(&e, "invalid resource id");
}

/// One entry, 2023.1+ layout, with the given load type word and list pointers
/// `ptrs` (relative to the lists start) and the list contents `lists`.
fn tgin_one_entry(l: &Layout, load_type: i32, ptrs: [u32; 4], lists: &[u32]) -> Vec<u8> {
    let e0 = l.start as u32 + 12;
    let lists_at = e0 + 16 + 16;
    let mut b = l
        .b()
        .u32(1)
        .u32(1)
        .u32(e0)
        .u32(l.s(0))
        .u32(l.s(1))
        .u32(l.s(2))
        .i32(load_type);
    for p in ptrs {
        b = b.u32(lists_at + p);
    }
    for &w in lists {
        b = b.u32(w);
    }
    b.done()
}

#[test]
fn tgin_refusals_when_parsing() {
    let v = gm((2023, 2, 0, 0));
    // Not GMS2.
    let (f, _) = raw_file(gms1(15), 1, 0, *b"TGIN", |l| l.b().u32(1).u32(0).done());
    assert_unsupported(
        &parse::<Tgin>(&f, gms1(15)).unwrap_err(),
        "GameMaker Studio 2 only",
    );
    // Version word.
    let e = parse_raw_err::<Tgin>(v, 16, 0, |l| l.b().u32(2).u32(0).done());
    assert_parse_error(&e, "expected TGIN version 1");
    // An id below -1 (UndertaleIO.cs:105-106): the texture page list holds -2.
    let e = parse_raw_err::<Tgin>(v, 16, 0, |l| {
        tgin_one_entry(l, 0, [0, 8, 12, 16], &[1, (-2i32) as u32, 0, 0, 0])
    });
    assert_parse_error(&e, "invalid resource id -2");
    // An unknown load type.
    let e = parse_raw_err::<Tgin>(v, 16, 0, |l| {
        tgin_one_entry(l, 3, [0, 4, 8, 12], &[0, 0, 0, 0])
    });
    assert_parse_error(&e, "unknown texture group load type 3");
    // A list pointer that is not where the list is.
    let e = parse_raw_err::<Tgin>(v, 16, 0, |l| {
        tgin_one_entry(l, 0, [4, 4, 8, 12], &[0, 0, 0, 0])
    });
    assert_parse_error(&e, "texture page list");
}

/// An entry in the 2022.9 layout with one empty list of each kind.
fn tgin_2022_9_raw(l: &Layout, spine: bool) -> Vec<u8> {
    let e0 = l.start as u32 + 12;
    let n = if spine { 5 } else { 4 };
    let lists = e0 + 16 + 4 * n;
    let mut b = l
        .b()
        .u32(1)
        .u32(1)
        .u32(e0)
        .u32(l.s(0))
        .u32(l.s(1))
        .u32(l.s(2))
        .i32(0);
    for k in 0..n {
        b = b.u32(lists + 4 * k);
    }
    for _ in 0..n {
        b = b.u32(0);
    }
    b.done()
}

#[test]
fn tgin_probe_detects_2022_9() {
    // CheckFor2022_9And2023 (UndertaleChunks.cs:2282-2338): on a 2.3 file whose
    // first list-pointer position holds a pointer outside the entry, the newer
    // layout is in use. One entry: the entry ends at the chunk end.
    let from = gms2_old((2, 3, 0, 0));
    let (f, _) = raw_file(from, 16, 0, *b"TGIN", |l| tgin_2022_9_raw(l, true));
    let found = detect::<Tgin>(&f, from).unwrap();
    assert_eq!(found.runtime, RuntimeVersion::new(2022, 9, 0, 0));
    assert_eq!(
        found.branch,
        Branch::Pre2022,
        "2022.9 does not change the branch"
    );
    // Not detected in a file already at 2022.9.
    let at = gms2((2022, 9, 0, 0), Branch::Lts2022);
    assert_eq!(detect::<Tgin>(&f, at).unwrap(), at);
    // The old layout (list pointers right after the name) is not 2022.9.
    let (old, _) = raw_file(from, 16, 0, *b"TGIN", |l| {
        let e0 = l.start as u32 + 12;
        let lists = e0 + 24;
        let mut b = l.b().u32(1).u32(1).u32(e0).u32(l.s(0));
        for k in 0..5 {
            b = b.u32(lists + 4 * k);
        }
        for _ in 0..5 {
            b = b.u32(0);
        }
        b.done()
    });
    assert_eq!(detect::<Tgin>(&old, from).unwrap(), from);
    // Before 2.3 the probe does not run.
    let early = gms2_old((2, 2, 1, 0));
    assert_eq!(detect::<Tgin>(&f, early).unwrap(), early);
}

#[test]
fn tgin_probe_detects_2022_9_with_two_entries() {
    // With two entries the second pointer bounds the first entry.
    let from = gms2_old((2, 3, 0, 0));
    let (f, _) = raw_file(from, 16, 0, *b"TGIN", |l| {
        let e0 = l.start as u32 + 16;
        let size = 16 + 20 + 20;
        let mut b = l.b().u32(1).u32(2).u32(e0).u32(e0 + size);
        for e in [e0, e0 + size] {
            let lists = e + 16 + 20;
            b = b.u32(l.s(0)).u32(l.s(1)).u32(l.s(2)).i32(0);
            for k in 0..5 {
                b = b.u32(lists + 4 * k);
            }
            for _ in 0..5 {
                b = b.u32(0);
            }
        }
        b.done()
    });
    assert_eq!(
        detect::<Tgin>(&f, from).unwrap().runtime,
        RuntimeVersion::new(2022, 9, 0, 0)
    );
}

#[test]
fn tgin_probe_detects_non_lts_2023_1() {
    // After 2022.9, a "TexturePages" count where the 5th list pointer would be
    // means the four-pointer layout of 2023.1 (UndertaleChunks.cs:2315-2333),
    // which also sets the non-LTS branch (isLTS = false).
    let from = gms2_old((2, 3, 0, 0));
    let (f, _) = raw_file(from, 16, 0, *b"TGIN", |l| tgin_2022_9_raw(l, false));
    let found = detect::<Tgin>(&f, from).unwrap();
    assert_eq!(found.runtime, RuntimeVersion::new(2023, 1, 0, 0));
    assert_eq!(found.branch, Branch::Post2022);
    // A 2022.9 layout (five pointers) stays at 2022.9.
    let (f5, _) = raw_file(from, 16, 0, *b"TGIN", |l| tgin_2022_9_raw(l, true));
    assert_eq!(
        detect::<Tgin>(&f5, from).unwrap().runtime,
        RuntimeVersion::new(2022, 9, 0, 0)
    );
    // Non-LTS 2023.1 or newer: the probe does not run.
    let newer = gm((2023, 1, 0, 0));
    assert_eq!(detect::<Tgin>(&f, newer).unwrap(), newer);
}

#[test]
fn tgin_null_group_means_2024_11() {
    let v = gm((2023, 2, 0, 0));
    let value = Tgin {
        groups: vec![None, Some(group(1, true, false))],
    };
    let (f, _) = typed_file(v, 16, 0, &value);
    assert_eq!(
        detect::<Tgin>(&f, v).unwrap().runtime,
        RuntimeVersion::new(2024, 11, 0, 0)
    );
    // The null slot keeps its index.
    let v2 = gm((2024, 11, 0, 0));
    let (f, _) = typed_file(v2, 16, 0, &value);
    assert_eq!(parse::<Tgin>(&f, v2).unwrap(), value);
}

// ===========================================================================
// BGND (UndertaleChunks.cs:762-866, UndertaleChunkTypes.cs:257-356,
// Models/UndertaleBackground.cs:175-258)
// ===========================================================================

use datawin::chunks::bgnd::{Bgnd, BgndEntry, TileSeparation, Tileset};

fn bg(name: u32, tex: Option<u32>, tileset: Option<Tileset>) -> Option<BgndEntry> {
    Some(BgndEntry {
        name: StringRef(name),
        transparent: true,
        smooth: false,
        preload: true,
        texture: tex,
        tileset,
    })
}

fn tileset(ids: &[u32]) -> Tileset {
    Tileset {
        version: 2,
        tile_width: 16,
        tile_height: 24,
        separation: None,
        output_border_x: 2,
        output_border_y: 3,
        tile_columns: 8,
        items_per_tile_count: 1,
        tile_count: ids.len() as u32,
        exported_sprite: 0,
        frame_length: 66666,
        tile_ids: ids.to_vec(),
    }
}

/// The GMS1 part of a background: name, three booleans, texture pointer.
fn bg_head(b: B, name: u32, tex: u32) -> B {
    b.u32(name).u32(1).u32(0).u32(1).u32(tex)
}

/// The GMS2 tileset part (UndertaleBackground.cs:184-209), without separation.
fn tileset_bytes(b: B, t: &Tileset, exported: i32) -> B {
    let mut b = b.u32(t.version).u32(t.tile_width).u32(t.tile_height);
    if let Some(s) = t.separation {
        b = b.u32(s.x).u32(s.y);
    }
    let mut b = b
        .u32(t.output_border_x)
        .u32(t.output_border_y)
        .u32(t.tile_columns)
        .u32(t.items_per_tile_count)
        .u32(t.tile_count)
        .i32(exported)
        .i64(t.frame_length);
    for &id in &t.tile_ids {
        b = b.u32(id);
    }
    b
}

#[test]
fn bgnd_gms1_unaligned_layout_in_every_bytecode() {
    // Two 20-byte objects; the first starts at S + 12, not a multiple of 8, so
    // `Align` is false and nothing is padded (UndertaleChunkTypes.cs:297).
    for v in [gms1(14), gms1(15), gms1(16)] {
        let value = Bgnd {
            backgrounds: vec![bg(0, Some(1), None), bg(1, None, None)],
            aligned: false,
        };
        check(v, 1, 3, &value, |l| {
            let first = l.start as u32 + 12;
            let b = l.b().u32(2).u32(first).u32(first + 20);
            bg_head(bg_head(b, l.s(0), l.t(1)), l.s(1), 0).done()
        });
    }
}

#[test]
fn bgnd_aligned_layout_pads_each_object_to_eight() {
    // Count and two pointers end at S + 12; with Align every object starts at a
    // multiple of 8 of the absolute position (UndertaleChunkTypes.cs:270-274).
    let value = Bgnd {
        backgrounds: vec![bg(0, Some(1), None), bg(1, None, None)],
        aligned: true,
    };
    check(gms1(15), 1, 3, &value, |l| {
        let first = (l.start as u32 + 12).next_multiple_of(8);
        let second = (first + 20).next_multiple_of(8);
        let b = l.b().u32(2).u32(first).u32(second).align(8);
        bg_head(bg_head(b, l.s(0), l.t(1)).align(8), l.s(1), 0).done()
    });
}

#[test]
fn bgnd_gms2_tileset_layout() {
    // GMS2: version, tile size, borders, columns, items per tile, tile count,
    // exported sprite id (0 before 2023.8), frame length, tile ids.
    for v in [
        gms2_old((2, 2, 1, 0)),
        gm((2023, 2, 0, 0)),
        gm((2023, 6, 0, 0)),
    ] {
        let value = Bgnd {
            backgrounds: vec![
                bg(0, Some(1), Some(tileset(&[10, 11, 12]))),
                bg(1, Some(2), Some(tileset(&[7]))),
            ],
            aligned: true,
        };
        check(v, 16, 3, &value, |l| {
            // Count and two pointers: S + 12, aligned to S + 16. Object 0 is
            // 20 + 44 + 12 = 76 bytes; object 1 starts at the next multiple of 8.
            let first = l.start as u32 + 16;
            let second = first + 80;
            let b = l.b().u32(2).u32(first).u32(second).align(8);
            let b = tileset_bytes(bg_head(b, l.s(0), l.t(1)), &tileset(&[10, 11, 12]), 0).align(8);
            tileset_bytes(bg_head(b, l.s(1), l.t(2)), &tileset(&[7]), 0).done()
        });
    }
}

#[test]
fn bgnd_exported_sprite_from_2023_8() {
    let mut t = tileset(&[1]);
    t.exported_sprite = 5;
    let value = Bgnd {
        backgrounds: vec![bg(0, None, Some(t.clone()))],
        aligned: true,
    };
    check(gm((2023, 8, 0, 0)), 16, 0, &value, |l| {
        let b = l.b().u32(1).u32(l.start as u32 + 8);
        tileset_bytes(bg_head(b, l.s(0), 0), &t, 5).done()
    });
    // -1 is "no sprite" in 2023.8+ files.
    t.exported_sprite = -1;
    let value = Bgnd {
        backgrounds: vec![bg(0, None, Some(t.clone()))],
        aligned: true,
    };
    check(gm((2024, 6, 0, 0)), 16, 0, &value, |l| {
        let b = l.b().u32(1).u32(l.start as u32 + 8);
        tileset_bytes(bg_head(b, l.s(0), 0), &t, -1).done()
    });
}

#[test]
fn bgnd_tile_separation_from_2024_14_1() {
    // UndertaleBackground.cs:187-191: separation x/y after the tile size.
    let mut t = tileset(&[3, 4]);
    t.separation = Some(TileSeparation { x: 1, y: 2 });
    let value = Bgnd {
        backgrounds: vec![bg(0, None, Some(t.clone()))],
        aligned: true,
    };
    check(gm((2024, 14, 1, 0)), 16, 0, &value, |l| {
        let b = l.b().u32(1).u32(l.start as u32 + 8);
        tileset_bytes(bg_head(b, l.s(0), 0), &t, 0).done()
    });
}

#[test]
fn bgnd_null_slots_from_2024_11() {
    // The writer pads before a null slot as well as before an object
    // (UndertaleChunkTypes.cs:270-276), so a trailing null slot also pads.
    let v = gm((2024, 11, 0, 0));
    let value = Bgnd {
        backgrounds: vec![
            bg(0, None, Some(tileset(&[1]))),
            None,
            bg(1, None, Some(tileset(&[2]))),
        ],
        aligned: true,
    };
    // Object: 20 + 44 + 4 = 68 bytes.
    check(v, 16, 0, &value, |l| {
        let first = l.start as u32 + 16;
        let b = l.b().u32(3).u32(first).u32(0).u32(first + 72).align(8);
        let b = tileset_bytes(bg_head(b, l.s(0), 0), &tileset(&[1]), 0).align(8); // slot 1: pad only
        let b = b.align(8);
        tileset_bytes(bg_head(b, l.s(1), 0), &tileset(&[2]), 0).done()
    });
    let trailing = Bgnd {
        backgrounds: vec![bg(0, None, Some(tileset(&[1]))), None],
        aligned: true,
    };
    // 16 + 68 = 84 bytes, then 4 bytes of padding for the null slot.
    let (file, layout) = typed_file(v, 16, 0, &trailing);
    let expected = {
        let first = layout.start as u32 + 16;
        let b = layout.b().u32(2).u32(first).u32(0).align(8);
        tileset_bytes(bg_head(b, layout.s(0), 0), &tileset(&[1]), 0)
            .align(8)
            .done()
    };
    assert_eq!(content_of(&file, b"BGND"), expected);
    // The reader does not read the padding of a trailing null slot, which is
    // then part of the chunk's zero tail.
    assert_eq!(parse::<Bgnd>(&file, v).unwrap(), trailing);
}

#[test]
fn bgnd_empty_chunk_is_a_zero_count() {
    check(
        gm((2023, 2, 0, 0)),
        16,
        0,
        &Bgnd {
            backgrounds: vec![],
            aligned: true,
        },
        |l| l.b().u32(0).done(),
    );
}

#[test]
fn bgnd_refusals() {
    let ts = |l: &Layout, exported: i32| {
        let b = l.b().u32(1).u32(l.start as u32 + 8);
        tileset_bytes(bg_head(b, l.s(0), 0), &tileset(&[1]), exported).done()
    };
    // A zero pointer before 2024.11: UndertaleModTool drops the slot.
    let e = parse_raw_err::<Bgnd>(gm((2023, 2, 0, 0)), 16, 0, |l| {
        l.b().u32(2).u32(0).u32(l.start as u32 + 12).done()
    });
    assert_unsupported(&e, "null background pointer before 2024.11");
    // A pointer that is not where the object is.
    let e = parse_raw_err::<Bgnd>(gms1(15), 1, 0, |l| {
        bg_head(l.b().u32(1).u32(l.start as u32 + 12), 0, 0).done()
    });
    assert_parse_error(&e, "BGND object 0");
    // An exported sprite id below -1.
    let e = parse_raw_err::<Bgnd>(gm((2023, 8, 0, 0)), 16, 0, |l| ts(l, -2));
    assert_parse_error(&e, "invalid exported sprite id -2");
    // A boolean word that is neither 0 nor 1.
    let e = parse_raw_err::<Bgnd>(gms1(15), 1, 0, |l| {
        l.b()
            .u32(1)
            .u32(l.start as u32 + 8)
            .u32(l.s(0))
            .u32(2)
            .u32(0)
            .u32(0)
            .u32(0)
            .done()
    });
    assert_parse_error(&e, "invalid boolean value 2");
    // Serialization: tileset fields and the versions they need.
    let w = |v: FormatVersion, value: Bgnd| {
        let mut w = FormWriter::new(v, 16);
        w.push(&strg()).unwrap();
        w.push(&value).unwrap_err()
    };
    let one = |t: Option<Tileset>| Bgnd {
        backgrounds: vec![bg(0, None, t)],
        aligned: true,
    };
    let e = w(gms1(15), one(Some(tileset(&[1]))));
    assert_parse_error(&e, "tileset fields must be present exactly in GMS2 files");
    let e = w(gm((2023, 2, 0, 0)), one(None));
    assert_parse_error(&e, "tileset fields must be present exactly in GMS2 files");
    let mut t = tileset(&[1]);
    t.separation = Some(TileSeparation { x: 0, y: 0 });
    let e = w(gm((2024, 14, 0, 0)), one(Some(t)));
    assert_parse_error(&e, "tile separation must be present exactly from 2024.14.1");
    let e = w(gm((2024, 14, 1, 0)), one(Some(tileset(&[1]))));
    assert_parse_error(&e, "tile separation must be present exactly from 2024.14.1");
    let mut t = tileset(&[1]);
    t.exported_sprite = 3;
    let e = w(gm((2023, 2, 0, 0)), one(Some(t)));
    assert_parse_error(&e, "an exported sprite needs 2023.8+");
    let mut t = tileset(&[1, 2]);
    t.tile_count = 3;
    let e = w(gm((2023, 2, 0, 0)), one(Some(t)));
    assert_parse_error(&e, "tile list length must be tile count * frame count");
}

#[test]
fn bgnd_probe_detects_2023_8_from_an_exported_sprite_id() {
    // Real pass, UndertaleBackground.cs:240-247: before 2023.8 a non-zero
    // exported sprite id raises the version.
    let from = gm((2023, 2, 0, 0));
    let raw = |exported: i32| {
        raw_file(from, 16, 0, *b"BGND", move |l| {
            let b = l.b().u32(1).u32(l.start as u32 + 8);
            tileset_bytes(bg_head(b, l.s(0), 0), &tileset(&[1]), exported).done()
        })
        .0
    };
    assert_eq!(
        detect::<Bgnd>(&raw(4), from).unwrap().runtime,
        RuntimeVersion::new(2023, 8, 0, 0)
    );
    assert_eq!(detect::<Bgnd>(&raw(0), from).unwrap(), from);
    // Already 2023.8: nothing to detect.
    let at = gm((2023, 8, 0, 0));
    assert_eq!(detect::<Bgnd>(&raw(4), at).unwrap(), at);
    // Not on GMS1 files, which have no tileset.
    let (f, _) = raw_file(gms1(15), 1, 0, *b"BGND", |l| {
        bg_head(l.b().u32(1).u32(l.start as u32 + 8), 0, 0).done()
    });
    assert_eq!(detect::<Bgnd>(&f, gms1(15)).unwrap(), gms1(15));
}

/// A raw BGND of `n` single-tile backgrounds, with or without tile separation,
/// padded to 16 like a chunk that is followed by another.
fn bgnd_probe_file(n: usize, separation: bool) -> Vec<u8> {
    raw_file(gm((2024, 13, 0, 0)), 16, 0, *b"BGND", move |l| {
        let size: u32 = 20 + 44 + 4 + if separation { 8 } else { 0 };
        let first = l.start as u32 + 4 + 4 * n as u32;
        let first = first.next_multiple_of(8);
        let stride = size.next_multiple_of(8);
        let mut b = l.b().u32(n as u32);
        for i in 0..n as u32 {
            b = b.u32(first + i * stride);
        }
        b = b.align(8);
        for i in 0..n {
            let head = bg_head(b, l.s(i), 0);
            let head = if separation {
                head.u32(2).u32(16).u32(24).u32(1).u32(1)
            } else {
                head.u32(2).u32(16).u32(24)
            };
            b = head
                .u32(2)
                .u32(3)
                .u32(8)
                .u32(1)
                .u32(1)
                .i32(0)
                .i64(66666)
                .u32(9)
                .align(8);
        }
        b.align(16).done()
    })
    .0
}

#[test]
fn bgnd_probe_detects_2024_14_1_by_object_extent() {
    // CheckForGM2024_14_1 (UndertaleChunks.cs:767-838): each background must end
    // where the pre-2024.14.1 layout says (at the next object, or at the chunk
    // end rounded to 16); if not, the objects are longer, i.e. 2024.14.1.
    let from = gm((2024, 13, 0, 0));
    for n in [1, 2] {
        assert_eq!(
            detect::<Bgnd>(&bgnd_probe_file(n, true), from)
                .unwrap()
                .runtime,
            RuntimeVersion::new(2024, 14, 1, 0),
            "{n} background(s) with separation"
        );
        assert_eq!(
            detect::<Bgnd>(&bgnd_probe_file(n, false), from).unwrap(),
            from,
            "{n} background(s) without separation"
        );
    }
    // Older than 2024.13, and 2024.14.1 itself, are not probed.
    let old = gm((2024, 6, 0, 0));
    assert_eq!(detect::<Bgnd>(&bgnd_probe_file(1, true), old).unwrap(), old);
    let new = gm((2024, 14, 1, 0));
    assert_eq!(detect::<Bgnd>(&bgnd_probe_file(1, true), new).unwrap(), new);
}

#[test]
fn bgnd_probe_skips_removed_assets() {
    // A zero pointer is "Removed asset" (UndertaleChunks.cs:786-790): the next
    // pointer after it bounds the previous background.
    let from = gm((2024, 13, 0, 0));
    let (f, _) = raw_file(from, 16, 0, *b"BGND", |l| {
        let first = l.start as u32 + 16;
        let b = l.b().u32(3).u32(first).u32(0).u32(first + 72).align(8);
        let one = |b: B, name: u32| tileset_bytes(bg_head(b, name, 0), &tileset(&[1]), 0).align(8);
        one(one(b, l.s(0)).align(8), l.s(1)).align(16).done()
    });
    assert_eq!(detect::<Bgnd>(&f, from).unwrap(), from);
}

// ===========================================================================
// SHDR (UndertaleChunks.cs:888-929, Models/UndertaleShader.cs:216-453)
// ===========================================================================

use datawin::chunks::shdr::{ShaderType, Shdr, ShdrEntry};

fn shader(version: i32) -> ShdrEntry {
    ShdrEntry {
        name: StringRef(0),
        shader_type: ShaderType::Glsl,
        glsl_es_vertex: StringRef(1),
        glsl_es_fragment: StringRef(2),
        glsl_vertex: StringRef(3),
        glsl_fragment: StringRef(4),
        hlsl9_vertex: StringRef(5),
        hlsl9_fragment: StringRef(6),
        vertex_attributes: vec![StringRef(7), StringRef(0)],
        version,
        hlsl11_vertex: None,
        hlsl11_pixel: None,
        pssl_vertex: None,
        pssl_pixel: None,
        cg_psvita_vertex: None,
        cg_psvita_pixel: None,
        cg_ps3_vertex: None,
        cg_ps3_pixel: None,
    }
}

fn up(x: u32, n: u32) -> u32 {
    x.next_multiple_of(n)
}

/// An entry's fixed part for `shader()`: name, type word, six sources, the two
/// HLSL11 pointers, the attribute list, the version and the (pointer, length)
/// pairs of the PSSL/Cg blobs (4 pairs, 6 from version 2).
fn shader_header(
    b: B,
    l: &Layout,
    name: usize,
    type_word: u32,
    hlsl11: [u32; 2],
    version: i32,
    pairs: &[(u32, u32)],
) -> B {
    let mut b = b
        .u32(l.s(name))
        .u32(type_word)
        .u32(l.s(1))
        .u32(l.s(2))
        .u32(l.s(3))
        .u32(l.s(4))
        .u32(l.s(5))
        .u32(l.s(6))
        .u32(hlsl11[0])
        .u32(hlsl11[1])
        .u32(2)
        .u32(l.s(7))
        .u32(l.s(0))
        .i32(version);
    for &(p, len) in pairs {
        b = b.u32(p).u32(len);
    }
    b
}

/// Header size of `shader()`: 14 words, 2 attribute words, then 4 or 6 pairs.
fn shader_header_len(version: i32) -> u32 {
    14 * 4 + 4 * 2 * if version >= 2 { 6 } else { 4 }
}

#[test]
fn shdr_layout_without_data_in_every_family() {
    // name, type | 0x80000000, six sources, HLSL11 pointers (4 bytes each, no
    // length), attributes, version, then PSSL/Cg pointer and length pairs.
    for v in all_families() {
        for version in [1, 2] {
            let value = Shdr {
                shaders: vec![Some(shader(version))],
            };
            check(v, align_of(v), 0, &value, |l| {
                let e0 = l.start as u32 + 8;
                let pairs = vec![(0, 0); if version >= 2 { 6 } else { 4 }];
                let b = l.b().u32(1).u32(e0);
                shader_header(b, l, 0, 0x8000_0002, [0, 0], version, &pairs).done()
            });
        }
    }
}

#[test]
fn shdr_every_shader_type_has_bit_31_set() {
    for (t, n) in [
        (ShaderType::GlslEs, 1),
        (ShaderType::Glsl, 2),
        (ShaderType::Hlsl9, 3),
        (ShaderType::Hlsl11, 4),
        (ShaderType::Pssl, 5),
        (ShaderType::CgPsVita, 6),
        (ShaderType::CgPs3, 7),
    ] {
        let mut s = shader(2);
        s.shader_type = t;
        let value = Shdr {
            shaders: vec![Some(s)],
        };
        check(gms1(15), 1, 0, &value, |l| {
            let b = l.b().u32(1).u32(l.start as u32 + 8);
            shader_header(b, l, 0, 0x8000_0000 | n, [0, 0], 2, &[(0, 0); 6]).done()
        });
    }
}

#[test]
fn shdr_hlsl11_data_extends_to_the_next_blob_or_the_entry_end() {
    // HLSL11 blobs store no length (UndertaleShader.cs:228-229): the vertex
    // data runs to the pixel data's pointer (so it includes the alignment
    // padding in front of it), the pixel data to the end of the entry. Both
    // are 8-aligned, and the next entry follows immediately, unaligned.
    for v in [gms1(15), gm((2023, 2, 0, 0))] {
        let mut a = shader(2);
        a.hlsl11_vertex = Some(vec![1, 2, 3, 4, 5, 0, 0, 0]);
        a.hlsl11_pixel = Some(vec![9, 8, 7, 6, 5]);
        let mut b = shader(2);
        b.name = StringRef(2);
        let value = Shdr {
            shaders: vec![Some(a), Some(b)],
        };
        check(v, align_of(v), 0, &value, |l| {
            let a0 = l.start as u32 + 12;
            let h = shader_header_len(2);
            let vertex = up(a0 + h, 8);
            let pixel = vertex + 8;
            let b0 = pixel + 5;
            let bytes = shader_header(
                l.b().u32(2).u32(a0).u32(b0),
                l,
                0,
                0x8000_0002,
                [vertex, pixel],
                2,
                &[(0, 0); 6],
            )
            .align(8)
            .bytes(&[1, 2, 3, 4, 5, 0, 0, 0])
            .align(8)
            .bytes(&[9, 8, 7, 6, 5]);
            shader_header(bytes, l, 2, 0x8000_0002, [0, 0], 2, &[(0, 0); 6]).done()
        });
    }
}

#[test]
fn shdr_data_blobs_with_lengths() {
    // PSSL, Cg PSVita (8-aligned) and Cg PS3 (16-aligned) blobs carry a length
    // in the header; the data follows, each blob preceded by zero padding
    // (UndertaleShader.cs:258-311). Padding after a blob is not part of it.
    let mut s = shader(2);
    s.pssl_vertex = Some(vec![1, 2, 3, 4, 5]);
    s.pssl_pixel = Some(vec![6, 7]);
    s.cg_psvita_vertex = Some(vec![8, 9, 10, 11]);
    s.cg_psvita_pixel = Some(vec![12]);
    s.cg_ps3_vertex = Some(vec![13, 14, 15]);
    s.cg_ps3_pixel = Some(vec![16, 17, 18, 19, 20, 21]);
    let value = Shdr {
        shaders: vec![Some(s)],
    };
    for v in [gms1(15), gm((2023, 2, 0, 0))] {
        check(v, align_of(v), 0, &value, |l| {
            let e0 = l.start as u32 + 8;
            let h = e0 + shader_header_len(2);
            let p_pssl_v = up(h, 8);
            let p_pssl_p = up(p_pssl_v + 5, 8);
            let p_cgv_v = up(p_pssl_p + 2, 8);
            let p_cgv_p = up(p_cgv_v + 4, 8);
            let p_cg3_v = up(p_cgv_p + 1, 16);
            let p_cg3_p = up(p_cg3_v + 3, 16);
            let pairs = [
                (p_pssl_v, 5),
                (p_pssl_p, 2),
                (p_cgv_v, 4),
                (p_cgv_p, 1),
                (p_cg3_v, 3),
                (p_cg3_p, 6),
            ];
            shader_header(l.b().u32(1).u32(e0), l, 0, 0x8000_0002, [0, 0], 2, &pairs)
                .align(8)
                .bytes(&[1, 2, 3, 4, 5])
                .align(8)
                .bytes(&[6, 7])
                .align(8)
                .bytes(&[8, 9, 10, 11])
                .align(8)
                .bytes(&[12])
                .align(16)
                .bytes(&[13, 14, 15])
                .align(16)
                .bytes(&[16, 17, 18, 19, 20, 21])
                .done()
        });
    }
}

#[test]
fn shdr_version_1_entries_have_no_cg_ps3_data() {
    let mut s = shader(1);
    s.pssl_vertex = Some(vec![1, 2, 3]);
    s.pssl_pixel = Some(vec![4]);
    s.cg_psvita_vertex = Some(vec![5, 6]);
    s.cg_psvita_pixel = Some(vec![7, 8, 9, 10, 11]);
    let value = Shdr {
        shaders: vec![Some(s)],
    };
    check(gms1(15), 1, 0, &value, |l| {
        let e0 = l.start as u32 + 8;
        let h = e0 + shader_header_len(1);
        let a = up(h, 8);
        let b = up(a + 3, 8);
        let c = up(b + 1, 8);
        let d = up(c + 2, 8);
        shader_header(
            l.b().u32(1).u32(e0),
            l,
            0,
            0x8000_0002,
            [0, 0],
            1,
            &[(a, 3), (b, 1), (c, 2), (d, 5)],
        )
        .align(8)
        .bytes(&[1, 2, 3])
        .align(8)
        .bytes(&[4])
        .align(8)
        .bytes(&[5, 6])
        .align(8)
        .bytes(&[7, 8, 9, 10, 11])
        .done()
    });
}

#[test]
fn shdr_null_slots_keep_their_index() {
    let value = Shdr {
        shaders: vec![None, Some(shader(2)), None],
    };
    let v = gm((2024, 11, 0, 0));
    check(v, 16, 0, &value, |l| {
        let e0 = l.start as u32 + 16;
        shader_header(
            l.b().u32(3).u32(0).u32(e0).u32(0),
            l,
            0,
            0x8000_0002,
            [0, 0],
            2,
            &[(0, 0); 6],
        )
        .done()
    });
    assert_eq!(
        detect::<Shdr>(&typed_file(v, 16, 0, &value).0, gm((2023, 2, 0, 0)))
            .unwrap()
            .runtime,
        RuntimeVersion::new(2024, 11, 0, 0)
    );
    // GMS1: a null pointer does not change the version.
    let (f, _) = typed_file(gms1(15), 1, 0, &value);
    assert_eq!(detect::<Shdr>(&f, gms1(15)).unwrap(), gms1(15));
}

#[test]
fn shdr_empty_chunk() {
    check(gms1(15), 1, 0, &Shdr { shaders: vec![] }, |l| {
        l.b().u32(0).done()
    });
}

#[test]
fn shdr_refusals() {
    let hdr = |l: &Layout, type_word: u32, hlsl11: [u32; 2], pairs: &[(u32, u32)]| {
        let b = l.b().u32(1).u32(l.start as u32 + 8);
        shader_header(b, l, 0, type_word, hlsl11, 2, pairs).done()
    };
    let v = gms1(15);
    // A type word without bit 31, which UndertaleModTool always writes.
    let e = parse_raw_err::<Shdr>(v, 1, 0, |l| hdr(l, 2, [0, 0], &[(0, 0); 6]));
    assert_parse_error(&e, "lacks bit 31");
    // An unknown shader type.
    let e = parse_raw_err::<Shdr>(v, 1, 0, |l| hdr(l, 0x8000_0008, [0, 0], &[(0, 0); 6]));
    assert_parse_error(&e, "unknown shader type 8");
    // A data pointer that is not where the data is.
    let e = parse_raw_err::<Shdr>(v, 1, 0, |l| {
        let mut b = hdr(l, 0x8000_0002, [l.start as u32 + 1000, 0], &[(0, 0); 6]);
        b.extend_from_slice(&[0; 16]);
        b
    });
    assert_parse_error(&e, "HLSL11 vertex data is at");
    // A stored length longer than the data available.
    let e = parse_raw_err::<Shdr>(v, 1, 0, |l| {
        let at = up(l.start as u32 + 8 + shader_header_len(2), 8);
        let mut pairs = [(0, 0); 6];
        pairs[0] = (at, 100);
        let mut b = hdr(l, 0x8000_0002, [0, 0], &pairs);
        b.resize((at - l.start as u32) as usize, 0);
        b.extend_from_slice(&[1; 10]);
        b
    });
    assert_parse_error(&e, "exceeds the");
    // A non-null pointer with a stored length of 0: UndertaleModTool would
    // rewrite the length.
    let (f, _) = raw_file(v, 1, 0, *b"SHDR", |l| {
        let at = up(l.start as u32 + 8 + shader_header_len(2), 8);
        let mut pairs = [(0, 0); 6];
        pairs[0] = (at, 0);
        let mut b = hdr(l, 0x8000_0002, [0, 0], &pairs);
        b.resize((at - l.start as u32) as usize, 0);
        b.extend_from_slice(&[1; 3]);
        b
    });
    assert_unsupported(&parse::<Shdr>(&f, v).unwrap_err(), "rewrites the length");
    // A shorter stored length where the rest is not padding-shaped (here the
    // data runs to the chunk end, which is not a multiple of 16).
    let e = parse_raw_err::<Shdr>(v, 1, 0, |l| {
        let at = up(l.start as u32 + 8 + shader_header_len(2), 8);
        let mut pairs = [(0, 0); 6];
        pairs[0] = (at, 3);
        let mut b = hdr(l, 0x8000_0002, [0, 0], &pairs);
        b.resize((at - l.start as u32) as usize, 0);
        b.extend_from_slice(&[1; 5]);
        b
    });
    assert_parse_error(&e, "not padding-shaped");
    // Serialization: Cg PS3 data needs entry version 2; bytecode 13 is unsupported.
    let mut s = shader(1);
    s.cg_ps3_vertex = Some(vec![1]);
    let mut w = FormWriter::new(v, 1);
    w.push(&strg()).unwrap();
    let e = w
        .push(&Shdr {
            shaders: vec![Some(s)],
        })
        .unwrap_err();
    assert_parse_error(&e, "Cg PS3 data exists only");
    let old = FormatVersion::new(
        BytecodeVersion(13),
        RuntimeVersion::new(1, 0, 0, 1),
        Branch::Pre2022,
    );
    let mut w = FormWriter::new(old, 1);
    w.push(&strg()).unwrap();
    let e = w
        .push(&Shdr {
            shaders: vec![Some(shader(2))],
        })
        .unwrap_err();
    assert_unsupported(&e, "bytecode <= 13");
}

// ===========================================================================
// FONT (UndertaleChunks.cs:931-1260, Models/UndertaleFont.cs:120-363)
// ===========================================================================

use datawin::chunks::font::{Font, FontEntry, FontSize, Glyph, GlyphKerning, PADDING_LEN};

/// Which version-dependent parts a font layout has.
#[derive(Clone, Copy)]
struct Fl {
    /// `AscenderOffset` (bytecode 17+).
    ao: bool,
    /// `Ascender` (2022.2+).
    asc: bool,
    /// `SDFSpread` (non-LTS 2023.2+).
    sdf: bool,
    /// `LineHeight` (2023.6+).
    lh: bool,
    /// The glyph's `UnknownAlwaysZero` (2024.11+).
    gunk: bool,
    /// Alignment to 4 after each font (2024.14+), which also drops the padding.
    last: bool,
}

const FL_GMS1: Fl = Fl {
    ao: false,
    asc: false,
    sdf: false,
    lh: false,
    gunk: false,
    last: false,
};
const FL_17: Fl = Fl {
    ao: true,
    ..FL_GMS1
};
const FL_2022_2: Fl = Fl { asc: true, ..FL_17 };
const FL_2023_2: Fl = Fl {
    sdf: true,
    ..FL_2022_2
};
const FL_2023_6: Fl = Fl {
    lh: true,
    ..FL_2023_2
};
const FL_2024_11: Fl = Fl {
    gunk: true,
    ..FL_2023_6
};
const FL_2024_14: Fl = Fl {
    last: true,
    ..FL_2024_11
};

fn glyph_of(i: u16, kerning: usize, fl: Fl) -> Glyph {
    Glyph {
        character: 65 + i,
        x: 1 + i,
        y: 2,
        width: 3,
        height: 4,
        shift: 5,
        offset: -6,
        unknown_always_zero: fl.gunk.then_some(0),
        kerning: (0..kerning)
            .map(|k| GlyphKerning {
                character: 70 + k as i16,
                shift_modifier: -(k as i16) - 1,
            })
            .collect(),
    }
}

fn font_of(fl: Fl, name: u32, kerning: &[usize]) -> FontEntry {
    FontEntry {
        name: StringRef(name),
        display_name: StringRef(name + 1),
        size: FontSize::Float(12.0),
        bold: true,
        italic: false,
        range_start: 0x20,
        charset: 1,
        antialias: 2,
        range_end: 0x7f,
        texture: Some(1),
        scale_x: 1.0,
        scale_y: 2.0,
        ascender_offset: fl.ao.then_some(-3),
        ascender: fl.asc.then_some(14),
        sdf_spread: fl.sdf.then_some(8),
        line_height: fl.lh.then_some(18),
        glyphs: kerning
            .iter()
            .enumerate()
            .map(|(i, &k)| glyph_of(i as u16, k, fl))
            .collect(),
    }
}

/// One font's bytes, starting at the absolute position `b.pos()`.
fn font_golden(b: B, l: &Layout, f: &FontEntry, fl: Fl) -> B {
    let size_word = match f.size {
        FontSize::Integer(v) => v,
        // The float is written negated: `0.0f - EmSize` (UndertaleFont.cs:293).
        FontSize::Float(v) => (-v).to_bits(),
    };
    let mut b = b
        .u32(l.s(f.name.0 as usize))
        .u32(l.s(f.display_name.0 as usize))
        .u32(size_word)
        .u32(f.bold as u32)
        .u32(f.italic as u32)
        .u16(f.range_start)
        .u8(f.charset)
        .u8(f.antialias)
        .u32(f.range_end)
        .u32(f.texture.map_or(0, |t| l.t(t as usize)))
        .f32(f.scale_x)
        .f32(f.scale_y);
    if fl.ao {
        b = b.i32(f.ascender_offset.unwrap());
    }
    if fl.asc {
        b = b.u32(f.ascender.unwrap());
    }
    if fl.sdf {
        b = b.u32(f.sdf_spread.unwrap());
    }
    if fl.lh {
        b = b.u32(f.line_height.unwrap());
    }
    b = b.u32(f.glyphs.len() as u32);
    // Glyph pointers, then the glyphs back to back.
    let mut at = (b.pos() + 4 * f.glyphs.len()) as u32;
    for g in &f.glyphs {
        b = b.u32(at);
        at += 14 + if fl.gunk { 2 } else { 0 } + 2 + 4 * g.kerning.len() as u32;
    }
    for g in &f.glyphs {
        b = b
            .u16(g.character)
            .u16(g.x)
            .u16(g.y)
            .u16(g.width)
            .u16(g.height)
            .i16(g.shift)
            .i16(g.offset);
        if let Some(z) = g.unknown_always_zero {
            b = b.i16(z);
        }
        b = b.u16(g.kerning.len() as u16);
        for k in &g.kerning {
            b = b.i16(k.character).i16(k.shift_modifier);
        }
    }
    if fl.last {
        b = b.align(4);
    }
    b
}

/// The default `Padding` table (UndertaleChunks.cs:1219-1222).
fn default_padding() -> Vec<u8> {
    let mut b = B::at(0);
    for i in 0..0x80u16 {
        b = b.u16(i);
    }
    for _ in 0..0x80 {
        b = b.u16(0x3f);
    }
    b.done()
}

/// The chunk: count, pointers, fonts, then the 512 padding bytes unless `fl.last`.
fn font_chunk_golden(l: &Layout, fonts: &[Option<&FontEntry>], fl: Fl, padding: &[u8]) -> Vec<u8> {
    let mut at = l.start + 4 + 4 * fonts.len();
    let mut pointers = Vec::new();
    let mut bodies = Vec::new();
    for f in fonts {
        match f {
            None => pointers.push(0),
            Some(f) => {
                pointers.push(at as u32);
                let body = font_golden(B::at(at), l, f, fl).done();
                at += body.len();
                bodies.push(body);
            }
        }
    }
    let mut b = l.b().u32(fonts.len() as u32);
    for p in pointers {
        b = b.u32(p);
    }
    for body in bodies {
        b = b.bytes(&body);
    }
    if !fl.last {
        b = b.bytes(padding);
    }
    b.done()
}

/// The padding a parse of a file with the default table gives (`None` from
/// 2024.14, where it does not exist).
fn default_padding_field(fl: Fl) -> Option<Box<[u8; PADDING_LEN]>> {
    (!fl.last).then(|| {
        let table = default_padding();
        let mut a = Box::new([0u8; PADDING_LEN]);
        a.copy_from_slice(&table);
        a
    })
}

fn font_chunk(fl: Fl) -> (Font, FontEntry, FontEntry) {
    let a = font_of(fl, 0, &[0, 2]);
    let c = font_of(fl, 2, &[1]);
    (
        Font {
            fonts: vec![Some(a.clone()), None, Some(c.clone())],
            padding: default_padding_field(fl),
        },
        a,
        c,
    )
}

fn check_font_family(v: FormatVersion, fl: Fl) {
    let (value, a, c) = font_chunk(fl);
    check(v, align_of(v), 3, &value, |l| {
        font_chunk_golden(l, &[Some(&a), None, Some(&c)], fl, &default_padding())
    });
}

#[test]
fn font_layout_gms1() {
    for bytecode in [14, 15, 16] {
        check_font_family(gms1(bytecode), FL_GMS1);
    }
}

#[test]
fn font_layout_bytecode_17_before_2022_2() {
    check_font_family(gms2_old((2, 3, 0, 0)), FL_17);
}

#[test]
fn font_layout_2022_2() {
    check_font_family(gms2_old((2022, 2, 0, 0)), FL_2022_2);
}

#[test]
fn font_layout_lts_has_no_sdf_spread() {
    // SDFSpread needs non-LTS (UndertaleFont.cs:314): LTS 2023.2 has none.
    check_font_family(gms2((2023, 2, 0, 0), Branch::Lts2022), FL_2022_2);
}

#[test]
fn font_layout_non_lts_2023_2() {
    check_font_family(gm((2023, 2, 0, 0)), FL_2023_2);
}

#[test]
fn font_layout_2023_6() {
    check_font_family(gm((2023, 6, 0, 0)), FL_2023_6);
    // LTS from 2023.6 has LineHeight but still no SDFSpread.
    check_font_family(
        gms2((2023, 6, 0, 0), Branch::Lts2022),
        Fl {
            sdf: false,
            ..FL_2023_6
        },
    );
}

#[test]
fn font_layout_2024_11_glyph_has_an_extra_word() {
    check_font_family(gm((2024, 11, 0, 0)), FL_2024_11);
}

#[test]
fn font_layout_2024_14_aligns_fonts_and_drops_the_padding() {
    check_font_family(gm((2024, 14, 0, 0)), FL_2024_14);
}

#[test]
fn font_without_a_padding_field_writes_the_default_table() {
    // `Padding == null` writes u16 0..=0x7F then 0x80 times 0x3F
    // (UndertaleChunks.cs:1217-1223).
    let (mut value, a, c) = font_chunk(FL_2023_6);
    value.padding = None;
    let (file, layout) = typed_file(gm((2023, 6, 0, 0)), 16, 3, &value);
    assert_eq!(
        content_of(&file, b"FONT"),
        font_chunk_golden(
            &layout,
            &[Some(&a), None, Some(&c)],
            FL_2023_6,
            &default_padding()
        )
    );
}

#[test]
fn font_padding_is_kept_when_given() {
    let (mut value, a, c) = font_chunk(FL_2023_6);
    let custom: Box<[u8; PADDING_LEN]> = Box::new(std::array::from_fn(|i| (i % 251) as u8));
    value.padding = Some(custom.clone());
    check(gm((2023, 6, 0, 0)), 16, 3, &value, |l| {
        font_chunk_golden(l, &[Some(&a), None, Some(&c)], FL_2023_6, &custom[..])
    });
    // Parsing a file reads the 512 bytes into `padding`.
    let (file, _) = typed_file(gm((2023, 6, 0, 0)), 16, 3, &value);
    assert_eq!(
        parse::<Font>(&file, gm((2023, 6, 0, 0))).unwrap().padding,
        Some(custom)
    );
}

#[test]
fn font_padding_does_not_exist_from_2024_14() {
    let (mut value, _, _) = font_chunk(FL_2024_14);
    value.padding = Some(Box::new([0; PADDING_LEN]));
    let mut w = FormWriter::new(gm((2024, 14, 0, 0)), 16);
    w.push(&strg()).unwrap();
    w.push(&tpag(3)).unwrap();
    assert_parse_error(&w.push(&value).unwrap_err(), "chunk padding does not exist");
}

#[test]
fn font_size_word_is_an_integer_or_a_negated_float() {
    let v = gms1(15);
    for (size, word) in [
        (FontSize::Integer(0x20), 0x20u32),
        (FontSize::Integer(0x7fff_ffff), 0x7fff_ffff),
        (FontSize::Float(12.5), (-12.5f32).to_bits()),
        (FontSize::Float(0.0), 0x8000_0000),
    ] {
        let mut f = font_of(FL_GMS1, 0, &[]);
        f.size = size;
        let value = Font {
            fonts: vec![Some(f.clone())],
            padding: default_padding_field(FL_GMS1),
        };
        check(v, 1, 3, &value, |l| {
            font_chunk_golden(l, &[Some(&f)], FL_GMS1, &default_padding())
        });
        let (file, _) = typed_file(v, 1, 3, &value);
        assert_eq!(&content_of(&file, b"FONT")[16..20], &word.to_le_bytes());
    }
    // Not representable: an integer with bit 31, or a float that does not
    // set bit 31 when negated.
    for size in [FontSize::Integer(0x8000_0000), FontSize::Float(-1.0)] {
        let mut f = font_of(FL_GMS1, 0, &[]);
        f.size = size;
        let mut w = FormWriter::new(v, 1);
        w.push(&strg()).unwrap();
        w.push(&tpag(3)).unwrap();
        let e = w
            .push(&Font {
                fonts: vec![Some(f)],
                padding: None,
            })
            .unwrap_err();
        assert_parse_error(&e, "is not representable");
    }
}

#[test]
fn font_serialize_refuses_fields_that_do_not_fit_the_version() {
    let w = |v: FormatVersion, fl: Fl| {
        let f = Font {
            fonts: vec![Some(font_of(fl, 0, &[1]))],
            padding: None,
        };
        let mut w = FormWriter::new(v, 16);
        w.push(&strg()).unwrap();
        w.push(&tpag(3)).unwrap();
        w.push(&f).unwrap_err()
    };
    assert_parse_error(&w(gms1(15), FL_17), "AscenderOffset must be absent");
    assert_parse_error(&w(gm((2023, 2, 0, 0)), FL_17), "Ascender must be present");
    assert_parse_error(
        &w(
            gm((2023, 2, 0, 0)),
            Fl {
                sdf: false,
                ..FL_2023_2
            },
        ),
        "SDFSpread must be present",
    );
    assert_parse_error(
        &w(gm((2023, 6, 0, 0)), FL_2023_2),
        "LineHeight must be present",
    );
    assert_parse_error(
        &w(gm((2024, 11, 0, 0)), FL_2023_6),
        "UnknownAlwaysZero must be present",
    );
    assert_parse_error(
        &w(gm((2023, 6, 0, 0)), FL_2024_11),
        "UnknownAlwaysZero must be present",
    );
}

#[test]
fn font_refusals_when_parsing() {
    let v = gms1(15);
    let font_head = |l: &Layout, glyphs: u32| {
        l.b()
            .u32(1)
            .u32(l.start as u32 + 8)
            .u32(l.s(0))
            .u32(l.s(1))
            .u32(12)
            .u32(0)
            .u32(0)
            .u16(32)
            .u8(1)
            .u8(1)
            .u32(127)
            .u32(0)
            .f32(1.0)
            .f32(1.0)
            .u32(glyphs)
    };
    // A null glyph pointer.
    let e = parse_raw_err::<Font>(v, 1, 0, |l| {
        font_head(l, 1).u32(0).bytes(&[0; PADDING_LEN]).done()
    });
    assert_unsupported(&e, "null glyph pointer");
    // A glyph pointer that is not where the glyph is.
    let e = parse_raw_err::<Font>(v, 1, 0, |l| {
        font_head(l, 1)
            .u32(l.start as u32 + 100)
            .zeros(16)
            .bytes(&[0; PADDING_LEN])
            .done()
    });
    assert_parse_error(&e, "FONT glyph object 0");
    // A boolean that is not 0 or 1.
    let e = parse_raw_err::<Font>(v, 1, 0, |l| {
        l.b()
            .u32(1)
            .u32(l.start as u32 + 8)
            .u32(l.s(0))
            .u32(l.s(1))
            .u32(12)
            .u32(7)
            .done()
    });
    assert_parse_error(&e, "invalid boolean value 7");
    // The padding is missing.
    let e = parse_raw_err::<Font>(v, 1, 0, |l| font_head(l, 0).done());
    assert!(matches!(e, Error::UnexpectedEof { .. }), "{e}");
    // Data after the padding.
    let e = parse_raw_err::<Font>(v, 1, 0, |l| {
        font_head(l, 0).bytes(&[0; PADDING_LEN]).u8(9).done()
    });
    assert_parse_error(&e, "unmodelled non-zero byte");
    // From 2024.14 the padding after a font must be zeros.
    let e = parse_raw_err::<Font>(gm((2024, 14, 0, 0)), 16, 0, |l| {
        l.b()
            .u32(1)
            .u32(l.start as u32 + 8)
            .u32(l.s(0))
            .u32(l.s(1))
            .u32(12)
            .u32(0)
            .u32(0)
            .u16(32)
            .u8(1)
            .u8(1)
            .u32(127)
            .u32(0)
            .f32(1.0)
            .f32(1.0)
            .i32(0)
            .u32(0)
            .u32(0)
            .u32(0)
            .u32(1)
            .u32(l.start as u32 + 72)
            .u16(65)
            .u16(0)
            .u16(0)
            .u16(1)
            .u16(1)
            .i16(0)
            .i16(0)
            .i16(0)
            .u16(0)
            .u8(1) // padding to 4 must be zero
            .done()
    });
    assert_parse_error(&e, "non-zero alignment padding");
}

// --- probes -----------------------------------------------------------------

fn font_probe_file(layout_version: FormatVersion, fl: Fl, fonts: usize) -> Vec<u8> {
    let list: Vec<Option<FontEntry>> = (0..fonts)
        .map(|i| Some(font_of(fl, 2 * i as u32, &[1, 0])))
        .collect();
    typed_file(
        layout_version,
        align_of(layout_version),
        3,
        &Font {
            fonts: list,
            padding: None,
        },
    )
    .0
}

#[test]
fn font_probe_detects_2022_2() {
    // CheckForGM2022_2 (UndertaleChunks.cs:939-1012): assume the 2022.2 layout
    // (glyph count at +48) and check that the glyph pointers chain.
    let from = gms2_old((2, 3, 0, 0));
    for fonts in [1, 2] {
        let new = font_probe_file(gms2_old((2022, 2, 0, 0)), FL_2022_2, fonts);
        assert_eq!(
            detect::<Font>(&new, from).unwrap().runtime,
            RuntimeVersion::new(2022, 2, 0, 0),
            "{fonts} font(s) in the 2022.2 layout"
        );
        let old = font_probe_file(from, FL_17, fonts);
        assert_eq!(
            detect::<Font>(&old, from).unwrap(),
            from,
            "{fonts} font(s) in the old layout"
        );
    }
    // Before bytecode 17, and from 2022.2, the probe does not run.
    let new = font_probe_file(gms2_old((2022, 2, 0, 0)), FL_2022_2, 1);
    assert_eq!(detect::<Font>(&new, gms1(16)).unwrap(), gms1(16));
    let at = gms2_old((2022, 2, 0, 0));
    assert_eq!(detect::<Font>(&new, at).unwrap(), at);
}

#[test]
fn font_probe_detects_2023_6() {
    // CheckForGM2023_6AndGM2024_11 (UndertaleChunks.cs:1014-1157): LineHeight
    // pushes the glyph count to +52 (+56 with SDFSpread).
    for fonts in [1, 2] {
        // Non-LTS: SDFSpread present.
        let from = gm((2023, 2, 0, 0));
        let new = font_probe_file(gm((2023, 6, 0, 0)), FL_2023_6, fonts);
        assert_eq!(
            detect::<Font>(&new, from).unwrap().runtime,
            RuntimeVersion::new(2023, 6, 0, 0),
            "{fonts} font(s), non-LTS"
        );
        // Without LineHeight the same file shape is not 2023.6.
        let before = font_probe_file(from, FL_2023_2, fonts);
        assert_eq!(
            detect::<Font>(&before, from).unwrap(),
            from,
            "{fonts} font(s), 2023.2 layout"
        );
        // LTS: no SDFSpread, so the probe reads at +52.
        let lts_from = gms2((2022, 8, 0, 0), Branch::Lts2022);
        let lts = font_probe_file(
            gms2((2023, 6, 0, 0), Branch::Lts2022),
            Fl {
                sdf: false,
                ..FL_2023_6
            },
            fonts,
        );
        let found = detect::<Font>(&lts, lts_from).unwrap();
        assert_eq!(
            found.runtime,
            RuntimeVersion::new(2023, 6, 0, 0),
            "{fonts} font(s), LTS"
        );
        assert_eq!(found.branch, Branch::Lts2022);
    }
    // The probe does not run below 2022.8, nor from 2023.6 up to 2024.5.
    let new = font_probe_file(gm((2023, 6, 0, 0)), FL_2023_6, 1);
    let low = gm((2022, 2, 0, 0));
    assert_eq!(detect::<Font>(&new, low).unwrap(), low);
    let mid = gm((2023, 6, 0, 0));
    assert_eq!(detect::<Font>(&new, mid).unwrap(), mid);
}

#[test]
fn font_probe_detects_2024_11_by_the_extra_glyph_word() {
    // The same probe: after each glyph's 14 bytes, a kerning count that does not
    // end at the next glyph/font means UnknownAlwaysZero precedes it.
    let from = gm((2024, 6, 0, 0));
    for fonts in [1, 2] {
        let new = font_probe_file(gm((2024, 11, 0, 0)), FL_2024_11, fonts);
        assert_eq!(
            detect::<Font>(&new, from).unwrap().runtime,
            RuntimeVersion::new(2024, 11, 0, 0),
            "{fonts} font(s)"
        );
        let old = font_probe_file(from, FL_2023_6, fonts);
        assert_eq!(
            detect::<Font>(&old, from).unwrap(),
            from,
            "{fonts} font(s) without the word"
        );
    }
    // Already 2024.11: nothing to detect.
    let new = font_probe_file(gm((2024, 11, 0, 0)), FL_2024_11, 1);
    let at = gm((2024, 11, 0, 0));
    assert_eq!(detect::<Font>(&new, at).unwrap(), at);
}

#[test]
fn font_probe_detects_2024_14_by_the_missing_padding() {
    // CheckForGM2024_14 (UndertaleChunks.cs:1159-1209): if the last font ends so
    // that 512 more bytes do not fit in the chunk, the padding is gone.
    let from = gm((2024, 13, 0, 0));
    for fonts in [1, 2] {
        let new = font_probe_file(gm((2024, 14, 0, 0)), FL_2024_14, fonts);
        assert_eq!(
            detect::<Font>(&new, from).unwrap().runtime,
            RuntimeVersion::new(2024, 14, 0, 0),
            "{fonts} font(s)"
        );
        let old = font_probe_file(from, FL_2024_11, fonts);
        assert_eq!(
            detect::<Font>(&old, from).unwrap(),
            from,
            "{fonts} font(s) with padding"
        );
    }
    // Older than 2024.13 is not probed.
    let new = font_probe_file(gm((2024, 14, 0, 0)), FL_2024_14, 1);
    let low = gm((2024, 11, 0, 0));
    assert_eq!(detect::<Font>(&new, low).unwrap(), low);
}

#[test]
fn font_null_slot_means_2024_11() {
    let (value, _, _) = font_chunk(FL_2023_2);
    let v = gm((2023, 2, 0, 0));
    let (file, _) = typed_file(v, 16, 3, &value);
    assert_eq!(
        detect::<Font>(&file, v).unwrap().runtime,
        RuntimeVersion::new(2024, 11, 0, 0)
    );
}

// ===========================================================================
// TXTR (UndertaleChunks.cs:1987-2213, Models/UndertaleEmbeddedTexture.cs:97-191,
// Util/GMImage.cs:285-474)
// ===========================================================================

use datawin::chunks::txtr::{EmbeddedTexture, TextureData, TextureGroupSlot, TextureImage, Txtr};

/// A minimal PNG file: signature, IHDR with the given size, IEND (45 bytes).
fn png(w: u32, h: u32) -> Vec<u8> {
    B::at(0)
        .bytes(&[137, 80, 78, 71, 13, 10, 26, 10])
        .bytes(&13u32.to_be_bytes())
        .bytes(b"IHDR")
        .bytes(&w.to_be_bytes())
        .bytes(&h.to_be_bytes())
        .bytes(&[8, 6, 0, 0, 0])
        .u32(0)
        .bytes(&0u32.to_be_bytes())
        .bytes(b"IEND")
        .bytes(&[0xAE, 0x42, 0x60, 0x82])
        .done()
}

/// A BZip2-shaped stream with a byte-aligned footer: header and block magic,
/// `payload` bytes, the footer magic and a 4-byte CRC whose last byte is not 0.
fn bz2(payload: usize) -> Vec<u8> {
    let mut b = B::at(0).bytes(b"BZh91AY&SY").bytes(&vec![0x55; payload]);
    b = b.bytes(&[0x17, 0x72, 0x45, 0x38, 0x50, 0x90]);
    b.bytes(&[0xDE, 0xAD, 0xBE, 0xEF]).done()
}

/// A BZip2-shaped stream whose footer starts 3 bits into a byte, so that it
/// ends partway through the last byte, which is padded with zero bits
/// (GMImage.cs:206-213).
fn bz2_unaligned() -> Vec<u8> {
    let mut bits: Vec<bool> = vec![true, false, true];
    for byte in [0x17u8, 0x72, 0x45, 0x38, 0x50, 0x90, 0xDE, 0xAD, 0xBE, 0xEF] {
        for i in (0..8).rev() {
            bits.push(byte >> i & 1 == 1);
        }
    }
    while !bits.len().is_multiple_of(8) {
        bits.push(false);
    }
    let mut out = b"BZh91AY&SY".to_vec();
    for chunk in bits.chunks(8) {
        out.push(chunk.iter().fold(0u8, |a, &b| a << 1 | b as u8));
    }
    out
}

/// GameMaker's QOI: "fioq", width and height as `i16`, payload length, payload.
fn qoi(w: i16, h: i16, payload: &[u8]) -> Vec<u8> {
    B::at(0)
        .bytes(b"fioq")
        .i16(w)
        .i16(h)
        .u32(payload.len() as u32)
        .bytes(payload)
        .done()
}

/// A DXT1 DDS file of `w x h` pixels with a linear size and one mip level.
fn dds(w: u32, h: u32, body: usize) -> Vec<u8> {
    dds_mips(w, h, body, 1, 0)
}

/// A DXT1 DDS file whose header says `mips` mip levels, with `body` bytes of
/// main level (the linear size) and `extra` bytes of further levels.
fn dds_mips(w: u32, h: u32, body: usize, mips: u32, extra: usize) -> Vec<u8> {
    B::at(0)
        .bytes(b"DDS ")
        .u32(124) // header size
        .u32(0x80000) // flags: DDSD_LINEARSIZE
        .u32(h)
        .u32(w)
        .u32(body as u32) // linear size
        .u32(0) // depth
        .u32(mips) // mip map count
        .zeros(44) // reserved
        .u32(32) // pixel format size
        .u32(0x4) // pixel format flags: DDPF_FOURCC
        .u32(0x3154_5844) // DXT1
        .zeros(40)
        .bytes(&vec![0xAB; body + extra])
        .done()
}

fn embedded(
    scaled: u32,
    mips: Option<u32>,
    slot: Option<(i32, i32, i32)>,
    image: TextureImage,
) -> EmbeddedTexture {
    EmbeddedTexture {
        scaled,
        generated_mips: mips,
        group_slot: slot.map(|(width, height, index_in_group)| TextureGroupSlot {
            width,
            height,
            index_in_group,
        }),
        data: TextureData::Embedded(image),
    }
}

/// The chunk: count, entry pointers, entries (`head` words, then the blob
/// pointer), the blobs each preceded by zero padding to 128, and zero padding
/// to 4. `None` blobs are external (pointer 0).
fn txtr_golden(l: &Layout, textures: &[(Vec<u32>, Option<Vec<u8>>)]) -> Vec<u8> {
    let n = textures.len();
    let entries_at = l.start + 4 + 4 * n;
    let entry_len: Vec<usize> = textures.iter().map(|(h, _)| 4 * (h.len() + 1)).collect();
    let mut entry_at = Vec::new();
    let mut at = entries_at;
    for len in &entry_len {
        entry_at.push(at);
        at += len;
    }
    let mut blob_at = Vec::new();
    for (_, blob) in textures {
        match blob {
            Some(b) => {
                at = at.next_multiple_of(0x80);
                blob_at.push(at as u32);
                at += b.len();
            }
            None => blob_at.push(0),
        }
    }
    let mut b = l.b().u32(n as u32);
    for e in &entry_at {
        b = b.u32(*e as u32);
    }
    for (i, (head, _)) in textures.iter().enumerate() {
        for &w in head {
            b = b.u32(w);
        }
        b = b.u32(blob_at[i]);
    }
    for (_, blob) in textures {
        if let Some(blob) = blob {
            b = b.align(0x80).bytes(blob);
        }
    }
    b.align(4).done()
}

fn blob_of(t: &EmbeddedTexture, v: FormatVersion) -> Option<Vec<u8>> {
    match &t.data {
        TextureData::External { .. } => None,
        TextureData::Embedded(TextureImage::Png(d))
        | TextureData::Embedded(TextureImage::Qoi(d))
        | TextureData::Embedded(TextureImage::Dds(d))
        | TextureData::Embedded(TextureImage::Unknown(d)) => Some(d.clone()),
        TextureData::Embedded(TextureImage::Bz2Qoi {
            width,
            height,
            uncompressed_size,
            data,
        }) => {
            let mut b = B::at(0).bytes(b"2zoq").u16(*width).u16(*height);
            if let Some(s) = uncompressed_size {
                assert!(v.is_at_least(2022, 5, 0, 0));
                b = b.i32(*s);
            }
            Some(b.bytes(data).done())
        }
    }
}

#[test]
fn txtr_gms1_entries_are_scaled_and_a_pointer() {
    // Before GMS2: 8-byte entries (UndertaleEmbeddedTexture.cs:99-100 skip the
    // mips word), blobs 128-aligned, the end 4-aligned. The first image is 45
    // bytes, so its padding is the zeros up to the second blob.
    for v in [gms1(14), gms1(15), gms1(16)] {
        let a = embedded(0, None, None, TextureImage::Png(png(4, 4)));
        let b = embedded(1, None, None, TextureImage::Png(png(8, 2)));
        let value = Txtr {
            textures: vec![a, b],
        };
        check(v, 1, 0, &value, |l| {
            txtr_golden(l, &[(vec![0], Some(png(4, 4))), (vec![1], Some(png(8, 2)))])
        });
    }
}

#[test]
fn txtr_unknown_format_runs_to_the_next_blob() {
    // An unrecognised blob is "represented by raw bytes, including any
    // padding" (GMImage.cs:471-473): it extends to the next blob's start.
    let v = gms1(15);
    let raw: Vec<u8> = (1..=20).collect();
    let mut padded = raw.clone();
    // The next blob starts at the next multiple of 128 of the absolute position.
    let (_, probe) = typed_file(v, 1, 0, &Txtr { textures: vec![] });
    // Count, two pointers and two 8-byte entries come first.
    let blob0 = (probe.start + 4 + 8 + 16).next_multiple_of(0x80);
    let blob1 = (blob0 + 20).next_multiple_of(0x80);
    padded.resize(blob1 - blob0, 0);
    let value = Txtr {
        textures: vec![
            embedded(0, None, None, TextureImage::Unknown(padded.clone())),
            embedded(0, None, None, TextureImage::Png(png(2, 2))),
        ],
    };
    check(v, 1, 0, &value, |l| {
        txtr_golden(
            l,
            &[(vec![0], Some(padded.clone())), (vec![0], Some(png(2, 2)))],
        )
    });
}

#[test]
fn txtr_gms2_before_2_0_6_has_no_mips_word() {
    let v = gms2_old((2, 0, 0, 0));
    let value = Txtr {
        textures: vec![embedded(1, None, None, TextureImage::Png(png(4, 4)))],
    };
    check(v, 16, 0, &value, |l| {
        txtr_golden(l, &[(vec![1], Some(png(4, 4)))])
    });
}

#[test]
fn txtr_gms2_from_2_0_6_has_generated_mips() {
    let v = gms2_old((2, 0, 6, 0));
    let value = Txtr {
        textures: vec![
            embedded(1, Some(3), None, TextureImage::Png(png(4, 4))),
            embedded(0, Some(0), None, TextureImage::Qoi(qoi(4, 4, &[1, 2, 3]))),
        ],
    };
    check(v, 16, 0, &value, |l| {
        txtr_golden(
            l,
            &[
                (vec![1, 3], Some(png(4, 4))),
                (vec![0, 0], Some(qoi(4, 4, &[1, 2, 3]))),
            ],
        )
    });
}

#[test]
fn txtr_2022_3_adds_the_block_size() {
    // The block size is the length of the written image, without padding
    // (UndertaleEmbeddedTexture.cs:162-170). 2022.3 BZip2 images have no
    // uncompressed size.
    let v = gms2_old((2022, 3, 0, 0));
    let stream = bz2(30);
    let image = TextureImage::Bz2Qoi {
        width: 64,
        height: 32,
        uncompressed_size: None,
        data: stream.clone(),
    };
    let value = Txtr {
        textures: vec![
            embedded(1, Some(0), None, TextureImage::Png(png(4, 4))),
            embedded(1, Some(0), None, image),
            embedded(1, Some(0), None, TextureImage::Qoi(qoi(2, 2, &[7; 9]))),
        ],
    };
    check(v, 16, 0, &value, |l| {
        let bz = blob_of(&value.textures[1], v).unwrap();
        assert_eq!(bz.len(), 8 + stream.len());
        txtr_golden(
            l,
            &[
                (vec![1, 0, 45], Some(png(4, 4))),
                (vec![1, 0, bz.len() as u32], Some(bz)),
                (vec![1, 0, 12 + 9], Some(qoi(2, 2, &[7; 9]))),
            ],
        )
    });
}

#[test]
fn txtr_2022_5_stores_the_uncompressed_size_of_bzip2_images() {
    let v = gms2_old((2022, 5, 0, 0));
    let image = TextureImage::Bz2Qoi {
        width: 1024,
        height: 512,
        uncompressed_size: Some(2_097_152),
        data: bz2(40),
    };
    let value = Txtr {
        textures: vec![embedded(1, Some(0), None, image)],
    };
    check(v, 16, 0, &value, |l| {
        let blob = blob_of(&value.textures[0], v).unwrap();
        // "2zoq", width, height, the size, then the stream (GMImage.cs:989-1003).
        assert_eq!(&blob[8..12], &2_097_152i32.to_le_bytes());
        txtr_golden(l, &[(vec![1, 0, blob.len() as u32], Some(blob))])
    });
}

#[test]
fn txtr_bzip2_stream_end_is_found_from_a_footer_that_is_not_byte_aligned() {
    let v = gms2_old((2022, 5, 0, 0));
    let stream = bz2_unaligned();
    assert_eq!(stream.len(), 21);
    let image = TextureImage::Bz2Qoi {
        width: 16,
        height: 16,
        uncompressed_size: Some(1024),
        data: stream,
    };
    let value = Txtr {
        textures: vec![
            embedded(1, Some(0), None, image),
            embedded(1, Some(0), None, TextureImage::Png(png(3, 3))),
        ],
    };
    check(v, 16, 0, &value, |l| {
        let blob = blob_of(&value.textures[0], v).unwrap();
        txtr_golden(
            l,
            &[
                (vec![1, 0, blob.len() as u32], Some(blob)),
                (vec![1, 0, 45], Some(png(3, 3))),
            ],
        )
    });
}

#[test]
fn txtr_2022_9_adds_size_and_index_in_group() {
    let v = gm((2023, 2, 0, 0));
    let value = Txtr {
        textures: vec![
            embedded(
                1,
                Some(0),
                Some((256, 128, 0)),
                TextureImage::Png(png(4, 4)),
            ),
            embedded(1, Some(0), Some((64, 64, 1)), TextureImage::Png(png(2, 2))),
        ],
    };
    check(v, 16, 0, &value, |l| {
        txtr_golden(
            l,
            &[
                (vec![1, 0, 45, 256, 128, 0], Some(png(4, 4))),
                (vec![1, 0, 45, 64, 64, 1], Some(png(2, 2))),
            ],
        )
    });
    // 2022.9 is also where the pre-2023 LTS branch stands.
    check(
        gms2((2022, 9, 0, 0), Branch::Lts2022),
        16,
        0,
        &Txtr {
            textures: vec![embedded(
                1,
                Some(0),
                Some((8, 8, 2)),
                TextureImage::Png(png(1, 1)),
            )],
        },
        |l| txtr_golden(l, &[(vec![1, 0, 45, 8, 8, 2], Some(png(1, 1)))]),
    );
}

#[test]
fn txtr_external_textures_have_a_zero_pointer_and_keep_their_block_size() {
    let v = gm((2023, 2, 0, 0));
    let external = EmbeddedTexture {
        scaled: 1,
        generated_mips: Some(0),
        group_slot: Some(TextureGroupSlot {
            width: 32,
            height: 32,
            index_in_group: 7,
        }),
        data: TextureData::External {
            block_size: Some(5555),
        },
    };
    let value = Txtr {
        textures: vec![
            embedded(1, Some(0), Some((4, 4, 0)), TextureImage::Png(png(4, 4))),
            external,
            embedded(1, Some(0), Some((4, 4, 1)), TextureImage::Png(png(4, 4))),
        ],
    };
    check(v, 16, 0, &value, |l| {
        txtr_golden(
            l,
            &[
                (vec![1, 0, 45, 4, 4, 0], Some(png(4, 4))),
                (vec![1, 0, 5555, 32, 32, 7], None),
                (vec![1, 0, 45, 4, 4, 1], Some(png(4, 4))),
            ],
        )
    });
    // Before 2022.3 an external texture stores no block size.
    let old = gms2_old((2, 2, 1, 0));
    let value = Txtr {
        textures: vec![EmbeddedTexture {
            scaled: 0,
            generated_mips: Some(0),
            group_slot: None,
            data: TextureData::External { block_size: None },
        }],
    };
    check(old, 16, 0, &value, |l| {
        txtr_golden(l, &[(vec![0, 0], None)])
    });
}

#[test]
fn txtr_dds_size_comes_from_its_header() {
    let v = gm((2023, 2, 0, 0));
    let file = dds(4, 4, 8);
    assert_eq!(file.len(), 136);
    let value = Txtr {
        textures: vec![
            embedded(1, Some(0), Some((4, 4, 0)), TextureImage::Dds(file.clone())),
            embedded(1, Some(0), Some((4, 4, 1)), TextureImage::Png(png(4, 4))),
        ],
    };
    check(v, 16, 0, &value, |l| {
        txtr_golden(
            l,
            &[
                (vec![1, 0, 136, 4, 4, 0], Some(file.clone())),
                (vec![1, 0, 45, 4, 4, 1], Some(png(4, 4))),
            ],
        )
    });
}

#[test]
fn txtr_dds_mip_levels_add_their_blocks() {
    // GMImage.cs:411-429: each further level halves the size (at least 1x1)
    // and adds `((w + 3) / 4) * ((h + 3) / 4) * 8` bytes for DXT1. An 8x8 main
    // level of 32 bytes, then 4x4, 2x2 and 1x1 levels of 8 bytes each.
    let v = gm((2023, 2, 0, 0));
    let file = dds_mips(8, 8, 32, 4, 24);
    assert_eq!(file.len(), 128 + 32 + 24);
    let value = Txtr {
        textures: vec![embedded(
            1,
            Some(0),
            Some((8, 8, 0)),
            TextureImage::Dds(file.clone()),
        )],
    };
    check(v, 16, 0, &value, |l| {
        txtr_golden(l, &[(vec![1, 0, 184, 8, 8, 0], Some(file.clone()))])
    });
    // Levels beyond 1x1 each add 8 bytes: the sum is closed-form, and a mip
    // count the file controls cannot make the reader loop for long.
    let big = dds_mips(8, 8, 32, 0xFFFF_FFFF, 0);
    let e = parse_raw_err::<Txtr>(v, 16, 0, |l| {
        let at = (l.start + 28 + 4).next_multiple_of(0x80);
        l.b()
            .u32(1)
            .u32(l.start as u32 + 8)
            .u32(1)
            .u32(0)
            .u32(big.len() as u32)
            .u32(8)
            .u32(8)
            .u32(0)
            .u32(at as u32)
            .align(0x80)
            .bytes(&big)
            .done()
    });
    assert_parse_error(&e, "DDS data runs past the file");
}

#[test]
fn txtr_empty_chunk() {
    for v in [gms1(15), gm((2023, 2, 0, 0))] {
        check(v, align_of(v), 0, &Txtr { textures: vec![] }, |l| {
            l.b().u32(0).done()
        });
    }
}

#[test]
fn txtr_serialize_refuses_fields_that_do_not_fit_the_version() {
    let w = |v: FormatVersion, t: EmbeddedTexture| {
        let mut w = FormWriter::new(v, 16);
        w.push(&strg()).unwrap();
        w.push(&Txtr { textures: vec![t] }).unwrap_err()
    };
    let png1 = || TextureImage::Png(png(1, 1));
    // GeneratedMips before 2.0.6, and missing from it.
    let e = w(gms2_old((2, 0, 0, 0)), embedded(0, Some(0), None, png1()));
    assert_parse_error(&e, "GeneratedMips must be absent");
    let e = w(gms2_old((2, 0, 6, 0)), embedded(0, None, None, png1()));
    assert_parse_error(&e, "GeneratedMips must be present");
    // The group slot belongs to 2022.9.
    let e = w(
        gm((2022, 5, 0, 0)),
        embedded(0, Some(0), Some((1, 1, 0)), png1()),
    );
    assert_parse_error(&e, "the group slot must be absent");
    let e = w(gm((2023, 2, 0, 0)), embedded(0, Some(0), None, png1()));
    assert_parse_error(&e, "the group slot must be present");
    // BZip2 images store their uncompressed size from 2022.5 only.
    let bz = |size| TextureImage::Bz2Qoi {
        width: 1,
        height: 1,
        uncompressed_size: size,
        data: bz2(3),
    };
    let e = w(
        gms2_old((2022, 3, 0, 0)),
        embedded(0, Some(0), None, bz(Some(4))),
    );
    assert_parse_error(&e, "uncompressed size must be present exactly from 2022.5");
    let e = w(
        gm((2023, 2, 0, 0)),
        embedded(0, Some(0), Some((1, 1, 0)), bz(None)),
    );
    assert_parse_error(&e, "uncompressed size must be present exactly from 2022.5");
    // An external texture's block size exists from 2022.3 only.
    let ext = |bs| EmbeddedTexture {
        scaled: 0,
        generated_mips: Some(0),
        group_slot: None,
        data: TextureData::External { block_size: bs },
    };
    let e = w(gms2_old((2022, 3, 0, 0)), ext(None));
    assert_parse_error(&e, "the external block size must be present");
    let e = w(gms2_old((2, 3, 0, 0)), ext(Some(5)));
    assert_parse_error(&e, "the external block size must be absent");
}

/// A GMS1 TXTR with one entry (`scaled`, `blob_ptr`) and `blob_bytes` after
/// zero padding to the next 128-byte boundary.
fn txtr_raw(l: &Layout, scaled: u32, blob_ptr: u32, blob_bytes: &[u8]) -> Vec<u8> {
    l.b()
        .u32(1)
        .u32(l.start as u32 + 8)
        .u32(scaled)
        .u32(blob_ptr)
        .align(0x80)
        .bytes(blob_bytes)
        .align(4)
        .done()
}

#[test]
fn txtr_refusals_when_parsing() {
    let v = gms1(15);
    // A null entry: UndertaleModTool dereferences it.
    let e = parse_raw_err::<Txtr>(v, 1, 0, |l| l.b().u32(1).u32(0).done());
    assert_unsupported(&e, "null texture entry 0");
    // A blob pointer that is not where the blob is.
    let e = parse_raw_err::<Txtr>(v, 1, 0, |l| {
        let at = (l.start + 16).next_multiple_of(0x80);
        txtr_raw(l, 0, at as u32 + 4, &png(1, 1))
    });
    assert_parse_error(&e, "TXTR blob object 0");
    // Non-zero bytes in the alignment padding in front of the blob.
    let e = parse_raw_err::<Txtr>(v, 1, 0, |l| {
        l.b()
            .u32(1)
            .u32(l.start as u32 + 8)
            .u32(0)
            .u32(((l.start + 16).next_multiple_of(0x80)) as u32)
            .u8(7)
            .done()
    });
    assert_parse_error(&e, "non-zero alignment padding");
    // A PNG whose IHDR claims a size beyond the maximum.
    let e = parse_raw_err::<Txtr>(v, 1, 0, |l| {
        let at = (l.start + 16).next_multiple_of(0x80);
        txtr_raw(l, 0, at as u32, &png(20000, 1))
    });
    assert_parse_error(&e, "width out of range");
    // 2022.3: the stored block size must be the image length, which is what
    // UndertaleModTool writes back.
    let v3 = gms2_old((2022, 3, 0, 0));
    let e = parse_raw_err::<Txtr>(v3, 16, 0, |l| {
        let at = (l.start + 24).next_multiple_of(0x80);
        l.b()
            .u32(1)
            .u32(l.start as u32 + 8)
            .u32(0)
            .u32(0)
            .u32(60) // block size: the PNG is 45 bytes
            .u32(at as u32)
            .align(0x80)
            .bytes(&png(1, 1))
            .zeros(15)
            .done()
    });
    assert_unsupported(&e, "rewrites the block size");
}

// --- probes -----------------------------------------------------------------

#[test]
fn txtr_probe_detects_2022_3_with_one_or_more_textures() {
    // CheckFor2022_3And5 (UndertaleChunks.cs:1994-2067): with one texture the
    // word after the entry's third word is the texture pointer (> 0) in the
    // new layout and padding in the old; with several, the entry stride is 16.
    let from = gms2_old((2, 3, 0, 0));
    for n in [1usize, 2, 3] {
        let tex = |i: usize| embedded(1, Some(0), None, TextureImage::Png(png(2 + i as u32, 2)));
        let value = Txtr {
            textures: (0..n).map(tex).collect(),
        };
        let (new, _) = typed_file(gms2_old((2022, 3, 0, 0)), 16, 0, &value);
        assert_eq!(
            detect::<Txtr>(&new, from).unwrap().runtime,
            RuntimeVersion::new(2022, 3, 0, 0),
            "{n} texture(s) in the 2022.3 layout"
        );
        let (old, _) = typed_file(from, 16, 0, &value);
        assert_eq!(
            detect::<Txtr>(&old, from).unwrap(),
            from,
            "{n} texture(s) in the 2.3 layout"
        );
    }
    // An empty list could false positive: it does not.
    let (empty, _) = typed_file(from, 16, 0, &Txtr { textures: vec![] });
    assert_eq!(detect::<Txtr>(&empty, from).unwrap(), from);
    // Not run before 2.3 or from 2022.3.
    let value = Txtr {
        textures: vec![embedded(1, Some(0), None, TextureImage::Png(png(2, 2)))],
    };
    let (new, _) = typed_file(gms2_old((2022, 3, 0, 0)), 16, 0, &value);
    let early = gms2_old((2, 2, 1, 0));
    assert_eq!(
        detect::<Txtr>(&new, early).unwrap().runtime,
        RuntimeVersion::new(2, 2, 1, 0)
    );
    let at = gms2_old((2022, 3, 0, 0));
    assert_eq!(detect::<Txtr>(&new, at).unwrap(), at);
}

#[test]
fn txtr_probe_detects_2022_5_from_the_bzip2_header() {
    // After 2022.3 is found, the first BZip2+QOI texture decides: the 2022.5
    // layout has the uncompressed size in front of the BZip2 stream, so the
    // bytes after the 8-byte header are not "BZh1AY&SY" (:2038-2054).
    let from = gms2_old((2, 3, 0, 0));
    let bzip = |size: Option<i32>| TextureImage::Bz2Qoi {
        width: 16,
        height: 16,
        uncompressed_size: size,
        data: bz2(20),
    };
    let build = |v: FormatVersion, size| {
        let value = Txtr {
            textures: vec![
                embedded(1, Some(0), None, TextureImage::Png(png(2, 2))),
                embedded(1, Some(0), None, bzip(size)),
            ],
        };
        typed_file(v, 16, 0, &value).0
    };
    let f3 = build(gms2_old((2022, 3, 0, 0)), None);
    assert_eq!(
        detect::<Txtr>(&f3, from).unwrap().runtime,
        RuntimeVersion::new(2022, 3, 0, 0)
    );
    let f5 = build(gms2_old((2022, 5, 0, 0)), Some(4096));
    assert_eq!(
        detect::<Txtr>(&f5, from).unwrap().runtime,
        RuntimeVersion::new(2022, 5, 0, 0)
    );
    // Only PNG textures: nothing says 2022.5.
    let png_only = typed_file(
        gms2_old((2022, 3, 0, 0)),
        16,
        0,
        &Txtr {
            textures: vec![
                embedded(1, Some(0), None, TextureImage::Png(png(2, 2))),
                embedded(1, Some(0), None, TextureImage::Png(png(2, 2))),
            ],
        },
    )
    .0;
    assert_eq!(
        detect::<Txtr>(&png_only, from).unwrap().runtime,
        RuntimeVersion::new(2022, 3, 0, 0)
    );
}

#[test]
fn txtr_probe_detects_gms2_2_0_6() {
    // CheckForGMS2_0_6 (UndertaleChunks.cs:2086-2131): with two or more
    // textures the pointer distance is 8 without the mips word; with one, the
    // word after the entry's minimal size is 0 without it.
    let from = gms2_old((2, 0, 0, 0));
    for n in [1usize, 2] {
        let tex = |mips: Option<u32>| embedded(1, mips, None, TextureImage::Png(png(2, 2)));
        let new = Txtr {
            textures: (0..n).map(|_| tex(Some(0))).collect(),
        };
        let (f, _) = typed_file(gms2_old((2, 0, 6, 0)), 16, 0, &new);
        assert_eq!(
            detect::<Txtr>(&f, from).unwrap().runtime,
            RuntimeVersion::new(2, 0, 6, 0),
            "{n} texture(s) with the mips word"
        );
        let old = Txtr {
            textures: (0..n).map(|_| tex(None)).collect(),
        };
        let (f, _) = typed_file(from, 16, 0, &old);
        assert_eq!(
            detect::<Txtr>(&f, from).unwrap(),
            from,
            "{n} texture(s) without it"
        );
    }
    // Not on GMS1 files, and not once 2.0.6 is known.
    let new = Txtr {
        textures: vec![embedded(1, Some(0), None, TextureImage::Png(png(2, 2)))],
    };
    let (f, _) = typed_file(gms2_old((2, 0, 6, 0)), 16, 0, &new);
    assert_eq!(detect::<Txtr>(&f, gms1(15)).unwrap(), gms1(15));
    let at = gms2_old((2, 0, 6, 0));
    assert_eq!(detect::<Txtr>(&f, at).unwrap(), at);
    // An empty list says nothing.
    let (empty, _) = typed_file(from, 16, 0, &Txtr { textures: vec![] });
    assert_eq!(detect::<Txtr>(&empty, from).unwrap(), from);
}

#[test]
fn txtr_null_entry_pointer_means_2024_11_in_the_probe() {
    let v = gm((2023, 2, 0, 0));
    let (f, _) = raw_file(v, 16, 0, *b"TXTR", |l| l.b().u32(1).u32(0).done());
    assert_eq!(
        detect::<Txtr>(&f, v).unwrap().runtime,
        RuntimeVersion::new(2024, 11, 0, 0)
    );
}

// ===========================================================================
// SPRT (UndertaleChunks.cs:595-760, Models/UndertaleSprite.cs:374-780)
// ===========================================================================

use datawin::chunks::sprt::{
    NineSlice, Playback, SepMaskType, SpecialSprite, SpinePage, SpinePageData, SpinePages,
    SpineSprite, SpriteBody, SpriteEntry, SpriteFrames, SpriteKind, Sprt, TileMode,
};

fn sprite(
    name: u32,
    size: (u32, u32),
    margins: (i32, i32, i32, i32),
    body: SpriteBody,
) -> SpriteEntry {
    SpriteEntry {
        name: StringRef(name),
        width: size.0,
        height: size.1,
        bbox_left: margins.0,
        bbox_right: margins.1,
        bbox_bottom: margins.2,
        bbox_top: margins.3,
        transparent: false,
        smooth: true,
        preload: false,
        bbox_mode: 1,
        sep_masks: SepMaskType::Precise,
        origin_x: 3,
        origin_y: -4,
        body,
    }
}

fn mask(len: usize, seed: u8) -> Vec<u8> {
    (0..len).map(|i| seed.wrapping_add(i as u8)).collect()
}

fn frames(tex: &[Option<u32>], masks: &[Vec<u8>]) -> SpriteFrames {
    SpriteFrames {
        tpag_indices: tex.to_vec(),
        masks: masks.to_vec(),
    }
}

/// The 14 words after which a sprite's body starts (UndertaleSprite.cs:376-389).
fn sprite_head(b: B, l: &Layout, s: &SpriteEntry) -> B {
    b.u32(l.s(s.name.0 as usize))
        .u32(s.width)
        .u32(s.height)
        .i32(s.bbox_left)
        .i32(s.bbox_right)
        .i32(s.bbox_bottom)
        .i32(s.bbox_top)
        .u32(s.transparent as u32)
        .u32(s.smooth as u32)
        .u32(s.preload as u32)
        .u32(s.bbox_mode)
        .u32(s.sep_masks as u32)
        .i32(s.origin_x)
        .i32(s.origin_y)
}

/// The texture list and the masks (UndertaleSprite.cs:417-418, :548-566).
fn frames_bytes(b: B, l: &Layout, f: &SpriteFrames) -> B {
    let mut b = b.u32(f.tpag_indices.len() as u32);
    for t in &f.tpag_indices {
        b = b.u32(t.map_or(0, |t| l.t(t as usize)));
    }
    b = b.u32(f.masks.len() as u32);
    let mut total = 0;
    for m in &f.masks {
        b = b.bytes(m);
        total += m.len();
    }
    b.zeros((4 - total % 4) % 4)
}

/// A sprite chunk: count, pointers, then each present sprite, 4-aligned.
fn sprt_golden(l: &Layout, sprites: &[Option<&dyn Fn(B) -> B>]) -> Vec<u8> {
    let mut at = l.start + 4 + 4 * sprites.len();
    let mut pointers = Vec::new();
    let mut bodies = Vec::new();
    for s in sprites {
        match s {
            None => pointers.push(0),
            Some(f) => {
                at = at.next_multiple_of(4);
                pointers.push(at as u32);
                let body = f(B::at(at)).done();
                at += body.len();
                bodies.push((pointers.len() - 1, body));
            }
        }
    }
    let mut b = l.b().u32(sprites.len() as u32);
    for p in &pointers {
        b = b.u32(*p);
    }
    for (_, body) in bodies {
        b = b.align(4).bytes(&body);
    }
    b.done()
}

fn plain<'a>(s: &'a SpriteEntry, l: &'a Layout) -> impl Fn(B) -> B + 'a {
    move |b| {
        let SpriteBody::Plain(f) = &s.body else {
            panic!("not a plain sprite")
        };
        frames_bytes(sprite_head(b, l, s), l, f)
    }
}

#[test]
fn sprt_plain_sprites_in_every_bytecode() {
    // A plain sprite: header, texture list, masks; each sprite starts 4-aligned
    // (PrePaddedObject). 16x16 gives 32-byte masks; 10x3 gives 6-byte masks,
    // whose total of 6 is padded to 8.
    for v in [gms1(14), gms1(15), gms1(16)] {
        let a = sprite(
            0,
            (16, 16),
            (0, 15, 15, 0),
            SpriteBody::Plain(frames(
                &[Some(0), None, Some(1)],
                &[mask(32, 1), mask(32, 40)],
            )),
        );
        let b = sprite(
            1,
            (10, 3),
            (0, 9, 2, 0),
            SpriteBody::Plain(frames(&[Some(1)], &[mask(6, 90)])),
        );
        let value = Sprt {
            sprites: vec![Some(a.clone()), None, Some(b.clone())],
        };
        check(v, 1, 2, &value, |l| {
            sprt_golden(l, &[Some(&plain(&a, l)), None, Some(&plain(&b, l))])
        });
    }
}

#[test]
fn sprt_sprite_without_masks_or_frames() {
    let a = sprite(2, (8, 8), (0, 7, 7, 0), SpriteBody::Plain(frames(&[], &[])));
    let value = Sprt {
        sprites: vec![Some(a.clone())],
    };
    check(gms1(15), 1, 0, &value, |l| {
        sprt_golden(l, &[Some(&plain(&a, l))])
    });
}

#[test]
fn sprt_mask_size_follows_the_bounding_box_from_2024_6() {
    // CalculateMaskDimensions (UndertaleSprite.cs:919-926): the sprite size
    // before 2024.6 (16x16 -> 32 bytes), the bounding box from it
    // (margins 2..9 x 1..7 -> 8x7 -> 7 bytes).
    let margins = (2, 9, 7, 1);
    for (v, len) in [
        (gms2_old((2, 3, 2, 0)), 32usize),
        (gm((2023, 2, 0, 0)), 32),
        (gm((2024, 6, 0, 0)), 7),
        (gm((2024, 14, 0, 0)), 7),
    ] {
        let a = sprite(
            0,
            (16, 16),
            margins,
            SpriteBody::Plain(frames(
                &[Some(0)],
                &[mask(len, 5), mask(len, 6), mask(len, 7)],
            )),
        );
        let value = Sprt {
            sprites: vec![Some(a.clone())],
        };
        check(v, 16, 1, &value, |l| sprt_golden(l, &[Some(&plain(&a, l))]));
        // Masks of the other size are refused when writing.
        let wrong = if len == 7 { 32 } else { 7 };
        let bad = Sprt {
            sprites: vec![Some(sprite(
                0,
                (16, 16),
                margins,
                SpriteBody::Plain(frames(&[Some(0)], &[mask(wrong, 1)])),
            ))],
        };
        let mut w = FormWriter::new(v, 16);
        w.push(&strg()).unwrap();
        w.push(&tpag(1)).unwrap();
        assert_parse_error(&w.push(&bad).unwrap_err(), "mask size");
    }
}

fn special(
    version: u32,
    playback: Option<(f32, AnimSpeedType)>,
    kind: SpriteKind,
    nine_slice: Option<NineSlice>,
) -> SpriteBody {
    SpriteBody::Special(Box::new(SpecialSprite {
        version,
        playback: playback.map(|(speed, speed_type)| Playback { speed, speed_type }),
        kind,
        sequence: None,
        nine_slice,
    }))
}

fn nine() -> NineSlice {
    NineSlice {
        left: 1,
        top: 2,
        right: 3,
        bottom: 4,
        enabled: true,
        tile_modes: [
            TileMode::Stretch,
            TileMode::Repeat,
            TileMode::Mirror,
            TileMode::BlankRepeat,
            TileMode::Hide,
        ],
    }
}

fn nine_bytes(b: B, n: &NineSlice) -> B {
    let mut b = b
        .i32(n.left)
        .i32(n.top)
        .i32(n.right)
        .i32(n.bottom)
        .u32(n.enabled as u32);
    for m in n.tile_modes {
        b = b.i32(m as i32);
    }
    b
}

/// A special sprite's marker, version, type and GMS2 extras, with the nine-slice
/// offset patched in `nine_at` (0 for none) (UndertaleSprite.cs:395-412).
fn special_head(b: B, sp: &SpecialSprite, type_code: u32, nine_at: u32) -> B {
    let mut b = b.i32(-1).u32(sp.version).u32(type_code);
    if let Some(p) = &sp.playback {
        b = b.f32(p.speed).u32(p.speed_type.0);
        if sp.version >= 2 {
            b = b.u32(0); // sequence offset
            if sp.version >= 3 {
                b = b.u32(nine_at);
            }
        }
    }
    b
}

#[test]
fn sprt_keeps_an_animation_speed_type_outside_the_declared_names() {
    // UndertaleModTool casts the word to its enum without validating it
    // (UndertaleSprite.cs:620), so an undeclared value is data that must survive a
    // round trip, not an error.
    let v = gm((2023, 2, 0, 0));
    let a = sprite(
        0,
        (16, 16),
        (0, 15, 15, 0),
        special(
            1,
            Some((15.0, AnimSpeedType(2))),
            SpriteKind::Normal(frames(&[Some(1), Some(0)], &[mask(32, 1)])),
            None,
        ),
    );
    let value = Sprt {
        sprites: vec![Some(a)],
    };
    let (f, _) = typed_file(v, 16, 2, &value);
    assert_eq!(parse::<Sprt>(&f, v).unwrap(), value);
}

#[test]
fn sprt_special_normal_sprite_in_gms2() {
    // -1, SVersion, type 0, speed, speed type, then per SVersion the sequence
    // and nine-slice offsets, then textures and masks; the nine-slice follows
    // the masks and the offset points at it.
    for version in [1u32, 2, 3] {
        let nine_slice = (version >= 3).then(nine);
        let a = sprite(
            0,
            (16, 16),
            (0, 15, 15, 0),
            special(
                version,
                Some((15.0, AnimSpeedType::FRAMES_PER_SECOND)),
                SpriteKind::Normal(frames(&[Some(1), Some(0)], &[mask(32, 1)])),
                nine_slice,
            ),
        );
        let value = Sprt {
            sprites: vec![Some(a.clone())],
        };
        let SpriteBody::Special(sp) = a.body.clone() else {
            unreachable!()
        };
        let SpriteKind::Normal(f) = sp.kind.clone() else {
            unreachable!()
        };
        check(gm((2023, 2, 0, 0)), 16, 2, &value, |l| {
            sprt_golden(
                l,
                &[Some(&|b: B| {
                    let head = sprite_head(b, l, &a);
                    // The nine-slice follows the masks, and its offset points at it.
                    let after_masks =
                        frames_bytes(special_head(B::at(head.pos()), &sp, 0, 0), l, &f).pos();
                    let b = frames_bytes(special_head(head, &sp, 0, after_masks as u32), l, &f);
                    match &sp.nine_slice {
                        Some(n) => nine_bytes(b, n),
                        None => b,
                    }
                })],
            )
        });
    }
}

#[test]
fn sprt_special_sprite_before_gms2_has_no_gms2_extras() {
    // UndertaleSprite.cs:398, :617: speed, speed type and the offsets exist in
    // GMS2 files only. (Special sprites are rare before GMS2, but the marker
    // exists: "technically this seems to be able to occur on older versions".)
    let a = sprite(
        0,
        (8, 8),
        (0, 7, 7, 0),
        special(
            3,
            None,
            SpriteKind::Normal(frames(&[Some(0)], &[mask(8, 3)])),
            None,
        ),
    );
    let value = Sprt {
        sprites: vec![Some(a.clone())],
    };
    let SpriteBody::Special(sp) = a.body.clone() else {
        unreachable!()
    };
    let SpriteKind::Normal(f) = sp.kind.clone() else {
        unreachable!()
    };
    check(gms1(16), 1, 1, &value, |l| {
        sprt_golden(
            l,
            &[Some(&|b: B| {
                let b = sprite_head(b, l, &a).i32(-1).u32(3).u32(0);
                frames_bytes(b, l, &f)
            })],
        )
    });
}

#[test]
fn sprt_nine_slice_offset_zero_means_none() {
    // SVersion 3 with a zero nine-slice offset has no nine-slice.
    let a = sprite(
        0,
        (8, 8),
        (0, 7, 7, 0),
        special(
            3,
            Some((30.0, AnimSpeedType::FRAMES_PER_GAME_FRAME)),
            SpriteKind::Normal(frames(&[], &[])),
            None,
        ),
    );
    let value = Sprt {
        sprites: vec![Some(a.clone())],
    };
    let SpriteBody::Special(sp) = a.body.clone() else {
        unreachable!()
    };
    check(gm((2023, 2, 0, 0)), 16, 0, &value, |l| {
        sprt_golden(
            l,
            &[Some(&|b: B| {
                let b = special_head(sprite_head(b, l, &a), &sp, 0, 0);
                frames_bytes(b, l, &frames(&[], &[]))
            })],
        )
    });
}

// --- Spine ------------------------------------------------------------------

/// "{}x" and "a" as UndertaleModTool stores them (UndertaleSprite.cs:580-590):
/// `byte += (byte)k; k *= k + 1` from k = 42, per blob. By hand: '{' 0x7B +
/// 0x2A = 0xA5; k = 42 * 43 = 1806, low byte 0x0E, '}' 0x7D + 0x0E = 0x8B;
/// k = 1806 * 1807 = 3263442, low byte 0xD2, 'x' 0x78 + 0xD2 = 0x14A -> 0x4A.
/// 'a' 0x61 + 0x2A = 0x8B.
const SPINE_JSON: &str = "{}x";
const SPINE_JSON_ENCODED: [u8; 3] = [0xA5, 0x8B, 0x4A];
const SPINE_ATLAS: &str = "a";
const SPINE_ATLAS_ENCODED: [u8; 1] = [0x8B];

fn spine_sprite_value(
    sprite_version: u32,
    textures: Option<Vec<Option<u32>>>,
    pages: SpinePages,
) -> SpriteEntry {
    sprite(
        0,
        (16, 16),
        (0, 15, 15, 0),
        special(
            sprite_version,
            Some((15.0, AnimSpeedType::FRAMES_PER_SECOND)),
            SpriteKind::Spine(SpineSprite {
                textures,
                json: SPINE_JSON.into(),
                atlas: SPINE_ATLAS.into(),
                pages,
            }),
            None,
        ),
    )
}

/// Everything before the Spine data: header, marker, SVersion 2, type 2,
/// playback speed and the sequence offset (UndertaleSprite.cs:395-404).
fn spine_head(l: &Layout, a: &SpriteEntry, b: B) -> B {
    sprite_head(b, l, a)
        .i32(-1)
        .u32(2)
        .u32(2)
        .f32(15.0)
        .u32(0)
        .u32(0)
}

#[test]
fn sprt_spine_version_1_has_one_inline_atlas() {
    // UndertaleSprite.cs:440-457: header (version, JSON length, atlas length,
    // blob length), page size, then JSON, atlas, blob.
    let v = gms2_old((2, 3, 2, 0));
    let a = spine_sprite_value(
        2,
        None,
        SpinePages::V1 {
            page_width: 256,
            page_height: 128,
            tex_blob: vec![1, 2, 3, 4, 5],
        },
    );
    let value = Sprt {
        sprites: vec![Some(a.clone())],
    };
    check(v, 16, 0, &value, |l| {
        sprt_golden(
            l,
            &[Some(&|b: B| {
                spine_head(l, &a, b)
                    .i32(1)
                    .i32(3)
                    .i32(1)
                    .i32(5)
                    .i32(256)
                    .i32(128)
                    .bytes(&SPINE_JSON_ENCODED)
                    .bytes(&SPINE_ATLAS_ENCODED)
                    .bytes(&[1, 2, 3, 4, 5])
            })],
        )
    });
}

fn blob_page(w: i32, h: i32, blob: &[u8]) -> SpinePage {
    SpinePage {
        page_width: w,
        page_height: h,
        data: SpinePageData::Blob(blob.to_vec()),
    }
}

#[test]
fn sprt_spine_versions_2_and_3_have_a_page_list() {
    // Version 3 adds the cache version, always 1 (UndertaleSprite.cs:436, :668).
    let v = gms2_old((2, 3, 2, 0));
    for version in [2i32, 3] {
        let pages = vec![blob_page(64, 32, &[9, 8]), blob_page(16, 16, &[7])];
        let a = spine_sprite_value(
            2,
            None,
            if version == 2 {
                SpinePages::V2(pages)
            } else {
                SpinePages::V3(pages)
            },
        );
        let value = Sprt {
            sprites: vec![Some(a.clone())],
        };
        check(v, 16, 0, &value, |l| {
            sprt_golden(
                l,
                &[Some(&|b: B| {
                    let mut b = spine_head(l, &a, b).i32(version);
                    if version == 3 {
                        b = b.i32(1);
                    }
                    b.i32(3)
                        .i32(1)
                        .i32(2)
                        .bytes(&SPINE_JSON_ENCODED)
                        .bytes(&SPINE_ATLAS_ENCODED)
                        .i32(64)
                        .i32(32)
                        .i32(2)
                        .bytes(&[9, 8])
                        .i32(16)
                        .i32(16)
                        .i32(1)
                        .bytes(&[7])
                })],
            )
        });
    }
}

#[test]
fn sprt_spine_from_non_lts_2023_1_keeps_textures_in_the_sprite() {
    // UndertaleSprite.cs:431-432, :1114-1117: the sprite's texture list comes
    // first, and each page stores the length of its texture entry instead of
    // a blob.
    for v in [gm((2023, 1, 0, 0)), gm((2024, 14, 0, 0))] {
        let a = spine_sprite_value(
            2,
            Some(vec![Some(1), None]),
            SpinePages::V3(vec![
                SpinePage {
                    page_width: 64,
                    page_height: 32,
                    data: SpinePageData::EntryLength(4000),
                },
                SpinePage {
                    page_width: 8,
                    page_height: 8,
                    data: SpinePageData::EntryLength(-1),
                },
            ]),
        );
        let value = Sprt {
            sprites: vec![Some(a.clone())],
        };
        check(v, 16, 2, &value, |l| {
            sprt_golden(
                l,
                &[Some(&|b: B| {
                    spine_head(l, &a, b)
                        .u32(2)
                        .u32(l.t(1))
                        .u32(0)
                        .i32(3)
                        .i32(1)
                        .i32(3)
                        .i32(1)
                        .i32(2)
                        .bytes(&SPINE_JSON_ENCODED)
                        .bytes(&SPINE_ATLAS_ENCODED)
                        .i32(64)
                        .i32(32)
                        .i32(4000)
                        .i32(8)
                        .i32(8)
                        .i32(-1)
                })],
            )
        });
    }
    // LTS 2023.1 keeps the old form.
    let lts = gms2((2023, 1, 0, 0), Branch::Lts2022);
    let a = spine_sprite_value(2, None, SpinePages::V2(vec![blob_page(4, 4, &[1])]));
    let value = Sprt {
        sprites: vec![Some(a)],
    };
    let (file, _) = typed_file(lts, 16, 0, &value);
    assert_eq!(parse::<Sprt>(&file, lts).unwrap(), value);
}

#[test]
fn sprt_spine_serialize_refuses_what_the_version_does_not_store() {
    let w = |v: FormatVersion, a: SpriteEntry| {
        let mut w = FormWriter::new(v, 16);
        w.push(&strg()).unwrap();
        w.push(&tpag(2)).unwrap();
        w.push(&Sprt {
            sprites: vec![Some(a)],
        })
        .unwrap_err()
    };
    let old = gms2_old((2, 3, 2, 0));
    let new = gm((2023, 2, 0, 0));
    let entry_page = SpinePages::V2(vec![SpinePage {
        page_width: 1,
        page_height: 1,
        data: SpinePageData::EntryLength(1),
    }]);
    let blob_pages = SpinePages::V2(vec![blob_page(1, 1, &[1])]);
    let e = w(old, spine_sprite_value(2, None, entry_page.clone()));
    assert_parse_error(&e, "entry length exactly from non-LTS 2023.1");
    let e = w(new, spine_sprite_value(2, Some(vec![]), blob_pages.clone()));
    assert_parse_error(&e, "entry length exactly from non-LTS 2023.1");
    let e = w(new, spine_sprite_value(2, None, entry_page.clone()));
    assert_parse_error(
        &e,
        "texture list must be present exactly from non-LTS 2023.1",
    );
    let e = w(old, spine_sprite_value(2, Some(vec![]), blob_pages));
    assert_parse_error(
        &e,
        "texture list must be present exactly from non-LTS 2023.1",
    );
}

#[test]
fn sprt_spine_refusals_when_parsing() {
    let v = gms2_old((2, 3, 2, 0));
    let raw = |tail: &dyn Fn(B) -> B| {
        let a = spine_sprite_value(2, None, SpinePages::V2(vec![]));
        parse_raw_err::<Sprt>(v, 16, 0, |l| {
            sprt_golden(l, &[Some(&|b: B| tail(spine_head(l, &a, b)))])
        })
    };
    // Spine versions other than 1-3.
    let e = raw(&|b| b.i32(4));
    assert_parse_error(
        &e,
        "invalid Spine format version number, expected 3, 2 or 1, got 4",
    );
    // A cache version other than 1.
    let e = raw(&|b| b.i32(3).i32(2));
    assert_parse_error(
        &e,
        "invalid Spine cache format version number, expected 1, got 2",
    );
    // JSON that is not UTF-8: UndertaleModTool would convert it lossily.
    let e = raw(&|b| b.i32(2).i32(1).i32(0).i32(0).bytes(&[0x29]));
    assert_parse_error(&e, "Spine JSON is not valid UTF-8");
}

// --- SWF --------------------------------------------------------------------

use datawin::chunks::sprt::{
    BitmapFillType, FillStyle, GradientFillType, GradientRecord, Matrix33, MatrixColor, Rgba,
    ShapeData, StyleGroup, SwfBitmap, SwfBitmapStorage, SwfBitmapType, SwfItem, SwfSprite,
    SwfSubShape, SwfTimeline, TimelineFrame, TimelineObject, Vec2F, Vec2I, VectorShape,
    VectorSprite, VectorSubShape, Yyswf,
};

const IDENTITY: Matrix33 = Matrix33([1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0]);

fn rgba(r: u8, g: u8, b: u8, a: u8) -> Rgba {
    Rgba {
        red: r,
        green: g,
        blue: b,
        alpha: a,
    }
}

fn put_rgba(b: B, c: Rgba) -> B {
    b.u8(c.red).u8(c.green).u8(c.blue).u8(c.alpha)
}

fn put_matrix(mut b: B, m: &Matrix33) -> B {
    for x in m.0 {
        b = b.f32(x);
    }
    b
}

fn put_vec2f(b: B, p: &Vec2F) -> B {
    b.f32(p.x).f32(p.y)
}

fn put_vec2i(b: B, p: &Vec2I) -> B {
    b.i32(p.x).i32(p.y)
}

/// A fill style (UndertaleSprite.cs:1512-1541, :1448-1457, :1487-1492).
fn put_fill(b: B, f: &FillStyle) -> B {
    match f {
        FillStyle::Solid(c) => put_rgba(b.i32(1), *c),
        FillStyle::Gradient {
            kind,
            tpe_index,
            transformation_matrix,
            records,
        } => {
            let mut b = b.i32(2).i32(*kind as i32);
            if let Some(i) = tpe_index {
                b = b.i32(*i);
            }
            b = put_matrix(b, transformation_matrix).i32(records.len() as i32);
            for r in records {
                b = put_rgba(b.i32(r.ratio), r.color);
            }
            b
        }
        FillStyle::Bitmap {
            kind,
            char_id,
            transformation_matrix,
        } => put_matrix(
            b.i32(3).i32(*kind as i32).i32(*char_id),
            transformation_matrix,
        ),
    }
}

fn swf_shape() -> ShapeData<SwfSubShape> {
    ShapeData {
        min_x: 0.0,
        max_x: 1.0,
        min_y: 2.0,
        max_y: 3.0,
        style_groups: vec![StyleGroup {
            fill_styles: vec![FillStyle::Solid(rgba(1, 2, 3, 4))],
            line_styles: vec![rgba(5, 6, 7, 8)],
            subshapes: vec![SwfSubShape {
                fill_style_one: 1,
                fill_style_two: 2,
                line_style: 3,
                points: vec![Vec2F { x: 1.5, y: 2.5 }],
                lines: vec![Vec2I { x: 3, y: 4 }],
                triangles: vec![0, 1, 2],
                line_points: vec![],
                line_triangles: vec![],
                aa_lines: vec![],
                aa_vectors: vec![Vec2F { x: 0.5, y: 0.25 }],
                line_aa_lines: vec![],
                line_aa_vectors: vec![],
            }],
        }],
    }
}

fn swf_timeline(inline_bitmap: bool) -> SwfTimeline {
    SwfTimeline {
        used_items: vec![
            SwfItem::Shape {
                id: 4,
                shape: swf_shape(),
            },
            SwfItem::Bitmap {
                id: 5,
                bitmap: SwfBitmap {
                    bitmap_type: SwfBitmapType::Png,
                    width: 2,
                    height: 3,
                    storage: if inline_bitmap {
                        SwfBitmapStorage::Inline {
                            image: vec![9, 9, 9],
                            alpha: vec![],
                            color_palette: vec![7],
                        }
                    } else {
                        SwfBitmapStorage::TpeIndex(11)
                    },
                },
            },
        ],
        framerate: 30,
        min_x: -1.0,
        max_x: 1.0,
        min_y: -2.0,
        max_y: 2.0,
        mask_width: 4,
        mask_height: 5,
        frames: vec![TimelineFrame {
            min_x: 0.5,
            max_x: 1.5,
            min_y: 2.5,
            max_y: 3.5,
            objects: vec![TimelineObject {
                char_id: 1,
                char_index: 2,
                depth: 3,
                clipping_depth: 4,
                color_matrix: MatrixColor {
                    additive: [1, 2, 3, 4],
                    multiply: [5, 6, 7, 8],
                },
                min_x: 4.0,
                max_x: 5.0,
                min_y: 6.0,
                max_y: 7.0,
                transformation_matrix: IDENTITY,
            }],
        }],
        collision_masks: vec![vec![9, 9, 9], vec![]],
    }
}

/// UndertaleYYSWF and its timeline (UndertaleSprite.cs:2288-2302, :2221-2243 and
/// the pieces they write).
fn put_yyswf(b: B, y: &Yyswf, inline_bitmap: bool) -> B {
    let t = &y.timeline;
    let mut b = b
        .align(4)
        .u32(y.jpeg_table.len() as u32 | 0x8000_0000)
        .i32(y.version)
        .bytes(&y.jpeg_table)
        .align(4)
        .i32(t.used_items.len() as i32);
    for item in &t.used_items {
        match item {
            SwfItem::Shape { id, shape } => {
                b = b
                    .i32(1)
                    .i32(*id)
                    .f32(shape.min_x)
                    .f32(shape.max_x)
                    .f32(shape.min_y)
                    .f32(shape.max_y)
                    .i32(shape.style_groups.len() as i32);
                for g in &shape.style_groups {
                    b = b
                        .i32(g.fill_styles.len() as i32)
                        .i32(g.line_styles.len() as i32)
                        .i32(g.subshapes.len() as i32);
                    for f in &g.fill_styles {
                        b = put_fill(b, f);
                    }
                    for l in &g.line_styles {
                        b = put_rgba(b, *l);
                    }
                    for s in &g.subshapes {
                        // Three styles, nine counts (triangle counts are the
                        // number of triangles), then the elements in order.
                        b = b
                            .i32(s.fill_style_one)
                            .i32(s.fill_style_two)
                            .i32(s.line_style)
                            .i32(s.points.len() as i32)
                            .i32(s.lines.len() as i32)
                            .i32(s.triangles.len() as i32 / 3)
                            .i32(s.line_points.len() as i32)
                            .i32(s.line_triangles.len() as i32 / 3)
                            .i32(s.aa_lines.len() as i32)
                            .i32(s.aa_vectors.len() as i32)
                            .i32(s.line_aa_lines.len() as i32)
                            .i32(s.line_aa_vectors.len() as i32);
                        for p in &s.points {
                            b = put_vec2f(b, p);
                        }
                        for p in &s.lines {
                            b = put_vec2i(b, p);
                        }
                        for &i in &s.triangles {
                            b = b.i32(i);
                        }
                        for p in &s.line_points {
                            b = put_vec2f(b, p);
                        }
                        for &i in &s.line_triangles {
                            b = b.i32(i);
                        }
                        for p in &s.aa_lines {
                            b = put_vec2i(b, p);
                        }
                        for p in &s.aa_vectors {
                            b = put_vec2f(b, p);
                        }
                        for p in &s.line_aa_lines {
                            b = put_vec2i(b, p);
                        }
                        for p in &s.line_aa_vectors {
                            b = put_vec2f(b, p);
                        }
                    }
                }
            }
            SwfItem::Bitmap { id, bitmap } => {
                b = b
                    .i32(2)
                    .i32(*id)
                    .i32(bitmap.bitmap_type as i32)
                    .i32(bitmap.width)
                    .i32(bitmap.height);
                match &bitmap.storage {
                    SwfBitmapStorage::TpeIndex(i) => {
                        assert!(!inline_bitmap);
                        b = b.i32(*i);
                    }
                    SwfBitmapStorage::Inline {
                        image,
                        alpha,
                        color_palette,
                    } => {
                        assert!(inline_bitmap);
                        b = b
                            .i32(image.len() as i32)
                            .i32(alpha.len() as i32)
                            .i32(color_palette.len() as i32)
                            .bytes(image)
                            .bytes(alpha)
                            .bytes(color_palette)
                            .align(4);
                    }
                }
            }
        }
    }
    b = b
        .i32(t.framerate)
        .i32(t.frames.len() as i32)
        .f32(t.min_x)
        .f32(t.max_x)
        .f32(t.min_y)
        .f32(t.max_y)
        .i32(t.collision_masks.len() as i32)
        .i32(t.mask_width)
        .i32(t.mask_height);
    for f in &t.frames {
        b = b
            .i32(f.objects.len() as i32)
            .f32(f.min_x)
            .f32(f.max_x)
            .f32(f.min_y)
            .f32(f.max_y);
        for o in &f.objects {
            b = b
                .i32(o.char_id)
                .i32(o.char_index)
                .i32(o.depth)
                .i32(o.clipping_depth);
            for x in o.color_matrix.additive {
                b = b.i32(x);
            }
            for x in o.color_matrix.multiply {
                b = b.i32(x);
            }
            b = put_matrix(
                b.f32(o.min_x).f32(o.max_x).f32(o.min_y).f32(o.max_y),
                &o.transformation_matrix,
            );
        }
    }
    for m in &t.collision_masks {
        b = b.i32(m.len() as i32).bytes(m).align(4);
    }
    b
}

fn swf_sprite_value(swf_version: i32, inline_bitmap: bool) -> SpriteEntry {
    sprite(
        0,
        (16, 16),
        (0, 15, 15, 0),
        special(
            2,
            Some((15.0, AnimSpeedType::FRAMES_PER_SECOND)),
            SpriteKind::Swf(SwfSprite {
                swf_version,
                textures: (swf_version == 8).then(|| vec![Some(0)]),
                yyswf: Yyswf {
                    jpeg_table: vec![1, 2, 3],
                    version: swf_version,
                    timeline: swf_timeline(inline_bitmap),
                },
            }),
            None,
        ),
    )
}

#[test]
fn sprt_swf_sprite_layouts() {
    // SWF version 8 stores the texture list; 7 does not (UndertaleSprite.cs:421-423).
    // Before 2022.1 bitmaps are inline; from it they are a TPE index (:2108-2126).
    for (v, swf_version, inline) in [
        (gms2_old((2, 3, 2, 0)), 8, true),
        (gms2_old((2, 3, 2, 0)), 7, true),
        (gm((2022, 1, 0, 0)), 8, false),
        (gm((2023, 2, 0, 0)), 7, false),
    ] {
        let a = swf_sprite_value(swf_version, inline);
        let value = Sprt {
            sprites: vec![Some(a.clone())],
        };
        let SpriteBody::Special(sp) = a.body.clone() else {
            unreachable!()
        };
        let SpriteKind::Swf(swf) = sp.kind.clone() else {
            unreachable!()
        };
        check(v, 16, 1, &value, |l| {
            sprt_golden(
                l,
                &[Some(&|b: B| {
                    let mut b = special_head(sprite_head(b, l, &a), &sp, 1, 0).i32(swf_version);
                    if swf_version == 8 {
                        b = b.u32(1).u32(l.t(0));
                    }
                    put_yyswf(b, &swf.yyswf, inline)
                })],
            )
        });
    }
}

#[test]
fn sprt_swf_refusals() {
    let v = gms2_old((2, 3, 2, 0));
    let head = |l: &Layout, a: &SpriteEntry, swf_version: i32, b: B| {
        let sp = SpecialSprite {
            version: 2,
            playback: Some(Playback {
                speed: 15.0,
                speed_type: AnimSpeedType::FRAMES_PER_SECOND,
            }),
            kind: SpriteKind::Normal(frames(&[], &[])),
            sequence: None,
            nine_slice: None,
        };
        special_head(sprite_head(b, l, a), &sp, 1, 0).i32(swf_version)
    };
    let a = swf_sprite_value(7, true);
    // SWF versions other than 7 and 8.
    let e = parse_raw_err::<Sprt>(v, 16, 0, |l| {
        sprt_golden(l, &[Some(&|b: B| head(l, &a, 6, b))])
    });
    assert_parse_error(&e, "invalid SWF sprite format, expected 7 or 8, got 6");
    // A YYSWF version other than 7 and 8.
    let e = parse_raw_err::<Sprt>(v, 16, 0, |l| {
        sprt_golden(
            l,
            &[Some(&|b: B| head(l, &a, 7, b).u32(0x8000_0000).i32(5))],
        )
    });
    assert_parse_error(&e, "invalid YYSWF version data, expected 7 or 8, got 5");
    // A JPEG table length without bit 31.
    let e = parse_raw_err::<Sprt>(v, 16, 0, |l| {
        sprt_golden(l, &[Some(&|b: B| head(l, &a, 7, b).u32(0).i32(7))])
    });
    assert_parse_error(&e, "lacks bit 31");
    // A used item that is not a shape or a bitmap.
    let e = parse_raw_err::<Sprt>(v, 16, 0, |l| {
        sprt_golden(
            l,
            &[Some(&|b: B| {
                head(l, &a, 7, b)
                    .u32(0x8000_0000)
                    .i32(7)
                    .i32(1)
                    .i32(3)
                    .i32(0)
            })],
        )
    });
    assert_unsupported(&e, "YYSWF item type 3");
    // A negative collision mask length.
    let e = parse_raw_err::<Sprt>(v, 16, 0, |l| {
        sprt_golden(
            l,
            &[Some(&|b: B| {
                head(l, &a, 7, b)
                    .u32(0x8000_0000)
                    .i32(7)
                    .i32(0) // used items
                    .i32(30)
                    .i32(0) // frames
                    .f32(0.0)
                    .f32(0.0)
                    .f32(0.0)
                    .f32(0.0)
                    .i32(1) // masks
                    .i32(1)
                    .i32(1)
                    .i32(-1)
            })],
        )
    });
    assert_unsupported(&e, "negative YYSWF collision mask length");
    // Serialization: textures exactly for version 8.
    let mut bad = swf_sprite_value(8, true);
    if let SpriteBody::Special(sp) = &mut bad.body {
        if let SpriteKind::Swf(s) = &mut sp.kind {
            s.textures = None;
        }
    }
    let mut w = FormWriter::new(v, 16);
    w.push(&strg()).unwrap();
    w.push(&tpag(1)).unwrap();
    let e = w
        .push(&Sprt {
            sprites: vec![Some(bad)],
        })
        .unwrap_err();
    assert_parse_error(&e, "stores its textures exactly for SWF version 8");
}

// --- Vector -----------------------------------------------------------------

fn vector_shape(version: i32) -> VectorShape {
    VectorShape {
        version,
        shape: ShapeData {
            min_x: 0.0,
            max_x: 10.0,
            min_y: 0.0,
            max_y: 20.0,
            style_groups: vec![StyleGroup {
                fill_styles: vec![
                    FillStyle::Solid(rgba(10, 20, 30, 40)),
                    FillStyle::Gradient {
                        kind: GradientFillType::Radial,
                        tpe_index: Some(-1),
                        transformation_matrix: IDENTITY,
                        records: vec![
                            GradientRecord {
                                ratio: 0,
                                color: rgba(1, 1, 1, 255),
                            },
                            GradientRecord {
                                ratio: 255,
                                color: rgba(2, 2, 2, 128),
                            },
                        ],
                    },
                    FillStyle::Bitmap {
                        kind: BitmapFillType::ClampPoint,
                        char_id: 6,
                        transformation_matrix: Matrix33([2.0; 9]),
                    },
                ],
                line_styles: vec![rgba(5, 6, 7, 8)],
                subshapes: vec![VectorSubShape {
                    fill_style_one: 1,
                    fill_style_two: 2,
                    line_style: 3,
                    points: vec![Vec2F { x: 1.0, y: 2.0 }, Vec2F { x: 3.0, y: 4.0 }],
                    point_colors: vec![0xFF00FF00, 0x12345678],
                    triangles: vec![0, 1, 1],
                    aa_lines: vec![Vec2I { x: 7, y: 8 }],
                    aa_vectors: vec![Vec2F { x: 0.5, y: 0.25 }],
                }],
            }],
        },
    }
}

fn put_vector_shape(b: B, s: &VectorShape, tpe: bool) -> B {
    // Align(4), version, bounds, groups (UndertaleSprite.cs:1963-1981, :1937-1944).
    let mut b = b
        .align(4)
        .i32(s.version)
        .f32(s.shape.min_x)
        .f32(s.shape.max_x)
        .f32(s.shape.min_y)
        .f32(s.shape.max_y)
        .i32(s.shape.style_groups.len() as i32);
    for g in &s.shape.style_groups {
        b = b
            .i32(g.fill_styles.len() as i32)
            .i32(g.line_styles.len() as i32)
            .i32(g.subshapes.len() as i32);
        for f in &g.fill_styles {
            if let FillStyle::Gradient { tpe_index, .. } = f {
                assert_eq!(tpe_index.is_some(), tpe);
            }
            b = put_fill(b, f);
        }
        for l in &g.line_styles {
            b = put_rgba(b, *l);
        }
        for s in &g.subshapes {
            // 13 words: styles, counts with zeros where UndertaleModTool drops
            // them (UndertaleSprite.cs:1836-1848).
            b = b
                .i32(s.fill_style_one)
                .i32(s.fill_style_two)
                .i32(s.line_style)
                .i32(s.points.len() as i32)
                .i32(s.point_colors.len() as i32)
                .i32(0)
                .i32(s.triangles.len() as i32 / 3)
                .i32(0)
                .i32(0)
                .i32(s.aa_lines.len() as i32)
                .i32(s.aa_vectors.len() as i32)
                .i32(0)
                .i32(0);
            for p in &s.points {
                b = put_vec2f(b, p);
            }
            for &c in &s.point_colors {
                b = b.u32(c);
            }
            for &t in &s.triangles {
                b = b.i32(t);
            }
            for p in &s.aa_lines {
                b = put_vec2i(b, p);
            }
            for p in &s.aa_vectors {
                b = put_vec2f(b, p);
            }
        }
    }
    b
}

fn vector_sprite_value(version: i32) -> SpriteEntry {
    sprite(
        0,
        (16, 16),
        (0, 15, 15, 0),
        special(
            2,
            Some((15.0, AnimSpeedType::FRAMES_PER_SECOND)),
            SpriteKind::Vector(VectorSprite {
                textures: vec![Some(1)],
                frame_to_shape_map: (version >= 4).then(|| vec![0, 1, 0]),
                shapes: if version >= 4 {
                    vec![vector_shape(4), vector_shape(3)]
                } else {
                    vec![vector_shape(3)]
                },
                collision_mask_width: 16,
                collision_mask_height: 12,
                collision_mask_rle: vec![vec![1, 2, 3, 4, 5]],
                version,
            }),
            None,
        ),
    )
}

#[test]
fn sprt_vector_sprite_layouts() {
    // Version 4 stores a frame-to-shape map, the shape list and the mask count
    // as an integer; version 3 has one shape and a boolean word
    // (UndertaleSprite.cs:478-519, :716-759).
    for (v, version) in [(gm((2023, 2, 0, 0)), 3), (gm((2024, 14, 0, 0)), 4)] {
        let a = vector_sprite_value(version);
        let value = Sprt {
            sprites: vec![Some(a.clone())],
        };
        let SpriteBody::Special(sp) = a.body.clone() else {
            unreachable!()
        };
        let SpriteKind::Vector(vec) = sp.kind.clone() else {
            unreachable!()
        };
        check(v, 16, 2, &value, |l| {
            sprt_golden(
                l,
                &[Some(&|b: B| {
                    let mut b = special_head(sprite_head(b, l, &a), &sp, 3, 0)
                        .i32(version)
                        .u32(1)
                        .u32(l.t(1));
                    if version >= 4 {
                        let map = vec.frame_to_shape_map.as_ref().unwrap();
                        b = b.i32(map.len() as i32);
                        for &m in map {
                            b = b.i32(m);
                        }
                        b = b.i32(vec.shapes.len() as i32);
                        for s in &vec.shapes {
                            b = put_vector_shape(b, s, true);
                        }
                        b = b.i32(1);
                    } else {
                        b = put_vector_shape(b, &vec.shapes[0], true).u32(1);
                    }
                    b.i32(16).i32(12).i32(5).bytes(&[1, 2, 3, 4, 5]).align(4)
                })],
            )
        });
    }
}

#[test]
fn sprt_vector_without_collision_mask_and_without_tpe_before_2022_1() {
    // Before 2022.1 a gradient fill has no TPE index (UndertaleSprite.cs:1451).
    let mut a = vector_sprite_value(3);
    if let SpriteBody::Special(sp) = &mut a.body {
        if let SpriteKind::Vector(v) = &mut sp.kind {
            v.collision_mask_rle.clear();
            for s in &mut v.shapes {
                for g in &mut s.shape.style_groups {
                    for f in &mut g.fill_styles {
                        if let FillStyle::Gradient { tpe_index, .. } = f {
                            *tpe_index = None;
                        }
                    }
                }
            }
        }
    }
    let value = Sprt {
        sprites: vec![Some(a.clone())],
    };
    let SpriteBody::Special(sp) = a.body.clone() else {
        unreachable!()
    };
    let SpriteKind::Vector(vec) = sp.kind.clone() else {
        unreachable!()
    };
    check(gms2_old((2, 3, 2, 0)), 16, 2, &value, |l| {
        sprt_golden(
            l,
            &[Some(&|b: B| {
                let b = special_head(sprite_head(b, l, &a), &sp, 3, 0)
                    .i32(3)
                    .u32(1)
                    .u32(l.t(1));
                put_vector_shape(b, &vec.shapes[0], false)
                    .u32(0)
                    .i32(16)
                    .i32(12)
            })],
        )
    });
}

#[test]
fn sprt_vector_refusals() {
    let v = gm((2023, 2, 0, 0));
    let a = vector_sprite_value(3);
    let head = |l: &Layout, b: B| {
        let SpriteBody::Special(sp) = a.body.clone() else {
            unreachable!()
        };
        special_head(sprite_head(b, l, &a), &sp, 3, 0)
    };
    // A vector version other than 3 and 4.
    let e = parse_raw_err::<Sprt>(v, 16, 0, |l| {
        sprt_golden(l, &[Some(&|b: B| head(l, b).i32(5))])
    });
    assert_parse_error(
        &e,
        "invalid vector format version number, expected 3 or 4, got 5",
    );
    // A shape version other than 3 and 4.
    let e = parse_raw_err::<Sprt>(v, 16, 0, |l| {
        sprt_golden(l, &[Some(&|b: B| head(l, b).i32(3).u32(0).i32(9))])
    });
    assert_parse_error(
        &e,
        "invalid shape format version number, expected 3 or 4, got 9",
    );
    // Counts that UndertaleModTool drops are non-zero.
    let e = parse_raw_err::<Sprt>(v, 16, 0, |l| {
        sprt_golden(
            l,
            &[Some(&|b: B| {
                head(l, b)
                    .i32(3)
                    .u32(0)
                    .i32(3) // shape version
                    .f32(0.0)
                    .f32(0.0)
                    .f32(0.0)
                    .f32(0.0)
                    .i32(1) // groups
                    .i32(0)
                    .i32(0)
                    .i32(1) // one sub-shape
                    .i32(0)
                    .i32(0)
                    .i32(0)
                    .i32(0)
                    .i32(0)
                    .i32(4) // a dropped count
                    .i32(0)
                    .i32(0)
                    .i32(0)
                    .i32(0)
                    .i32(0)
                    .i32(0)
                    .i32(0)
            })],
        )
    });
    assert_unsupported(&e, "reads and drops");
    // An unknown fill type.
    let e = parse_raw_err::<Sprt>(v, 16, 0, |l| {
        sprt_golden(
            l,
            &[Some(&|b: B| {
                head(l, b)
                    .i32(3)
                    .u32(0)
                    .i32(3)
                    .f32(0.0)
                    .f32(0.0)
                    .f32(0.0)
                    .f32(0.0)
                    .i32(1)
                    .i32(1)
                    .i32(0)
                    .i32(0)
                    .i32(0) // fill type 0 (invalid)
            })],
        )
    });
    assert_unsupported(&e, "vector fill style type 0");
    // Serialization: version 3 has exactly one shape and no map; a triangle list
    // is a multiple of 3.
    let w = |a: SpriteEntry| {
        let mut w = FormWriter::new(gm((2023, 2, 0, 0)), 16);
        w.push(&strg()).unwrap();
        w.push(&tpag(2)).unwrap();
        w.push(&Sprt {
            sprites: vec![Some(a)],
        })
        .unwrap_err()
    };
    let mut bad = vector_sprite_value(3);
    if let SpriteBody::Special(sp) = &mut bad.body {
        if let SpriteKind::Vector(v) = &mut sp.kind {
            v.shapes.push(vector_shape(3));
        }
    }
    assert_parse_error(&w(bad), "exactly one shape");
    let mut bad = vector_sprite_value(3);
    if let SpriteBody::Special(sp) = &mut bad.body {
        if let SpriteKind::Vector(v) = &mut sp.kind {
            v.shapes[0].shape.style_groups[0].subshapes[0].triangles = vec![0, 1];
        }
    }
    assert_parse_error(&w(bad), "multiple of 3");
}

// --- refusals and malformed input -------------------------------------------

#[test]
fn sprt_refusals_when_parsing() {
    let v = gm((2023, 2, 0, 0));
    let a = sprite(0, (8, 8), (0, 7, 7, 0), SpriteBody::Plain(frames(&[], &[])));
    // An unknown sprite type.
    let e = parse_raw_err::<Sprt>(v, 16, 0, |l| {
        sprt_golden(
            l,
            &[Some(&|b: B| {
                sprite_head(b, l, &a).i32(-1).u32(1).u32(4).f32(15.0).u32(0)
            })],
        )
    });
    assert_unsupported(&e, "unknown sprite type 4");
    // An unknown separation mask type.
    let e = parse_raw_err::<Sprt>(v, 16, 0, |l| {
        sprt_golden(
            l,
            &[Some(&|b: B| {
                // The 14 header words with separation mask type 3.
                b.u32(l.s(0))
                    .u32(8)
                    .u32(8)
                    .i32(0)
                    .i32(7)
                    .i32(7)
                    .i32(0)
                    .u32(0)
                    .u32(1)
                    .u32(0)
                    .u32(1)
                    .u32(3)
                    .i32(0)
                    .i32(0)
            })],
        )
    });
    assert_parse_error(&e, "unknown separation mask type 3");
    // Non-zero mask padding: one 6-byte mask is padded with 2 bytes.
    let small = sprite(
        0,
        (10, 3),
        (0, 9, 2, 0),
        SpriteBody::Plain(frames(&[], &[mask(6, 1)])),
    );
    let e = parse_raw_err::<Sprt>(gms1(15), 1, 0, |l| {
        sprt_golden(
            l,
            &[Some(&|b: B| {
                sprite_head(b, l, &small)
                    .u32(0)
                    .u32(1)
                    .bytes(&mask(6, 1))
                    .u8(1)
                    .u8(0)
            })],
        )
    });
    assert_parse_error(&e, "mask padding is not zero");
    // A sprite pointer that is not where the sprite is.
    let e = parse_raw_err::<Sprt>(v, 16, 0, |l| {
        l.b()
            .u32(1)
            .u32(l.start as u32 + 12)
            .u32(0)
            .zeros(64)
            .done()
    });
    assert_parse_error(&e, "SPRT object 0");
    // A boolean word that is neither 0 nor 1.
    let e = parse_raw_err::<Sprt>(v, 16, 0, |l| {
        l.b()
            .u32(1)
            .u32(l.start as u32 + 8)
            .u32(l.s(0))
            .u32(1)
            .u32(1)
            .i32(0)
            .i32(0)
            .i32(0)
            .i32(0)
            .u32(5)
            .done()
    });
    assert_parse_error(&e, "invalid boolean value 5");
    // Trailing bytes.
    let e = parse_raw_err::<Sprt>(v, 16, 0, |l| {
        let mut bytes = sprt_golden(l, &[Some(&plain(&a, l))]);
        bytes.push(3);
        bytes
    });
    assert_parse_error(&e, "unmodelled non-zero byte");
}

#[test]
fn sprt_serialize_refuses_what_the_version_does_not_store() {
    let w = |v: FormatVersion, s: SpriteEntry| {
        let mut w = FormWriter::new(v, 16);
        w.push(&strg()).unwrap();
        w.push(&tpag(1)).unwrap();
        w.push(&Sprt {
            sprites: vec![Some(s)],
        })
        .unwrap_err()
    };
    let normal = |sv, playback: bool, nine: Option<NineSlice>| {
        sprite(
            0,
            (8, 8),
            (0, 7, 7, 0),
            special(
                sv,
                playback.then_some((15.0, AnimSpeedType::FRAMES_PER_SECOND)),
                SpriteKind::Normal(frames(&[], &[])),
                nine,
            ),
        )
    };
    // Playback speed in a GMS1 file; none in a GMS2 file.
    assert_parse_error(
        &w(gms1(15), normal(1, true, None)),
        "playback speed is stored exactly in GMS2",
    );
    assert_parse_error(
        &w(gm((2023, 2, 0, 0)), normal(1, false, None)),
        "playback speed is stored exactly in GMS2",
    );
    // A nine-slice needs SVersion 3 and a GMS2 file.
    assert_parse_error(
        &w(gm((2023, 2, 0, 0)), normal(2, true, Some(nine()))),
        "nine-slice needs",
    );
}

// --- probes -----------------------------------------------------------------

/// Sprite A of the 2024.6 probe: SVersion 3, normal, 16x16 with margins that
/// give an 8x7 bounding box, `masks` masks of `len` bytes, optionally a
/// nine-slice.
fn probe_a(len: usize, masks: usize, nine_slice: bool, sprite_version: u32) -> SpriteEntry {
    sprite(
        0,
        (16, 16),
        (2, 9, 7, 1),
        special(
            sprite_version,
            Some((15.0, AnimSpeedType::FRAMES_PER_SECOND)),
            SpriteKind::Normal(frames(
                &[Some(0)],
                &(0..masks).map(|i| mask(len, i as u8)).collect::<Vec<_>>(),
            )),
            nine_slice.then(nine),
        ),
    )
}

fn plain_b() -> SpriteEntry {
    sprite(
        1,
        (4, 4),
        (0, 3, 3, 0),
        SpriteBody::Plain(frames(&[Some(0)], &[mask(4, 9)])),
    )
}

fn pad_last_chunk(file: &[u8], extra: usize) -> Vec<u8> {
    let index = ChunkIndex::parse(file).unwrap();
    let mut chunks = extract_chunks(&index, file).unwrap();
    let last = chunks.last_mut().unwrap();
    last.data.resize(last.data.len() + extra, 0);
    assemble_form(&chunks).unwrap()
}

/// A file with `sprites` at `layout_version`, the chunk padded like one that is
/// followed by another (to a multiple of 16).
fn sprt_probe_file(layout_version: FormatVersion, sprites: Vec<Option<SpriteEntry>>) -> Vec<u8> {
    let (file, _) = typed_file(layout_version, 16, 1, &Sprt { sprites });
    let index = ChunkIndex::parse(&file).unwrap();
    let end = {
        let e = index.chunks().last().unwrap();
        e.data_offset() + e.size
    };
    pad_last_chunk(&file, end.next_multiple_of(16) - end)
}

#[test]
fn sprt_probe_detects_2024_6_from_the_mask_extent() {
    // CheckForGM2024_6 (UndertaleChunks.cs:600-742): the first sprite whose
    // bounding box differs from its size must end, mask data included, at the
    // next sprite, the nine-slice or the (padded) chunk end; whichever mask
    // size fits decides.
    let start = gm((2023, 2, 0, 0));
    let full = gm((2023, 2, 0, 0));
    let bbox = gm((2024, 6, 0, 0));
    let found = RuntimeVersion::new(2024, 6, 0, 0);
    // 1: followed by another sprite. 2: the last sprite (lenient chunk end).
    // 3: with a nine-slice, which bounds the masks. Several masks: 3.
    for (what, masks, nine_slice, second) in [
        ("next sprite", 1, false, true),
        ("chunk end", 1, false, false),
        ("nine-slice", 1, true, true),
        ("several masks", 3, false, true),
    ] {
        let sprites = |len| {
            let mut v = vec![Some(probe_a(len, masks, nine_slice, 3))];
            if second {
                v.push(Some(plain_b()));
            }
            v
        };
        let f = sprt_probe_file(full, sprites(32));
        assert_eq!(
            detect::<Sprt>(&f, start).unwrap(),
            start,
            "{what}: full masks"
        );
        let f = sprt_probe_file(bbox, sprites(7));
        assert_eq!(
            detect::<Sprt>(&f, start).unwrap().runtime,
            found,
            "{what}: bbox masks"
        );
    }
}

#[test]
fn sprt_probe_2024_6_ignores_what_cannot_decide() {
    let start = gm((2023, 2, 0, 0));
    let bbox = gm((2024, 6, 0, 0));
    // No masks: nothing to measure.
    let f = sprt_probe_file(bbox, vec![Some(probe_a(7, 0, false, 3))]);
    assert_eq!(detect::<Sprt>(&f, start).unwrap(), start);
    // A bounding box equal to the sprite size says nothing.
    let same = sprite(
        0,
        (16, 16),
        (0, 15, 15, 0),
        special(
            3,
            Some((15.0, AnimSpeedType::FRAMES_PER_SECOND)),
            SpriteKind::Normal(frames(&[Some(0)], &[mask(32, 0)])),
            None,
        ),
    );
    let f = sprt_probe_file(bbox, vec![Some(same)]);
    assert_eq!(detect::<Sprt>(&f, start).unwrap(), start);
    // Sprites that are not "normal" say nothing either.
    let spine = {
        let mut s = spine_sprite_value(3, Some(vec![]), SpinePages::V2(vec![]));
        s.bbox_left = 2;
        s
    };
    let f = sprt_probe_file(bbox, vec![Some(spine)]);
    assert_eq!(detect::<Sprt>(&f, start).unwrap(), start);
    // The first sprite that can decide decides.
    let same = sprite(
        2,
        (16, 16),
        (0, 15, 15, 0),
        special(
            3,
            Some((15.0, AnimSpeedType::FRAMES_PER_SECOND)),
            SpriteKind::Normal(frames(&[Some(0)], &[mask(32, 0)])),
            None,
        ),
    );
    let f = sprt_probe_file(bbox, vec![Some(same), Some(probe_a(7, 1, false, 3))]);
    assert_eq!(
        detect::<Sprt>(&f, start).unwrap().runtime,
        RuntimeVersion::new(2024, 6, 0, 0)
    );
    // Removed sprites are skipped by the 2024.6 probe (they raise the version
    // to 2024.11 through the null-pointer rule, which comes after it).
    let f = sprt_probe_file(bbox, vec![None, Some(probe_a(7, 1, false, 3))]);
    assert_eq!(
        detect::<Sprt>(&f, start).unwrap().runtime,
        RuntimeVersion::new(2024, 11, 0, 0)
    );
    // The probe does not run on LTS, nor from 2024.6.
    let lts = gms2((2023, 2, 0, 0), Branch::Lts2022);
    let f = sprt_probe_file(bbox, vec![Some(probe_a(7, 1, false, 3))]);
    assert_eq!(detect::<Sprt>(&f, lts).unwrap(), lts);
    assert_eq!(detect::<Sprt>(&f, bbox).unwrap(), bbox);
    let early = gm((2022, 8, 0, 0));
    assert_eq!(detect::<Sprt>(&f, early).unwrap(), early);
}

#[test]
fn sprt_probe_2024_6_fails_loudly_on_unexpected_data() {
    let start = gm((2023, 2, 0, 0));
    let run = |sv: u32, marker_special: bool, len: usize| {
        let a = probe_a(len, 1, false, sv);
        let second = plain_b();
        let (f, _) = raw_file(start, 16, 1, *b"SPRT", |l| {
            let SpriteBody::Special(sp) = a.body.clone() else {
                unreachable!()
            };
            let SpriteKind::Normal(fr) = sp.kind.clone() else {
                unreachable!()
            };
            let first = |b: B| {
                let head = sprite_head(b, l, &a);
                if marker_special {
                    frames_bytes(special_head(head, &sp, 0, 0), l, &fr)
                } else {
                    frames_bytes(head, l, &fr)
                }
            };
            let second = plain(&second, l);
            sprt_golden(l, &[Some(&first), Some(&second)])
        });
        detect::<Sprt>(&f, start).unwrap_err()
    };
    // The bounding box differs but the sprite is not special.
    assert_parse_error(&run(3, false, 7), "expected special sprite type");
    // A normal special sprite that is not SVersion 3.
    assert_parse_error(&run(2, true, 7), "expected sprite version 3");
    // Neither mask size ends where the sprite does.
    assert_parse_error(&run(3, true, 20), "failed to detect mask type");
}

#[test]
fn sprt_probe_detects_2_3_2_from_sprite_version_3() {
    // UndertaleSprite.cs:815-816 (counting pass): a GMS2 sprite of SVersion 3.
    let layout = gms2_old((2, 3, 2, 0));
    let sv = |n| {
        let (f, _) = typed_file(
            layout,
            16,
            1,
            &Sprt {
                sprites: vec![Some(sprite(
                    0,
                    (8, 8),
                    (0, 7, 7, 0),
                    special(
                        n,
                        Some((15.0, AnimSpeedType::FRAMES_PER_SECOND)),
                        SpriteKind::Normal(frames(&[Some(0)], &[mask(8, 1)])),
                        None,
                    ),
                ))],
            },
        );
        f
    };
    let from = gms2_old((2, 3, 0, 0));
    assert_eq!(
        detect::<Sprt>(&sv(3), from).unwrap().runtime,
        RuntimeVersion::new(2, 3, 2, 0)
    );
    assert_eq!(detect::<Sprt>(&sv(2), from).unwrap(), from);
    assert_eq!(detect::<Sprt>(&sv(1), from).unwrap(), from);
    // Not lowered when already newer, not run on GMS1.
    let newer = gms2_old((2, 3, 6, 0));
    assert_eq!(detect::<Sprt>(&sv(3), newer).unwrap(), newer);
    assert_eq!(detect::<Sprt>(&sv(3), gms1(15)).unwrap(), gms1(15));
}

#[test]
fn sprt_probe_detects_2024_14_from_vector_version_4() {
    // UndertaleSprite.cs:720-721 (real pass).
    let layout4 = gm((2024, 14, 0, 0));
    let (f4, _) = typed_file(
        layout4,
        16,
        2,
        &Sprt {
            sprites: vec![Some(vector_sprite_value(4))],
        },
    );
    let from = gm((2024, 6, 0, 0));
    assert_eq!(
        detect::<Sprt>(&f4, from).unwrap().runtime,
        RuntimeVersion::new(2024, 14, 0, 0)
    );
    let layout3 = gm((2023, 2, 0, 0));
    let (f3, _) = typed_file(
        layout3,
        16,
        2,
        &Sprt {
            sprites: vec![Some(vector_sprite_value(3))],
        },
    );
    assert_eq!(detect::<Sprt>(&f3, from).unwrap(), from);
    let at = gm((2024, 14, 0, 0));
    assert_eq!(detect::<Sprt>(&f4, at).unwrap(), at);
}

#[test]
fn sprt_null_sprite_means_2024_11() {
    let v = gm((2023, 2, 0, 0));
    let (f, _) = typed_file(
        v,
        16,
        1,
        &Sprt {
            sprites: vec![None, Some(plain_b())],
        },
    );
    assert_eq!(
        detect::<Sprt>(&f, v).unwrap().runtime,
        RuntimeVersion::new(2024, 11, 0, 0)
    );
    // A null slot is kept as a slot when parsing.
    let v2 = gm((2024, 11, 0, 0));
    let value = Sprt {
        sprites: vec![None, Some(plain_b()), None],
    };
    let (f, _) = typed_file(v2, 16, 1, &value);
    assert_eq!(parse::<Sprt>(&f, v2).unwrap(), value);
}

// --- embedded sequences (UndertaleSequence.cs, UndertaleAnimationCurve.cs) ----

use datawin::chunks::acrv::{
    AnimationCurve, BezierHandles, CurveChannel, CurveGraphType, CurvePoint, CurveType,
};
use datawin::chunks::seqn::{
    AnimSpeedType, AudioData, BroadcastMessage, CurveKeyframes, CurveRef, FunctionIdEntry, IntData,
    Keyframe, KeyframeChannel, Keyframes, Moment, OwnedCurve, PlaybackType, RealData, ResourceData,
    Sequence, SequenceSize, SimpleIntData, SoundMode, StringData, TextData, TextOrigin,
    TextWrapMode, TextWrapOrigin, Track, TrackBuiltinName, TrackKind, TrackTraits,
};

/// Which version-dependent parts a sequence layout has.
#[derive(Clone, Copy)]
struct SeqFl {
    /// Width and height (2024.13+).
    size: bool,
    /// Bezier handles of curve points (2.3.1+); a zero word before.
    bezier: bool,
    /// Text keyframes' wrap mode and origin (2024.14+).
    text24: bool,
    /// Whether the sample has a text track (needs 2022.2+).
    text_track: bool,
}

const SEQ_2_3_0: SeqFl = SeqFl {
    size: false,
    bezier: false,
    text24: false,
    text_track: false,
};
const SEQ_2023: SeqFl = SeqFl {
    size: false,
    bezier: true,
    text24: false,
    text_track: true,
};
const SEQ_2023_NO_TEXT: SeqFl = SeqFl {
    size: false,
    bezier: true,
    text24: false,
    text_track: false,
};
const SEQ_2024_14: SeqFl = SeqFl {
    size: true,
    bezier: true,
    text24: true,
    text_track: true,
};

fn kf<T>(key: f32, length: f32, flags: (bool, bool), channels: Vec<(i32, T)>) -> Keyframe<T> {
    Keyframe {
        key,
        length,
        stretch: flags.0,
        disabled: flags.1,
        channels: channels
            .into_iter()
            .map(|(channel, value)| KeyframeChannel { channel, value })
            .collect(),
    }
}

fn kfs<T>(keyframes: Vec<Keyframe<T>>) -> Keyframes<T> {
    Keyframes { keyframes }
}

fn plain_track(model: u32, name: u32, kind: TrackKind) -> Track {
    Track {
        model_name: StringRef(model),
        name: Some(StringRef(name)),
        builtin_name: TrackBuiltinName(0),
        traits: TrackTraits(0),
        is_creation_track: false,
        tags: vec![],
        owned_curves: vec![],
        tracks: vec![],
        kind,
    }
}

fn curve(fl: SeqFl, points: usize) -> AnimationCurve {
    AnimationCurve {
        name: None,
        graph_type: CurveGraphType(1),
        channels: vec![CurveChannel {
            name: Some(StringRef(7)),
            curve: CurveType(2),
            iterations: 8,
            points: (0..points)
                .map(|i| CurvePoint {
                    x: i as f32,
                    value: 1.0 + i as f32,
                    bezier: fl.bezier.then_some(BezierHandles {
                        x0: 0.1,
                        y0: 0.2,
                        x1: 0.3,
                        y1: 0.4 + i as f32,
                    }),
                })
                .collect(),
        }],
    }
}

/// A sequence with one track of every keyframe kind.
fn sample_sequence(fl: SeqFl) -> Sequence {
    let mut group = plain_track(8, 3, TrackKind::NoKeyframes);
    let mut graphic = plain_track(
        10,
        4,
        TrackKind::Graphic(kfs(vec![kf(
            0.0,
            4.0,
            (true, false),
            vec![(0, ResourceData { resource: 3 })],
        )])),
    );
    graphic.traits = TrackTraits(1);
    graphic.is_creation_track = true;
    graphic.tags = vec![5, 6];
    let frames_track = plain_track(
        11,
        5,
        TrackKind::SpriteFrames(kfs(vec![kf(
            1.0,
            1.0,
            (false, false),
            vec![(0, SimpleIntData { value: 2 })],
        )])),
    );
    group.tracks = vec![graphic, frames_track];

    let mut real = plain_track(
        9,
        5,
        TrackKind::Real(CurveKeyframes {
            interpolation: 1,
            keyframes: vec![kf(
                0.0,
                1.0,
                (false, false),
                vec![
                    (
                        0,
                        RealData {
                            value: 2.5,
                            curve: CurveRef::Asset(4),
                        },
                    ),
                    (
                        1,
                        RealData {
                            value: 3.5,
                            curve: CurveRef::Embedded(curve(fl, 2)),
                        },
                    ),
                ],
            )],
        }),
    );
    real.builtin_name = TrackBuiltinName(14);
    let mut owned = curve(fl, 1);
    owned.name = Some(StringRef(6));
    real.owned_curves = vec![OwnedCurve {
        type_name: StringRef(12),
        curve: owned,
    }];
    let colour = plain_track(
        14,
        6,
        TrackKind::Colour(CurveKeyframes {
            interpolation: 0,
            keyframes: vec![kf(
                0.0,
                2.0,
                (false, true),
                vec![(
                    0,
                    IntData {
                        value: 0x00FF00,
                        curve: CurveRef::Asset(-1),
                    },
                )],
            )],
        }),
    );
    let audio = plain_track(
        15,
        7,
        TrackKind::Audio(kfs(vec![kf(
            0.5,
            1.5,
            (false, false),
            vec![(
                0,
                AudioData {
                    resource: 2,
                    mode: SoundMode(1),
                },
            )],
        )])),
    );
    let boolean = plain_track(
        16,
        0,
        TrackKind::Bool(kfs(vec![kf(
            0.0,
            1.0,
            (false, false),
            vec![(0, SimpleIntData { value: 1 })],
        )])),
    );
    let string = plain_track(
        17,
        1,
        TrackKind::String(kfs(vec![kf(
            0.0,
            1.0,
            (false, false),
            vec![(
                0,
                StringData {
                    value: Some(StringRef(2)),
                },
            )],
        )])),
    );
    let instance = plain_track(
        18,
        2,
        TrackKind::Instance(kfs(vec![kf(
            0.0,
            1.0,
            (false, false),
            vec![(0, ResourceData { resource: 9 })],
        )])),
    );
    let sequence = plain_track(
        19,
        3,
        TrackKind::Sequence(kfs(vec![kf(
            0.0,
            1.0,
            (false, false),
            vec![(0, ResourceData { resource: -1 })],
        )])),
    );
    let particle = plain_track(
        20,
        4,
        TrackKind::Particle(kfs(vec![kf(
            0.0,
            1.0,
            (false, false),
            vec![(0, ResourceData { resource: 0 })],
        )])),
    );
    let effect = plain_track(
        21,
        5,
        TrackKind::AudioEffect(CurveKeyframes {
            interpolation: 0,
            keyframes: vec![],
        }),
    );
    let clip = plain_track(22, 6, TrackKind::NoKeyframes);
    let mut tracks = vec![
        group, real, colour, audio, boolean, string, instance, sequence, particle, effect, clip,
    ];
    if fl.text_track {
        tracks.push(plain_track(
            13,
            7,
            TrackKind::Text(kfs(vec![kf(
                0.0,
                3.0,
                (false, false),
                vec![(
                    0,
                    TextData {
                        text: Some(StringRef(1)),
                        wrap: true,
                        alignment: 0x0102,
                        font_index: 3,
                        wrap_origin: fl.text24.then_some(TextWrapOrigin {
                            wrap_mode: TextWrapMode(1),
                            origin: TextOrigin(4),
                        }),
                    },
                )],
            )])),
        ));
    }
    Sequence {
        name: Some(StringRef(0)),
        playback: PlaybackType::LOOP,
        playback_speed: 25.0,
        playback_speed_type: AnimSpeedType::FRAMES_PER_SECOND,
        length: 24.0,
        origin_x: 10,
        origin_y: -20,
        volume: 1.0,
        size: fl.size.then_some(SequenceSize {
            width: 640.0,
            height: 480.0,
        }),
        broadcast_messages: vec![kf(
            20.0,
            1.0,
            (false, true),
            vec![(
                0,
                BroadcastMessage {
                    messages: vec![Some(StringRef(1)), Some(StringRef(2))],
                },
            )],
        )],
        tracks,
        function_ids: vec![
            FunctionIdEntry {
                id: 1,
                function_name: Some(StringRef(2)),
            },
            FunctionIdEntry {
                id: 2,
                function_name: Some(StringRef(3)),
            },
        ],
        moments: vec![kf(
            2.0,
            1.0,
            (false, false),
            vec![(
                0,
                Moment {
                    events: vec![Some(StringRef(4))],
                },
            )],
        )],
    }
}

// --- goldens ------------------------------------------------------------------

fn g_kf<T>(b: B, list: &[Keyframe<T>], val: &dyn Fn(B, &T) -> B) -> B {
    let mut b = b.u32(list.len() as u32);
    for k in list {
        b = b
            .f32(k.key)
            .f32(k.length)
            .u32(k.stretch as u32)
            .u32(k.disabled as u32)
            .u32(k.channels.len() as u32);
        for c in &k.channels {
            b = val(b.i32(c.channel), &c.value);
        }
    }
    b
}

/// The address word of an optional string reference.
fn g_str(l: &Layout, s: Option<StringRef>) -> u32 {
    s.map_or(0, |s| l.s(s.0 as usize))
}

/// An animation curve's graph type and channels (UndertaleAnimationCurve.cs:54-60, :164-171,
/// :266-280): a point is x, value and either four Bezier floats or
/// one zero word.
fn g_curve(b: B, l: &Layout, c: &AnimationCurve) -> B {
    let mut b = b.u32(c.graph_type.0).u32(c.channels.len() as u32);
    for ch in &c.channels {
        b = b
            .u32(g_str(l, ch.name))
            .u32(ch.curve.0)
            .u32(ch.iterations)
            .u32(ch.points.len() as u32);
        for p in &ch.points {
            b = b.f32(p.x).f32(p.value);
            b = match p.bezier {
                Some(h) => b.f32(h.x0).f32(h.y0).f32(h.x1).f32(h.y1),
                None => b.u32(0),
            };
        }
    }
    b
}

fn g_curve_ref(b: B, l: &Layout, c: &CurveRef) -> B {
    match c {
        CurveRef::Embedded(curve) => g_curve(b.u32(1).i32(-1), l, curve),
        CurveRef::Asset(id) => b.u32(0).i32(*id),
    }
}

fn g_track(b: B, l: &Layout, t: &Track) -> B {
    let mut b = b
        .u32(l.s(t.model_name.0 as usize))
        .u32(g_str(l, t.name))
        .i32(t.builtin_name.0)
        .i32(t.traits.0)
        .u32(t.is_creation_track as u32)
        .i32(t.tags.len() as i32)
        .i32(t.owned_curves.len() as i32)
        .i32(t.tracks.len() as i32);
    for &tag in &t.tags {
        b = b.i32(tag);
    }
    for o in &t.owned_curves {
        b = g_curve(
            b.u32(l.s(o.type_name.0 as usize))
                .u32(g_str(l, o.curve.name)),
            l,
            &o.curve,
        );
    }
    for sub in &t.tracks {
        b = g_track(b, l, sub);
    }
    let res = |b: B, v: &ResourceData| b.i32(v.resource);
    let int = |b: B, v: &SimpleIntData| b.i32(v.value);
    match &t.kind {
        TrackKind::NoKeyframes => b,
        TrackKind::Audio(k) => g_kf(b.align(4), &k.keyframes, &|b, v: &AudioData| {
            b.i32(v.resource).i32(0).i32(v.mode.0)
        }),
        TrackKind::Instance(k)
        | TrackKind::Graphic(k)
        | TrackKind::Sequence(k)
        | TrackKind::Particle(k) => g_kf(b.align(4), &k.keyframes, &res),
        TrackKind::SpriteFrames(k) | TrackKind::Bool(k) => g_kf(b.align(4), &k.keyframes, &int),
        TrackKind::String(k) => g_kf(b.align(4), &k.keyframes, &|b, v: &StringData| {
            b.u32(g_str(l, v.value))
        }),
        TrackKind::Colour(k) => g_kf(
            b.align(4).i32(k.interpolation),
            &k.keyframes,
            &|b, v: &IntData| g_curve_ref(b.i32(v.value), l, &v.curve),
        ),
        TrackKind::Real(k) | TrackKind::AudioEffect(k) => g_kf(
            b.align(4).i32(k.interpolation),
            &k.keyframes,
            &|b, v: &RealData| g_curve_ref(b.f32(v.value), l, &v.curve),
        ),
        TrackKind::Text(k) => g_kf(b.align(4), &k.keyframes, &|b, v: &TextData| {
            let b = b
                .u32(g_str(l, v.text))
                .u32(v.wrap as u32)
                .i32(v.alignment)
                .i32(v.font_index);
            match v.wrap_origin {
                Some(t) => b.i32(t.wrap_mode.0).i32(t.origin.0),
                None => b,
            }
        }),
    }
}

/// UndertaleSequence.Serialize (UndertaleSequence.cs:108-135).
fn g_seq(b: B, l: &Layout, s: &Sequence) -> B {
    let mut b = b
        .u32(g_str(l, s.name))
        .u32(s.playback.0)
        .f32(s.playback_speed)
        .u32(s.playback_speed_type.0)
        .f32(s.length)
        .i32(s.origin_x)
        .i32(s.origin_y)
        .f32(s.volume);
    if let Some(size) = s.size {
        b = b.f32(size.width).f32(size.height);
    }
    b = g_kf(b, &s.broadcast_messages, &|b, v: &BroadcastMessage| {
        let mut b = b.u32(v.messages.len() as u32);
        for m in &v.messages {
            b = b.u32(g_str(l, *m));
        }
        b
    });
    b = b.u32(s.tracks.len() as u32);
    for t in &s.tracks {
        b = g_track(b, l, t);
    }
    b = b.i32(s.function_ids.len() as i32);
    for f in &s.function_ids {
        b = b.i32(f.id).u32(g_str(l, f.function_name));
    }
    g_kf(b, &s.moments, &|b, v: &Moment| {
        let mut b = b.u32(v.events.len() as u32);
        for e in &v.events {
            b = b.u32(g_str(l, *e));
        }
        b
    })
}

/// A special normal sprite of the given `SVersion` that embeds `seq`
/// (and a nine-slice from `SVersion` 3).
fn seq_sprite(sprite_version: u32, seq: Sequence) -> SpriteEntry {
    sprite(
        0,
        (8, 8),
        (0, 7, 7, 0),
        SpriteBody::Special(Box::new(SpecialSprite {
            version: sprite_version,
            playback: Some(Playback {
                speed: 15.0,
                speed_type: AnimSpeedType::FRAMES_PER_SECOND,
            }),
            kind: SpriteKind::Normal(frames(&[Some(0)], &[mask(8, 1)])),
            sequence: Some(seq),
            nine_slice: (sprite_version >= 3).then(nine),
        })),
    )
}

/// The sprite's bytes: the header with the sequence offset, the frames, then
/// `1` and the sequence, then the nine-slice (UndertaleSprite.cs:395-409,
/// :522-539).
fn seq_sprite_bytes(b: B, l: &Layout, a: &SpriteEntry) -> B {
    let SpriteBody::Special(sp) = &a.body else {
        unreachable!()
    };
    let SpriteKind::Normal(f) = &sp.kind else {
        unreachable!()
    };
    let seq = sp.sequence.as_ref().unwrap();
    let head = sprite_head(b, l, a);
    let base = head.pos();
    // A dry run finds where the sequence and the nine-slice go.
    let dry = frames_bytes(special_head2(B::at(base), sp, 0, 0, 0), l, f);
    let seq_at = dry.pos() as u32;
    let nine_at = g_seq(B::at(seq_at as usize).u32(1), l, seq).pos() as u32;
    let b = frames_bytes(special_head2(head, sp, 0, seq_at, nine_at), l, f);
    let b = g_seq(b.u32(1), l, seq);
    match &sp.nine_slice {
        Some(n) => nine_bytes(b, n),
        None => b,
    }
}

/// `special_head` with a sequence offset.
fn special_head2(b: B, sp: &SpecialSprite, type_code: u32, seq_at: u32, nine_at: u32) -> B {
    let mut b = b.i32(-1).u32(sp.version).u32(type_code);
    if let Some(p) = &sp.playback {
        b = b.f32(p.speed).u32(p.speed_type.0);
        if sp.version >= 2 {
            b = b.u32(seq_at);
            if sp.version >= 3 {
                b = b.u32(nine_at);
            }
        }
    }
    b
}

fn check_seq_sprite(v: FormatVersion, sprite_version: u32, fl: SeqFl) {
    check_seq_value(v, sprite_version, sample_sequence(fl));
}

fn check_seq_value(v: FormatVersion, sprite_version: u32, seq: Sequence) {
    let a = seq_sprite(sprite_version, seq);
    let value = Sprt {
        sprites: vec![Some(a.clone())],
    };
    check(v, 16, 1, &value, |l| {
        sprt_golden(l, &[Some(&|b: B| seq_sprite_bytes(b, l, &a))])
    });
}

#[test]
fn sprt_sequence_with_every_track_kind() {
    // 2023.2: curve points carry Bezier handles, text keyframes have four words.
    check_seq_sprite(gm((2023, 2, 0, 0)), 3, SEQ_2023);
    // With only an SVersion 2 sprite: no nine-slice offset.
    check_seq_sprite(gm((2023, 2, 0, 0)), 2, SEQ_2023);
}

#[test]
fn sprt_sequence_layout_changes_with_the_version() {
    // 2024.13+: the sequence has a width and height; 2024.14+: text keyframes
    // have wrap mode and origin.
    check_seq_sprite(gm((2024, 14, 0, 0)), 3, SEQ_2024_14);
    // Before 2.3.1 a curve point's handles are one zero word.
    check_seq_sprite(gms2_old((2, 3, 0, 0)), 3, SEQ_2_3_0);
}

#[test]
fn sprt_sequence_keeps_values_outside_the_declared_enumerations() {
    // UndertaleModTool casts the playback type and the speed type to their enums
    // without validating them (Models/UndertaleSequence.cs:141, :143), so an
    // undeclared value is data that must survive a round trip, not an error.
    let mut seq = sample_sequence(SEQ_2023);
    seq.playback = PlaybackType(7);
    seq.playback_speed_type = AnimSpeedType(9);
    check_seq_value(gm((2023, 2, 0, 0)), 3, seq);
}

#[test]
fn sprt_sequence_refusals_when_writing() {
    let w = |v: FormatVersion, a: SpriteEntry| {
        let mut w = FormWriter::new(v, 16);
        w.push(&strg()).unwrap();
        w.push(&tpag(1)).unwrap();
        w.push(&Sprt {
            sprites: vec![Some(a)],
        })
        .unwrap_err()
    };
    // A sequence needs SVersion 2.
    let e = w(
        gm((2023, 2, 0, 0)),
        seq_sprite(1, sample_sequence(SEQ_2023)),
    );
    assert_parse_error(&e, "a sequence needs a GMS2 sprite of SVersion 2+");
    // Width and height belong to 2024.13.
    let e = w(
        gm((2023, 2, 0, 0)),
        seq_sprite(3, sample_sequence(SEQ_2024_14)),
    );
    assert_parse_error(&e, "sequence width/height (2024.13+)");
    let e = w(
        gm((2024, 14, 0, 0)),
        seq_sprite(3, sample_sequence(SEQ_2023)),
    );
    assert_parse_error(&e, "sequence width/height (2024.13+)");
    // Bezier handles belong to 2.3.1.
    let e = w(
        gms2_old((2, 3, 0, 0)),
        seq_sprite(3, sample_sequence(SEQ_2023)),
    );
    assert_parse_error(&e, "curve point Bezier handles (2.3.1+)");
    // Text wrap mode and origin belong to 2024.14.
    let mut seq = sample_sequence(SEQ_2023);
    seq.size = Some(SequenceSize {
        width: 1.0,
        height: 1.0,
    });
    let e = w(gm((2024, 14, 0, 0)), seq_sprite(3, seq));
    assert_parse_error(&e, "text keyframe wrap mode/origin (2024.14+)");
}

// --- malformed sequences ------------------------------------------------------

/// A sprite of SVersion 2 whose sequence offset points at `body` (after a `1`
/// word unless `one` is false); `body` builds the sequence bytes.
fn raw_seq_error(one: bool, body: impl Fn(B, &Layout) -> B) -> Error {
    let v = gm((2023, 2, 0, 0));
    let a = sprite(0, (8, 8), (0, 7, 7, 0), SpriteBody::Plain(frames(&[], &[])));
    let (f, _) = raw_file(v, 16, 0, *b"SPRT", |l| {
        sprt_golden(
            l,
            &[Some(&|b: B| {
                let head = sprite_head(b, l, &a);
                let sp = SpecialSprite {
                    version: 2,
                    playback: Some(Playback {
                        speed: 15.0,
                        speed_type: AnimSpeedType::FRAMES_PER_SECOND,
                    }),
                    kind: SpriteKind::Normal(frames(&[], &[])),
                    sequence: None,
                    nine_slice: None,
                };
                // The SVersion 2 special header is 24 bytes, the empty frames 8.
                let seq_at = (head.pos() + 24 + 8) as u32;
                let b = frames_bytes(special_head2(head, &sp, 0, seq_at, 0), l, &frames(&[], &[]));
                let b = if one { b.u32(1) } else { b.u32(2) };
                body(b, l)
            })],
        )
    });
    parse::<Sprt>(&f, v).unwrap_err()
}

#[test]
fn sprt_sequence_refusals_when_parsing() {
    // The word before the sequence must be 1.
    let e = raw_seq_error(false, |b, _| b);
    assert_parse_error(&e, "expected 1");
    // A track whose model is GMAssetTrack: UndertaleModTool throws.
    let header = |b: B, l: &Layout| {
        b.u32(l.s(0))
            .u32(0)
            .f32(1.0)
            .u32(0)
            .f32(1.0)
            .i32(0)
            .i32(0)
            .f32(1.0)
            .u32(0) // broadcast messages
            .u32(1) // one track
    };
    let track_head = |b: B, l: &Layout, model: usize| {
        b.u32(l.s(model))
            .u32(l.s(0))
            .i32(0)
            .i32(0)
            .u32(0)
            .i32(0)
            .i32(0)
            .i32(0)
    };
    let e = raw_seq_error(true, |b, l| track_head(header(b, l), l, 23));
    assert_unsupported(&e, "GMAssetTrack");
    // An owned resource that is not an animation curve.
    let e = raw_seq_error(true, |b, l| {
        header(b, l)
            .u32(l.s(8))
            .u32(l.s(0))
            .i32(0)
            .i32(0)
            .u32(0)
            .i32(0)
            .i32(1) // one owned resource
            .i32(0)
            .u32(l.s(1)) // not GMAnimCurve
    });
    assert_parse_error(&e, "expected GMAnimCurve");
    // An audio keyframe whose reserved word is not zero.
    let e = raw_seq_error(true, |b, l| {
        track_head(header(b, l), l, 15)
            .align(4)
            .u32(1) // one keyframe
            .f32(0.0)
            .f32(1.0)
            .u32(0)
            .u32(0)
            .u32(1) // one channel
            .i32(0)
            .i32(1) // sound
            .i32(5) // reserved word
            .i32(0)
    });
    assert_parse_error(&e, "expected 0 in Audio keyframe");
    // An embedded curve not preceded by -1.
    let e = raw_seq_error(true, |b, l| {
        track_head(header(b, l), l, 9)
            .align(4)
            .i32(0) // interpolation
            .u32(1)
            .f32(0.0)
            .f32(1.0)
            .u32(0)
            .u32(0)
            .u32(1)
            .i32(0)
            .f32(1.0) // value
            .u32(1) // embedded
            .i32(7) // should be -1
    });
    assert_parse_error(&e, "expected -1 before an embedded animation curve");
    // A resource id below -1.
    let e = raw_seq_error(true, |b, l| {
        track_head(header(b, l), l, 10)
            .align(4)
            .u32(1)
            .f32(0.0)
            .f32(1.0)
            .u32(0)
            .u32(0)
            .u32(1)
            .i32(0)
            .i32(-2)
    });
    assert_parse_error(&e, "invalid resource id -2");
}

// --- probes -----------------------------------------------------------------

fn seq_probe_file(layout: FormatVersion, seq: Sequence, sprite_version: u32) -> Vec<u8> {
    typed_file(
        layout,
        16,
        1,
        &Sprt {
            sprites: vec![Some(seq_sprite(sprite_version, seq))],
        },
    )
    .0
}

#[test]
fn sprt_probe_detects_2_3_1_from_curve_points_in_embedded_sequences() {
    // UndertaleAnimationCurve.cs:192-211 (counting pass): before 2.3.1 a point is
    // 12 bytes with a zero third word; a non-zero word there, or two zeros,
    // means the Bezier handles of 2.3.1 are present.
    let from = gms2_old((2, 3, 0, 0));
    // With SVersion 2, the sprite does not raise the version to 2.3.2 itself.
    let new = seq_probe_file(gm((2023, 2, 0, 0)), sample_sequence(SEQ_2023_NO_TEXT), 2);
    let start = gms2_old((2, 3, 0, 0));
    assert_eq!(
        detect::<Sprt>(&new, start).unwrap().runtime,
        RuntimeVersion::new(2, 3, 1, 0)
    );
    // Old points (a zero word, then a non-zero x for the next point or the next
    // field): not 2.3.1.
    let mut seq = sample_sequence(SEQ_2_3_0);
    // Give the first (owned) curve two points so that the word after the first
    // point is the second point's x (1.0).
    if let Some(Track { owned_curves, .. }) = seq.tracks.get_mut(1) {
        owned_curves[0].curve.channels[0].points = (0..2)
            .map(|i| CurvePoint {
                x: 1.0 + i as f32,
                value: 1.0,
                bezier: None,
            })
            .collect();
    }
    let old = seq_probe_file(from, seq, 2);
    assert_eq!(detect::<Sprt>(&old, from).unwrap(), from);
    // Not on versions that are already 2.3.1.
    let at = gms2_old((2, 3, 1, 0));
    assert_eq!(detect::<Sprt>(&new, at).unwrap(), at);
}

#[test]
fn sprt_probe_detects_2022_2_from_a_text_track() {
    // UndertaleSequence.cs:667-668 (real pass).
    let mut with_text = sample_sequence(SEQ_2023);
    with_text.tracks.truncate(1); // group track only
    let text = plain_track(
        13,
        7,
        TrackKind::Text(kfs(vec![kf(
            0.0,
            3.0,
            (false, false),
            vec![(
                0,
                TextData {
                    text: Some(StringRef(1)),
                    wrap: false,
                    alignment: 0,
                    font_index: 0,
                    wrap_origin: None,
                },
            )],
        )])),
    );
    with_text.tracks.push(text);
    let from = gms2_old((2, 3, 2, 0));
    let f = seq_probe_file(gm((2023, 2, 0, 0)), with_text.clone(), 2);
    assert_eq!(
        detect::<Sprt>(&f, from).unwrap().runtime,
        RuntimeVersion::new(2022, 2, 0, 0)
    );
    // Without a text track the version stays.
    with_text.tracks.pop();
    let f = seq_probe_file(gm((2023, 2, 0, 0)), with_text, 2);
    assert_eq!(detect::<Sprt>(&f, from).unwrap(), from);
}

#[test]
fn sprt_sprite_after_a_sprite_with_a_sequence() {
    let v = gm((2023, 2, 0, 0));
    let a = seq_sprite(2, sample_sequence(SEQ_2023));
    let b = plain_b();
    let value = Sprt {
        sprites: vec![Some(a.clone()), Some(b.clone())],
    };
    check(v, 16, 1, &value, |l| {
        sprt_golden(
            l,
            &[
                Some(&|x: B| seq_sprite_bytes(x, l, &a)),
                Some(&plain(&b, l)),
            ],
        )
    });
}

// --- robustness -----------------------------------------------------------------

/// Set the bytes of the chunk to 0x00, 0xFF and 0x80, one at a time (every byte
/// of the first 256, then every fifth), and require that detecting the version
/// and parsing never panic: they return a value or an error.
fn never_panics<T: ChunkData>(file: &[u8], version: FormatVersion) {
    let index = ChunkIndex::parse(file).unwrap();
    let slice = slice_of(&index, &T::MAGIC);
    for at in slice.start..slice.end {
        if at - slice.start >= 256 && !(at - slice.start).is_multiple_of(5) {
            continue;
        }
        for value in [0x00u8, 0xFF, 0x80] {
            if file[at] == value {
                continue;
            }
            let mut mutated = file.to_vec();
            mutated[at] = value;
            let index = ChunkIndex::parse(&mutated).unwrap();
            let cx = ParseCx::new(&mutated, &index, version);
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let _ = T::detect_version(&cx, slice);
                let _ = T::parse(&cx, slice);
            }));
            assert!(
                result.is_ok(),
                "{:?} panicked with byte {at:#x} (chunk offset {}) set to {value:#x}",
                String::from_utf8_lossy(&T::MAGIC),
                at - slice.start
            );
        }
    }
}

#[test]
fn damaged_chunks_are_errors_not_panics() {
    let v = gm((2023, 2, 0, 0));
    // One file per chunk, with enough structure to reach most branches.
    let (f, _) = typed_file(v, 16, 0, &tpag(5));
    never_panics::<Tpag>(&f, v);
    let (f, _) = typed_file(v, 16, 3, &embi_value());
    never_panics::<Embi>(&f, v);
    let tgin = Tgin {
        groups: vec![
            None,
            Some(group(1, true, false)),
            Some(group(2, true, false)),
        ],
    };
    let (f, _) = typed_file(v, 16, 0, &tgin);
    never_panics::<Tgin>(&f, v);
    let bgnd = Bgnd {
        backgrounds: vec![
            bg(0, Some(1), Some(tileset(&[10, 11, 12]))),
            None,
            bg(1, None, Some(tileset(&[7]))),
        ],
        aligned: true,
    };
    let v_bg = gm((2024, 11, 0, 0));
    let (f, _) = typed_file(v_bg, 16, 3, &bgnd);
    never_panics::<Bgnd>(&f, v_bg);
    let mut s = shader(2);
    s.hlsl11_vertex = Some(vec![1, 2, 3, 4, 5, 0, 0, 0]);
    s.hlsl11_pixel = Some(vec![9, 8, 7]);
    let (f, _) = typed_file(
        v_bg,
        16,
        0,
        &Shdr {
            shaders: vec![Some(s), None, Some(shader(1))],
        },
    );
    never_panics::<Shdr>(&f, v_bg);
    let (font, _, _) = font_chunk(FL_2024_11);
    let (f, _) = typed_file(v_bg, 16, 3, &font);
    never_panics::<Font>(&f, v_bg);
    let v_txtr = gms2_old((2022, 5, 0, 0));
    let txtr = Txtr {
        textures: vec![
            embedded(1, Some(0), None, TextureImage::Png(png(4, 4))),
            embedded(
                1,
                Some(0),
                None,
                TextureImage::Bz2Qoi {
                    width: 8,
                    height: 8,
                    uncompressed_size: Some(256),
                    data: bz2(12),
                },
            ),
            embedded(1, Some(0), None, TextureImage::Qoi(qoi(2, 2, &[1, 2, 3]))),
            embedded(1, Some(0), None, TextureImage::Dds(dds(4, 4, 8))),
        ],
    };
    let (f, _) = typed_file(v_txtr, 16, 0, &txtr);
    never_panics::<Txtr>(&f, v_txtr);
    // Sprites: plain, spine, SWF, vector and a sequence, in separate chunks.
    let v_sprt = gm((2024, 14, 0, 0));
    let sprites = [
        sprite(
            0,
            (10, 3),
            (0, 9, 2, 0),
            SpriteBody::Plain(frames(&[Some(0), None], &[mask(6, 1)])),
        ),
        spine_sprite_value(
            3,
            Some(vec![Some(1)]),
            SpinePages::V3(vec![SpinePage {
                page_width: 4,
                page_height: 4,
                data: SpinePageData::EntryLength(9),
            }]),
        ),
        swf_sprite_value(8, false),
        vector_sprite_value(4),
        seq_sprite(3, sample_sequence(SEQ_2024_14)),
    ];
    for s in sprites {
        let (f, _) = typed_file(
            v_sprt,
            16,
            2,
            &Sprt {
                sprites: vec![Some(s)],
            },
        );
        never_panics::<Sprt>(&f, v_sprt);
    }
}
