//! ACRV chunk: animation curves (GameMaker 2.3+).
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

use crate::chunk::{ChunkData, ChunkSlice};
use crate::context::ParseCx;
use crate::cursor::Cursor;
use crate::error::{Error, Result, Site};
use crate::layout::{
    expect_padding, pointer_table, read_gms2_list_header, require_gms2, room_in_chunk,
};
use crate::string_table::StringRef;
use crate::writer::ChunkWriter;

/// Where UndertaleModTool refuses ACRV outside GameMaker 2.
const REQUIRE_GMS2: &str = "UndertaleChunks.cs:2426, :2439, :2458";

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
    /// `Curve`, the raw `CurveType` value (0 linear, 1 smooth, 2 Bezier,
    /// Models/UndertaleAnimationCurve.cs:129-143); UMT casts any `u32` into the
    /// enum (:176) and writes it back unchanged (:167).
    pub curve: u32,
    /// `Iterations` (Models/UndertaleAnimationCurve.cs:156, :168, :177).
    pub iterations: u32,
    /// `Points` (Models/UndertaleAnimationCurve.cs:161, :169, :179).
    pub points: Vec<CurvePoint>,
}

/// An animation curve (`UndertaleAnimationCurve`, Models/UndertaleAnimationCurve.cs).
#[derive(Debug, Clone, PartialEq)]
pub struct AnimationCurve {
    /// `Name` (Models/UndertaleAnimationCurve.cs:31, :57, :76).
    pub name: Option<StringRef>,
    /// `GraphType`, the raw `GraphTypeEnum` value (Models/UndertaleAnimationCurve.cs:16-28,
    /// :36, :58, :77); UMT casts any `u32` into the enum and writes it back unchanged.
    pub graph_type: u32,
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
    fn parse(c: &mut Cursor, is_2_3_1: bool) -> Result<Self> {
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
                return Err(Error::Parse {
                    context: "ACRV",
                    message: format!(
                        "pre-2.3.1 point has {skipped:#x} where UndertaleModTool skips four \
                         bytes and writes zero (Models/UndertaleAnimationCurve.cs:295)"
                    ),
                });
            }
            None
        };
        Ok(Self { x, value, bezier })
    }

    fn serialize(&self, w: &mut ChunkWriter, is_2_3_1: bool) -> Result<()> {
        w.write_f32(self.x);
        w.write_f32(self.value);
        match (is_2_3_1, self.bezier) {
            (true, Some(b)) => {
                w.write_f32(b.x0);
                w.write_f32(b.y0);
                w.write_f32(b.x1);
                w.write_f32(b.y1);
            }
            (false, None) => w.write_u32(0),
            (true, None) => {
                return Err(Error::Parse {
                    context: "ACRV",
                    message: "Bezier handles are required from 2.3.1 on".into(),
                })
            }
            (false, Some(_)) => {
                return Err(Error::Parse {
                    context: "ACRV",
                    message: "Bezier handles do not exist before 2.3.1".into(),
                })
            }
        }
        Ok(())
    }
}

fn len_u32(n: usize, what: &'static str) -> Result<u32> {
    u32::try_from(n).map_err(|_| Error::Parse {
        context: "ACRV",
        message: format!("{what} count does not fit in u32"),
    })
}

impl ChunkData for Acrv {
    const MAGIC: [u8; 4] = *b"ACRV";

    fn parse(cx: &ParseCx, chunk: ChunkSlice) -> Result<Self> {
        let is_2_3_1 = cx.version().is_at_least(2, 3, 1, 0);
        let mut c = cx.cursor_at(chunk.start);
        read_gms2_list_header(cx, &mut c, chunk, "ACRV", REQUIRE_GMS2)?;
        let pointers = pointer_table(&mut c, chunk, "ACRV")?;
        let mut curves = Vec::with_capacity(pointers.len());
        for ptr in pointers {
            let Some(p) = ptr else {
                curves.push(None);
                continue;
            };
            c.expect_object_at(p, "ACRV")?;
            let name = cx.read_opt_string(&mut c)?;
            let graph_type = c.read_u32()?;
            let channel_count = c.read_u32()? as usize;
            // A channel is at least name, curve, iterations and a point count.
            room_in_chunk(&c, chunk, channel_count, 16, Site::new("ACRV", "channels"))?;
            let mut channels = Vec::with_capacity(channel_count);
            for _ in 0..channel_count {
                let name = cx.read_opt_string(&mut c)?;
                let curve = c.read_u32()?;
                let iterations = c.read_u32()?;
                let point_count = c.read_u32()? as usize;
                room_in_chunk(
                    &c,
                    chunk,
                    point_count,
                    point_size(is_2_3_1),
                    Site::new("ACRV", "points"),
                )?;
                let mut points = Vec::with_capacity(point_count);
                for _ in 0..point_count {
                    points.push(CurvePoint::parse(&mut c, is_2_3_1)?);
                }
                channels.push(CurveChannel {
                    name,
                    curve,
                    iterations,
                    points,
                });
            }
            curves.push(Some(AnimationCurve {
                name,
                graph_type,
                channels,
            }));
        }
        expect_padding(cx, &c, chunk, "ACRV")?;
        Ok(Self { curves })
    }

    fn serialize(&self, w: &mut ChunkWriter) -> Result<()> {
        // UndertaleChunks.cs:2425-2435.
        require_gms2(w.version(), "ACRV", REQUIRE_GMS2)?;
        let is_2_3_1 = w.version().is_at_least(2, 3, 1, 0);
        w.align(4);
        w.write_u32(1);
        w.write_pointer_list(self.curves.len(), |w, i| match &self.curves[i] {
            None => Ok(false),
            Some(curve) => {
                w.write_opt_string(curve.name);
                w.write_u32(curve.graph_type);
                w.write_u32(len_u32(curve.channels.len(), "channel")?);
                for ch in &curve.channels {
                    w.write_opt_string(ch.name);
                    w.write_u32(ch.curve);
                    w.write_u32(ch.iterations);
                    w.write_u32(len_u32(ch.points.len(), "point")?);
                    for p in &ch.points {
                        p.serialize(w, is_2_3_1)?;
                    }
                }
                Ok(true)
            }
        })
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
    if !cx.version().is_at_least(2, 3, 1, 0) {
        let return_position = c.position();
        if point_count > 0 {
            c.skip(8)?;
            raise_if_bezier_present(cx, c)?;
        }
        c.seek(return_position);
    }
    let size = point_size(cx.version().is_at_least(2, 3, 1, 0));
    let bytes = point_count.checked_mul(size).ok_or_else(|| Error::Parse {
        context: "ACRV",
        message: "point data size overflows".into(),
    })?;
    c.skip(bytes)
}
