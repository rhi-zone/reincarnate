//! SEQN chunk: sequences (GameMaker 2.3+), and the sequence model that sprites
//! and rooms embed.
//!
//! Layout: `UndertaleChunkSEQN` (UndertaleChunks.cs:2476-2535) over a pointer
//! list (`UndertalePointerList`, UndertaleLists.cs:422-490 write,
//! :493-586 read) of `UndertaleSequence` (Models/UndertaleSequence.cs:11-232).
//! The chunk is `align 4`, `u32 version = 1`, then the pointer list. A chunk of
//! size 0 is legal (UndertaleChunks.cs:2497-2500, "Apparently SEQN can be
//! empty"); [`Seqn::empty_chunk`] distinguishes it from an empty list.
//!
//! # Embedding
//!
//! Sprites (Models/UndertaleSprite.cs:765-766) and rooms embed a sequence
//! object directly. Their parsers use [`Sequence::parse`] with a cursor over
//! the whole file positioned at the object, and [`Sequence::serialize`] with
//! the writer positioned where the object starts. [`Sequence::probe_version`]
//! is the version-probing walk UndertaleModTool performs over an embedded
//! sequence during its object counting pass
//! (`UndertaleSequence.UnserializeChildObjectCount`,
//! Models/UndertaleSequence.cs:171-193): a chunk that embeds sequences calls it
//! from its own `detect_version` at the point where UndertaleModTool would
//! count the embedded sequence.
//!
//! # Open enumerations
//!
//! UndertaleModTool casts raw integers to C# enums without validating them, and
//! real files use values outside the declared names (for example builtin track
//! name 11 or 19). Enumerations here are therefore transparent newtypes over the
//! stored integer with associated constants for the known names.

use crate::chunk::{ChunkData, ChunkSlice};
use crate::context::ParseCx;
use crate::cursor::Cursor;
use crate::error::{Error, Result};
use crate::string_table::StringRef;
use crate::version::{FormatVersion, RuntimeVersion};
use crate::writer::ChunkWriter;

/// Define an enumeration over a stored integer (see the module documentation).
macro_rules! open_enum {
    (
        $(#[$meta:meta])*
        $name:ident($ty:ty) {
            $( $(#[$cmeta:meta])* $konst:ident = $value:expr, )*
        }
    ) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub struct $name(pub $ty);

        impl $name {
            $( $(#[$cmeta])* pub const $konst: Self = Self($value); )*
        }
    };
}
pub(crate) use open_enum;

// ---------------------------------------------------------------------------
// Helpers shared with PSEM and PSYS.
// ---------------------------------------------------------------------------

pub(crate) fn parse_err(context: &'static str, message: impl Into<String>) -> Error {
    Error::Parse {
        context,
        message: message.into(),
    }
}

/// `UndertaleReader.ReadBoolean` (UndertaleIO.cs:366-375): a u32 that must be 0 or 1.
pub(crate) fn read_bool32(c: &mut Cursor, context: &'static str) -> Result<bool> {
    let at = c.position();
    match c.read_u32()? {
        0 => Ok(false),
        1 => Ok(true),
        v => Err(parse_err(
            context,
            format!("invalid boolean value {v} at {at:#x} (UndertaleIO.cs:366-375)"),
        )),
    }
}

/// `UndertaleResourceById.Unserialize` (UndertaleIO.cs:105-111): an i32 id,
/// where anything below -1 is refused.
pub(crate) fn read_resource_id(c: &mut Cursor, context: &'static str) -> Result<i32> {
    let at = c.position();
    let id = c.read_i32()?;
    if id < -1 {
        return Err(parse_err(
            context,
            format!("invalid resource id {id} at {at:#x} (UndertaleIO.cs:105-111)"),
        ));
    }
    Ok(id)
}

/// `UndertaleReader.Align` (UndertaleIO.cs:745-754): skip to an absolute
/// multiple of `n`; every skipped byte must be zero.
pub(crate) fn read_align(c: &mut Cursor, n: usize, context: &'static str) -> Result<()> {
    while !c.position().is_multiple_of(n) {
        let at = c.position();
        if c.read_u8()? != 0 {
            return Err(parse_err(
                context,
                format!("non-zero alignment padding at {at:#x} (UndertaleIO.cs:745-754)"),
            ));
        }
    }
    Ok(())
}

/// Write a list length as u32.
pub(crate) fn write_count(w: &mut ChunkWriter, len: usize, context: &'static str) -> Result<()> {
    let n =
        u32::try_from(len).map_err(|_| parse_err(context, "list length does not fit in u32"))?;
    w.write_u32(n);
    Ok(())
}

/// `UndertaleData.SetGMS2Version(major, minor, release, build)` without a
/// branch change (UndertaleData.cs:532-546).
pub(crate) fn set_gms2_version(cx: &ParseCx, major: u32, minor: u32, release: u32, build: u32) {
    let v = cx.version();
    cx.set_version(FormatVersion {
        runtime: RuntimeVersion::new(major, minor, release, build),
        ..v
    });
}

/// A field that exists only from some version on, held as `Option`: it must be
/// `Some` exactly when the layout has it.
pub(crate) fn gated<'a, T>(
    present_in_layout: bool,
    field: &'a Option<T>,
    context: &'static str,
    what: &str,
) -> Result<Option<&'a T>> {
    match (present_in_layout, field) {
        (true, Some(v)) => Ok(Some(v)),
        (false, None) => Ok(None),
        (true, None) => Err(parse_err(
            context,
            format!("{what} is part of the layout for this version but the value has none"),
        )),
        (false, Some(_)) => Err(parse_err(
            context,
            format!("{what} is not part of the layout for this version but the value has one"),
        )),
    }
}

/// Read a pointer list of objects laid out back to back
/// (`UndertalePointerList.Unserialize`, UndertaleLists.cs:493-586): `u32 count`,
/// `count` pointers (0 is a removed object, `None`), then the present objects
/// in order. UndertaleModTool realigns silently when an object does not start
/// at its pointer (UndertaleIO.cs:641-660) or skips ahead to the first object
/// (UndertaleLists.cs:527-547); those files cannot be rebuilt from the typed
/// value, so they are refused.
///
/// With `probe`, a null pointer raises the version to 2024.11 as UndertaleModTool
/// does in its counting pass (UndertaleLists.cs:602-614), before any object is
/// visited.
pub(crate) fn read_pointer_list<'f, T>(
    cx: &ParseCx<'f>,
    c: &mut Cursor<'f>,
    context: &'static str,
    probe: bool,
    mut object: impl FnMut(&mut Cursor<'f>) -> Result<T>,
) -> Result<Vec<Option<T>>> {
    let count = c.read_u32()?;
    let mut ptrs = Vec::new();
    for _ in 0..count {
        let p = c.read_u32()?;
        if p == 0 {
            if probe && !cx.version().is_at_least(2024, 11, 0, 0) {
                set_gms2_version(cx, 2024, 11, 0, 0);
            }
            ptrs.push(None);
        } else {
            ptrs.push(Some(p as usize));
        }
    }
    let mut out = Vec::with_capacity(ptrs.len());
    for (i, p) in ptrs.into_iter().enumerate() {
        match p {
            None => out.push(None),
            Some(p) => {
                if c.position() != p {
                    return Err(parse_err(
                        context,
                        format!(
                            "object {i} is at {p:#x} but the previous data ends at {:#x}; \
                             UndertaleModTool realigns here (UndertaleIO.cs:647-651) and the \
                             gap cannot be reproduced",
                            c.position()
                        ),
                    ));
                }
                out.push(Some(object(c)?));
            }
        }
    }
    Ok(out)
}

/// The counting pass over a pointer list whose objects UndertaleModTool does not
/// walk (those with a static size, `UndertalePointerList.UnserializeChildObjectCount`,
/// UndertaleLists.cs:588-686): only the pointers are read, and a null one raises
/// the version to 2024.11 (UndertaleLists.cs:602-614).
pub(crate) fn probe_pointer_list_nulls(cx: &ParseCx, c: &mut Cursor) -> Result<()> {
    let count = c.read_u32()?;
    for _ in 0..count {
        if c.read_u32()? == 0 && !cx.version().is_at_least(2024, 11, 0, 0) {
            set_gms2_version(cx, 2024, 11, 0, 0);
        }
    }
    Ok(())
}

/// After the last object only alignment padding (zeros) may remain in the chunk.
pub(crate) fn expect_zero_tail(
    cx: &ParseCx,
    c: &Cursor,
    chunk: ChunkSlice,
    context: &'static str,
) -> Result<()> {
    let end = c.position();
    if end > chunk.end {
        return Err(parse_err(
            context,
            format!(
                "content ends at {end:#x}, past the chunk end {:#x}",
                chunk.end
            ),
        ));
    }
    if let Some(i) = cx.file()[end..chunk.end].iter().position(|&b| b != 0) {
        return Err(parse_err(
            context,
            format!(
                "unread non-zero byte at {:#x} after the last object (chunk ends at {:#x})",
                end + i,
                chunk.end
            ),
        ));
    }
    Ok(())
}

/// Write a pointer list whose objects are laid out back to back
/// (`UndertalePointerList.Serialize`, UndertaleLists.cs:422-490).
pub(crate) fn write_object_list<T>(
    w: &mut ChunkWriter,
    items: &[Option<T>],
    mut object: impl FnMut(&mut ChunkWriter, &T) -> Result<()>,
) -> Result<()> {
    w.write_pointer_list(items.len(), |w, i| match &items[i] {
        Some(item) => {
            object(w, item)?;
            Ok(true)
        }
        None => Ok(false),
    })
}

// ---------------------------------------------------------------------------
// The chunk.
// ---------------------------------------------------------------------------

/// Parsed SEQN chunk.
#[derive(Debug, Clone, PartialEq)]
pub struct Seqn {
    /// The sequences by slot; `None` is a removed object (a null pointer, a
    /// 2024.11+ feature, UndertaleLists.cs:509-521).
    pub sequences: Vec<Option<Sequence>>,
    /// The chunk has size 0 (UndertaleChunks.cs:2497-2500: "Apparently SEQN can
    /// be empty"): no padding, no version word, no count. Then `sequences`
    /// must be empty.
    pub empty_chunk: bool,
}

impl Seqn {
    fn require_gms2(version: FormatVersion) -> Result<()> {
        if version.is_gms2() {
            Ok(())
        } else {
            Err(Error::Unsupported {
                chunk: "SEQN",
                message: "SEQN exists only in GameMaker 2+ files; UndertaleModTool throws \
                          InvalidOperationException otherwise (UndertaleChunks.cs:2483-2484, \
                          :2495-2496, :2516-2517)"
                    .into(),
            })
        }
    }

    fn read<'f>(cx: &ParseCx<'f>, chunk: ChunkSlice, probe: bool) -> Result<(Self, Cursor<'f>)> {
        Self::require_gms2(cx.version())?;
        let mut c = cx.cursor_at(chunk.start);
        if chunk.is_empty() {
            return Ok((
                Self {
                    sequences: Vec::new(),
                    empty_chunk: true,
                },
                c,
            ));
        }
        read_align(&mut c, 4, "SEQN")?;
        let version = c.read_u32()?;
        if version != 1 {
            return Err(parse_err(
                "SEQN",
                format!("expected SEQN version 1, got {version} (UndertaleChunks.cs:2508-2509)"),
            ));
        }
        let sequences = read_pointer_list(cx, &mut c, "SEQN", probe, |c| {
            Sequence::read(&mut Rd { cx, c, probe })
        })?;
        expect_zero_tail(cx, &c, chunk, "SEQN")?;
        Ok((
            Self {
                sequences,
                empty_chunk: false,
            },
            c,
        ))
    }
}

impl ChunkData for Seqn {
    const MAGIC: [u8; 4] = *b"SEQN";

    fn parse(cx: &ParseCx, chunk: ChunkSlice) -> Result<Self> {
        Ok(Self::read(cx, chunk, false)?.0)
    }

    fn serialize(&self, w: &mut ChunkWriter) -> Result<()> {
        Self::require_gms2(w.version())?;
        if self.empty_chunk {
            if !self.sequences.is_empty() {
                return Err(parse_err(
                    "SEQN",
                    "empty_chunk is set but the value has sequences",
                ));
            }
            return Ok(());
        }
        // UndertaleChunkSEQN.SerializeChunk (UndertaleChunks.cs:2480-2491).
        w.align(4);
        w.write_u32(1);
        write_object_list(w, &self.sequences, |w, s| s.serialize(w))
    }

    /// The counting-pass walk over every sequence
    /// (`UndertaleChunkSEQN.UnserializeObjectCount`, UndertaleChunks.cs:2514-2533, then
    /// `UndertalePointerList.UnserializeChildObjectCount`, UndertaleLists.cs:588-686):
    ///
    /// - a null pointer raises the version to 2024.11 (UndertaleLists.cs:602-614);
    /// - an animation curve channel in a pre-2.3.1 file whose first point has a
    ///   non-zero or a zero Bezier word raises it to 2.3.1
    ///   (`Channel.UnserializeChildObjectCount`, Models/UndertaleAnimationCurve.cs:183-211);
    /// - a `GMTextTrack` raises it to 2022.2 (Models/UndertaleSequence.cs:666-669). That site
    ///   is in `Track.Unserialize`, which UndertaleModTool runs in its real pass, after the
    ///   counting pass of every chunk; here it runs in file order with the other probes.
    fn detect_version(cx: &ParseCx, chunk: ChunkSlice) -> Result<()> {
        Self::read(cx, chunk, true).map(|_| ())
    }
}

// ---------------------------------------------------------------------------
// Sequence.
// ---------------------------------------------------------------------------

open_enum! {
    /// `UndertaleSequence.PlaybackType` (Models/UndertaleSequence.cs:17-33).
    PlaybackType(u32) {
        /// Plays one time and stops.
        ONESHOT = 0,
        /// Loops to the beginning.
        LOOP = 1,
        /// Reverses direction at either end.
        PINGPONG = 2,
    }
}

open_enum! {
    /// `AnimSpeedType` (Models/UndertaleSprite.cs:14-18).
    AnimSpeedType(u32) {
        FRAMES_PER_SECOND = 0,
        FRAMES_PER_GAME_FRAME = 1,
    }
}

/// Width and height of a sequence (GameMaker 2024.13+,
/// Models/UndertaleSequence.cs:73-80, :118-122, :148-152).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SequenceSize {
    pub width: f32,
    pub height: f32,
}

/// A sequence (`UndertaleSequence`, Models/UndertaleSequence.cs:11-232).
///
/// Field order here is the order on disk.
#[derive(Debug, Clone, PartialEq)]
pub struct Sequence {
    /// Name (`Name`, :35). `None` is a null string pointer, which
    /// UndertaleModTool allows (`ProjectExportable`, :224-228).
    pub name: Option<StringRef>,
    /// Playback mode (`Playback`, :40).
    pub playback: PlaybackType,
    /// Playback speed in the unit of `playback_speed_type` (:45).
    pub playback_speed: f32,
    /// Unit of `playback_speed` (:50).
    pub playback_speed_type: AnimSpeedType,
    /// Length (duration) (:55).
    pub length: f32,
    /// X origin (:60).
    pub origin_x: i32,
    /// Y origin (:65).
    pub origin_y: i32,
    /// Volume of the sequence's audio (:70).
    pub volume: f32,
    /// Width and height (:75, :80); present exactly from GameMaker 2024.13 (:118-122).
    pub size: Option<SequenceSize>,
    /// Broadcast message keyframes (:85, written at :124).
    pub broadcast_messages: Vec<Keyframe<BroadcastMessage>>,
    /// Root-level tracks (:95, written at :126).
    pub tracks: Vec<Track>,
    /// Function id entries (:100, written at :128-132).
    pub function_ids: Vec<FunctionIdEntry>,
    /// Moment keyframes (:90, written at :134).
    pub moments: Vec<Keyframe<Moment>>,
}

impl Sequence {
    /// Parse the sequence starting at the cursor's position (absolute file offset),
    /// leaving the cursor after it. `cx.version()` selects the layout.
    ///
    /// Callers are the SEQN chunk and chunks that embed sequences (sprites,
    /// rooms). Fails on any layout the sources do not establish.
    pub fn parse<'f>(cx: &ParseCx<'f>, c: &mut Cursor<'f>) -> Result<Self> {
        Self::read(&mut Rd {
            cx,
            c,
            probe: false,
        })
    }

    /// Walk the sequence at the cursor like UndertaleModTool's counting pass
    /// (`UnserializeChildObjectCount`, Models/UndertaleSequence.cs:171-193), applying
    /// the version probes it contains to `cx` (see [`Seqn`]'s `detect_version` for
    /// the list). The cursor ends after the sequence.
    pub fn probe_version<'f>(cx: &ParseCx<'f>, c: &mut Cursor<'f>) -> Result<()> {
        Self::read(&mut Rd { cx, c, probe: true }).map(|_| ())
    }

    /// Write the sequence at the writer's position; `w.version()` selects the
    /// layout (`UndertaleSequence.Serialize`, Models/UndertaleSequence.cs:108-135).
    pub fn serialize(&self, w: &mut ChunkWriter) -> Result<()> {
        let v = w.version();
        w.write_opt_string(self.name);
        w.write_u32(self.playback.0);
        w.write_f32(self.playback_speed);
        w.write_u32(self.playback_speed_type.0);
        w.write_f32(self.length);
        w.write_i32(self.origin_x);
        w.write_i32(self.origin_y);
        w.write_f32(self.volume);
        if let Some(s) = gated(
            v.is_at_least(2024, 13, 0, 0),
            &self.size,
            "SEQN",
            "sequence width/height (2024.13+)",
        )? {
            w.write_f32(s.width);
            w.write_f32(s.height);
        }
        write_list(w, &self.broadcast_messages, |w, k| k.write(w))?;
        write_list(w, &self.tracks, |w, t| t.write(w))?;
        let n = i32::try_from(self.function_ids.len())
            .map_err(|_| parse_err("SEQN", "function id count does not fit in i32"))?;
        w.write_i32(n);
        for f in &self.function_ids {
            w.write_i32(f.id);
            w.write_opt_string(f.function_name);
        }
        write_list(w, &self.moments, |w, k| k.write(w))
    }

    fn read(r: &mut Rd) -> Result<Self> {
        let v = r.cx.version();
        let name = r.opt_string()?;
        let playback = PlaybackType(r.c.read_u32()?);
        let playback_speed = r.c.read_f32()?;
        let playback_speed_type = AnimSpeedType(r.c.read_u32()?);
        let length = r.c.read_f32()?;
        let origin_x = r.c.read_i32()?;
        let origin_y = r.c.read_i32()?;
        let volume = r.c.read_f32()?;
        let size = if v.is_at_least(2024, 13, 0, 0) {
            Some(SequenceSize {
                width: r.c.read_f32()?,
                height: r.c.read_f32()?,
            })
        } else {
            None
        };
        let broadcast_messages = r.list(Keyframe::read)?;
        let tracks = r.list(Track::read)?;
        let n = r.c.read_i32()?;
        if n < 0 {
            return Err(parse_err("SEQN", format!("negative function id count {n}")));
        }
        let mut function_ids = Vec::new();
        for _ in 0..n {
            function_ids.push(FunctionIdEntry {
                id: r.c.read_i32()?,
                function_name: r.opt_string()?,
            });
        }
        let moments = r.list(Keyframe::read)?;
        Ok(Self {
            name,
            playback,
            playback_speed,
            playback_speed_type,
            length,
            origin_x,
            origin_y,
            volume,
            size,
            broadcast_messages,
            tracks,
            function_ids,
            moments,
        })
    }
}

/// A function id entry (`FunctionIDEntry`, Models/UndertaleSequence.cs:1369-1393).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FunctionIdEntry {
    /// Id of the function entry (:1374).
    pub id: i32,
    /// Name of the function (:1379).
    pub function_name: Option<StringRef>,
}

// ---------------------------------------------------------------------------
// Reading context.
// ---------------------------------------------------------------------------

/// A cursor over the whole file plus the parse context. `probe` makes the walk
/// behave like UndertaleModTool's counting pass, applying its version probes.
struct Rd<'a, 'f> {
    cx: &'a ParseCx<'f>,
    c: &'a mut Cursor<'f>,
    probe: bool,
}

impl<'f> Rd<'_, 'f> {
    fn opt_string(&mut self) -> Result<Option<StringRef>> {
        let p = self.c.read_u32()?;
        self.cx.opt_string(p)
    }

    fn bool32(&mut self) -> Result<bool> {
        read_bool32(self.c, "SEQN")
    }

    fn resource_id(&mut self) -> Result<i32> {
        read_resource_id(self.c, "SEQN")
    }

    /// A `UndertaleSimpleList`: `u32 count`, then the objects inline
    /// (UndertaleLists.cs:81-148).
    fn list<T>(&mut self, mut f: impl FnMut(&mut Rd<'_, 'f>) -> Result<T>) -> Result<Vec<T>> {
        let count = self.c.read_u32()?;
        let mut out = Vec::new();
        for _ in 0..count {
            out.push(f(self)?);
        }
        Ok(out)
    }

    /// A `UndertaleSimpleListString`: `u32 count`, then string pointers
    /// (UndertaleLists.cs:208-262).
    fn string_list(&mut self) -> Result<Vec<Option<StringRef>>> {
        self.list(|r| r.opt_string())
    }

    /// The text of the string a pointer names (its content, read where it lives
    /// in STRG), after checking that the pointer is a STRG entry.
    fn string_text(&self, p: u32) -> Result<(StringRef, String)> {
        let r = self.cx.string(p)?;
        let text = self.cx.cursor_at(p as usize - 4).read_gm_string()?;
        Ok((r, text))
    }
}

fn write_list<T>(
    w: &mut ChunkWriter,
    items: &[T],
    mut f: impl FnMut(&mut ChunkWriter, &T) -> Result<()>,
) -> Result<()> {
    write_count(w, items.len(), "SEQN")?;
    for item in items {
        f(w, item)?;
    }
    Ok(())
}

fn write_string_list(w: &mut ChunkWriter, items: &[Option<StringRef>]) -> Result<()> {
    write_list(w, items, |w, s| {
        w.write_opt_string(*s);
        Ok(())
    })
}

// ---------------------------------------------------------------------------
// Keyframes.
// ---------------------------------------------------------------------------

/// The value a keyframe channel holds.
trait ChannelValue: Sized {
    fn read(r: &mut Rd) -> Result<Self>;
    fn write(&self, w: &mut ChunkWriter) -> Result<()>;
}

/// A keyframe (`Keyframe<T>`, Models/UndertaleSequence.cs:236-358).
#[derive(Debug, Clone, PartialEq)]
pub struct Keyframe<T> {
    /// Start time (`Key`, :241).
    pub key: f32,
    /// Duration (`Length`, :246).
    pub length: f32,
    /// "Stretch" flag (`Stretch`, :251).
    pub stretch: bool,
    /// Whether the keyframe is disabled (`Disabled`, :256).
    pub disabled: bool,
    /// Channels (`Channels`, :264).
    pub channels: Vec<KeyframeChannel<T>>,
}

/// A channel of a keyframe (`Keyframe<T>.KeyframeChannel`, :269-300): an i32 channel
/// number followed by the value.
#[derive(Debug, Clone, PartialEq)]
pub struct KeyframeChannel<T> {
    /// Channel id (:274).
    pub channel: i32,
    /// The value (:279).
    pub value: T,
}

impl<T> Keyframe<T> {
    fn read(r: &mut Rd) -> Result<Self>
    where
        T: ChannelValue,
    {
        let key = r.c.read_f32()?;
        let length = r.c.read_f32()?;
        let stretch = r.bool32()?;
        let disabled = r.bool32()?;
        let channels = r.list(|r| {
            Ok(KeyframeChannel {
                channel: r.c.read_i32()?,
                value: T::read(r)?,
            })
        })?;
        Ok(Self {
            key,
            length,
            stretch,
            disabled,
            channels,
        })
    }

    fn write(&self, w: &mut ChunkWriter) -> Result<()>
    where
        T: ChannelValue,
    {
        w.write_f32(self.key);
        w.write_f32(self.length);
        w.write_bool32(self.stretch);
        w.write_bool32(self.disabled);
        write_list(w, &self.channels, |w, ch| {
            w.write_i32(ch.channel);
            ch.value.write(w)
        })
    }
}

/// Broadcast message keyframe data (`BroadcastMessage`, :362-389): a string list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BroadcastMessage {
    /// Messages broadcast by the keyframe (:367).
    pub messages: Vec<Option<StringRef>>,
}

impl ChannelValue for BroadcastMessage {
    fn read(r: &mut Rd) -> Result<Self> {
        Ok(Self {
            messages: r.string_list()?,
        })
    }
    fn write(&self, w: &mut ChunkWriter) -> Result<()> {
        write_string_list(w, &self.messages)
    }
}

/// Moment keyframe data (`Moment`, :392-418): a string list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Moment {
    /// Events triggered by the keyframe (:397).
    pub events: Vec<Option<StringRef>>,
}

impl ChannelValue for Moment {
    fn read(r: &mut Rd) -> Result<Self> {
        Ok(Self {
            events: r.string_list()?,
        })
    }
    fn write(&self, w: &mut ChunkWriter) -> Result<()> {
        write_string_list(w, &self.events)
    }
}

/// Keyframe data that is a resource id (`ResourceData<T, ChunkT>`, :827-854). The
/// kind of resource follows from the track kind: game object for instance tracks,
/// sprite for graphic tracks, sequence for sequence tracks, particle system for
/// particle tracks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResourceData {
    /// Resource id, -1 for none (:832, UndertaleIO.cs:105-111).
    pub resource: i32,
}

impl ChannelValue for ResourceData {
    fn read(r: &mut Rd) -> Result<Self> {
        Ok(Self {
            resource: r.resource_id()?,
        })
    }
    fn write(&self, w: &mut ChunkWriter) -> Result<()> {
        w.write_i32(self.resource);
        Ok(())
    }
}

open_enum! {
    /// `AudioKeyframes.Data.SoundMode` (:893-897).
    SoundMode(i32) {
        PLAY_ONCE = 0,
        LOOPING = 1,
    }
}

/// Audio keyframe data (`AudioKeyframes.Data`, :889-925): a sound id, a zero word
/// (UndertaleModTool refuses anything else, :915), and the mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioData {
    /// Sound id (:832).
    pub resource: i32,
    /// Mode (:901).
    pub mode: SoundMode,
}

impl ChannelValue for AudioData {
    fn read(r: &mut Rd) -> Result<Self> {
        let resource = r.resource_id()?;
        if r.c.read_u32()? != 0 {
            return Err(parse_err("SEQN", "expected 0 in Audio keyframe (:915)"));
        }
        Ok(Self {
            resource,
            mode: SoundMode(r.c.read_i32()?),
        })
    }
    fn write(&self, w: &mut ChunkWriter) -> Result<()> {
        w.write_i32(self.resource);
        w.write_u32(0);
        w.write_i32(self.mode.0);
        Ok(())
    }
}

/// Keyframe data that is a plain i32 (`SimpleIntData`, :858-880): sprite frame
/// indices and booleans.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SimpleIntData {
    /// The value (:866).
    pub value: i32,
}

impl ChannelValue for SimpleIntData {
    fn read(r: &mut Rd) -> Result<Self> {
        Ok(Self {
            value: r.c.read_i32()?,
        })
    }
    fn write(&self, w: &mut ChunkWriter) -> Result<()> {
        w.write_i32(self.value);
        Ok(())
    }
}

/// String keyframe data (`StringKeyframes.Data`, :991-1013).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StringData {
    /// The string (:999).
    pub value: Option<StringRef>,
}

impl ChannelValue for StringData {
    fn read(r: &mut Rd) -> Result<Self> {
        Ok(Self {
            value: r.opt_string()?,
        })
    }
    fn write(&self, w: &mut ChunkWriter) -> Result<()> {
        w.write_opt_string(self.value);
        Ok(())
    }
}

open_enum! {
    /// `TextKeyframes.WrapMode` (:1246-1250).
    TextWrapMode(i32) {
        DEFAULT = 0,
        SPLIT_WORDS = 1,
    }
}

open_enum! {
    /// `TextKeyframes.Origin` (:1252-1264).
    TextOrigin(i32) {
        TOP_LEFT = 0,
        TOP_CENTER = 1,
        TOP_RIGHT = 2,
        MIDDLE_LEFT = 3,
        MIDDLE_CENTER = 4,
        MIDDLE_RIGHT = 5,
        BOTTOM_LEFT = 6,
        BOTTOM_CENTER = 7,
        BOTTOM_RIGHT = 8,
        CUSTOM = 9,
    }
}

/// The wrap mode and origin of a text keyframe (GameMaker 2024.14+, :1319-1323,
/// :1333-1337).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextWrapOrigin {
    pub wrap_mode: TextWrapMode,
    pub origin: TextOrigin,
}

/// Text keyframe data (`TextKeyframes.Data`, :1270-1351).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextData {
    /// Text to display (:1278).
    pub text: Option<StringRef>,
    /// Whether line wrapping is enabled (:1283).
    pub wrap: bool,
    /// The stored alignment word (:1273): horizontal in bits 0-7, vertical in bits 8-15
    /// (:1273, :1288-1301); see [`TextData::alignment_h`] and [`TextData::alignment_v`].
    pub alignment: i32,
    /// Font asset index (:1306).
    pub font_index: i32,
    /// Wrap mode and origin; present exactly from GameMaker 2024.14 (:1319-1323).
    pub wrap_origin: Option<TextWrapOrigin>,
}

impl TextData {
    /// Horizontal alignment (`AlignmentH`, :1296-1300).
    pub fn alignment_h(&self) -> i32 {
        self.alignment & 0xff
    }

    /// Vertical alignment (`AlignmentV`, :1288-1292).
    pub fn alignment_v(&self) -> i32 {
        (self.alignment >> 8) & 0xff
    }
}

impl ChannelValue for TextData {
    fn read(r: &mut Rd) -> Result<Self> {
        let text = r.opt_string()?;
        let wrap = r.bool32()?;
        let alignment = r.c.read_i32()?;
        let font_index = r.c.read_i32()?;
        let wrap_origin = if r.cx.version().is_at_least(2024, 14, 0, 0) {
            Some(TextWrapOrigin {
                wrap_mode: TextWrapMode(r.c.read_i32()?),
                origin: TextOrigin(r.c.read_i32()?),
            })
        } else {
            None
        };
        Ok(Self {
            text,
            wrap,
            alignment,
            font_index,
            wrap_origin,
        })
    }
    fn write(&self, w: &mut ChunkWriter) -> Result<()> {
        w.write_opt_string(self.text);
        w.write_bool32(self.wrap);
        w.write_i32(self.alignment);
        w.write_i32(self.font_index);
        if let Some(t) = gated(
            w.version().is_at_least(2024, 14, 0, 0),
            &self.wrap_origin,
            "SEQN",
            "text keyframe wrap mode/origin (2024.14+)",
        )? {
            w.write_i32(t.wrap_mode.0);
            w.write_i32(t.origin.0);
        }
        Ok(())
    }
}

/// Where a curve-capable keyframe value takes its curve from (`CurveData`,
/// :1018-1070): a u32 boolean, then either `-1` and an embedded curve, or the id
/// of an animation curve asset.
#[derive(Debug, Clone, PartialEq)]
pub enum CurveRef {
    /// `IsCurveEmbedded` is true (:1023): the curve is stored right here.
    Embedded(AnimationCurve),
    /// `IsCurveEmbedded` is false: the id of an ACRV curve, -1 for none (:1033).
    Asset(i32),
}

impl CurveRef {
    fn read(r: &mut Rd) -> Result<Self> {
        if r.bool32()? {
            if r.c.read_i32()? != -1 {
                return Err(parse_err(
                    "SEQN",
                    "expected -1 before an embedded curve (:1058)",
                ));
            }
            Ok(Self::Embedded(AnimationCurve::read(r, false)?.1))
        } else {
            Ok(Self::Asset(r.resource_id()?))
        }
    }

    fn write(&self, w: &mut ChunkWriter) -> Result<()> {
        match self {
            Self::Embedded(curve) => {
                w.write_bool32(true);
                w.write_i32(-1);
                curve.write(w, None)
            }
            Self::Asset(id) => {
                w.write_bool32(false);
                w.write_i32(*id);
                Ok(())
            }
        }
    }
}

/// Integer keyframe data with an optional curve (`IntData`, :1093-1121).
#[derive(Debug, Clone, PartialEq)]
pub struct IntData {
    /// The value (:1098).
    pub value: i32,
    /// The curve (:1018-1086).
    pub curve: CurveRef,
}

impl ChannelValue for IntData {
    fn read(r: &mut Rd) -> Result<Self> {
        Ok(Self {
            value: r.c.read_i32()?,
            curve: CurveRef::read(r)?,
        })
    }
    fn write(&self, w: &mut ChunkWriter) -> Result<()> {
        w.write_i32(self.value);
        self.curve.write(w)
    }
}

/// Float keyframe data with an optional curve (`RealData`, :1169-1197).
#[derive(Debug, Clone, PartialEq)]
pub struct RealData {
    /// The value (:1174).
    pub value: f32,
    /// The curve (:1018-1086).
    pub curve: CurveRef,
}

impl ChannelValue for RealData {
    fn read(r: &mut Rd) -> Result<Self> {
        Ok(Self {
            value: r.c.read_f32()?,
            curve: CurveRef::read(r)?,
        })
    }
    fn write(&self, w: &mut ChunkWriter) -> Result<()> {
        w.write_f32(self.value);
        self.curve.write(w)
    }
}

/// A keyframe store (`TrackKeyframes<T>`, :788-822): `align 4`, then a simple list of
/// keyframes.
#[derive(Debug, Clone, PartialEq)]
pub struct Keyframes<T> {
    pub keyframes: Vec<Keyframe<T>>,
}

impl<T> Keyframes<T> {
    fn read(r: &mut Rd) -> Result<Self>
    where
        T: ChannelValue,
    {
        read_align(r.c, 4, "SEQN")?;
        Ok(Self {
            keyframes: r.list(Keyframe::read)?,
        })
    }

    fn write(&self, w: &mut ChunkWriter) -> Result<()>
    where
        T: ChannelValue,
    {
        w.align(4);
        write_list(w, &self.keyframes, |w, k| k.write(w))
    }
}

/// A keyframe store with an interpolation word (`IntKeyframes` :1126-1164,
/// `RealKeyframes` :1202-1240): `align 4`, `i32 interpolation`, then the list.
#[derive(Debug, Clone, PartialEq)]
pub struct CurveKeyframes<T> {
    /// Interpolation mode: 0 none, 1 linear (:1131).
    pub interpolation: i32,
    pub keyframes: Vec<Keyframe<T>>,
}

impl<T> CurveKeyframes<T> {
    fn read(r: &mut Rd) -> Result<Self>
    where
        T: ChannelValue,
    {
        read_align(r.c, 4, "SEQN")?;
        Ok(Self {
            interpolation: r.c.read_i32()?,
            keyframes: r.list(Keyframe::read)?,
        })
    }

    fn write(&self, w: &mut ChunkWriter) -> Result<()>
    where
        T: ChannelValue,
    {
        w.align(4);
        w.write_i32(self.interpolation);
        write_list(w, &self.keyframes, |w, k| k.write(w))
    }
}

// ---------------------------------------------------------------------------
// Tracks.
// ---------------------------------------------------------------------------

open_enum! {
    /// `Track.TrackBuiltinName` (:426-446); 0 means "not applicable". Values outside
    /// this list occur in files.
    TrackBuiltinName(i32) {
        GAIN = 5,
        PITCH = 6,
        FALLOFF = 7,
        ROTATION = 8,
        BLEND_ADD = 9,
        BLEND_MULTIPLY = 10,
        MASK = 12,
        SUBJECT = 13,
        POSITION = 14,
        SCALE = 15,
        ORIGIN = 16,
        IMAGE_SPEED = 17,
        IMAGE_INDEX = 18,
        IMAGE_ANGLE = 8,
        IMAGE_BLEND = 10,
        FRAME_SIZE = 20,
        CHARACTER_SPACING = 21,
        LINE_SPACING = 22,
        PARAGRAPH_SPACING = 23,
    }
}

open_enum! {
    /// `Track.TrackTraits` flags (:451-456).
    TrackTraits(i32) {
        NONE = 0,
        CHILDREN_IGNORE_ORIGIN = 1,
    }
}

open_enum! {
    /// `UndertaleAnimationCurve.GraphTypeEnum` (Models/UndertaleAnimationCurve.cs:16-25).
    CurveGraphType(u32) {
        BEZIER = 0,
        GRAPH = 1,
    }
}

open_enum! {
    /// `UndertaleAnimationCurve.Channel.CurveType` (Models/UndertaleAnimationCurve.cs:129-142).
    CurveType(u32) {
        LINEAR = 0,
        SMOOTH = 1,
        BEZIER = 2,
    }
}

/// The two Bezier handles of a curve point (GameMaker 2.3.1+,
/// Models/UndertaleAnimationCurve.cs:266-278).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BezierHandles {
    pub x0: f32,
    pub y0: f32,
    pub x1: f32,
    pub y1: f32,
}

/// A point of an animation curve channel (`Channel.Point`,
/// Models/UndertaleAnimationCurve.cs:233-299).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CurvePoint {
    /// X coordinate (:238).
    pub x: f32,
    /// Y coordinate (:243).
    pub value: f32,
    /// Bezier handles. Present exactly from 2.3.1; before that the point stores a
    /// single zero word instead (:271-279, :288-296; a non-zero word is refused).
    pub bezier: Option<BezierHandles>,
}

/// A channel of an animation curve (`UndertaleAnimationCurve.Channel`,
/// Models/UndertaleAnimationCurve.cs:124-299).
#[derive(Debug, Clone, PartialEq)]
pub struct CurveChannel {
    /// Name (:146).
    pub name: Option<StringRef>,
    /// Interpolation type (:151).
    pub curve: CurveType,
    /// Resolution generated between control points (:156).
    pub iterations: u32,
    /// The points (:161).
    pub points: Vec<CurvePoint>,
}

/// An animation curve as embedded in sequences (`UndertaleAnimationCurve`,
/// Models/UndertaleAnimationCurve.cs:11-122). The ACRV chunk stores the same
/// object with a name; an embedded curve has none
/// (`includeName`, :54-61, :73-80).
#[derive(Debug, Clone, PartialEq)]
pub struct AnimationCurve {
    /// Graph type (:36).
    pub graph_type: CurveGraphType,
    /// The channels (:41).
    pub channels: Vec<CurveChannel>,
}

impl AnimationCurve {
    /// Read a curve; with `named` the curve starts with its name.
    fn read(r: &mut Rd, named: bool) -> Result<(Option<StringRef>, Self)> {
        let name = if named { r.opt_string()? } else { None };
        let graph_type = CurveGraphType(r.c.read_u32()?);
        let channels = r.list(|r| {
            let name = r.opt_string()?;
            let curve = CurveType(r.c.read_u32()?);
            let iterations = r.c.read_u32()?;
            let point_count = r.c.read_u32()?;
            if r.probe && !r.cx.version().is_at_least(2, 3, 1, 0) {
                // Channel.UnserializeChildObjectCount, Models/UndertaleAnimationCurve.cs:192-209.
                let back = r.c.position();
                if point_count > 0 {
                    r.c.skip(8)?;
                    if r.c.read_u32()? != 0 || r.c.read_u32()? == 0 {
                        set_gms2_version(r.cx, 2, 3, 1, 0);
                    }
                }
                r.c.seek(back);
            }
            let has_bezier = r.cx.version().is_at_least(2, 3, 1, 0);
            let mut points = Vec::new();
            for _ in 0..point_count {
                let x = r.c.read_f32()?;
                let value = r.c.read_f32()?;
                let bezier = if has_bezier {
                    Some(BezierHandles {
                        x0: r.c.read_f32()?,
                        y0: r.c.read_f32()?,
                        x1: r.c.read_f32()?,
                        y1: r.c.read_f32()?,
                    })
                } else {
                    let at = r.c.position();
                    if r.c.read_u32()? != 0 {
                        return Err(parse_err(
                            "SEQN",
                            format!(
                                "non-zero word at {at:#x} in a pre-2.3.1 curve point; \
                                 UndertaleModTool discards it (UndertaleAnimationCurve.cs:295-296)"
                            ),
                        ));
                    }
                    None
                };
                points.push(CurvePoint { x, value, bezier });
            }
            Ok(CurveChannel {
                name,
                curve,
                iterations,
                points,
            })
        })?;
        Ok((
            name,
            Self {
                graph_type,
                channels,
            },
        ))
    }

    /// Write a curve; with `name` the curve starts with it.
    fn write(&self, w: &mut ChunkWriter, name: Option<Option<StringRef>>) -> Result<()> {
        let has_bezier = w.version().is_at_least(2, 3, 1, 0);
        if let Some(name) = name {
            w.write_opt_string(name);
        }
        w.write_u32(self.graph_type.0);
        write_list(w, &self.channels, |w, ch| {
            w.write_opt_string(ch.name);
            w.write_u32(ch.curve.0);
            w.write_u32(ch.iterations);
            write_count(w, ch.points.len(), "SEQN")?;
            for p in &ch.points {
                w.write_f32(p.x);
                w.write_f32(p.value);
                match gated(
                    has_bezier,
                    &p.bezier,
                    "SEQN",
                    "curve point Bezier handles (2.3.1+)",
                )? {
                    Some(b) => {
                        w.write_f32(b.x0);
                        w.write_f32(b.y0);
                        w.write_f32(b.x1);
                        w.write_f32(b.y1);
                    }
                    None => w.write_u32(0),
                }
            }
            Ok(())
        })
    }
}

/// An animation curve owned by a track (`Track.OwnedResources`, :497-499): the
/// string `"GMAnimCurve"`, then the curve with its name (:530-537, :618-627).
#[derive(Debug, Clone, PartialEq)]
pub struct OwnedCurve {
    /// The `"GMAnimCurve"` marker string (`_gmAnimCurveString`, :510). Parsing checks
    /// its content (:621-623).
    pub type_name: StringRef,
    /// The curve's name.
    pub name: Option<StringRef>,
    /// The curve.
    pub curve: AnimationCurve,
}

/// The keyframe store of a track, chosen by its model name
/// (`Track.Serialize` :538-583, `Track.Unserialize` :629-676).
///
/// `GMAssetTrack` is refused: UndertaleModTool throws `NotImplementedException`
/// (:651-652) and no source gives its layout.
#[derive(Debug, Clone, PartialEq)]
pub enum TrackKind {
    /// A model name that UndertaleModTool's switch has no case for, such as
    /// `GMGroupTrack` and `GMClipMaskTrack` (named in its comment, :675): it reads
    /// and writes no keyframes. Nothing but that code establishes that other names
    /// (for example `GMClipMask_Mask` in the mindwave corpus) have none; the
    /// parser's strict contiguity checks are what would catch a name that does.
    NoKeyframes,
    /// `GMAudioTrack`.
    Audio(Keyframes<AudioData>),
    /// `GMInstanceTrack`.
    Instance(Keyframes<ResourceData>),
    /// `GMGraphicTrack`.
    Graphic(Keyframes<ResourceData>),
    /// `GMSequenceTrack`.
    Sequence(Keyframes<ResourceData>),
    /// `GMSpriteFramesTrack`.
    SpriteFrames(Keyframes<SimpleIntData>),
    /// `GMBoolTrack`.
    Bool(Keyframes<SimpleIntData>),
    /// `GMStringTrack`.
    String(Keyframes<StringData>),
    /// `GMColourTrack`.
    Colour(CurveKeyframes<IntData>),
    /// `GMRealTrack`.
    Real(CurveKeyframes<RealData>),
    /// `GMAudioEffectTrack` (stored like a real track).
    AudioEffect(CurveKeyframes<RealData>),
    /// `GMTextTrack` (GameMaker 2022.2+).
    Text(Keyframes<TextData>),
    /// `GMParticleTrack` (GameMaker 2023.2+).
    Particle(Keyframes<ResourceData>),
}

/// A track (`Track`, Models/UndertaleSequence.cs:422-780).
///
/// Layout (:513-538, :585-628): model name, name, builtin name, traits, creation flag,
/// tag/owned/sub-track counts, tags, owned curves, sub-tracks, then the keyframe store
/// that the model name selects.
#[derive(Debug, Clone, PartialEq)]
pub struct Track {
    /// The model name string (`ModelName`, :463), for example `"GMRealTrack"`.
    /// `kind` is the layout this name selects; the two must agree, which parsing
    /// guarantees and callers building a track by hand must uphold, since the
    /// text of a [`StringRef`] is not known to the serializer.
    pub model_name: StringRef,
    /// Name (`Name`, :468).
    pub name: Option<StringRef>,
    /// Builtin name, 0 if not applicable (`BuiltinName`, :473).
    pub builtin_name: TrackBuiltinName,
    /// Traits (`Traits`, :478).
    pub traits: TrackTraits,
    /// Creation track flag (`IsCreationTrack`, :484).
    pub is_creation_track: bool,
    /// Tags (`Tags`, :490).
    pub tags: Vec<i32>,
    /// Owned animation curves (`OwnedResources`, :505).
    pub owned_curves: Vec<OwnedCurve>,
    /// Sub-tracks (`Tracks`, :495).
    pub tracks: Vec<Track>,
    /// The keyframe store.
    pub kind: TrackKind,
}

impl Track {
    fn read(r: &mut Rd) -> Result<Self> {
        let ptr = r.c.read_u32()?;
        let (model_name, model_text) = r.string_text(ptr)?;
        let name = r.opt_string()?;
        let builtin_name = TrackBuiltinName(r.c.read_i32()?);
        let traits = TrackTraits(r.c.read_i32()?);
        let is_creation_track = r.bool32()?;
        let counts = [r.c.read_i32()?, r.c.read_i32()?, r.c.read_i32()?];
        if let Some(n) = counts.iter().find(|n| **n < 0) {
            return Err(parse_err("SEQN", format!("negative track list count {n}")));
        }
        let [tag_count, owned_count, track_count] = counts;
        let mut tags = Vec::new();
        for _ in 0..tag_count {
            tags.push(r.c.read_i32()?);
        }
        let mut owned_curves = Vec::new();
        for _ in 0..owned_count {
            let ptr = r.c.read_u32()?;
            let (type_name, text) = r.string_text(ptr)?;
            if text != "GMAnimCurve" {
                return Err(parse_err(
                    "SEQN",
                    format!("expected GMAnimCurve, found {text:?} (:621-623)"),
                ));
            }
            let (name, curve) = AnimationCurve::read(r, true)?;
            owned_curves.push(OwnedCurve {
                type_name,
                name,
                curve,
            });
        }
        let mut tracks = Vec::new();
        for _ in 0..track_count {
            tracks.push(Track::read(r)?);
        }
        let kind = match model_text.as_str() {
            "GMAudioTrack" => TrackKind::Audio(Keyframes::read(r)?),
            "GMInstanceTrack" => TrackKind::Instance(Keyframes::read(r)?),
            "GMGraphicTrack" => TrackKind::Graphic(Keyframes::read(r)?),
            "GMSequenceTrack" => TrackKind::Sequence(Keyframes::read(r)?),
            "GMSpriteFramesTrack" => TrackKind::SpriteFrames(Keyframes::read(r)?),
            "GMBoolTrack" => TrackKind::Bool(Keyframes::read(r)?),
            "GMStringTrack" => TrackKind::String(Keyframes::read(r)?),
            "GMColourTrack" => TrackKind::Colour(CurveKeyframes::read(r)?),
            "GMRealTrack" => TrackKind::Real(CurveKeyframes::read(r)?),
            "GMAudioEffectTrack" => TrackKind::AudioEffect(CurveKeyframes::read(r)?),
            "GMTextTrack" => {
                // Track.Unserialize, :666-669 (a real-pass site; see Seqn::detect_version).
                if r.probe && !r.cx.version().is_at_least(2022, 2, 0, 0) {
                    set_gms2_version(r.cx, 2022, 2, 0, 0);
                }
                TrackKind::Text(Keyframes::read(r)?)
            }
            "GMParticleTrack" => TrackKind::Particle(Keyframes::read(r)?),
            "GMAssetTrack" => {
                return Err(Error::Unsupported {
                    chunk: "SEQN",
                    message: "GMAssetTrack: UndertaleModTool throws NotImplementedException \
                              (Models/UndertaleSequence.cs:651-652); no source gives its layout"
                        .into(),
                })
            }
            _ => TrackKind::NoKeyframes,
        };
        Ok(Self {
            model_name,
            name,
            builtin_name,
            traits,
            is_creation_track,
            tags,
            owned_curves,
            tracks,
            kind,
        })
    }

    fn write(&self, w: &mut ChunkWriter) -> Result<()> {
        w.write_string(self.model_name);
        w.write_opt_string(self.name);
        w.write_i32(self.builtin_name.0);
        w.write_i32(self.traits.0);
        w.write_bool32(self.is_creation_track);
        let count = |len: usize| {
            i32::try_from(len)
                .map_err(|_| parse_err("SEQN", "track list length does not fit in i32"))
        };
        w.write_i32(count(self.tags.len())?);
        w.write_i32(count(self.owned_curves.len())?);
        w.write_i32(count(self.tracks.len())?);
        for t in &self.tags {
            w.write_i32(*t);
        }
        for oc in &self.owned_curves {
            w.write_string(oc.type_name);
            oc.curve.write(w, Some(oc.name))?;
        }
        for t in &self.tracks {
            t.write(w)?;
        }
        match &self.kind {
            TrackKind::NoKeyframes => Ok(()),
            TrackKind::Audio(k) => k.write(w),
            TrackKind::Instance(k) | TrackKind::Graphic(k) | TrackKind::Sequence(k) => k.write(w),
            TrackKind::Particle(k) => k.write(w),
            TrackKind::SpriteFrames(k) | TrackKind::Bool(k) => k.write(w),
            TrackKind::String(k) => k.write(w),
            TrackKind::Colour(k) => k.write(w),
            TrackKind::Real(k) | TrackKind::AudioEffect(k) => k.write(w),
            TrackKind::Text(k) => k.write(w),
        }
    }
}
