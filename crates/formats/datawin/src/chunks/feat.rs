//! FEAT chunk: feature flags (GameMaker 2022.8+).
//!
//! Layout: `UndertaleChunkFEAT : UndertaleSingleChunk<UndertaleFeatureFlags>`
//! (`UndertaleChunks.cs:2640-2681`): zero padding to a 4-byte boundary, then
//! `UndertaleFeatureFlags.Serialize` / `Unserialize`
//! (`Models/UndertaleFeatureFlags.cs:18-29`): a simple string list
//! (`UndertaleSimpleListString`, `UndertaleLists.cs:208-262`).

use crate::chunk::{ChunkData, ChunkSlice};
use crate::context::ParseCx;
use crate::error::Result;
use crate::layout::{expect_padding, require_gms2};
use crate::string_table::StringRef;
use crate::writer::ChunkWriter;

/// Parsed FEAT chunk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Feat {
    /// `List` (`UndertaleFeatureFlags.cs:14`): the feature flag names.
    pub flags: Vec<StringRef>,
}

/// Where UndertaleModTool refuses FEAT outside GameMaker 2.
const REQUIRE_GMS2: &str = "UndertaleChunks.cs:2646-2647, :2657-2658";

impl ChunkData for Feat {
    const MAGIC: [u8; 4] = *b"FEAT";

    fn parse(cx: &ParseCx, chunk: ChunkSlice) -> Result<Self> {
        require_gms2(cx.version(), "FEAT", REQUIRE_GMS2)?;
        let mut c = cx.chunk_cursor(chunk)?;
        c.skip_zero_padding(4, "FEAT")?;
        let flags = cx.read_string_list(&mut c, "FEAT")?;
        expect_padding(cx, &c, chunk, "FEAT")?;
        Ok(Self { flags })
    }

    fn serialize(&self, w: &mut ChunkWriter) -> Result<()> {
        require_gms2(w.version(), "FEAT", REQUIRE_GMS2)?;
        w.align(4);
        w.write_string_list(&self.flags, "FEAT")
    }
}
