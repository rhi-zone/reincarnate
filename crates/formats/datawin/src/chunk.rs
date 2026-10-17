//! The contract every typed chunk implements.

use crate::context::ParseCx;
use crate::error::Result;
use crate::writer::ChunkWriter;

/// Absolute byte range of a chunk's content (after the 8-byte header) within the
/// file. `end` includes any trailing alignment padding the chunk carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChunkSlice {
    pub start: usize,
    pub end: usize,
}

impl ChunkSlice {
    pub fn len(&self) -> usize {
        self.end - self.start
    }

    pub fn is_empty(&self) -> bool {
        self.start == self.end
    }
}

/// A typed chunk: parse from file bytes, serialize back.
///
/// Contract (checked by the corpus tests): for every file the crate accepts,
/// `serialize(parse(chunk))` yields exactly the chunk's content bytes, minus the
/// trailing alignment padding that [`crate::form::Form`] re-adds.
///
/// Parsers must not skip fields: every byte of the chunk is either a field of
/// the typed value, derivable from it (counts, pointers, padding), or an error.
/// A layout that no source establishes for `cx.version()` returns
/// [`crate::Error::Unsupported`]; it is never guessed.
pub trait ChunkData: Sized {
    /// The chunk's 4-byte magic.
    const MAGIC: [u8; 4];

    /// Parse the chunk. `cx` gives the whole file, the detected format version,
    /// and the pointer-to-index tables; `chunk` is the content range.
    fn parse(cx: &ParseCx, chunk: ChunkSlice) -> Result<Self>;

    /// Write the chunk content. The writer knows the chunk's absolute base
    /// offset and the format version.
    fn serialize(&self, w: &mut ChunkWriter) -> Result<()>;

    /// Version probes for this chunk: the equivalent of the
    /// `CheckFor...`/`SetGMS2Version` logic in UndertaleModTool's chunk and
    /// object code. Called by [`crate::detect`] in file order with the version
    /// detected so far in `cx.version()`; raise it with `cx.set_version`.
    fn detect_version(_cx: &ParseCx, _chunk: ChunkSlice) -> Result<()> {
        Ok(())
    }
}
