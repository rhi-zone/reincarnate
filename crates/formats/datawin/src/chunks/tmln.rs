//! TMLN chunk: timelines.
//!
//! Layout: `UndertaleChunkTMLN` (UndertaleChunks.cs:1262-1265) over
//! `UndertaleListChunk<UndertaleTimeline>`: an `UndertalePointerList`
//! (UndertaleLists.cs:422-490 write, 493-585 read) of timelines
//! (Models/UndertaleTimeline.cs:99-146). A timeline is its name, an `i32` moment
//! count, one (step `u32`, pointer `u32`) pair per moment, and then, for each
//! moment in order, an `UndertalePointerList<EventAction>` that the moment's
//! pointer points at (a `u32` count, the action pointers, the 56-byte actions).
//!
//! `UndertaleGameObject.EventAction` (Models/UndertaleGameObject.cs:595-668) is
//! also the action type of OBJT. It is declared here as [`TimelineAction`], with
//! the same fields, because this chunk's module must not depend on OBJT's.

use crate::chunk::{ChunkData, ChunkSlice};
use crate::chunks::sond::layout;
use crate::context::ParseCx;
use crate::cursor::Cursor;
use crate::error::{Error, Result};
use crate::string_table::StringRef;
use crate::writer::ChunkWriter;

/// Size of a serialized `EventAction` (`ChildObjectsSize`,
/// Models/UndertaleGameObject.cs:601).
const ACTION_SIZE: usize = 56;

/// An action of a moment (`UndertaleGameObject.EventAction`,
/// Models/UndertaleGameObject.cs:595-668). UMT documents most fields as holding a
/// constant ("always 1", ...) and notes they are not always those values (:607).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TimelineAction {
    /// `LibID` (Models/UndertaleGameObject.cs:609, :635, :654).
    pub lib_id: u32,
    /// `ID` (:610, :636, :655).
    pub id: u32,
    /// `Kind` (:611, :637, :656).
    pub kind: u32,
    /// `UseRelative`, a boolean stored as `u32` 0 or 1 (:612, :638, :657).
    pub use_relative: bool,
    /// `IsQuestion`, a boolean stored as `u32` 0 or 1 (:613, :639, :658).
    pub is_question: bool,
    /// `UseApplyTo`, a boolean stored as `u32` 0 or 1 (:614, :640, :659).
    pub use_apply_to: bool,
    /// `ExeType` (:615, :641, :660).
    pub exe_type: u32,
    /// `ActionName` (:616, :642, :661).
    pub action_name: Option<StringRef>,
    /// The id of the code entry that is executed, an index into CODE, -1 for none
    /// (`_codeId`, an `UndertaleResourceById`, :617, :643, :662).
    pub code_id: i32,
    /// `ArgumentCount` (:623, :644, :663).
    pub argument_count: u32,
    /// `Who` (:624, :645, :664).
    pub who: i32,
    /// `Relative`, a boolean stored as `u32` 0 or 1 (:625, :646, :665).
    pub relative: bool,
    /// `IsNot`, a boolean stored as `u32` 0 or 1 (:626, :647, :666).
    pub is_not: bool,
    /// `UnknownAlwaysZero` (:627, :648, :667).
    pub unknown_always_zero: u32,
}

impl TimelineAction {
    fn parse(cx: &ParseCx, c: &mut Cursor) -> Result<Self> {
        Ok(Self {
            lib_id: c.read_u32()?,
            id: c.read_u32()?,
            kind: c.read_u32()?,
            use_relative: layout::bool32(c, "TMLN action")?,
            is_question: layout::bool32(c, "TMLN action")?,
            use_apply_to: layout::bool32(c, "TMLN action")?,
            exe_type: c.read_u32()?,
            action_name: cx.opt_string(c.read_u32()?)?,
            code_id: layout::resource_id(c.read_i32()?, "TMLN action code")?,
            argument_count: c.read_u32()?,
            who: c.read_i32()?,
            relative: layout::bool32(c, "TMLN action")?,
            is_not: layout::bool32(c, "TMLN action")?,
            unknown_always_zero: c.read_u32()?,
        })
    }

    fn serialize(&self, w: &mut ChunkWriter) {
        w.write_u32(self.lib_id);
        w.write_u32(self.id);
        w.write_u32(self.kind);
        w.write_bool32(self.use_relative);
        w.write_bool32(self.is_question);
        w.write_bool32(self.use_apply_to);
        w.write_u32(self.exe_type);
        w.write_opt_string(self.action_name);
        w.write_i32(self.code_id);
        w.write_u32(self.argument_count);
        w.write_i32(self.who);
        w.write_bool32(self.relative);
        w.write_bool32(self.is_not);
        w.write_u32(self.unknown_always_zero);
    }
}

/// A moment of a timeline (`UndertaleTimeline.UndertaleTimelineMoment`,
/// Models/UndertaleTimeline.cs:16-70).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TimelineMoment {
    /// `Step` (Models/UndertaleTimeline.cs:21, :107, :132).
    pub step: u32,
    /// `Event`, the actions executed at this moment: an `UndertalePointerList`
    /// (Models/UndertaleTimeline.cs:26, :110, :116, :143). `None` is a removed slot
    /// (zero pointer, 2024.11+).
    pub actions: Vec<Option<TimelineAction>>,
}

/// A timeline (`UndertaleTimeline`, Models/UndertaleTimeline.cs).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TimelineEntry {
    /// `Name` (Models/UndertaleTimeline.cs:74, :101, :123).
    pub name: Option<StringRef>,
    /// `Moments` (Models/UndertaleTimeline.cs:79, :103-117, :125-145).
    pub moments: Vec<TimelineMoment>,
}

/// Parsed TMLN chunk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tmln {
    /// The timeline slots in pointer-list order; a timeline's id is its index.
    /// `None` is a removed slot (zero pointer, 2024.11+).
    pub timelines: Vec<Option<TimelineEntry>>,
}

impl ChunkData for Tmln {
    const MAGIC: [u8; 4] = *b"TMLN";

    fn parse(cx: &ParseCx, chunk: ChunkSlice) -> Result<Self> {
        let mut c = cx.cursor_at(chunk.start);
        let pointers = layout::pointer_table(&mut c, chunk, "TMLN")?;
        let mut timelines = Vec::with_capacity(pointers.len());
        for ptr in pointers {
            let Some(p) = ptr else {
                timelines.push(None);
                continue;
            };
            layout::at_pointer(&c, p, "TMLN")?;
            let name = cx.opt_string(c.read_u32()?)?;
            let moment_count = usize::try_from(c.read_i32()?).map_err(|_| Error::Parse {
                context: "TMLN",
                message: "negative moment count".into(),
            })?;
            layout::room(&c, chunk, moment_count, 8, "TMLN moments")?;
            let mut heads = Vec::with_capacity(moment_count);
            for _ in 0..moment_count {
                heads.push((c.read_u32()?, c.read_u32()?));
            }
            let mut moments = Vec::with_capacity(moment_count);
            for (step, list_ptr) in heads {
                if c.position() != list_ptr as usize {
                    return Err(Error::Parse {
                        context: "TMLN",
                        message: format!(
                            "Invalid action list pointer {list_ptr:#x}, the list starts at {:#x} \
                             (Models/UndertaleTimeline.cs:139-140)",
                            c.position()
                        ),
                    });
                }
                let action_ptrs = layout::pointer_table(&mut c, chunk, "TMLN")?;
                let mut actions = Vec::with_capacity(action_ptrs.len());
                for ap in action_ptrs {
                    actions.push(match ap {
                        None => None,
                        Some(ap) => {
                            layout::at_pointer(&c, ap, "TMLN")?;
                            Some(TimelineAction::parse(cx, &mut c)?)
                        }
                    });
                }
                moments.push(TimelineMoment { step, actions });
            }
            timelines.push(Some(TimelineEntry { name, moments }));
        }
        layout::finish(cx, &c, chunk, "TMLN")?;
        Ok(Self { timelines })
    }

    fn serialize(&self, w: &mut ChunkWriter) -> Result<()> {
        w.write_pointer_list(self.timelines.len(), |w, i| {
            let Some(t) = &self.timelines[i] else {
                return Ok(false);
            };
            w.write_opt_string(t.name);
            w.write_i32(i32::try_from(t.moments.len()).map_err(|_| Error::Parse {
                context: "TMLN",
                message: "moment count does not fit in i32".into(),
            })?);
            // Models/UndertaleTimeline.cs:103-117: all (step, pointer) pairs first, then
            // the action lists the pointers point at.
            let mut pointer_slots = Vec::with_capacity(t.moments.len());
            for m in &t.moments {
                w.write_u32(m.step);
                pointer_slots.push(w.pos());
                w.write_u32(0);
            }
            for (m, slot) in t.moments.iter().zip(pointer_slots) {
                let here = w.abs_pos()?;
                w.patch_u32(slot, here)?;
                // Not `write_pointer_list`: these nested objects are not slots of this chunk.
                w.write_u32(u32::try_from(m.actions.len()).map_err(|_| Error::Parse {
                    context: "TMLN",
                    message: "action count does not fit in u32".into(),
                })?);
                let slots = w.reserve_slots(m.actions.len());
                for (k, a) in m.actions.iter().enumerate() {
                    if let Some(a) = a {
                        w.patch_slot_here(slots, k)?;
                        a.serialize(w);
                    }
                }
            }
            Ok(true)
        })
    }

    /// Count pass over TMLN (`UndertaleListChunk.UnserializeObjectCount`,
    /// UndertaleChunkTypes.cs:221-255): the null-pointer scan of the timeline list
    /// and the walk of `UndertaleTimeline.UnserializeChildObjectCount`
    /// (Models/UndertaleTimeline.cs:149-163), whose nested action lists run the
    /// null-pointer scan again (UndertaleLists.cs:597-632). TMLN has no layout probe.
    ///
    /// Each action's code id is also checked against CODE the way
    /// `UndertaleResourceById.PostUnserialize` does (UndertaleIO.cs:111-139), which
    /// runs in UMT's real pass.
    fn detect_version(cx: &ParseCx, chunk: ChunkSlice) -> Result<()> {
        let mut c = cx.cursor_at(chunk.start);
        let pointers = layout::scan_null_pointers(cx, &mut c)?;
        let Some(&first) = pointers.first() else {
            return Ok(());
        };
        if (first as usize) < c.position() {
            return Err(Error::Parse {
                context: "TMLN",
                message: "First list item starts inside pointer list".into(),
            });
        }
        for p in pointers {
            c.seek(p as usize);
            c.skip(4)?; // Name
            let moment_count = usize::try_from(c.read_i32()?).map_err(|_| Error::Parse {
                context: "TMLN",
                message: "negative moment count".into(),
            })?;
            layout::room_in_file(&c, moment_count, 8, "TMLN moments")?;
            c.skip(moment_count * 8)?;
            for _ in 0..moment_count {
                let actions = layout::scan_null_pointers(cx, &mut c)?;
                let start = c.position();
                for k in 0..actions.len() {
                    c.seek(start + k * ACTION_SIZE + 32); // `_codeId`
                    let code_id = c.read_i32()?;
                    layout::check_reference_to_removed(cx, b"CODE", code_id)?;
                }
                c.seek(start);
                c.skip(actions.len() * ACTION_SIZE)?;
            }
        }
        Ok(())
    }
}
