//! GLOB chunk: global initialisation scripts.
//!
//! Layout: `UndertaleChunkGLOB : UndertaleSimpleListChunk<UndertaleGlobalInit>`
//! (`UndertaleChunks.cs:878-881`): a `u32` count followed by the entries inline
//! (`UndertaleSimpleList`, `UndertaleLists.cs:81-170`). GMEN (game end) has the same
//! shape and element type ([`crate::chunks::gmen`]).

use crate::chunk::{ChunkData, ChunkSlice};
use crate::chunks::dafl::{chunk_cursor, expect_padding};
use crate::chunks::gen8::{id_refs_removed_object, note_removed_object};
use crate::context::ParseCx;
use crate::cursor::Cursor;
use crate::error::{Error, Result};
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

/// Read a simple list of [`GlobalInit`] (`count`, then one id each), as GLOB and
/// GMEN both do.
pub(crate) fn read_global_inits(c: &mut Cursor) -> Result<Vec<GlobalInit>> {
    let count = c.read_u32()?;
    let mut inits = Vec::new();
    for _ in 0..count {
        let id = c.read_i32()?;
        if id < -1 {
            return Err(Error::Parse {
                context: "GLOB/GMEN",
                message: format!(
                    "invalid code resource id {id} (UndertaleResourceById.UnserializeById, \
                     UndertaleIO.cs:103-109)"
                ),
            });
        }
        inits.push(GlobalInit { code_id: id });
    }
    Ok(inits)
}

/// Write a simple list of [`GlobalInit`].
pub(crate) fn write_global_inits(w: &mut ChunkWriter, inits: &[GlobalInit]) -> Result<()> {
    let count = u32::try_from(inits.len()).map_err(|_| Error::Parse {
        context: "GLOB/GMEN",
        message: "entry count does not fit in u32".into(),
    })?;
    w.write_u32(count);
    for init in inits {
        if init.code_id < -1 {
            return Err(Error::Parse {
                context: "GLOB/GMEN",
                message: format!(
                    "invalid code resource id {} (UndertaleIO.cs:103-109)",
                    init.code_id
                ),
            });
        }
        w.write_i32(init.code_id);
    }
    Ok(())
}

/// The probe of GLOB and GMEN: an entry that references a removed CODE slot
/// proves GameMaker 2024.11 (`UndertaleResourceById.PostUnserialize`,
/// `UndertaleIO.cs:126-140`; real pass).
pub(crate) fn probe_global_inits(cx: &ParseCx, inits: &[GlobalInit]) -> Result<()> {
    for init in inits {
        if id_refs_removed_object(cx, b"CODE", init.code_id)? {
            note_removed_object(cx);
        }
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
        let mut c = chunk_cursor(cx, chunk)?;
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
