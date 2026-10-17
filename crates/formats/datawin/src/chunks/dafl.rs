//! DAFL chunk (data files): empty.
//!
//! `UndertaleChunkDAFL : UndertaleEmptyChunk` (`UndertaleChunks.cs:1638-1641`).
//! `UndertaleEmptyChunk` reads and writes no content at all
//! (`UndertaleChunkTypes.cs:380-390`). Whatever bytes the file has in the chunk
//! are therefore the chunk alignment padding that `UndertaleChunk.Serialize`
//! appends and counts in the size field (`UndertaleChunkTypes.cs:31-47`): a
//! size-0 chunk (GMS1, or the last chunk) and a zero-padded one (GMS2) are the
//! same value.
//!
//! This module also hosts the two chunk-boundary helpers every chunk of this
//! group needs ([`chunk_cursor`], [`expect_padding`]).

use crate::chunk::{ChunkData, ChunkSlice};
use crate::context::ParseCx;
use crate::cursor::Cursor;
use crate::error::{Error, Result};
use crate::writer::ChunkWriter;

/// Parsed DAFL chunk: carries no data.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Dafl;

/// A cursor over the whole file that cannot read past the end of `chunk`,
/// positioned at the chunk's first content byte. Offsets stay absolute.
pub(crate) fn chunk_cursor<'a>(cx: &ParseCx<'a>, chunk: ChunkSlice) -> Result<Cursor<'a>> {
    let bounded = cx.file().get(..chunk.end).ok_or(Error::UnexpectedEof {
        offset: chunk.start,
        need: chunk.len(),
        have: cx.file().len().saturating_sub(chunk.start),
    })?;
    let mut c = Cursor::new(bounded);
    c.seek(chunk.start);
    Ok(c)
}

/// Require that everything from the cursor to the end of the chunk is the zero
/// padding `UndertaleChunk.Serialize` adds after the chunk body
/// (`UndertaleChunkTypes.cs:31-47`): present only in formats that pad chunks
/// (`FormatVersion::pads_chunks`), all zero, shorter than the 16-byte alignment.
/// The serializer does not write it back; `FormWriter` re-adds it.
pub(crate) fn expect_padding(
    cx: &ParseCx,
    c: &Cursor,
    chunk: ChunkSlice,
    magic: &'static str,
) -> Result<()> {
    let rest = &cx.file()[c.position()..chunk.end];
    if rest.is_empty() {
        return Ok(());
    }
    if !cx.version().pads_chunks() {
        return Err(Error::Parse {
            context: magic,
            message: format!(
                "{} byte(s) after the end of the chunk body in a format that does not pad chunks",
                rest.len()
            ),
        });
    }
    if rest.len() >= 16 || rest.iter().any(|&b| b != 0) {
        return Err(Error::Parse {
            context: magic,
            message: format!(
                "{} byte(s) after the end of the chunk body are not alignment padding (padding \
                 is fewer than 16 zero bytes, UndertaleChunkTypes.cs:31-47)",
                rest.len()
            ),
        });
    }
    Ok(())
}

/// Require that the next object of a pointer list sits where its pointer says.
/// UndertaleModTool reads the objects of a pointer list one after another and
/// refuses (or, with a warning handler, "realigns") when a pointer disagrees with
/// the position it reaches (`UndertalePointerList.Unserialize`,
/// `UndertaleLists.cs:540-585`; `UndertaleReader.ReadUndertaleObject`,
/// `UndertaleIO.cs:641-658`). The writer lays them out in that order
/// (`UndertaleLists.cs:422-490`), so a file where a pointer disagrees is not one
/// this crate can reproduce.
pub(crate) fn expect_object_at(
    c: &Cursor,
    ptr: u32,
    magic: &'static str,
    what: &str,
) -> Result<()> {
    if c.position() == ptr as usize {
        return Ok(());
    }
    Err(Error::Parse {
        context: magic,
        message: format!(
            "{what} pointer {ptr:#x} does not match the position {:#x} the objects of a pointer \
             list are laid out at",
            c.position()
        ),
    })
}

impl ChunkData for Dafl {
    const MAGIC: [u8; 4] = *b"DAFL";

    fn parse(cx: &ParseCx, chunk: ChunkSlice) -> Result<Self> {
        let c = chunk_cursor(cx, chunk)?;
        expect_padding(cx, &c, chunk, "DAFL")?;
        Ok(Self)
    }

    fn serialize(&self, _w: &mut ChunkWriter) -> Result<()> {
        Ok(())
    }
}
