//! STRG chunk: the string table.
//!
//! Layout: `UndertaleChunkSTRG` (UndertaleChunks.cs:1961-1983) over
//! `UndertaleAlignUpdatedListChunk` (UndertaleChunkTypes.cs:257-356) with
//! `UndertaleString` (Models/UndertaleString.cs:36-43, a GM string: u32 length,
//! bytes, NUL).
//!
//! UndertaleModTool citations in this crate refer to commit
//! f43e12c445c37d50dc6244caa12ccab232983f3f of UnderminersTeam/UndertaleModTool.

use crate::chunk::{ChunkData, ChunkSlice};
use crate::context::ParseCx;
use crate::cursor::Cursor;
use crate::error::{Error, Result};
use crate::string_table::StringRef;
use crate::writer::ChunkWriter;

/// Parsed STRG chunk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Strg {
    /// The strings, in table order. A [`StringRef`] is an index into this list.
    pub strings: Vec<String>,
    /// Whether each string is preceded by zero padding to a 4-byte boundary.
    /// `Align` in `UndertaleAlignUpdatedListChunk`: true unless some pointer in
    /// the file is not 4-aligned (UndertaleChunkTypes.cs:297).
    pub aligned: bool,
}

impl Strg {
    /// An empty, aligned table.
    pub fn new() -> Self {
        Self {
            strings: Vec::new(),
            aligned: true,
        }
    }

    /// Append `s` and return its reference. Does not deduplicate.
    pub fn push(&mut self, s: impl Into<String>) -> StringRef {
        let index = u32::try_from(self.strings.len()).expect("string count fits in u32");
        self.strings.push(s.into());
        StringRef(index)
    }

    /// Return the reference of an existing equal string, or append it.
    pub fn intern(&mut self, s: &str) -> StringRef {
        match self.strings.iter().position(|x| x == s) {
            Some(i) => StringRef(i as u32),
            None => self.push(s),
        }
    }

    /// The string at `r`.
    pub fn get(&self, r: StringRef) -> Result<&str> {
        self.strings
            .get(r.index())
            .map(String::as_str)
            .ok_or_else(|| Error::Parse {
                context: "STRG",
                message: format!(
                    "string index {} out of range (count={})",
                    r.0,
                    self.strings.len()
                ),
            })
    }

    /// Number of strings.
    pub fn len(&self) -> usize {
        self.strings.len()
    }

    /// Whether the table is empty.
    pub fn is_empty(&self) -> bool {
        self.strings.is_empty()
    }
}

impl Default for Strg {
    fn default() -> Self {
        Self::new()
    }
}

impl ChunkData for Strg {
    const MAGIC: [u8; 4] = *b"STRG";

    fn parse(cx: &ParseCx, chunk: ChunkSlice) -> Result<Self> {
        let mut c = Cursor::new(cx.file());
        c.seek(chunk.start);
        let count = c.read_u32()? as usize;
        let mut ptrs = Vec::with_capacity(count);
        let mut aligned = true;
        for _ in 0..count {
            let p = c.read_u32()?;
            if p == 0 {
                return Err(Error::Unsupported {
                    chunk: "STRG",
                    message: "null string slot: UndertaleModTool reads it as a removed object \
                              (2024.11+, UndertaleChunkTypes.cs:300-305), but a string \
                              reference to it could not be represented and no corpus file has one"
                        .into(),
                });
            }
            aligned &= p % 4 == 0;
            ptrs.push(p as usize);
        }
        let mut strings = Vec::with_capacity(count);
        for p in ptrs {
            c.seek(p);
            strings.push(c.read_gm_string()?);
        }
        Ok(Self { strings, aligned })
    }

    fn serialize(&self, w: &mut ChunkWriter) -> Result<()> {
        let count = u32::try_from(self.strings.len()).map_err(|_| Error::Parse {
            context: "STRG",
            message: "string count does not fit in u32".into(),
        })?;
        w.write_u32(count);
        let slots = w.reserve_slots(self.strings.len());
        for (i, s) in self.strings.iter().enumerate() {
            if self.aligned {
                w.align(4);
            }
            w.begin_object(slots, i)?;
            w.write_gm_string(s)?;
        }
        // UndertaleChunkSTRG.SerializeChunk: pad to 0x80 (UndertaleChunks.cs:1967-1972).
        w.align(0x80);
        Ok(())
    }
}
