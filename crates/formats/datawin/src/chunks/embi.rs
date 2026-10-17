//! EMBI chunk: embedded images (GameMaker Studio 2 only).
//!
//! Layout: `UndertaleChunkEMBI` (UndertaleChunks.cs:2243-2274) over
//! `UndertaleSimpleListChunk` (UndertaleChunkTypes.cs:358-378): `u32 version`
//! (always 1, "Apparently hardcoded 1", UndertaleChunks.cs:2251), then an
//! `UndertaleSimpleList<UndertaleEmbeddedImage>` (UndertaleLists.cs:81-147):
//! `u32 count` followed by the entries, each 8 bytes
//! (`UndertaleEmbeddedImage.ChildObjectsSize`, Models/UndertaleEmbeddedImage.cs:28):
//! a string pointer and a TPAG item pointer (:41-52).

use crate::chunk::{ChunkData, ChunkSlice};
use crate::context::ParseCx;
use crate::error::Result;
use crate::layout::{expect_version_1, expect_zero_tail, require_gms2};
use crate::string_table::StringRef;
use crate::writer::ChunkWriter;

/// One embedded image (`UndertaleEmbeddedImage`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct EmbeddedImage {
    /// `Name` (Models/UndertaleEmbeddedImage.cs:33).
    pub name: StringRef,
    /// `TextureEntry`: index of the TPAG item, or `None` for a null pointer
    /// (:38).
    pub texture: Option<u32>,
}

/// Parsed EMBI chunk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Embi {
    /// The images, in order.
    pub images: Vec<EmbeddedImage>,
}

/// EMBI exists only in GMS2 files; UndertaleModTool throws
/// `InvalidOperationException` otherwise.
const REQUIRE_GMS2: &str = "UndertaleChunks.cs:2249-2250, :2257-2258";

impl ChunkData for Embi {
    const MAGIC: [u8; 4] = *b"EMBI";

    fn parse(cx: &ParseCx, chunk: ChunkSlice) -> Result<Self> {
        require_gms2(cx.version(), "EMBI", REQUIRE_GMS2)?;
        let mut c = cx.cursor_at(chunk.start);
        expect_version_1(&mut c, "EMBI", "UndertaleChunks.cs:2259-2260")?;
        let count = c.read_count(8, "EMBI")?;
        let mut images = Vec::with_capacity(count);
        for _ in 0..count {
            let name = cx.read_string(&mut c)?;
            let texture = cx.opt_object_index(b"TPAG", c.read_u32()?)?;
            images.push(EmbeddedImage { name, texture });
        }
        expect_zero_tail(cx, &c, chunk, "EMBI")?;
        Ok(Self { images })
    }

    fn serialize(&self, w: &mut ChunkWriter) -> Result<()> {
        require_gms2(w.version(), "EMBI", REQUIRE_GMS2)?;
        w.write_u32(1);
        w.write_count(self.images.len(), "EMBI")?;
        for image in &self.images {
            w.write_string(image.name);
            w.write_opt_object_ref(*b"TPAG", image.texture);
        }
        Ok(())
    }
}
