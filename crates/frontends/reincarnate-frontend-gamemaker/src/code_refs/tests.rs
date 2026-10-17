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

/// Root A (16 bytes) then root B (8 bytes); the chain operand word of an
/// instruction is at +4 and holds the distance to the next one.
fn chain_code(a1: u32, a2: u32, b1: u32) -> Code {
    Code {
        entries: Some(vec![
            entry(0, CodeBody::Root(words(&[0, a1, 0, a2]))),
            entry(0, CodeBody::Root(words(&[0, b1]))),
        ]),
    }
}

#[test]
fn chain_continues_into_the_next_root_blob() {
    // A@0 -> +8 -> A@8 -> +8 -> address 16 = B@0.
    let code = chain_code(8, 8, 0);
    let space = CodeSpace::new(&code).unwrap();
    let chain = space.chain(at(0, 0), 3).unwrap();
    assert_eq!(chain, vec![at(0, 0), at(0, 8), at(1, 0)]);
}

#[test]
fn chain_distance_keeps_only_the_low_27_bits() {
    // The high bits of the operand word are the reference type, not distance.
    let code = chain_code(0x8000_0008, 0xF800_0008, 0);
    let space = CodeSpace::new(&code).unwrap();
    assert_eq!(
        space.chain(at(0, 0), 3).unwrap(),
        vec![at(0, 0), at(0, 8), at(1, 0)]
    );
}

#[test]
fn chain_ending_early_is_refused() {
    let code = chain_code(8, 0, 0);
    let space = CodeSpace::new(&code).unwrap();
    let err = space.chain(at(0, 0), 3).unwrap_err();
    assert!(err.contains("2 of 3"), "{err}");
}

#[test]
fn chain_leaving_the_code_is_refused() {
    let code = chain_code(8, 0x100, 0);
    let space = CodeSpace::new(&code).unwrap();
    let err = space.chain(at(0, 0), 3).unwrap_err();
    assert!(err.contains("outside the CODE bytes"), "{err}");
}

#[test]
fn single_occurrence_chain_reads_no_operand() {
    let code = chain_code(0, 0, 0);
    let space = CodeSpace::new(&code).unwrap();
    assert_eq!(space.chain(at(1, 0), 1).unwrap(), vec![at(1, 0)]);
}

#[test]
fn empty_root_blobs_take_no_address_space() {
    // A (8 bytes), an empty root, then B: A@0 -> +8 lands on B@0.
    let code = Code {
        entries: Some(vec![
            entry(0, CodeBody::Root(words(&[0, 8]))),
            entry(0, CodeBody::Root(Vec::new())),
            entry(0, CodeBody::Root(words(&[0, 0]))),
        ]),
    };
    let space = CodeSpace::new(&code).unwrap();
    assert_eq!(space.chain(at(0, 0), 2).unwrap(), vec![at(0, 0), at(2, 0)]);
}

#[test]
fn bytecode_14_entries_have_no_address_space() {
    let code = Code {
        entries: Some(vec![CodeEntry {
            name: StringRef(0),
            header: None,
            body: CodeBody::Root(words(&[0, 0])),
        }]),
    };
    assert!(CodeSpace::new(&code).is_err());
}
