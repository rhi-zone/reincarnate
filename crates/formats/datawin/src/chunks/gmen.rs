//! GMEN chunk: game-end scripts.
//!
//! Layout: `UndertaleChunkGMEN : UndertaleSimpleListChunk<UndertaleGlobalInit>`
//! (`UndertaleChunks.cs:883-886`), the same element type and shape as GLOB
//! ([`crate::chunks::glob`]): a `u32` count followed by one code id per entry.

use crate::chunk::{ChunkData, ChunkSlice};
use crate::chunks::dafl::{chunk_cursor, expect_padding};
use crate::chunks::glob::{probe_global_inits, read_global_inits, write_global_inits, GlobalInit};
use crate::context::ParseCx;
use crate::error::Result;
use crate::writer::ChunkWriter;

/// Parsed GMEN chunk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gmen {
    /// The entries (`UndertaleSimpleListChunk.List`, `UndertaleChunkTypes.cs:358-378`).
    pub inits: Vec<GlobalInit>,
}

impl ChunkData for Gmen {
    const MAGIC: [u8; 4] = *b"GMEN";

    fn parse(cx: &ParseCx, chunk: ChunkSlice) -> Result<Self> {
        let mut c = chunk_cursor(cx, chunk)?;
        let inits = read_global_inits(&mut c)?;
        expect_padding(cx, &c, chunk, "GMEN")?;
        Ok(Self { inits })
    }

    fn serialize(&self, w: &mut ChunkWriter) -> Result<()> {
        write_global_inits(w, &self.inits)
    }

    fn detect_version(cx: &ParseCx, chunk: ChunkSlice) -> Result<()> {
        probe_global_inits(cx, &Self::parse(cx, chunk)?.inits)
    }
}
