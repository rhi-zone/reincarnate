//! ACRV chunk: animation curves (GameMaker 2.3+), and the animation curve model
//! that sequences embed.
//!
//! Layout: `UndertaleChunkACRV` (UndertaleChunks.cs:2381-2472) over
//! `UndertaleListChunk<UndertaleAnimationCurve>`: zero padding to a multiple of 4
//! (absolute), the `u32` version 1, then an `UndertalePointerList`
//! (UndertaleLists.cs:422-490 write, 493-585 read) of curves
//! (Models/UndertaleAnimationCurve.cs:54-80): name, graph type, and a
//! `UndertaleSimpleList<Channel>` (a `u32` count and the channels inline), each
//! channel holding a name, curve type, iteration count and a
//! `UndertaleSimpleList<Point>` (Models/UndertaleAnimationCurve.cs:164-181).
//! A point is 24 bytes from 2.3.1 on and 12 bytes before
//! (Models/UndertaleAnimationCurve.cs:266-296).
//!
//! # Embedding
//!
//! Sequences ([`crate::chunks::seqn`]) embed the same object, with or without its
//! name (`includeName`, Models/UndertaleAnimationCurve.cs:54-80): keyframe curves
//! have none, a track's owned curves have one. [`AnimationCurve::read`] and
//! [`AnimationCurve::write`] take the choice as `named`.
//!
//! # Open enumerations
//!
//! UndertaleModTool casts the graph type and the curve type from raw integers
//! without validating them (Models/UndertaleAnimationCurve.cs:77, :176) and writes
//! them back unchanged (:58, :167), so [`CurveGraphType`] and [`CurveType`] are
//! transparent newtypes over the stored integer.

use crate::chunk::{ChunkData, ChunkSlice};
use crate::context::ParseCx;
use crate::cursor::Cursor;
use crate::error::{Error, Result, Site};
use crate::layout::{
    expect_padding, gated, open_enum, parse_err, pointer_table, read_gms2_list_header,
    read_objects, read_simple_list, require_gms2,
};
use crate::string_table::StringRef;
use crate::writer::ChunkWriter;

/// Where UndertaleModTool refuses ACRV outside GameMaker 2.
const REQUIRE_GMS2: &str = "UndertaleChunks.cs:2426, :2439, :2458";

open_enum! {
    /// `UndertaleAnimationCurve.GraphTypeEnum` (Models/UndertaleAnimationCurve.cs:16-28).
    CurveGraphType(u32) {
        BEZIER = 0,
        GRAPH = 1,
    }
}

open_enum! {
    /// `UndertaleAnimationCurve.Channel.CurveType` (Models/UndertaleAnimationCurve.cs:129-143).
    CurveType(u32) {
        LINEAR = 0,
        SMOOTH = 1,
        BEZIER = 2,
    }
}

/// The Bezier handles of a point (`BezierX0`..`BezierY1`,
/// Models/UndertaleAnimationCurve.cs:248-263), stored from 2.3.1 on.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BezierHandles {
    /// `BezierX0` (Models/UndertaleAnimationCurve.cs:248), first of the four
    /// handle floats in file order (:273-276, :290-293). UMT's own summary comment
    /// for this field says "Y position", which contradicts its name.
    pub x0: f32,
    /// `BezierY0` (Models/UndertaleAnimationCurve.cs:253).
    pub y0: f32,
    /// `BezierX1` (Models/UndertaleAnimationCurve.cs:258).
    pub x1: f32,
    /// `BezierY1` (Models/UndertaleAnimationCurve.cs:263).
    pub y1: f32,
}

/// A point of a channel (`Channel.Point`, Models/UndertaleAnimationCurve.cs:233-297).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CurvePoint {
    /// `X` (Models/UndertaleAnimationCurve.cs:238, :268, :285).
    pub x: f32,
    /// `Value` (Models/UndertaleAnimationCurve.cs:243, :269, :286).
    pub value: f32,
    /// The Bezier handles. `Some` exactly when the format version is at least
    /// 2.3.1; before, a single zero `u32` takes their place
    /// (Models/UndertaleAnimationCurve.cs:271-280, :288-297).
    pub bezier: Option<BezierHandles>,
}

/// A channel of a curve (`UndertaleAnimationCurve.Channel`,
/// Models/UndertaleAnimationCurve.cs:124-231).
#[derive(Debug, Clone, PartialEq)]
pub struct CurveChannel {
    /// `Name` (Models/UndertaleAnimationCurve.cs:146, :166, :175).
    pub name: Option<StringRef>,
    /// `Curve` (Models/UndertaleAnimationCurve.cs:151, :167, :176).
    pub curve: CurveType,
    /// `Iterations`, the resolution generated between control points
    /// (Models/UndertaleAnimationCurve.cs:156, :168, :177).
    pub iterations: u32,
    /// `Points` (Models/UndertaleAnimationCurve.cs:161, :169, :179).
    pub points: Vec<CurvePoint>,
}

/// An animation curve (`UndertaleAnimationCurve`, Models/UndertaleAnimationCurve.cs).
#[derive(Debug, Clone, PartialEq)]
pub struct AnimationCurve {
    /// `Name` (Models/UndertaleAnimationCurve.cs:31, :57, :76). `None` is a null
    /// string pointer, and also what a curve embedded without its name has
    /// (`includeName` false, :54-61, :73-80).
    pub name: Option<StringRef>,
    /// `GraphType` (Models/UndertaleAnimationCurve.cs:36, :58, :77).
    pub graph_type: CurveGraphType,
    /// `Channels` (Models/UndertaleAnimationCurve.cs:41, :59, :78).
    pub channels: Vec<CurveChannel>,
}

/// Parsed ACRV chunk.
#[derive(Debug, Clone, PartialEq)]
pub struct Acrv {
    /// The curve slots in pointer-list order. `None` is a removed slot (zero
    /// pointer, 2024.11+).
    pub curves: Vec<Option<AnimationCurve>>,
}

fn point_size(is_2_3_1: bool) -> usize {
    if is_2_3_1 {
        24
    } else {
        12
    }
}

impl CurvePoint {
    fn read(c: &mut Cursor, is_2_3_1: bool, context: &'static str) -> Result<Self> {
        let x = c.read_f32()?;
        let value = c.read_f32()?;
        let bezier = if is_2_3_1 {
            Some(BezierHandles {
                x0: c.read_f32()?,
                y0: c.read_f32()?,
                x1: c.read_f32()?,
                y1: c.read_f32()?,
            })
        } else {
            // UMT skips these 4 bytes (`Position += 4`, :295) and writes 0 (:278); a
            // non-zero value has no field to live in.
            let skipped = c.read_u32()?;
            if skipped != 0 {
                return Err(parse_err(
                    context,
                    format!(
                        "a pre-2.3.1 curve point has {skipped:#x} where UndertaleModTool skips \
                         four bytes and writes zero (Models/UndertaleAnimationCurve.cs:295)"
                    ),
                ));
            }
            None
        };
        Ok(Self { x, value, bezier })
    }

    fn write(&self, w: &mut ChunkWriter, is_2_3_1: bool, context: &'static str) -> Result<()> {
        w.write_f32(self.x);
        w.write_f32(self.value);
        match gated(
            &self.bezier,
            is_2_3_1,
            Site::new(context, "curve point Bezier handles (2.3.1+)"),
        )? {
            Some(b) => {
                w.write_f32(b.x0);
                w.write_f32(b.y0);
                w.write_f32(b.x1);
                w.write_f32(b.y1);
            }
            None => w.write_u32(0),
        }
        Ok(())
    }
}

impl CurveChannel {
    /// `Channel.Unserialize` (Models/UndertaleAnimationCurve.cs:172-181). With
    /// `probe` it first applies the 2.3.1 probe of the counting pass
    /// (`Channel.UnserializeChildObjectCount`, :183-228).
    fn read(cx: &ParseCx, c: &mut Cursor, context: &'static str, probe: bool) -> Result<Self> {
        let name = cx.read_opt_string(c)?;
        let curve = CurveType(c.read_u32()?);
        let iterations = c.read_u32()?;
        let point_count = c.read_u32()? as usize;
        if probe {
            probe_first_point(cx, c, point_count)?;
        }
        let is_2_3_1 = cx.version().is_at_least(2, 3, 1, 0);
        c.check_room(
            point_count,
            point_size(is_2_3_1),
            Site::new(context, "curve points"),
        )?;
        let mut points = Vec::with_capacity(point_count);
        for _ in 0..point_count {
            points.push(CurvePoint::read(c, is_2_3_1, context)?);
        }
        Ok(Self {
            name,
            curve,
            iterations,
            points,
        })
    }

    /// `Channel.Serialize` (Models/UndertaleAnimationCurve.cs:164-170).
    fn write(&self, w: &mut ChunkWriter, context: &'static str) -> Result<()> {
        let is_2_3_1 = w.version().is_at_least(2, 3, 1, 0);
        w.write_opt_string(self.name);
        w.write_u32(self.curve.0);
        w.write_u32(self.iterations);
        w.write_count(self.points.len(), Site::new(context, "curve points"))?;
        for p in &self.points {
            p.write(w, is_2_3_1, context)?;
        }
        Ok(())
    }
}

impl AnimationCurve {
    /// Read a curve at the cursor (`UndertaleAnimationCurve.Unserialize`,
    /// Models/UndertaleAnimationCurve.cs:68-80); with `named` it starts with its
    /// name, otherwise `name` is `None`. `cx.version()` selects the point layout,
    /// `context` names the chunk for errors.
    ///
    /// With `probe` the read also applies the version probe of UndertaleModTool's
    /// counting pass (`Channel.UnserializeChildObjectCount`, :183-228): a
    /// pre-2.3.1 channel whose first point shows Bezier handles raises `cx` to
    /// 2.3.1, from that channel on.
    pub(crate) fn read(
        cx: &ParseCx,
        c: &mut Cursor,
        context: &'static str,
        named: bool,
        probe: bool,
    ) -> Result<Self> {
        let name = if named { cx.read_opt_string(c)? } else { None };
        let graph_type = CurveGraphType(c.read_u32()?);
        let channels = read_simple_list(c, 16, Site::new(context, "curve channels"), |c| {
            CurveChannel::read(cx, c, context, probe)
        })?;
        Ok(Self {
            name,
            graph_type,
            channels,
        })
    }

    /// Write the curve (`UndertaleAnimationCurve.Serialize`,
    /// Models/UndertaleAnimationCurve.cs:50-61); with `named` it starts with its
    /// name. A curve written without its name must not have one: it could not be
    /// read back.
    pub(crate) fn write(
        &self,
        w: &mut ChunkWriter,
        context: &'static str,
        named: bool,
    ) -> Result<()> {
        if named {
            w.write_opt_string(self.name);
        } else if self.name.is_some() {
            return Err(parse_err(
                context,
                "an animation curve embedded without its name has a name \
                 (Models/UndertaleAnimationCurve.cs:54-61)",
            ));
        }
        w.write_u32(self.graph_type.0);
        w.write_simple_list(&self.channels, |w, ch| ch.write(w, context))
    }
}

impl ChunkData for Acrv {
    const MAGIC: [u8; 4] = *b"ACRV";

    fn parse(cx: &ParseCx, chunk: ChunkSlice) -> Result<Self> {
        let mut c = cx.cursor_at(chunk.start);
        read_gms2_list_header(cx, &mut c, chunk, "ACRV", REQUIRE_GMS2)?;
        let pointers = pointer_table(&mut c, chunk, "ACRV")?;
        let curves = read_objects(&mut c, &pointers, Site::new("ACRV", "curve"), |c| {
            AnimationCurve::read(cx, c, "ACRV", true, false)
        })?;
        expect_padding(cx, &c, chunk, "ACRV")?;
        Ok(Self { curves })
    }

    fn serialize(&self, w: &mut ChunkWriter) -> Result<()> {
        // UndertaleChunks.cs:2425-2435.
        require_gms2(w.version(), "ACRV", REQUIRE_GMS2)?;
        w.align(4);
        w.write_u32(1);
        w.write_nullable_pointer_list(&self.curves, |w, curve| curve.write(w, "ACRV", true))
    }

    /// Count pass over ACRV (`UnserializeObjectCount`, UndertaleChunks.cs:2457-2471),
    /// in UMT's order:
    ///
    /// 1. the GMS2 requirement, padding and version 1 check;
    /// 2. `CheckForGMS2_3_1` (UndertaleChunks.cs:2388-2423);
    /// 3. the null-pointer scan (UndertaleLists.cs:597-632) and the walk over the
    ///    curves (UndertaleLists.cs:634-685), which runs
    ///    `UndertaleAnimationCurve.UnserializeChildObjectCount` and, for each channel,
    ///    the duplicate of the 2.3.1 check in `Channel.UnserializeChildObjectCount`
    ///    (Models/UndertaleAnimationCurve.cs:82-100, :183-228).
    fn detect_version(cx: &ParseCx, chunk: ChunkSlice) -> Result<()> {
        let mut c = cx.cursor_at(chunk.start);
        read_gms2_list_header(cx, &mut c, chunk, "ACRV", REQUIRE_GMS2)?;
        check_for_2_3_1(cx, &c)?;
        let pointers = cx.scan_pointer_list(&mut c)?;
        let Some(&first) = pointers.first() else {
            return Ok(());
        };
        if (first as usize) < c.position() {
            return Err(Error::Parse {
                context: "ACRV",
                message: "First list item starts inside pointer list".into(),
            });
        }
        for p in pointers {
            c.seek(p as usize);
            walk_curve(cx, &mut c)?;
        }
        Ok(())
    }
}

/// Raise to 2.3.1 if the point at the cursor (just past `X` and `Value`) shows the
/// 2.3.1 layout: in 2.3 a zero `u32` sits where `BezierX0` is, and the next `u32`
/// is zero too for 2.3.1 points whose handle is at the origin
/// (UndertaleChunks.cs:2412-2420, Models/UndertaleAnimationCurve.cs:196-211).
fn raise_if_bezier_present(cx: &ParseCx, c: &mut Cursor) -> Result<()> {
    // UMT raises in both of two branches: the first word is nonzero, or it is zero
    // and the second word is zero too. The second word is read only if the first
    // is zero.
    if c.read_u32()? != 0 || c.read_u32()? == 0 {
        cx.set_gms2_version(2, 3, 1, 0)?;
    }
    Ok(())
}

/// The probe of `Channel.UnserializeChildObjectCount` (Models/UndertaleAnimationCurve.cs:192-211)
/// for a channel of `point_count` points whose data starts at the cursor: in a
/// pre-2.3.1 file the first point shows whether it has Bezier handles. The cursor
/// is not moved.
fn probe_first_point(cx: &ParseCx, c: &mut Cursor, point_count: usize) -> Result<()> {
    if cx.version().is_at_least(2, 3, 1, 0) {
        return Ok(());
    }
    let return_position = c.position();
    if point_count > 0 {
        c.skip(8)?;
        raise_if_bezier_present(cx, c)?;
    }
    c.seek(return_position);
    Ok(())
}

/// `UndertaleChunkACRV.CheckForGMS2_3_1` (UndertaleChunks.cs:2388-2423). `at` is
/// the position of the list count; the cursor is not moved.
///
/// The code reads the first curve's pointer, skips 8 bytes from the curve's start
/// (its name and graph type) and then examines the next two `u32`s. Those are the
/// curve's channel count and, if that is zero, whatever follows it, although the
/// comments there speak of the first point. This function reproduces what the code
/// does.
fn check_for_2_3_1(cx: &ParseCx, at: &Cursor) -> Result<()> {
    if cx.version().is_at_least(2, 3, 1, 0) {
        return Ok(());
    }
    let mut c = at.clone();
    let count = c.read_u32()?;
    if count == 0 {
        return Ok(());
    }
    let first = c.read_u32()?;
    c.seek(first as usize);
    c.skip(8)?;
    raise_if_bezier_present(cx, &mut c)
}

/// `UndertaleAnimationCurve.UnserializeChildObjectCount` (Models/UndertaleAnimationCurve.cs:82-100
/// with `includeName`), advancing the cursor over the curve.
fn walk_curve(cx: &ParseCx, c: &mut Cursor) -> Result<()> {
    c.skip(8)?; // Name, GraphType
    let channels = c.read_u32()?;
    for _ in 0..channels {
        walk_channel(cx, c)?;
    }
    Ok(())
}

/// `Channel.UnserializeChildObjectCount` (Models/UndertaleAnimationCurve.cs:183-228).
fn walk_channel(cx: &ParseCx, c: &mut Cursor) -> Result<()> {
    c.skip(12)?; // Name, Curve, Iterations
    let point_count = c.read_u32()? as usize;
    probe_first_point(cx, c, point_count)?;
    let size = point_size(cx.version().is_at_least(2, 3, 1, 0));
    let bytes = point_count.checked_mul(size).ok_or_else(|| Error::Parse {
        context: "ACRV",
        message: "point data size overflows".into(),
    })?;
    c.skip(bytes)
}
