use super::*;
use datawin::chunks::code::{CodeEntry, CodeHeader};
use datawin::StringRef;

fn words(ws: &[u32]) -> Vec<u8> {
    ws.iter().flat_map(|w| w.to_le_bytes()).collect()
}

fn entry(offset: u32, body: CodeBody) -> CodeEntry {
    CodeEntry {
        name: StringRef(0),
        header: Some(CodeHeader {
            locals_count: 0,
            args_count: 0,
            weird_local_flag: false,
            offset,
        }),
        body,
    }
}

fn at(entry: u32, offset: u32) -> CodeRef {
    CodeRef { entry, offset }
}

/// `b +delta_words` (a branch is in 4-byte units, relative to itself).
fn branch(delta_words: u32) -> u32 {
    0xB600_0000 | delta_words
}

#[test]
fn root_entry_is_its_whole_blob() {
    let code = Code {
        entries: Some(vec![entry(0, CodeBody::Root(words(&[0, 0, 0])))]),
    };
    let ec = entry_code(&code, 0).unwrap();
    assert_eq!(ec.bytes.len(), 12);
    assert_eq!(ec.base, at(0, 0));
}

#[test]
fn child_entry_ends_where_the_skipping_branch_lands() {
    // w0 filler; w1 `b` over the body (target = offset 4 + 12 = 16); w2..w3 body;
    // w4 the parent's code after the body.
    let blob = words(&[0, branch(3), 0x11, 0x22, 0x33]);
    let code = Code {
        entries: Some(vec![
            entry(0, CodeBody::Root(blob)),
            entry(8, CodeBody::Child),
        ]),
    };
    let ec = entry_code(&code, 1).unwrap();
    assert_eq!(ec.bytes, words(&[0x11, 0x22]));
    assert_eq!(ec.base, at(0, 8));
    assert_eq!(code_ref_at(ec.base, 4), at(0, 12));
}

#[test]
fn child_entry_without_a_skipping_branch_is_refused() {
    // The word before the body is an `exit`, not a `b`.
    let blob = words(&[0, 0x9D00_0000, 0x11, 0x22, 0x33]);
    let code = Code {
        entries: Some(vec![
            entry(0, CodeBody::Root(blob)),
            entry(8, CodeBody::Child),
        ]),
    };
    let err = entry_code(&code, 1).unwrap_err();
    assert!(err.contains("not preceded by a `b` instruction"), "{err}");
}

#[test]
fn child_branch_target_outside_the_blob_is_refused() {
    let blob = words(&[0, branch(30), 0x11, 0x22, 0x33]);
    let code = Code {
        entries: Some(vec![
            entry(0, CodeBody::Root(blob)),
            entry(8, CodeBody::Child),
        ]),
    };
    let err = entry_code(&code, 1).unwrap_err();
    assert!(err.contains("outside"), "{err}");
}
