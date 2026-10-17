//! FEDS chunk: filter effects (GameMaker 2.3.6+).
//!
//! Layout: `UndertaleChunkFEDS` (UndertaleChunks.cs:2588-2637) over
//! `UndertaleListChunk<UndertaleFilterEffect>`: zero padding to a multiple of 4
//! (absolute), the `u32` version 1, then an `UndertalePointerList`
//! (UndertaleLists.cs:422-490 write, 493-585 read) of 8-byte objects
//! (Models/UndertaleFilterEffect.cs:25-36).

use crate::chunk::{ChunkData, ChunkSlice};
use crate::context::ParseCx;
use crate::error::Result;
use crate::layout::{expect_padding, pointer_table, read_gms2_list_header, require_gms2};
use crate::string_table::StringRef;
use crate::writer::ChunkWriter;

/// Where UndertaleModTool refuses FEDS outside GameMaker 2.
const REQUIRE_GMS2: &str = "UndertaleChunks.cs:2593, :2606, :2622";

/// A filter effect (`UndertaleFilterEffect`, Models/UndertaleFilterEffect.cs).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FilterEffect {
    /// `Name` (Models/UndertaleFilterEffect.cs:17, :27, :34).
    pub name: Option<StringRef>,
    /// `Value` (Models/UndertaleFilterEffect.cs:22, :28, :35). UMT documents it
    /// only as "TODO: fill this out please".
    pub value: Option<StringRef>,
}

/// Parsed FEDS chunk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Feds {
    /// The filter effect slots in pointer-list order. `None` is a removed slot
    /// (zero pointer, 2024.11+).
    pub effects: Vec<Option<FilterEffect>>,
}

impl ChunkData for Feds {
    const MAGIC: [u8; 4] = *b"FEDS";

    fn parse(cx: &ParseCx, chunk: ChunkSlice) -> Result<Self> {
        let mut c = cx.cursor_at(chunk.start);
        read_gms2_list_header(cx, &mut c, chunk, "FEDS", REQUIRE_GMS2)?;
        let pointers = pointer_table(&mut c, chunk, "FEDS")?;
        let mut effects = Vec::with_capacity(pointers.len());
        for ptr in pointers {
            effects.push(match ptr {
                None => None,
                Some(p) => {
                    c.expect_object_at(p, "FEDS")?;
                    Some(FilterEffect {
                        name: cx.read_opt_string(&mut c)?,
                        value: cx.read_opt_string(&mut c)?,
                    })
                }
            });
        }
        expect_padding(cx, &c, chunk, "FEDS")?;
        Ok(Self { effects })
    }

    fn serialize(&self, w: &mut ChunkWriter) -> Result<()> {
        require_gms2(w.version(), "FEDS", REQUIRE_GMS2)?;
        // UndertaleChunks.cs:2592-2602.
        w.align(4);
        w.write_u32(1);
        w.write_pointer_list(self.effects.len(), |w, i| match &self.effects[i] {
            None => Ok(false),
            Some(e) => {
                w.write_opt_string(e.name);
                w.write_opt_string(e.value);
                Ok(true)
            }
        })
    }

    /// Count pass (UndertaleChunks.cs:2621-2636): the GMS2 requirement, padding and
    /// version check, then the null-pointer scan of
    /// `UndertalePointerList.UnserializeChildObjectCount` (UndertaleLists.cs:597-632;
    /// `UndertaleFilterEffect` has a static size, so nothing else is walked). FEDS
    /// has no version probe of its own.
    fn detect_version(cx: &ParseCx, chunk: ChunkSlice) -> Result<()> {
        let mut c = cx.cursor_at(chunk.start);
        read_gms2_list_header(cx, &mut c, chunk, "FEDS", REQUIRE_GMS2)?;
        cx.scan_pointer_list(&mut c)?;
        Ok(())
    }
}
