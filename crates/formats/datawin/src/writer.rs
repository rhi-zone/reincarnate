use std::collections::HashMap;

use crate::chunk::ChunkData;
use crate::chunks::code::CodeRef;
use crate::cursor::{check_resource_id, Writer};
use crate::error::{Error, Result, Site};
use crate::reader::ChunkIndex;
pub use crate::reference_chain::ChainDef;
use crate::string_table::StringRef;
use crate::version::FormatVersion;

/// A chunk to be written, either from raw bytes or serialized data.
pub struct OutputChunk {
    /// 4-byte ASCII magic.
    pub magic: [u8; 4],
    /// Chunk content (without the 8-byte header).
    pub data: Vec<u8>,
}

/// Assemble a FORM file from a list of chunks.
///
/// Returns the complete file bytes including the FORM envelope, or an error if a size does not fit its u32 field.
pub fn assemble_form(chunks: &[OutputChunk]) -> Result<Vec<u8>> {
    let too_large = |what: &str| Error::Parse {
        context: "assemble_form",
        message: format!("{what} does not fit in a u32 size field"),
    };

    // Calculate total FORM content size
    let mut content_size: usize = 0;
    for c in chunks {
        content_size = content_size
            .checked_add(8)
            .and_then(|n| n.checked_add(c.data.len()))
            .ok_or_else(|| too_large("FORM content"))?;
    }
    let form_size = u32::try_from(content_size).map_err(|_| too_large("FORM content"))?;

    let mut w = Writer::with_capacity(8 + content_size);
    w.write_magic(b"FORM");
    w.write_u32(form_size);

    for chunk in chunks {
        let chunk_size = u32::try_from(chunk.data.len()).map_err(|_| too_large("chunk content"))?;
        w.write_magic(&chunk.magic);
        w.write_u32(chunk_size);
        w.write_bytes(&chunk.data);
    }

    Ok(w.into_bytes())
}

/// Extract all chunks from a parsed file as `OutputChunk`s.
///
/// This enables a raw round-trip: read → extract → assemble → identical bytes.
pub fn extract_chunks(index: &ChunkIndex, data: &[u8]) -> Result<Vec<OutputChunk>> {
    index
        .chunks()
        .iter()
        .map(|entry| {
            let start = entry.data_offset();
            let bytes = start
                .checked_add(entry.size)
                .and_then(|end| data.get(start..end))
                .ok_or(Error::UnexpectedEof {
                    offset: start,
                    need: entry.size,
                    have: data.len().saturating_sub(start),
                })?;
            Ok(OutputChunk {
                magic: entry.magic,
                data: bytes.to_vec(),
            })
        })
        .collect()
}

/// What a pointer written by a chunk serializer must end up pointing at. Resolved
/// by [`FormWriter::finish`] once every chunk has a position.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Target {
    /// The character data of a STRG entry (the entry's address + 4).
    String(StringRef),
    /// An object a chunk registered with [`ChunkWriter::define_object`]:
    /// slot `index` of the chunk `chunk`.
    Object { chunk: [u8; 4], index: u32 },
    /// A byte position inside a byte run a chunk registered with
    /// [`ChunkWriter::define_blob`]: blob `index` of the chunk `chunk`, `offset`
    /// bytes in (which must lie inside the blob), plus `addend`.
    ///
    /// The addend is added to the resolved address without being checked against the
    /// blob. It is for pointers that are defined relative to the position they name,
    /// such as FUNC's reference chain head from runtime 2.3 on, which points at the
    /// operand of the instruction, 4 bytes past it.
    Blob {
        chunk: [u8; 4],
        index: u32,
        offset: u32,
        addend: u32,
    },
}

/// A pointer awaiting resolution.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Reloc {
    /// Chunk-relative offset of the u32 to patch.
    pub at: usize,
    pub target: Target,
}

/// A run of reserved u32 slots (see [`ChunkWriter::reserve_slots`]).
#[derive(Debug, Clone, Copy)]
pub struct Slots {
    at: usize,
    len: usize,
}

/// Serializer for one chunk's content.
///
/// All pointers in a data.win are absolute file offsets, so the writer knows the
/// chunk's absolute `base`. A pointer to something inside the same chunk is
/// written directly (reserve slots, then patch them as objects are laid out). A
/// pointer to something in another chunk is recorded as a [`Reloc`] and patched
/// by [`FormWriter`] when the other chunk's position is known. This mirrors
/// UndertaleModTool's writer (`UndertaleIO.cs:819-955`: object pool, pending
/// pointer patches, string patches).
pub struct ChunkWriter {
    magic: [u8; 4],
    base: usize,
    version: FormatVersion,
    w: Writer,
    relocs: Vec<Reloc>,
    defs: Vec<(u32, u32)>,
    blobs: Vec<(u32, BlobDef)>,
    chains: Vec<ChainDef>,
}

/// A byte run registered with [`ChunkWriter::define_blob`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BlobDef {
    /// Absolute file offset of the first byte.
    pub address: u32,
    /// Length in bytes.
    pub len: u32,
}

/// The finished product of a [`ChunkWriter`].
pub struct ChunkOutput {
    pub magic: [u8; 4],
    pub bytes: Vec<u8>,
    pub relocs: Vec<Reloc>,
    /// (object index, absolute address) for every object the chunk defined.
    pub defs: Vec<(u32, u32)>,
    /// (blob index, blob) for every blob the chunk defined.
    pub blobs: Vec<(u32, BlobDef)>,
    /// The reference chains the chunk wrote with [`ChunkWriter::write_reference_chain`].
    pub chains: Vec<ChainDef>,
}

impl ChunkWriter {
    /// `base` is the absolute file offset of the first content byte.
    pub fn new(magic: [u8; 4], base: usize, version: FormatVersion) -> Self {
        Self {
            magic,
            base,
            version,
            w: Writer::new(),
            relocs: Vec::new(),
            defs: Vec::new(),
            blobs: Vec::new(),
            chains: Vec::new(),
        }
    }

    pub fn version(&self) -> FormatVersion {
        self.version
    }

    /// Bytes written so far (chunk-relative position).
    pub fn pos(&self) -> usize {
        self.w.position()
    }

    /// Absolute file offset of the next byte.
    pub fn abs_pos(&self) -> Result<u32> {
        u32::try_from(self.base + self.w.position()).map_err(|_| Error::Parse {
            context: "ChunkWriter",
            message: "file offset does not fit in u32".into(),
        })
    }

    pub fn write_u8(&mut self, v: u8) {
        self.w.write_u8(v);
    }
    pub fn write_u16(&mut self, v: u16) {
        self.w.write_u16(v);
    }
    pub fn write_i16(&mut self, v: i16) {
        self.w.write_bytes(&v.to_le_bytes());
    }
    pub fn write_u32(&mut self, v: u32) {
        self.w.write_u32(v);
    }
    pub fn write_i32(&mut self, v: i32) {
        self.w.write_i32(v);
    }
    pub fn write_u64(&mut self, v: u64) {
        self.w.write_u64(v);
    }
    pub fn write_i64(&mut self, v: i64) {
        self.w.write_bytes(&v.to_le_bytes());
    }
    pub fn write_f32(&mut self, v: f32) {
        self.w.write_f32(v);
    }
    pub fn write_f64(&mut self, v: f64) {
        self.w.write_bytes(&v.to_le_bytes());
    }
    /// A boolean as a u32 0/1 (`UndertaleWriter.Write(bool)`, `UndertaleIO.cs:794-797`).
    pub fn write_bool32(&mut self, v: bool) {
        self.w.write_u32(u32::from(v));
    }
    pub fn write_bytes(&mut self, v: &[u8]) {
        self.w.write_bytes(v);
    }
    pub fn write_magic(&mut self, v: &[u8; 4]) {
        self.w.write_magic(v);
    }
    /// A GM string inline: u32 length, bytes, NUL.
    pub fn write_gm_string(&mut self, s: &str) -> Result<()> {
        self.w.write_gm_string(s)
    }

    /// A string reference: a pointer to the STRG entry's character data.
    pub fn write_string(&mut self, s: StringRef) {
        self.reloc(Target::String(s));
    }

    /// A nullable string reference (0 for `None`).
    pub fn write_opt_string(&mut self, s: Option<StringRef>) {
        match s {
            Some(s) => self.write_string(s),
            None => self.w.write_u32(0),
        }
    }

    /// A pointer to object `index` of another chunk's pointer list.
    pub fn write_object_ref(&mut self, chunk: [u8; 4], index: u32) {
        self.reloc(Target::Object { chunk, index });
    }

    /// A nullable pointer to object `index` of another chunk (0 for `None`).
    pub fn write_opt_object_ref(&mut self, chunk: [u8; 4], index: Option<u32>) {
        match index {
            Some(i) => self.write_object_ref(chunk, i),
            None => self.w.write_u32(0),
        }
    }

    /// A pointer to byte `offset` of blob `index` of another chunk, plus `addend`
    /// (see [`Target::Blob`]).
    pub fn write_blob_ref(&mut self, chunk: [u8; 4], index: u32, offset: u32, addend: u32) {
        self.reloc(Target::Blob {
            chunk,
            index,
            offset,
            addend,
        });
    }

    /// A reference chain's head: the occurrence count and the pointer to the first
    /// instruction (`Occurrences` and `FirstAddress`, UndertaleVariable.cs:51-55,
    /// UndertaleFunction.cs:49-58), or `0` and `-1` for no instructions. `refs` lists
    /// the instructions that mention the owner, in code order; `name_string_id` is what
    /// the last one's operand word holds (see [`ChainDef::name_string_id`]);
    /// `head_addend` is added to the head's address as for
    /// [`ChunkWriter::write_blob_ref`].
    ///
    /// The chain itself, the next-occurrence words in the CODE bytes, is not written
    /// here: [`FormWriter::finish`] recomputes it from `refs`, as UndertaleModTool does
    /// when writing (`SerializeReferenceChain`, UndertaleCode.cs:400-465).
    /// `what` and `index` name the owner in error messages.
    pub fn write_reference_chain(
        &mut self,
        what: &'static str,
        index: usize,
        name_string_id: u32,
        refs: &[CodeRef],
        head_addend: u32,
    ) -> Result<()> {
        let count = u32::try_from(refs.len()).map_err(|_| Error::Parse {
            context: "ChunkWriter",
            message: format!("{what} {index}: occurrence count does not fit in u32"),
        })?;
        self.w.write_u32(count);
        match refs.first() {
            Some(head) => self.write_blob_ref(*b"CODE", head.entry, head.offset, head_addend),
            None => self.w.write_i32(-1),
        }
        self.chains.push(ChainDef {
            what,
            index,
            name_string_id,
            refs: refs.to_vec(),
        });
        Ok(())
    }

    fn reloc(&mut self, target: Target) {
        self.relocs.push(Reloc {
            at: self.w.position(),
            target,
        });
        self.w.write_u32(0);
    }

    /// Reserve `n` consecutive u32 slots (zero-filled) to patch later.
    pub fn reserve_slots(&mut self, n: usize) -> Slots {
        let at = self.w.position();
        for _ in 0..n {
            self.w.write_u32(0);
        }
        Slots { at, len: n }
    }

    /// Patch slot `i` with the absolute address of the next byte.
    pub fn patch_slot_here(&mut self, slots: Slots, i: usize) -> Result<()> {
        let here = self.abs_pos()?;
        self.patch_slot(slots, i, here)
    }

    /// Patch slot `i` with `value`.
    pub fn patch_slot(&mut self, slots: Slots, i: usize, value: u32) -> Result<()> {
        if i >= slots.len {
            return Err(Error::Parse {
                context: "ChunkWriter",
                message: format!("slot {i} out of {}", slots.len),
            });
        }
        self.w.patch_u32(slots.at + 4 * i, value)
    }

    /// Overwrite the u32 at chunk-relative offset `at`.
    pub fn patch_u32(&mut self, at: usize, value: u32) -> Result<()> {
        self.w.patch_u32(at, value)
    }

    /// Start object `i` of a hand-laid list at the next byte: patch its pointer
    /// slot and register it for cross-chunk references. For lists that align or
    /// pad between objects (call after the padding).
    pub fn begin_object(&mut self, slots: Slots, i: usize) -> Result<()> {
        self.patch_slot_here(slots, i)?;
        self.define_object(i as u32)
    }

    /// Register the object at the next byte as slot `index` of this chunk, so
    /// other chunks can point at it with [`ChunkWriter::write_object_ref`].
    pub fn define_object(&mut self, index: u32) -> Result<()> {
        let at = self.abs_pos()?;
        self.defs.push((index, at));
        Ok(())
    }

    /// Register the `len` bytes that start at the next byte as blob `index` of this
    /// chunk, so other chunks can point into them with
    /// [`ChunkWriter::write_blob_ref`]. Blob indices are a namespace of their own,
    /// separate from object slots (a CODE entry's bytes and its header are different
    /// things with the same index). The caller writes the `len` bytes next.
    pub fn define_blob(&mut self, index: u32, len: usize) -> Result<()> {
        let address = self.abs_pos()?;
        let len = u32::try_from(len).map_err(|_| Error::Parse {
            context: "ChunkWriter",
            message: format!("blob {index} length {len} does not fit in u32"),
        })?;
        self.blobs.push((index, BlobDef { address, len }));
        Ok(())
    }

    /// Zero-pad until the absolute position is a multiple of `n`
    /// (`UndertaleWriter.Align`, `UndertaleIO.cs:970-976`).
    pub fn align(&mut self, n: usize) {
        while !(self.base + self.w.position()).is_multiple_of(n) {
            self.w.write_u8(0);
        }
    }

    /// The standard pointer list: u32 count, one pointer slot per entry, then
    /// the present objects in order, each registered with
    /// [`ChunkWriter::define_object`]. `body(w, i)` writes object `i` and returns
    /// `false` if slot `i` is null (nothing written, pointer 0)
    /// (`UndertalePointerList.Serialize`, `UndertaleLists.cs:422-490`).
    pub fn write_pointer_list(
        &mut self,
        count: usize,
        mut body: impl FnMut(&mut Self, usize) -> Result<bool>,
    ) -> Result<()> {
        let n = u32::try_from(count).map_err(|_| Error::Parse {
            context: "ChunkWriter",
            message: "list length does not fit in u32".into(),
        })?;
        self.write_u32(n);
        let slots = self.reserve_slots(count);
        for i in 0..count {
            let here = self.abs_pos()?;
            let before = self.w.position();
            let present = body(self, i)?;
            if present {
                // `body` must not have moved the object start; the pointer is its first byte.
                self.patch_slot(slots, i, here)?;
                self.defs.push((i as u32, here));
            } else if self.w.position() != before {
                return Err(Error::Parse {
                    context: "ChunkWriter",
                    message: format!("null list slot {i} wrote bytes"),
                });
            }
        }
        Ok(())
    }

    /// The head of the GameMaker 2.3+ list chunks: `Align(4)`, then the version
    /// word 1.
    pub fn write_padded_version(&mut self) {
        self.align(4);
        self.write_u32(1);
    }

    /// A list length as a `u32`.
    pub fn write_count(&mut self, len: usize, site: impl Into<Site>) -> Result<()> {
        let n = u32::try_from(len).map_err(|_| {
            site.into()
                .err(format!("list length {len} does not fit in u32"))
        })?;
        self.write_u32(n);
        Ok(())
    }

    /// A list length as an `i32`.
    pub fn write_count_i32(&mut self, len: usize, site: impl Into<Site>) -> Result<()> {
        let n = i32::try_from(len).map_err(|_| {
            site.into()
                .err(format!("list length {len} does not fit in i32"))
        })?;
        self.write_i32(n);
        Ok(())
    }

    /// An `UndertaleSimpleListString` (UndertaleLists.cs:208-262): count, then one
    /// string pointer each.
    pub fn write_string_list(&mut self, list: &[StringRef], site: impl Into<Site>) -> Result<()> {
        self.write_count(list.len(), site)?;
        for &s in list {
            self.write_string(s);
        }
        Ok(())
    }

    /// Like [`ChunkWriter::write_string_list`], but `None` is a null pointer.
    pub fn write_opt_string_list(
        &mut self,
        list: &[Option<StringRef>],
        site: impl Into<Site>,
    ) -> Result<()> {
        self.write_count(list.len(), site)?;
        for &s in list {
            self.write_opt_string(s);
        }
        Ok(())
    }

    /// A resource id (`UndertaleResourceById.Serialize`): -1 is "none", anything
    /// below is invalid (UndertaleIO.cs:103-109), as when reading.
    pub fn write_resource_id(&mut self, id: i32, site: impl Into<Site>) -> Result<()> {
        self.write_i32(check_resource_id(id, site)?);
        Ok(())
    }

    /// A nested `UndertalePointerList` (UndertaleLists.cs:422-490): count, one
    /// pointer slot per element, then the elements back to back. Unlike
    /// [`ChunkWriter::write_pointer_list`] it registers no objects for pointers
    /// from other chunks.
    pub fn write_nested_pointer_list<T>(
        &mut self,
        items: &[T],
        mut f: impl FnMut(&mut Self, &T) -> Result<()>,
    ) -> Result<()> {
        self.write_nested_slots(items.len(), |w, i| {
            f(w, &items[i])?;
            Ok(true)
        })
    }

    /// [`ChunkWriter::write_nested_pointer_list`] over slots that may be removed
    /// objects: `None` is a null pointer and writes nothing.
    pub fn write_nested_nullable_pointer_list<T>(
        &mut self,
        items: &[Option<T>],
        mut f: impl FnMut(&mut Self, &T) -> Result<()>,
    ) -> Result<()> {
        self.write_nested_slots(items.len(), |w, i| match &items[i] {
            Some(item) => {
                f(w, item)?;
                Ok(true)
            }
            None => Ok(false),
        })
    }

    /// The shape of a nested pointer list: `body(w, i)` writes element `i` and
    /// returns `false` if the slot is null (nothing written, pointer 0).
    fn write_nested_slots(
        &mut self,
        count: usize,
        mut body: impl FnMut(&mut Self, usize) -> Result<bool>,
    ) -> Result<()> {
        self.write_count(count, Site::new("ChunkWriter", "pointer list"))?;
        let slots = self.reserve_slots(count);
        for i in 0..count {
            let slot_value = self.abs_pos()?;
            let before = self.w.position();
            if body(self, i)? {
                self.patch_slot(slots, i, slot_value)?;
            } else if self.w.position() != before {
                return Err(Error::Parse {
                    context: "ChunkWriter",
                    message: format!("null list slot {i} wrote bytes"),
                });
            }
        }
        Ok(())
    }

    /// An `UndertaleSimpleList` (UndertaleLists.cs:105-124): count, then the
    /// elements inline.
    pub fn write_simple_list<T>(
        &mut self,
        items: &[T],
        mut f: impl FnMut(&mut Self, &T) -> Result<()>,
    ) -> Result<()> {
        self.write_count(items.len(), Site::new("ChunkWriter", "simple list"))?;
        for item in items {
            f(self, item)?;
        }
        Ok(())
    }

    /// [`ChunkWriter::write_pointer_list`] over slots that may be removed
    /// objects: `None` is a null pointer and writes nothing.
    pub fn write_nullable_pointer_list<T>(
        &mut self,
        items: &[Option<T>],
        mut f: impl FnMut(&mut Self, &T) -> Result<()>,
    ) -> Result<()> {
        self.write_pointer_list(items.len(), |w, i| match &items[i] {
            Some(item) => {
                f(w, item)?;
                Ok(true)
            }
            None => Ok(false),
        })
    }

    pub fn finish(self) -> ChunkOutput {
        ChunkOutput {
            magic: self.magic,
            bytes: self.w.into_bytes(),
            relocs: self.relocs,
            defs: self.defs,
            blobs: self.blobs,
            chains: self.chains,
        }
    }
}

/// Assembles a FORM file from typed chunks: lays chunks out in the order pushed,
/// pads them, resolves every cross-chunk pointer, and recomputes the reference chains of
/// VARI and FUNC in the CODE bytes (see [`crate::reference_chain`]).
///
/// Chunk padding (`UndertaleChunk.Serialize`, `UndertaleChunkTypes.cs:31-47`):
/// when the format pads (GMS2+), every chunk but the last is zero-padded so the
/// next one starts on `alignment` (16 unless the file says otherwise); the
/// padding counts toward the chunk's size field.
pub struct FormWriter {
    version: FormatVersion,
    alignment: usize,
    buf: Writer,
    /// Position of the size field of the last chunk, if its size is still open to padding.
    open_chunk: Option<(usize, usize)>,
    pending: Vec<(usize, Target)>,
    defs: HashMap<([u8; 4], u32), u32>,
    blobs: HashMap<([u8; 4], u32), BlobDef>,
    chains: Vec<ChainDef>,
}

impl FormWriter {
    /// `alignment` is the chunk alignment (1 for none). See
    /// [`FormatVersion::pads_chunks`] for when the format pads.
    pub fn new(version: FormatVersion, alignment: usize) -> Self {
        let mut buf = Writer::new();
        buf.write_magic(b"FORM");
        buf.write_u32(0);
        Self {
            version,
            alignment: alignment.max(1),
            buf,
            open_chunk: None,
            pending: Vec::new(),
            defs: HashMap::new(),
            blobs: HashMap::new(),
            chains: Vec::new(),
        }
    }

    pub fn version(&self) -> FormatVersion {
        self.version
    }

    fn close_open_chunk(&mut self) -> Result<()> {
        if let Some((size_at, content_start)) = self.open_chunk.take() {
            while !self.buf.position().is_multiple_of(self.alignment) {
                self.buf.write_u8(0);
            }
            let len =
                u32::try_from(self.buf.position() - content_start).map_err(|_| Error::Parse {
                    context: "FormWriter",
                    message: "chunk size does not fit in u32".into(),
                })?;
            self.buf.patch_u32(size_at, len)?;
        }
        Ok(())
    }

    /// Serialize `chunk` as the next chunk.
    pub fn push<T: ChunkData>(&mut self, chunk: &T) -> Result<()> {
        self.close_open_chunk()?;
        let content_start = self.buf.position() + 8;
        let mut cw = ChunkWriter::new(T::MAGIC, content_start, self.version);
        chunk.serialize(&mut cw)?;
        let out = cw.finish();
        self.buf.write_magic(&out.magic);
        let size_at = self.buf.position();
        self.buf.write_u32(0);
        self.buf.write_bytes(&out.bytes);
        for r in out.relocs {
            self.pending.push((content_start + r.at, r.target));
        }
        for (index, abs) in out.defs {
            self.defs.insert((out.magic, index), abs);
        }
        for (index, blob) in out.blobs {
            self.blobs.insert((out.magic, index), blob);
        }
        self.chains.extend(out.chains);
        self.open_chunk = Some((size_at, content_start));
        Ok(())
    }

    /// Patch sizes and pointers; return the file bytes. The last chunk is not padded.
    pub fn finish(mut self) -> Result<Vec<u8>> {
        if let Some((size_at, content_start)) = self.open_chunk.take() {
            let len =
                u32::try_from(self.buf.position() - content_start).map_err(|_| Error::Parse {
                    context: "FormWriter",
                    message: "chunk size does not fit in u32".into(),
                })?;
            self.buf.patch_u32(size_at, len)?;
        }
        let unresolved = |t: &Target| Error::Parse {
            context: "FormWriter",
            message: format!("pointer target {t:?} was never defined by any chunk"),
        };
        for (at, target) in std::mem::take(&mut self.pending) {
            let addr = match target {
                Target::String(s) => self
                    .defs
                    .get(&(*b"STRG", s.0))
                    .map(|a| a + 4)
                    .ok_or_else(|| unresolved(&target))?,
                Target::Object { chunk, index } => *self
                    .defs
                    .get(&(chunk, index))
                    .ok_or_else(|| unresolved(&target))?,
                Target::Blob {
                    chunk,
                    index,
                    offset,
                    addend,
                } => {
                    let blob = self
                        .blobs
                        .get(&(chunk, index))
                        .ok_or_else(|| unresolved(&target))?;
                    if offset >= blob.len {
                        return Err(Error::Parse {
                            context: "FormWriter",
                            message: format!(
                                "pointer target {target:?}: offset {offset} is outside the {}-byte blob",
                                blob.len
                            ),
                        });
                    }
                    blob.address
                        .checked_add(offset)
                        .and_then(|a| a.checked_add(addend))
                        .ok_or_else(|| Error::Parse {
                            context: "FormWriter",
                            message: format!("pointer target {target:?} overflows u32"),
                        })?
                }
            };
            self.buf.patch_u32(at, addr)?;
        }
        // The next-occurrence words of the chains, in the CODE bytes laid out above.
        crate::reference_chain::patch(&mut self.buf, self.version, &self.blobs, &self.chains)?;
        let total = self.buf.position();
        let form_size = u32::try_from(total - 8).map_err(|_| Error::Parse {
            context: "FormWriter",
            message: "FORM size does not fit in u32".into(),
        })?;
        self.buf.patch_u32(4, form_size)?;
        Ok(self.buf.into_bytes())
    }
}
