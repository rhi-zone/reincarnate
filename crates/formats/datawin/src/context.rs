//! Parse context: the whole file, the chunk index, the format version, and the
//! pointer-to-index tables that turn absolute file offsets into typed references.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

use crate::chunk::ChunkSlice;
use crate::chunks::code::{CodeRef, CodeSpace};
use crate::cursor::Cursor;
use crate::error::{Error, Result};
use crate::reader::ChunkIndex;
use crate::string_table::StringRef;
use crate::version::FormatVersion;

/// Object pointer -> slot index of a pointer list.
type PointerMap = Rc<HashMap<u32, u32>>;

/// Everything a chunk parser can see.
pub struct ParseCx<'a> {
    file: &'a [u8],
    index: &'a ChunkIndex,
    version: Cell<FormatVersion>,
    /// STRG entry pointer (absolute offset of the length prefix) -> string index.
    strings: RefCell<Option<Rc<HashMap<u32, u32>>>>,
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

    fn string_map(&self) -> Result<Rc<HashMap<u32, u32>>> {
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
