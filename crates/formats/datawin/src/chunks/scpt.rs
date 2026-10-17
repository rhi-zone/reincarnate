//! SCPT chunk: script entries.
//!
//! Layout: `UndertaleChunkSCPT : UndertaleListChunk<UndertaleScript>`
//! (`UndertaleChunks.cs:873-876`): a pointer list (`UndertaleLists.cs:422-490`),
//! each entry being `UndertaleScript.Serialize` / `Unserialize`
//! (`Models/UndertaleScript.cs:36-56`): a name pointer and a code id whose top
//! bit marks a constructor.

use crate::chunk::{ChunkData, ChunkSlice};
use crate::chunks::dafl::{chunk_cursor, expect_object_at, expect_padding};
use crate::chunks::gen8::{id_refs_removed_object, note_removed_object};
use crate::context::ParseCx;
use crate::error::{Error, Result};
use crate::string_table::StringRef;
use crate::writer::ChunkWriter;

/// A script entry (`UndertaleScript`, `Models/UndertaleScript.cs`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScriptEntry {
    /// `Name` (`UndertaleScript.cs:19`).
    pub name: StringRef,
    /// The CODE entry's index, or -1 for none (`_code`, `UndertaleScript.cs:20-25`;
    /// `UndertaleResourceById`, `UndertaleIO.cs:26-175`). On disk the top bit
    /// of this word is [`ScriptEntry::is_constructor`]; it is not part of the id.
    pub code_id: i32,
    /// `IsConstructor` (`UndertaleScript.cs:30`): stored as the top bit of the
    /// code id word (`UndertaleScript.cs:36-56`).
    pub is_constructor: bool,
}

/// Parsed SCPT chunk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Scpt {
    /// The pointer list, in order; `None` is a removed (null) slot
    /// (GameMaker 2024.11+, `UndertaleLists.cs:508-520`).
    pub scripts: Vec<Option<ScriptEntry>>,
}

impl ChunkData for Scpt {
    const MAGIC: [u8; 4] = *b"SCPT";

    fn parse(cx: &ParseCx, chunk: ChunkSlice) -> Result<Self> {
        let mut c = chunk_cursor(cx, chunk)?;
        let pointers = c.read_nullable_pointer_list()?;
        let mut scripts = Vec::new();
        for ptr in pointers {
            let Some(ptr) = ptr else {
                scripts.push(None);
                continue;
            };
            expect_object_at(&c, ptr, "SCPT", "script")?;
            let name = cx.string(c.read_u32()?)?;
            // UndertaleScript.Unserialize, UndertaleScript.cs:46-56.
            let raw = c.read_i32()?;
            let (code_id, is_constructor) = if raw < -1 {
                (raw & i32::MAX, true)
            } else {
                (raw, false)
            };
            scripts.push(Some(ScriptEntry {
                name,
                code_id,
                is_constructor,
            }));
        }
        expect_padding(cx, &c, chunk, "SCPT")?;
        Ok(Self { scripts })
    }

    fn serialize(&self, w: &mut ChunkWriter) -> Result<()> {
        w.write_pointer_list(self.scripts.len(), |w, i| {
            let Some(s) = &self.scripts[i] else {
                return Ok(false);
            };
            w.write_string(s.name);
            // UndertaleScript.Serialize, UndertaleScript.cs:36-44. A constructor
            // flag needs a non-negative id: with id -1 the word would read back
            // as "no code, not a constructor".
            match (s.is_constructor, s.code_id) {
                (true, id) if id >= 0 => w.write_u32(id as u32 | 0x8000_0000),
                (false, id) if id >= -1 => w.write_i32(id),
                (constructor, id) => {
                    return Err(Error::Parse {
                        context: "SCPT",
                        message: format!(
                            "script {i}: code id {id} with is_constructor={constructor} does \
                             not read back as the same value (UndertaleScript.cs:46-56)"
                        ),
                    })
                }
            }
            Ok(true)
        })
    }

    /// Two probes, both of the generic list/reference code:
    /// a null slot in a GameMaker 2 pointer list proves 2024.11
    /// (`UndertaleLists.cs:601-619`, count pass), and so does a code id that
    /// refers to a removed CODE slot (`UndertaleIO.cs:126-140`, real pass).
    fn detect_version(cx: &ParseCx, chunk: ChunkSlice) -> Result<()> {
        let mut c = chunk_cursor(cx, chunk)?;
        if c.read_nullable_pointer_list()?.iter().any(Option::is_none) {
            note_removed_object(cx);
        }
        for s in Self::parse(cx, chunk)?.scripts.into_iter().flatten() {
            if id_refs_removed_object(cx, b"CODE", s.code_id)? {
                note_removed_object(cx);
            }
        }
        Ok(())
    }
}
