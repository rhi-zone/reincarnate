//! ROOM chunk: every room of the game, with its backgrounds, views, instances,
//! tiles and (GameMaker Studio 2) layers.
//!
//! Layout: `UndertaleChunkROOM` (UndertaleChunks.cs:1348-1631) over
//! `UndertaleListChunk<UndertaleRoom>` (UndertaleChunkTypes.cs:221-255), so the
//! chunk is an `UndertalePointerList<UndertaleRoom>` (UndertaleLists.cs:398-686):
//! `u32 count`, `count x u32 pointer` (0 = removed object, 2024.11+), then the
//! rooms back to back in order. Each room (Models/UndertaleRoom.cs:301-446) is its
//! header followed by its sub-lists, each laid out right after the previous one in
//! the order UMT's `Serialize` writes them; this module checks that every pointer
//! lands exactly where that layout puts the object (UMT's reader warns and
//! realigns, `UndertaleIO.cs:641-660`, which can lose data; here it is an error).
//!
//! Sub-objects are owned exactly once by the structure that points at them:
//! UMT's object pool (`UndertaleIO.cs:819-939`) allows a pointer target to be
//! written once only (`objectPool.Add` throws on a second write), so no sub-object
//! of this chunk is shared between owners and a tree of owned values round-trips.
//!
//! The helpers at the top (`pub(crate)`) are shared by the OBJT and UILR modules.
//!
//! UndertaleModTool citations in this crate refer to commit
//! f43e12c445c37d50dc6244caa12ccab232983f3f of UnderminersTeam/UndertaleModTool.

use crate::chunk::{ChunkData, ChunkSlice};
use crate::context::ParseCx;
use crate::cursor::Cursor;
use crate::error::{Error, Result};
use crate::string_table::StringRef;
use crate::version::{FormatVersion, RuntimeVersion};
use crate::writer::ChunkWriter;

// ---------------------------------------------------------------------------
// Shared reading and writing helpers (also used by objt.rs and uilr.rs)
// ---------------------------------------------------------------------------

/// Where a list or field lives, for error messages.
#[derive(Clone, Copy)]
pub(crate) struct Site {
    pub chunk: &'static str,
    pub what: &'static str,
}

fn parse_err(site: Site, message: String) -> Error {
    Error::Parse {
        context: site.chunk,
        message: format!("{}: {message}", site.what),
    }
}

/// Define an enum over an integer field that UndertaleModTool casts without
/// validating (`(Enum)reader.ReadInt32()`); an undefined value is refused when
/// parsing instead of being invented as a variant.
macro_rules! int_enum {
    (
        $(#[$meta:meta])*
        $vis:vis enum $name:ident : $repr:ty {
            $( $(#[$vmeta:meta])* $variant:ident = $value:expr ),+ $(,)?
        }
    ) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        $vis enum $name {
            $( $(#[$vmeta])* $variant ),+
        }

        impl $name {
            /// The variant for a raw field value; an undefined value is an error.
            pub(crate) fn from_raw(raw: $repr, site: $crate::chunks::room::Site) -> $crate::error::Result<Self> {
                match raw {
                    $( $value => Ok(Self::$variant), )+
                    other => Err($crate::error::Error::Parse {
                        context: site.chunk,
                        message: format!(
                            "{}: {other} is not a defined {} value",
                            site.what,
                            stringify!($name)
                        ),
                    }),
                }
            }

            /// The raw field value.
            pub fn to_raw(self) -> $repr {
                match self {
                    $( Self::$variant => $value ),+
                }
            }
        }
    };
}
pub(crate) use int_enum;

/// A boolean field: a u32 that must be 0 or 1 (`UndertaleReader.ReadBoolean`,
/// UndertaleIO.cs:366-375).
pub(crate) fn read_bool(c: &mut Cursor, site: Site) -> Result<bool> {
    match c.read_u32()? {
        0 => Ok(false),
        1 => Ok(true),
        other => Err(parse_err(
            site,
            format!("boolean field holds {other}; UndertaleModTool accepts only 0 and 1"),
        )),
    }
}

/// A resource id (`UndertaleResourceById.UnserializeById`, UndertaleIO.cs:103-109):
/// -1 is "none", anything below is invalid.
pub(crate) fn read_id(c: &mut Cursor, site: Site) -> Result<i32> {
    let id = c.read_i32()?;
    if id < -1 {
        return Err(parse_err(
            site,
            format!("resource id {id} is invalid (UndertaleIO.cs:105-106)"),
        ));
    }
    Ok(id)
}

pub(crate) fn write_id(w: &mut ChunkWriter, id: i32, site: Site) -> Result<()> {
    if id < -1 {
        return Err(parse_err(
            site,
            format!("resource id {id} is invalid (UndertaleIO.cs:105-106)"),
        ));
    }
    w.write_i32(id);
    Ok(())
}

/// A string reference that must not be null.
pub(crate) fn read_str(cx: &ParseCx, c: &mut Cursor) -> Result<StringRef> {
    cx.string(c.read_u32()?)
}

/// A string reference where 0 is "no string".
pub(crate) fn read_opt_str(cx: &ParseCx, c: &mut Cursor) -> Result<Option<StringRef>> {
    cx.opt_string(c.read_u32()?)
}

/// A count of `elem_bytes`-sized elements that must fit in the rest of the file.
pub(crate) fn read_count(c: &mut Cursor, elem_bytes: usize, site: Site) -> Result<usize> {
    let count = c.read_u32()? as usize;
    match count.checked_mul(elem_bytes) {
        Some(n) if n <= c.remaining() => Ok(count),
        _ => Err(parse_err(
            site,
            format!(
                "count {count} of {elem_bytes}-byte elements exceeds the {} bytes left in the file",
                c.remaining()
            ),
        )),
    }
}

/// The pointer `ptr` must be where the next object starts.
pub(crate) fn expect_at(c: &Cursor, ptr: u32, site: Site) -> Result<()> {
    if ptr as usize != c.position() {
        return Err(parse_err(
            site,
            format!(
                "pointer {ptr:#x} does not point at the next object ({:#x}); UndertaleModTool \
                 would realign (UndertaleIO.cs:648-652), which can lose data",
                c.position()
            ),
        ));
    }
    Ok(())
}

/// Read an `UndertalePointerList` (UndertaleLists.cs:493-585) whose slots are all
/// present: `u32 count`, the pointers, then the objects back to back.
///
/// A null slot in a nested list is refused: UndertaleModTool reads it as a null
/// object but then dereferences the elements unconditionally (for example
/// UndertaleRoom.cs:405-412, 512-518, UndertaleGameObject.cs:275-285), so such a
/// file is not one it can process; no source establishes what the slot would mean.
pub(crate) fn read_ptr_list<T>(
    c: &mut Cursor,
    site: Site,
    mut f: impl FnMut(&mut Cursor) -> Result<T>,
) -> Result<Vec<T>> {
    let count = read_count(c, 4, site)?;
    let mut ptrs = Vec::with_capacity(count);
    for _ in 0..count {
        ptrs.push(c.read_u32()?);
    }
    let mut out = Vec::with_capacity(count);
    for (i, &p) in ptrs.iter().enumerate() {
        if p == 0 {
            return Err(Error::Unsupported {
                chunk: site.chunk,
                message: format!(
                    "{}: null pointer in slot {i} of a nested pointer list; UndertaleModTool \
                     dereferences list elements without a null check, and no source says what a \
                     removed element would mean here",
                    site.what
                ),
            });
        }
        expect_at(c, p, site)?;
        out.push(f(c)?);
    }
    Ok(out)
}

/// Read an `UndertalePointerList` that may contain null slots (removed objects,
/// 2024.11+; UndertaleLists.cs:504-523). A null slot is `None` and writes no object.
pub(crate) fn read_nullable_ptr_list<T>(
    c: &mut Cursor,
    site: Site,
    mut f: impl FnMut(&mut Cursor) -> Result<T>,
) -> Result<Vec<Option<T>>> {
    let count = read_count(c, 4, site)?;
    let mut ptrs = Vec::with_capacity(count);
    for _ in 0..count {
        ptrs.push(c.read_u32()?);
    }
    let mut out = Vec::with_capacity(count);
    for &p in &ptrs {
        if p == 0 {
            out.push(None);
        } else {
            expect_at(c, p, site)?;
            out.push(Some(f(c)?));
        }
    }
    Ok(out)
}

/// Read an `UndertaleSimpleList` (UndertaleLists.cs:127-147): `u32 count`, then the
/// elements inline.
pub(crate) fn read_simple_list<T>(
    c: &mut Cursor,
    elem_bytes: usize,
    site: Site,
    mut f: impl FnMut(&mut Cursor) -> Result<T>,
) -> Result<Vec<T>> {
    let count = read_count(c, elem_bytes, site)?;
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        out.push(f(c)?);
    }
    Ok(out)
}

/// Write a nested `UndertalePointerList` (UndertaleLists.cs:422-490): count, one
/// pointer slot per element, then the elements back to back.
pub(crate) fn write_ptr_list<T>(
    w: &mut ChunkWriter,
    items: &[T],
    mut f: impl FnMut(&mut ChunkWriter, &T) -> Result<()>,
) -> Result<()> {
    w.write_u32(list_len(items.len())?);
    let slots = w.reserve_slots(items.len());
    for (i, item) in items.iter().enumerate() {
        w.patch_slot_here(slots, i)?;
        f(w, item)?;
    }
    Ok(())
}

/// Write an `UndertaleSimpleList` (UndertaleLists.cs:105-124).
pub(crate) fn write_simple_list<T>(
    w: &mut ChunkWriter,
    items: &[T],
    mut f: impl FnMut(&mut ChunkWriter, &T) -> Result<()>,
) -> Result<()> {
    w.write_u32(list_len(items.len())?);
    for item in items {
        f(w, item)?;
    }
    Ok(())
}

pub(crate) fn list_len(n: usize) -> Result<u32> {
    u32::try_from(n).map_err(|_| Error::Parse {
        context: "list",
        message: format!("list length {n} does not fit in u32"),
    })
}

/// Whether a version-gated field must be present; refuse a value whose presence
/// disagrees with the version it is being written under.
pub(crate) fn gated<T>(
    field: &Option<T>,
    required: bool,
    site: Site,
    version: FormatVersion,
) -> Result<Option<&T>> {
    match (field, required) {
        (Some(v), true) => Ok(Some(v)),
        (None, false) => Ok(None),
        (None, true) => Err(parse_err(
            site,
            format!(
                "the field exists in this version ({:?}) and must be set",
                version.runtime
            ),
        )),
        (Some(_), false) => Err(parse_err(
            site,
            format!(
                "the field does not exist in this version ({:?}) and must be unset",
                version.runtime
            ),
        )),
    }
}

/// After the last object of a list chunk, only zero padding may remain.
pub(crate) fn finish_chunk(
    cx: &ParseCx,
    c: &Cursor,
    chunk: ChunkSlice,
    name: &'static str,
) -> Result<()> {
    let pos = c.position();
    if pos > chunk.end {
        return Err(Error::Parse {
            context: name,
            message: format!(
                "objects extend to {pos:#x}, past the chunk end {:#x}",
                chunk.end
            ),
        });
    }
    if let Some(i) = cx.file()[pos..chunk.end].iter().position(|&b| b != 0) {
        return Err(Error::Parse {
            context: name,
            message: format!(
                "non-zero byte {:#04x} at {:#x}, after the last object (which ends at {pos:#x})",
                cx.file()[pos + i],
                pos + i
            ),
        });
    }
    Ok(())
}

/// `SetGMS2Version(major, minor, release, build)` (UndertaleData.cs:532-546): sets
/// the runtime version exactly; the branch is left alone.
pub(crate) fn set_gms2_version(cx: &ParseCx, major: u32, minor: u32, release: u32, build: u32) {
    let mut v = cx.version();
    v.runtime = RuntimeVersion::new(major, minor, release, build);
    cx.set_version(v);
}

/// A null slot in an `UndertalePointerList` of a GMS2 file means the file was built
/// by 2024.11 or later (UndertaleLists.cs:513-519 reading, 606-612 counting).
fn note_null_pointer(cx: &ParseCx) {
    let v = cx.version();
    if v.is_gms2() && !v.is_at_least(2024, 11, 0, 0) {
        set_gms2_version(cx, 2024, 11, 0, 0);
    }
}

/// The pointer array of an `UndertalePointerList` as UMT's object-counting pass
/// reads it (UndertaleLists.cs:588-629): nulls are noted and dropped.
pub(crate) fn probe_pointers(cx: &ParseCx, c: &mut Cursor) -> Result<Vec<u32>> {
    let count = c.read_u32()? as usize;
    if count == 0 {
        return Ok(Vec::new());
    }
    if count.checked_mul(4).is_none_or(|n| n > c.remaining()) {
        return Err(Error::Parse {
            context: "version probe",
            message: format!("pointer list of {count} entries exceeds the file"),
        });
    }
    let mut ptrs = Vec::with_capacity(count);
    for _ in 0..count {
        match c.read_u32()? {
            0 => note_null_pointer(cx),
            p => ptrs.push(p),
        }
    }
    Ok(ptrs)
}

// ---------------------------------------------------------------------------
// Enumerations
// ---------------------------------------------------------------------------

/// Room flags (`UndertaleRoom.RoomEntryFlags`, UndertaleRoom.cs:24-57). The field is
/// a `[Flags]` enum that UMT casts from the raw `u32` without validation, so the
/// field stays a `u32`; these are the defined bits.
pub mod room_flags {
    /// The room has views enabled.
    pub const ENABLE_VIEWS: u32 = 1;
    /// Clears the application surface with the window colour before drawing each frame.
    pub const CLEAR_VIEW_BACKGROUND: u32 = 2;
    /// The room does not clear the display buffer.
    pub const DO_NOT_CLEAR_DISPLAY_BUFFER: u32 = 4;
    /// The room was made in GameMaker Studio 2.3 or above.
    pub const IS_GMS2_3: u32 = 65536;
    /// The room was made in GameMaker Studio 2 or above.
    pub const IS_GMS2: u32 = 131072;
    /// The room was made in GameMaker 2024.13 or above.
    pub const IS_GM2024_13: u32 = 262144;
}

int_enum! {
    /// `AnimationSpeedType` (UndertaleRoom.cs:2855-2859).
    pub enum AnimationSpeedType: u32 {
        /// Frames per second.
        Fps = 0,
        /// Frames per game frame.
        FramesPerGameFrame = 1,
    }
}

int_enum! {
    /// `EffectProperty.PropertyType` (UndertaleRoom.cs:2329-2334).
    pub enum EffectPropertyKind: i32 {
        Real = 0,
        Color = 1,
        Sampler = 2,
    }
}

int_enum! {
    /// `UndertaleSequence.TextKeyframes.WrapMode` (UndertaleSequence.cs:1247-1251).
    pub enum TextWrapMode: i32 {
        Default = 0,
        SplitWords = 1,
    }
}

int_enum! {
    /// `UndertaleSequence.TextKeyframes.Origin` (UndertaleSequence.cs:1253-1265).
    pub enum TextOrigin: i32 {
        TopLeft = 0,
        TopCenter = 1,
        TopRight = 2,
        MiddleLeft = 3,
        MiddleCenter = 4,
        MiddleRight = 5,
        BottomLeft = 6,
        BottomCenter = 7,
        BottomRight = 8,
        Custom = 9,
    }
}

const SITE_ROOM: Site = Site {
    chunk: "ROOM",
    what: "room list",
};

// ---------------------------------------------------------------------------
// Types
// ---------------------------------------------------------------------------

/// A background as used in a room (`UndertaleRoom.Background`,
/// UndertaleRoom.cs:659-830; GameMaker Studio 1 rooms).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoomBackground {
    /// Whether the background is enabled.
    pub enabled: bool,
    /// Whether it is drawn as a foreground.
    pub foreground: bool,
    /// Id of the BGND resource, -1 for none.
    pub background_id: i32,
    /// X position in the room.
    pub x: i32,
    /// Y position in the room.
    pub y: i32,
    /// Raw horizontal tiling flag; 0 is "not tiled", any other value "tiled"
    /// (the `tileX` field, UndertaleRoom.cs:724, 751).
    pub tile_x: i32,
    /// Raw vertical tiling flag (the `tileY` field).
    pub tile_y: i32,
    /// Horizontal scroll speed.
    pub speed_x: i32,
    /// Vertical scroll speed.
    pub speed_y: i32,
    /// Whether the background is stretched to the room.
    pub stretch: bool,
}

/// A view as used in a room (`UndertaleRoom.View`, UndertaleRoom.cs:835-964).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RoomView {
    pub enabled: bool,
    pub view_x: i32,
    pub view_y: i32,
    pub view_width: i32,
    pub view_height: i32,
    pub port_x: i32,
    pub port_y: i32,
    pub port_width: i32,
    pub port_height: i32,
    /// Horizontal border of the view for following.
    pub border_x: u32,
    /// Vertical border of the view for following.
    pub border_y: u32,
    pub speed_x: i32,
    pub speed_y: i32,
    /// Id of the OBJT resource the view follows, -1 for none.
    pub object_id: i32,
}

/// An object instance placed in a room (`UndertaleRoom.GameObject`,
/// UndertaleRoom.cs:969-1181).
#[derive(Debug, Clone, PartialEq)]
pub struct RoomObject {
    /// X position in the room.
    pub x: i32,
    /// Y position in the room.
    pub y: i32,
    /// Id of the OBJT resource.
    pub object_id: i32,
    /// Instance id.
    pub instance_id: u32,
    /// Id of the CODE entry run at creation, -1 for none.
    pub creation_code_id: i32,
    /// Horizontal scale.
    pub scale_x: f32,
    /// Vertical scale.
    pub scale_y: f32,
    /// Image speed. Present from 2.2.2.302 (UndertaleRoom.cs:1127-1131, 1148-1152).
    pub image_speed: Option<f32>,
    /// Image index. Present from 2.2.2.302.
    pub image_index: Option<i32>,
    /// Blend colour.
    pub color: u32,
    /// Rotation in degrees (stored as the bit pattern of an `f32`; `FloatAsInt`).
    pub rotation: f32,
    /// Id of the CODE entry run before creation. Present when the bytecode
    /// version is 16 or higher (UndertaleRoom.cs:1134-1135, 1155-1156).
    pub pre_create_code_id: Option<i32>,
}

/// A tile placed in a room (`UndertaleRoom.Tile`, UndertaleRoom.cs:1186-1376).
#[derive(Debug, Clone, PartialEq)]
pub struct RoomTile {
    pub x: i32,
    pub y: i32,
    /// Id of the sprite (GameMaker Studio 2) or of the background (GameMaker Studio 1)
    /// the tile is cut from (`spriteMode == IsGameMaker2()`, UndertaleRoom.cs:1346-1350).
    pub definition_id: i32,
    /// X position in the source image.
    pub source_x: i32,
    /// Y position in the source image.
    pub source_y: i32,
    pub width: u32,
    pub height: u32,
    pub tile_depth: i32,
    pub instance_id: u32,
    pub scale_x: f32,
    pub scale_y: f32,
    pub color: u32,
}

/// An effect property (`EffectProperty`, UndertaleRoom.cs:2324-2364).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EffectProperty {
    pub kind: EffectPropertyKind,
    pub name: StringRef,
    pub value: Option<StringRef>,
}

/// The per-layer effect fields present from 2022.1 (UndertaleRoom.cs:1505-1510).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LayerEffect {
    pub enabled: bool,
    pub effect_type: Option<StringRef>,
    pub properties: Vec<EffectProperty>,
}

/// Data of a tile layer (`LayerTilesData`, UndertaleRoom.cs:1661-1999).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LayerTiles {
    /// Id of the BGND resource (the tileset), -1 for none.
    pub background_id: i32,
    pub tiles_x: u32,
    pub tiles_y: u32,
    /// `tiles_x * tiles_y` tile ids, row by row. From 2024.2 the file stores them run
    /// length encoded (UndertaleRoom.cs:1801-1988); the encoding is a function of
    /// this value and the version, so it is not a field.
    pub tile_data: Vec<u32>,
}

/// Data of a background layer (`LayerBackgroundData`, UndertaleRoom.cs:2001-2100).
#[derive(Debug, Clone, PartialEq)]
pub struct LayerBackground {
    pub visible: bool,
    pub foreground: bool,
    /// Id of the SPRT resource, -1 for none.
    pub sprite_id: i32,
    pub tiled_horizontally: bool,
    pub tiled_vertically: bool,
    pub stretch: bool,
    pub color: u32,
    pub first_frame: f32,
    pub animation_speed: f32,
    pub animation_speed_type: AnimationSpeedType,
}

/// A sprite instance on an assets layer or UI node (`SpriteInstance`,
/// UndertaleRoom.cs:2366-2508).
#[derive(Debug, Clone, PartialEq)]
pub struct SpriteInstance {
    pub name: StringRef,
    /// Id of the SPRT resource, -1 for none.
    pub sprite_id: i32,
    pub x: i32,
    pub y: i32,
    pub scale_x: f32,
    pub scale_y: f32,
    pub color: u32,
    pub animation_speed: f32,
    pub animation_speed_type: AnimationSpeedType,
    pub frame_index: f32,
    pub rotation: f32,
}

/// A sequence instance (`SequenceInstance`, UndertaleRoom.cs:2510-2577).
#[derive(Debug, Clone, PartialEq)]
pub struct SequenceInstance {
    pub name: StringRef,
    /// Id of the SEQN resource, -1 for none.
    pub sequence_id: i32,
    pub x: i32,
    pub y: i32,
    pub scale_x: f32,
    pub scale_y: f32,
    pub color: u32,
    pub animation_speed: f32,
    pub animation_speed_type: AnimationSpeedType,
    pub frame_index: f32,
    pub rotation: f32,
}

/// A particle system instance (`ParticleSystemInstance`, UndertaleRoom.cs:2579-2689).
#[derive(Debug, Clone, PartialEq)]
pub struct ParticleSystemInstance {
    pub name: StringRef,
    /// Instance id. Present from 2024.14 (UndertaleRoom.cs:2619-2620, 2634-2642).
    pub instance_id: Option<i32>,
    /// Id of the PSYS resource, -1 for none.
    pub particle_system_id: i32,
    pub x: i32,
    pub y: i32,
    pub scale_x: f32,
    pub scale_y: f32,
    pub color: u32,
    pub rotation: f32,
}

/// A text item instance (`TextItemInstance`, UndertaleRoom.cs:2691-2825).
#[derive(Debug, Clone, PartialEq)]
pub struct TextItemInstance {
    pub name: StringRef,
    pub x: i32,
    pub y: i32,
    /// Id of the FONT resource, -1 for none.
    pub font_id: i32,
    pub scale_x: f32,
    pub scale_y: f32,
    pub rotation: f32,
    pub color: u32,
    pub origin_x: f32,
    pub origin_y: f32,
    pub text: Option<StringRef>,
    pub alignment: i32,
    pub char_spacing: f32,
    pub line_spacing: f32,
    /// Present from 2024.14 (UndertaleRoom.cs:2748-2749, 2777-2778).
    pub paragraph_spacing: Option<f32>,
    pub frame_width: f32,
    pub frame_height: f32,
    pub wrap: bool,
    /// Present from 2024.14 (UndertaleRoom.cs:2753-2757, 2782-2786).
    pub wrap_mode: Option<TextWrapMode>,
    /// Present from 2024.14.
    pub origin: Option<TextOrigin>,
}

/// Data of an assets layer (`LayerAssetsData`, UndertaleRoom.cs:2103-2264).
///
/// All pointers are read first, then the lists they point at in the same order
/// (UndertaleRoom.cs:2118-2144, 2147-2179).
#[derive(Debug, Clone, PartialEq)]
pub struct LayerAssets {
    pub legacy_tiles: Vec<RoomTile>,
    pub sprites: Vec<SpriteInstance>,
    /// From 2.3 (UndertaleRoom.cs:2122).
    pub sequences: Option<Vec<SequenceInstance>>,
    /// From 2.3 to before 2.3.2 (UndertaleRoom.cs:2125); "removed in 2.3.2, before never used".
    pub nine_slices: Option<Vec<SpriteInstance>>,
    /// From 2.3 on non-LTS branches that are 2023.2 or later (UndertaleRoom.cs:2127).
    pub particle_systems: Option<Vec<ParticleSystemInstance>>,
    /// From 2.3 and 2024.6 (UndertaleRoom.cs:2129).
    pub text_items: Option<Vec<TextItemInstance>>,
}

/// Data of an effect layer before 2022.1 (`LayerEffectData`, UndertaleRoom.cs:2267-2320).
/// From 2022.1 the effect lives in [`Layer::effect`] and the layer has no data
/// object (UndertaleRoom.cs:1552-1555, 2280-2281).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EffectData {
    pub effect_type: Option<StringRef>,
    pub properties: Vec<EffectProperty>,
}

/// The type-specific part of a layer (`LayerType` and `Layer.Data`,
/// UndertaleRoom.cs:1382-1416, 1493-1558).
#[derive(Debug, Clone, PartialEq)]
pub enum LayerData {
    /// Layer type 0: a path layer; no data.
    Path,
    /// Layer type 7: a path layer, 2024.13+ only per UMT's doc; no data.
    Path2,
    /// Layer type 2: instance ids in the room's object list (UndertaleRoom.cs:1606-1659).
    Instances(Vec<u32>),
    /// Layer type 4.
    Tiles(LayerTiles),
    /// Layer type 1.
    Background(LayerBackground),
    /// Layer type 3.
    Assets(LayerAssets),
    /// Layer type 6; `Some` before 2022.1, `None` from then on.
    Effect(Option<EffectData>),
}

/// A room layer (`UndertaleRoom.Layer`, UndertaleRoom.cs:1422-1558).
#[derive(Debug, Clone, PartialEq)]
pub struct Layer {
    pub name: StringRef,
    pub id: u32,
    pub depth: i32,
    pub x_offset: f32,
    pub y_offset: f32,
    pub h_speed: f32,
    pub v_speed: f32,
    pub visible: bool,
    /// From 2022.1 (UndertaleRoom.cs:1505-1510).
    pub effect: Option<LayerEffect>,
    pub data: LayerData,
}

/// A room entry in the ROOM chunk (`UndertaleRoom`, UndertaleRoom.cs:19-446).
#[derive(Debug, Clone, PartialEq)]
pub struct RoomEntry {
    /// The room name.
    pub name: StringRef,
    /// The room caption (legacy, pre GameMaker: Studio).
    pub caption: Option<StringRef>,
    /// Room width in pixels.
    pub width: u32,
    /// Room height in pixels.
    pub height: u32,
    /// Room speed in steps per second.
    pub speed: u32,
    /// Whether the room is persistent.
    pub persistent: bool,
    /// The background colour as stored. UMT forces the alpha byte to 255 when reading
    /// and clears it when writing (`BackgroundColor ^ 0xFF000000`,
    /// UndertaleRoom.cs:309, 364), so it round-trips only if the stored alpha is 0;
    /// this field keeps the stored bits.
    pub background_color: u32,
    /// Whether the display buffer is cleared with the window colour.
    pub draw_background_color: bool,
    /// Id of the CODE entry run at room creation, -1 for none.
    pub creation_code_id: i32,
    /// Room flags; see [`room_flags`].
    pub flags: u32,
    /// The room's backgrounds.
    pub backgrounds: Vec<RoomBackground>,
    /// The room's views.
    pub views: Vec<RoomView>,
    /// The object instances placed in the room.
    pub objects: Vec<RoomObject>,
    /// The tiles placed in the room.
    pub tiles: Vec<RoomTile>,
    /// Instance creation order ids. Present from 2024.13 (UndertaleRoom.cs:317-321,
    /// 372-375, 2830-2852).
    pub instance_creation_order_ids: Option<Vec<u32>>,
    /// Whether the room has a physics world (the `World` field).
    pub physics_world: bool,
    /// Physics world top (the `Top` field).
    pub physics_top: u32,
    /// Physics world left (the `Left` field).
    pub physics_left: u32,
    /// Physics world right (the `Right` field).
    pub physics_right: u32,
    /// Physics world bottom (the `Bottom` field).
    pub physics_bottom: u32,
    pub physics_gravity_x: f32,
    pub physics_gravity_y: f32,
    pub physics_pixels_to_meters: f32,
    /// The room's layers. Present in GameMaker Studio 2 files (UndertaleRoom.cs:331-333, 385-388).
    pub layers: Option<Vec<Layer>>,
    /// Ids of the SEQN resources used by the room. Present from 2.3
    /// (UndertaleRoom.cs:388-391).
    pub sequences: Option<Vec<i32>>,
}

/// Parsed ROOM chunk.
#[derive(Debug, Clone, PartialEq)]
pub struct Room {
    /// Room entries; `None` is a removed room (a null pointer slot, 2024.11+).
    pub rooms: Vec<Option<RoomEntry>>,
}

// ---------------------------------------------------------------------------
// Parsing
// ---------------------------------------------------------------------------

fn site(what: &'static str) -> Site {
    Site {
        chunk: "ROOM",
        what,
    }
}

fn parse_background(c: &mut Cursor) -> Result<RoomBackground> {
    let s = site("background");
    Ok(RoomBackground {
        enabled: read_bool(c, s)?,
        foreground: read_bool(c, s)?,
        background_id: read_id(c, s)?,
        x: c.read_i32()?,
        y: c.read_i32()?,
        tile_x: c.read_i32()?,
        tile_y: c.read_i32()?,
        speed_x: c.read_i32()?,
        speed_y: c.read_i32()?,
        stretch: read_bool(c, s)?,
    })
}

fn write_background(w: &mut ChunkWriter, b: &RoomBackground) -> Result<()> {
    let s = site("background");
    w.write_bool32(b.enabled);
    w.write_bool32(b.foreground);
    write_id(w, b.background_id, s)?;
    w.write_i32(b.x);
    w.write_i32(b.y);
    w.write_i32(b.tile_x);
    w.write_i32(b.tile_y);
    w.write_i32(b.speed_x);
    w.write_i32(b.speed_y);
    w.write_bool32(b.stretch);
    Ok(())
}

fn parse_view(c: &mut Cursor) -> Result<RoomView> {
    let s = site("view");
    Ok(RoomView {
        enabled: read_bool(c, s)?,
        view_x: c.read_i32()?,
        view_y: c.read_i32()?,
        view_width: c.read_i32()?,
        view_height: c.read_i32()?,
        port_x: c.read_i32()?,
        port_y: c.read_i32()?,
        port_width: c.read_i32()?,
        port_height: c.read_i32()?,
        border_x: c.read_u32()?,
        border_y: c.read_u32()?,
        speed_x: c.read_i32()?,
        speed_y: c.read_i32()?,
        object_id: read_id(c, s)?,
    })
}

fn write_view(w: &mut ChunkWriter, v: &RoomView) -> Result<()> {
    w.write_bool32(v.enabled);
    w.write_i32(v.view_x);
    w.write_i32(v.view_y);
    w.write_i32(v.view_width);
    w.write_i32(v.view_height);
    w.write_i32(v.port_x);
    w.write_i32(v.port_y);
    w.write_i32(v.port_width);
    w.write_i32(v.port_height);
    w.write_u32(v.border_x);
    w.write_u32(v.border_y);
    w.write_i32(v.speed_x);
    w.write_i32(v.speed_y);
    write_id(w, v.object_id, site("view"))
}

pub(crate) fn parse_room_object(cx: &ParseCx, c: &mut Cursor) -> Result<RoomObject> {
    let v = cx.version();
    let s = site("room object");
    let x = c.read_i32()?;
    let y = c.read_i32()?;
    let object_id = read_id(c, s)?;
    let instance_id = c.read_u32()?;
    let creation_code_id = read_id(c, s)?;
    let scale_x = c.read_f32()?;
    let scale_y = c.read_f32()?;
    let (image_speed, image_index) = if v.is_at_least(2, 2, 2, 302) {
        (Some(c.read_f32()?), Some(c.read_i32()?))
    } else {
        (None, None)
    };
    let color = c.read_u32()?;
    let rotation = f32::from_bits(c.read_u32()?);
    let pre_create_code_id = if v.bytecode.0 >= 16 {
        Some(read_id(c, s)?)
    } else {
        None
    };
    Ok(RoomObject {
        x,
        y,
        object_id,
        instance_id,
        creation_code_id,
        scale_x,
        scale_y,
        image_speed,
        image_index,
        color,
        rotation,
        pre_create_code_id,
    })
}

pub(crate) fn write_room_object(w: &mut ChunkWriter, o: &RoomObject) -> Result<()> {
    let v = w.version();
    let s = site("room object");
    w.write_i32(o.x);
    w.write_i32(o.y);
    write_id(w, o.object_id, s)?;
    w.write_u32(o.instance_id);
    write_id(w, o.creation_code_id, s)?;
    w.write_f32(o.scale_x);
    w.write_f32(o.scale_y);
    let has_image = v.is_at_least(2, 2, 2, 302);
    let speed = gated(
        &o.image_speed,
        has_image,
        site("room object image speed"),
        v,
    )?;
    let index = gated(
        &o.image_index,
        has_image,
        site("room object image index"),
        v,
    )?;
    if let (Some(speed), Some(index)) = (speed, index) {
        w.write_f32(*speed);
        w.write_i32(*index);
    }
    w.write_u32(o.color);
    w.write_u32(o.rotation.to_bits());
    if let Some(id) = gated(
        &o.pre_create_code_id,
        v.bytecode.0 >= 16,
        site("room object pre-create code"),
        v,
    )? {
        write_id(w, *id, s)?;
    }
    Ok(())
}

fn parse_tile(c: &mut Cursor) -> Result<RoomTile> {
    let s = site("tile");
    Ok(RoomTile {
        x: c.read_i32()?,
        y: c.read_i32()?,
        definition_id: read_id(c, s)?,
        source_x: c.read_i32()?,
        source_y: c.read_i32()?,
        width: c.read_u32()?,
        height: c.read_u32()?,
        tile_depth: c.read_i32()?,
        instance_id: c.read_u32()?,
        scale_x: c.read_f32()?,
        scale_y: c.read_f32()?,
        color: c.read_u32()?,
    })
}

fn write_tile(w: &mut ChunkWriter, t: &RoomTile) -> Result<()> {
    w.write_i32(t.x);
    w.write_i32(t.y);
    write_id(w, t.definition_id, site("tile"))?;
    w.write_i32(t.source_x);
    w.write_i32(t.source_y);
    w.write_u32(t.width);
    w.write_u32(t.height);
    w.write_i32(t.tile_depth);
    w.write_u32(t.instance_id);
    w.write_f32(t.scale_x);
    w.write_f32(t.scale_y);
    w.write_u32(t.color);
    Ok(())
}

pub(crate) fn parse_effect_property(cx: &ParseCx, c: &mut Cursor) -> Result<EffectProperty> {
    let s = site("effect property");
    Ok(EffectProperty {
        kind: EffectPropertyKind::from_raw(c.read_i32()?, s)?,
        name: read_str(cx, c)?,
        value: read_opt_str(cx, c)?,
    })
}

pub(crate) fn write_effect_property(w: &mut ChunkWriter, p: &EffectProperty) -> Result<()> {
    w.write_i32(p.kind.to_raw());
    w.write_string(p.name);
    w.write_opt_string(p.value);
    Ok(())
}

/// Size in bytes of an [`EffectProperty`] (`EffectProperty.ChildObjectsSize`,
/// UndertaleRoom.cs:2327).
const EFFECT_PROPERTY_BYTES: usize = 12;

fn parse_effect_properties(cx: &ParseCx, c: &mut Cursor) -> Result<Vec<EffectProperty>> {
    read_simple_list(c, EFFECT_PROPERTY_BYTES, site("effect properties"), |c| {
        parse_effect_property(cx, c)
    })
}

fn parse_layer(cx: &ParseCx, c: &mut Cursor) -> Result<Layer> {
    let v = cx.version();
    let s = site("layer");
    let name = read_str(cx, c)?;
    let id = c.read_u32()?;
    let layer_type = c.read_u32()?;
    let depth = c.read_i32()?;
    let x_offset = c.read_f32()?;
    let y_offset = c.read_f32()?;
    let h_speed = c.read_f32()?;
    let v_speed = c.read_f32()?;
    let visible = read_bool(c, s)?;
    let effect = if v.is_at_least(2022, 1, 0, 0) {
        Some(LayerEffect {
            enabled: read_bool(c, s)?,
            effect_type: read_opt_str(cx, c)?,
            properties: parse_effect_properties(cx, c)?,
        })
    } else {
        None
    };
    let data = match layer_type {
        0 => LayerData::Path,
        7 => LayerData::Path2,
        2 => LayerData::Instances(read_simple_list(c, 4, site("instance layer"), |c| {
            c.read_u32()
        })?),
        4 => LayerData::Tiles(parse_layer_tiles(cx, c)?),
        1 => LayerData::Background(parse_layer_background(c)?),
        3 => LayerData::Assets(parse_layer_assets(cx, c)?),
        6 => {
            if v.is_at_least(2022, 1, 0, 0) {
                LayerData::Effect(None)
            } else {
                LayerData::Effect(Some(EffectData {
                    effect_type: read_opt_str(cx, c)?,
                    properties: parse_effect_properties(cx, c)?,
                }))
            }
        }
        other => {
            return Err(Error::Unsupported {
                chunk: "ROOM",
                message: format!(
                    "layer type {other}: UndertaleModTool defines layer types 0-4, 6 and 7 and \
                     throws on any other (UndertaleRoom.cs:1556)"
                ),
            })
        }
    };
    Ok(Layer {
        name,
        id,
        depth,
        x_offset,
        y_offset,
        h_speed,
        v_speed,
        visible,
        effect,
        data,
    })
}

fn write_layer(w: &mut ChunkWriter, l: &Layer) -> Result<()> {
    let v = w.version();
    w.write_string(l.name);
    w.write_u32(l.id);
    let layer_type: u32 = match &l.data {
        LayerData::Path => 0,
        LayerData::Background(_) => 1,
        LayerData::Instances(_) => 2,
        LayerData::Assets(_) => 3,
        LayerData::Tiles(_) => 4,
        LayerData::Effect(_) => 6,
        LayerData::Path2 => 7,
    };
    w.write_u32(layer_type);
    w.write_i32(l.depth);
    w.write_f32(l.x_offset);
    w.write_f32(l.y_offset);
    w.write_f32(l.h_speed);
    w.write_f32(l.v_speed);
    w.write_bool32(l.visible);
    let has_effect = v.is_at_least(2022, 1, 0, 0);
    if let Some(e) = gated(&l.effect, has_effect, site("layer effect"), v)? {
        w.write_bool32(e.enabled);
        w.write_opt_string(e.effect_type);
        write_simple_list(w, &e.properties, write_effect_property)?;
    }
    match &l.data {
        LayerData::Path | LayerData::Path2 => {}
        LayerData::Instances(ids) => write_simple_list(w, ids, |w, id| {
            w.write_u32(*id);
            Ok(())
        })?,
        LayerData::Tiles(t) => write_layer_tiles(w, t)?,
        LayerData::Background(b) => write_layer_background(w, b)?,
        LayerData::Assets(a) => write_layer_assets(w, a)?,
        LayerData::Effect(d) => {
            if let Some(d) = gated(d, !has_effect, site("effect layer data"), v)? {
                w.write_opt_string(d.effect_type);
                write_simple_list(w, &d.properties, write_effect_property)?;
            }
        }
    }
    Ok(())
}

fn parse_layer_background(c: &mut Cursor) -> Result<LayerBackground> {
    let s = site("background layer");
    Ok(LayerBackground {
        visible: read_bool(c, s)?,
        foreground: read_bool(c, s)?,
        sprite_id: read_id(c, s)?,
        tiled_horizontally: read_bool(c, s)?,
        tiled_vertically: read_bool(c, s)?,
        stretch: read_bool(c, s)?,
        color: c.read_u32()?,
        first_frame: c.read_f32()?,
        animation_speed: c.read_f32()?,
        animation_speed_type: AnimationSpeedType::from_raw(c.read_u32()?, s)?,
    })
}

fn write_layer_background(w: &mut ChunkWriter, b: &LayerBackground) -> Result<()> {
    w.write_bool32(b.visible);
    w.write_bool32(b.foreground);
    write_id(w, b.sprite_id, site("background layer"))?;
    w.write_bool32(b.tiled_horizontally);
    w.write_bool32(b.tiled_vertically);
    w.write_bool32(b.stretch);
    w.write_u32(b.color);
    w.write_f32(b.first_frame);
    w.write_f32(b.animation_speed);
    w.write_u32(b.animation_speed_type.to_raw());
    Ok(())
}

fn tile_count(tiles_x: u32, tiles_y: u32, s: Site) -> Result<usize> {
    let n = u64::from(tiles_x) * u64::from(tiles_y);
    usize::try_from(n).map_err(|_| parse_err(s, format!("{tiles_x} x {tiles_y} tiles overflow")))
}

fn parse_layer_tiles(cx: &ParseCx, c: &mut Cursor) -> Result<LayerTiles> {
    let v = cx.version();
    let s = site("tile layer");
    let background_id = read_id(c, s)?;
    let tiles_x = c.read_u32()?;
    let tiles_y = c.read_u32()?;
    let total = tile_count(tiles_x, tiles_y, s)?;
    let tile_data = if v.is_at_least(2024, 2, 0, 0) {
        read_compressed_tiles(cx, c, tiles_x, tiles_y)?
    } else {
        if total.checked_mul(4).is_none_or(|n| n > c.remaining()) {
            return Err(parse_err(s, format!("{total} tiles exceed the file")));
        }
        let mut data = Vec::with_capacity(total);
        for _ in 0..total {
            data.push(c.read_u32()?);
        }
        data
    };
    Ok(LayerTiles {
        background_id,
        tiles_x,
        tiles_y,
        tile_data,
    })
}

fn write_layer_tiles(w: &mut ChunkWriter, t: &LayerTiles) -> Result<()> {
    let v = w.version();
    let s = site("tile layer");
    write_id(w, t.background_id, s)?;
    w.write_u32(t.tiles_x);
    w.write_u32(t.tiles_y);
    let total = tile_count(t.tiles_x, t.tiles_y, s)?;
    if t.tile_data.len() != total {
        return Err(parse_err(
            s,
            format!(
                "{} tile ids for a {} x {} layer",
                t.tile_data.len(),
                t.tiles_x,
                t.tiles_y
            ),
        ));
    }
    if v.is_at_least(2024, 2, 0, 0) {
        write_compressed_tiles(w, &t.tile_data)?;
    } else {
        for tile in &t.tile_data {
            w.write_u32(*tile);
        }
    }
    Ok(())
}

/// Read 2024.2+ run length encoded tile data (`ReadCompressedTileData`,
/// UndertaleRoom.cs:1805-1897).
///
/// Each run starts with a byte: `>= 128` is a repeat run of `(byte & 0x7f) + 1`
/// copies of the following tile, below is a verbatim run of that many tiles. When
/// the last two tiles differ, GameMaker appends a run of two blank tiles (`0x81`,
/// `-1`), which the reader consumes (UndertaleRoom.cs:1860-1891); from 2024.4 the
/// data ends 4-byte aligned (UndertaleRoom.cs:1893-1896).
///
/// UMT stops filling at the layer end even if a run claims more tiles, silently
/// ignoring the rest; such a run is refused here because the ignored tiles could
/// not be reproduced.
fn read_compressed_tiles(
    cx: &ParseCx,
    c: &mut Cursor,
    tiles_x: u32,
    tiles_y: u32,
) -> Result<Vec<u32>> {
    let s = site("compressed tile data");
    if tiles_x == 0 && tiles_y == 0 {
        return Ok(Vec::new());
    }
    if tiles_x == 0 || tiles_y == 0 {
        return Err(Error::Unsupported {
            chunk: "ROOM",
            message: format!(
                "compressed tile layer of {tiles_x} x {tiles_y}: UndertaleModTool indexes \
                 TileData[y][x] on an empty dimension and cannot read it (UndertaleRoom.cs:1812-1858)"
            ),
        });
    }
    let total = tile_count(tiles_x, tiles_y, s)?;
    let mut data: Vec<u32> = Vec::new();
    while data.len() < total {
        let len = c.read_u8()?;
        if len >= 128 {
            let run = usize::from(len & 0x7f) + 1;
            let tile = c.read_u32()?;
            if data.len() + run > total {
                return Err(parse_err(
                    s,
                    format!("a repeat run of {run} overruns the {total}-tile layer"),
                ));
            }
            data.extend(std::iter::repeat_n(tile, run));
        } else {
            let run = usize::from(len);
            if data.len() + run > total {
                return Err(parse_err(
                    s,
                    format!("a verbatim run of {run} overruns the {total}-tile layer"),
                ));
            }
            for _ in 0..run {
                data.push(c.read_u32()?);
            }
        }
    }
    let last = data[total - 1];
    let has_padding = total < 2 || data[total - 2] != last;
    if has_padding {
        let len = c.read_u8()?;
        let tile = c.read_u32()?;
        if len != 0x81 {
            return Err(parse_err(
                s,
                format!("expected padding run 0x81, got {len:#04x}"),
            ));
        }
        if tile != u32::MAX {
            return Err(parse_err(
                s,
                format!("expected padding tile -1, got {tile:#010x}"),
            ));
        }
    }
    if cx.version().is_at_least(2024, 4, 0, 0) {
        while !c.position().is_multiple_of(4) {
            if c.read_u8()? != 0 {
                return Err(parse_err(s, "non-zero alignment padding".into()));
            }
        }
    }
    Ok(data)
}

/// Write 2024.2+ run length encoded tile data (`WriteCompressedTileData`,
/// UndertaleRoom.cs:1903-1988), mirroring its loop exactly.
fn write_compressed_tiles(w: &mut ChunkWriter, data: &[u32]) -> Result<()> {
    let s = site("compressed tile data");
    let tile_count = data.len();
    if tile_count == 0 {
        return Ok(());
    }
    let at = |i: usize| -> Result<u32> {
        data.get(i)
            .copied()
            .ok_or_else(|| parse_err(s, format!("tile index {i} is out of range")))
    };
    // Perform run-length encoding using process identical to GameMaker's logic; the
    // loop reads one tile past the end to force a repeat run at the end.
    let mut last_tile = data[0];
    let mut num_verbatim: usize = 0;
    let mut verbatim_start: usize = 0;
    let mut i: usize = 1;
    while i <= tile_count + 1 {
        let mut curr_tile = if i >= tile_count { u32::MAX } else { data[i] };
        i += 1;
        if curr_tile == last_tile {
            // Two tiles in a row: a repeating run. Find how far it goes.
            let mut num_repeats: usize = 2;
            while i < tile_count {
                if data[i] != curr_tile {
                    break;
                }
                num_repeats += 1;
                i += 1;
            }
            // The preceding verbatim run, split into 127-length chunks.
            while num_verbatim > 0 {
                let n = num_verbatim.min(127);
                w.write_u8(n as u8);
                for j in 0..n {
                    w.write_u32(at(verbatim_start + j)?);
                }
                num_verbatim -= n;
                verbatim_start += n;
            }
            // This repeat run, split into 128-length chunks.
            while num_repeats > 0 {
                let n = num_repeats.min(128);
                w.write_u8(0x80 | (n as u8 - 1));
                w.write_u32(last_tile);
                num_repeats -= n;
            }
            curr_tile = if i >= tile_count { 0 } else { data[i] };
            verbatim_start = i;
            num_verbatim = 0;
            i += 1;
        } else {
            num_verbatim += 1;
        }
        last_tile = curr_tile;
    }
    if w.version().is_at_least(2024, 4, 0, 0) {
        w.align(4);
    }
    Ok(())
}

pub(crate) fn parse_sprite_instance(cx: &ParseCx, c: &mut Cursor) -> Result<SpriteInstance> {
    let s = site("sprite instance");
    Ok(SpriteInstance {
        name: read_str(cx, c)?,
        sprite_id: read_id(c, s)?,
        x: c.read_i32()?,
        y: c.read_i32()?,
        scale_x: c.read_f32()?,
        scale_y: c.read_f32()?,
        color: c.read_u32()?,
        animation_speed: c.read_f32()?,
        animation_speed_type: AnimationSpeedType::from_raw(c.read_u32()?, s)?,
        frame_index: c.read_f32()?,
        rotation: c.read_f32()?,
    })
}

pub(crate) fn write_sprite_instance(w: &mut ChunkWriter, i: &SpriteInstance) -> Result<()> {
    w.write_string(i.name);
    write_id(w, i.sprite_id, site("sprite instance"))?;
    w.write_i32(i.x);
    w.write_i32(i.y);
    w.write_f32(i.scale_x);
    w.write_f32(i.scale_y);
    w.write_u32(i.color);
    w.write_f32(i.animation_speed);
    w.write_u32(i.animation_speed_type.to_raw());
    w.write_f32(i.frame_index);
    w.write_f32(i.rotation);
    Ok(())
}

pub(crate) fn parse_sequence_instance(cx: &ParseCx, c: &mut Cursor) -> Result<SequenceInstance> {
    let s = site("sequence instance");
    Ok(SequenceInstance {
        name: read_str(cx, c)?,
        sequence_id: read_id(c, s)?,
        x: c.read_i32()?,
        y: c.read_i32()?,
        scale_x: c.read_f32()?,
        scale_y: c.read_f32()?,
        color: c.read_u32()?,
        animation_speed: c.read_f32()?,
        animation_speed_type: AnimationSpeedType::from_raw(c.read_u32()?, s)?,
        frame_index: c.read_f32()?,
        rotation: c.read_f32()?,
    })
}

pub(crate) fn write_sequence_instance(w: &mut ChunkWriter, i: &SequenceInstance) -> Result<()> {
    w.write_string(i.name);
    write_id(w, i.sequence_id, site("sequence instance"))?;
    w.write_i32(i.x);
    w.write_i32(i.y);
    w.write_f32(i.scale_x);
    w.write_f32(i.scale_y);
    w.write_u32(i.color);
    w.write_f32(i.animation_speed);
    w.write_u32(i.animation_speed_type.to_raw());
    w.write_f32(i.frame_index);
    w.write_f32(i.rotation);
    Ok(())
}

fn parse_particle_system_instance(cx: &ParseCx, c: &mut Cursor) -> Result<ParticleSystemInstance> {
    let s = site("particle system instance");
    let name = read_str(cx, c)?;
    let instance_id = if cx.version().is_at_least(2024, 14, 0, 0) {
        Some(c.read_i32()?)
    } else {
        None
    };
    Ok(ParticleSystemInstance {
        name,
        instance_id,
        particle_system_id: read_id(c, s)?,
        x: c.read_i32()?,
        y: c.read_i32()?,
        scale_x: c.read_f32()?,
        scale_y: c.read_f32()?,
        color: c.read_u32()?,
        rotation: c.read_f32()?,
    })
}

fn write_particle_system_instance(w: &mut ChunkWriter, i: &ParticleSystemInstance) -> Result<()> {
    let v = w.version();
    w.write_string(i.name);
    if let Some(id) = gated(
        &i.instance_id,
        v.is_at_least(2024, 14, 0, 0),
        site("particle system instance id"),
        v,
    )? {
        w.write_i32(*id);
    }
    write_id(w, i.particle_system_id, site("particle system instance"))?;
    w.write_i32(i.x);
    w.write_i32(i.y);
    w.write_f32(i.scale_x);
    w.write_f32(i.scale_y);
    w.write_u32(i.color);
    w.write_f32(i.rotation);
    Ok(())
}

pub(crate) fn parse_text_item_instance(cx: &ParseCx, c: &mut Cursor) -> Result<TextItemInstance> {
    let v = cx.version();
    let s = site("text item instance");
    let name = read_str(cx, c)?;
    let x = c.read_i32()?;
    let y = c.read_i32()?;
    let font_id = read_id(c, s)?;
    let scale_x = c.read_f32()?;
    let scale_y = c.read_f32()?;
    let rotation = c.read_f32()?;
    let color = c.read_u32()?;
    let origin_x = c.read_f32()?;
    let origin_y = c.read_f32()?;
    let text = read_opt_str(cx, c)?;
    let alignment = c.read_i32()?;
    let char_spacing = c.read_f32()?;
    let line_spacing = c.read_f32()?;
    let new = v.is_at_least(2024, 14, 0, 0);
    let paragraph_spacing = if new { Some(c.read_f32()?) } else { None };
    let frame_width = c.read_f32()?;
    let frame_height = c.read_f32()?;
    let wrap = read_bool(c, s)?;
    let (wrap_mode, origin) = if new {
        (
            Some(TextWrapMode::from_raw(c.read_i32()?, s)?),
            Some(TextOrigin::from_raw(c.read_i32()?, s)?),
        )
    } else {
        (None, None)
    };
    Ok(TextItemInstance {
        name,
        x,
        y,
        font_id,
        scale_x,
        scale_y,
        rotation,
        color,
        origin_x,
        origin_y,
        text,
        alignment,
        char_spacing,
        line_spacing,
        paragraph_spacing,
        frame_width,
        frame_height,
        wrap,
        wrap_mode,
        origin,
    })
}

pub(crate) fn write_text_item_instance(w: &mut ChunkWriter, t: &TextItemInstance) -> Result<()> {
    let v = w.version();
    let new = v.is_at_least(2024, 14, 0, 0);
    w.write_string(t.name);
    w.write_i32(t.x);
    w.write_i32(t.y);
    write_id(w, t.font_id, site("text item instance"))?;
    w.write_f32(t.scale_x);
    w.write_f32(t.scale_y);
    w.write_f32(t.rotation);
    w.write_u32(t.color);
    w.write_f32(t.origin_x);
    w.write_f32(t.origin_y);
    w.write_opt_string(t.text);
    w.write_i32(t.alignment);
    w.write_f32(t.char_spacing);
    w.write_f32(t.line_spacing);
    if let Some(p) = gated(
        &t.paragraph_spacing,
        new,
        site("text item paragraph spacing"),
        v,
    )? {
        w.write_f32(*p);
    }
    w.write_f32(t.frame_width);
    w.write_f32(t.frame_height);
    w.write_bool32(t.wrap);
    let mode = gated(&t.wrap_mode, new, site("text item wrap mode"), v)?;
    let origin = gated(&t.origin, new, site("text item origin"), v)?;
    if let (Some(mode), Some(origin)) = (mode, origin) {
        w.write_i32(mode.to_raw());
        w.write_i32(origin.to_raw());
    }
    Ok(())
}

/// Which of an assets layer's lists the version has, in the order of
/// UndertaleRoom.cs:2118-2144.
struct AssetLists {
    sequences: bool,
    nine_slices: bool,
    particle_systems: bool,
    text_items: bool,
}

fn asset_lists(v: FormatVersion) -> AssetLists {
    let gms23 = v.is_at_least(2, 3, 0, 0);
    AssetLists {
        sequences: gms23,
        nine_slices: gms23 && !v.is_at_least(2, 3, 2, 0),
        particle_systems: gms23 && v.is_non_lts_at_least(2023, 2, 0, 0),
        text_items: gms23 && v.is_at_least(2024, 6, 0, 0),
    }
}

fn parse_layer_assets(cx: &ParseCx, c: &mut Cursor) -> Result<LayerAssets> {
    let l = asset_lists(cx.version());
    let legacy_ptr = c.read_u32()?;
    let sprites_ptr = c.read_u32()?;
    let mut ptr_if = |present: bool| -> Result<Option<u32>> {
        Ok(if present { Some(c.read_u32()?) } else { None })
    };
    let sequences_ptr = ptr_if(l.sequences)?;
    let nine_ptr = ptr_if(l.nine_slices)?;
    let particle_ptr = ptr_if(l.particle_systems)?;
    let text_ptr = ptr_if(l.text_items)?;
    expect_list(c, legacy_ptr, "assets layer legacy tiles")?;
    let legacy_tiles = read_ptr_list(c, site("assets layer legacy tiles"), parse_tile)?;
    expect_list(c, sprites_ptr, "assets layer sprites")?;
    let sprites = read_ptr_list(c, site("assets layer sprites"), |c| {
        parse_sprite_instance(cx, c)
    })?;
    let sequences = match sequences_ptr {
        Some(p) => {
            expect_list(c, p, "assets layer sequences")?;
            Some(read_ptr_list(c, site("assets layer sequences"), |c| {
                parse_sequence_instance(cx, c)
            })?)
        }
        None => None,
    };
    let nine_slices = match nine_ptr {
        Some(p) => {
            expect_list(c, p, "assets layer nine slices")?;
            Some(read_ptr_list(c, site("assets layer nine slices"), |c| {
                parse_sprite_instance(cx, c)
            })?)
        }
        None => None,
    };
    let particle_systems = match particle_ptr {
        Some(p) => {
            expect_list(c, p, "assets layer particle systems")?;
            Some(read_ptr_list(
                c,
                site("assets layer particle systems"),
                |c| parse_particle_system_instance(cx, c),
            )?)
        }
        None => None,
    };
    let text_items = match text_ptr {
        Some(p) => {
            expect_list(c, p, "assets layer text items")?;
            Some(read_ptr_list(c, site("assets layer text items"), |c| {
                parse_text_item_instance(cx, c)
            })?)
        }
        None => None,
    };
    Ok(LayerAssets {
        legacy_tiles,
        sprites,
        sequences,
        nine_slices,
        particle_systems,
        text_items,
    })
}

/// A list pointer must be non-null and where the list starts. UMT reads a null list
/// pointer as a null list object, but nothing can then be read from or written to
/// it; no source establishes such a file.
pub(crate) fn expect_list(c: &Cursor, ptr: u32, what: &'static str) -> Result<()> {
    let s = site(what);
    if ptr == 0 {
        return Err(Error::Unsupported {
            chunk: "ROOM",
            message: format!(
                "{what}: null list pointer; UndertaleModTool reads it as a null list object and \
                 no source establishes what it would stand for"
            ),
        });
    }
    expect_at(c, ptr, s)
}

fn write_layer_assets(w: &mut ChunkWriter, a: &LayerAssets) -> Result<()> {
    let v = w.version();
    let l = asset_lists(v);
    let sequences = gated(&a.sequences, l.sequences, site("assets layer sequences"), v)?;
    let nine = gated(
        &a.nine_slices,
        l.nine_slices,
        site("assets layer nine slices"),
        v,
    )?;
    let particles = gated(
        &a.particle_systems,
        l.particle_systems,
        site("assets layer particle systems"),
        v,
    )?;
    let text = gated(
        &a.text_items,
        l.text_items,
        site("assets layer text items"),
        v,
    )?;
    let slots = w.reserve_slots(
        2 + usize::from(sequences.is_some())
            + usize::from(nine.is_some())
            + usize::from(particles.is_some())
            + usize::from(text.is_some()),
    );
    let mut next = 0;
    w.patch_slot_here(slots, next)?;
    write_ptr_list(w, &a.legacy_tiles, write_tile)?;
    next += 1;
    w.patch_slot_here(slots, next)?;
    write_ptr_list(w, &a.sprites, write_sprite_instance)?;
    if let Some(items) = sequences {
        next += 1;
        w.patch_slot_here(slots, next)?;
        write_ptr_list(w, items, write_sequence_instance)?;
    }
    if let Some(items) = nine {
        next += 1;
        w.patch_slot_here(slots, next)?;
        write_ptr_list(w, items, write_sprite_instance)?;
    }
    if let Some(items) = particles {
        next += 1;
        w.patch_slot_here(slots, next)?;
        write_ptr_list(w, items, write_particle_system_instance)?;
    }
    if let Some(items) = text {
        next += 1;
        w.patch_slot_here(slots, next)?;
        write_ptr_list(w, items, write_text_item_instance)?;
    }
    Ok(())
}

fn parse_room(cx: &ParseCx, c: &mut Cursor) -> Result<RoomEntry> {
    let v = cx.version();
    let s = site("room");
    let name = read_str(cx, c)?;
    let caption = read_opt_str(cx, c)?;
    let width = c.read_u32()?;
    let height = c.read_u32()?;
    let speed = c.read_u32()?;
    let persistent = read_bool(c, s)?;
    let background_color = c.read_u32()?;
    let draw_background_color = read_bool(c, s)?;
    let creation_code_id = read_id(c, s)?;
    let flags = c.read_u32()?;
    let backgrounds_ptr = c.read_u32()?;
    let views_ptr = c.read_u32()?;
    let objects_ptr = c.read_u32()?;
    let tiles_ptr = c.read_u32()?;
    let has_ico = v.is_at_least(2024, 13, 0, 0);
    let ico_ptr = if has_ico { Some(c.read_u32()?) } else { None };
    let physics_world = read_bool(c, s)?;
    let physics_top = c.read_u32()?;
    let physics_left = c.read_u32()?;
    let physics_right = c.read_u32()?;
    let physics_bottom = c.read_u32()?;
    let physics_gravity_x = c.read_f32()?;
    let physics_gravity_y = c.read_f32()?;
    let physics_pixels_to_meters = c.read_f32()?;
    let gms2 = v.is_gms2();
    let layers_ptr = if gms2 { Some(c.read_u32()?) } else { None };
    let has_sequences = gms2 && v.is_at_least(2, 3, 0, 0);
    let sequences_ptr = if has_sequences {
        Some(c.read_u32()?)
    } else {
        None
    };

    expect_list(c, backgrounds_ptr, "room backgrounds")?;
    let backgrounds = read_ptr_list(c, site("room backgrounds"), parse_background)?;
    expect_list(c, views_ptr, "room views")?;
    let views = read_ptr_list(c, site("room views"), parse_view)?;
    expect_list(c, objects_ptr, "room objects")?;
    let objects = read_ptr_list(c, site("room objects"), |c| parse_room_object(cx, c))?;
    expect_list(c, tiles_ptr, "room tiles")?;
    let tiles = read_ptr_list(c, site("room tiles"), parse_tile)?;
    let instance_creation_order_ids = match ico_ptr {
        Some(p) => {
            expect_list(c, p, "room instance creation order")?;
            Some(read_simple_list(
                c,
                4,
                site("room instance creation order"),
                |c| c.read_u32(),
            )?)
        }
        None => None,
    };
    let layers = match layers_ptr {
        Some(p) => {
            expect_list(c, p, "room layers")?;
            Some(read_ptr_list(c, site("room layers"), |c| {
                parse_layer(cx, c)
            })?)
        }
        None => None,
    };
    let sequences = match sequences_ptr {
        Some(p) => {
            expect_list(c, p, "room sequences")?;
            Some(read_simple_list(c, 4, site("room sequences"), |c| {
                read_id(c, site("room sequences"))
            })?)
        }
        None => None,
    };
    Ok(RoomEntry {
        name,
        caption,
        width,
        height,
        speed,
        persistent,
        background_color,
        draw_background_color,
        creation_code_id,
        flags,
        backgrounds,
        views,
        objects,
        tiles,
        instance_creation_order_ids,
        physics_world,
        physics_top,
        physics_left,
        physics_right,
        physics_bottom,
        physics_gravity_x,
        physics_gravity_y,
        physics_pixels_to_meters,
        layers,
        sequences,
    })
}

fn write_room(w: &mut ChunkWriter, r: &RoomEntry) -> Result<()> {
    let v = w.version();
    let s = site("room");
    let ico = gated(
        &r.instance_creation_order_ids,
        v.is_at_least(2024, 13, 0, 0),
        site("room instance creation order"),
        v,
    )?;
    let gms2 = v.is_gms2();
    let layers = gated(&r.layers, gms2, site("room layers"), v)?;
    let sequences = gated(
        &r.sequences,
        gms2 && v.is_at_least(2, 3, 0, 0),
        site("room sequences"),
        v,
    )?;
    w.write_string(r.name);
    w.write_opt_string(r.caption);
    w.write_u32(r.width);
    w.write_u32(r.height);
    w.write_u32(r.speed);
    w.write_bool32(r.persistent);
    w.write_u32(r.background_color);
    w.write_bool32(r.draw_background_color);
    write_id(w, r.creation_code_id, s)?;
    w.write_u32(r.flags);
    let head = w.reserve_slots(4 + usize::from(ico.is_some()));
    w.write_bool32(r.physics_world);
    w.write_u32(r.physics_top);
    w.write_u32(r.physics_left);
    w.write_u32(r.physics_right);
    w.write_u32(r.physics_bottom);
    w.write_f32(r.physics_gravity_x);
    w.write_f32(r.physics_gravity_y);
    w.write_f32(r.physics_pixels_to_meters);
    let tail = w.reserve_slots(usize::from(layers.is_some()) + usize::from(sequences.is_some()));

    w.patch_slot_here(head, 0)?;
    write_ptr_list(w, &r.backgrounds, write_background)?;
    w.patch_slot_here(head, 1)?;
    write_ptr_list(w, &r.views, write_view)?;
    w.patch_slot_here(head, 2)?;
    write_ptr_list(w, &r.objects, write_room_object)?;
    w.patch_slot_here(head, 3)?;
    write_ptr_list(w, &r.tiles, write_tile)?;
    if let Some(ids) = ico {
        w.patch_slot_here(head, 4)?;
        write_simple_list(w, ids, |w, id| {
            w.write_u32(*id);
            Ok(())
        })?;
    }
    let mut next = 0;
    if let Some(layers) = layers {
        w.patch_slot_here(tail, next)?;
        next += 1;
        write_ptr_list(w, layers, write_layer)?;
    }
    if let Some(ids) = sequences {
        w.patch_slot_here(tail, next)?;
        write_simple_list(w, ids, |w, id| write_id(w, *id, site("room sequences")))?;
    }
    Ok(())
}

impl ChunkData for Room {
    const MAGIC: [u8; 4] = *b"ROOM";

    fn parse(cx: &ParseCx, chunk: ChunkSlice) -> Result<Self> {
        let mut c = cx.cursor_at(chunk.start);
        let rooms = read_nullable_ptr_list(&mut c, SITE_ROOM, |c| parse_room(cx, c))?;
        finish_chunk(cx, &c, chunk, "ROOM")?;
        Ok(Self { rooms })
    }

    fn serialize(&self, w: &mut ChunkWriter) -> Result<()> {
        w.write_pointer_list(self.rooms.len(), |w, i| match &self.rooms[i] {
            None => Ok(false),
            Some(r) => {
                write_room(w, r)?;
                Ok(true)
            }
        })
    }

    /// The probes of `UndertaleChunkROOM` (UndertaleChunks.cs:1348-1631) and the
    /// version effects of reading its pointer lists.
    ///
    /// UMT runs these in two passes. In the object-counting pass
    /// (`UnserializeObjectCount`, UndertaleChunks.cs:1366-1388) it runs, in this
    /// order, `CheckForTileCompression` (2024.2 and 2024.4, :1536-1630),
    /// `CheckForEffectData` (2022.1, :1391-1478) and `CheckForImageSpeed`
    /// (2.2.2.302, :1481-1532), then counts the child objects of every room
    /// (`UndertaleRoom.UnserializeChildObjectCount`, UndertaleRoom.cs:449-502), which
    /// walks the pointer lists (null slots mean 2024.11, UndertaleLists.cs:606-612)
    /// and raises to 2024.6 when an assets layer has the text item list
    /// (`LayerAssetsData.UnserializeChildObjectCount`, UndertaleRoom.cs:2199-2200).
    /// In the real pass (`UnserializeChunk`, :1352-1364) the three `CheckFor...`
    /// calls are skipped because their flags were set by the counting pass, but
    /// reading repeats the pointer-list rule (UndertaleLists.cs:513-519) and the
    /// assets-layer rule (`LayerAssetsData.Unserialize`, UndertaleRoom.cs:2162-2163).
    ///
    /// Both passes are performed here, one after the other, for this chunk. UMT runs
    /// the real pass of every chunk after the counting pass of all chunks, so a
    /// later chunk's counting-pass probe can in UMT raise the version before this
    /// chunk's real-pass rule runs; that interleaving needs a second detection phase
    /// in [`crate::detect`] and is not reproduced.
    fn detect_version(cx: &ParseCx, chunk: ChunkSlice) -> Result<()> {
        check_for_tile_compression(cx, chunk)?;
        check_for_effect_data(cx, chunk)?;
        check_for_image_speed(cx, chunk)?;
        // Counting pass.
        walk_rooms(cx, chunk)?;
        // Real pass.
        walk_rooms(cx, chunk)
    }
}

// ---------------------------------------------------------------------------
// Version probes
// ---------------------------------------------------------------------------

/// A pointer in a probe: positions UMT reads with `AbsPosition = ...`.
fn seek_probe<'a>(cx: &ParseCx<'a>, at: u64) -> Result<Cursor<'a>> {
    let at = usize::try_from(at).map_err(|_| Error::Parse {
        context: "version probe",
        message: format!("offset {at:#x} does not fit"),
    })?;
    Ok(cx.cursor_at(at))
}

/// `CheckForEffectData` (UndertaleChunks.cs:1391-1478): a length check on the
/// layers of the first room that has any, to see whether the file is 2022.1 or later.
fn check_for_effect_data(cx: &ParseCx, chunk: ChunkSlice) -> Result<()> {
    let v = cx.version();
    if !v.is_at_least(2, 3, 0, 0) || v.is_at_least(2022, 1, 0, 0) {
        return Ok(());
    }
    let mut head = cx.cursor_at(chunk.start);
    let room_count = head.read_i32()?;
    for room_index in 0..room_count.max(0) as u64 {
        let mut c = seek_probe(cx, chunk.start as u64 + 4 + 4 * room_index)?;
        let room_ptr = c.read_u32()?;
        let mut c = seek_probe(cx, u64::from(room_ptr) + 22 * 4)?;
        let layer_list_ptr = c.read_u32()?;
        let seqn_ptr = c.read_i32()?;
        let mut c = seek_probe(cx, u64::from(layer_list_ptr))?;
        let layer_count = c.read_i32()?;
        if layer_count <= 0 {
            continue;
        }
        let jump_offset = i64::from(c.read_i32()?) + 8;
        let next_offset = if layer_count == 1 {
            i64::from(seqn_ptr)
        } else {
            i64::from(c.read_i32()?)
        };
        let mut c = seek_probe(cx, jump_offset as u64)?;
        let layer_type = c.read_i32()?;
        // Not a defined layer type, or a path layer: try the next room.
        if !matches!(layer_type, 1 | 2 | 3 | 4 | 6) {
            continue;
        }
        let here = |c: &Cursor| c.position() as i64;
        let raise = match layer_type {
            1 => next_offset - here(&c) > 16 * 4,
            2 => {
                c.skip(6 * 4)?;
                let instance_count = c.read_i32()?;
                next_offset - here(&c) != i64::from(instance_count) * 4
            }
            3 => {
                c.skip(6 * 4)?;
                let tile_offset = i64::from(c.read_i32()?);
                tile_offset != here(&c) + 8 && tile_offset != here(&c) + 12
            }
            4 => {
                c.skip(7 * 4)?;
                let w = i64::from(c.read_i32()?);
                let h = i64::from(c.read_i32()?);
                next_offset - here(&c) != i64::from(wrap_i32(w * h * 4))
            }
            _ => {
                c.skip(7 * 4)?;
                let property_count = i64::from(c.read_i32()?);
                next_offset - here(&c) != i64::from(wrap_i32(property_count * 3 * 4))
            }
        };
        if raise {
            set_gms2_version(cx, 2022, 1, 0, 0);
        }
        // Check complete, found and tested a layer.
        break;
    }
    Ok(())
}

/// C# `int` arithmetic wraps; the probe's products are `int * int * int`.
fn wrap_i32(v: i64) -> i32 {
    v as i32
}

/// `CheckForImageSpeed` (UndertaleChunks.cs:1481-1532): the size of the first
/// instance in the first room that has any tells whether instances carry image
/// speed and index (2.2.2.302).
fn check_for_image_speed(cx: &ParseCx, chunk: ChunkSlice) -> Result<()> {
    let v = cx.version();
    if !v.is_gms2() || v.is_at_least(2, 2, 2, 302) {
        return Ok(());
    }
    let mut head = cx.cursor_at(chunk.start);
    let room_count = head.read_i32()?;
    for room_index in 0..room_count.max(0) as u64 {
        let mut c = seek_probe(cx, chunk.start as u64 + 4 + 4 * room_index)?;
        let room_ptr = c.read_u32()?;
        let mut c = seek_probe(cx, u64::from(room_ptr) + 12 * 4)?;
        let object_list_ptr = c.read_u32()?;
        let tile_list_ptr = c.read_i32()?;
        let mut c = seek_probe(cx, u64::from(object_list_ptr))?;
        let object_count = c.read_i32()?;
        if object_count <= 0 {
            continue;
        }
        // Compare position of first object to second.
        let first = c.read_i32()?;
        let second = if object_count == 1 {
            tile_list_ptr
        } else {
            c.read_i32()?
        };
        if second.wrapping_sub(first) == 48 {
            set_gms2_version(cx, 2, 2, 2, 302);
        }
        break;
    }
    Ok(())
}

/// `CheckForTileCompression` (UndertaleChunks.cs:1536-1630): the tile layer length
/// checks that distinguish 2024.2 and 2024.4.
fn check_for_tile_compression(cx: &ParseCx, chunk: ChunkSlice) -> Result<()> {
    let v = cx.version();
    if !v.is_at_least(2023, 2, 0, 0) || v.is_at_least(2024, 4, 0, 0) {
        return Ok(());
    }
    let mut checked_2024_2 = v.is_at_least(2024, 2, 0, 0);
    let mut head = cx.cursor_at(chunk.start);
    let room_count = head.read_i32()?;
    let mut found_any_non_aligned_layers = false;
    for room_index in 0..room_count.max(0) as u64 {
        let mut c = seek_probe(cx, chunk.start as u64 + 4 + 4 * room_index)?;
        let room_ptr = c.read_u32()?;
        let mut c = seek_probe(cx, u64::from(room_ptr) + 22 * 4)?;
        let layer_list_ptr = c.read_u32()?;
        let seqn_ptr = c.read_i32()?;
        let mut c = seek_probe(cx, u64::from(layer_list_ptr))?;
        let layer_count = c.read_i32()?;
        if layer_count <= 0 {
            continue;
        }
        let mut check_next_layer_offset = false;
        for layer_num in 0..i64::from(layer_count) {
            // Note: this is the address of the layer's slot in the pointer list, not
            // of the layer (as in UMT, UndertaleChunks.cs:1576-1580).
            let layer_ptr = i64::from(layer_list_ptr) + 4 * layer_num;
            if check_next_layer_offset && layer_ptr % 4 != 0 {
                found_any_non_aligned_layers = true;
            }
            let mut c = seek_probe(cx, (layer_ptr + 4) as u64)?;
            let jump_offset = i64::from(c.read_i32()?) + 8;
            let next_offset = if layer_num == i64::from(layer_count) - 1 {
                i64::from(seqn_ptr)
            } else {
                i64::from(c.read_i32()?)
            };
            let mut c = seek_probe(cx, jump_offset as u64)?;
            let layer_type = c.read_i32()?;
            if layer_type != 4 {
                check_next_layer_offset = false;
                continue;
            }
            check_next_layer_offset = true;
            c.skip(32)?;
            let effect_count = c.read_i32()? as u32;
            c.skip((effect_count.wrapping_mul(12)).wrapping_add(4) as usize)?;
            let tile_map_width = c.read_i32()?;
            let tile_map_height = c.read_i32()?;
            let expected = i64::from(tile_map_width.wrapping_mul(tile_map_height).wrapping_mul(4));
            if !checked_2024_2 && next_offset - c.position() as i64 != expected {
                // Check complete, found and tested a layer.
                set_gms2_version(cx, 2024, 2, 0, 0);
                checked_2024_2 = true;
            }
        }
    }
    if cx.version().is_at_least(2024, 2, 0, 0) && !found_any_non_aligned_layers {
        // We found no layer that suggests we're not using 2024.4. This can rarely lead
        // to false positives, though (in which case it's just 2024.2).
        set_gms2_version(cx, 2024, 4, 0, 0);
    }
    Ok(())
}

/// The counting pass over every room: `UndertalePointerList<UndertaleRoom>` and
/// `UndertaleRoom.UnserializeChildObjectCount` (UndertaleRoom.cs:449-502).
fn walk_rooms(cx: &ParseCx, chunk: ChunkSlice) -> Result<()> {
    let mut c = cx.cursor_at(chunk.start);
    for room_ptr in probe_pointers(cx, &mut c)? {
        walk_room(cx, room_ptr)?;
    }
    Ok(())
}

fn walk_room(cx: &ParseCx, room_ptr: u32) -> Result<()> {
    let mut c = seek_probe(cx, u64::from(room_ptr) + 40)?;
    let backgrounds = c.read_u32()?;
    let views = c.read_u32()?;
    let objects = c.read_u32()?;
    let tiles = c.read_u32()?;
    if cx.version().is_at_least(2024, 13, 0, 0) {
        c.skip(4)?;
    }
    c.skip(32)?;
    let mut layers = 0;
    if cx.version().is_gms2() {
        layers = c.read_u32()?;
        if cx.version().is_at_least(2, 3, 0, 0) {
            c.read_u32()?;
        }
    }
    for list in [backgrounds, views, objects, tiles] {
        let mut c = seek_probe(cx, u64::from(list))?;
        probe_pointers(cx, &mut c)?;
    }
    if cx.version().is_gms2() {
        let mut c = seek_probe(cx, u64::from(layers))?;
        for layer_ptr in probe_pointers(cx, &mut c)? {
            walk_layer(cx, layer_ptr)?;
        }
    }
    Ok(())
}

/// `Layer.UnserializeChildObjectCount` (UndertaleRoom.cs:1561-1588); only assets
/// layers have anything that affects the version.
fn walk_layer(cx: &ParseCx, layer_ptr: u32) -> Result<()> {
    let mut c = seek_probe(cx, u64::from(layer_ptr) + 8)?;
    let layer_type = c.read_u32()?;
    c.skip(24)?;
    if cx.version().is_at_least(2022, 1, 0, 0) {
        c.skip(8)?;
        let count = c.read_u32()? as usize;
        c.skip(count.saturating_mul(EFFECT_PROPERTY_BYTES))?;
    }
    if layer_type == 3 {
        walk_assets(cx, &mut c)?;
    }
    Ok(())
}

/// `LayerAssetsData.UnserializeChildObjectCount` (UndertaleRoom.cs:2182-2231).
fn walk_assets(cx: &ParseCx, c: &mut Cursor) -> Result<()> {
    let legacy = c.read_u32()?;
    let sprites = c.read_u32()?;
    let (mut sequences, mut nine, mut particles, mut text) = (0, 0, 0, 0);
    if cx.version().is_at_least(2, 3, 0, 0) {
        sequences = c.read_u32()?;
        if !cx.version().is_at_least(2, 3, 2, 0) {
            nine = c.read_u32()?;
        }
        if cx.version().is_non_lts_at_least(2023, 2, 0, 0) {
            particles = c.read_u32()?;
        }
        if legacy as usize > c.position() && !cx.version().is_at_least(2024, 6, 0, 0) {
            // There's more data before legacy tiles, so must be 2024.6+.
            set_gms2_version(cx, 2024, 6, 0, 0);
        }
        if cx.version().is_at_least(2024, 6, 0, 0) {
            text = c.read_u32()?;
        }
    }
    for list in [legacy, sprites] {
        let mut c = seek_probe(cx, u64::from(list))?;
        probe_pointers(cx, &mut c)?;
    }
    if cx.version().is_at_least(2, 3, 0, 0) {
        let mut c = seek_probe(cx, u64::from(sequences))?;
        probe_pointers(cx, &mut c)?;
        if !cx.version().is_at_least(2, 3, 2, 0) {
            let mut c = seek_probe(cx, u64::from(nine))?;
            probe_pointers(cx, &mut c)?;
        }
        if cx.version().is_non_lts_at_least(2023, 2, 0, 0) {
            let mut c = seek_probe(cx, u64::from(particles))?;
            probe_pointers(cx, &mut c)?;
        }
        if cx.version().is_at_least(2024, 6, 0, 0) {
            let mut c = seek_probe(cx, u64::from(text))?;
            probe_pointers(cx, &mut c)?;
        }
    }
    Ok(())
}
