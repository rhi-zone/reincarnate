//! AGRP, TAGS and FEAT fixtures.

use crate::support::*;
use datawin::chunks::agrp::{Agrp, AudioGroup};
use datawin::chunks::feat::Feat;
use datawin::chunks::tags::{AssetTags, Tags};
use datawin::writer::FormWriter;
use datawin::{FormatVersion, RuntimeVersion};

// ---- AGRP ------------------------------------------------------------------
// Pointer list of `UndertaleAudioGroup` (`UndertaleLists.cs:422-490`): a name
// pointer, and from 2024.14 a path pointer (`UndertaleAudioGroup.cs:34-52`).

fn group(name: u32, path: Option<u32>) -> Option<AudioGroup> {
    Some(AudioGroup {
        name: s(name),
        path: path.map(s),
    })
}

#[test]
fn agrp_before_2024_14_has_a_name_per_group() {
    let v = Agrp {
        groups: vec![group(0, None), None, group(1, None)],
    };
    // count (4) + three pointers (12); objects of 4 bytes from BASE + 16.
    let golden = G::new()
        .u32(3)
        .u32(BASE + 16)
        .u32(0)
        .u32(BASE + 20)
        .sp(0)
        .sp(1)
        .0;
    for version in [
        gms1(15, 1757),
        gms1(16, 1539),
        gms2(2023, 2, 0, 0),
        gms2(2024, 13, 0, 0),
    ] {
        check(version, &v, &golden);
    }
}

#[test]
fn agrp_from_2024_14_has_a_path_per_group() {
    let v = Agrp {
        groups: vec![group(0, Some(2)), None, group(1, None)],
    };
    // Objects of 8 bytes: BASE + 16 and BASE + 24.
    let golden = G::new()
        .u32(3)
        .u32(BASE + 16)
        .u32(0)
        .u32(BASE + 24)
        .sp(0)
        .sp(2)
        .sp(1)
        .u32(0)
        .0;
    check(gms2(2024, 14, 0, 0), &v, &golden);
}

#[test]
fn agrp_path_before_2024_14_is_refused() {
    let v = Agrp {
        groups: vec![group(0, Some(2))],
    };
    assert_err_contains(
        build_one(gms2(2024, 13, 0, 0), &v),
        "exists only from GameMaker 2024.14",
    );
}

#[test]
fn agrp_may_be_empty() {
    check(gms1(15, 1757), &Agrp { groups: vec![] }, &G::new().u32(0).0);
}

#[test]
fn agrp_pointer_must_match_the_layout() {
    let golden = G::new().u32(1).u32(BASE + 12).sp(0).0;
    let file = raw_form(&[(*b"AGRP", golden)]);
    assert_err_contains(parse::<Agrp>(&file, gms1(15, 1757)), "audio group pointer");
}

fn v2024_13() -> FormatVersion {
    gms2(2024, 13, 0, 0)
}

fn v2024_14() -> FormatVersion {
    gms2(2024, 14, 0, 0)
}

/// Detect from 2024.13 in a file where AGRP is followed by another chunk (so
/// it carries zero padding to 16, as in a real file).
fn agrp_probe(groups: Vec<Option<AudioGroup>>, layout: FormatVersion) -> FormatVersion {
    let file = build(layout, |w| {
        w.push(&Agrp { groups })?;
        w.push(&FakeList::<ROOM>::all(0))
    })
    .unwrap();
    detect::<Agrp>(&file, v2024_13()).unwrap()
}

#[test]
fn agrp_probe_one_group_looks_for_a_path_after_the_name() {
    // The group object is 8 bytes (name, path) at BASE + 8: the word after the
    // name is the non-null path pointer.
    assert_eq!(agrp_probe(vec![group(0, Some(1))], v2024_14()), v2024_14());
    // 4 bytes (name only): the word after the name is padding, zero.
    assert_eq!(agrp_probe(vec![group(0, None)], v2024_13()), v2024_13());
    // As the last chunk the object ends the chunk and the word does not fit.
    let file = build_one(
        v2024_13(),
        &Agrp {
            groups: vec![group(0, None)],
        },
    )
    .unwrap();
    assert_eq!(detect::<Agrp>(&file, v2024_13()).unwrap(), v2024_13());
    let file = build_one(
        v2024_14(),
        &Agrp {
            groups: vec![group(0, Some(1))],
        },
    )
    .unwrap();
    assert_eq!(detect::<Agrp>(&file, v2024_13()).unwrap(), v2024_14());
}

#[test]
fn agrp_probe_two_groups_compare_pointer_spacing() {
    // Name-only objects are 4 bytes apart: not 2024.14.
    assert_eq!(
        agrp_probe(vec![group(0, None), group(1, None)], v2024_13()),
        v2024_13()
    );
    // With paths they are 8 apart.
    assert_eq!(
        agrp_probe(vec![group(0, Some(2)), group(1, Some(3))], v2024_14()),
        v2024_14()
    );
    // Null slots before the groups are skipped when looking for the first two.
    assert_eq!(
        agrp_probe(vec![None, group(0, Some(2)), group(1, Some(3))], v2024_14()),
        v2024_14()
    );
    assert_eq!(
        agrp_probe(vec![None, group(0, None), None, group(1, None)], v2024_13()),
        v2024_13()
    );
    // A single group among null slots is the one-group case.
    assert_eq!(
        agrp_probe(vec![None, group(0, Some(2))], v2024_14()),
        v2024_14()
    );
}

#[test]
fn agrp_probe_has_nothing_to_compare_without_groups() {
    assert_eq!(agrp_probe(vec![], v2024_13()), v2024_13());
    // Only removed slots: still nothing (and 2024.13 is already past 2024.11).
    assert_eq!(agrp_probe(vec![None, None], v2024_13()), v2024_13());
}

#[test]
fn agrp_probe_only_runs_on_2024_13_files() {
    let file = build(v2024_14(), |w| {
        w.push(&Agrp {
            groups: vec![group(0, Some(2)), group(1, Some(3))],
        })?;
        w.push(&FakeList::<ROOM>::all(0))
    })
    .unwrap();
    // Before 2024.13 the check is skipped (the chunk set decides 2024.13 first) ...
    let older = gms2(2023, 2, 0, 0);
    assert_eq!(detect::<Agrp>(&file, older).unwrap(), older);
    // ... and from 2024.14 there is nothing left to find.
    assert_eq!(detect::<Agrp>(&file, v2024_14()).unwrap(), v2024_14());
}

#[test]
fn agrp_null_slot_proves_2024_11() {
    let v = Agrp {
        groups: vec![group(0, None), None],
    };
    let from = gms2(2023, 2, 0, 0);
    let file = build_one(from, &v).unwrap();
    assert_eq!(
        detect::<Agrp>(&file, from).unwrap().runtime,
        RuntimeVersion::new(2024, 11, 0, 0)
    );
    let v1 = gms1(15, 1757);
    let file = build_one(v1, &v).unwrap();
    assert_eq!(detect::<Agrp>(&file, v1).unwrap(), v1);
}

// ---- TAGS ------------------------------------------------------------------
// `UndertaleChunkTAGS` (`UndertaleChunks.cs:2537-2586`) over `UndertaleTags`
// (`UndertaleTags.cs:44-62`): padding to 4, the version word 1, a string list, a
// pointer list of (id, string list).

fn tags() -> Tags {
    Tags {
        tags: vec![s(0), s(1)],
        asset_tags: vec![
            AssetTags {
                id: 0x0100_0002,
                tags: vec![s(2)],
            },
            AssetTags {
                id: 5,
                tags: vec![],
            },
        ],
    }
}

/// The golden for a chunk whose content starts at `c` (4-aligned), the
/// `pad` zero bytes first.
fn tags_golden(c: u32, pad: usize) -> Vec<u8> {
    // Relative to the version word (after the padding): version (4), tag count
    // (4) and two pointers (8), asset count (4) and two pointers (8) = 28
    // bytes, then object 0: id, count, one pointer = 12 bytes; object 1: id,
    // count = 8 bytes.
    let at = c + pad as u32;
    G::new()
        .raw(&vec![0; pad])
        .u32(1) // version
        .u32(2) // Tags
        .sp(0)
        .sp(1)
        .u32(2) // AssetTags
        .u32(at + 28)
        .u32(at + 40)
        .i32(0x0100_0002) // object 0
        .u32(1)
        .sp(2)
        .i32(5) // object 1
        .u32(0)
        .0
}

#[test]
fn tags_layout() {
    check(gms2(2023, 2, 0, 0), &tags(), &tags_golden(BASE, 0));
}

#[test]
fn tags_pad_to_four_bytes_before_the_version_word() {
    // With chunk padding off (alignment 1) a chunk can start anywhere. After
    // STRG (ending at 128) a 2-byte chunk has its header at 128 and its content
    // at 136..138; TAGS's header is at 138 and its content at 146, 2 bytes past a
    // multiple of 4.
    let v = gms2(2023, 2, 0, 0);
    let mut w = FormWriter::new(v, 1);
    w.push(&strg9()).unwrap();
    w.push(&Pad(2)).unwrap();
    w.push(&tags()).unwrap();
    let file = w.finish().unwrap();
    assert_eq!(content(&file, b"TAGS"), tags_golden(146, 2));
    assert_eq!(parse::<Tags>(&file, v).unwrap(), tags());
}

#[test]
fn tags_may_be_empty() {
    let v = Tags {
        tags: vec![],
        asset_tags: vec![],
    };
    check(gms2(2023, 2, 0, 0), &v, &G::new().u32(1).u32(0).u32(0).0);
}

#[test]
fn tags_refusals() {
    let v = gms2(2023, 2, 0, 0);
    // Not GameMaker 2.
    assert_unsupported(build_one(gms1(15, 1757), &tags()), "TAGS");
    let file = raw_form(&[(*b"TAGS", tags_golden(BASE, 0))]);
    assert_unsupported(parse::<Tags>(&file, gms1(15, 1757)), "TAGS");
    // Version word other than 1.
    let mut bad = tags_golden(BASE, 0);
    bad[0] = 2;
    let file = raw_form(&[(*b"TAGS", bad)]);
    assert_err_contains(parse::<Tags>(&file, v), "expected 1");
    // A null entry in the asset list is dereferenced by UndertaleModTool.
    let file = raw_form(&[(*b"TAGS", G::new().u32(1).u32(0).u32(1).u32(0).0)]);
    assert_unsupported(parse::<Tags>(&file, v), "TAGS");
    // The same asset id twice would be collapsed by its dictionary.
    let file = raw_form(&[(*b"TAGS", {
        let mut g = tags_golden(BASE, 0);
        // object 1's id word is at the end: 28 + 12 bytes in.
        g[40..44].copy_from_slice(&0x0100_0002i32.to_le_bytes());
        g
    })]);
    assert_unsupported(parse::<Tags>(&file, v), "TAGS");
    // Non-zero padding byte: put a byte in front of a content start that needs
    // two bytes of padding.
    let mut w = FormWriter::new(v, 1);
    w.push(&strg9()).unwrap();
    w.push(&Pad(2)).unwrap();
    w.push(&tags()).unwrap();
    let mut file = w.finish().unwrap();
    file[146] = 7;
    assert_err_contains(parse::<Tags>(&file, v), "Padding error");
}

#[test]
fn tags_null_asset_slot_proves_2024_11() {
    let from = gms2(2023, 2, 0, 0);
    let file = raw_form(&[(
        *b"TAGS",
        G::new()
            .u32(1)
            .u32(1)
            .sp(0)
            .u32(2)
            .u32(0)
            .u32(BASE + 24)
            .i32(1)
            .u32(0)
            .0,
    )]);
    assert_eq!(
        detect::<Tags>(&file, from).unwrap().runtime,
        RuntimeVersion::new(2024, 11, 0, 0)
    );
    let file = build_one(from, &tags()).unwrap();
    assert_eq!(detect::<Tags>(&file, from).unwrap(), from);
    // Only for GameMaker 2.
    assert_unsupported(detect::<Tags>(&file, gms1(15, 1757)), "TAGS");
}

// ---- FEAT ------------------------------------------------------------------
// `UndertaleChunkFEAT` (`UndertaleChunks.cs:2640-2681`): padding to 4, then a
// string list (`UndertaleFeatureFlags.cs:18-29`).

fn feat() -> Feat {
    Feat {
        flags: vec![s(0), s(1), s(2)],
    }
}

#[test]
fn feat_layout() {
    check(
        gms2(2023, 2, 0, 0),
        &feat(),
        &G::new().u32(3).sp(0).sp(1).sp(2).0,
    );
}

#[test]
fn feat_pads_to_four_bytes_first() {
    let v = gms2(2023, 2, 0, 0);
    let mut w = FormWriter::new(v, 1);
    w.push(&strg9()).unwrap();
    w.push(&Pad(2)).unwrap();
    w.push(&feat()).unwrap();
    let file = w.finish().unwrap();
    assert_eq!(
        content(&file, b"FEAT"),
        G::new().u16(0).u32(3).sp(0).sp(1).sp(2).0
    );
    assert_eq!(parse::<Feat>(&file, v).unwrap(), feat());
}

#[test]
fn feat_may_be_empty_and_needs_gms2() {
    check(
        gms2(2023, 2, 0, 0),
        &Feat { flags: vec![] },
        &G::new().u32(0).0,
    );
    assert_unsupported(build_one(gms1(15, 1757), &feat()), "FEAT");
    let file = raw_form(&[(*b"FEAT", G::new().u32(0).0)]);
    assert_unsupported(parse::<Feat>(&file, gms1(15, 1757)), "FEAT");
}
