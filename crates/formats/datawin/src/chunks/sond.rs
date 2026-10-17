//! SOND chunk: sound definitions.
//!
//! Layout: `UndertaleChunkSOND` (UndertaleChunks.cs:402-475) over
//! `UndertaleListChunk<UndertaleSound>` (UndertaleChunkTypes.cs:221-255), which is
//! an `UndertalePointerList` (UndertaleLists.cs:422-490 write, 493-585 read): a
//! `u32` count, one `u32` pointer per slot, then the objects back to back in slot
//! order. A zero pointer is a removed object (2024.11+) and has no object.
//! `UndertaleSound` is Models/UndertaleSound.cs.

use crate::chunk::{ChunkData, ChunkSlice};
use crate::context::ParseCx;
use crate::cursor::check_resource_id;
use crate::error::{Error, Result, Site};
use crate::layout::{expect_padding, pointer_table};
use crate::string_table::StringRef;
use crate::version::FormatVersion;
use crate::writer::ChunkWriter;

/// `AudioEntryFlags.Regular` (Models/UndertaleSound.cs:36-43): the sound uses the
/// "new audio system", whose entries carry an audio group id.
pub const FLAG_REGULAR: u32 = 0x64;

/// How a sound entry's fourth-from-last `u32` is meant.
///
/// `Flags.HasFlag(AudioEntryFlags.Regular) && BytecodeVersion >= 14` selects the
/// audio group id; otherwise the legacy preload boolean is stored
/// (Models/UndertaleSound.cs:176-179 write, :201-211 read).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SoundGroup {
    /// The id of the audio group (`UndertaleResourceById<UndertaleAudioGroup,
    /// UndertaleChunkAGRP>`, UndertaleIO.cs:26-170): an index into AGRP, -1 for none.
    AudioGroup(i32),
    /// The legacy preload flag, a boolean stored as `u32` 0 or 1
    /// (UndertaleIO.cs:366-375, 794-797).
    Preload(bool),
}

/// A sound entry in the SOND chunk (`UndertaleSound`, Models/UndertaleSound.cs).
#[derive(Debug, Clone, PartialEq)]
pub struct SoundEntry {
    /// The sound's name (`Name`, Models/UndertaleSound.cs:169, :193). Nullable as
    /// every `UndertaleString` is.
    pub name: Option<StringRef>,
    /// `Flags` (`AudioEntryFlags`, Models/UndertaleSound.cs:14-44), stored as the
    /// raw `u32`: UMT casts any value into the enum and writes it back unchanged.
    pub flags: u32,
    /// `Type`, the file extension including the dot (`.ogg`, `.wav`, `.mp3`,
    /// Models/UndertaleSound.cs:171, :195).
    pub type_name: Option<StringRef>,
    /// `File`, the original file name (Models/UndertaleSound.cs:172, :196).
    pub file_name: Option<StringRef>,
    /// `Effects` (Models/UndertaleSound.cs:173, :197).
    pub effects: u32,
    /// `Volume` (Models/UndertaleSound.cs:174, :198).
    pub volume: f32,
    /// `Pitch` (Models/UndertaleSound.cs:175, :199).
    pub pitch: f32,
    /// The audio group id, or the legacy preload flag; see [`SoundGroup`].
    pub group: SoundGroup,
    /// The id of the embedded audio, an index into AUDO (`_audioFile`,
    /// Models/UndertaleSound.cs:181-184, :213-220), -1 for none.
    pub audio_id: i32,
    /// `AudioLength`, present from 2024.6 on (Models/UndertaleSound.cs:186-187,
    /// :222-223). `Some` exactly when the format version is at least 2024.6.
    pub audio_length: Option<f32>,
}

impl SoundEntry {
    /// The audio group id, if this entry stores one rather than the preload flag.
    pub fn group_id(&self) -> Option<i32> {
        match self.group {
            SoundGroup::AudioGroup(id) => Some(id),
            SoundGroup::Preload(_) => None,
        }
    }

    /// Whether the group field is an audio group id for this `flags` and format
    /// (Models/UndertaleSound.cs:176, :201).
    fn stores_group_id(flags: u32, v: FormatVersion) -> bool {
        flags & FLAG_REGULAR == FLAG_REGULAR && v.bytecode.0 >= 14
    }

    fn parse(cx: &ParseCx, c: &mut crate::cursor::Cursor, v: FormatVersion) -> Result<Self> {
        let name = cx.read_opt_string(c)?;
        let flags = c.read_u32()?;
        let type_name = cx.read_opt_string(c)?;
        let file_name = cx.read_opt_string(c)?;
        let effects = c.read_u32()?;
        let volume = c.read_f32()?;
        let pitch = c.read_f32()?;
        let group = if Self::stores_group_id(flags, v) {
            SoundGroup::AudioGroup(c.read_resource_id(Site::new("SOND", "audio group"))?)
        } else {
            SoundGroup::Preload(c.read_bool32(Site::new("SOND", "preload"))?)
        };
        let audio_id = c.read_i32()?;
        if group_is_builtin(group, v) {
            // Read through `UndertaleResourceById`, which refuses ids below -1
            // (UndertaleIO.cs:103-109); other groups read a raw Int32.
            check_resource_id(audio_id, Site::new("SOND", "audio file"))?;
        }
        let audio_length = if v.is_at_least(2024, 6, 0, 0) {
            Some(c.read_f32()?)
        } else {
            None
        };
        Ok(Self {
            name,
            flags,
            type_name,
            file_name,
            effects,
            volume,
            pitch,
            group,
            audio_id,
            audio_length,
        })
    }

    fn serialize(&self, w: &mut ChunkWriter) -> Result<()> {
        let v = w.version();
        w.write_opt_string(self.name);
        w.write_u32(self.flags);
        w.write_opt_string(self.type_name);
        w.write_opt_string(self.file_name);
        w.write_u32(self.effects);
        w.write_f32(self.volume);
        w.write_f32(self.pitch);
        match (Self::stores_group_id(self.flags, v), self.group) {
            (true, SoundGroup::AudioGroup(id)) => w.write_i32(id),
            (false, SoundGroup::Preload(p)) => w.write_bool32(p),
            (true, SoundGroup::Preload(_)) => {
                return Err(Error::Parse {
                    context: "SOND",
                    message: format!(
                        "flags {:#x} select an audio group id but the entry holds the preload flag",
                        self.flags
                    ),
                })
            }
            (false, SoundGroup::AudioGroup(_)) => {
                return Err(Error::Parse {
                    context: "SOND",
                    message: format!(
                        "flags {:#x} select the preload flag but the entry holds an audio group id",
                        self.flags
                    ),
                })
            }
        }
        w.write_i32(self.audio_id);
        match (v.is_at_least(2024, 6, 0, 0), self.audio_length) {
            (true, Some(len)) => w.write_f32(len),
            (false, None) => {}
            (true, None) => {
                return Err(Error::Parse {
                    context: "SOND",
                    message: "AudioLength is required from 2024.6 on".into(),
                })
            }
            (false, Some(_)) => {
                return Err(Error::Parse {
                    context: "SOND",
                    message: "AudioLength does not exist before 2024.6".into(),
                })
            }
        }
        Ok(())
    }
}

/// Whether the entry's audio file id is read through `UndertaleResourceById`
/// (Models/UndertaleSound.cs:213-220).
fn group_is_builtin(group: SoundGroup, v: FormatVersion) -> bool {
    match group {
        SoundGroup::AudioGroup(id) => id == v.builtin_sound_group_id(),
        SoundGroup::Preload(_) => true,
    }
}

/// Parsed SOND chunk.
#[derive(Debug, Clone, PartialEq)]
pub struct Sond {
    /// The sound slots in pointer-list order; a sound's id is its index. `None`
    /// is a removed slot (zero pointer, 2024.11+).
    pub sounds: Vec<Option<SoundEntry>>,
}

impl ChunkData for Sond {
    const MAGIC: [u8; 4] = *b"SOND";

    fn parse(cx: &ParseCx, chunk: ChunkSlice) -> Result<Self> {
        let v = cx.version();
        let mut c = cx.cursor_at(chunk.start);
        let pointers = pointer_table(&mut c, chunk, "SOND")?;
        let mut sounds = Vec::with_capacity(pointers.len());
        for ptr in pointers {
            sounds.push(match ptr {
                None => None,
                Some(p) => {
                    c.expect_object_at(p, "SOND")?;
                    Some(SoundEntry::parse(cx, &mut c, v)?)
                }
            });
        }
        expect_padding(cx, &c, chunk, "SOND")?;
        Ok(Self { sounds })
    }

    fn serialize(&self, w: &mut ChunkWriter) -> Result<()> {
        w.write_pointer_list(self.sounds.len(), |w, i| match &self.sounds[i] {
            None => Ok(false),
            Some(s) => {
                s.serialize(w)?;
                Ok(true)
            }
        })
    }

    /// Probes of the count pass over SOND, in UMT's order:
    ///
    /// 1. `CheckForGM2024_6` (UndertaleChunks.cs:407-455, called at :471);
    /// 2. the null-pointer scan of `UndertalePointerList.UnserializeChildObjectCount`
    ///    (UndertaleLists.cs:597-632, via `base.UnserializeObjectCount`, :473-474);
    /// 3. the resource reference check of `UndertaleResourceById.PostUnserialize`
    ///    (UndertaleIO.cs:111-139) for each sound's audio group and audio file.
    ///    This one runs in UMT's real pass (after every chunk's count pass), but
    ///    only raises the version to 2024.11 and is placed here in file order.
    fn detect_version(cx: &ParseCx, chunk: ChunkSlice) -> Result<()> {
        check_for_2024_6(cx, chunk)?;
        let pointers = cx.scan_pointer_list(&mut cx.cursor_at(chunk.start))?;
        let v = cx.version();
        for p in pointers {
            // Field offsets are fixed: name, flags, type, file, effects, volume, pitch
            // precede the group/preload field (Models/UndertaleSound.cs:193-199).
            let mut c = cx.cursor_at(p as usize);
            c.skip(4)?;
            let flags = c.read_u32()?;
            c.skip(20)?;
            let group = c.read_i32()?;
            let audio = c.read_i32()?;
            let builtin = if SoundEntry::stores_group_id(flags, v) {
                cx.check_reference_to_removed(b"AGRP", group)?;
                group == v.builtin_sound_group_id()
            } else {
                true
            };
            if builtin {
                cx.check_reference_to_removed(b"AUDO", audio)?;
            }
        }
        Ok(())
    }
}

/// `UndertaleChunkSOND.CheckForGM2024_6` (UndertaleChunks.cs:407-455).
fn check_for_2024_6(cx: &ParseCx, chunk: ChunkSlice) -> Result<()> {
    let v = cx.version();
    if !v.is_non_lts_at_least(2023, 2, 0, 0) || v.is_at_least(2024, 6, 0, 0) {
        return Ok(());
    }
    let mut c = cx.cursor_at(chunk.start);
    let possible_sound_count = c.read_u32()?;
    c.check_room(possible_sound_count as usize, 4, "SOND")?;
    let mut ptrs = Vec::new();
    for _ in 0..possible_sound_count {
        let p = c.read_u32()?;
        if p != 0 {
            ptrs.push(p);
        }
    }
    if ptrs.len() >= 2 {
        // If the first sound's old (36-byte) end is exactly 4 below the next
        // sound's start, then this is 2024.6 (UndertaleChunks.cs:430-437). The C#
        // arithmetic is unchecked `uint`.
        if ptrs[0].wrapping_add(4 * 9) == ptrs[1].wrapping_sub(4) {
            cx.set_gms2_version(2024, 6, 0, 0)?;
        }
    } else if ptrs.len() == 1 {
        // A nonzero value where the end-of-sound padding would be means 2024.6
        // (UndertaleChunks.cs:439-453).
        let at = ptrs[0].wrapping_add(4 * 9);
        if at % 16 != 4 {
            return Err(Error::Parse {
                context: "SOND",
                message: "Expected to be on specific alignment at this point (UndertaleChunks.cs:446-449)"
                    .into(),
            });
        }
        let mut c = cx.cursor_at(at as usize);
        if c.read_u32()? != 0 {
            cx.set_gms2_version(2024, 6, 0, 0)?;
        }
    }
    Ok(())
}
