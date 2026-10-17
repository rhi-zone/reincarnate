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
use crate::chunks::room::{
    finish_chunk, gated, int_enum, probe_pointers, read_bool, read_id, read_nullable_ptr_list,
    read_ptr_list, set_gms2_version, write_id, write_ptr_list, Site,
};
use crate::context::ParseCx;
use crate::cursor::Cursor;
use crate::error::{Error, Result};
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

/// An action within an event (`EventAction`, UndertaleGameObject.cs:595-678). Studio 1
/// stored drag and drop blocks here; newer versions compile them to code, so most
/// fields hold fixed values, but UMT keeps all of them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Action {
    /// Library id (`LibID`, usually 1).
    pub lib_id: u32,
    /// Action id within the library (`ID`).
    pub action_id: u32,
    /// Action kind (`Kind`, 7 = code execution).
    pub action_kind: u32,
    /// Whether the action uses relative values (`UseRelative`).
    pub has_relative: bool,
    /// Whether this action is a question (`IsQuestion`).
    pub is_question: bool,
    /// Whether the action uses "applies to" (`UseApplyTo`). UMT reads it as a
    /// boolean, so a value other than 0 or 1 is refused.
    pub applies_to: bool,
    /// Execution type (`ExeType`, 2 = code).
    pub exec_type: u32,
    /// The function name (`ActionName`, usually the empty string).
    pub func_name: Option<StringRef>,
    /// Id of the CODE entry (`CodeId`), -1 for none.
    pub code_id: i32,
    /// Number of arguments (`ArgumentCount`).
    pub arg_count: u32,
    /// Who the action applies to (`Who`, -1 = self).
    pub who: i32,
    /// Whether values are relative (`Relative`).
    pub relative: bool,
    /// Whether the condition is negated (`IsNot`).
    pub is_not: bool,
    /// `UnknownAlwaysZero` (UndertaleGameObject.cs:627); UMT keeps whatever is read.
    pub unknown_always_zero: u32,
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
    Site {
        chunk: "OBJT",
        what,
    }
}

fn has_managed(v: crate::version::FormatVersion) -> bool {
    v.is_at_least(2022, 5, 0, 0) && !v.is_at_least(2026, 1, 0, 0)
}

fn parse_action(cx: &ParseCx, c: &mut Cursor) -> Result<Action> {
    let s = site("action");
    Ok(Action {
        lib_id: c.read_u32()?,
        action_id: c.read_u32()?,
        action_kind: c.read_u32()?,
        has_relative: read_bool(c, s)?,
        is_question: read_bool(c, s)?,
        applies_to: read_bool(c, s)?,
        exec_type: c.read_u32()?,
        func_name: cx.opt_string(c.read_u32()?)?,
        code_id: read_id(c, s)?,
        arg_count: c.read_u32()?,
        who: c.read_i32()?,
        relative: read_bool(c, s)?,
        is_not: read_bool(c, s)?,
        unknown_always_zero: c.read_u32()?,
    })
}

fn write_action(w: &mut ChunkWriter, a: &Action) -> Result<()> {
    w.write_u32(a.lib_id);
    w.write_u32(a.action_id);
    w.write_u32(a.action_kind);
    w.write_bool32(a.has_relative);
    w.write_bool32(a.is_question);
    w.write_bool32(a.applies_to);
    w.write_u32(a.exec_type);
    w.write_opt_string(a.func_name);
    write_id(w, a.code_id, site("action"))?;
    w.write_u32(a.arg_count);
    w.write_i32(a.who);
    w.write_bool32(a.relative);
    w.write_bool32(a.is_not);
    w.write_u32(a.unknown_always_zero);
    Ok(())
}

fn parse_event(cx: &ParseCx, c: &mut Cursor) -> Result<EventEntry> {
    let subtype = c.read_u32()?;
    let actions = read_ptr_list(c, site("event actions"), |c| parse_action(cx, c))?;
    Ok(EventEntry { subtype, actions })
}

fn write_event(w: &mut ChunkWriter, e: &EventEntry) -> Result<()> {
    w.write_u32(e.subtype);
    write_ptr_list(w, &e.actions, write_action)
}

fn parse_object(cx: &ParseCx, c: &mut Cursor) -> Result<ObjectEntry> {
    let v = cx.version();
    let s = site("object");
    let name = cx.string(c.read_u32()?)?;
    let sprite_index = read_id(c, s)?;
    let visible = read_bool(c, s)?;
    let managed = if has_managed(v) {
        Some(read_bool(c, s)?)
    } else {
        None
    };
    let solid = read_bool(c, s)?;
    let depth = c.read_i32()?;
    let persistent = read_bool(c, s)?;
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
    let mask_index = read_id(c, s)?;
    let physics_enabled = read_bool(c, s)?;
    let physics_sensor = read_bool(c, s)?;
    let physics_shape = PhysicsShape::from_raw(c.read_u32()?, s)?;
    let physics_density = c.read_f32()?;
    let physics_restitution = c.read_f32()?;
    let physics_group = c.read_u32()?;
    let physics_linear_damping = c.read_f32()?;
    let physics_angular_damping = c.read_f32()?;
    let vertex_count = c.read_i32()?;
    let physics_friction = c.read_f32()?;
    let physics_awake = read_bool(c, s)?;
    let physics_kinematic = read_bool(c, s)?;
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
    write_id(w, o.sprite_index, s)?;
    w.write_bool32(o.visible);
    if let Some(m) = gated(&o.managed, has_managed(v), site("managed"), v)? {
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
    write_id(w, o.mask_index, s)?;
    w.write_bool32(o.physics_enabled);
    w.write_bool32(o.physics_sensor);
    w.write_u32(o.physics_shape.to_raw());
    w.write_f32(o.physics_density);
    w.write_f32(o.physics_restitution);
    w.write_u32(o.physics_group);
    w.write_f32(o.physics_linear_damping);
    w.write_f32(o.physics_angular_damping);
    let count = i32::try_from(o.physics_vertices.len()).map_err(|_| Error::Parse {
        context: "OBJT",
        message: "physics vertex count does not fit in i32".into(),
    })?;
    w.write_i32(count);
    w.write_f32(o.physics_friction);
    w.write_bool32(o.physics_awake);
    w.write_bool32(o.physics_kinematic);
    for vertex in &o.physics_vertices {
        w.write_f32(vertex.x);
        w.write_f32(vertex.y);
    }
    write_ptr_list(w, &o.events, |w, events| {
        write_ptr_list(w, events, write_event)
    })
}

impl ChunkData for Objt {
    const MAGIC: [u8; 4] = *b"OBJT";

    fn parse(cx: &ParseCx, chunk: ChunkSlice) -> Result<Self> {
        let mut c = cx.cursor_at(chunk.start);
        let objects = read_nullable_ptr_list(&mut c, site("object list"), |c| parse_object(cx, c))?;
        finish_chunk(cx, &c, chunk, "OBJT")?;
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
            set_gms2_version(cx, 2022, 5, 0, 0);
        }
    } else if v.is_at_least(2024, 13, 0, 0) {
        set_gms2_version(cx, 2026, 1, 0, 0);
    }
    Ok(())
}

/// The counting pass over every object (UndertaleGameObject.cs:288-303): fixed fields,
/// vertices, then the event lists.
fn walk_objects(cx: &ParseCx, chunk: ChunkSlice) -> Result<()> {
    let mut c = cx.cursor_at(chunk.start);
    for object_ptr in probe_pointers(cx, &mut c)? {
        let mut c = cx.cursor_at(object_ptr as usize);
        c.skip(if has_managed(cx.version()) {
            64 + 4
        } else {
            64
        })?;
        let vertex_count = c.read_i32()?;
        c.skip(12 + (vertex_count as u32).wrapping_mul(8) as usize)?;
        for type_ptr in probe_pointers(cx, &mut c)? {
            let mut c = cx.cursor_at(type_ptr as usize);
            for event_ptr in probe_pointers(cx, &mut c)? {
                let mut c = cx.cursor_at(event_ptr as usize);
                c.skip(4)?;
                probe_pointers(cx, &mut c)?;
            }
        }
    }
    Ok(())
}
