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
//! The actions are `UndertaleGameObject.EventAction`
//! (Models/UndertaleGameObject.cs:595-668), the same type as OBJT's
//! [`Action`](crate::chunks::objt::Action).

use crate::chunk::{ChunkData, ChunkSlice};
use crate::chunks::objt::Action;
use crate::context::ParseCx;
use crate::error::{Error, Result, Site};
use crate::layout::{expect_padding, pointer_table, read_objects, room_in_chunk};
use crate::string_table::StringRef;
use crate::writer::ChunkWriter;

/// Size of a serialized `EventAction` (`ChildObjectsSize`,
/// Models/UndertaleGameObject.cs:601).
const ACTION_SIZE: usize = 56;

/// A moment of a timeline (`UndertaleTimeline.UndertaleTimelineMoment`,
/// Models/UndertaleTimeline.cs:16-70).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TimelineMoment {
    /// `Step` (Models/UndertaleTimeline.cs:21, :107, :132).
    pub step: u32,
    /// `Event`, the actions executed at this moment: an `UndertalePointerList`
    /// (Models/UndertaleTimeline.cs:26, :110, :116, :143). `None` is a removed slot
    /// (zero pointer, 2024.11+).
    pub actions: Vec<Option<Action>>,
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
        let pointers = pointer_table(&mut c, chunk, "TMLN")?;
        let mut timelines = Vec::with_capacity(pointers.len());
        for ptr in pointers {
            let Some(p) = ptr else {
                timelines.push(None);
                continue;
            };
            c.expect_object_at(p, "TMLN")?;
            let name = cx.read_opt_string(&mut c)?;
            let moment_count = usize::try_from(c.read_i32()?).map_err(|_| Error::Parse {
                context: "TMLN",
                message: "negative moment count".into(),
            })?;
            room_in_chunk(&c, chunk, moment_count, 8, Site::new("TMLN", "moments"))?;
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
                let action_ptrs = pointer_table(&mut c, chunk, "TMLN")?;
                let actions =
                    read_objects(&mut c, &action_ptrs, Site::new("TMLN", "action"), |c| {
                        Action::parse(cx, c, "TMLN")
                    })?;
                moments.push(TimelineMoment { step, actions });
            }
            timelines.push(Some(TimelineEntry { name, moments }));
        }
        expect_padding(cx, &c, chunk, "TMLN")?;
        Ok(Self { timelines })
    }

    fn serialize(&self, w: &mut ChunkWriter) -> Result<()> {
        w.write_pointer_list(self.timelines.len(), |w, i| {
            let Some(t) = &self.timelines[i] else {
                return Ok(false);
            };
            w.write_opt_string(t.name);
            w.write_count_i32(t.moments.len(), Site::new("TMLN", "moments"))?;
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
                w.write_nested_nullable_pointer_list(&m.actions, |w, a| a.write(w, "TMLN"))?;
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
        let pointers = cx.scan_pointer_list(&mut c)?;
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
            c.check_room(moment_count, 8, Site::new("TMLN", "moments"))?;
            c.skip(moment_count * 8)?;
            for _ in 0..moment_count {
                let actions = cx.scan_pointer_list(&mut c)?;
                let start = c.position();
                for k in 0..actions.len() {
                    c.seek(start + k * ACTION_SIZE + 32); // `_codeId`
                    let code_id = c.read_i32()?;
                    cx.check_reference_to_removed(b"CODE", code_id)?;
                }
                c.seek(start);
                c.skip(actions.len() * ACTION_SIZE)?;
            }
        }
        Ok(())
    }
}
