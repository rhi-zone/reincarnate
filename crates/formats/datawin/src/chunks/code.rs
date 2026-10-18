//! CODE chunk: bytecode entries.
//!
//! Layout: `UndertaleChunkCODE` (UndertaleChunks.cs:1688-1737) over
//! `UndertaleListChunk<UndertaleCode>` (UndertaleChunkTypes.cs:221-239) with
//! `UndertaleCode` (Models/UndertaleCode.cs:1452-1910) and its blob handling
//! `UndertalePointerList` (UndertaleLists.cs:422-490 write, 493-585 read).
//!
//! # Layout
//!
//! Bytecode 15 and later (`UndertaleCode.Serialize`, UndertaleCode.cs:1588-1626):
//!
//! ```text
//! u32 count
//! u32 pointer[count]                      pointer to each entry header
//! blob*                                   the instruction blobs, in entry order
//! entry[count]:                           20 bytes each
//!     u32 name                            pointer to the string's characters
//!     u32 length                          byte length of the entry's blob
//!     u16 locals_count
//!     u16 args_count | 0x8000 if weird_local_flag
//!     i32 bytecode_relative_address       blob address minus the address of this field
//!     u32 offset                          where execution starts inside the blob
//! ```
//!
//! The blobs are written by `UndertalePointerList.Serialize` *before* any entry
//! (UndertaleLists.cs:434-450 calls `SerializeBlobBefore` for every entry, then the
//! entries follow, 452-487). `UndertaleCode.SerializeBlobBefore` (UndertaleCode.cs:1560-1585)
//! writes the instructions of a *root* entry and records the blob's start in
//! `LastBytecodeAddress`; a *child* entry (GMS2.3+ functions nested in a parent's
//! code, `ParentEntry != null`) writes nothing and takes `LastBytecodeAddress` as
//! its blob address and `Position - blob start` as its length, so a child shares the
//! blob of the nearest preceding root, and its `length` is that root's `length`.
//! Reading mirrors this (UndertaleCode.cs:1629-1708): the first entry with a nonzero
//! length at a given blob address is the root, later nonzero-length entries at the
//! same address are its children.
//!
//! What is derivable, hence not a field of the typed value:
//! - the entry count and every pointer (the list is dense and the writer lays it out),
//! - every `length` (a root's is its bytecode length, a child's is its root's),
//! - every `bytecode_relative_address` (blobs are consecutive from the end of the
//!   pointer list and entries follow the last blob, UndertaleLists.cs:434-487).
//!
//! Fields: `name`, `locals_count`, `args_count`, `weird_local_flag` (bit 15 of the args
//! word, UndertaleCode.cs:1661-1666), `offset` (UndertaleCode.cs:1624), and the root's
//! bytes. A child's `offset` is where its own code starts inside the shared blob.
//!
//! Bytecode 14 and below (`UndertaleCode.Serialize`, UndertaleCode.cs:1601-1614): no
//! separate blob; each entry is `u32 name, u32 length, bytes[length]` directly after
//! the pointer list, entry after entry. UMT sets `WeirdLocalFlag = true` when reading
//! such an entry and has no locals, arguments or offset (UndertaleCode.cs:1641-1655).
//!
//! No padding occurs inside the chunk (`UndertaleCode` is neither `PaddedObject` nor
//! `PrePaddedObject`, UndertaleLists.cs:476-483); the chunk-level alignment is added by
//! [`crate::writer::FormWriter`].
//!
//! # YYC
//!
//! A zero-length chunk is a game compiled with YYC: UMT reads it as `List = null`
//! (UndertaleChunks.cs:1706-1710) and writes nothing for a null list
//! (UndertaleChunks.cs:1699-1701). [`Code::entries`] is `None` for it, which is
//! distinct from `Some(vec![])` (a four-byte chunk with count 0).
//!
//! # Null slots
//!
//! A null entry pointer is refused with [`Error::Unsupported`]: UMT's reader accepts it
//! (UndertaleLists.cs:508-521), but its writer then dereferences every entry for
//! `SerializeBlobBefore` (UndertaleLists.cs:441-444, a `NullReferenceException`), so no
//! source establishes where a writer would put the blobs of such a list.
//!
//! # Instructions
//!
//! The bytes of a root entry stay opaque; [`crate::bytecode::decode`] and
//! [`crate::bytecode::encode`] handle instructions separately. UMT derives the
//! next-occurrence offsets inside variable and function operands from its reference
//! chains when writing (`SerializeReferenceChain`, UndertaleCode.cs:400-465, invoked by
//! VARI and FUNC). Here VARI and FUNC list the instructions of each chain as [`CodeRef`]s
//! into the entries' bytes, and [`crate::writer::FormWriter::finish`] recomputes those
//! words in the bytes [`Code::serialize`] wrote (see [`crate::reference_chain`]); the
//! words in a [`CodeBody::Root`] value are whatever the caller or the parser left there
//! and are overwritten for every listed instruction. For that, [`Code::serialize`]
//! registers every root entry's bytes as a blob of the writer, indexed by entry.
//!
//! # Version probes
//!
//! UMT detects GameMaker versions from instructions (`detect_version`):
//! - count pass, `UndertaleInstruction.UnserializeChildObjectCount` (UndertaleCode.cs:825-921):
//!   a `break` instruction with an Int32 argument implies 2023.8 (UndertaleCode.cs:904-909,
//!   guarded by `!IsVersionAtLeast(2023, 8)`);
//! - count pass, `UndertalePointerList.UnserializeChildObjectCount`
//!   (UndertaleLists.cs:599-621): a null entry pointer implies 2024.11 on GMS2 data;
//! - real pass, `UndertaleInstruction.Unserialize` (UndertaleCode.cs:649-822): `dup.e`
//!   (type1 Int16) implies 2024.14.4 (:709-716); a `break` with an Int32 argument implies
//!   2023.8 (:791-795) and, if its encoded asset type cannot exist before 2024.4,
//!   2024.4 (:797-802, `CheckIfAssetTypeIs2024_4` :1367-1397); `break` signal -10
//!   (chknullish) implies 2.3.7 (:811-815).
//!
//! UMT runs every chunk's count pass before any chunk's real pass; this crate has one
//! probe hook per chunk, called in file order. CODE runs its count-pass probes and then
//! its real-pass probes in that one call. The two orders differ only if another chunk's
//! count-pass probe reads a version that one of the real-pass probes above would have
//! raised later in UMT; none of the probes in this crate's chunks does.
//!
//! The same instruction scan also sets UMT's `ShortCircuit` (UndertaleCode.cs:706)
//! and `ArrayCopyOnWrite` (UndertaleCode.cs:805-809) flags. Those are decompiler
//! settings, not layout, and have no place in [`FormatVersion`]; they are not ported.

use std::collections::HashSet;

use crate::bytecode::opcode::Opcode;
use crate::bytecode::refuse_push_without_agreed_size;
use crate::bytecode::types::DataType;
use crate::chunk::{ChunkData, ChunkSlice};
use crate::context::ParseCx;
use crate::error::{Error, Result};
use crate::string_table::StringRef;
use crate::version::FormatVersion;
use crate::writer::ChunkWriter;

/// Size of a bytecode 15+ entry header (UndertaleCode.cs:1619-1624).
const ENTRY_HEADER_LEN: usize = 20;

/// Parsed CODE chunk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Code {
    /// The entries, in list order. `None` is the zero-length chunk of a YYC game
    /// (see the module documentation); `Some(vec![])` is a compiled game with no code.
    pub entries: Option<Vec<CodeEntry>>,
}

/// One code entry (`UndertaleCode`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodeEntry {
    /// The entry's name, e.g. `gml_Script_foo` (`UndertaleCode.Name`, UndertaleCode.cs:1457).
    pub name: StringRef,
    /// The header fields that exist from bytecode 15 on. `None` exactly when the
    /// bytecode version is 14 or below (UndertaleCode.cs:1601-1614).
    pub header: Option<CodeHeader>,
    /// The entry's bytecode.
    pub body: CodeBody,
}

/// The bytecode 15+ fields of a code entry (UndertaleCode.cs:1619-1624, 1659-1668, 1706).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CodeHeader {
    /// `LocalsCount` (UndertaleCode.cs:1470, written as a `ushort`, :1620).
    pub locals_count: u16,
    /// `ArgumentsCount` (UndertaleCode.cs:1475, 1660-1666), the low 15 bits of the on-disk word;
    /// bit 15 is [`CodeHeader::weird_local_flag`]. Serialization refuses a value with
    /// bit 15 set, which the word could not tell apart from the flag.
    pub args_count: u16,
    /// `WeirdLocalFlag` (UndertaleCode.cs:1493, 1621): bit 15 of the on-disk args word.
    pub weird_local_flag: bool,
    /// `Offset` (UndertaleCode.cs:1483, 1624, 1706): where code starts executing inside the
    /// blob. Zero for roots, nonzero for children in every corpus file.
    pub offset: u32,
}

/// Who owns an entry's bytecode.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CodeBody {
    /// A root entry (or, in bytecode 14, any entry): its own instruction bytes.
    /// The entry's `Length` field is `bytes.len()`.
    Root(Vec<u8>),
    /// A GMS2.3+ child entry: shares the blob of the nearest preceding root entry
    /// (UndertaleCode.cs:1568-1573, 1670-1678). Its `Length` field is that root's.
    Child,
}

/// A position in the instruction bytes of a CODE entry: the address space that VARI and
/// FUNC reference chain heads point into.
///
/// UMT stores a head as a reference to an `UndertaleInstruction` object and writes it as
/// that instruction's absolute file offset (`GetAddressForUndertaleObject`,
/// UndertaleVariable.cs:51-52, UndertaleFunction.cs:52-55). The instruction objects of a
/// *root* entry are read from, and written to, the entry's blob, and a child entry
/// parses no instructions of its own (UndertaleCode.cs:1670-1678). So the address is
/// always inside a root entry's blob, and:
///
/// - `entry` is the index into [`Code::entries`] of the **root** entry that owns the
///   blob. A GMS2.3+ child entry shares its parent's blob (see the module documentation)
///   and has no bytes of its own; a head is never named by a child's index, even when the
///   instruction lies in code that the child executes.
/// - `offset` is the number of bytes from the first byte of that blob (the first byte of
///   [`CodeBody::Root`]) to the first byte of the instruction word. It is **not** relative
///   to a child's [`CodeHeader::offset`], and not to the entry header or the chunk.
///
/// UMT only accepts an address that is the start of an instruction it parsed
/// (`GetUndertaleObjectAtAddress<UndertaleInstruction>(addr) ?? throw`,
/// UndertaleCode.cs:376-381), and this crate's parser refuses any other address. The
/// writer resolves the position to the file offset where the entry's bytes end up, so
/// a value built from typed parts needs no file offsets, and editing CODE moves the
/// references with it. When writing it checks that the offset starts an instruction of
/// the written bytes and is one this crate lets a chain run through, a restriction that
/// UndertaleModTool does not have ([`crate::reference_chain`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CodeRef {
    /// Index of the root entry in [`Code::entries`].
    pub entry: u32,
    /// Byte offset of the instruction inside the entry's blob.
    pub offset: u32,
}

/// The CODE entries' bytes as laid out in one file: maps absolute file offsets of
/// instructions to [`CodeRef`]s and back. Built once per [`ParseCx`]
/// (see [`ParseCx::code_ref`]).
pub(crate) struct CodeSpace {
    /// Per entry: the blob (absolute address, length) of a root entry with a nonzero
    /// length. `None` for child entries and empty roots, which have no bytes to point at.
    blobs: Vec<Option<(u32, u32)>>,
    /// The roots of `blobs` as (address, entry), by address.
    by_address: Vec<(u32, u32)>,
    /// The absolute address of every instruction of every root, ascending.
    starts: Vec<u32>,
}

impl CodeSpace {
    /// Build the space of the file `cx` describes. A file whose CODE chunk is a YYC one
    /// has no instructions: every lookup then fails. A file without a CODE chunk has no
    /// space to resolve into at all.
    pub(crate) fn build(cx: &ParseCx) -> Result<Self> {
        let chunk = cx
            .chunk(b"CODE")
            .ok_or(Error::ChunkNotFound { magic: *b"CODE" })?;
        let layout = layout(cx.version())?;
        if chunk.is_empty() {
            return Ok(Self::empty());
        }
        let bc14 = matches!(layout, Layout::Inline);
        let ptrs = read_pointers(cx, chunk)?;
        let roots = root_blobs(cx, &ptrs, bc14)?;
        let to_u32 = |v: usize| {
            u32::try_from(v)
                .map_err(|_| parse_err(format!("file offset {v:#x} does not fit in u32")))
        };
        let mut blobs = Vec::with_capacity(roots.len());
        let mut by_address = Vec::new();
        for (entry, root) in roots.iter().enumerate() {
            blobs.push(match *root {
                Some((addr, len)) => {
                    let addr = to_u32(addr)?;
                    by_address.push((addr, entry as u32));
                    Some((addr, len))
                }
                None => None,
            });
        }
        by_address.sort_unstable();
        let mut starts = Vec::new();
        let mut prev_end = 0usize;
        for &(addr, entry) in &by_address {
            let (_, len) = blobs[entry as usize].expect("listed in by_address");
            let addr = addr as usize;
            if addr < prev_end {
                return Err(parse_err(format!(
                    "entry {entry}: blob at {addr:#x} overlaps the previous blob, which ends at {prev_end:#x}"
                )));
            }
            prev_end = addr + len as usize;
            instruction_starts(cx, addr, len, bc14, &mut starts)?;
        }
        Ok(Self {
            blobs,
            by_address,
            starts,
        })
    }

    fn empty() -> Self {
        Self {
            blobs: Vec::new(),
            by_address: Vec::new(),
            starts: Vec::new(),
        }
    }

    /// The position of the instruction at absolute file offset `addr`.
    pub(crate) fn locate(&self, addr: u32) -> Result<CodeRef> {
        if self.starts.binary_search(&addr).is_err() {
            return Err(parse_err(format!(
                "{addr:#x} is not the start of an instruction of any CODE entry \
                 (UndertaleModTool fails with \"Failed to find instruction\", UndertaleCode.cs:380)"
            )));
        }
        let i = self.by_address.partition_point(|&(a, _)| a <= addr);
        let (blob, entry) = self.by_address[i - 1];
        Ok(CodeRef {
            entry,
            offset: addr - blob,
        })
    }

    /// The absolute file offset of `r` in this file.
    pub(crate) fn address(&self, r: CodeRef) -> Result<u32> {
        match self.blobs.get(r.entry as usize) {
            Some(&Some((addr, len))) if r.offset < len => Ok(addr + r.offset),
            Some(&Some((_, len))) => Err(parse_err(format!(
                "offset {} is outside the {len}-byte blob of entry {}",
                r.offset, r.entry
            ))),
            _ => Err(parse_err(format!(
                "entry {} is not a root entry with bytecode",
                r.entry
            ))),
        }
    }
}

impl Code {
    /// The instruction bytes from `r` to the end of its blob, if `r` is inside the blob
    /// of a root entry.
    pub fn at(&self, r: CodeRef) -> Option<&[u8]> {
        match &self.entries().get(r.entry as usize)?.body {
            CodeBody::Root(bytes) => bytes.get(r.offset as usize..).filter(|s| !s.is_empty()),
            CodeBody::Child => None,
        }
    }

    /// The entries; empty for a YYC chunk.
    pub fn entries(&self) -> &[CodeEntry] {
        self.entries.as_deref().unwrap_or(&[])
    }

    /// Whether this is the zero-length chunk of a YYC game.
    pub fn is_yyc(&self) -> bool {
        self.entries.is_none()
    }

    /// The whole blob entry `index` lives in: its own bytes for a root, the nearest
    /// preceding root's for a child. `None` if `index` is out of range or a child has
    /// no root before it (which parsing and serialization refuse).
    pub fn blob(&self, index: usize) -> Option<&[u8]> {
        let entries = self.entries();
        entries.get(index)?;
        entries[..=index].iter().rev().find_map(|e| match &e.body {
            CodeBody::Root(bytes) => Some(bytes.as_slice()),
            CodeBody::Child => None,
        })
    }

    /// The `Length` field of entry `index`: the byte length of [`Code::blob`].
    pub fn entry_length(&self, index: usize) -> Option<u32> {
        self.blob(index).map(|b| b.len() as u32)
    }

    /// The bytecode an entry executes: a root's own bytes, or for a child the
    /// parent's blob from the child's `offset` to the end of the blob. UMT records
    /// no end for a child (its `Length` is the whole blob's, UndertaleCode.cs:1568-1573),
    /// so the slice runs to the end of the blob and includes whatever follows the
    /// child's own code inside it.
    pub fn entry_bytecode(&self, index: usize) -> Option<&[u8]> {
        let entry = self.entries().get(index)?;
        let blob = self.blob(index)?;
        match entry.body {
            CodeBody::Root(_) => Some(blob),
            CodeBody::Child => {
                let offset = entry.header?.offset as usize;
                blob.get(offset..)
            }
        }
    }
}

/// How a CODE chunk is laid out for a bytecode version.
enum Layout {
    /// Bytecode 14: instructions inline after each entry's name and length.
    Inline,
    /// Bytecode 15-17: blobs, then 20-byte entries.
    Blobs,
}

fn layout(version: FormatVersion) -> Result<Layout> {
    match version.bytecode.0 {
        14 => Ok(Layout::Inline),
        15..=17 => Ok(Layout::Blobs),
        v => Err(Error::UnsupportedVersion { version: v }),
    }
}

fn parse_err(message: String) -> Error {
    Error::Parse {
        context: "CODE",
        message,
    }
}

/// Read the pointer list that follows the count. A null pointer is refused (see the
/// module documentation).
fn read_pointers(cx: &ParseCx, chunk: ChunkSlice) -> Result<Vec<usize>> {
    let mut c = cx.cursor_at(chunk.start);
    let count = c.read_u32()? as usize;
    count
        .checked_mul(4)
        .and_then(|n| n.checked_add(chunk.start + 4))
        .filter(|&e| e <= chunk.end)
        .ok_or_else(|| {
            parse_err(format!(
                "entry count {count} does not fit the {}-byte chunk",
                chunk.len()
            ))
        })?;
    let mut ptrs = Vec::with_capacity(count);
    for i in 0..count {
        let p = c.read_u32()?;
        if p == 0 {
            return Err(Error::Unsupported {
                chunk: "CODE",
                message: format!(
                    "null entry pointer in slot {i}: UndertaleModTool reads it (UndertaleLists.cs:508-521) \
                     but its writer dereferences every entry to write blobs (UndertaleLists.cs:441-444), \
                     so no source establishes the written layout"
                ),
            });
        }
        ptrs.push(p as usize);
    }
    Ok(ptrs)
}

/// The fields of a bytecode 15+ entry header as stored.
struct RawHeader {
    name: u32,
    length: u32,
    locals_count: u16,
    args_word: u16,
    offset: u32,
    /// Absolute address of the blob (`field position + relative address`).
    blob: usize,
}

fn read_raw_header(cx: &ParseCx, ptr: usize) -> Result<RawHeader> {
    let mut c = cx.cursor_at(ptr);
    let name = c.read_u32()?;
    let length = c.read_u32()?;
    let locals_count = c.read_u16()?;
    let args_word = c.read_u16()?;
    // `UndertaleCode.Unserialize`: relative to the position of the field itself
    // (UndertaleCode.cs:1667-1668); `Serialize` writes `blob - Position` before the field
    // (UndertaleCode.cs:1622-1623).
    let field_at = c.position();
    let rel = c.read_i32()?;
    let offset = c.read_u32()?;
    let blob = i64::try_from(field_at)
        .ok()
        .and_then(|f| f.checked_add(i64::from(rel)))
        .and_then(|b| usize::try_from(b).ok())
        .ok_or_else(|| {
            parse_err(format!(
                "entry at {ptr:#x}: bytecode address (relative {rel}) is out of range"
            ))
        })?;
    Ok(RawHeader {
        name,
        length,
        locals_count,
        args_word,
        offset,
        blob,
    })
}

fn blob_bytes<'a>(cx: &ParseCx<'a>, addr: usize, length: u32, what: &str) -> Result<&'a [u8]> {
    addr.checked_add(length as usize)
        .and_then(|end| cx.file().get(addr..end))
        .ok_or_else(|| {
            parse_err(format!(
                "{what}: bytecode {addr:#x}..+{length} lies outside the file"
            ))
        })
}

fn require_zero_tail(cx: &ParseCx, from: usize, to: usize) -> Result<()> {
    let tail = cx.file().get(from..to).ok_or_else(|| {
        parse_err(format!(
            "chunk content {from:#x}..{to:#x} lies outside the file"
        ))
    })?;
    match tail.iter().position(|&b| b != 0) {
        None => Ok(()),
        Some(i) => Err(parse_err(format!(
            "non-zero byte {:#04x} at {:#x}, past the last entry at {from:#x}: \
             no field of UndertaleCode accounts for it",
            tail[i],
            from + i
        ))),
    }
}

impl ChunkData for Code {
    const MAGIC: [u8; 4] = *b"CODE";

    fn parse(cx: &ParseCx, chunk: ChunkSlice) -> Result<Self> {
        let layout = layout(cx.version())?;
        // UndertaleChunkCODE.UnserializeChunk, UndertaleChunks.cs:1706-1710.
        if chunk.is_empty() {
            return Ok(Self { entries: None });
        }
        let ptrs = read_pointers(cx, chunk)?;
        let table_end = chunk.start + 4 + 4 * ptrs.len();
        let (entries, entries_end) = match layout {
            Layout::Inline => parse_inline(cx, &ptrs, table_end)?,
            Layout::Blobs => parse_blobs(cx, &ptrs, table_end)?,
        };
        require_zero_tail(cx, entries_end, chunk.end)?;
        Ok(Self {
            entries: Some(entries),
        })
    }

    fn serialize(&self, w: &mut ChunkWriter) -> Result<()> {
        let layout = layout(w.version())?;
        // UndertaleChunkCODE.SerializeChunk, UndertaleChunks.cs:1699-1701.
        let Some(entries) = &self.entries else {
            return Ok(());
        };
        let count = u32::try_from(entries.len())
            .map_err(|_| parse_err("entry count does not fit in u32".into()))?;
        w.write_u32(count);
        let slots = w.reserve_slots(entries.len());
        match layout {
            Layout::Inline => {
                for (i, e) in entries.iter().enumerate() {
                    if e.header.is_some() {
                        return Err(parse_err(format!(
                            "entry {i} has bytecode 15+ header fields, but the file is bytecode {}",
                            w.version().bytecode
                        )));
                    }
                    let CodeBody::Root(bytes) = &e.body else {
                        return Err(parse_err(format!(
                            "entry {i} is a child entry, which bytecode {} has no blobs for",
                            w.version().bytecode
                        )));
                    };
                    w.begin_object(slots, i)?;
                    w.write_string(e.name);
                    w.write_u32(len_u32(bytes.len(), i)?);
                    w.define_blob(i as u32, bytes.len())?;
                    w.write_bytes(bytes);
                }
            }
            Layout::Blobs => {
                // Blobs first, in entry order (UndertaleLists.cs:434-450).
                let mut blob_of = Vec::with_capacity(entries.len());
                let mut current: Option<(u32, u32)> = None;
                for (i, e) in entries.iter().enumerate() {
                    if e.header.is_none() {
                        return Err(parse_err(format!(
                            "entry {i} lacks the bytecode 15+ header fields the file needs"
                        )));
                    }
                    match &e.body {
                        CodeBody::Root(bytes) => {
                            let at = w.abs_pos()?;
                            let len = len_u32(bytes.len(), i)?;
                            w.define_blob(i as u32, bytes.len())?;
                            w.write_bytes(bytes);
                            current = Some((at, len));
                        }
                        CodeBody::Child => match current {
                            Some((_, 0)) | None => {
                                return Err(parse_err(format!(
                                    "child entry {i} has no non-empty root entry before it to share a blob with"
                                )));
                            }
                            Some(_) => {}
                        },
                    }
                    blob_of.push(current.expect("set by a root or rejected above"));
                }
                // Then the entries (UndertaleLists.cs:452-487).
                for (i, e) in entries.iter().enumerate() {
                    let header = e.header.expect("checked above");
                    let (blob, length) = blob_of[i];
                    if header.args_count & 0x8000 != 0 {
                        return Err(parse_err(format!(
                            "entry {i}: args_count {:#x} has bit 15 set, which is the weird_local_flag bit",
                            header.args_count
                        )));
                    }
                    w.begin_object(slots, i)?;
                    w.write_string(e.name);
                    w.write_u32(length);
                    w.write_u16(header.locals_count);
                    w.write_u16(
                        header.args_count | if header.weird_local_flag { 0x8000 } else { 0 },
                    );
                    // `blob - Position` where Position is the address of this field.
                    let rel = i64::from(blob) - i64::from(w.abs_pos()?);
                    w.write_i32(i32::try_from(rel).map_err(|_| {
                        parse_err(format!(
                            "entry {i}: bytecode address {rel} does not fit in i32"
                        ))
                    })?);
                    w.write_u32(header.offset);
                }
            }
        }
        Ok(())
    }

    fn detect_version(cx: &ParseCx, chunk: ChunkSlice) -> Result<()> {
        // UndertaleChunkCODE.UnserializeObjectCount, UndertaleChunks.cs:1716-1721.
        if chunk.is_empty() {
            return Ok(());
        }
        let bc14 = cx.version().bytecode.0 <= 14;
        let mut c = cx.cursor_at(chunk.start);
        let count = c.read_u32()? as usize;
        let mut ptrs = Vec::new();
        for _ in 0..count {
            let p = c.read_u32()?;
            if p == 0 {
                // UndertaleLists.cs:599-621 (count pass).
                cx.note_removed_object()?;
                continue;
            }
            ptrs.push(p as usize);
        }
        let roots: Vec<(usize, u32)> = root_blobs(cx, &ptrs, bc14)?.into_iter().flatten().collect();
        for &(addr, len) in &roots {
            scan_instructions(cx, addr, len, bc14, Pass::Count)?;
        }
        for &(addr, len) in &roots {
            scan_instructions(cx, addr, len, bc14, Pass::Real)?;
        }
        Ok(())
    }
}

/// Per entry, the blob (absolute address, length) whose instructions the entry owns: `Some`
/// for a root entry with a nonzero length, `None` for a child and for an empty entry, which
/// contribute no instructions. Bytecode 14 stores each entry's bytes inline, after its
/// name and length (UndertaleCode.cs:1711-1735); later versions follow the blob address of
/// the entry header, and an entry whose blob address was already seen is a child
/// (UndertaleCode.cs:1736-1767).
fn root_blobs(cx: &ParseCx, ptrs: &[usize], bc14: bool) -> Result<Vec<Option<(usize, u32)>>> {
    let mut roots = Vec::with_capacity(ptrs.len());
    let mut seen = HashSet::new();
    for &p in ptrs {
        let (addr, length) = if bc14 {
            let mut hc = cx.cursor_at(p + 4);
            (p + 8, hc.read_u32()?)
        } else {
            let h = read_raw_header(cx, p)?;
            (h.blob, h.length)
        };
        roots.push(if length == 0 || !(bc14 || seen.insert(addr)) {
            None
        } else {
            Some((addr, length))
        });
    }
    Ok(roots)
}

/// Append the address of every instruction of the blob `[addr, addr + length)`, read as
/// UMT's real pass reads them (UndertaleCode.cs:649-822).
fn instruction_starts(
    cx: &ParseCx,
    addr: usize,
    length: u32,
    bc14: bool,
    out: &mut Vec<u32>,
) -> Result<()> {
    let end = addr
        .checked_add(length as usize)
        .ok_or_else(|| parse_err("bytecode range overflows".into()))?;
    let mut at = addr;
    while at < end {
        out.push(
            u32::try_from(at)
                .map_err(|_| parse_err(format!("file offset {at:#x} does not fit in u32")))?,
        );
        at = read_instruction(cx.file(), at, bc14, Pass::Real)?.end;
    }
    Ok(())
}

fn len_u32(len: usize, entry: usize) -> Result<u32> {
    u32::try_from(len).map_err(|_| {
        parse_err(format!(
            "entry {entry}: bytecode length {len} does not fit in u32"
        ))
    })
}

/// Bytecode 14: `u32 name, u32 length, bytes[length]` after the pointer list.
fn parse_inline(cx: &ParseCx, ptrs: &[usize], table_end: usize) -> Result<(Vec<CodeEntry>, usize)> {
    let mut expected = table_end;
    let mut entries = Vec::with_capacity(ptrs.len());
    for (i, &p) in ptrs.iter().enumerate() {
        if p != expected {
            return Err(parse_err(format!(
                "entry {i} is at {p:#x}, but entries are written one after the other (UndertaleCode.cs:1601-1614), \
                 so it should be at {expected:#x}"
            )));
        }
        let mut c = cx.cursor_at(p);
        let name = cx.string(c.read_u32()?)?;
        let length = c.read_u32()?;
        let bytes = blob_bytes(cx, p + 8, length, &format!("entry {i}"))?;
        expected = p + 8 + length as usize;
        entries.push(CodeEntry {
            name,
            header: None,
            body: CodeBody::Root(bytes.to_vec()),
        });
    }
    Ok((entries, expected))
}

/// Bytecode 15+: classify entries into roots and children and require the layout the
/// writer produces (blobs consecutive after the pointer list, entries consecutive after
/// the blobs).
fn parse_blobs(cx: &ParseCx, ptrs: &[usize], table_end: usize) -> Result<(Vec<CodeEntry>, usize)> {
    let mut entries = Vec::with_capacity(ptrs.len());
    let mut headers = Vec::with_capacity(ptrs.len());
    // Blob address -> exists, for roots with a nonzero length (UndertaleCode.cs:1670-1703).
    let mut roots: HashSet<usize> = HashSet::new();
    // (address, length) of the nearest preceding root.
    let mut last_root: Option<(usize, u32)> = None;
    let mut blob_cursor = table_end;
    for (i, &p) in ptrs.iter().enumerate() {
        let h = read_raw_header(cx, p)?;
        let name = cx.string(h.name)?;
        let body = if h.length > 0 && roots.contains(&h.blob) {
            match last_root {
                Some((addr, len)) if addr == h.blob && len == h.length => CodeBody::Child,
                Some((addr, len)) => {
                    return Err(parse_err(format!(
                        "entry {i} shares the blob at {:#x} (length {}), but the nearest root entry's blob is {addr:#x} (length {len}); \
                         UMT's writer gives a child the blob of the nearest preceding root (UndertaleCode.cs:1568-1573)",
                        h.blob, h.length
                    )));
                }
                None => unreachable!("roots is non-empty only after a root was seen"),
            }
        } else {
            if h.blob != blob_cursor {
                return Err(parse_err(format!(
                    "entry {i}: blob at {:#x}, but root blobs are consecutive from the pointer list's end (UndertaleLists.cs:434-450), \
                     so it should be at {blob_cursor:#x}",
                    h.blob
                )));
            }
            let bytes = blob_bytes(cx, h.blob, h.length, &format!("entry {i}"))?;
            blob_cursor += h.length as usize;
            if h.length > 0 {
                roots.insert(h.blob);
            }
            last_root = Some((h.blob, h.length));
            CodeBody::Root(bytes.to_vec())
        };
        let header = CodeHeader {
            locals_count: h.locals_count,
            args_count: h.args_word & 0x7FFF,
            weird_local_flag: h.args_word & 0x8000 != 0,
            offset: h.offset,
        };
        headers.push(p);
        entries.push(CodeEntry {
            name,
            header: Some(header),
            body,
        });
    }
    for (i, &p) in headers.iter().enumerate() {
        let want = blob_cursor + ENTRY_HEADER_LEN * i;
        if p != want {
            return Err(parse_err(format!(
                "entry {i} is at {p:#x}, but entries are consecutive after the blobs (UndertaleLists.cs:452-487), \
                 so it should be at {want:#x}"
            )));
        }
    }
    Ok((entries, blob_cursor + ENTRY_HEADER_LEN * ptrs.len()))
}

/// Which UMT pass an instruction scan reproduces. The two passes read instruction
/// sizes with slightly different type masks, see [`read_instruction`].
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Pass {
    /// `UndertaleInstruction.UnserializeChildObjectCount` (UndertaleCode.cs:825-921).
    Count,
    /// `UndertaleInstruction.Unserialize` (UndertaleCode.cs:649-822).
    Real,
}

/// Instruction formats (`UndertaleInstruction.GetInstructionType`, UndertaleCode.cs:82-113).
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Format {
    Single,
    Double,
    Comparison,
    Goto,
    Pop,
    Push,
    Call,
    Break,
}

const OP_DUP: u8 = 0x86;

pub(crate) fn format_of(kind: u8) -> Result<Format> {
    Ok(match kind {
        0x11 | 0x12 | 0x86 | 0x9C | 0x9D | 0x9E | 0x99 => Format::Single,
        0x07..=0x10 | 0x13 | 0x14 => Format::Double,
        0x15 => Format::Comparison,
        0xB6 | 0xB7 | 0xB8 | 0xBA | 0xBB => Format::Goto,
        0x45 => Format::Pop,
        0xC0 | 0xC1 | 0xC2 | 0xC3 | 0x84 => Format::Push,
        0xD9 => Format::Call,
        0xFF => Format::Break,
        other => {
            return Err(parse_err(format!(
                "unknown opcode {other:#04x} (UndertaleInstruction.GetInstructionType, UndertaleCode.cs:112)"
            )));
        }
    })
}

/// `UndertaleInstruction.ConvertOldKindToNewKind` (UndertaleCode.cs:119-153): bytecode
/// 14 opcodes to modern ones.
fn convert_old_kind(kind: u8) -> u8 {
    match kind {
        0x03 => 0x07,
        0x04 => 0x08,
        0x05 => 0x09,
        0x06 => 0x0A,
        0x07 => 0x0B,
        0x08 => 0x0C,
        0x09 => 0x0D,
        0x0A => 0x0E,
        0x0B => 0x0F,
        0x0C => 0x10,
        0x0D => 0x11,
        0x0E => 0x12,
        0x0F => 0x13,
        0x10 => 0x14,
        0x11 | 0x12 | 0x13 | 0x14 | 0x16 => 0x15,
        0x41 => 0x45,
        0x82 => 0x86,
        0xB7 => 0xB6,
        0xB8 => 0xB7,
        0xB9 => 0xB8,
        0xBB => 0xBA,
        0x9D => 0x9C,
        0x9E => 0x9D,
        0x9F => 0x9E,
        0xBC => 0xBB,
        0xDA => 0xD9,
        other => other,
    }
}

const TYPE_DOUBLE: u8 = 0;
const TYPE_FLOAT: u8 = 1;
const TYPE_BOOL: u8 = 4;
pub(crate) const TYPE_INT32: u8 = 2;
const TYPE_INT64: u8 = 3;
pub(crate) const TYPE_VARIABLE: u8 = 5;
const TYPE_STRING: u8 = 6;
pub(crate) const TYPE_INT16: u8 = 0x0F;

/// What a scan needs to know about one instruction.
pub(crate) struct Instruction {
    /// The opcode, after conversion from bytecode 14 if needed.
    pub(crate) kind: u8,
    pub(crate) word: u32,
    /// The Int32 argument of a `break`.
    pub(crate) int_argument: Option<i32>,
    /// Address of the next instruction.
    pub(crate) end: usize,
}

fn word_at(file: &[u8], at: usize) -> Result<u32> {
    at.checked_add(4)
        .and_then(|end| file.get(at..end))
        .map(|b| u32::from_le_bytes(b.try_into().expect("four bytes")))
        .ok_or(Error::UnexpectedEof {
            offset: at,
            need: 4,
            have: file.len().saturating_sub(at),
        })
}

/// Read one instruction as UMT does in `pass`. The real pass types `push` and `break`
/// by the whole third byte (`(DataType)b2`, UndertaleCode.cs:745, 784), the count pass
/// by its low nibble (UndertaleCode.cs:869, 899); `pop` uses the low nibble in both.
pub(crate) fn read_instruction(
    file: &[u8],
    at: usize,
    bc14: bool,
    pass: Pass,
) -> Result<Instruction> {
    let word = word_at(file, at)?;
    let raw_kind = (word >> 24) as u8;
    let kind = if bc14 {
        convert_old_kind(raw_kind)
    } else {
        raw_kind
    };
    let b2 = ((word >> 16) & 0xFF) as u8;
    let typed = |b2: u8| match pass {
        Pass::Real => b2,
        Pass::Count => b2 & 0x0F,
    };
    let mut end = at + 4;
    let mut int_argument = None;
    match format_of(kind)? {
        Format::Single | Format::Double | Format::Comparison | Format::Goto => {}
        Format::Pop => {
            if b2 & 0x0F != TYPE_INT16 {
                end += 4;
            }
        }
        Format::Push => {
            // Like `bytecode::decode` and `encode`, refuse every push on whose operand size
            // UMT's reader and its writer and size disagree (an unknown
            // nibble, bits outside the low nibble) instead of silently following the reader.
            let opcode = Opcode::from_u8(kind)
                .ok_or_else(|| parse_err(format!("push opcode {kind:#04x} is unknown")))?;
            refuse_push_without_agreed_size(
                opcode,
                DataType::from_u8(b2 & 0x0F),
                DataType::from_u8(b2 >> 4),
                "CODE",
                Some(at),
            )?;
            match typed(b2) {
                TYPE_DOUBLE | TYPE_INT64 => end += 8,
                TYPE_INT32 | TYPE_VARIABLE | TYPE_STRING | TYPE_FLOAT | TYPE_BOOL => end += 4,
                _ => {}
            }
        }
        Format::Call => end += 4,
        Format::Break => {
            if typed(b2) == TYPE_INT32 {
                int_argument = Some(word_at(file, end)? as i32);
                end += 4;
            }
        }
    }
    Ok(Instruction {
        kind,
        word,
        int_argument,
        end,
    })
}

/// Walk the instructions of the blob `[addr, addr + length)` and run `pass`'s probes.
/// Like UMT, the last instruction may extend past the end of the range
/// (UndertaleCode.cs:1696-1699, 1755-1759: the loop condition is on the start address).
fn scan_instructions(cx: &ParseCx, addr: usize, length: u32, bc14: bool, pass: Pass) -> Result<()> {
    let end = addr
        .checked_add(length as usize)
        .ok_or_else(|| parse_err("bytecode range overflows".into()))?;
    let mut at = addr;
    while at < end {
        let ins = read_instruction(cx.file(), at, bc14, pass)?;
        probe(cx, &ins, pass)?;
        at = ins.end;
    }
    Ok(())
}

fn probe(cx: &ParseCx, ins: &Instruction, pass: Pass) -> Result<()> {
    let b2 = ((ins.word >> 16) & 0xFF) as u8;
    match pass {
        Pass::Count => {
            if format_of(ins.kind)? == Format::Break && ins.int_argument.is_some() {
                // UndertaleCode.cs:904-909.
                if !cx.version().is_at_least(2023, 8, 0, 0) {
                    cx.set_gms2_version(2023, 8, 0, 0)?;
                }
            }
        }
        Pass::Real => {
            match format_of(ins.kind)? {
                Format::Single => {
                    // UndertaleCode.cs:709-716.
                    if ins.kind == OP_DUP
                        && b2 & 0x0F == TYPE_INT16
                        && !cx.version().is_at_least(2024, 14, 4, 0)
                    {
                        cx.set_gms2_version(2024, 14, 4, 0)?;
                    }
                }
                Format::Break => {
                    if let Some(arg) = ins.int_argument {
                        // UndertaleCode.cs:791-802.
                        if !cx.version().is_at_least(2023, 8, 0, 0) {
                            cx.set_gms2_version(2023, 8, 0, 0)?;
                        }
                        if !cx.version().is_at_least(2024, 4, 0, 0)
                            && is_asset_type_2024_4(cx, arg & 0xFF_FFFF, arg >> 24)?
                        {
                            cx.set_gms2_version(2024, 4, 0, 0)?;
                        }
                    }
                    // UndertaleCode.cs:811-815: `chknullish`.
                    let signal = (ins.word & 0xFFFF) as u16 as i16;
                    if signal == -10 && !cx.version().is_at_least(2, 3, 7, 0) {
                        cx.set_gms2_version(2, 3, 7, 0)?;
                    }
                }
                _ => {}
            }
        }
    }
    Ok(())
}

/// `CheckIfAssetTypeIs2024_4` (UndertaleCode.cs:1367-1397): whether the (id, type) pair
/// of a `break`'s argument can only occur with 2024.4's new asset ids.
///
/// The counts are `data.Backgrounds.Count` etc. *as they stand when CODE is read in
/// UMT's real pass*: a list chunk that precedes CODE in the file has been read, one that
/// follows it has not (its list is empty), and a missing chunk makes the property null
/// (a `NullReferenceException` in UMT, an error here).
fn is_asset_type_2024_4(cx: &ParseCx, resource_id: i32, resource_type: i32) -> Result<bool> {
    let count = |magic: &[u8; 4]| -> Result<i64> { list_len_at_code_read(cx, magic) };
    Ok(match resource_type {
        4 => i64::from(resource_id) >= count(b"BGND")?,
        5 => i64::from(resource_id) >= count(b"PATH")?,
        6 => i64::from(resource_id) >= count(b"SCPT")?,
        7 => i64::from(resource_id) >= count(b"FONT")?,
        8 => i64::from(resource_id) >= count(b"TMLN")?,
        9 => true,
        10 => i64::from(resource_id) >= count(b"SHDR")?,
        11 => i64::from(resource_id) >= count(b"SEQN")?,
        13 => i64::from(resource_id) >= count(b"PSYS")?,
        _ => false,
    })
}

/// `IList.Count` of the chunk's list when UMT's real pass reaches CODE (see
/// [`is_asset_type_2024_4`]).
fn list_len_at_code_read(cx: &ParseCx, magic: &[u8; 4]) -> Result<i64> {
    let chunks = cx.index().chunks();
    let position = |m: &[u8; 4]| chunks.iter().position(|c| &c.magic == m);
    let Some(target) = position(magic) else {
        return Err(parse_err(format!(
            "the asset check of a `break` argument reads the {} list, which this file has no chunk for \
             (UndertaleModTool dereferences a null list there, UndertaleCode.cs:1367-1397)",
            String::from_utf8_lossy(magic)
        )));
    };
    let code = position(b"CODE").ok_or(Error::ChunkNotFound { magic: *b"CODE" })?;
    if target > code {
        return Ok(0);
    }
    let slice = cx.chunk(magic).expect("position found it");
    let mut c = cx.cursor_at(slice.start);
    // SEQN (UndertaleChunks.cs:2476-2534) and PSYS (:2823-2867) put an align-to-4 padding
    // and a version word of 1 before the list; SEQN may be empty. BGND is an
    // `UndertaleAlignUpdatedListChunk` that drops zero pointers before 2024.11
    // (UndertaleChunkTypes.cs:290-326). The others read `u32 count` first.
    match magic {
        b"SEQN" | b"PSYS" => {
            if slice.is_empty() {
                return Ok(0);
            }
            while !c.position().is_multiple_of(4) {
                c.read_u8()?;
            }
            let version = c.read_u32()?;
            if version != 1 {
                return Err(parse_err(format!(
                    "{} version word is {version}, UndertaleModTool expects 1",
                    String::from_utf8_lossy(magic)
                )));
            }
            Ok(i64::from(c.read_u32()?))
        }
        b"BGND" => {
            let count = c.read_u32()?;
            if cx.version().is_at_least(2024, 11, 0, 0) {
                return Ok(i64::from(count));
            }
            let mut present = 0;
            for _ in 0..count {
                if c.read_u32()? != 0 {
                    present += 1;
                }
            }
            Ok(present)
        }
        _ => Ok(i64::from(c.read_u32()?)),
    }
}

/// `UndertaleChunkCODE.CodeCount` as the count pass sets it (UndertaleChunks.cs:1688-1737):
/// the entry count, or -1 for a zero-length chunk. `None` when the file has no CODE
/// chunk (UMT's `FORM.CODE` is null).
pub(crate) fn code_count(cx: &ParseCx) -> Result<Option<i64>> {
    let Some(slice) = cx.chunk(b"CODE") else {
        return Ok(None);
    };
    if slice.is_empty() {
        return Ok(Some(-1));
    }
    let mut c = cx.cursor_at(slice.start);
    Ok(Some(i64::from(c.read_u32()?)))
}
