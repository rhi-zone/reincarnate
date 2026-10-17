//! OBJT chunk: the game objects with their physics settings and events.
//!
//! Layout: `UndertaleChunkOBJT` (UndertaleChunks.cs:1267-1346) over
//! `UndertaleListChunk<UndertaleGameObject>` (UndertaleChunkTypes.cs:221-255), so the
//! chunk is an `UndertalePointerList<UndertaleGameObject>` (UndertaleLists.cs:398-686):
//! `u32 count`, `count x u32 pointer` (0 = removed object, 2024.11+), then the
//! objects back to back. An object (Models/UndertaleGameObject.cs:177-263) is its
//! fixed fields, its physics vertices (the count sits among the fixed fields), and
//! its events: an `UndertalePointerList` of `UndertalePointerList<Event>`, one inner
//! list per event type, each event holding an `UndertalePointerList<EventAction>`.
//! Every list is laid out inline right after its pointer array, depth first.
//!
//! UndertaleModTool citations in this crate refer to commit
//! f43e12c445c37d50dc6244caa12ccab232983f3f of UnderminersTeam/UndertaleModTool.

use crate::chunk::{ChunkData, ChunkSlice};
use crate::context::ParseCx;
use crate::cursor::Cursor;
use crate::error::{Error, Result, Site};
use crate::layout::{expect_zero_tail, gated, int_enum, read_nullable_ptr_list, read_ptr_list};
use crate::string_table::StringRef;
use crate::writer::ChunkWriter;

/// Number of event type categories GameMaker Studio 1 writes.
pub const EVENT_TYPE_COUNT: usize = 12;

/// Event type indices (`EventType`, UndertaleGameObject.cs:719-775). The number of
/// event lists an object has is whatever the file says (12 or 13 in Studio 1, 15 from
/// 2.3 on); UMT's `EventTypeCount` of 15 is only used by its probe.
pub mod event_type {
    pub const CREATE: usize = 0;
    pub const DESTROY: usize = 1;
    pub const ALARM: usize = 2;
    pub const STEP: usize = 3;
    pub const COLLISION: usize = 4;
    pub const KEYBOARD: usize = 5;
    pub const MOUSE: usize = 6;
    pub const OTHER: usize = 7;
    pub const DRAW: usize = 8;
    pub const KEY_PRESS: usize = 9;
    pub const KEY_RELEASE: usize = 10;
    /// Only used before GameMaker: Studio.
    pub const TRIGGER: usize = 11;
    pub const CLEAN_UP: usize = 12;
    pub const GESTURE: usize = 13;
    pub const PRE_CREATE: usize = 14;
}

/// The number of event lists UMT's probe expects in a 2.3+ file
/// (`UndertaleGameObject.EventTypeCount`, UndertaleGameObject.cs:40).
const PROBE_EVENT_TYPE_COUNT: u32 = 15;

/// An action (`UndertaleGameObject.EventAction`, UndertaleGameObject.cs:595-668): an
/// action of an object's event, and of a timeline's moment (TMLN). Studio 1 stored
/// drag and drop blocks here; newer versions compile them to code, so most fields
/// hold fixed values (UMT documents them as constants and notes they are not always
/// those values, :607), but UMT keeps all of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Action {
    /// `LibID` (:609, :635, :654), usually 1.
    pub lib_id: u32,
    /// `ID` (:610, :636, :655): the action id within the library.
    pub id: u32,
    /// `Kind` (:611, :637, :656), 7 = code execution.
    pub kind: u32,
    /// `UseRelative`, a boolean stored as `u32` 0 or 1 (:612, :638, :657).
    pub use_relative: bool,
    /// `IsQuestion`, a boolean stored as `u32` 0 or 1 (:613, :639, :658).
    pub is_question: bool,
    /// `UseApplyTo`, a boolean stored as `u32` 0 or 1 (:614, :640, :659).
    pub use_apply_to: bool,
    /// `ExeType` (:615, :641, :660), 2 = code.
    pub exe_type: u32,
    /// `ActionName` (:616, :642, :661), usually the empty string.
    pub action_name: Option<StringRef>,
    /// The id of the code entry that is executed, an index into CODE, -1 for none
    /// (`_codeId`, an `UndertaleResourceById`, :617, :643, :662).
    pub code_id: i32,
    /// `ArgumentCount` (:623, :644, :663).
    pub argument_count: u32,
    /// `Who` (:624, :645, :664), -1 = self.
    pub who: i32,
    /// `Relative`, a boolean stored as `u32` 0 or 1 (:625, :646, :665).
    pub relative: bool,
    /// `IsNot`, a boolean stored as `u32` 0 or 1 (:626, :647, :666).
    pub is_not: bool,
    /// `UnknownAlwaysZero` (:627, :648, :667); UMT keeps whatever is read.
    pub unknown_always_zero: u32,
}

impl Action {
    /// Read an action (`EventAction.Unserialize`, :652-668); `chunk` names the
    /// chunk the action is in, for errors.
    pub(crate) fn parse(cx: &ParseCx, c: &mut Cursor, chunk: &'static str) -> Result<Self> {
        let s = Site::new(chunk, "action");
        Ok(Self {
            lib_id: c.read_u32()?,
            id: c.read_u32()?,
            kind: c.read_u32()?,
            use_relative: c.read_bool32(s)?,
            is_question: c.read_bool32(s)?,
            use_apply_to: c.read_bool32(s)?,
            exe_type: c.read_u32()?,
            action_name: cx.read_opt_string(c)?,
            code_id: c.read_resource_id(Site::new(chunk, "action code"))?,
            argument_count: c.read_u32()?,
            who: c.read_i32()?,
            relative: c.read_bool32(s)?,
            is_not: c.read_bool32(s)?,
            unknown_always_zero: c.read_u32()?,
        })
    }

    /// Write the action (`EventAction.Serialize`, :633-649).
    pub(crate) fn write(&self, w: &mut ChunkWriter, chunk: &'static str) -> Result<()> {
        w.write_u32(self.lib_id);
        w.write_u32(self.id);
        w.write_u32(self.kind);
        w.write_bool32(self.use_relative);
        w.write_bool32(self.is_question);
        w.write_bool32(self.use_apply_to);
        w.write_u32(self.exe_type);
        w.write_opt_string(self.action_name);
        w.write_resource_id(self.code_id, Site::new(chunk, "action code"))?;
        w.write_u32(self.argument_count);
        w.write_i32(self.who);
        w.write_bool32(self.relative);
        w.write_bool32(self.is_not);
        w.write_u32(self.unknown_always_zero);
        Ok(())
    }
}

/// An event (`UndertaleGameObject.Event`, UndertaleGameObject.cs:508-590), for
/// example Create_0 or Mouse_11.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventEntry {
    /// Event subtype (`EventSubtype`).
    pub subtype: u32,
    /// Actions in this event.
    pub actions: Vec<Action>,
}

int_enum! {
    /// `CollisionShapeFlags` (UndertaleGameObject.cs:15-29). UMT casts the stored
    /// `u32` without validating it; a value outside these three is refused.
    pub enum PhysicsShape: u32 {
        Circle = 0,
        Box = 1,
        Custom = 2,
    }
}

/// Physics vertex (`UndertalePhysicsVertex`, UndertaleGameObject.cs:684-710).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PhysicsVertex {
    pub x: f32,
    pub y: f32,
}

/// An object definition in the OBJT chunk (`UndertaleGameObject`,
/// UndertaleGameObject.cs:34-263).
#[derive(Debug, Clone, PartialEq)]
pub struct ObjectEntry {
    /// The object name.
    pub name: StringRef,
    /// Id of the SPRT resource (-1 = none).
    pub sprite_index: i32,
    /// Whether the object is visible.
    pub visible: bool,
    /// The rollback `Managed` field. Present from 2022.5 until 2026.1
    /// (UndertaleGameObject.cs:57-60, 182-183, 224-225).
    pub managed: Option<bool>,
    /// Whether the object is solid.
    pub solid: bool,
    /// Depth layer.
    pub depth: i32,
    /// Whether the object persists across rooms.
    pub persistent: bool,
    /// The parent object: -100 for none, otherwise an OBJT id. UMT reads -100 as -1
    /// ("none") and accepts -1, but writes "none" as -100 (UndertaleGameObject.cs:188-195,
    /// 229-240); this field keeps the stored value. Any other negative value is refused,
    /// as UMT throws on it.
    pub parent_index: i32,
    /// Id of the SPRT resource used as the collision mask (-1 = use own sprite).
    pub mask_index: i32,
    /// Whether physics is enabled (`UsesPhysics`).
    pub physics_enabled: bool,
    /// Whether the physics body is a sensor (`IsSensor`).
    pub physics_sensor: bool,
    /// Physics collision shape (`CollisionShape`).
    pub physics_shape: PhysicsShape,
    /// Physics density.
    pub physics_density: f32,
    /// Physics restitution (bounciness).
    pub physics_restitution: f32,
    /// Physics collision group.
    pub physics_group: u32,
    /// Physics linear damping.
    pub physics_linear_damping: f32,
    /// Physics angular damping.
    pub physics_angular_damping: f32,
    /// Vertices of a custom collision shape. Their count is stored among the fixed
    /// fields (UndertaleGameObject.cs:205, 250), the vertices after them.
    pub physics_vertices: Vec<PhysicsVertex>,
    /// Physics friction.
    pub physics_friction: f32,
    /// Whether the body starts awake (`Awake`).
    pub physics_awake: bool,
    /// Whether the body is kinematic.
    pub physics_kinematic: bool,
    /// Events by event type: `events[event_type::STEP]` holds the Step events.
    pub events: Vec<Vec<EventEntry>>,
}

/// Parsed OBJT chunk.
#[derive(Debug, Clone, PartialEq)]
pub struct Objt {
    /// Object definitions; `None` is a removed object (a null pointer slot, 2024.11+).
    pub objects: Vec<Option<ObjectEntry>>,
}

fn site(what: &'static str) -> Site {
    Site::new("OBJT", what)
}

fn has_managed(v: crate::version::FormatVersion) -> bool {
    v.is_at_least(2022, 5, 0, 0) && !v.is_at_least(2026, 1, 0, 0)
}

fn parse_event(cx: &ParseCx, c: &mut Cursor) -> Result<EventEntry> {
    let subtype = c.read_u32()?;
    let actions = read_ptr_list(c, site("event actions"), |c| Action::parse(cx, c, "OBJT"))?;
    Ok(EventEntry { subtype, actions })
}

fn write_event(w: &mut ChunkWriter, e: &EventEntry) -> Result<()> {
    w.write_u32(e.subtype);
    w.write_nested_pointer_list(&e.actions, |w, a| a.write(w, "OBJT"))
}

fn parse_object(cx: &ParseCx, c: &mut Cursor) -> Result<ObjectEntry> {
    let v = cx.version();
    let s = site("object");
    let name = cx.read_string(c)?;
    let sprite_index = c.read_resource_id(s)?;
    let visible = c.read_bool32(s)?;
    let managed = if has_managed(v) {
        Some(c.read_bool32(s)?)
    } else {
        None
    };
    let solid = c.read_bool32(s)?;
    let depth = c.read_i32()?;
    let persistent = c.read_bool32(s)?;
    let parent_index = c.read_i32()?;
    if parent_index < 0 && parent_index != -1 && parent_index != -100 {
        return Err(Error::Parse {
            context: "OBJT",
            message: format!(
                "invalid parent {parent_index}: should be -100 or an object id \
                 (UndertaleGameObject.cs:237-238)"
            ),
        });
    }
    let mask_index = c.read_resource_id(s)?;
    let physics_enabled = c.read_bool32(s)?;
    let physics_sensor = c.read_bool32(s)?;
    let physics_shape = PhysicsShape::from_raw(c.read_u32()?, s)?;
    let physics_density = c.read_f32()?;
    let physics_restitution = c.read_f32()?;
    let physics_group = c.read_u32()?;
    let physics_linear_damping = c.read_f32()?;
    let physics_angular_damping = c.read_f32()?;
    let vertex_count = c.read_i32()?;
    let physics_friction = c.read_f32()?;
    let physics_awake = c.read_bool32(s)?;
    let physics_kinematic = c.read_bool32(s)?;
    let vertex_count = usize::try_from(vertex_count).map_err(|_| Error::Parse {
        context: "OBJT",
        message: format!("negative physics vertex count {vertex_count}"),
    })?;
    if vertex_count
        .checked_mul(8)
        .is_none_or(|n| n > c.remaining())
    {
        return Err(Error::Parse {
            context: "OBJT",
            message: format!("{vertex_count} physics vertices exceed the file"),
        });
    }
    let mut physics_vertices = Vec::with_capacity(vertex_count);
    for _ in 0..vertex_count {
        physics_vertices.push(PhysicsVertex {
            x: c.read_f32()?,
            y: c.read_f32()?,
        });
    }
    let events = read_ptr_list(c, site("event types"), |c| {
        read_ptr_list(c, site("events"), |c| parse_event(cx, c))
    })?;
    Ok(ObjectEntry {
        name,
        sprite_index,
        visible,
        managed,
        solid,
        depth,
        persistent,
        parent_index,
        mask_index,
        physics_enabled,
        physics_sensor,
        physics_shape,
        physics_density,
        physics_restitution,
        physics_group,
        physics_linear_damping,
        physics_angular_damping,
        physics_vertices,
        physics_friction,
        physics_awake,
        physics_kinematic,
        events,
    })
}

fn write_object(w: &mut ChunkWriter, o: &ObjectEntry) -> Result<()> {
    let v = w.version();
    let s = site("object");
    w.write_string(o.name);
    w.write_resource_id(o.sprite_index, s)?;
    w.write_bool32(o.visible);
    if let Some(m) = gated(&o.managed, has_managed(v), site("managed"))? {
        w.write_bool32(*m);
    }
    w.write_bool32(o.solid);
    w.write_i32(o.depth);
    w.write_bool32(o.persistent);
    if o.parent_index < 0 && o.parent_index != -1 && o.parent_index != -100 {
        return Err(Error::Parse {
            context: "OBJT",
            message: format!(
                "invalid parent {}: should be -100 or an object id",
                o.parent_index
            ),
        });
    }
    w.write_i32(o.parent_index);
    w.write_resource_id(o.mask_index, s)?;
    w.write_bool32(o.physics_enabled);
    w.write_bool32(o.physics_sensor);
    w.write_u32(o.physics_shape.to_raw());
    w.write_f32(o.physics_density);
    w.write_f32(o.physics_restitution);
    w.write_u32(o.physics_group);
    w.write_f32(o.physics_linear_damping);
    w.write_f32(o.physics_angular_damping);
    w.write_count_i32(
        o.physics_vertices.len(),
        Site::new("OBJT", "physics vertices"),
    )?;
    w.write_f32(o.physics_friction);
    w.write_bool32(o.physics_awake);
    w.write_bool32(o.physics_kinematic);
    for vertex in &o.physics_vertices {
        w.write_f32(vertex.x);
        w.write_f32(vertex.y);
    }
    w.write_nested_pointer_list(&o.events, |w, events| {
        w.write_nested_pointer_list(events, write_event)
    })
}

impl ChunkData for Objt {
    const MAGIC: [u8; 4] = *b"OBJT";

    fn parse(cx: &ParseCx, chunk: ChunkSlice) -> Result<Self> {
        let mut c = cx.cursor_at(chunk.start);
        let objects = read_nullable_ptr_list(&mut c, site("object list"), |c| parse_object(cx, c))?;
        expect_zero_tail(cx, &c, chunk, "OBJT")?;
        Ok(Self { objects })
    }

    fn serialize(&self, w: &mut ChunkWriter) -> Result<()> {
        w.write_pointer_list(self.objects.len(), |w, i| match &self.objects[i] {
            None => Ok(false),
            Some(o) => {
                write_object(w, o)?;
                Ok(true)
            }
        })
    }

    /// The probes of `UndertaleChunkOBJT` (UndertaleChunks.cs:1267-1346) and the
    /// version effects of reading its pointer lists.
    ///
    /// Both run in UMT's object-counting pass (`UnserializeObjectCount`,
    /// UndertaleChunks.cs:1338-1345): first `CheckForManagedField` (:1274-1323), then
    /// the walk over every object's child lists
    /// (`UndertaleGameObject.UnserializeChildObjectCount`, UndertaleGameObject.cs:288-303),
    /// in which a null pointer-list slot of a GMS2 file means 2024.11
    /// (UndertaleLists.cs:606-612). The real pass (`UnserializeChunk`, :1330-1336)
    /// skips the managed-field check (its flag was set by the counting pass) and
    /// repeats the pointer-list rule while reading (UndertaleLists.cs:513-519), so the
    /// walk is performed a second time.
    ///
    /// UMT runs the real pass of every chunk after the counting pass of all chunks,
    /// so another chunk's counting-pass probe could raise the version before this
    /// chunk's real-pass rule runs; that interleaving needs a second detection phase
    /// in [`crate::detect`] and is not reproduced.
    fn detect_version(cx: &ParseCx, chunk: ChunkSlice) -> Result<()> {
        check_for_managed_field(cx, chunk)?;
        walk_objects(cx, chunk)?;
        walk_objects(cx, chunk)
    }
}

/// `CheckForManagedField` (UndertaleChunks.cs:1274-1323): a simple parse of the first
/// object to see whether the `Managed` field is present; assumed absent until shown
/// otherwise.
fn check_for_managed_field(cx: &ParseCx, chunk: ChunkSlice) -> Result<()> {
    let v = cx.version();
    if !v.is_at_least(2, 3, 0, 0)
        || (v.is_at_least(2022, 5, 0, 0) && !v.is_at_least(2024, 13, 0, 0))
    {
        return Ok(());
    }
    let mut c = cx.cursor_at(chunk.start);
    let mut managed_field_present = false;
    if c.read_u32()? > 0 {
        let first_object_pointer = c.read_u32()?;
        let mut c = cx.cursor_at(first_object_pointer as usize + 64);
        let vertex_count = c.read_u32()?;
        // If any of these checks fail, the managed field is probably present.
        managed_field_present = true;
        // Bounds check on vertex data. `vertexCount * 8` is a wrapping `uint` product.
        let vertex_bytes = u64::from(vertex_count.wrapping_mul(8));
        if c.position() as u64 + 12 + vertex_bytes < chunk.end as u64 {
            c.skip(12 + vertex_bytes as usize)?;
            // A pointer list of events.
            if c.read_u32()? == PROBE_EVENT_TYPE_COUNT {
                let sub_event_pointer = c.read_u32()?;
                // Should start right after the list.
                if c.position() as u64 + 56 == u64::from(sub_event_pointer) {
                    managed_field_present = false;
                }
            }
        }
    }
    if managed_field_present {
        if !v.is_at_least(2022, 5, 0, 0) {
            cx.set_gms2_version(2022, 5, 0, 0)?;
        }
    } else if v.is_at_least(2024, 13, 0, 0) {
        cx.set_gms2_version(2026, 1, 0, 0)?;
    }
    Ok(())
}

/// The counting pass over every object (UndertaleGameObject.cs:288-303): fixed fields,
/// vertices, then the event lists.
fn walk_objects(cx: &ParseCx, chunk: ChunkSlice) -> Result<()> {
    let mut c = cx.cursor_at(chunk.start);
    for object_ptr in cx.scan_pointer_list(&mut c)? {
        let mut c = cx.cursor_at(object_ptr as usize);
        c.skip(if has_managed(cx.version()) {
            64 + 4
        } else {
            64
        })?;
        let vertex_count = c.read_i32()?;
        c.skip(12 + (vertex_count as u32).wrapping_mul(8) as usize)?;
        for type_ptr in cx.scan_pointer_list(&mut c)? {
            let mut c = cx.cursor_at(type_ptr as usize);
            for event_ptr in cx.scan_pointer_list(&mut c)? {
                let mut c = cx.cursor_at(event_ptr as usize);
                c.skip(4)?;
                cx.scan_pointer_list(&mut c)?;
            }
        }
    }
    Ok(())
}
