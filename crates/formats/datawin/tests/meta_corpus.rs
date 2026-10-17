//! Corpus round trips and value assertions for the "meta" chunk group: GEN8,
//! OPTN, LANG, GLOB, GMEN, AGRP, DAFL, TAGS, FEAT, EXTN, SCPT.
//!
//! Each test needs local game files; see `tests/common/mod.rs` for how corpora
//! are discovered. Run with `--include-ignored --nocapture`.
//!
//! Version-detection note: for the GameMaker 2 corpora (bytecode 17) the
//! runtime version `DataWin` detects is the result of every chunk's probes.
//! Probes that live in chunks outside this group (SOND, SPRT, ROOM, CODE, ...)
//! may be missing while those chunks are scaffolds, so a failure that names a
//! layout depending on a later version (the EXTN or AGRP layouts) can come
//! from that and not from this group's probes. This group's probes are
//! exercised by `version_probes_of_this_group` below, which only asserts what
//! GEN8, EXTN and AGRP themselves establish.

mod common;
#[path = "common/roundtrip.rs"]
mod roundtrip;

use datawin::chunks::agrp::Agrp;
use datawin::chunks::dafl::Dafl;
use datawin::chunks::extn::Extn;
use datawin::chunks::feat::Feat;
use datawin::chunks::gen8::Gen8;
use datawin::chunks::glob::Glob;
use datawin::chunks::lang::Lang;
use datawin::chunks::optn::{Optn, OptnFormat};
use datawin::chunks::scpt::Scpt;
use datawin::chunks::tags::Tags;
use datawin::{DataWin, Error, RuntimeVersion};

macro_rules! round_trip {
    ($name:ident, $t:ty) => {
        #[test]
        #[ignore = "requires local game files; run with --include-ignored"]
        fn $name() {
            roundtrip::assert_chunk_roundtrip::<$t>();
        }
    };
}

round_trip!(gen8_round_trip_on_corpora, Gen8);
round_trip!(optn_round_trip_on_corpora, Optn);
round_trip!(lang_round_trip_on_corpora, Lang);
round_trip!(glob_round_trip_on_corpora, Glob);
round_trip!(agrp_round_trip_on_corpora, Agrp);
round_trip!(dafl_round_trip_on_corpora, Dafl);
round_trip!(tags_round_trip_on_corpora, Tags);
round_trip!(feat_round_trip_on_corpora, Feat);
round_trip!(extn_round_trip_on_corpora, Extn);
round_trip!(scpt_round_trip_on_corpora, Scpt);

/// No local data file has a GMEN chunk (the game-end list of GameMaker Studio
/// 1.x), so it has no corpus round trip; this fails when one does, as a
/// reminder to add `round_trip!(gmen_round_trip_on_corpora, Gmen)`.
#[test]
#[ignore = "requires local game files; run with --include-ignored"]
fn gmen_is_absent_from_every_corpus() {
    let mut present = Vec::new();
    common::each_corpus("GMEN presence", |c, dw| {
        if dw.has_chunk(b"GMEN") {
            present.push(c.name.clone());
        }
        Ok("checked".into())
    });
    assert!(
        present.is_empty(),
        "GMEN is present in {present:?}: add a corpus round trip for it"
    );
}

fn ensure(ok: bool, what: impl FnOnce() -> String) -> Result<(), String> {
    if ok {
        Ok(())
    } else {
        Err(what())
    }
}

fn str_err(e: Error) -> String {
    e.to_string()
}

fn name(dw: &DataWin, r: datawin::StringRef) -> Result<&str, String> {
    dw.string(r).map_err(str_err)
}

#[test]
#[ignore = "requires local game files; run with --include-ignored"]
fn gen8_values() {
    common::each_corpus("GEN8 values", |c, dw| {
        let g = dw.require::<Gen8>().map_err(str_err)?;
        let v = dw.version().map_err(str_err)?;
        ensure(g.bytecode_version == v.bytecode, || {
            "GEN8 and the detected version disagree on the bytecode version".into()
        })?;
        // The GameMaker 2 tail exists exactly for GameMaker 2 files, and those
        // store 2.0.0.0 in the version fields.
        ensure(g.gms2.is_some() == v.is_gms2(), || {
            format!("gms2 tail {:?} for version {v:?}", g.gms2.is_some())
        })?;
        if v.is_gms2() {
            ensure(
                (g.major, g.minor, g.release, g.build) == (2, 0, 0, 0),
                || {
                    format!(
                        "stored version {}.{}.{}.{}",
                        g.major, g.minor, g.release, g.build
                    )
                },
            )?;
        } else {
            ensure(g.major == 1, || format!("stored major {}", g.major))?;
            ensure(v.runtime.build == g.build, || "build mismatch".into())?;
        }
        ensure(g.debugger_port.is_some(), || {
            "bytecode >= 14 has a debugger port".into()
        })?;
        match c.name.as_str() {
            "bounty" => {
                ensure(g.bytecode_version.0 == 15, || "bytecode".into())?;
                ensure(g.default_window_width == 640, || "width".into())?;
                ensure(g.default_window_height == 480, || "height".into())?;
                ensure(g.room_order.len() == 30, || "rooms".into())?;
                ensure(!name(dw, g.name)?.is_empty(), || "name".into())?;
            }
            "undertale" => {
                ensure(g.bytecode_version.0 == 16, || "bytecode".into())?;
                ensure(g.default_window_width == 640, || "width".into())?;
                ensure(g.default_window_height == 480, || "height".into())?;
                ensure(g.room_order.len() == 336, || "rooms".into())?;
            }
            _ => {}
        }
        Ok(format!(
            "bytecode {} {}x{} {} rooms, name {:?}",
            g.bytecode_version.0,
            g.default_window_width,
            g.default_window_height,
            g.room_order.len(),
            name(dw, g.name)?
        ))
    });
}

#[test]
#[ignore = "requires local game files; run with --include-ignored"]
fn optn_values() {
    common::each_corpus("OPTN values", |c, dw| {
        let o = dw.require::<Optn>().map_err(str_err)?;
        // Every local file has the current layout; the legacy one is covered by
        // fixtures only.
        ensure(matches!(o.format, OptnFormat::Modern { .. }), || {
            format!("format {:?}", o.format)
        })?;
        match c.name.as_str() {
            // Bounty has no user-defined constants, Undertale has two.
            "bounty" => ensure(o.constants.is_empty(), || "constants".into())?,
            "undertale" => ensure(o.constants.len() == 2, || "constants".into())?,
            _ => {}
        }
        for k in &o.constants {
            ensure(!name(dw, k.name)?.is_empty(), || "constant name".into())?;
        }
        Ok(format!(
            "{} constants, flags {:?}",
            o.constants.len(),
            o.info
        ))
    });
}

#[test]
#[ignore = "requires local game files; run with --include-ignored"]
fn scpt_values() {
    common::each_corpus("SCPT values", |c, dw| {
        let s = dw.require::<Scpt>().map_err(str_err)?;
        match c.name.as_str() {
            "bounty" => {
                ensure(s.scripts.len() == 61, || "script count".into())?;
                let first = s.scripts[0].ok_or("first script is a removed slot")?;
                ensure(name(dw, first.name)? == "button_click", || {
                    "first name".into()
                })?;
                // Scripts map to sequential code ids.
                for (i, script) in s.scripts.iter().enumerate() {
                    let script = script.ok_or("removed slot")?;
                    ensure(script.code_id == i as i32 && !script.is_constructor, || {
                        format!("script {i}: {script:?}")
                    })?;
                }
            }
            "undertale" => ensure(s.scripts.len() > 100, || "script count".into())?,
            // Dead Estate has GameMaker 2 constructors.
            "deadestate" => ensure(s.scripts.iter().flatten().any(|x| x.is_constructor), || {
                "no constructors".into()
            })?,
            _ => {}
        }
        ensure(s.scripts.iter().all(Option::is_some), || {
            "no local file has removed script slots".into()
        })?;
        Ok(format!("{} scripts", s.scripts.len()))
    });
}

#[test]
#[ignore = "requires local game files; run with --include-ignored"]
fn glob_lang_values() {
    common::each_corpus("GLOB/LANG values", |c, dw| {
        let mut parts = Vec::new();
        if let Some(g) = dw.chunk::<Glob>().map_err(str_err)? {
            // Undertale's GLOB is empty.
            if c.name == "undertale" {
                ensure(g.inits.is_empty(), || "Undertale GLOB".into())?;
            }
            ensure(g.inits.iter().all(|i| i.code_id >= 0), || {
                "glob code ids".into()
            })?;
            parts.push(format!("{} global inits", g.inits.len()));
        }
        if let Some(l) = dw.chunk::<Lang>().map_err(str_err)? {
            // The old test read this chunk's first word as `entry_count == 1`;
            // that word is `Unknown1`, and no local file has languages or entries.
            ensure(l.unknown1 == 1, || format!("unknown1 {}", l.unknown1))?;
            ensure(l.entry_ids.is_empty() && l.languages.is_empty(), || {
                "languages".into()
            })?;
            parts.push("LANG empty".into());
        }
        Ok(parts.join(", "))
    });
}

#[test]
#[ignore = "requires local game files; run with --include-ignored"]
fn extn_values() {
    common::each_corpus("EXTN values", |c, dw| {
        let e = dw.require::<Extn>().map_err(str_err)?;
        let v = dw.version().map_err(str_err)?;
        // One product id block per slot in GameMaker 2; in GameMaker Studio 1
        // the files with extensions (Risk of Rain, VA-11 Hall-A, both build
        // 1757) also have them although UndertaleModTool's rule says no.
        ensure(e.product_id_data.len() == e.extensions.len(), || {
            format!("{} blocks", e.product_id_data.len())
        })?;
        if c.name == "deadestate" {
            // The Steamworks extension carries its `appID` and `debug` options.
            let steam = e
                .extensions
                .iter()
                .flatten()
                .find(|x| name(dw, x.name).is_ok_and(|n| n.contains("Steam")))
                .ok_or("no Steamworks extension")?;
            let options: Vec<&str> = steam
                .options
                .iter()
                .flatten()
                .map(|o| name(dw, o.name))
                .collect::<Result<_, _>>()?;
            ensure(
                options.contains(&"appID") && options.contains(&"debug"),
                || format!("options {options:?}"),
            )?;
            // The extension version string exists from 2023.4.
            ensure(
                v.is_at_least(2023, 4, 0, 0) && steam.version.is_some(),
                || "version string".into(),
            )?;
        }
        if v.is_gms2() {
            ensure(
                e.extensions.iter().flatten().all(|x| x.version.is_some()),
                || "version strings".into(),
            )?;
        }
        Ok(format!(
            "{} extensions, {} functions",
            e.extensions.len(),
            e.all_functions().count()
        ))
    });
}

#[test]
#[ignore = "requires local game files; run with --include-ignored"]
fn agrp_tags_feat_values() {
    common::each_corpus("AGRP/TAGS/FEAT values", |c, dw| {
        let mut parts = Vec::new();
        if let Some(a) = dw.chunk::<Agrp>().map_err(str_err)? {
            // None of the local files has the 2024.14 path field.
            ensure(a.groups.iter().flatten().all(|g| g.path.is_none()), || {
                "audio group path".into()
            })?;
            for g in a.groups.iter().flatten() {
                ensure(!name(dw, g.name)?.is_empty(), || "group name".into())?;
            }
            parts.push(format!("{} audio groups", a.groups.len()));
        }
        if let Some(t) = dw.chunk::<Tags>().map_err(str_err)? {
            if c.name == "deadestate" {
                ensure(!t.tags.is_empty() && !t.asset_tags.is_empty(), || {
                    "Dead Estate has tagged assets".into()
                })?;
            }
            parts.push(format!(
                "{} tags, {} tagged assets",
                t.tags.len(),
                t.asset_tags.len()
            ));
        }
        if let Some(f) = dw.chunk::<Feat>().map_err(str_err)? {
            ensure(!f.flags.is_empty(), || "feature flags".into())?;
            for x in &f.flags {
                ensure(!name(dw, *x)?.is_empty(), || "feature flag name".into())?;
            }
            parts.push(format!("{} feature flags", f.flags.len()));
        }
        Ok(parts.join(", "))
    });
}

/// What GEN8, EXTN and AGRP establish about the version on their own: GameMaker
/// Studio 1 files keep their stored version, and GameMaker 2 files that the
/// chunk set puts at 2023.2 (PSEM) reach 2023.4 through EXTN's probe
/// (`CheckFor2023_4`); the ones with UILR are 2024.13 and stay below 2024.14
/// (AGRP's probe finds no path field).
#[test]
#[ignore = "requires local game files; run with --include-ignored"]
fn version_probes_of_this_group() {
    common::each_corpus("version probes", |c, dw| {
        let g = dw.require::<Gen8>().map_err(str_err)?;
        let v = dw.version().map_err(str_err)?;
        if !v.is_gms2() {
            ensure(v.runtime == RuntimeVersion::new(1, 0, 0, g.build), || {
                format!("GameMaker Studio 1 version changed to {v:?}")
            })?;
        } else if dw.has_chunk(b"UILR") {
            ensure(v.is_at_least(2024, 13, 0, 0), || format!("{v:?}"))?;
            ensure(!v.is_at_least(2024, 14, 0, 0), || {
                format!("AGRP probe found a path field: {v:?}")
            })?;
        } else {
            ensure(v.is_at_least(2023, 4, 0, 0), || {
                format!("EXTN probe left {v:?}")
            })?;
        }
        let r = v.runtime;
        Ok(format!(
            "{}.{}.{}.{} ({})",
            r.major, r.minor, r.release, r.build, c.name
        ))
    });
}
