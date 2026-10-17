//! Corpus tests for the links between chunks: the code ids that objects, scripts and
//! global scripts hold must name CODE entries, and what Bounty's objects run is named
//! after them.
//!
//! The per-chunk values are in `tests/{meta,gfx,audio,code,world,seq}_corpus.rs`.

mod common;

use datawin::bytecode::decode;
use datawin::chunks::objt::Objt;

fn str_err(e: impl ToString) -> String {
    e.to_string()
}

/// The names GameMaker gives the code of an object's event types in a Studio 1 file, by
/// index into `ObjectEntry::events`.
const EVENT_TYPE_NAMES: [&str; 12] = [
    "Create",
    "Destroy",
    "Alarm",
    "Step",
    "Collision",
    "Keyboard",
    "Mouse",
    "Other",
    "Draw",
    "KeyPress",
    "KeyRelease",
    "Trigger",
];

/// Every code id that an object action, a script or a global script holds is -1 (none) or
/// the index of a CODE entry. A YYC game has no CODE entries, so its ids have nothing to
/// name and are not checked.
#[test]
#[ignore = "requires local game files; run with --include-ignored"]
fn code_ids_name_code_entries_on_corpora() {
    common::each_corpus("code ids", |_, dw| {
        let code = dw.code().map_err(str_err)?;
        if code.is_yyc() {
            return Ok("YYC: no code entries".into());
        }
        let count = code.entries().len() as i64;
        let check = |what: &str, id: i32| {
            if i64::from(id) < count && id >= -1 {
                Ok(())
            } else {
                Err(format!("{what}: code id {id} with {count} code entries"))
            }
        };
        let mut checked = 0;
        for (i, o) in dw
            .objt()
            .map_err(str_err)?
            .objects
            .iter()
            .flatten()
            .enumerate()
        {
            for event in o.events.iter().flatten() {
                for action in &event.actions {
                    check(&format!("object {i} action"), action.code_id)?;
                    checked += 1;
                }
            }
        }
        for (i, s) in dw
            .scpt()
            .map_err(str_err)?
            .scripts
            .iter()
            .flatten()
            .enumerate()
        {
            check(&format!("script {i}"), s.code_id)?;
            checked += 1;
        }
        if let Some(glob) = dw.glob().map_err(str_err)? {
            for (i, init) in glob.inits.iter().enumerate() {
                check(&format!("global init {i}"), init.code_id)?;
                checked += 1;
            }
        }
        Ok(format!("{checked} code ids, {count} code entries"))
    });
}

/// Bounty's first object: every code entry its events run is named after the object, the
/// event type and the event subtype (`gml_Object_<object>_<event type>_<subtype>`).
#[test]
#[ignore = "requires local game files; run with --include-ignored"]
fn bounty_objt_code_linkage() {
    common::each_corpus("object code linkage", |c, dw| {
        if c.name != "bounty" {
            return Ok("not this test's corpus".into());
        }
        let objt = dw.require::<Objt>().map_err(str_err)?;
        let code = dw.code().map_err(str_err)?;
        let obj0 = objt.objects[0]
            .as_ref()
            .ok_or("object 0 is a removed slot")?;
        let obj_name = dw.string(obj0.name).map_err(str_err)?;
        let mut checked = 0;
        for (type_idx, event_list) in obj0.events.iter().enumerate() {
            for event in event_list {
                for action in &event.actions {
                    let entry = usize::try_from(action.code_id)
                        .ok()
                        .and_then(|i| code.entries().get(i))
                        .ok_or_else(|| {
                            format!(
                                "code id {} out of range (max {})",
                                action.code_id,
                                code.entries().len()
                            )
                        })?;
                    let code_name = dw.string(entry.name).map_err(str_err)?;
                    let expected = format!(
                        "gml_Object_{}_{}_{}",
                        obj_name, EVENT_TYPE_NAMES[type_idx], event.subtype
                    );
                    if code_name != expected {
                        return Err(format!(
                            "code entry {code_name:?} for {obj_name}.{}.{}, expected {expected:?}",
                            EVENT_TYPE_NAMES[type_idx], event.subtype
                        ));
                    }
                    checked += 1;
                }
            }
        }
        if checked == 0 {
            return Err("object 0 has no actions".into());
        }
        Ok(format!("{checked} actions of {obj_name}"))
    });
}

/// Every instruction of Bounty's code decodes; the game has more than a thousand.
#[test]
#[ignore = "requires local game files; run with --include-ignored"]
fn bounty_decodes_every_code_entry() {
    common::each_corpus("decode all bytecode", |c, dw| {
        if c.name != "bounty" {
            return Ok("not this test's corpus".into());
        }
        let code = dw.code().map_err(str_err)?;
        let mut total = 0;
        for i in 0..code.entries().len() {
            let bytes = code
                .entry_bytecode(i)
                .ok_or_else(|| format!("no bytecode for entry {i}"))?;
            let name = dw.string(code.entries()[i].name).map_err(str_err)?;
            total += decode::decode(bytes)
                .map_err(|e| format!("decode entry {i} ({name}): {e}"))?
                .len();
        }
        if total <= 1000 {
            return Err(format!("expected >1000 instructions total, got {total}"));
        }
        Ok(format!(
            "{} entries, {total} instructions",
            code.entries().len()
        ))
    });
}
