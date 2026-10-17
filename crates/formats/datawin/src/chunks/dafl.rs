//! DAFL chunk (data files): empty.
//!
//! `UndertaleChunkDAFL : UndertaleEmptyChunk` (`UndertaleChunks.cs:1638-1641`).
//! `UndertaleEmptyChunk` reads and writes no content at all
//! (`UndertaleChunkTypes.cs:380-390`). Whatever bytes the file has in the chunk
//! are therefore the chunk alignment padding that `UndertaleChunk.Serialize`
//! appends and counts in the size field (`UndertaleChunkTypes.cs:31-47`): a
//! size-0 chunk (GMS1, or the last chunk) and a zero-padded one (GMS2) are the
//! same value.

use crate::chunk::{ChunkData, ChunkSlice};
use crate::context::ParseCx;
use crate::error::Result;
use crate::layout::expect_padding;
use crate::writer::ChunkWriter;

/// Parsed DAFL chunk: carries no data.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Dafl;

impl ChunkData for Dafl {
    const MAGIC: [u8; 4] = *b"DAFL";

    fn parse(cx: &ParseCx, chunk: ChunkSlice) -> Result<Self> {
        let c = cx.chunk_cursor(chunk)?;
        expect_padding(cx, &c, chunk, "DAFL")?;
        Ok(Self)
    }

    fn serialize(&self, _w: &mut ChunkWriter) -> Result<()> {
        Ok(())
    }
}
