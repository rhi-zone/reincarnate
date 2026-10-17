//! PATH chunk: paths.
//!
//! Layout: `UndertaleChunkPATH` (UndertaleChunks.cs:868-871) over
//! `UndertaleListChunk<UndertalePath>`: an `UndertalePointerList`
//! (UndertaleLists.cs:422-490 write, 493-585 read). `UndertalePath`
//! (Models/UndertalePath.cs:93-110) is a name, two booleans, a precision and a
//! `UndertaleSimpleList<PathPoint>` (a `u32` count and the 12-byte points inline,
//! Models/UndertalePath.cs:76-90; UndertaleLists.cs:105-146).

use crate::chunk::{ChunkData, ChunkSlice};
use crate::context::ParseCx;
use crate::error::{Result, Site};
use crate::layout::{expect_padding, pointer_table, room_in_chunk};
use crate::string_table::StringRef;
use crate::writer::ChunkWriter;

/// A point of a path (`UndertalePath.PathPoint`, Models/UndertalePath.cs:50-90).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PathPoint {
    /// `X` (Models/UndertalePath.cs:58, :78, :86).
    pub x: f32,
    /// `Y` (Models/UndertalePath.cs:63, :79, :87).
    pub y: f32,
    /// `Speed` (Models/UndertalePath.cs:68, :80, :88).
    pub speed: f32,
}

/// A path (`UndertalePath`, Models/UndertalePath.cs).
#[derive(Debug, Clone, PartialEq)]
pub struct PathEntry {
    /// `Name` (Models/UndertalePath.cs:17, :95, :105).
    pub name: Option<StringRef>,
    /// `IsSmooth`, a boolean stored as `u32` 0 or 1 (Models/UndertalePath.cs:22, :96, :106).
    pub is_smooth: bool,
    /// `IsClosed`, a boolean stored as `u32` 0 or 1 (Models/UndertalePath.cs:27, :97, :107).
    pub is_closed: bool,
    /// `Precision` (Models/UndertalePath.cs:34, :98, :108).
    pub precision: u32,
    /// `Points` (Models/UndertalePath.cs:39, :99, :109).
    pub points: Vec<PathPoint>,
}

/// Parsed PATH chunk.
#[derive(Debug, Clone, PartialEq)]
pub struct Path {
    /// The path slots in pointer-list order; a path's id is its index. `None` is
    /// a removed slot (zero pointer, 2024.11+).
    pub paths: Vec<Option<PathEntry>>,
}

impl ChunkData for Path {
    const MAGIC: [u8; 4] = *b"PATH";

    fn parse(cx: &ParseCx, chunk: ChunkSlice) -> Result<Self> {
        let mut c = cx.cursor_at(chunk.start);
        let pointers = pointer_table(&mut c, chunk, "PATH")?;
        let mut paths = Vec::with_capacity(pointers.len());
        for ptr in pointers {
            let Some(p) = ptr else {
                paths.push(None);
                continue;
            };
            c.expect_object_at(p, "PATH")?;
            let name = cx.read_opt_string(&mut c)?;
            let is_smooth = c.read_bool32(Site::new("PATH", "smooth"))?;
            let is_closed = c.read_bool32(Site::new("PATH", "closed"))?;
            let precision = c.read_u32()?;
            let count = c.read_u32()? as usize;
            room_in_chunk(&c, chunk, count, 12, Site::new("PATH", "points"))?;
            let mut points = Vec::with_capacity(count);
            for _ in 0..count {
                points.push(PathPoint {
                    x: c.read_f32()?,
                    y: c.read_f32()?,
                    speed: c.read_f32()?,
                });
            }
            paths.push(Some(PathEntry {
                name,
                is_smooth,
                is_closed,
                precision,
                points,
            }));
        }
        expect_padding(cx, &c, chunk, "PATH")?;
        Ok(Self { paths })
    }

    fn serialize(&self, w: &mut ChunkWriter) -> Result<()> {
        w.write_pointer_list(self.paths.len(), |w, i| match &self.paths[i] {
            None => Ok(false),
            Some(p) => {
                w.write_opt_string(p.name);
                w.write_bool32(p.is_smooth);
                w.write_bool32(p.is_closed);
                w.write_u32(p.precision);
                w.write_count(p.points.len(), Site::new("PATH", "points"))?;
                for pt in &p.points {
                    w.write_f32(pt.x);
                    w.write_f32(pt.y);
                    w.write_f32(pt.speed);
                }
                Ok(true)
            }
        })
    }

    /// The null-pointer scan of `UndertalePointerList.UnserializeChildObjectCount`
    /// (UndertaleLists.cs:597-632), reached through `UndertaleListChunk`'s
    /// `UnserializeObjectCount` (UndertaleChunkTypes.cs:221-255). `UndertalePath`
    /// itself has no probes (Models/UndertalePath.cs:113-118).
    fn detect_version(cx: &ParseCx, chunk: ChunkSlice) -> Result<()> {
        cx.scan_pointer_list(&mut cx.cursor_at(chunk.start))?;
        Ok(())
    }
}
