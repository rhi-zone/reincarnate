//! Corpus tests for the audio group: SOND, AUDO, PATH, TMLN, ACRV, FEDS.
//!
//! Round trips run on every local corpus that has the chunk. For the bytecode 17
//! corpora the format version comes from `DataWin::version`, which depends on the
//! version probes of every chunk (not only this group's); a failure that mentions
//! a layout or a pointer mismatch on a v17 corpus may come from a probe another
//! chunk has not implemented yet.

mod common;
#[path = "common/roundtrip.rs"]
mod roundtrip;

use datawin::chunks::acrv::Acrv;
use datawin::chunks::audo::Audo;
use datawin::chunks::feds::Feds;
use datawin::chunks::path::Path;
use datawin::chunks::sond::{Sond, SoundGroup};
use datawin::chunks::tmln::Tmln;

#[test]
#[ignore = "requires local game files; run with --include-ignored"]
fn sond_round_trip_on_corpora() {
    roundtrip::assert_chunk_roundtrip::<Sond>();
}

#[test]
#[ignore = "requires local game files; run with --include-ignored"]
fn audo_round_trip_on_corpora() {
    roundtrip::assert_chunk_roundtrip::<Audo>();
}

#[test]
#[ignore = "requires local game files; run with --include-ignored"]
fn path_round_trip_on_corpora() {
    roundtrip::assert_chunk_roundtrip::<Path>();
}

#[test]
#[ignore = "requires local game files; run with --include-ignored"]
fn tmln_round_trip_on_corpora() {
    roundtrip::assert_chunk_roundtrip::<Tmln>();
}

#[test]
#[ignore = "requires local game files; run with --include-ignored"]
fn acrv_round_trip_on_corpora() {
    roundtrip::assert_chunk_roundtrip::<Acrv>();
}

#[test]
#[ignore = "requires local game files; run with --include-ignored"]
fn feds_round_trip_on_corpora() {
    roundtrip::assert_chunk_roundtrip::<Feds>();
}

/// Ported from the old `undertale_sond` / `undertale_audo` tests
/// (tests/read_files.rs): Undertale has 443 sounds with volumes in 0..=1 and 231
/// embedded audio files, the first of which is a WAV. New here: every sound's
/// audio id resolves to an AUDO slot, and the audio group is a plain id.
#[test]
#[ignore = "requires local game files; run with --include-ignored"]
fn undertale_sond_and_audo_values() {
    let mut checked = false;
    common::each_corpus("undertale SOND/AUDO values", |c, dw| {
        if c.name != "undertale" {
            return Ok("not this test's corpus".into());
        }
        checked = true;
        let sond = dw.require::<Sond>().map_err(|e| e.to_string())?;
        let audo = dw.require::<Audo>().map_err(|e| e.to_string())?;
        assert_eq!(sond.sounds.len(), 443);
        assert_eq!(audo.entries.len(), 231);
        for (i, s) in sond.sounds.iter().enumerate() {
            let s = s
                .as_ref()
                .ok_or_else(|| format!("sound {i} is a null slot"))?;
            assert!(
                (0.0..=1.0).contains(&s.volume),
                "sound {i} volume {} out of range",
                s.volume
            );
            assert!(
                matches!(s.group, SoundGroup::AudioGroup(_)),
                "sound {i}: Undertale sounds use the audio group id"
            );
            assert!(
                (-1..audo.entries.len() as i32).contains(&s.audio_id),
                "sound {i}: audio id {} out of range",
                s.audio_id
            );
            assert_eq!(s.audio_length, None, "audio length exists only from 2024.6");
        }
        let first = audo.audio_data(0).ok_or("AUDO slot 0 is empty")?;
        assert_eq!(&first[..4], b"RIFF", "first audio entry should be WAV");
        Ok(format!(
            "{} sounds, {} audio entries",
            sond.sounds.len(),
            audo.entries.len()
        ))
    });
    assert!(checked, "the undertale corpus is not present");
}

/// Per corpus: the detected version, the size of each chunk of this group, and
/// the cross-chunk consistency of SOND and AUDO. Sounds of the builtin audio
/// group index AUDO; sounds of another audio group index that group's own file,
/// so only the former are checked against AUDO's length.
#[test]
#[ignore = "requires local game files; run with --include-ignored"]
fn corpus_summary_and_cross_chunk_consistency() {
    common::each_corpus("audio summary", |_, dw| {
        let e = |e: datawin::Error| e.to_string();
        let v = dw.version().map_err(e)?;
        let audo_len = dw
            .chunk::<Audo>()
            .map_err(e)?
            .map_or(0, |a| a.entries.len());
        // UndertaleData.GetBuiltinSoundGroupID (UndertaleData.cs:625-630).
        let builtin_id = if v.is_at_least(1, 0, 0, 1250)
            || (v.is_at_least(1, 0, 0, 161) && !v.is_at_least(1, 0, 0, 1000))
        {
            0
        } else {
            1
        };
        let mut sounds = 0;
        if let Some(sond) = dw.chunk::<Sond>().map_err(e)? {
            for (i, s) in sond.sounds.iter().enumerate() {
                let Some(s) = s else { continue };
                sounds += 1;
                let builtin = match s.group {
                    SoundGroup::Preload(_) => true,
                    SoundGroup::AudioGroup(g) => g == builtin_id,
                };
                if builtin && s.audio_id >= 0 && s.audio_id as usize >= audo_len {
                    return Err(format!(
                        "sound {i}: audio id {} but AUDO has {audo_len} entries",
                        s.audio_id
                    ));
                }
                if s.audio_length.is_some() != v.is_at_least(2024, 6, 0, 0) {
                    return Err(format!(
                        "sound {i}: audio_length presence disagrees with {v:?}"
                    ));
                }
            }
        }
        let count = |n: Option<usize>| n.map_or("-".to_string(), |n| n.to_string());
        Ok(format!(
            "version {}.{}.{}.{} bytecode {} {:?}; SOND {sounds}, AUDO {audo_len}, PATH {}, TMLN {}, ACRV {}, FEDS {}",
            v.runtime.major,
            v.runtime.minor,
            v.runtime.release,
            v.runtime.build,
            v.bytecode,
            v.branch,
            count(dw.chunk::<Path>().map_err(e)?.map(|c| c.paths.len())),
            count(dw.chunk::<Tmln>().map_err(e)?.map(|c| c.timelines.len())),
            count(dw.chunk::<Acrv>().map_err(e)?.map(|c| c.curves.len())),
            count(dw.chunk::<Feds>().map_err(e)?.map(|c| c.effects.len())),
        ))
    });
}
