//! AGRP chunk: audio groups.
//!
//! Layout: `UndertaleChunkAGRP : UndertaleListChunk<UndertaleAudioGroup>`
//! (`UndertaleChunks.cs:477-593`): a pointer list (`UndertaleLists.cs:422-490`)
//! of `UndertaleAudioGroup` (`Models/UndertaleAudioGroup.cs`): a name pointer
//! and, from GameMaker 2024.14, a path pointer.

use crate::chunk::{ChunkData, ChunkSlice};
use crate::chunks::dafl::{chunk_cursor, expect_object_at, expect_padding};
use crate::chunks::gen8::{note_removed_object, set_gms2_version};
use crate::context::ParseCx;
use crate::error::{Error, Result};
use crate::string_table::StringRef;
use crate::writer::ChunkWriter;

/// An audio group (`UndertaleAudioGroup`, `Models/UndertaleAudioGroup.cs`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioGroup {
    /// `Name` (`UndertaleAudioGroup.cs:23`): how code refers to the group.
    pub name: StringRef,
    /// `Path` (`UndertaleAudioGroup.cs:31`): the group file's path relative to
    /// the main data file. The field exists, and may be null, only in GameMaker
    /// 2024.14 and later (`:36-40`, `:46-51`); before that it must be `None`.
    pub path: Option<StringRef>,
}

/// Parsed AGRP chunk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Agrp {
    /// The pointer list, in order; `None` is a removed (null) slot
    /// (GameMaker 2024.11+, `UndertaleLists.cs:508-520`).
    pub groups: Vec<Option<AudioGroup>>,
}

impl ChunkData for Agrp {
    const MAGIC: [u8; 4] = *b"AGRP";

    fn parse(cx: &ParseCx, chunk: ChunkSlice) -> Result<Self> {
        let has_path = cx.version().is_at_least(2024, 14, 0, 0);
        let mut c = chunk_cursor(cx, chunk)?;
        let pointers = c.read_nullable_pointer_list()?;
        let mut groups = Vec::new();
        for ptr in pointers {
            let Some(ptr) = ptr else {
                groups.push(None);
                continue;
            };
            expect_object_at(&c, ptr, "AGRP", "audio group")?;
            let name = cx.string(c.read_u32()?)?;
            let path = if has_path {
                cx.opt_string(c.read_u32()?)?
            } else {
                None
            };
            groups.push(Some(AudioGroup { name, path }));
        }
        expect_padding(cx, &c, chunk, "AGRP")?;
        Ok(Self { groups })
    }

    fn serialize(&self, w: &mut ChunkWriter) -> Result<()> {
        let has_path = w.version().is_at_least(2024, 14, 0, 0);
        w.write_pointer_list(self.groups.len(), |w, i| {
            let Some(g) = &self.groups[i] else {
                return Ok(false);
            };
            w.write_string(g.name);
            if has_path {
                w.write_opt_string(g.path);
            } else if g.path.is_some() {
                return Err(Error::Parse {
                    context: "AGRP",
                    message: format!(
                        "audio group {i} has a path, which exists only from GameMaker 2024.14 \
                         (UndertaleAudioGroup.cs:36-40)"
                    ),
                });
            }
            Ok(true)
        })
    }

    /// `UndertaleChunkAGRP.CheckForGM2024_14` (`UndertaleChunks.cs:482-576`) and
    /// then the null-slot probe of every pointer list (`UndertaleLists.cs:601-619`);
    /// both run in UndertaleModTool's object-counting pass, in this order.
    fn detect_version(cx: &ParseCx, chunk: ChunkSlice) -> Result<()> {
        check_for_2024_14(cx, chunk)?;
        let mut c = chunk_cursor(cx, chunk)?;
        if c.read_nullable_pointer_list()?.iter().any(Option::is_none) {
            note_removed_object(cx);
        }
        Ok(())
    }
}

/// `CheckForGM2024_14`: the path field added in 2024.14 is detected from the
/// spacing of the first two groups' pointers, or, for a single group, from the
/// word after its name.
fn check_for_2024_14(cx: &ParseCx, chunk: ChunkSlice) -> Result<()> {
    let v = cx.version();
    // UndertaleChunks.cs:487-490. Only 2024.13 files (UILR present) are checked.
    if !v.is_at_least(2024, 13, 0, 0) || v.is_at_least(2024, 14, 0, 0) {
        return Ok(());
    }
    let mut c = chunk_cursor(cx, chunk)?;
    let count = c.read_u32()?;
    // UndertaleChunks.cs:496-503: nothing to compare without groups.
    if count == 0 {
        return Ok(());
    }
    // UndertaleChunks.cs:505-535: the first and second non-null pointers.
    let mut i = 0;
    let mut first = 0u32;
    let mut second = 0u32;
    while i < count {
        first = c.read_u32()?;
        i += 1;
        if first != 0 {
            break;
        }
    }
    while i < count {
        second = c.read_u32()?;
        i += 1;
        if second != 0 {
            break;
        }
    }
    if first == 0 {
        return Ok(());
    }
    if second == 0 {
        // UndertaleChunks.cs:540-558: one group. Is there a non-null word after
        // its name, inside the chunk?
        c.seek(first as usize + 4);
        if c.position() + 4 > chunk.end {
            return Ok(());
        }
        if c.read_u32()? == 0 {
            return Ok(());
        }
    } else if second.wrapping_sub(first) == 4 {
        // UndertaleChunks.cs:559-570: groups of one word each: not 2024.14.
        return Ok(());
    }
    set_gms2_version(cx, 2024, 14, 0, 0);
    Ok(())
}
