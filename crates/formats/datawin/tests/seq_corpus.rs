//! Corpus round trips for SEQN, PSEM and PSYS.
//!
//! Version detection for the bytecode 17 corpora needs the probes of every chunk;
//! a failure that names a chunk other than SEQN, PSEM or PSYS, or that disappears
//! when the other chunks' probes exist, is not this group's.
mod common;
#[path = "common/roundtrip.rs"]
mod roundtrip;

use std::collections::BTreeSet;

use datawin::chunks::psem::Psem;
use datawin::chunks::psys::Psys;
use datawin::chunks::seqn::{Seqn, Track, TrackKind};
use datawin::chunks::strg::Strg;

#[test]
#[ignore = "requires local game files; run with --include-ignored"]
fn seqn_round_trip_on_corpora() {
    roundtrip::assert_chunk_roundtrip::<Seqn>();
}

#[test]
#[ignore = "requires local game files; run with --include-ignored"]
fn psem_round_trip_on_corpora() {
    roundtrip::assert_chunk_roundtrip::<Psem>();
}

#[test]
#[ignore = "requires local game files; run with --include-ignored"]
fn psys_round_trip_on_corpora() {
    roundtrip::assert_chunk_roundtrip::<Psys>();
}

fn models_without_keyframes(strg: &Strg, t: &Track, out: &mut BTreeSet<String>) {
    if matches!(t.kind, TrackKind::NoKeyframes) {
        out.insert(strg.get(t.model_name).unwrap().to_owned());
    }
    for sub in &t.tracks {
        models_without_keyframes(strg, sub, out);
    }
}

/// Facts about the local corpora that the round trip alone does not show.
#[test]
#[ignore = "requires local game files; run with --include-ignored"]
fn seq_corpus_values() {
    common::each_corpus("SEQN/PSEM/PSYS values", |c, dw| {
        let strg = dw.require::<Strg>().map_err(|e| e.to_string())?;
        let seqn = dw.seqn().map_err(|e| e.to_string())?;
        let psem = dw.psem().map_err(|e| e.to_string())?;
        let psys = dw.psys().map_err(|e| e.to_string())?;
        let version = dw.version().map_err(|e| e.to_string())?;

        let sequences = seqn.map_or(0, |s| s.sequences.len());
        let expected_sequences = match c.name.as_str() {
            "deadestate" => 16,
            "mindwave" => 70,
            "schism" => 3,
            _ => 0,
        };
        if sequences != expected_sequences {
            return Err(format!(
                "{sequences} sequences, expected {expected_sequences}"
            ));
        }
        // GameMaker Studio 1 files have none of the three chunks.
        if !version.is_gms2() && (seqn.is_some() || psem.is_some() || psys.is_some()) {
            return Err("a GameMaker 1 file has SEQN, PSEM or PSYS".into());
        }

        // Track models read as having no keyframes: the two names UndertaleModTool's
        // comment gives (Models/UndertaleSequence.cs:675) and the two clip mask
        // sub-track models mindwave uses. That the parser's contiguity checks pass
        // over every sequence is the evidence that these carry no keyframes.
        let mut names = BTreeSet::new();
        for s in seqn.iter().flat_map(|s| s.sequences.iter().flatten()) {
            for t in &s.tracks {
                models_without_keyframes(strg, t, &mut names);
            }
        }
        let allowed = [
            "GMGroupTrack",
            "GMClipMaskTrack",
            "GMClipMask_Mask",
            "GMClipMask_Subject",
        ];
        if let Some(other) = names.iter().find(|n| !allowed.contains(&n.as_str())) {
            return Err(format!("track model {other:?} read as having no keyframes"));
        }

        if c.name == "schism" {
            let emitters = psem.map_or(0, |p| p.emitters.len());
            let systems = psys.map_or(0, |p| p.systems.len());
            if (emitters, systems) != (1, 1) {
                return Err(format!("{emitters} emitters, {systems} systems"));
            }
            // PSEM's single 248-byte emitter identifies the 2023.8 layout.
            if !version.is_at_least(2023, 8, 0, 0) {
                return Err(format!("version {:?} is below 2023.8", version.runtime));
            }
        }
        Ok(format!(
            "{sequences} sequences, no-keyframe models {names:?}, version {:?}",
            version.runtime
        ))
    });
}
