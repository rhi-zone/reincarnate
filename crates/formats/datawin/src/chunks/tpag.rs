//! TPAG chunk: texture page items (rectangles on texture pages).
//!
//! Layout: `UndertaleChunkTPAG` (UndertaleChunks.cs:1643-1686) over
//! `UndertaleListChunk` (UndertaleChunkTypes.cs:221-255), i.e. one
//! `UndertalePointerList<UndertaleTexturePageItem>` (UndertaleLists.cs:398-586):
//! `u32 count`, `count x u32 pointer`, then the items back to back. Each item is
//! 22 bytes (`UndertaleTexturePageItem.ChildObjectsSize`,
//! Models/UndertaleTexturePageItem.cs:21, fields at :90-120).
//!
//! UndertaleModTool citations in this crate refer to commit
//! f43e12c445c37d50dc6244caa12ccab232983f3f of UnderminersTeam/UndertaleModTool.

use crate::chunk::{ChunkData, ChunkSlice};
use crate::context::ParseCx;
use crate::error::{Result, Site};
use crate::layout::expect_zero_tail;
use crate::writer::ChunkWriter;

/// A texture page item: a rectangle on a texture page, and where it is drawn
/// inside its bounding box.
///
/// Per the UndertaleModTool model documentation (Models/UndertaleTexturePageItem.cs:12-17):
/// the item renders in a box of `render_width x render_height`; the target
/// rectangle is relative to that box (anything outside is transparent); the
/// source rectangle is the part of the texture page drawn into the target
/// rectangle.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TexturePageItem {
    /// `SourceX`: x on the texture page (UndertaleTexturePageItem.cs:32).
    pub source_x: u16,
    /// `SourceY`: y on the texture page (:37).
    pub source_y: u16,
    /// `SourceWidth`: width on the texture page (:42).
    pub source_width: u16,
    /// `SourceHeight`: height on the texture page (:47).
    pub source_height: u16,
    /// `TargetX`: x inside the bounding rectangle (:52).
    pub target_x: u16,
    /// `TargetY`: y inside the bounding rectangle (:57).
    pub target_y: u16,
    /// `TargetWidth`: width inside the bounding rectangle (:62).
    pub target_width: u16,
    /// `TargetHeight`: height inside the bounding rectangle (:67).
    pub target_height: u16,
    /// `BoundingWidth`: width of the bounding rectangle (:72).
    pub render_width: u16,
    /// `BoundingHeight`: height of the bounding rectangle (:77).
    pub render_height: u16,
    /// Resource id of the texture page in TXTR. The format stores it as a
    /// signed 16-bit value ("This one is special as it uses a short instead of
    /// an int", UndertaleTexturePageItem.cs:119; written as `(short)`, :102).
    pub texture_page_id: i16,
}

/// Parsed TPAG chunk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tpag {
    /// One slot per pointer-list entry, in order. `None` is a null pointer
    /// (an object removed by GameMaker's asset compiler, 2024.11+;
    /// UndertaleLists.cs:508-519). A slot keeps its index so that references
    /// by index from other chunks stay valid.
    pub items: Vec<Option<TexturePageItem>>,
    /// Whether the chunk content is zero-padded to a 4-byte boundary after the
    /// last item (`UndertaleData.IsTPAG4ByteAligned`, UndertaleData.cs:316; set
    /// when the chunk length is a multiple of 4, UndertaleChunks.cs:1661-1664;
    /// written as padding at UndertaleChunks.cs:1651-1656, "padding present in
    /// ARM platforms apparently").
    pub padded_to_4: bool,
}

impl Tpag {
    /// Size of one item in bytes (`ChildObjectsSize`, UndertaleTexturePageItem.cs:21).
    pub const ITEM_SIZE: usize = 22;
}

impl ChunkData for Tpag {
    const MAGIC: [u8; 4] = *b"TPAG";

    fn parse(cx: &ParseCx, chunk: ChunkSlice) -> Result<Self> {
        let mut c = cx.cursor_at(chunk.start);
        let pointers = c.read_nullable_pointer_list("TPAG")?;
        let mut items = Vec::with_capacity(pointers.len());
        for (i, ptr) in pointers.into_iter().enumerate() {
            let Some(ptr) = ptr else {
                items.push(None);
                continue;
            };
            c.expect_object_at(ptr, Site::new("TPAG", "TPAG object").at(i))?;
            items.push(Some(TexturePageItem {
                source_x: c.read_u16()?,
                source_y: c.read_u16()?,
                source_width: c.read_u16()?,
                source_height: c.read_u16()?,
                target_x: c.read_u16()?,
                target_y: c.read_u16()?,
                target_width: c.read_u16()?,
                target_height: c.read_u16()?,
                render_width: c.read_u16()?,
                render_height: c.read_u16()?,
                texture_page_id: c.read_i16()?,
            }));
        }
        expect_zero_tail(cx, &c, chunk, "TPAG")?;
        Ok(Self {
            items,
            padded_to_4: chunk.len().is_multiple_of(4),
        })
    }

    fn serialize(&self, w: &mut ChunkWriter) -> Result<()> {
        w.write_pointer_list(self.items.len(), |w, i| {
            let Some(item) = &self.items[i] else {
                return Ok(false);
            };
            w.write_u16(item.source_x);
            w.write_u16(item.source_y);
            w.write_u16(item.source_width);
            w.write_u16(item.source_height);
            w.write_u16(item.target_x);
            w.write_u16(item.target_y);
            w.write_u16(item.target_width);
            w.write_u16(item.target_height);
            w.write_u16(item.render_width);
            w.write_u16(item.render_height);
            w.write_i16(item.texture_page_id);
            Ok(true)
        })?;
        if self.padded_to_4 {
            w.align(4);
        }
        Ok(())
    }

    fn detect_version(cx: &ParseCx, chunk: ChunkSlice) -> Result<()> {
        // TPAG items have a static size, so UndertalePointerList counts them
        // without visiting them (UndertaleLists.cs:633-646); only the pointer
        // array is inspected (count pass, UndertaleLists.cs:597-623).
        let mut c = cx.cursor_at(chunk.start);
        cx.scan_pointer_list(&mut c).map(|_| ())
    }
}
