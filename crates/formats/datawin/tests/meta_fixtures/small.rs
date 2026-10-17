//! DAFL, LANG, GLOB, GMEN and SCPT fixtures.

use crate::support::*;
use datawin::chunks::dafl::Dafl;
use datawin::chunks::glob::{Glob, GlobalInit};
use datawin::chunks::gmen::Gmen;
use datawin::chunks::lang::{Lang, Language};
use datawin::chunks::scpt::{Scpt, ScriptEntry};
use datawin::RuntimeVersion;

// ---- DAFL ------------------------------------------------------------------
// `UndertaleEmptyChunk` reads and writes nothing (`UndertaleChunkTypes.cs:380-390`).

#[test]
fn dafl_is_empty_in_a_gms1_file() {
    for version in [gms1(14, 0), gms1(15, 1757), gms1(16, 1539)] {
        check(version, &Dafl, &[]);
        // Not padded even when something follows it.
        check_padded(version, &Dafl, &[], &FakeList::<ROOM>::all(0), 0);
    }
}

#[test]
fn dafl_is_empty_when_it_is_the_last_chunk_of_a_gms2_file() {
    check(gms2(2023, 2, 0, 0), &Dafl, &[]);
}

#[test]
fn dafl_carries_the_chunk_padding_in_a_gms2_file() {
    // DAFL's content starts at 136 and is empty; the next chunk starts at the
    // next multiple of 16, 144: the chunk's size is 8 (all zeros).
    check_padded(
        gms2(2023, 2, 0, 0),
        &Dafl,
        &[],
        &FakeList::<ROOM>::all(0),
        8,
    );
    // The same bytes parse to the same value.
    let file = raw_form(&[(*b"DAFL", vec![0; 8])]);
    assert_eq!(parse::<Dafl>(&file, gms2(2023, 2, 0, 0)).unwrap(), Dafl);
}

#[test]
fn dafl_content_that_is_not_padding_is_refused() {
    let v = gms2(2023, 2, 0, 0);
    for content in [vec![0, 0, 0, 1], vec![0; 16]] {
        let file = raw_form(&[(*b"DAFL", content)]);
        assert_err_contains(parse::<Dafl>(&file, v), "not alignment padding");
    }
    // A format without chunk padding has no padding bytes at all.
    let file = raw_form(&[(*b"DAFL", vec![0; 4])]);
    assert_err_contains(parse::<Dafl>(&file, gms1(15, 1757)), "does not pad");
}

// ---- LANG ------------------------------------------------------------------
// `UndertaleLanguage.Serialize` (`UndertaleGeneralInfo.cs:1106-1124`).

fn lang() -> Lang {
    Lang {
        unknown1: 1,
        entry_ids: vec![s(0), s(1)],
        languages: vec![
            Language {
                name: s(2),
                region: s(3),
                entries: vec![s(4), s(5)],
            },
            Language {
                name: s(6),
                region: s(7),
                entries: vec![s(8), s(0)],
            },
        ],
    }
}

#[test]
fn lang_with_entries_and_languages() {
    let golden = G::new()
        .u32(1) // Unknown1
        .u32(2) // LanguageCount
        .u32(2) // EntryCount
        .sp(0) // EntryIDs
        .sp(1)
        .sp(2) // language 0: Name
        .sp(3) // Region
        .sp(4) // Entries
        .sp(5)
        .sp(6) // language 1
        .sp(7)
        .sp(8)
        .sp(0)
        .0;
    for version in [gms1(16, 1539), gms2(2023, 2, 0, 0)] {
        check(version, &lang(), &golden);
    }
}

#[test]
fn lang_without_languages_or_entries_is_twelve_bytes() {
    // What every local GameMaker Studio 1 and 2 data file has.
    let v = Lang {
        unknown1: 1,
        entry_ids: vec![],
        languages: vec![],
    };
    check(gms1(16, 1539), &v, &G::new().u32(1).u32(0).u32(0).0);
}

#[test]
fn lang_entries_without_languages_and_languages_without_entries() {
    let v = Lang {
        unknown1: 7,
        entry_ids: vec![s(0), s(1)],
        languages: vec![],
    };
    check(
        gms1(16, 1539),
        &v,
        &G::new().u32(7).u32(0).u32(2).sp(0).sp(1).0,
    );
    let v = Lang {
        unknown1: 7,
        entry_ids: vec![],
        languages: vec![Language {
            name: s(2),
            region: s(3),
            entries: vec![],
        }],
    };
    check(
        gms1(16, 1539),
        &v,
        &G::new().u32(7).u32(1).u32(0).sp(2).sp(3).0,
    );
}

#[test]
fn lang_language_must_have_one_entry_per_identifier() {
    let mut v = lang();
    v.languages[1].entries.pop();
    assert_err_contains(build_one(gms1(16, 1539), &v), "language 1 has 1 entries");
}

// ---- GLOB and GMEN ---------------------------------------------------------
// `UndertaleSimpleList<UndertaleGlobalInit>` (`UndertaleLists.cs:81-170`); each
// entry is one code resource id (`UndertaleGlobalInit.cs:25-36`).

fn inits(ids: &[i32]) -> Vec<GlobalInit> {
    ids.iter().map(|&code_id| GlobalInit { code_id }).collect()
}

#[test]
fn glob_and_gmen_are_a_count_and_code_ids() {
    let golden = G::new().u32(3).u32(0).u32(5).i32(-1).0;
    for version in [gms1(16, 1539), gms2(2023, 2, 0, 0)] {
        check(
            version,
            &Glob {
                inits: inits(&[0, 5, -1]),
            },
            &golden,
        );
        check(
            version,
            &Gmen {
                inits: inits(&[0, 5, -1]),
            },
            &golden,
        );
    }
}

#[test]
fn glob_and_gmen_may_be_empty() {
    // What the Undertale data file has.
    check(gms1(16, 1539), &Glob { inits: vec![] }, &G::new().u32(0).0);
    check(gms1(16, 1539), &Gmen { inits: vec![] }, &G::new().u32(0).0);
}

#[test]
fn glob_and_gmen_refuse_code_ids_below_minus_one() {
    assert_err_contains(
        build_one(
            gms1(16, 1539),
            &Glob {
                inits: inits(&[-2]),
            },
        ),
        "invalid code resource id -2",
    );
    assert_err_contains(
        build_one(
            gms1(16, 1539),
            &Gmen {
                inits: inits(&[-2]),
            },
        ),
        "invalid code resource id -2",
    );
    let file = raw_form(&[(*b"GLOB", G::new().u32(1).i32(-2).0)]);
    assert_err_contains(
        parse::<Glob>(&file, gms1(16, 1539)),
        "invalid code resource id -2",
    );
    let file = raw_form(&[(*b"GMEN", G::new().u32(1).i32(-2).0)]);
    assert_err_contains(
        parse::<Gmen>(&file, gms1(16, 1539)),
        "invalid code resource id -2",
    );
}

#[test]
fn a_code_id_that_refers_to_a_removed_slot_proves_2024_11() {
    // CODE slot 1 is removed.
    let code = FakeList::<CODE> {
        present: vec![true, false, true],
    };
    let v = gms2(2023, 2, 0, 0);
    let expected = RuntimeVersion::new(2024, 11, 0, 0);
    for removed in [true, false] {
        let ids = if removed { [0, 1] } else { [0, 2] };
        let file = build(v, |w| {
            w.push(&Glob { inits: inits(&ids) })?;
            w.push(&Gmen { inits: inits(&ids) })?;
            w.push(&code)
        })
        .unwrap();
        let glob = detect::<Glob>(&file, v).unwrap();
        let gmen = detect::<Gmen>(&file, v).unwrap();
        for after in [glob, gmen] {
            if removed {
                assert_eq!(after.runtime, expected);
            } else {
                assert_eq!(after, v);
            }
        }
    }
    // Ids that are -1 or out of range refer to nothing; a pre-GameMaker 2 file
    // never gets the version.
    let file = build(v, |w| {
        w.push(&Glob {
            inits: inits(&[-1, 3, 99]),
        })?;
        w.push(&code)
    })
    .unwrap();
    assert_eq!(detect::<Glob>(&file, v).unwrap(), v);
    let v1 = gms1(16, 1539);
    let file = build(v1, |w| {
        w.push(&Glob { inits: inits(&[1]) })?;
        w.push(&code)
    })
    .unwrap();
    assert_eq!(detect::<Glob>(&file, v1).unwrap(), v1);
}

// ---- SCPT ------------------------------------------------------------------
// Pointer list of `UndertaleScript` (`UndertaleLists.cs:422-490`); an entry is
// a name pointer and a code id word whose top bit marks a constructor
// (`UndertaleScript.cs:36-56`).

fn script(name: u32, code_id: i32, is_constructor: bool) -> Option<ScriptEntry> {
    Some(ScriptEntry {
        name: s(name),
        code_id,
        is_constructor,
    })
}

fn scpt() -> Scpt {
    Scpt {
        scripts: vec![
            script(0, 0, false),
            script(1, 5, true),
            None,
            script(2, -1, false),
        ],
    }
}

fn scpt_golden() -> Vec<u8> {
    // count (4) + four pointers (16): the objects start at BASE + 20 and are 8
    // bytes each; the null slot has no object.
    G::new()
        .u32(4)
        .u32(BASE + 20)
        .u32(BASE + 28)
        .u32(0)
        .u32(BASE + 36)
        .sp(0)
        .u32(0) // code 0, not a constructor
        .sp(1)
        .u32(0x8000_0005) // code 5, constructor
        .sp(2)
        .u32(0xFFFF_FFFF) // no code (-1)
        .0
}

#[test]
fn scpt_pointer_list_with_a_constructor_a_null_slot_and_no_code() {
    // The null slot is read in a GameMaker Studio 1 file too (UndertaleModTool
    // warns there); in a 2024.11+ file it is the normal case.
    for version in [gms1(15, 1757), gms2(2024, 11, 0, 0)] {
        check(version, &scpt(), &scpt_golden());
    }
}

#[test]
fn scpt_may_be_empty() {
    check(
        gms1(15, 1757),
        &Scpt { scripts: vec![] },
        &G::new().u32(0).0,
    );
}

#[test]
fn scpt_constructor_flag_is_the_top_bit() {
    let file = raw_form(&[(
        *b"SCPT",
        G::new()
            .u32(2)
            .u32(BASE + 12)
            .u32(BASE + 20)
            .sp(0)
            .u32(0x8000_0003)
            .sp(1)
            .u32(0xFFFF_FFFE)
            .0,
    )]);
    let v = parse::<Scpt>(&file, gms1(15, 1757)).unwrap();
    assert_eq!(
        v.scripts,
        vec![script(0, 3, true), script(1, 0x7FFF_FFFE, true)]
    );
}

#[test]
fn scpt_ids_that_would_not_read_back_are_refused() {
    // A constructor needs an id >= 0 (-1 with the top bit is the plain -1).
    let v = Scpt {
        scripts: vec![script(0, -1, true)],
    };
    assert_err_contains(build_one(gms1(15, 1757), &v), "does not read back");
    let v = Scpt {
        scripts: vec![script(0, -2, false)],
    };
    assert_err_contains(build_one(gms1(15, 1757), &v), "does not read back");
}

#[test]
fn scpt_pointers_must_match_the_layout() {
    let mut bad = scpt_golden();
    bad[4..8].copy_from_slice(&(BASE + 24).to_le_bytes());
    let file = raw_form(&[(*b"SCPT", bad)]);
    assert_err_contains(parse::<Scpt>(&file, gms1(15, 1757)), "script pointer");
}

#[test]
fn scpt_probes_null_slots_and_code_references() {
    let v = gms2(2023, 2, 0, 0);
    let expected = RuntimeVersion::new(2024, 11, 0, 0);
    // A null slot proves 2024.11 in a GameMaker 2 file.
    let file = build_one(v, &scpt()).unwrap();
    assert_eq!(detect::<Scpt>(&file, v).unwrap().runtime, expected);
    // Not in a GameMaker Studio 1 file.
    let v1 = gms1(15, 1757);
    let file = build_one(v1, &scpt()).unwrap();
    assert_eq!(detect::<Scpt>(&file, v1).unwrap(), v1);
    // A script whose code id refers to a removed CODE slot does too.
    let one = Scpt {
        scripts: vec![script(0, 1, false)],
    };
    let file = build(v, |w| {
        w.push(&one)?;
        w.push(&FakeList::<CODE> {
            present: vec![true, false],
        })
    })
    .unwrap();
    assert_eq!(detect::<Scpt>(&file, v).unwrap().runtime, expected);
    let file = build(v, |w| {
        w.push(&one)?;
        w.push(&FakeList::<CODE>::all(2))
    })
    .unwrap();
    assert_eq!(detect::<Scpt>(&file, v).unwrap(), v);
}
