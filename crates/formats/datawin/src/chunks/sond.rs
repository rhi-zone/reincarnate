//! SOND chunk: sound definitions.
//!
//! Layout: `UndertaleChunkSOND` (UndertaleChunks.cs:402-475) over
//! `UndertaleListChunk<UndertaleSound>` (UndertaleChunkTypes.cs:221-255), which is
//! an `UndertalePointerList` (UndertaleLists.cs:422-490 write, 493-585 read): a
//! `u32` count, one `u32` pointer per slot, then the objects back to back in slot
//! order. A zero pointer is a removed object (2024.11+) and has no object.
//! `UndertaleSound` is Models/UndertaleSound.cs.
//!
//! This module also holds the pointer-list helpers shared by the other chunks of
//! this group (AUDO, PATH, TMLN, ACRV, FEDS), see [`layout`].

use crate::chunk::{ChunkData, ChunkSlice};
use crate::context::ParseCx;
use crate::error::{Error, Result};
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
        let name = cx.opt_string(c.read_u32()?)?;
        let flags = c.read_u32()?;
        let type_name = cx.opt_string(c.read_u32()?)?;
        let file_name = cx.opt_string(c.read_u32()?)?;
        let effects = c.read_u32()?;
        let volume = c.read_f32()?;
        let pitch = c.read_f32()?;
        let group = if Self::stores_group_id(flags, v) {
            SoundGroup::AudioGroup(layout::resource_id(c.read_i32()?, "SOND audio group")?)
        } else {
            SoundGroup::Preload(layout::bool32(c, "SOND preload")?)
        };
        let audio_id = c.read_i32()?;
        if group_is_builtin(group, v) {
            // Read through `UndertaleResourceById`, which refuses ids below -1
            // (UndertaleIO.cs:103-109); other groups read a raw Int32.
            layout::resource_id(audio_id, "SOND audio file")?;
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
        SoundGroup::AudioGroup(id) => id == layout::builtin_sound_group_id(v),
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
        let pointers = layout::pointer_table(&mut c, chunk, "SOND")?;
        let mut sounds = Vec::with_capacity(pointers.len());
        for ptr in pointers {
            sounds.push(match ptr {
                None => None,
                Some(p) => {
                    layout::at_pointer(&c, p, "SOND")?;
                    Some(SoundEntry::parse(cx, &mut c, v)?)
                }
            });
        }
        layout::finish(cx, &c, chunk, "SOND")?;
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
        let pointers = layout::scan_null_pointers(cx, &mut cx.cursor_at(chunk.start))?;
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
                layout::check_reference_to_removed(cx, b"AGRP", group)?;
                group == layout::builtin_sound_group_id(v)
            } else {
                true
            };
            if builtin {
                layout::check_reference_to_removed(cx, b"AUDO", audio)?;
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
    layout::room_in_file(&c, possible_sound_count as usize, 4, "SOND")?;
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
            layout::raise_version(cx, 2024, 6, 0, 0);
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
            layout::raise_version(cx, 2024, 6, 0, 0);
        }
    }
    Ok(())
}

/// Helpers for the pointer-list based chunks of this group (SOND, AUDO, PATH,
/// TMLN, ACRV, FEDS). They mirror the reader rules of `UndertalePointerList`
/// (UndertaleLists.cs:493-585) with one deliberate difference: UMT tolerates
/// misplaced objects and gap bytes (it skips forward or re-aligns with a
/// warning); this crate requires that the file is laid out exactly as UMT's
/// writer would lay it out, because anything else has no field to live in.
pub(crate) mod layout {
    use crate::chunk::ChunkSlice;
    use crate::context::ParseCx;
    use crate::cursor::Cursor;
    use crate::error::{Error, Result};
    use crate::version::{FormatVersion, RuntimeVersion};

    pub fn fail(context: &'static str, message: String) -> Error {
        Error::Parse { context, message }
    }

    /// `SetGMS2Version(major, minor, release, build)` without a branch change
    /// (UndertaleData.cs:529-545).
    pub fn raise_version(cx: &ParseCx, major: u32, minor: u32, release: u32, build: u32) {
        cx.set_version(FormatVersion {
            runtime: RuntimeVersion::new(major, minor, release, build),
            ..cx.version()
        });
    }

    /// Require `count * each` more bytes before the end of the file.
    pub fn room_in_file(c: &Cursor, count: usize, each: usize, what: &'static str) -> Result<()> {
        match count.checked_mul(each) {
            Some(n) if n <= c.remaining() => Ok(()),
            _ => Err(fail(
                what,
                format!(
                    "{count} entries of {each} bytes do not fit in the {} bytes left in the file",
                    c.remaining()
                ),
            )),
        }
    }

    /// Require `count * each` more bytes before the end of the chunk.
    pub fn room(
        c: &Cursor,
        chunk: ChunkSlice,
        count: usize,
        each: usize,
        what: &'static str,
    ) -> Result<()> {
        let left = chunk.end.saturating_sub(c.position());
        match count.checked_mul(each) {
            Some(n) if n <= left => Ok(()),
            _ => Err(fail(
                what,
                format!("{count} entries of {each} bytes do not fit in the {left} bytes left in the chunk"),
            )),
        }
    }

    /// Read the pointer table at the cursor: `u32` count, then one `u32` per
    /// slot, 0 meaning a removed object (UndertaleLists.cs:493-520).
    pub fn pointer_table(
        c: &mut Cursor,
        chunk: ChunkSlice,
        what: &'static str,
    ) -> Result<Vec<Option<u32>>> {
        if chunk.end.saturating_sub(c.position()) < 4 {
            return Err(fail(
                what,
                "the chunk is too short to hold a list count".into(),
            ));
        }
        let count = c.read_u32()? as usize;
        room(c, chunk, count, 4, what)?;
        let mut out = Vec::with_capacity(count);
        for _ in 0..count {
            out.push(match c.read_u32()? {
                0 => None,
                p => Some(p),
            });
        }
        Ok(out)
    }

    /// The next object must start where its pointer says.
    pub fn at_pointer(c: &Cursor, ptr: u32, what: &'static str) -> Result<()> {
        if c.position() != ptr as usize {
            return Err(fail(
                what,
                format!(
                    "object pointer {ptr:#x} but the objects are laid out back to back and the \
                     next one starts at {:#x}",
                    c.position()
                ),
            ));
        }
        Ok(())
    }

    /// The end of the chunk content. Anything after `c` must be the zero
    /// padding that aligns the next chunk (at most 15 bytes, only in formats
    /// that pad chunks, `UndertaleChunkTypes.cs:31-47`).
    pub fn finish(cx: &ParseCx, c: &Cursor, chunk: ChunkSlice, what: &'static str) -> Result<()> {
        if c.position() > chunk.end {
            return Err(fail(
                what,
                format!(
                    "content ends at {:#x}, past the chunk end {:#x}",
                    c.position(),
                    chunk.end
                ),
            ));
        }
        let tail = &cx.file()[c.position()..chunk.end];
        if tail.is_empty() {
            return Ok(());
        }
        if !cx.version().pads_chunks() {
            return Err(fail(
                what,
                format!(
                    "{} bytes follow the content in a format without chunk padding",
                    tail.len()
                ),
            ));
        }
        if tail.len() >= 16 || tail.iter().any(|&b| b != 0) {
            return Err(fail(
                what,
                format!(
                    "{} bytes follow the content and are not chunk alignment padding",
                    tail.len()
                ),
            ));
        }
        Ok(())
    }

    /// Consume zero bytes until the absolute position is a multiple of `n`;
    /// anything else is an error (UndertaleEmbeddedAudio.cs:46-50, UndertaleIO.cs:743-752).
    pub fn zero_padding(c: &mut Cursor, n: usize, what: &'static str) -> Result<()> {
        while !c.position().is_multiple_of(n) {
            if c.read_u8()? != 0 {
                return Err(fail(what, "non-zero byte in alignment padding".into()));
            }
        }
        Ok(())
    }

    /// A resource id as `UndertaleResourceById.UnserializeById` accepts it
    /// (UndertaleIO.cs:103-109): -1 or an index.
    pub fn resource_id(id: i32, what: &'static str) -> Result<i32> {
        if id < -1 {
            return Err(fail(what, format!("Invalid value for resource ID: {id}")));
        }
        Ok(id)
    }

    /// `UndertaleReader.ReadBoolean` (UndertaleIO.cs:366-375): `u32` 0 or 1.
    pub fn bool32(c: &mut Cursor, what: &'static str) -> Result<bool> {
        match c.read_u32()? {
            0 => Ok(false),
            1 => Ok(true),
            v => Err(fail(what, format!("Invalid boolean value: {v}"))),
        }
    }

    /// The scan at the head of `UndertalePointerList.UnserializeChildObjectCount`
    /// (UndertaleLists.cs:597-632): read the count and the pointers; each null
    /// pointer in a GMS2 file below 2024.11 raises the version to 2024.11. Returns
    /// the non-null pointers. The cursor is left after the pointer table.
    pub fn scan_null_pointers(cx: &ParseCx, c: &mut Cursor) -> Result<Vec<u32>> {
        let count = c.read_u32()? as usize;
        room_in_file(c, count, 4, "pointer list")?;
        let mut out = Vec::with_capacity(count);
        for _ in 0..count {
            match c.read_u32()? {
                0 => {
                    let v = cx.version();
                    if v.is_gms2() && !v.is_at_least(2024, 11, 0, 0) {
                        raise_version(cx, 2024, 11, 0, 0);
                    }
                }
                p => out.push(p),
            }
        }
        Ok(out)
    }

    /// The check of `UndertaleResourceById.PostUnserialize` (UndertaleIO.cs:111-139)
    /// for a reference to id `id` into the list chunk `magic`: a reference to a
    /// removed (null) slot raises a GMS2 file to 2024.11, with the empty-AGRP
    /// special case at :116-120.
    pub fn check_reference_to_removed(cx: &ParseCx, magic: &[u8; 4], id: i32) -> Result<()> {
        // `FindListChunk` is null when the file has no such chunk.
        let Some(slice) = cx.chunk(magic) else {
            return Ok(());
        };
        let count = if slice.len() < 4 {
            0
        } else {
            cx.cursor_at(slice.start).read_u32()? as usize
        };
        if magic == b"AGRP" && count == 0 && id == builtin_sound_group_id(cx.version()) {
            return Ok(());
        }
        let Ok(index) = usize::try_from(id) else {
            return Ok(());
        };
        if index >= count {
            // UMT submits a warning and leaves the reference unresolved.
            return Ok(());
        }
        let mut c = cx.cursor_at(slice.start + 4 + 4 * index);
        if c.read_u32()? == 0 {
            let v = cx.version();
            if v.is_gms2() && !v.is_at_least(2024, 11, 0, 0) {
                raise_version(cx, 2024, 11, 0, 0);
            }
        }
        Ok(())
    }

    /// The header of the "GMS2.3+ only" list chunks (ACRV, FEDS): zero padding to a
    /// 4-byte boundary, then the `u32` version 1 (ACRV: UndertaleChunks.cs:2438-2455,
    /// FEDS: :2605-2619). `what` names the chunk.
    pub fn read_gms2_list_header(
        cx: &ParseCx,
        c: &mut Cursor,
        chunk: ChunkSlice,
        what: &'static str,
    ) -> Result<()> {
        require_gms2(cx.version(), what)?;
        zero_padding(c, 4, what)?;
        if chunk.end.saturating_sub(c.position()) < 4 {
            return Err(fail(
                what,
                "the chunk is too short to hold its version".into(),
            ));
        }
        let version = c.read_u32()?;
        if version != 1 {
            return Err(fail(
                what,
                format!("Expected {what} version 1, got {version}"),
            ));
        }
        Ok(())
    }

    /// ACRV and FEDS throw `InvalidOperationException` unless the file is GameMaker 2
    /// (UndertaleChunks.cs:2426, :2439, :2458; :2593, :2606, :2622).
    pub fn require_gms2(v: FormatVersion, what: &'static str) -> Result<()> {
        if !v.is_gms2() {
            return Err(Error::Unsupported {
                chunk: what,
                message: "UndertaleModTool refuses this chunk in a file that is not GameMaker 2"
                    .into(),
            });
        }
        Ok(())
    }

    /// `UndertaleData.GetBuiltinSoundGroupID` (UndertaleData.cs:625-630): the id of
    /// the audio group embedded in the data file, 0 from GMS 1.0.1250 (or the
    /// 1.0.161 beta before 1.0.1000) on and for GMS2, 1 before. This is
    /// `TestGMS1Version(1250, 161, allowGMS2: true)`, UndertaleData.cs:500-503.
    pub fn builtin_sound_group_id(v: FormatVersion) -> i32 {
        if v.is_at_least(1, 0, 0, 1250)
            || (v.is_at_least(1, 0, 0, 161) && !v.is_at_least(1, 0, 0, 1000))
        {
            0
        } else {
            1
        }
    }
}
