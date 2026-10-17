//! BGND chunk: backgrounds (GameMaker Studio 1) and tilesets (GameMaker Studio 2).
//!
//! Layout: `UndertaleChunkBGND` (UndertaleChunks.cs:762-866) over
//! `UndertaleAlignUpdatedListChunk` (UndertaleChunkTypes.cs:257-356) with
//! `Alignment = 8` (UndertaleChunks.cs:842, :848): `u32 count`, `count x u32
//! pointer`, then the objects in order, each preceded by zero padding to an
//! 8-byte boundary when every pointer of the list is 8-aligned (`Align`). The
//! writer pads before skipping a null slot too (UndertaleChunkTypes.cs:270-276);
//! the reader does not (:312-323), which only matters for trailing null slots.
//!
//! An object (Models/UndertaleBackground.cs:175-258) is: name pointer;
//! transparent, smooth, preload as 32-bit booleans; a TPAG item pointer; and
//! for GMS2 the tileset fields, see [`Tileset`].

use crate::chunk::{ChunkData, ChunkSlice};
use crate::chunks::tpag::{
    checked_count, expect_object_at, expect_zero_tail, parse_error, read_bool32, set_gms2_version,
    skip_alignment,
};
use crate::context::ParseCx;
use crate::cursor::Cursor;
use crate::error::{Error, Result};
use crate::string_table::StringRef;
use crate::version::FormatVersion;
use crate::writer::ChunkWriter;

/// Alignment of the objects in the chunk (UndertaleChunks.cs:842).
const ALIGNMENT: usize = 8;

/// Spacing around the tiles of a tileset, GameMaker 2024.14.1+
/// (`GMS2TileSeparationX/Y`, UndertaleBackground.cs:162-172).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TileSeparation {
    /// `GMS2TileSeparationX`.
    pub x: u32,
    /// `GMS2TileSeparationY`.
    pub y: u32,
}

/// The tileset fields of a background in a GMS2 file
/// (UndertaleBackground.cs:77-159).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tileset {
    /// `GMS2TilesetVersion` (default 2).
    pub version: u32,
    /// `GMS2TileWidth`.
    pub tile_width: u32,
    /// `GMS2TileHeight`.
    pub tile_height: u32,
    /// `GMS2TileSeparationX/Y`; present from 2024.14.1 (:187-191).
    pub separation: Option<TileSeparation>,
    /// `GMS2OutputBorderX`: empty pixels left and right of a tile.
    pub output_border_x: u32,
    /// `GMS2OutputBorderY`: empty pixels above and below a tile.
    pub output_border_y: u32,
    /// `GMS2TileColumns`.
    pub tile_columns: u32,
    /// `GMS2ItemsPerTileCount`: frames of the tileset animation.
    pub items_per_tile_count: u32,
    /// `GMS2TileCount`.
    pub tile_count: u32,
    /// The exported sprite as a SPRT resource id (`GMS2ExportedSprite`,
    /// GameMaker 2023.8+, :135-143). Before 2023.8 the field is written as 0
    /// (:203); a non-zero value there is how 2023.8 is detected (:240-247).
    pub exported_sprite: i32,
    /// `GMS2FrameLength`: time of each frame in microseconds.
    pub frame_length: i64,
    /// `GMS2TileIds`: `tile_count * items_per_tile_count` tile ids.
    pub tile_ids: Vec<u32>,
}

/// A background or tileset (`UndertaleBackground`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BgndEntry {
    /// Reference to the background name string (e.g. "bg_Sky", "tile_WoodFloor").
    pub name: StringRef,
    /// `Transparent` (UndertaleBackground.cs:53).
    pub transparent: bool,
    /// `Smooth` (:58).
    pub smooth: bool,
    /// `Preload` (:63).
    pub preload: bool,
    /// `Texture`: index of the TPAG item (:68); `None` for a null pointer.
    pub texture: Option<u32>,
    /// The GMS2 tileset fields; present exactly in GMS2 files (:182, :221).
    pub tileset: Option<Tileset>,
}

/// Parsed BGND chunk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Bgnd {
    /// One slot per pointer: `None` is a removed object (a null pointer,
    /// 2024.11+; UndertaleChunkTypes.cs:291-308).
    pub backgrounds: Vec<Option<BgndEntry>>,
    /// `Align`: whether objects are padded to 8 bytes. True unless some pointer
    /// of the file is not 8-aligned (UndertaleChunkTypes.cs:259, :297).
    pub aligned: bool,
}

/// A background with its references still raw (pointers).
struct RawBackground {
    name: u32,
    transparent: bool,
    smooth: bool,
    preload: bool,
    texture: u32,
    tileset: Option<Tileset>,
}

struct RawBgnd {
    backgrounds: Vec<Option<RawBackground>>,
    aligned: bool,
    /// Absolute offset just past the last object.
    end: usize,
}

fn read_tileset(c: &mut Cursor, v: FormatVersion, file_len: usize) -> Result<Tileset> {
    let version = c.read_u32()?;
    let tile_width = c.read_u32()?;
    let tile_height = c.read_u32()?;
    let separation = if v.is_at_least(2024, 14, 1, 0) {
        Some(TileSeparation {
            x: c.read_u32()?,
            y: c.read_u32()?,
        })
    } else {
        None
    };
    let output_border_x = c.read_u32()?;
    let output_border_y = c.read_u32()?;
    let tile_columns = c.read_u32()?;
    let items_per_tile_count = c.read_u32()?;
    let tile_count = c.read_u32()?;
    // Both before and after 2023.8 the field is a 32-bit id; UndertaleModTool
    // refuses ids below -1 (UndertaleIO.cs:105-106).
    let exported_sprite = c.read_i32()?;
    if exported_sprite < -1 {
        return Err(parse_error(
            "BGND",
            format!("invalid exported sprite id {exported_sprite}"),
        ));
    }
    let frame_length = c.read_i64()?;
    let ids = u64::from(tile_count) * u64::from(items_per_tile_count);
    if ids.saturating_mul(4) > file_len as u64 {
        return Err(parse_error(
            "BGND",
            format!("tile id count {ids} cannot fit in the file"),
        ));
    }
    let mut tile_ids = Vec::with_capacity(ids as usize);
    for _ in 0..ids {
        tile_ids.push(c.read_u32()?);
    }
    Ok(Tileset {
        version,
        tile_width,
        tile_height,
        separation,
        output_border_x,
        output_border_y,
        tile_columns,
        items_per_tile_count,
        tile_count,
        exported_sprite,
        frame_length,
        tile_ids,
    })
}

/// Read the list at the current version, keeping references raw.
/// `UndertaleAlignUpdatedListChunk.UnserializeChunk` (UndertaleChunkTypes.cs:285-326).
fn read_raw(cx: &ParseCx, chunk: ChunkSlice) -> Result<RawBgnd> {
    let v = cx.version();
    let mut c = cx.cursor_at(chunk.start);
    let count = c.read_u32()?;
    let count = checked_count(cx, count, 4, "BGND")?;
    let mut pointers = Vec::with_capacity(count);
    let mut aligned = true;
    for _ in 0..count {
        let p = c.read_u32()?;
        aligned &= (p as usize).is_multiple_of(ALIGNMENT);
        pointers.push(p);
    }
    if pointers.contains(&0) && !(v.is_at_least(2024, 11, 0, 0) && count > 0) {
        return Err(Error::Unsupported {
            chunk: "BGND",
            message: "null background pointer before 2024.11: UndertaleModTool drops such slots \
                      when reading (UndertaleChunkTypes.cs:307), which would renumber the \
                      backgrounds and cannot be written back"
                .into(),
        });
    }
    let mut backgrounds = Vec::with_capacity(count);
    for (i, &p) in pointers.iter().enumerate() {
        if p == 0 {
            backgrounds.push(None);
            continue;
        }
        if aligned {
            skip_alignment(&mut c, ALIGNMENT, "BGND")?;
        }
        expect_object_at(&c, p, "BGND", i)?;
        let name = c.read_u32()?;
        let transparent = read_bool32(&mut c, "BGND")?;
        let smooth = read_bool32(&mut c, "BGND")?;
        let preload = read_bool32(&mut c, "BGND")?;
        let texture = c.read_u32()?;
        let tileset = if v.is_gms2() {
            Some(read_tileset(&mut c, v, cx.file().len())?)
        } else {
            None
        };
        backgrounds.push(Some(RawBackground {
            name,
            transparent,
            smooth,
            preload,
            texture,
            tileset,
        }));
    }
    Ok(RawBgnd {
        backgrounds,
        aligned,
        end: c.position(),
    })
}

impl ChunkData for Bgnd {
    const MAGIC: [u8; 4] = *b"BGND";

    fn parse(cx: &ParseCx, chunk: ChunkSlice) -> Result<Self> {
        let raw = read_raw(cx, chunk)?;
        expect_zero_tail(cx, &cx.cursor_at(raw.end), chunk, "BGND")?;
        let mut backgrounds = Vec::with_capacity(raw.backgrounds.len());
        for b in raw.backgrounds {
            backgrounds.push(match b {
                None => None,
                Some(b) => Some(BgndEntry {
                    name: cx.string(b.name)?,
                    transparent: b.transparent,
                    smooth: b.smooth,
                    preload: b.preload,
                    texture: cx.opt_object_index(b"TPAG", b.texture)?,
                    tileset: b.tileset,
                }),
            });
        }
        Ok(Self {
            backgrounds,
            aligned: raw.aligned,
        })
    }

    fn serialize(&self, w: &mut ChunkWriter) -> Result<()> {
        let v = w.version();
        let count = u32::try_from(self.backgrounds.len())
            .map_err(|_| parse_error("BGND", "background count does not fit in u32".into()))?;
        w.write_u32(count);
        let slots = w.reserve_slots(self.backgrounds.len());
        for (i, b) in self.backgrounds.iter().enumerate() {
            if self.aligned {
                w.align(ALIGNMENT);
            }
            let Some(b) = b else { continue };
            w.begin_object(slots, i)?;
            w.write_string(b.name);
            w.write_bool32(b.transparent);
            w.write_bool32(b.smooth);
            w.write_bool32(b.preload);
            w.write_opt_object_ref(*b"TPAG", b.texture);
            if b.tileset.is_some() != v.is_gms2() {
                return Err(parse_error(
                    "BGND",
                    format!("background {i}: tileset fields must be present exactly in GMS2 files (UndertaleBackground.cs:182)"),
                ));
            }
            if let Some(t) = &b.tileset {
                write_tileset(w, v, t, i)?;
            }
        }
        Ok(())
    }

    /// Version probes of this chunk, in UndertaleModTool's order:
    ///
    /// 1. `CheckForGM2024_14_1` (UndertaleChunks.cs:767-838), object-counting
    ///    pass (:862); the real pass skips it (:850-853).
    /// 2. The 2023.8 detection in `UndertaleBackground.Unserialize`
    ///    (UndertaleBackground.cs:236-247), **real pass only** (the counting pass
    ///    of this chunk does not visit objects, UndertaleChunkTypes.cs:328-355):
    ///    a non-zero exported sprite id before 2023.8 raises the version.
    fn detect_version(cx: &ParseCx, chunk: ChunkSlice) -> Result<()> {
        check_for_2024_14_1(cx, chunk)?;
        if cx.version().is_gms2() && !cx.version().is_at_least(2023, 8, 0, 0) {
            let raw = read_raw(cx, chunk)?;
            let exported = raw
                .backgrounds
                .iter()
                .flatten()
                .filter_map(|b| b.tileset.as_ref())
                .any(|t| t.exported_sprite != 0);
            if exported {
                set_gms2_version(cx, (2023, 8, 0, 0), None)?;
            }
        }
        Ok(())
    }
}

fn write_tileset(w: &mut ChunkWriter, v: FormatVersion, t: &Tileset, i: usize) -> Result<()> {
    w.write_u32(t.version);
    w.write_u32(t.tile_width);
    w.write_u32(t.tile_height);
    if t.separation.is_some() != v.is_at_least(2024, 14, 1, 0) {
        return Err(parse_error(
            "BGND",
            format!("background {i}: tile separation must be present exactly from 2024.14.1 (UndertaleBackground.cs:187)"),
        ));
    }
    if let Some(s) = t.separation {
        w.write_u32(s.x);
        w.write_u32(s.y);
    }
    w.write_u32(t.output_border_x);
    w.write_u32(t.output_border_y);
    w.write_u32(t.tile_columns);
    w.write_u32(t.items_per_tile_count);
    w.write_u32(t.tile_count);
    if v.is_at_least(2023, 8, 0, 0) {
        if t.exported_sprite < -1 {
            return Err(parse_error(
                "BGND",
                format!("invalid exported sprite id {}", t.exported_sprite),
            ));
        }
        w.write_i32(t.exported_sprite);
    } else {
        if t.exported_sprite != 0 {
            return Err(parse_error(
                "BGND",
                format!("background {i}: an exported sprite needs 2023.8+ (UndertaleBackground.cs:201-204)"),
            ));
        }
        w.write_i32(0);
    }
    w.write_i64(t.frame_length);
    // "Bad tile list length, should be tile count * frame count"
    // (UndertaleBackground.cs:206-207).
    if t.tile_ids.len() as u64 != u64::from(t.tile_count) * u64::from(t.items_per_tile_count) {
        return Err(parse_error(
            "BGND",
            format!("background {i}: tile list length must be tile count * frame count"),
        ));
    }
    for &id in &t.tile_ids {
        w.write_u32(id);
    }
    Ok(())
}

/// `UndertaleChunkBGND.CheckForGM2024_14_1` (UndertaleChunks.cs:767-838).
fn check_for_2024_14_1(cx: &ParseCx, chunk: ChunkSlice) -> Result<()> {
    let v = cx.version();
    if !v.is_at_least(2024, 13, 0, 0) || v.is_at_least(2024, 14, 1, 0) {
        return Ok(());
    }
    let start = chunk.start;
    let chunk_end = chunk.end;
    let mut c = cx.cursor_at(start);
    let bg_count = c.read_u32()?;
    for i in 0..bg_count {
        // Find the background's start position, and the next one's.
        let mut c = cx.cursor_at(start + 4 + 4 * i as usize);
        let bg_ptr = c.read_u32()?;
        if bg_ptr == 0 {
            // Removed asset.
            continue;
        }
        let mut next_bg_ptr = 0u32;
        let mut j = i;
        loop {
            if next_bg_ptr != 0 {
                break;
            }
            j += 1;
            if j >= bg_count {
                break;
            }
            next_bg_ptr = c.read_u32()?;
        }
        // Skip to GMS2ItemsPerTileCount at its pre-2024.14.1 location (11 words).
        let mut c = cx.cursor_at(bg_ptr as usize + 11 * 4);
        let items_per_tile_count = c.read_u32()?;
        let tile_count = c.read_u32()?;
        // The theoretical end given the above, against the actual end.
        let mut theoretical_end = bg_ptr.wrapping_add(16 * 4).wrapping_add(
            items_per_tile_count
                .wrapping_mul(tile_count)
                .wrapping_mul(4),
        );
        if next_bg_ptr == 0 {
            // Align to 16 bytes and compare against the chunk end.
            if !theoretical_end.is_multiple_of(16) {
                theoretical_end = theoretical_end.wrapping_add(16 - theoretical_end % 16);
            }
            if theoretical_end != chunk_end as u32 {
                // Probably 2024.14.1.
                set_gms2_version(cx, (2024, 14, 1, 0), None)?;
                break;
            }
        } else {
            // Align to 8 bytes and compare against the next background's start.
            if !theoretical_end.is_multiple_of(8) {
                theoretical_end = theoretical_end.wrapping_add(8 - theoretical_end % 8);
            }
            if theoretical_end != next_bg_ptr {
                set_gms2_version(cx, (2024, 14, 1, 0), None)?;
                break;
            }
        }
    }
    Ok(())
}
