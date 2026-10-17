//! PSYS chunk: particle systems (GameMaker 2023.2+).
//!
//! Layout: `UndertaleChunkPSYS` (UndertaleChunks.cs:2823-2867) over a pointer
//! list (`UndertalePointerList`, UndertaleLists.cs:422-490 write, :493-586 read)
//! of `UndertaleParticleSystem` (Models/UndertaleParticleSystem.cs:8-98). The
//! chunk is `align 4`, `u32 version = 1`, then the pointer list.
//!
//! The chunk has no version probe of its own. The system layout depends on
//! whether the version is at least 2023.8, which PSEM's probe establishes
//! ([`crate::chunks::psem::Psem`]).

use crate::chunk::{ChunkData, ChunkSlice};
use crate::context::ParseCx;
use crate::cursor::Cursor;
use crate::error::{Result, Site};
use crate::layout::{
    expect_version_1, expect_zero_tail, gated, open_enum, read_nullable_ptr_list, require_2023_2,
};
use crate::string_table::StringRef;
use crate::writer::ChunkWriter;

/// Where UndertaleModTool refuses PSYS before 2023.2 (`InvalidOperationException`).
const REQUIRE_2023_2: &str = "UndertaleChunks.cs:2830, :2842, :2856";

/// Parsed PSYS chunk.
#[derive(Debug, Clone, PartialEq)]
pub struct Psys {
    /// The systems by slot; `None` is a removed object (a null pointer, a
    /// 2024.11+ feature, UndertaleLists.cs:509-521).
    pub systems: Vec<Option<ParticleSystem>>,
}

open_enum! {
    /// `UndertaleParticleSystem.DrawOrderEnum` (Models/UndertaleParticleSystem.cs:10-14).
    DrawOrder(i32) {
        NEW_ON_TOP = 0,
        OLD_ON_TOP = 1,
    }
}

/// A particle system (`UndertaleParticleSystem`, Models/UndertaleParticleSystem.cs:8-98).
/// Fields are in disk order (:50-60 write, :62-72 read).
#[derive(Debug, Clone, PartialEq)]
pub struct ParticleSystem {
    /// Name (:19).
    pub name: Option<StringRef>,
    /// X origin (:24).
    pub origin_x: i32,
    /// Y origin (:29).
    pub origin_y: i32,
    /// Draw order (:34).
    pub draw_order: DrawOrder,
    /// Whether particles are in global space; present exactly from 2023.8 (:42, :56-57).
    pub global_space_particles: Option<bool>,
    /// Emitter ids, as a simple list of resource ids into PSEM
    /// (`UndertaleSimpleResourcesList`, :47, UndertaleLists.cs:691-694; -1 for none,
    /// UndertaleIO.cs:105-111).
    pub emitters: Vec<i32>,
}

impl ParticleSystem {
    fn read(cx: &ParseCx, c: &mut Cursor) -> Result<Self> {
        let name = cx.read_opt_string(c)?;
        let origin_x = c.read_i32()?;
        let origin_y = c.read_i32()?;
        let draw_order = DrawOrder(c.read_i32()?);
        let global_space_particles = if cx.version().is_at_least(2023, 8, 0, 0) {
            Some(c.read_bool32("PSYS")?)
        } else {
            None
        };
        let count = c.read_u32()?;
        let mut emitters = Vec::new();
        for _ in 0..count {
            emitters.push(c.read_resource_id("PSYS")?);
        }
        Ok(Self {
            name,
            origin_x,
            origin_y,
            draw_order,
            global_space_particles,
            emitters,
        })
    }

    fn write(&self, w: &mut ChunkWriter) -> Result<()> {
        w.write_opt_string(self.name);
        w.write_i32(self.origin_x);
        w.write_i32(self.origin_y);
        w.write_i32(self.draw_order.0);
        if let Some(g) = gated(
            &self.global_space_particles,
            w.version().is_at_least(2023, 8, 0, 0),
            Site::new("PSYS", "global space particles flag (2023.8+)"),
        )? {
            w.write_bool32(*g);
        }
        w.write_count(self.emitters.len(), "PSYS")?;
        for e in &self.emitters {
            w.write_i32(*e);
        }
        Ok(())
    }
}

impl Psys {
    fn read_header<'f>(cx: &ParseCx<'f>, chunk: ChunkSlice) -> Result<Cursor<'f>> {
        require_2023_2(cx.version(), "PSYS", REQUIRE_2023_2)?;
        let mut c = cx.cursor_at(chunk.start);
        c.skip_zero_padding(4, "PSYS")?;
        expect_version_1(&mut c, "PSYS", "UndertaleChunks.cs:2848")?;
        Ok(c)
    }
}

impl ChunkData for Psys {
    const MAGIC: [u8; 4] = *b"PSYS";

    fn parse(cx: &ParseCx, chunk: ChunkSlice) -> Result<Self> {
        let mut c = Self::read_header(cx, chunk)?;
        let systems = read_nullable_ptr_list(&mut c, Site::new("PSYS", "particle system"), |c| {
            ParticleSystem::read(cx, c)
        })?;
        expect_zero_tail(cx, &c, chunk, "PSYS")?;
        Ok(Self { systems })
    }

    fn serialize(&self, w: &mut ChunkWriter) -> Result<()> {
        // UndertaleChunkPSYS.SerializeChunk (UndertaleChunks.cs:2827-2837).
        require_2023_2(w.version(), "PSYS", REQUIRE_2023_2)?;
        w.align(4);
        w.write_u32(1);
        w.write_nullable_pointer_list(&self.systems, |w, s| s.write(w))
    }

    /// The only probe that touches PSYS is the pointer list's counting pass, which raises
    /// the version to 2024.11 on a null pointer (`UndertaleChunkPSYS.UnserializeObjectCount`,
    /// UndertaleChunks.cs:2853-2867, then UndertaleLists.cs:602-614). It runs in UndertaleModTool's
    /// counting pass. Only the pointers are read: the counting pass walks the systems too, but
    /// nothing in them probes the version.
    fn detect_version(cx: &ParseCx, chunk: ChunkSlice) -> Result<()> {
        let mut c = Self::read_header(cx, chunk)?;
        cx.scan_pointer_list(&mut c).map(|_| ())
    }
}
