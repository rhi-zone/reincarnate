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
//!
//! This module also hosts the small helpers that every chunk of the graphics
//! group (SPRT, BGND, TPAG, TXTR, TGIN, EMBI, FONT, SHDR) needs and that the
//! shared infrastructure does not offer yet; see each helper's documentation.

use crate::chunk::{ChunkData, ChunkSlice};
use crate::context::ParseCx;
use crate::cursor::Cursor;
use crate::error::{Error, Result};
use crate::version::{Branch, RuntimeVersion};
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
        let pointers = read_pointer_list(cx, &mut c)?;
        let mut items = Vec::with_capacity(pointers.len());
        for (i, ptr) in pointers.into_iter().enumerate() {
            let Some(ptr) = ptr else {
                items.push(None);
                continue;
            };
            expect_object_at(&c, ptr, "TPAG", i)?;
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
        note_null_pointers(cx, &read_pointer_list(cx, &mut c)?)
    }
}

// ---------------------------------------------------------------------------
// Helpers shared by the graphics chunks (SPRT, BGND, TPAG, TXTR, TGIN, EMBI,
// FONT, SHDR). They mirror UndertaleModTool primitives that the shared
// infrastructure does not provide.
// ---------------------------------------------------------------------------

/// A parse error in `context`.
pub(crate) fn parse_error(context: &'static str, message: String) -> Error {
    Error::Parse { context, message }
}

/// Read a boolean stored as a 32-bit 0/1 word; any other value is an error
/// (`UndertaleReader.ReadBoolean`, UndertaleIO.cs:366-375).
pub(crate) fn read_bool32(c: &mut Cursor, context: &'static str) -> Result<bool> {
    match c.read_u32()? {
        0 => Ok(false),
        1 => Ok(true),
        v => Err(parse_error(
            context,
            format!(
                "invalid boolean value {v} at offset {:#x}",
                c.position() - 4
            ),
        )),
    }
}

/// The cursor must stand exactly where pointer `ptr` says object `index` of
/// `chunk` starts. UndertaleModTool reads list objects in order and refuses
/// ("Reading misaligned", UndertaleIO.cs:648-652) when the pointer disagrees.
pub(crate) fn expect_object_at(
    c: &Cursor,
    ptr: u32,
    chunk: &'static str,
    index: usize,
) -> Result<()> {
    if c.position() == ptr as usize {
        Ok(())
    } else {
        Err(parse_error(
            "pointer list",
            format!(
                "{chunk} object {index} is at {ptr:#x} but the preceding data ends at {:#x}",
                c.position()
            ),
        ))
    }
}

/// Everything between the cursor and the end of the chunk must be zero bytes
/// (the chunk-level alignment padding, UndertaleChunkTypes.cs:31-47); anything
/// else is data this parser does not model.
pub(crate) fn expect_zero_tail(
    cx: &ParseCx,
    c: &Cursor,
    chunk: ChunkSlice,
    name: &'static str,
) -> Result<()> {
    let at = c.position();
    if at > chunk.end || chunk.end > cx.file().len() {
        return Err(parse_error(
            "chunk extent",
            format!(
                "{name} content ends at {at:#x}, past the chunk end {:#x}",
                chunk.end
            ),
        ));
    }
    match cx.file()[at..chunk.end].iter().position(|&b| b != 0) {
        None => Ok(()),
        Some(i) => Err(parse_error(
            "chunk extent",
            format!(
                "{name}: unmodelled non-zero byte {:#04x} at {:#x}, after the content that ends at {at:#x}",
                cx.file()[at + i],
                at + i
            ),
        )),
    }
}

/// Skip zero bytes until `c` is at a multiple of `align`
/// (`UndertaleReader.Align`, UndertaleIO.cs:745-754); a non-zero byte is an
/// error ("Invalid alignment padding").
pub(crate) fn skip_alignment(c: &mut Cursor, align: usize, context: &'static str) -> Result<()> {
    while !c.position().is_multiple_of(align) {
        let at = c.position();
        if c.read_u8()? != 0 {
            return Err(parse_error(
                context,
                format!("non-zero alignment padding byte at {at:#x}"),
            ));
        }
    }
    Ok(())
}

/// `UndertaleData.SetGMS2Version` (UndertaleData.cs:532-545): replace the
/// runtime version unconditionally (callers guard with `is_at_least`, as
/// UndertaleModTool does) and, when `lts` is given, the branch (`SetLTS`,
/// UndertaleData.cs:551-555).
pub(crate) fn set_gms2_version(
    cx: &ParseCx,
    (major, minor, release, build): (u32, u32, u32, u32),
    lts: Option<bool>,
) -> Result<()> {
    // VerifyMajorGMS2Version (UndertaleData.cs:506-512).
    if ![2, 2022, 2023, 2024, 2026].contains(&major) {
        return Err(parse_error(
            "version detection",
            format!("attempted to set a version of GameMaker {major} with SetGMS2Version"),
        ));
    }
    let mut v = cx.version();
    v.runtime = RuntimeVersion::new(major, minor, release, build);
    match lts {
        Some(true) => v.branch = Branch::Lts2022,
        Some(false) => v.branch = Branch::Post2022,
        None => {}
    }
    cx.set_version(v);
    Ok(())
}

/// The count-pass rule for pointer lists: a null pointer in a GMS2 file means
/// the file is 2024.11 or newer (`UndertalePointerList.UnserializeChildObjectCount`,
/// UndertaleLists.cs:600-612; the real pass has the same rule, :511-519). On a
/// pre-GMS2 file UndertaleModTool only warns (:613-616) and keeps the null.
pub(crate) fn note_null_pointers(cx: &ParseCx, pointers: &[Option<u32>]) -> Result<()> {
    if pointers.iter().any(Option::is_none)
        && cx.version().is_gms2()
        && !cx.version().is_at_least(2024, 11, 0, 0)
    {
        set_gms2_version(cx, (2024, 11, 0, 0), None)?;
    }
    Ok(())
}

/// A pointer list's count and pointers (0 is `None`), refusing a count that
/// cannot fit in the file instead of allocating for it.
pub(crate) fn read_pointer_list(cx: &ParseCx, c: &mut Cursor) -> Result<Vec<Option<u32>>> {
    let count = checked_count(cx, c.read_u32()?, 4, "pointer list")?;
    let mut pointers = Vec::with_capacity(count);
    for _ in 0..count {
        let p = c.read_u32()?;
        pointers.push((p != 0).then_some(p));
    }
    Ok(pointers)
}

/// `u32` count to `usize` index space with a check against the file size, so a
/// corrupt count fails instead of allocating.
pub(crate) fn checked_count(
    cx: &ParseCx,
    count: u32,
    element_min_bytes: usize,
    context: &'static str,
) -> Result<usize> {
    let n = count as usize;
    if n.saturating_mul(element_min_bytes) > cx.file().len() {
        return Err(parse_error(
            context,
            format!(
                "count {n} cannot fit in a file of {} bytes",
                cx.file().len()
            ),
        ));
    }
    Ok(n)
}
