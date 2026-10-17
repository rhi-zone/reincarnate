//! Parse context: the whole file, the chunk index, the format version, and the
//! pointer-to-index tables that turn absolute file offsets into typed references.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use crate::chunk::ChunkSlice;
use crate::chunks::code::{CodeRef, CodeSpace};
use crate::cursor::Cursor;
use crate::error::{Error, Result, Site};
use crate::reader::ChunkIndex;
use crate::string_table::StringRef;
use crate::version::{Branch, FormatVersion, RuntimeVersion};

/// Absolute pointer -> slot index, shared between users of the same table.
type PointerMap = Rc<HashMap<u32, u32>>;

/// Everything a chunk parser can see.
pub struct ParseCx<'a> {
    file: &'a [u8],
    index: &'a ChunkIndex,
    version: Cell<FormatVersion>,
    /// STRG entry pointer (absolute offset of the length prefix) -> string index.
    strings: RefCell<Option<PointerMap>>,
    /// Per list chunk: object pointer -> slot index in the chunk's pointer list.
    lists: RefCell<HashMap<[u8; 4], PointerMap>>,
    /// The CODE entries' instruction addresses, built on first use.
    code: RefCell<Option<Rc<CodeSpace>>>,
}

impl<'a> ParseCx<'a> {
    pub fn new(file: &'a [u8], index: &'a ChunkIndex, version: FormatVersion) -> Self {
        Self {
            file,
            index,
            version: Cell::new(version),
            strings: RefCell::new(None),
            lists: RefCell::new(HashMap::new()),
            code: RefCell::new(None),
        }
    }

    /// The whole file (all pointers are absolute offsets into it).
    pub fn file(&self) -> &'a [u8] {
        self.file
    }

    pub fn index(&self) -> &'a ChunkIndex {
        self.index
    }

    pub fn version(&self) -> FormatVersion {
        self.version.get()
    }

    /// Replace the version (used by [`crate::detect`] while probing).
    pub fn set_version(&self, v: FormatVersion) {
        self.version.set(v);
    }

    /// A cursor over the whole file, positioned at absolute offset `at`.
    pub fn cursor_at(&self, at: usize) -> Cursor<'a> {
        let mut c = Cursor::new(self.file);
        c.seek(at);
        c
    }

    /// A cursor over the whole file that cannot read past the end of `chunk`,
    /// positioned at the chunk's first content byte. Offsets stay absolute.
    pub fn chunk_cursor(&self, chunk: ChunkSlice) -> Result<Cursor<'a>> {
        let bounded = self.file.get(..chunk.end).ok_or(Error::UnexpectedEof {
            offset: chunk.start,
            need: chunk.len(),
            have: self.file.len().saturating_sub(chunk.start),
        })?;
        let mut c = Cursor::new(bounded);
        c.seek(chunk.start);
        Ok(c)
    }

    /// `UndertaleData.SetGMS2Version(major, minor, release, build)`
    /// (UndertaleData.cs:532-546): replace the runtime version unconditionally
    /// (callers guard with `is_at_least`, as UndertaleModTool does) and leave the
    /// branch alone; see [`ParseCx::set_lts`]. Like UndertaleModTool
    /// (`VerifyMajorGMS2Version`, UndertaleData.cs:506-512) it refuses a major
    /// version that is not a GameMaker 2 (or later) one.
    pub fn set_gms2_version(&self, major: u32, minor: u32, release: u32, build: u32) -> Result<()> {
        if ![2, 2022, 2023, 2024, 2026].contains(&major) {
            return Err(Error::Parse {
                context: "version detection",
                message: format!(
                    "attempted to set a version of GameMaker {major} with SetGMS2Version"
                ),
            });
        }
        let mut v = self.version();
        v.runtime = RuntimeVersion::new(major, minor, release, build);
        self.set_version(v);
        Ok(())
    }

    /// `UndertaleData.SetLTS` (UndertaleData.cs:551-555): move the branch between
    /// the 2022 LTS and the post-2022 releases.
    pub fn set_lts(&self, lts: bool) {
        let mut v = self.version();
        v.branch = if lts {
            Branch::Lts2022
        } else {
            Branch::Post2022
        };
        self.set_version(v);
    }

    /// What every site in UndertaleModTool that meets a removed (null) object
    /// does (UndertaleLists.cs:508-520, :601-619; UndertaleIO.cs:126-140): for a
    /// GameMaker 2 file below 2024.11, `SetGMS2Version(2024, 11)`. (On a
    /// pre-GameMaker 2 file UndertaleModTool only warns and keeps the null.)
    pub fn note_removed_object(&self) -> Result<()> {
        let v = self.version();
        if v.is_gms2() && !v.is_at_least(2024, 11, 0, 0) {
            self.set_gms2_version(2024, 11, 0, 0)?;
        }
        Ok(())
    }

    /// The scan at the head of `UndertalePointerList.UnserializeChildObjectCount`
    /// (UndertaleLists.cs:588-632): read the count and the pointers, noting each
    /// null one as a removed object ([`ParseCx::note_removed_object`]). Returns the
    /// non-null pointers. The cursor is left after the pointer array.
    pub fn scan_pointer_list(&self, c: &mut Cursor) -> Result<Vec<u32>> {
        let count = c.read_count(4, Site::new("version probe", "pointer list"))?;
        let mut out = Vec::with_capacity(count);
        for _ in 0..count {
            match c.read_u32()? {
                0 => self.note_removed_object()?,
                p => out.push(p),
            }
        }
        Ok(out)
    }

    /// The check of `UndertaleResourceById.PostUnserialize` (UndertaleIO.cs:111-139)
    /// for a reference to id `id` into the list chunk `magic`: a reference to a
    /// removed (null) slot is a removed object ([`ParseCx::note_removed_object`]).
    /// An id that is negative, out of range, or whose chunk is absent refers to
    /// nothing; so does the id of the built-in sound group while AGRP is empty
    /// (UndertaleIO.cs:116-120).
    pub fn check_reference_to_removed(&self, magic: &[u8; 4], id: i32) -> Result<()> {
        // `FindListChunk` is null when the file has no such chunk.
        let Some(slice) = self.chunk(magic) else {
            return Ok(());
        };
        let count = if slice.len() < 4 {
            0
        } else {
            self.cursor_at(slice.start).read_u32()? as usize
        };
        if magic == b"AGRP" && count == 0 && id == self.version().builtin_sound_group_id() {
            return Ok(());
        }
        let Ok(index) = usize::try_from(id) else {
            return Ok(());
        };
        if index >= count {
            // UMT submits a warning and leaves the reference unresolved.
            return Ok(());
        }
        let mut c = self.cursor_at(slice.start + 4 + 4 * index);
        if c.read_u32()? == 0 {
            self.note_removed_object()?;
        }
        Ok(())
    }

    /// Read a string reference that must not be null from `c` (see [`ParseCx::string`]).
    pub fn read_string(&self, c: &mut Cursor) -> Result<StringRef> {
        self.string(c.read_u32()?)
    }

    /// Read a string reference from `c` where 0 is "no string" (see [`ParseCx::opt_string`]).
    pub fn read_opt_string(&self, c: &mut Cursor) -> Result<Option<StringRef>> {
        self.opt_string(c.read_u32()?)
    }

    /// An `UndertaleSimpleListString` (UndertaleLists.cs:208-262): `u32 count`,
    /// then one string pointer each, none of them null.
    pub fn read_string_list(
        &self,
        c: &mut Cursor,
        site: impl Into<Site>,
    ) -> Result<Vec<StringRef>> {
        let count = c.read_count(4, site)?;
        let mut out = Vec::with_capacity(count);
        for _ in 0..count {
            out.push(self.read_string(c)?);
        }
        Ok(out)
    }

    /// Like [`ParseCx::read_string_list`], but a null pointer is `None`.
    pub fn read_opt_string_list(
        &self,
        c: &mut Cursor,
        site: impl Into<Site>,
    ) -> Result<Vec<Option<StringRef>>> {
        let count = c.read_count(4, site)?;
        let mut out = Vec::with_capacity(count);
        for _ in 0..count {
            out.push(self.read_opt_string(c)?);
        }
        Ok(out)
    }

    /// The content range of the chunk `magic`, if the file has it.
    pub fn chunk(&self, magic: &[u8; 4]) -> Option<ChunkSlice> {
        self.index.find(magic).map(|e| ChunkSlice {
            start: e.data_offset(),
            end: e.data_offset() + e.size,
        })
    }

    /// Whether the file has a chunk `magic`.
    pub fn has_chunk(&self, magic: &[u8; 4]) -> bool {
        self.index.find(magic).is_some()
    }

    /// Resolve an inline string reference (absolute offset of the character
    /// data, as stored in every chunk except STRG's own list) to a string index.
    /// A null pointer or one that does not land on a STRG entry is an error.
    pub fn string(&self, ptr: u32) -> Result<StringRef> {
        self.opt_string(ptr)?.ok_or_else(|| Error::Parse {
            context: "string reference",
            message: "null string pointer where a string is required".into(),
        })
    }

    /// Like [`ParseCx::string`], but 0 is `None`.
    pub fn opt_string(&self, ptr: u32) -> Result<Option<StringRef>> {
        if ptr == 0 {
            return Ok(None);
        }
        let map = self.string_map()?;
        ptr.checked_sub(4)
            .and_then(|p| map.get(&p))
            .map(|&i| Some(StringRef(i)))
            .ok_or_else(|| Error::Parse {
                context: "string reference",
                message: format!("pointer {ptr:#x} is not the character data of a STRG entry"),
            })
    }

    fn string_map(&self) -> Result<PointerMap> {
        if let Some(m) = self.strings.borrow().as_ref() {
            return Ok(m.clone());
        }
        let slice = self
            .chunk(b"STRG")
            .ok_or(Error::ChunkNotFound { magic: *b"STRG" })?;
        let m = Rc::new(self.pointer_map(slice)?);
        *self.strings.borrow_mut() = Some(m.clone());
        Ok(m)
    }

    /// Resolve a pointer to an object of the list chunk `magic` (the chunk
    /// starts with `u32 count, count x u32 pointer`) to its slot index.
    pub fn object_index(&self, magic: &[u8; 4], ptr: u32) -> Result<u32> {
        self.opt_object_index(magic, ptr)?
            .ok_or_else(|| Error::Parse {
                context: "object reference",
                message: format!(
                    "null pointer where an object of {} is required",
                    String::from_utf8_lossy(magic)
                ),
            })
    }

    /// Like [`ParseCx::object_index`], but 0 is `None`.
    pub fn opt_object_index(&self, magic: &[u8; 4], ptr: u32) -> Result<Option<u32>> {
        if ptr == 0 {
            return Ok(None);
        }
        let map = {
            let cached = self.lists.borrow().get(magic).cloned();
            match cached {
                Some(m) => m,
                None => {
                    let slice = self
                        .chunk(magic)
                        .ok_or(Error::ChunkNotFound { magic: *magic })?;
                    let m = Rc::new(self.pointer_map(slice)?);
                    self.lists.borrow_mut().insert(*magic, m.clone());
                    m
                }
            }
        };
        map.get(&ptr)
            .copied()
            .map(Some)
            .ok_or_else(|| Error::Parse {
                context: "object reference",
                message: format!(
                    "pointer {ptr:#x} is not an object of {}",
                    String::from_utf8_lossy(magic)
                ),
            })
    }

    /// Inverse of [`ParseCx::string`]: the file offset of the character data of
    /// string `r` as this file stores it.
    pub fn string_address(&self, r: StringRef) -> Result<u32> {
        Ok(self.object_address(b"STRG", r.0)? + 4)
    }

    /// Inverse of [`ParseCx::object_index`]: the pointer stored in slot `index`
    /// of the list chunk `magic`.
    pub fn object_address(&self, magic: &[u8; 4], index: u32) -> Result<u32> {
        let slice = self
            .chunk(magic)
            .ok_or(Error::ChunkNotFound { magic: *magic })?;
        let mut c = self.cursor_at(slice.start);
        let count = c.read_u32()?;
        if index >= count {
            return Err(Error::Parse {
                context: "object reference",
                message: format!(
                    "slot {index} out of range (count={count}) in {}",
                    String::from_utf8_lossy(magic)
                ),
            });
        }
        c.skip(4 * index as usize)?;
        c.read_u32()
    }

    /// Resolve an absolute file offset to the instruction of a CODE entry that starts
    /// there. An address that does not start an instruction of a root entry is an error.
    pub fn code_ref(&self, addr: u32) -> Result<CodeRef> {
        self.code_space()?.locate(addr)
    }

    /// Inverse of [`ParseCx::code_ref`]: the file offset of `r` as this file stores it.
    pub fn code_address(&self, r: CodeRef) -> Result<u32> {
        self.code_space()?.address(r)
    }

    /// The file offset of byte `offset` of blob `index` of the chunk `magic` (the
    /// inverse of what [`crate::writer::ChunkWriter::define_blob`] registers). Only CODE
    /// has blobs.
    pub fn blob_address(&self, magic: &[u8; 4], index: u32, offset: u32) -> Result<u32> {
        if magic != b"CODE" {
            return Err(Error::Parse {
                context: "blob reference",
                message: format!("chunk {} has no blobs", String::from_utf8_lossy(magic)),
            });
        }
        self.code_address(CodeRef {
            entry: index,
            offset,
        })
    }

    fn code_space(&self) -> Result<Rc<CodeSpace>> {
        if let Some(s) = self.code.borrow().as_ref() {
            return Ok(s.clone());
        }
        let s = Rc::new(CodeSpace::build(self)?);
        *self.code.borrow_mut() = Some(s.clone());
        Ok(s)
    }

    fn pointer_map(&self, slice: ChunkSlice) -> Result<HashMap<u32, u32>> {
        let mut c = self.cursor_at(slice.start);
        let count = c.read_u32()?;
        let mut m = HashMap::with_capacity(count as usize);
        for i in 0..count {
            let p = c.read_u32()?;
            if p != 0 {
                m.insert(p, i);
            }
        }
        Ok(m)
    }
}
