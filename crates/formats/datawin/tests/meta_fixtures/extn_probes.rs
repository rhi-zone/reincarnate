//! EXTN version probes: `CheckFor2022_6` and `CheckFor2023_4`
//! (`UndertaleChunks.cs:244-351`), and the removed-slot probe of the pointer
//! lists (`UndertaleLists.cs:601-619`).
//!
//! The probes compare chunk-internal pointers with string pointers and with the
//! end of the chunk, so the forms here put EXTN first, a stand-in chunk after it
//! (EXTN then carries its alignment padding, as in every real file) and STRG
//! last, as in real data files.

use crate::support::*;
use datawin::chunks::extn::{
    ExtArgType, ExtEntry, ExtFunction, ExtInclude, ExtKind, ExtOption, ExtOptionKind, Extn,
};
use datawin::writer::FormWriter;
use datawin::{FormatVersion, RuntimeVersion};

fn entry(version: Option<u32>, with_options: bool, name: u32) -> ExtEntry {
    ExtEntry {
        folder_name: s(0),
        name: s(name),
        version: version.map(s),
        class_name: s(3),
        includes: vec![Some(ExtInclude {
            filename: s(4),
            final_fn: s(5),
            init_fn: s(6),
            kind: ExtKind::Dll,
            functions: vec![Some(ExtFunction {
                name: s(7),
                id: 1,
                kind: 2,
                return_type: ExtArgType::Real,
                external_name: s(8),
                args: vec![ExtArgType::String],
            })],
        })],
        options: if with_options {
            vec![Some(ExtOption {
                name: s(0),
                value: s(1),
                kind: ExtOptionKind::Number,
            })]
        } else {
            vec![]
        },
    }
}

fn extn(entries: usize, version: Option<u32>, with_options: bool) -> Extn {
    Extn {
        extensions: (0..entries)
            .map(|i| Some(entry(version, with_options, 1 + i as u32)))
            .collect(),
        product_id_data: vec![[7; 16]; entries],
    }
}

/// EXTN, a stand-in chunk, STRG; `shift` puts an empty chunk in front so EXTN's
/// content starts 8 bytes past a multiple of 16 instead of on one.
fn form(layout: FormatVersion, value: &Extn, shift: bool) -> Vec<u8> {
    let mut w = FormWriter::new(layout, 16);
    if shift {
        w.push(&Pad(0)).unwrap();
    }
    w.push(value).unwrap();
    w.push(&FakeList::<ROOM>::all(0)).unwrap();
    w.push(&strg9()).unwrap();
    w.finish().unwrap()
}

fn runtime(v: FormatVersion) -> RuntimeVersion {
    v.runtime
}

#[test]
fn probe_2022_6_recognises_the_option_list_shape() {
    let from = gms2(2, 3, 0, 0);
    let layout = gms2(2022, 6, 0, 0);
    for shift in [false, true] {
        for (entries, options) in [(1, true), (1, false), (2, true), (2, false)] {
            // One extension: after the last option (or the empty option list) come
            // the GUID block and the alignment to the chunk end; two: the end of
            // the first extension is the second one's pointer.
            let file = form(layout, &extn(entries, None, options), shift);
            assert_eq!(
                runtime(detect::<Extn>(&file, from).unwrap()),
                RuntimeVersion::new(2022, 6, 0, 0),
                "{entries} extension(s), options {options}, shift {shift}"
            );
        }
    }
}

#[test]
fn probe_2022_6_leaves_older_layouts_alone() {
    let from = gms2(2, 3, 0, 0);
    // The older layout has the file list inline: its count is not the next address.
    for shift in [false, true] {
        let file = form(from, &extn(1, None, false), shift);
        assert_eq!(detect::<Extn>(&file, from).unwrap(), from);
        let file = form(from, &extn(2, None, false), shift);
        assert_eq!(detect::<Extn>(&file, from).unwrap(), from);
    }
    // No extensions: nothing to see.
    let none = Extn {
        extensions: vec![],
        product_id_data: vec![],
    };
    assert_eq!(
        detect::<Extn>(&form(from, &none, false), from).unwrap(),
        from
    );
}

#[test]
fn probe_2022_6_needs_the_chunk_padding_to_find_the_end() {
    // As the last chunk there is no padding, so the aligned GUID block overshoots
    // the chunk end, the probe says "not 2022.6", and the chunk then does not
    // parse as the older layout: a loud error, as in UndertaleModTool's
    // object-counting pass.
    let from = gms2(2, 3, 0, 0);
    let file = build_one(gms2(2022, 6, 0, 0), &extn(1, None, true)).unwrap();
    assert!(detect::<Extn>(&file, from).is_err());
}

#[test]
fn probe_2022_6_is_skipped_outside_2_3_to_2022_5() {
    let file = form(gms2(2022, 6, 0, 0), &extn(1, None, true), false);
    // Below GameMaker 2.3 the probe does not run, the older layout applies and the
    // 2022.6 chunk does not parse.
    assert!(detect::<Extn>(&file, gms2(2, 2, 1, 0)).is_err());
    // From 2022.6 there is nothing to find.
    let at = gms2(2022, 6, 0, 0);
    assert_eq!(detect::<Extn>(&file, at).unwrap(), at);
}

#[test]
fn probe_2023_4_compares_the_first_two_words_after_the_names() {
    let from = gms2(2022, 6, 0, 0);
    // 2023.4: the word where 2022.6 has the files pointer is the class string
    // pointer, which lies past the options pointer that follows it.
    for shift in [false, true] {
        let file = form(gms2(2023, 4, 0, 0), &extn(1, Some(2), true), shift);
        assert_eq!(
            runtime(detect::<Extn>(&file, from).unwrap()),
            RuntimeVersion::new(2023, 4, 0, 0)
        );
        // 2022.6: the files pointer precedes the options pointer.
        let file = form(gms2(2022, 6, 0, 0), &extn(1, None, true), shift);
        assert_eq!(detect::<Extn>(&file, from).unwrap(), from);
    }
    // From 2023.4 there is nothing to find.
    let file = form(gms2(2023, 4, 0, 0), &extn(1, Some(2), true), false);
    let at = gms2(2023, 4, 0, 0);
    assert_eq!(detect::<Extn>(&file, at).unwrap(), at);
    // Below 2022.6 the probe is skipped (and the 2022.6 probe fails on this
    // layout), so the older layout applies and the chunk does not parse.
    assert!(detect::<Extn>(&file, gms2(2, 3, 0, 0)).is_err());
}

#[test]
fn probes_with_no_extensions_find_nothing() {
    let none = Extn {
        extensions: vec![],
        product_id_data: vec![],
    };
    let file = form(gms2(2023, 4, 0, 0), &none, false);
    for from in [gms2(2, 3, 0, 0), gms2(2022, 6, 0, 0)] {
        assert_eq!(detect::<Extn>(&file, from).unwrap(), from);
    }
}

#[test]
fn a_removed_slot_anywhere_proves_2024_11() {
    let from = gms2(2023, 4, 0, 0);
    let expected = RuntimeVersion::new(2024, 11, 0, 0);
    let top = Extn {
        extensions: vec![None, Some(entry(Some(2), true, 1))],
        product_id_data: vec![[7; 16]; 2],
    };
    let mut files = entry(Some(2), true, 1);
    files.includes.push(None);
    let mut functions = entry(Some(2), true, 1);
    functions.includes[0].as_mut().unwrap().functions.push(None);
    let mut options = entry(Some(2), true, 1);
    options.options.push(None);
    let wrap = |e: ExtEntry| Extn {
        extensions: vec![Some(e)],
        product_id_data: vec![[7; 16]],
    };
    for value in [top, wrap(files), wrap(functions), wrap(options)] {
        let file = build_one(from, &value).unwrap();
        assert_eq!(runtime(detect::<Extn>(&file, from).unwrap()), expected);
    }
    // Nothing removed: unchanged. And not in a GameMaker Studio 1 file.
    let file = build_one(from, &wrap(entry(Some(2), true, 1))).unwrap();
    assert_eq!(detect::<Extn>(&file, from).unwrap(), from);
    let v1 = gms1(15, 1757);
    let mut e = extn(1, None, false);
    e.extensions.push(None);
    e.product_id_data.push([7; 16]);
    let file = build_one(v1, &e).unwrap();
    assert_eq!(detect::<Extn>(&file, v1).unwrap(), v1);
}
