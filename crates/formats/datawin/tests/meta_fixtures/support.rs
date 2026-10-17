//! Shared helpers of the hand-built fixtures.
//!
//! Every fixture file is `FORM`, a STRG chunk of nine two-letter strings
//! (`s0` .. `s8`), then the chunk under test. That layout is fixed so the
//! golden bytes can be written down by hand:
//!
//! * the STRG content starts at 16 (8 for `FORM` + 8 for the chunk header) and is
//!   `count` (4) + nine pointers (36) + nine entries of 8 bytes each (a 4-byte
//!   length, two characters, a NUL, one byte of alignment padding: 7 -> 8) = 112
//!   bytes, ending at 128 = 0x80, which is where `UndertaleChunkSTRG` pads to
//!   (`UndertaleChunks.cs:1967-1972`);
//! * so the chunk under test has its header at 128 and its content at
//!   [`BASE`] = 136;
//! * string `i`'s entry is at 16 + 4 + 36 + 8i = 56 + 8i, and the pointer to it
//!   is that entry plus 4: [`sp`].

use datawin::chunk::{ChunkData, ChunkSlice};
use datawin::chunks::strg::Strg;
use datawin::context::ParseCx;
use datawin::reader::ChunkIndex;
use datawin::version::{Branch, BytecodeVersion, FormatVersion, RuntimeVersion};
use datawin::writer::{assemble_form, ChunkWriter, FormWriter, OutputChunk};
use datawin::{Error, Result, StringRef};

/// Absolute offset of the first content byte of the chunk after the STRG chunk.
pub const BASE: u32 = 136;

/// `StringRef` of string `i`.
pub fn s(i: u32) -> StringRef {
    StringRef(i)
}

/// Absolute address of the character data of string `i` (what a string pointer holds).
pub fn sp(i: u32) -> u32 {
    56 + 8 * i + 4
}

/// The nine strings.
pub fn strg9() -> Strg {
    let mut t = Strg::new();
    for i in 0..9 {
        t.push(format!("s{i}"));
    }
    t
}

/// A GameMaker Studio 1 version.
pub fn gms1(bytecode: u8, build: u32) -> FormatVersion {
    FormatVersion::new(
        BytecodeVersion(bytecode),
        RuntimeVersion::new(1, 0, 0, build),
        Branch::Pre2022,
    )
}

/// A GameMaker 2 version (bytecode 17), `major.minor.release.build`.
pub fn gms2(major: u32, minor: u32, release: u32, build: u32) -> FormatVersion {
    let branch = if major >= 2023 {
        Branch::Post2022
    } else {
        Branch::Pre2022
    };
    FormatVersion::new(
        BytecodeVersion(17),
        RuntimeVersion::new(major, minor, release, build),
        branch,
    )
}

/// The chunk alignment the format version implies.
pub fn alignment(v: FormatVersion) -> usize {
    if v.pads_chunks() {
        16
    } else {
        1
    }
}

/// Builder for golden bytes: little-endian words written in the order the
/// layout lists them.
#[derive(Default, Clone)]
pub struct G(pub Vec<u8>);

impl G {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn u8(mut self, v: u8) -> Self {
        self.0.push(v);
        self
    }
    pub fn u16(mut self, v: u16) -> Self {
        self.0.extend_from_slice(&v.to_le_bytes());
        self
    }
    pub fn u32(mut self, v: u32) -> Self {
        self.0.extend_from_slice(&v.to_le_bytes());
        self
    }
    pub fn i32(mut self, v: i32) -> Self {
        self.0.extend_from_slice(&v.to_le_bytes());
        self
    }
    pub fn u64(mut self, v: u64) -> Self {
        self.0.extend_from_slice(&v.to_le_bytes());
        self
    }
    pub fn f32(mut self, v: f32) -> Self {
        self.0.extend_from_slice(&v.to_le_bytes());
        self
    }
    pub fn raw(mut self, v: &[u8]) -> Self {
        self.0.extend_from_slice(v);
        self
    }
    /// A string pointer to string `i`.
    pub fn sp(self, i: u32) -> Self {
        self.u32(sp(i))
    }
}

/// Decode a lowercase hex string.
pub fn hex(s: &str) -> Vec<u8> {
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect()
}

/// A chunk that writes `n` zero bytes. Pushed before the chunk under test it
/// moves that chunk's start to a chosen alignment (chunk padding is off when the
/// form alignment is 1).
pub struct Pad(pub usize);

impl ChunkData for Pad {
    const MAGIC: [u8; 4] = *b"PADX";

    fn parse(_: &ParseCx, _: ChunkSlice) -> Result<Self> {
        unreachable!("test-only chunk")
    }

    fn serialize(&self, w: &mut ChunkWriter) -> Result<()> {
        w.write_bytes(&vec![0; self.0]);
        Ok(())
    }
}

/// A pointer-list chunk whose objects are four bytes each, standing in for a
/// chunk this group does not own (`TPAG`, `ROOM`, `CODE`): other chunks can point
/// at its slots, and absent slots are null pointers.
pub struct FakeList<const M: u32> {
    pub present: Vec<bool>,
}

pub const TPAG: u32 = u32::from_le_bytes(*b"TPAG");
pub const ROOM: u32 = u32::from_le_bytes(*b"ROOM");
pub const CODE: u32 = u32::from_le_bytes(*b"CODE");

impl<const M: u32> FakeList<M> {
    pub fn all(n: usize) -> Self {
        Self {
            present: vec![true; n],
        }
    }
}

impl<const M: u32> ChunkData for FakeList<M> {
    const MAGIC: [u8; 4] = M.to_le_bytes();

    fn parse(_: &ParseCx, _: ChunkSlice) -> Result<Self> {
        unreachable!("test-only chunk")
    }

    fn serialize(&self, w: &mut ChunkWriter) -> Result<()> {
        w.write_pointer_list(self.present.len(), |w, i| {
            if self.present[i] {
                w.write_u32(0xC0DE_0000 + i as u32);
            }
            Ok(self.present[i])
        })
    }
}

/// `FORM`, STRG, then whatever `f` pushes.
pub fn build(v: FormatVersion, f: impl FnOnce(&mut FormWriter) -> Result<()>) -> Result<Vec<u8>> {
    let mut w = FormWriter::new(v, alignment(v));
    w.push(&strg9())?;
    f(&mut w)?;
    w.finish()
}

/// `FORM`, STRG, `value`.
pub fn build_one<T: ChunkData>(v: FormatVersion, value: &T) -> Result<Vec<u8>> {
    build(v, |w| w.push(value))
}

/// Content bytes of chunk `magic` (including any padding counted in its size).
pub fn content(file: &[u8], magic: &[u8; 4]) -> Vec<u8> {
    let index = ChunkIndex::parse(file).expect("fixture file is a FORM");
    let e = index.find(magic).expect("fixture file has the chunk");
    file[e.data_offset()..e.data_offset() + e.size].to_vec()
}

/// Parse chunk `T` of `file` as format version `v`.
pub fn parse<T: ChunkData>(file: &[u8], v: FormatVersion) -> Result<T> {
    let index = ChunkIndex::parse(file)?;
    let cx = ParseCx::new(file, &index, v);
    let slice = cx.chunk(&T::MAGIC).expect("fixture file has the chunk");
    T::parse(&cx, slice)
}

/// Run `T`'s version probes on `file` starting from version `v`; return the
/// version they leave.
pub fn detect<T: ChunkData>(file: &[u8], v: FormatVersion) -> Result<FormatVersion> {
    let index = ChunkIndex::parse(file)?;
    let cx = ParseCx::new(file, &index, v);
    let slice = cx.chunk(&T::MAGIC).expect("fixture file has the chunk");
    T::detect_version(&cx, slice)?;
    Ok(cx.version())
}

/// The core fixture check: serializing `value` in a form of version `v` gives
/// exactly `golden` as the chunk's content, and parsing that content gives
/// `value` back.
pub fn check<T>(v: FormatVersion, value: &T, golden: &[u8])
where
    T: ChunkData + PartialEq + std::fmt::Debug,
{
    let file = build_one(v, value).unwrap_or_else(|e| panic!("serialize: {e}"));
    let got = content(&file, &T::MAGIC);
    assert_eq!(
        got,
        golden,
        "serialized bytes differ from the golden bytes\n got:    {}\n golden: {}",
        dump(&got),
        dump(golden)
    );
    let back = parse::<T>(&file, v).unwrap_or_else(|e| panic!("parse: {e}"));
    assert_eq!(&back, value);
}

/// Like [`check`], but the chunk is the last of a form that also has a trailing
/// chunk after it, so it carries its alignment padding; `padding` is how many
/// zero bytes the golden content ends with beyond `golden`.
pub fn check_padded<T, N>(v: FormatVersion, value: &T, golden: &[u8], next: &N, padding: usize)
where
    T: ChunkData + PartialEq + std::fmt::Debug,
    N: ChunkData,
{
    let file = build(v, |w| {
        w.push(value)?;
        w.push(next)
    })
    .unwrap_or_else(|e| panic!("serialize: {e}"));
    let got = content(&file, &T::MAGIC);
    let mut expected = golden.to_vec();
    expected.extend(std::iter::repeat_n(0u8, padding));
    assert_eq!(
        got,
        expected,
        "serialized bytes differ from the golden bytes\n got:    {}\n golden: {}",
        dump(&got),
        dump(&expected)
    );
    let back = parse::<T>(&file, v).unwrap_or_else(|e| panic!("parse: {e}"));
    assert_eq!(&back, value);
}

/// A form of raw chunks, STRG (as `strg9`) first, for tests that need bytes no
/// serializer would write.
pub fn raw_form(chunks: &[([u8; 4], Vec<u8>)]) -> Vec<u8> {
    let mut w = ChunkWriter::new(*b"STRG", 16, gms1(15, 0));
    strg9().serialize(&mut w).unwrap();
    let mut out = vec![OutputChunk {
        magic: *b"STRG",
        data: w.finish().bytes,
    }];
    for (magic, data) in chunks {
        out.push(OutputChunk {
            magic: *magic,
            data: data.clone(),
        });
    }
    assemble_form(&out).unwrap()
}

/// Hex dump for failure messages.
pub fn dump(b: &[u8]) -> String {
    b.chunks(4)
        .map(|w| w.iter().map(|x| format!("{x:02x}")).collect::<String>())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Assert `r` is `Error::Unsupported` for chunk `chunk`.
pub fn assert_unsupported<T: std::fmt::Debug>(r: Result<T>, chunk: &str) {
    match r {
        Err(Error::Unsupported { chunk: c, .. }) => assert_eq!(c, chunk),
        other => panic!("expected Unsupported for {chunk}, got {other:?}"),
    }
}

/// Assert `r` is an error whose message contains `needle`.
pub fn assert_err_contains<T: std::fmt::Debug>(r: Result<T>, needle: &str) {
    match r {
        Err(e) => assert!(
            e.to_string().contains(needle),
            "error {e:?} does not mention {needle:?}"
        ),
        Ok(v) => panic!("expected an error mentioning {needle:?}, got Ok({v:?})"),
    }
}
