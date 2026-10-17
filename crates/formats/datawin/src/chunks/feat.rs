//! FEAT chunk: feature flags (GameMaker 2022.8+).
//!
//! Layout: `UndertaleChunkFEAT : UndertaleSingleChunk<UndertaleFeatureFlags>`
//! (`UndertaleChunks.cs:2640-2681`): zero padding to a 4-byte boundary, then
//! `UndertaleFeatureFlags.Serialize` / `Unserialize`
//! (`Models/UndertaleFeatureFlags.cs:18-29`): a simple string list
//! (`UndertaleSimpleListString`, `UndertaleLists.cs:208-262`).

use crate::chunk::{ChunkData, ChunkSlice};
use crate::chunks::dafl::{chunk_cursor, expect_padding};
use crate::context::ParseCx;
use crate::error::{Error, Result};
use crate::string_table::StringRef;
use crate::writer::ChunkWriter;

/// Parsed FEAT chunk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Feat {
    /// `List` (`UndertaleFeatureFlags.cs:14`): the feature flag names.
    pub flags: Vec<StringRef>,
}

fn require_gms2(is_gms2: bool) -> Result<()> {
    if is_gms2 {
        return Ok(());
    }
    Err(Error::Unsupported {
        chunk: "FEAT",
        message: "UndertaleModTool refuses a FEAT chunk in a file that is not GameMaker 2 \
                  (UndertaleChunks.cs:2646-2647, :2657-2658)"
            .into(),
    })
}

impl ChunkData for Feat {
    const MAGIC: [u8; 4] = *b"FEAT";

    fn parse(cx: &ParseCx, chunk: ChunkSlice) -> Result<Self> {
        require_gms2(cx.version().is_gms2())?;
        let mut c = chunk_cursor(cx, chunk)?;
        while !c.position().is_multiple_of(4) {
            if c.read_u8()? != 0 {
                return Err(Error::Parse {
                    context: "FEAT",
                    message: "non-zero padding byte (\"Padding error!\", UndertaleChunks.cs:2663)"
                        .into(),
                });
            }
        }
        let count = c.read_u32()?;
        let mut flags = Vec::new();
        for _ in 0..count {
            flags.push(cx.string(c.read_u32()?)?);
        }
        expect_padding(cx, &c, chunk, "FEAT")?;
        Ok(Self { flags })
    }

    fn serialize(&self, w: &mut ChunkWriter) -> Result<()> {
        require_gms2(w.version().is_gms2())?;
        w.align(4);
        let count = u32::try_from(self.flags.len()).map_err(|_| Error::Parse {
            context: "FEAT",
            message: "flag count does not fit in u32".into(),
        })?;
        w.write_u32(count);
        for &f in &self.flags {
            w.write_string(f);
        }
        Ok(())
    }
}
