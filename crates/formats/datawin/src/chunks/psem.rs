//! PSEM chunk: particle system emitters (GameMaker 2023.2+).
//!
//! Layout: `UndertaleChunkPSEM` (UndertaleChunks.cs:2683-2821) over a pointer
//! list (`UndertalePointerList`, UndertaleLists.cs:422-490 write, :493-586 read)
//! of `UndertaleParticleSystemEmitter` (Models/UndertaleParticleSystem.cs:101-606).
//! The chunk is `align 4`, `u32 version = 1`, then the pointer list.
//!
//! The emitter layout changed in 2023.4, 2023.6 and 2023.8 without any version
//! field; UndertaleModTool tells them apart by emitter size
//! ([`Psem::detect_version`](ChunkData::detect_version)).

use crate::chunk::{ChunkData, ChunkSlice};
use crate::chunks::seqn::{
    expect_zero_tail, gated, open_enum, parse_err, probe_pointer_list_nulls, read_align,
    read_bool32, read_pointer_list, read_resource_id, set_gms2_version, write_object_list,
};
use crate::context::ParseCx;
use crate::cursor::Cursor;
use crate::error::{Error, Result};
use crate::string_table::StringRef;
use crate::writer::ChunkWriter;

/// Parsed PSEM chunk.
#[derive(Debug, Clone, PartialEq)]
pub struct Psem {
    /// The emitters by slot; `None` is a removed object (a null pointer, a
    /// 2024.11+ feature, UndertaleLists.cs:509-521).
    pub emitters: Vec<Option<Emitter>>,
}

/// Refuse versions before 2023.2 (`InvalidOperationException` in
/// UndertaleChunks.cs:2778, :2790, :2809).
pub(crate) fn require_2023_2(
    chunk: &'static str,
    version: crate::version::FormatVersion,
) -> Result<()> {
    if version.is_at_least(2023, 2, 0, 0) {
        Ok(())
    } else {
        Err(Error::Unsupported {
            chunk,
            message: "the chunk exists only from GameMaker 2023.2; UndertaleModTool throws \
                      InvalidOperationException otherwise (UndertaleChunks.cs:2778)"
                .into(),
        })
    }
}

impl Psem {
    fn read_header<'f>(cx: &ParseCx<'f>, chunk: ChunkSlice) -> Result<Cursor<'f>> {
        require_2023_2("PSEM", cx.version())?;
        let mut c = cx.cursor_at(chunk.start);
        read_align(&mut c, 4, "PSEM")?;
        let version = c.read_u32()?;
        if version != 1 {
            return Err(parse_err(
                "PSEM",
                format!("expected PSEM version 1, got {version} (UndertaleChunks.cs:2796)"),
            ));
        }
        Ok(c)
    }
}

/// `UndertaleChunkPSEM.CheckPsemVersion` (UndertaleChunks.cs:2688-2773): the
/// emitter layout is identified by its size. The cursor is just after the
/// chunk's version word and is left where it was.
fn check_psem_version(cx: &ParseCx, c: &mut Cursor, chunk: ChunkSlice) -> Result<()> {
    let unrecognized = |message: String| Error::Unsupported {
        chunk: "PSEM",
        message,
    };
    if cx.version().is_at_least(2023, 8, 0, 0) {
        return Ok(());
    }
    let back = c.position();
    let count = c.read_u32()?;
    // 2023.2 automatically adds eleven, later versions don't (UndertaleChunks.cs:2703).
    if count < 11 && !cx.version().is_at_least(2023, 4, 0, 0) {
        set_gms2_version(cx, 2023, 4, 0, 0);
    }
    if count == 0 {
        c.seek(back);
        return Ok(());
    }
    if count == 1 {
        // Consistent padding means the chunk length gives the emitter size (UndertaleChunks.cs:2715-2745).
        match chunk.len() {
            0xF8 => {
                if !cx.version().is_at_least(2023, 8, 0, 0) {
                    set_gms2_version(cx, 2023, 8, 0, 0);
                }
            }
            0xD8 => {
                if !cx.version().is_at_least(2023, 6, 0, 0) {
                    set_gms2_version(cx, 2023, 6, 0, 0);
                }
            }
            0xC8 => {
                if !cx.version().is_at_least(2023, 4, 0, 0) {
                    set_gms2_version(cx, 2023, 4, 0, 0);
                }
            }
            _ => {
                c.seek(back);
                return Err(unrecognized(
                    "unrecognized PSEM size with only one element (UndertaleChunks.cs:2738)".into(),
                ));
            }
        }
        c.seek(back);
        return Ok(());
    }
    // More than one emitter: the distance between the first two pointers is the
    // emitter size (UndertaleChunks.cs:2746-2771).
    let first = c.read_u32()?;
    let second = c.read_u32()?;
    match second.wrapping_sub(first) {
        0xEC => {
            if !cx.version().is_at_least(2023, 8, 0, 0) {
                set_gms2_version(cx, 2023, 8, 0, 0);
            }
        }
        0xC0 => {
            if !cx.version().is_at_least(2023, 6, 0, 0) {
                set_gms2_version(cx, 2023, 6, 0, 0);
            }
        }
        0xBC => {
            if !cx.version().is_at_least(2023, 4, 0, 0) {
                set_gms2_version(cx, 2023, 4, 0, 0);
            }
        }
        0xB0 => {}
        _ => {
            c.seek(back);
            return Err(unrecognized(format!(
                "unrecognized PSEM size with {count} elements (UndertaleChunks.cs:2767)"
            )));
        }
    }
    c.seek(back);
    Ok(())
}

impl ChunkData for Psem {
    const MAGIC: [u8; 4] = *b"PSEM";

    fn parse(cx: &ParseCx, chunk: ChunkSlice) -> Result<Self> {
        let mut c = Self::read_header(cx, chunk)?;
        let emitters = read_pointer_list(cx, &mut c, "PSEM", false, |c| Emitter::read(cx, c))?;
        expect_zero_tail(cx, &c, chunk, "PSEM")?;
        Ok(Self { emitters })
    }

    fn serialize(&self, w: &mut ChunkWriter) -> Result<()> {
        // UndertaleChunkPSEM.SerializeChunk (UndertaleChunks.cs:2775-2785).
        require_2023_2("PSEM", w.version())?;
        w.align(4);
        w.write_u32(1);
        write_object_list(w, &self.emitters, |w, e| e.write(w))
    }

    /// `UndertaleChunkPSEM.UnserializeObjectCount` (UndertaleChunks.cs:2804-2821): after the
    /// version word, `CheckPsemVersion` (:2688-2773) raises the version to 2023.4, 2023.6 or
    /// 2023.8 by emitter size, then the pointer list's counting pass raises it to 2024.11 on a
    /// null pointer (UndertaleLists.cs:602-614). Both run in UndertaleModTool's counting pass.
    /// The real pass only repeats `CheckPsemVersion` if the counting pass did not run it
    /// (UndertaleChunks.cs:2787-2802), which never happens here.
    fn detect_version(cx: &ParseCx, chunk: ChunkSlice) -> Result<()> {
        let mut c = Self::read_header(cx, chunk)?;
        check_psem_version(cx, &mut c, chunk)?;
        // Emitters have a static size, so the counting pass only reads the pointers.
        probe_pointer_list_nulls(cx, &mut c)
    }
}

// ---------------------------------------------------------------------------
// Emitter.
// ---------------------------------------------------------------------------

open_enum! {
    /// `EmitMode` (Models/UndertaleParticleSystem.cs:118-122).
    EmitMode(i32) {
        STREAM = 0,
        BURST = 1,
    }
}

open_enum! {
    /// `DistributionEnum` (Models/UndertaleParticleSystem.cs:123-128).
    Distribution(i32) {
        LINEAR = 0,
        GAUSSIAN = 1,
        INVERSE_GAUSSIAN = 2,
    }
}

open_enum! {
    /// `EmitterShape` (Models/UndertaleParticleSystem.cs:129-135).
    EmitterShape(i32) {
        RECTANGLE = 0,
        ELLIPSE = 1,
        DIAMOND = 2,
        LINE = 3,
    }
}

open_enum! {
    /// `TextureEnum` (Models/UndertaleParticleSystem.cs:136-153).
    ParticleTexture(i32) {
        NONE = -1,
        PIXEL = 0,
        DISK = 1,
        SQUARE = 2,
        LINE = 3,
        STAR = 4,
        CIRCLE = 5,
        RING = 6,
        SPHERE = 7,
        FLARE = 8,
        SPARK = 9,
        EXPLOSION = 10,
        CLOUD = 11,
        SMOKE = 12,
        SNOW = 13,
    }
}

open_enum! {
    /// `TimeUnitEnum` (Models/UndertaleParticleSystem.cs:154-158).
    TimeUnit(i32) {
        SECONDS = 0,
        FRAMES = 1,
    }
}

/// How many particles an emitter emits (`EmitCount`, Models/UndertaleParticleSystem.cs:184).
///
/// Before 2023.8 the field is an i32 (read :523, written :439); from 2023.8 the same
/// word is the bits of a float (read :513, written :429). UndertaleModTool converts the
/// float to an `int` when reading, losing any fractional part; the float is kept
/// here because the file stores it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum EmitCount {
    /// An i32 (before 2023.8).
    Count(i32),
    /// A float (2023.8+).
    Amount(f32),
}

/// The timing fields added in GameMaker 2023.8 (Models/UndertaleParticleSystem.cs:190-240,
/// :427-437, :511-521).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EmitTiming {
    /// `EmitRelative` (:190), "always 0" per UndertaleModTool's comment.
    pub emit_relative: bool,
    /// `DelayMin` (:198).
    pub delay_min: f32,
    /// `DelayMax` (:206).
    pub delay_max: f32,
    /// `DelayUnit` (:214).
    pub delay_unit: TimeUnit,
    /// `IntervalMin` (:224).
    pub interval_min: f32,
    /// `IntervalMax` (:232).
    pub interval_max: f32,
    /// `IntervalUnit` (:240).
    pub interval_unit: TimeUnit,
}

/// The sprite animation flags added in GameMaker 2023.4 (Models/UndertaleParticleSystem.cs:294-304,
/// :450-454, :535-539).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpriteFlags {
    /// `Animate` (:294).
    pub animate: bool,
    /// `Stretch` (:299).
    pub stretch: bool,
    /// `IsRandom` (:304).
    pub is_random: bool,
}

/// Min, max, increase and wiggle of one size axis (2023.8+).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SizeAxis {
    /// `SizeMinX`/`SizeMinY` (:325, :345).
    pub min: f32,
    /// `SizeMaxX`/`SizeMaxY` (:330, :350).
    pub max: f32,
    /// `SizeIncreaseX`/`SizeIncreaseY` (:335, :355).
    pub increase: f32,
    /// `SizeWiggleX`/`SizeWiggleY` (:340, :360).
    pub wiggle: f32,
}

/// The particle size fields (Models/UndertaleParticleSystem.cs:322-380).
///
/// Before 2023.8 one value of each; from 2023.8 one per axis, stored in the order
/// min X, max X, min Y, max Y, increase X, increase Y, wiggle X, wiggle Y
/// (written :464-474, read :549-559).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ParticleSize {
    /// Before 2023.8: `SizeMin`, `SizeMax`, `SizeIncrease`, `SizeWiggle` (:362-380).
    Uniform {
        min: f32,
        max: f32,
        increase: f32,
        wiggle: f32,
    },
    /// 2023.8+.
    PerAxis { x: SizeAxis, y: SizeAxis },
}

/// A particle system emitter (`UndertaleParticleSystemEmitter`,
/// Models/UndertaleParticleSystem.cs:101-606). Fields are in disk order.
///
/// Resource references are plain ids (-1 for none, UndertaleIO.cs:105-111).
#[derive(Debug, Clone, PartialEq)]
pub struct Emitter {
    /// Name (:163).
    pub name: Option<StringRef>,
    /// Whether the emitter is enabled; present exactly from 2023.6 (:171, written :424-425, read :508-509).
    pub enabled: Option<bool>,
    /// Emit mode (:176).
    pub mode: EmitMode,
    /// Particles to emit (:184).
    pub emit_count: EmitCount,
    /// Delay and interval; present exactly from 2023.8 (written :427-437, read :511-521).
    pub timing: Option<EmitTiming>,
    /// Distribution (:245).
    pub distribution: Distribution,
    /// Shape (:250).
    pub shape: EmitterShape,
    /// Region X (:255).
    pub region_x: f32,
    /// Region Y (:260).
    pub region_y: f32,
    /// Region width (:265).
    pub region_width: f32,
    /// Region height (:270).
    pub region_height: f32,
    /// Rotation (:275).
    pub rotation: f32,
    /// Sprite id, -1 for none (:280).
    pub sprite: i32,
    /// Preset texture (:285).
    pub texture: ParticleTexture,
    /// Frame index (:289).
    pub frame_index: f32,
    /// Animate/stretch/random flags; present exactly from 2023.4 (written :450-454, read :535-539).
    pub sprite_flags: Option<SpriteFlags>,
    /// Start colour (:306).
    pub start_color: u32,
    /// Mid colour (:308).
    pub mid_color: u32,
    /// End colour (:310).
    pub end_color: u32,
    /// Additive blend (:312).
    pub additive_blend: bool,
    /// Lifetime minimum (:314).
    pub lifetime_min: f32,
    /// Lifetime maximum (:316).
    pub lifetime_max: f32,
    /// Scale X (:318).
    pub scale_x: f32,
    /// Scale Y (:320).
    pub scale_y: f32,
    /// Size fields (:322-380).
    pub size: ParticleSize,
    /// Speed minimum (:382).
    pub speed_min: f32,
    /// Speed maximum (:384).
    pub speed_max: f32,
    /// Speed increase (:386).
    pub speed_increase: f32,
    /// Speed wiggle (:388).
    pub speed_wiggle: f32,
    /// Gravity force (:390).
    pub gravity_force: f32,
    /// Gravity direction (:392).
    pub gravity_direction: f32,
    /// Direction minimum (:394).
    pub direction_min: f32,
    /// Direction maximum (:396).
    pub direction_max: f32,
    /// Direction increase (:398).
    pub direction_increase: f32,
    /// Direction wiggle (:400).
    pub direction_wiggle: f32,
    /// Orientation minimum (:402).
    pub orientation_min: f32,
    /// Orientation maximum (:404).
    pub orientation_max: f32,
    /// Orientation increase (:406).
    pub orientation_increase: f32,
    /// Orientation wiggle (:408).
    pub orientation_wiggle: f32,
    /// Orientation relative (:410).
    pub orientation_relative: bool,
    /// Emitter id spawned on death, -1 for none (:412).
    pub spawn_on_death: i32,
    /// Number spawned on death (:414).
    pub spawn_on_death_count: i32,
    /// Emitter id spawned on update, -1 for none (:416).
    pub spawn_on_update: i32,
    /// Number spawned on update (:418).
    pub spawn_on_update_count: i32,
}

impl Emitter {
    /// `UndertaleParticleSystemEmitter.Unserialize` (Models/UndertaleParticleSystem.cs:505-589).
    fn read(cx: &ParseCx, c: &mut Cursor) -> Result<Self> {
        let v = cx.version();
        let ctx = "PSEM";
        let name = cx.opt_string(c.read_u32()?)?;
        let enabled = if v.is_at_least(2023, 6, 0, 0) {
            Some(read_bool32(c, ctx)?)
        } else {
            None
        };
        let mode = EmitMode(c.read_i32()?);
        let (emit_count, timing) = if v.is_at_least(2023, 8, 0, 0) {
            let emit_count = EmitCount::Amount(c.read_f32()?);
            let timing = EmitTiming {
                emit_relative: read_bool32(c, ctx)?,
                delay_min: c.read_f32()?,
                delay_max: c.read_f32()?,
                delay_unit: TimeUnit(c.read_i32()?),
                interval_min: c.read_f32()?,
                interval_max: c.read_f32()?,
                interval_unit: TimeUnit(c.read_i32()?),
            };
            (emit_count, Some(timing))
        } else {
            (EmitCount::Count(c.read_i32()?), None)
        };
        let distribution = Distribution(c.read_i32()?);
        let shape = EmitterShape(c.read_i32()?);
        let region_x = c.read_f32()?;
        let region_y = c.read_f32()?;
        let region_width = c.read_f32()?;
        let region_height = c.read_f32()?;
        let rotation = c.read_f32()?;
        let sprite = read_resource_id(c, ctx)?;
        let texture = ParticleTexture(c.read_i32()?);
        let frame_index = c.read_f32()?;
        let sprite_flags = if v.is_at_least(2023, 4, 0, 0) {
            Some(SpriteFlags {
                animate: read_bool32(c, ctx)?,
                stretch: read_bool32(c, ctx)?,
                is_random: read_bool32(c, ctx)?,
            })
        } else {
            None
        };
        let start_color = c.read_u32()?;
        let mid_color = c.read_u32()?;
        let end_color = c.read_u32()?;
        let additive_blend = read_bool32(c, ctx)?;
        let lifetime_min = c.read_f32()?;
        let lifetime_max = c.read_f32()?;
        let scale_x = c.read_f32()?;
        let scale_y = c.read_f32()?;
        let size = if v.is_at_least(2023, 8, 0, 0) {
            let (min_x, max_x, min_y, max_y) =
                (c.read_f32()?, c.read_f32()?, c.read_f32()?, c.read_f32()?);
            let (inc_x, inc_y, wig_x, wig_y) =
                (c.read_f32()?, c.read_f32()?, c.read_f32()?, c.read_f32()?);
            ParticleSize::PerAxis {
                x: SizeAxis {
                    min: min_x,
                    max: max_x,
                    increase: inc_x,
                    wiggle: wig_x,
                },
                y: SizeAxis {
                    min: min_y,
                    max: max_y,
                    increase: inc_y,
                    wiggle: wig_y,
                },
            }
        } else {
            ParticleSize::Uniform {
                min: c.read_f32()?,
                max: c.read_f32()?,
                increase: c.read_f32()?,
                wiggle: c.read_f32()?,
            }
        };
        Ok(Self {
            name,
            enabled,
            mode,
            emit_count,
            timing,
            distribution,
            shape,
            region_x,
            region_y,
            region_width,
            region_height,
            rotation,
            sprite,
            texture,
            frame_index,
            sprite_flags,
            start_color,
            mid_color,
            end_color,
            additive_blend,
            lifetime_min,
            lifetime_max,
            scale_x,
            scale_y,
            size,
            speed_min: c.read_f32()?,
            speed_max: c.read_f32()?,
            speed_increase: c.read_f32()?,
            speed_wiggle: c.read_f32()?,
            gravity_force: c.read_f32()?,
            gravity_direction: c.read_f32()?,
            direction_min: c.read_f32()?,
            direction_max: c.read_f32()?,
            direction_increase: c.read_f32()?,
            direction_wiggle: c.read_f32()?,
            orientation_min: c.read_f32()?,
            orientation_max: c.read_f32()?,
            orientation_increase: c.read_f32()?,
            orientation_wiggle: c.read_f32()?,
            orientation_relative: read_bool32(c, ctx)?,
            spawn_on_death: read_resource_id(c, ctx)?,
            spawn_on_death_count: c.read_i32()?,
            spawn_on_update: read_resource_id(c, ctx)?,
            spawn_on_update_count: c.read_i32()?,
        })
    }

    /// `UndertaleParticleSystemEmitter.Serialize` (Models/UndertaleParticleSystem.cs:421-503).
    fn write(&self, w: &mut ChunkWriter) -> Result<()> {
        let v = w.version();
        let ctx = "PSEM";
        w.write_opt_string(self.name);
        if let Some(e) = gated(
            v.is_at_least(2023, 6, 0, 0),
            &self.enabled,
            ctx,
            "emitter enabled flag (2023.6+)",
        )? {
            w.write_bool32(*e);
        }
        w.write_i32(self.mode.0);
        let timing = gated(
            v.is_at_least(2023, 8, 0, 0),
            &self.timing,
            ctx,
            "emitter delay/interval (2023.8+)",
        )?;
        match (timing, self.emit_count) {
            (Some(t), EmitCount::Amount(n)) => {
                w.write_f32(n);
                w.write_bool32(t.emit_relative);
                w.write_f32(t.delay_min);
                w.write_f32(t.delay_max);
                w.write_i32(t.delay_unit.0);
                w.write_f32(t.interval_min);
                w.write_f32(t.interval_max);
                w.write_i32(t.interval_unit.0);
            }
            (None, EmitCount::Count(n)) => w.write_i32(n),
            (Some(_), EmitCount::Count(_)) => {
                return Err(parse_err(
                    ctx,
                    "emit count is an i32 but this version stores a float (2023.8+)",
                ))
            }
            (None, EmitCount::Amount(_)) => {
                return Err(parse_err(
                    ctx,
                    "emit count is a float but this version stores an i32 (before 2023.8)",
                ))
            }
        }
        w.write_i32(self.distribution.0);
        w.write_i32(self.shape.0);
        w.write_f32(self.region_x);
        w.write_f32(self.region_y);
        w.write_f32(self.region_width);
        w.write_f32(self.region_height);
        w.write_f32(self.rotation);
        w.write_i32(self.sprite);
        w.write_i32(self.texture.0);
        w.write_f32(self.frame_index);
        if let Some(f) = gated(
            v.is_at_least(2023, 4, 0, 0),
            &self.sprite_flags,
            ctx,
            "emitter sprite flags (2023.4+)",
        )? {
            w.write_bool32(f.animate);
            w.write_bool32(f.stretch);
            w.write_bool32(f.is_random);
        }
        w.write_u32(self.start_color);
        w.write_u32(self.mid_color);
        w.write_u32(self.end_color);
        w.write_bool32(self.additive_blend);
        w.write_f32(self.lifetime_min);
        w.write_f32(self.lifetime_max);
        w.write_f32(self.scale_x);
        w.write_f32(self.scale_y);
        match (v.is_at_least(2023, 8, 0, 0), self.size) {
            (true, ParticleSize::PerAxis { x, y }) => {
                w.write_f32(x.min);
                w.write_f32(x.max);
                w.write_f32(y.min);
                w.write_f32(y.max);
                w.write_f32(x.increase);
                w.write_f32(y.increase);
                w.write_f32(x.wiggle);
                w.write_f32(y.wiggle);
            }
            (
                false,
                ParticleSize::Uniform {
                    min,
                    max,
                    increase,
                    wiggle,
                },
            ) => {
                w.write_f32(min);
                w.write_f32(max);
                w.write_f32(increase);
                w.write_f32(wiggle);
            }
            (true, ParticleSize::Uniform { .. }) => {
                return Err(parse_err(
                    ctx,
                    "uniform size but this version stores per-axis sizes (2023.8+)",
                ))
            }
            (false, ParticleSize::PerAxis { .. }) => {
                return Err(parse_err(
                    ctx,
                    "per-axis size but this version stores uniform sizes (before 2023.8)",
                ))
            }
        }
        w.write_f32(self.speed_min);
        w.write_f32(self.speed_max);
        w.write_f32(self.speed_increase);
        w.write_f32(self.speed_wiggle);
        w.write_f32(self.gravity_force);
        w.write_f32(self.gravity_direction);
        w.write_f32(self.direction_min);
        w.write_f32(self.direction_max);
        w.write_f32(self.direction_increase);
        w.write_f32(self.direction_wiggle);
        w.write_f32(self.orientation_min);
        w.write_f32(self.orientation_max);
        w.write_f32(self.orientation_increase);
        w.write_f32(self.orientation_wiggle);
        w.write_bool32(self.orientation_relative);
        w.write_i32(self.spawn_on_death);
        w.write_i32(self.spawn_on_death_count);
        w.write_i32(self.spawn_on_update);
        w.write_i32(self.spawn_on_update_count);
        Ok(())
    }
}
