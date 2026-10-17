//! Corpus tests for the OBJT, ROOM and UILR chunks.
//!
//! Round trips use `roundtrip::assert_chunk_roundtrip`. The bytecode 17 corpora need the
//! version probes of every chunk to be detected correctly; a parse failure of one of
//! these chunks on a bytecode 17 corpus can therefore also come from a probe that
//! belongs to another chunk and has not raised the version (the failure message of
//! `world_probes_find_the_versions_the_data_shows` prints the detected version).

mod common;
#[path = "common/roundtrip.rs"]
mod roundtrip;

use datawin::chunks::objt::Objt;
use datawin::chunks::room::{LayerData, Room};
use datawin::chunks::uilr::Uilr;
use datawin::version::RuntimeVersion;

#[test]
#[ignore = "requires local game files; run with --include-ignored"]
fn objt_round_trip_on_corpora() {
    roundtrip::assert_chunk_roundtrip::<Objt>();
}

#[test]
#[ignore = "requires local game files; run with --include-ignored"]
fn room_round_trip_on_corpora() {
    roundtrip::assert_chunk_roundtrip::<Room>();
}

#[test]
#[ignore = "requires local game files; run with --include-ignored"]
fn uilr_round_trip_on_corpora() {
    roundtrip::assert_chunk_roundtrip::<Uilr>();
}

/// The versions our own probes must reach on these files, whatever other chunks
/// add. `corpus -> (major, minor)`, found by this crate's OBJT and ROOM probes:
/// UILR makes it 2024.13 (`detect::initial_version`), and the assets layers of
/// deadestate and mindwave carry the text item pointer (UndertaleRoom.cs:2199-2200).
const MIN_VERSIONS: [(&str, u32, u32); 4] = [
    ("deadestate", 2024, 6),
    ("mindwave", 2024, 6),
    ("maxmanos2", 2024, 13),
    ("nubbys", 2024, 13),
];

#[test]
#[ignore = "requires local game files; run with --include-ignored"]
fn world_probes_find_the_versions_the_data_shows() {
    common::each_corpus("world versions", |c, dw| {
        let v = dw.version().map_err(|e| e.to_string())?;
        let shown = format!(
            "{}.{}.{}.{} {:?} bytecode {}",
            v.runtime.major,
            v.runtime.minor,
            v.runtime.release,
            v.runtime.build,
            v.branch,
            v.bytecode
        );
        if let Some((_, major, minor)) = MIN_VERSIONS.iter().find(|(n, _, _)| *n == c.name) {
            if v.runtime < RuntimeVersion::new(*major, *minor, 0, 0) {
                return Err(format!(
                    "detected {shown}, expected at least {major}.{minor}"
                ));
            }
        }
        Ok(shown)
    });
}

fn name_of(dw: &datawin::DataWin, r: datawin::StringRef) -> String {
    dw.string(r).unwrap().to_owned()
}

#[test]
#[ignore = "requires local game files; run with --include-ignored"]
fn objt_values_on_corpora() {
    common::each_corpus("objt values", |c, dw| {
        let objt = dw.require::<Objt>().map_err(|e| e.to_string())?;
        let present: Vec<_> = objt.objects.iter().flatten().collect();
        let expected = match c.name.as_str() {
            "bounty" => Some(86),
            "undertale" => Some(1709),
            _ => None,
        };
        if let Some(n) = expected {
            if objt.objects.len() != n {
                return Err(format!("{} objects, expected {n}", objt.objects.len()));
            }
        }
        // No removed objects in any corpus file; every object has the event lists of
        // its format: 12 in Studio 1, 13 for Undertale (bytecode 16), 15 in Studio 2.
        if present.len() != objt.objects.len() {
            return Err("null object slot in a corpus file".into());
        }
        let bytecode = dw.version().map_err(|e| e.to_string())?.bytecode.0;
        let want = match bytecode {
            15 => 12,
            16 => 13,
            _ => 15,
        };
        for (i, o) in present.iter().enumerate() {
            if o.events.len() != want {
                return Err(format!(
                    "object {i} ({}) has {} event lists, expected {want}",
                    name_of(dw, o.name),
                    o.events.len()
                ));
            }
        }
        if c.name == "bounty" {
            let o = present[0];
            assert_eq!(name_of(dw, o.name), "obj_button_base");
            assert_eq!(o.sprite_index, 0);
            assert!(o.visible);
            assert!(!o.solid);
            assert_eq!(o.depth, 0);
            assert!(!o.persistent);
            assert_eq!(o.parent_index, -100);
            assert_eq!(o.mask_index, -1);
            // Default physics values.
            assert!(!o.physics_enabled);
            assert!((o.physics_density - 0.5).abs() < f32::EPSILON);
            assert!((o.physics_restitution - 0.1).abs() < f32::EPSILON);
            assert!((o.physics_friction - 0.2).abs() < f32::EPSILON);
            assert!(o.physics_awake);
            assert!(!o.physics_kinematic);
            assert!(o.physics_vertices.is_empty());
            // Create event (type 0): one event with subtype 0 and one action.
            assert_eq!(o.events[0].len(), 1);
            assert_eq!(o.events[0][0].subtype, 0);
            assert_eq!(o.events[0][0].actions.len(), 1);
            // Mouse event (type 6): mouse enter (11) and mouse leave (10).
            assert_eq!(o.events[6].len(), 2);
            assert_eq!(o.events[6][0].subtype, 11);
            assert_eq!(o.events[6][1].subtype, 10);
            // Every action runs code (-1 would be "no code").
            for list in &o.events {
                for e in list {
                    for a in &e.actions {
                        assert!(a.code_id >= 0, "action without a CODE entry");
                        assert!(a.use_apply_to);
                    }
                }
            }
            // Studio 1 has no managed field.
            assert!(o.managed.is_none());
        }
        if bytecode == 17 {
            // Studio 2 from 2022.5 writes the managed field (these corpora are all
            // 2023.2 or later and below 2026.1).
            for o in &present {
                if o.managed.is_none() {
                    return Err(format!(
                        "object {} lacks the managed field",
                        name_of(dw, o.name)
                    ));
                }
            }
        }
        Ok(format!("{} objects", objt.objects.len()))
    });
}

#[test]
#[ignore = "requires local game files; run with --include-ignored"]
fn room_values_on_corpora() {
    common::each_corpus("room values", |c, dw| {
        let room = dw.require::<Room>().map_err(|e| e.to_string())?;
        let expected = match c.name.as_str() {
            "bounty" => Some((30, 640, 480, 60)),
            "undertale" => Some((336, 640, 480, 30)),
            _ => None,
        };
        if let Some((n, w, h, speed)) = expected {
            if room.rooms.len() != n {
                return Err(format!("{} rooms, expected {n}", room.rooms.len()));
            }
            let r0 = room.rooms[0].as_ref().ok_or("room 0 is removed")?;
            assert_eq!((r0.width, r0.height, r0.speed), (w, h, speed));
        }
        let v = dw.version().map_err(|e| e.to_string())?;
        for (i, r) in room.rooms.iter().enumerate() {
            let r = r.as_ref().ok_or_else(|| format!("room {i} is removed"))?;
            // Studio 1 rooms have a caption and no layers; Studio 2 rooms have layers
            // and no caption.
            if v.is_gms2() != r.layers.is_some() {
                return Err(format!("room {i}: layers do not match the version"));
            }
            if v.is_gms2() == r.caption.is_some() {
                return Err(format!("room {i}: caption does not match the version"));
            }
            // The stored background colour has no alpha in any corpus file.
            assert_eq!(r.background_color >> 24, 0, "room {i}");
        }
        if c.name == "maxmanos2" {
            // Its one tile layer is stored run length encoded (2024.2+): the decoded
            // data fills the layer exactly.
            let tiles: Vec<_> = room
                .rooms
                .iter()
                .flatten()
                .flat_map(|r| r.layers.iter().flatten())
                .filter_map(|l| match &l.data {
                    LayerData::Tiles(t) => Some(t),
                    _ => None,
                })
                .collect();
            assert_eq!(tiles.len(), 1);
            assert_eq!(
                tiles[0].tile_data.len() as u64,
                u64::from(tiles[0].tiles_x) * u64::from(tiles[0].tiles_y)
            );
        }
        if c.name == "nubbys" {
            let effects = room
                .rooms
                .iter()
                .flatten()
                .flat_map(|r| r.layers.iter().flatten())
                .filter(|l| matches!(l.data, LayerData::Effect(None)))
                .count();
            assert_eq!(effects, 2);
        }
        Ok(format!("{} rooms", room.rooms.len()))
    });
}

#[test]
#[ignore = "requires local game files; run with --include-ignored"]
fn uilr_values_on_corpora() {
    // The two corpora with a UILR chunk (maxmanos2, nubbys) have no UI layers: the
    // chunk is just the count 0 and padding, so the nodes are covered by fixtures only.
    common::each_corpus("uilr values", |c, dw| {
        if !dw.has_chunk(b"UILR") {
            return Ok("no UILR chunk".into());
        }
        let uilr = dw.require::<Uilr>().map_err(|e| e.to_string())?;
        if !uilr.roots.is_empty() {
            return Err(format!(
                "{} roots; the corpus was expected to hold none",
                uilr.roots.len()
            ));
        }
        assert!(
            matches!(c.name.as_str(), "maxmanos2" | "nubbys"),
            "unexpected UILR in {}",
            c.name
        );
        Ok("empty UILR".into())
    });
}
