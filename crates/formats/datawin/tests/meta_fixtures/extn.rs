//! EXTN fixtures. Layout: `UndertaleChunkEXTN` (`UndertaleChunks.cs:237-400`)
//! over `UndertaleExtension.Serialize` (`UndertaleExtension.cs:402-425`).
//!
//! The extension used throughout (all offsets relative to the chunk start,
//! which is [`BASE`] in the file):
//!
//! * folder `s0`, name `s1`, version `s2` (2023.4+), class `s3`;
//! * one include file: filename `s4`, cleanup `s5`, init `s6`, kind DLL, with one
//!   function: name `s7`, id 1, kind 2, returns a real, external name `s8`,
//!   arguments (string, real);
//! * one option: name `s0`, value `s1`, kind Number;
//! * one product id block.

use crate::support::*;
use datawin::chunks::extn::{
    ExtArgType, ExtEntry, ExtFunction, ExtInclude, ExtKind, ExtOption, ExtOptionKind, Extn,
};

fn function() -> ExtFunction {
    ExtFunction {
        name: s(7),
        id: 1,
        kind: 2,
        return_type: ExtArgType::Real,
        external_name: s(8),
        args: vec![ExtArgType::String, ExtArgType::Real],
    }
}

fn include() -> ExtInclude {
    ExtInclude {
        filename: s(4),
        final_fn: s(5),
        init_fn: s(6),
        kind: ExtKind::Dll,
        functions: vec![Some(function())],
    }
}

fn option() -> ExtOption {
    ExtOption {
        name: s(0),
        value: s(1),
        kind: ExtOptionKind::Number,
    }
}

fn entry(version: Option<u32>, with_options: bool) -> ExtEntry {
    ExtEntry {
        folder_name: s(0),
        name: s(1),
        version: version.map(s),
        class_name: s(3),
        includes: vec![Some(include())],
        options: if with_options {
            vec![Some(option())]
        } else {
            vec![]
        },
    }
}

const PRODUCT: [u8; 16] = [
    0xA0, 0xA1, 0xA2, 0xA3, 0xA4, 0xA5, 0xA6, 0xA7, 0xA8, 0xA9, 0xAA, 0xAB, 0xAC, 0xAD, 0xAE, 0xAF,
];

fn extn(e: ExtEntry) -> Extn {
    Extn {
        extensions: vec![Some(e)],
        product_id_data: vec![PRODUCT],
    }
}

/// The include file object and everything nested in it (`UndertaleExtensionFile`,
/// `UndertaleExtension.cs:178-269`), assuming it starts at `at`: 4 words, the
/// function pointer list, the function, its argument list. 52 bytes.
fn file_object(at: u32) -> G {
    G::new()
        .sp(4) // Filename
        .sp(5) // CleanupScript
        .sp(6) // InitScript
        .u32(1) // Kind: Dll
        .u32(1) // Functions: count
        .u32(at + 24) // pointer to the function
        .sp(7) // Name
        .u32(1) // ID
        .u32(2) // Kind
        .u32(2) // RetType: double
        .sp(8) // ExtName
        .u32(2) // Arguments: count
        .u32(1) // string
        .u32(2) // double
}

#[test]
fn extension_layout_from_2023_4_has_a_version_string() {
    // +0 count, +4 pointer to the extension; +8 the extension: folder, name,
    // version, class (16), pointer to files (+32), pointer to options (+96);
    // +32 the file list (count, pointer: 8), +40 the file object (16 + 8 + 20 +
    // 12 = 56 bytes, to +96); +96 the option list (8), +104 the option (12),
    // +116 the product id.
    let golden = G::new()
        .u32(1)
        .u32(BASE + 8)
        .sp(0)
        .sp(1)
        .sp(2)
        .sp(3)
        .u32(BASE + 32)
        .u32(BASE + 96)
        .u32(1)
        .u32(BASE + 40)
        .raw(&file_object(BASE + 40).0)
        .u32(1)
        .u32(BASE + 104)
        .sp(0)
        .sp(1)
        .u32(1)
        .raw(&PRODUCT)
        .0;
    assert_eq!(golden.len(), 132);
    for version in [gms2(2023, 4, 0, 0), gms2(2024, 13, 0, 0)] {
        check(version, &extn(entry(Some(2), true)), &golden);
    }
}

#[test]
fn extension_layout_of_2022_6_has_option_list_but_no_version() {
    // Four bytes shorter before the file list: +8 folder, name, class (12),
    // files (+28), options (+92); +28 file list, +36 file object (56 bytes,
    // to +92), +92 option list, +100 option, +112 product id.
    let golden = G::new()
        .u32(1)
        .u32(BASE + 8)
        .sp(0)
        .sp(1)
        .sp(3)
        .u32(BASE + 28)
        .u32(BASE + 92)
        .u32(1)
        .u32(BASE + 36)
        .raw(&file_object(BASE + 36).0)
        .u32(1)
        .u32(BASE + 100)
        .sp(0)
        .sp(1)
        .u32(1)
        .raw(&PRODUCT)
        .0;
    assert_eq!(golden.len(), 128);
    for version in [gms2(2022, 6, 0, 0), gms2(2023, 2, 0, 0)] {
        check(version, &extn(entry(None, true)), &golden);
    }
}

#[test]
fn extension_layout_before_2022_6_has_the_file_list_inline() {
    // +8 folder, name, class (12); +20 file list (count, pointer); +28 file
    // object (56 bytes, to +84); +84 product id.
    let golden = G::new()
        .u32(1)
        .u32(BASE + 8)
        .sp(0)
        .sp(1)
        .sp(3)
        .u32(1)
        .u32(BASE + 28)
        .raw(&file_object(BASE + 28).0)
        .raw(&PRODUCT)
        .0;
    assert_eq!(golden.len(), 100);
    check(gms2(2, 3, 0, 0), &extn(entry(None, false)), &golden);
}

#[test]
fn gms1_extension_with_and_without_product_ids() {
    // The same layout in a GameMaker Studio 1 file. UndertaleModTool reads the
    // product id block from build 1773 (and 1559); the local Risk of Rain and
    // VA-11 Hall-A files (build 1757) also have it, so there the file decides.
    let with = G::new()
        .u32(1)
        .u32(BASE + 8)
        .sp(0)
        .sp(1)
        .sp(3)
        .u32(1)
        .u32(BASE + 28)
        .raw(&file_object(BASE + 28).0);
    let without = with.0.clone();
    let with = with.raw(&PRODUCT).0;
    let value = extn(entry(None, false));
    let mut bare = value.clone();
    bare.product_id_data.clear();
    for build in [1757, 1773, 1559] {
        check(gms1(15, build), &value, &with);
    }
    for build in [466, 1255, 1539] {
        check(gms1(15, build), &bare, &without);
    }
    // From the eligible builds the block is required ...
    for build in [1773, 1559] {
        assert_err_contains(build_one(gms1(15, build), &bare), "product id block");
        let file = raw_form(&[(*b"EXTN", without.clone())]);
        assert!(parse::<Extn>(&file, gms1(15, build)).is_err());
    }
    // ... and a form with chunk padding (or a block count that is not one per
    // slot) never has a partial one.
    let mut two = value.clone();
    two.product_id_data.push(PRODUCT);
    assert_err_contains(build_one(gms1(15, 1757), &two), "product id block");
}

#[test]
fn removed_slots_everywhere_a_pointer_list_has_them() {
    // Extension list [removed, extension]; the extension's file list [removed,
    // file], whose function list is [removed, function] with no arguments, and
    // option list [removed, option]. The product ids are one per slot: two.
    let mut e = entry(Some(2), true);
    let mut f = function();
    f.args.clear();
    let mut inc = include();
    inc.functions = vec![None, Some(f)];
    e.includes = vec![None, Some(inc)];
    e.options = vec![None, Some(option())];
    let v = Extn {
        extensions: vec![None, Some(e)],
        product_id_data: vec![PRODUCT, [0x55; 16]],
    };
    // +0 count 2, +4 null, +8 pointer to the extension; +12 the extension (24
    // bytes: strings, files at +36, options at +100); +36 file list (count,
    // null, pointer: 12) -> file object at +48; +48 the file (16) and its
    // function list (count 2, null, pointer: 12) -> function at +76; +76 the
    // function (20) and its empty argument list (4) -> +100; +100 option list
    // (12) -> option at +112 (12) -> +124; then two product ids.
    let golden = G::new()
        .u32(2)
        .u32(0)
        .u32(BASE + 12)
        .sp(0)
        .sp(1)
        .sp(2)
        .sp(3)
        .u32(BASE + 36)
        .u32(BASE + 100)
        .u32(2)
        .u32(0)
        .u32(BASE + 48)
        .sp(4)
        .sp(5)
        .sp(6)
        .u32(1)
        .u32(2)
        .u32(0)
        .u32(BASE + 76)
        .sp(7)
        .u32(1)
        .u32(2)
        .u32(2)
        .sp(8)
        .u32(0)
        .u32(2)
        .u32(0)
        .u32(BASE + 112)
        .sp(0)
        .sp(1)
        .u32(1)
        .raw(&PRODUCT)
        .raw(&[0x55; 16])
        .0;
    assert_eq!(golden.len(), 124 + 32);
    check(gms2(2023, 4, 0, 0), &v, &golden);
}

#[test]
fn an_empty_extension_list() {
    // The local GameMaker Studio 1 files without extensions: just a count.
    let v = Extn {
        extensions: vec![],
        product_id_data: vec![],
    };
    check(gms1(15, 466), &v, &G::new().u32(0).0);
    check(gms2(2023, 4, 0, 0), &v, &G::new().u32(0).0);
}

#[test]
fn layout_pieces_that_do_not_exist_in_a_version_are_refused() {
    // A version string before 2023.4.
    assert_err_contains(
        build_one(gms2(2022, 6, 0, 0), &extn(entry(Some(2), true))),
        "version string",
    );
    // Options before 2022.6.
    assert_err_contains(
        build_one(gms2(2, 3, 0, 0), &extn(entry(None, true))),
        "options",
    );
    // One product id per slot in GameMaker 2.
    let mut v = extn(entry(Some(2), true));
    v.product_id_data.clear();
    assert_err_contains(build_one(gms2(2023, 4, 0, 0), &v), "product id block");
}

#[test]
fn unknown_tags_and_misplaced_pointers_are_refused() {
    let v = gms2(2023, 4, 0, 0);
    let good = {
        let file = build_one(v, &extn(entry(Some(2), true))).unwrap();
        content(&file, b"EXTN")
    };
    // Function return type 9 (UndertaleExtensionVarType has 1 and 2): the word
    // after the function's kind, at +64 + 12.
    let mut bad = good.clone();
    bad[76..80].copy_from_slice(&9u32.to_le_bytes());
    let file = raw_form(&[(*b"EXTN", bad)]);
    assert_err_contains(parse::<Extn>(&file, v), "variable type 9");
    // Include kind 9 (UndertaleExtensionKind has 1 to 5): at +40 + 12.
    let mut bad = good.clone();
    bad[52..56].copy_from_slice(&9u32.to_le_bytes());
    let file = raw_form(&[(*b"EXTN", bad)]);
    assert_err_contains(parse::<Extn>(&file, v), "extension kind 9");
    // Option kind 7 (OptionKind has 0 to 2): at +104 + 8.
    let mut bad = good.clone();
    bad[112..116].copy_from_slice(&7u32.to_le_bytes());
    let file = raw_form(&[(*b"EXTN", bad)]);
    assert_err_contains(parse::<Extn>(&file, v), "option kind 7");
    // The option list pointer must be where the files end.
    let mut bad = good.clone();
    bad[28..32].copy_from_slice(&(BASE + 100).to_le_bytes());
    let file = raw_form(&[(*b"EXTN", bad)]);
    assert_err_contains(parse::<Extn>(&file, v), "option list pointer");
    // Leftover bytes that are not padding.
    let mut bad = good;
    bad.push(1);
    let file = raw_form(&[(*b"EXTN", bad)]);
    assert_err_contains(parse::<Extn>(&file, v), "not alignment padding");
}
