//! GLOB chunk: global initialisation scripts.
//!
//! Layout: `UndertaleChunkGLOB : UndertaleSimpleListChunk<UndertaleGlobalInit>`
//! (`UndertaleChunks.cs:878-881`): a `u32` count followed by the entries inline
//! (`UndertaleSimpleList`, `UndertaleLists.cs:81-170`). GMEN (game end) has the same
//! shape and element type ([`crate::chunks::gmen`]).

use crate::chunk::{ChunkData, ChunkSlice};
use crate::context::ParseCx;
use crate::cursor::Cursor;
use crate::error::{Result, Site};
use crate::layout::{expect_padding, read_simple_list};
use crate::writer::ChunkWriter;

/// A global initialisation entry (`UndertaleGlobalInit`,
/// `Models/UndertaleGlobalInit.cs`): one reference to a CODE entry, stored as
/// the entry's id.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GlobalInit {
    /// The code entry's index in CODE, or -1 for none
    /// (`UndertaleResourceById<UndertaleCode, UndertaleChunkCODE>`,
    /// `UndertaleIO.cs:26-175`; `UndertaleGlobalInit.Unserialize`,
    /// `UndertaleGlobalInit.cs:31-36`). Values below -1 are refused when read.
    pub code_id: i32,
}

/// The site of a code id in GLOB and GMEN.
const CODE_ID: Site = Site::new("GLOB/GMEN", "code");

/// Read a simple list of [`GlobalInit`] (`count`, then one id each), as GLOB and
/// GMEN both do.
pub(crate) fn read_global_inits(c: &mut Cursor) -> Result<Vec<GlobalInit>> {
    read_simple_list(c, 4, Site::new("GLOB/GMEN", "global init list"), |c| {
        Ok(GlobalInit {
            code_id: c.read_resource_id(CODE_ID)?,
        })
    })
}

/// Write a simple list of [`GlobalInit`].
pub(crate) fn write_global_inits(w: &mut ChunkWriter, inits: &[GlobalInit]) -> Result<()> {
    w.write_simple_list(inits, |w, init| w.write_resource_id(init.code_id, CODE_ID))
}

/// The probe of GLOB and GMEN: an entry that references a removed CODE slot
/// proves GameMaker 2024.11 (`UndertaleResourceById.PostUnserialize`,
/// `UndertaleIO.cs:126-140`; real pass).
pub(crate) fn probe_global_inits(cx: &ParseCx, inits: &[GlobalInit]) -> Result<()> {
    for init in inits {
        cx.check_reference_to_removed(b"CODE", init.code_id)?;
    }
    Ok(())
}

/// Parsed GLOB chunk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Glob {
    /// The entries (`UndertaleSimpleListChunk.List`, `UndertaleChunkTypes.cs:358-378`).
    pub inits: Vec<GlobalInit>,
}

impl ChunkData for Glob {
    const MAGIC: [u8; 4] = *b"GLOB";

    fn parse(cx: &ParseCx, chunk: ChunkSlice) -> Result<Self> {
        let mut c = cx.chunk_cursor(chunk)?;
        let inits = read_global_inits(&mut c)?;
        expect_padding(cx, &c, chunk, "GLOB")?;
        Ok(Self { inits })
    }

    fn serialize(&self, w: &mut ChunkWriter) -> Result<()> {
        write_global_inits(w, &self.inits)
    }

    fn detect_version(cx: &ParseCx, chunk: ChunkSlice) -> Result<()> {
        probe_global_inits(cx, &Self::parse(cx, chunk)?.inits)
    }
}
