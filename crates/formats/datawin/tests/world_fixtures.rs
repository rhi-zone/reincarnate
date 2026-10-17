//! Hand-built fixtures for the OBJT, ROOM and UILR chunks.
//!
//! Every golden below is written word by word from the layout UndertaleModTool
//! (commit f43e12c445c37d50dc6244caa12ccab232983f3f) writes, with the source lines
//! cited next to it; none of it is produced by this crate's serializer. A golden is a
//! list of [`G`] items: literal words, string references (resolved against the STRG
//! chunk every fixture file starts with), and pointers to chunk-relative offsets
//! (resolved against the chunk's absolute position).

use datawin::chunk::{ChunkData, ChunkSlice};
use datawin::chunks::objt::{Action, EventEntry, ObjectEntry, Objt, PhysicsShape, PhysicsVertex};
use datawin::chunks::strg::Strg;
use datawin::context::ParseCx;
use datawin::version::{Branch, BytecodeVersion, FormatVersion, RuntimeVersion};
use datawin::writer::{assemble_form, FormWriter, OutputChunk};
use datawin::{ChunkIndex, Error, StringRef};

// ---------------------------------------------------------------------------
// Harness
// ---------------------------------------------------------------------------

/// One 4-byte word (or byte) of a golden chunk.
#[derive(Clone, Copy, Debug)]
enum G {
    /// A literal u32.
    W(u32),
    /// A literal i32.
    I(i32),
    /// A literal f32.
    F(f32),
    /// A pointer to the character data of STRG entry `n`.
    S(u32),
    /// A pointer to the chunk-relative byte offset `n`.
    P(u32),
    /// A literal byte.
    B(u8),
}

fn ver(
    bytecode: u8,
    major: u32,
    minor: u32,
    release: u32,
    build: u32,
    branch: Branch,
) -> FormatVersion {
    FormatVersion::new(
        BytecodeVersion(bytecode),
        RuntimeVersion::new(major, minor, release, build),
        branch,
    )
}

/// Studio 1 (bytecode 15, runtime 1.0.0.1539).
fn v_gms1() -> FormatVersion {
    ver(15, 1, 0, 0, 1539, Branch::Pre2022)
}

/// GameMaker version `major.minor.release.build` on bytecode 17, non-LTS.
fn v17(major: u32, minor: u32, release: u32, build: u32) -> FormatVersion {
    ver(17, major, minor, release, build, Branch::Post2022)
}

const STRING_NAMES: [&str; 12] = [
    "obj0", "act", "room0", "caption", "layer0", "effect", "prop", "value", "text", "inst", "bg",
    "spr",
];
const S_OBJ: u32 = 0;
const S_ACT: u32 = 1;
const S_ROOM: u32 = 2;
const S_CAPTION: u32 = 3;
const S_LAYER: u32 = 4;
const S_EFFECT: u32 = 5;
const S_PROP: u32 = 6;
const S_VALUE: u32 = 7;
const S_TEXT: u32 = 8;
const S_INST: u32 = 9;

fn strings() -> Strg {
    let mut s = Strg::new();
    for n in STRING_NAMES {
        s.push(n);
    }
    s
}

fn sr(n: u32) -> StringRef {
    StringRef(n)
}

/// The STRG chunk content and the absolute position of the chunk after it.
fn strg_prefix() -> (Vec<u8>, usize) {
    let mut w = FormWriter::new(v_gms1(), 1);
    w.push(&strings()).unwrap();
    let file = w.finish().unwrap();
    let content = file[16..].to_vec();
    // FORM header (8) + STRG header (8) + content, then the next chunk's header (8).
    let base = 8 + 8 + content.len() + 8;
    (content, base)
}

fn word(v: u32) -> [u8; 4] {
    v.to_le_bytes()
}

/// Render a golden chunk for a chunk starting at absolute offset `base` in a file
/// whose string pointers are `str_addr`.
fn render(items: &[G], base: usize, str_addr: &dyn Fn(u32) -> u32) -> Vec<u8> {
    let mut out = Vec::new();
    for it in items {
        match *it {
            G::W(v) => out.extend(word(v)),
            G::I(v) => out.extend(v.to_le_bytes()),
            G::F(v) => out.extend(v.to_le_bytes()),
            G::S(n) => out.extend(word(str_addr(n))),
            G::P(off) => out.extend(word(base as u32 + off)),
            G::B(b) => out.push(b),
        }
    }
    out
}

/// A file made of the STRG chunk and `magic` with the golden content.
struct Golden {
    file: Vec<u8>,
    bytes: Vec<u8>,
    slice: ChunkSlice,
}

fn golden(magic: &[u8; 4], items: &[G]) -> Golden {
    let (strg, base) = strg_prefix();
    // String addresses come from a probe file made only of STRG.
    let probe = assemble_form(&[OutputChunk {
        magic: *b"STRG",
        data: strg.clone(),
    }])
    .unwrap();
    let index = ChunkIndex::parse(&probe).unwrap();
    let cx = ParseCx::new(&probe, &index, v_gms1());
    let addr = |n: u32| cx.string_address(StringRef(n)).unwrap();
    let bytes = render(items, base, &addr);
    let file = assemble_form(&[
        OutputChunk {
            magic: *b"STRG",
            data: strg,
        },
        OutputChunk {
            magic: *magic,
            data: bytes.clone(),
        },
    ])
    .unwrap();
    let slice = ChunkSlice {
        start: base,
        end: base + bytes.len(),
    };
    Golden { file, bytes, slice }
}

fn parse_file<T: ChunkData>(
    file: &[u8],
    slice: ChunkSlice,
    v: FormatVersion,
) -> datawin::Result<T> {
    let index = ChunkIndex::parse(file)?;
    let cx = ParseCx::new(file, &index, v);
    T::parse(&cx, slice)
}

/// Parse the golden `items` as chunk `T` under version `v`.
fn parse_golden<T: ChunkData>(v: FormatVersion, items: &[G]) -> datawin::Result<T> {
    let g = golden(&T::MAGIC, items);
    parse_file(&g.file, g.slice, v)
}

/// Serialize `value` into a file (STRG first, no chunk alignment) and return the
/// chunk content.
fn serialize<T: ChunkData>(v: FormatVersion, value: &T) -> datawin::Result<Vec<u8>> {
    let mut w = FormWriter::new(v, 1);
    w.push(&strings())?;
    w.push(value)?;
    let file = w.finish()?;
    let index = ChunkIndex::parse(&file)?;
    let e = index.find(&T::MAGIC).expect("chunk was written");
    Ok(file[e.data_offset()..e.data_offset() + e.size].to_vec())
}

/// The core fixture check: serializing `value` under `v` gives exactly the golden
/// bytes, and parsing them gives `value` back.
fn check<T: ChunkData + PartialEq + std::fmt::Debug>(v: FormatVersion, value: &T, items: &[G]) {
    let g = golden(&T::MAGIC, items);
    let got = serialize(v, value).unwrap();
    assert_eq!(
        got, g.bytes,
        "serialized bytes differ from the golden (version {v:?})"
    );
    let parsed: T = parse_file(&g.file, g.slice, v).unwrap();
    assert_eq!(&parsed, value, "parsed golden differs from the value");
}

fn assert_parse_err<T: ChunkData + std::fmt::Debug>(v: FormatVersion, items: &[G], needle: &str) {
    match parse_golden::<T>(v, items) {
        Err(e) => {
            let text = e.to_string();
            assert!(
                text.contains(needle),
                "error {text:?} does not mention {needle:?}"
            );
        }
        Ok(x) => panic!("expected an error mentioning {needle:?}, parsed {x:?}"),
    }
}

fn assert_unsupported<T: ChunkData + std::fmt::Debug>(v: FormatVersion, items: &[G], needle: &str) {
    match parse_golden::<T>(v, items) {
        Err(Error::Unsupported { message, .. }) => {
            assert!(
                message.contains(needle),
                "Unsupported message {message:?} does not mention {needle:?}"
            );
        }
        other => panic!("expected Unsupported mentioning {needle:?}, got {other:?}"),
    }
}

/// Run the chunk's version probes on the golden and return the resulting version.
fn detect<T: ChunkData>(v: FormatVersion, items: &[G]) -> FormatVersion {
    let g = golden(&T::MAGIC, items);
    let index = ChunkIndex::parse(&g.file).unwrap();
    let cx = ParseCx::new(&g.file, &index, v);
    T::detect_version(&cx, g.slice).unwrap();
    cx.version()
}

fn runtime(v: FormatVersion) -> (u32, u32, u32, u32) {
    (
        v.runtime.major,
        v.runtime.minor,
        v.runtime.release,
        v.runtime.build,
    )
}

// ---------------------------------------------------------------------------
// OBJT
// ---------------------------------------------------------------------------

/// The words of one object starting at chunk-relative offset `start`
/// (UndertaleGameObject.cs:177-216 for the fixed part, :555-563 for an event,
/// :633-649 for an action, UndertaleLists.cs:422-490 for the lists).
///
/// `managed` is the extra word after `Visible` (UndertaleGameObject.cs:182-183).
fn object_words(start: u32, managed: Option<u32>) -> Vec<G> {
    let m = u32::from(managed.is_some()) * 4;
    // Fixed part: 20 words (+1 managed) and then the 2 vertices.
    // name 0, sprite 4, visible 8, [managed], solid 12, depth 16, persistent 20,
    // parent 24, mask 28, physics 32, sensor 36, shape 40, density 44, restitution 48,
    // group 52, linear 56, angular 60, vertex count 64, friction 68, awake 72,
    // kinematic 76, vertices 80..96; events list at 96.
    let events_list = start + m + 96;
    let inner0 = events_list + 12; // count + 2 pointers
    let event0 = inner0 + 8; // count + 1 pointer
    let actions = event0 + 4; // after the subtype
    let action0 = actions + 8; // count + 1 pointer
    let inner1 = action0 + 56; // 14 words
    let mut v = vec![G::S(S_OBJ), G::I(5), G::W(1)];
    if let Some(x) = managed {
        v.push(G::W(x));
    }
    v.extend([
        G::W(0),    // solid
        G::I(-10),  // depth
        G::W(1),    // persistent
        G::I(-100), // parent: none
        G::I(-1),   // mask
        G::W(1),    // uses physics
        G::W(0),    // sensor
        G::W(2),    // shape: custom
        G::F(0.5),  // density
        G::F(0.1),  // restitution
        G::W(3),    // group
        G::F(0.25), // linear damping
        G::F(0.75), // angular damping
        G::W(2),    // vertex count
        G::F(0.2),  // friction
        G::W(1),    // awake
        G::W(0),    // kinematic
        G::F(1.0),
        G::F(2.0),
        G::F(3.0),
        G::F(4.0),
        // events: two event types
        G::W(2),
        G::P(inner0),
        G::P(inner1),
        // type 0: one event
        G::W(1),
        G::P(event0),
        // event: subtype 7, one action
        G::W(7),
        G::W(1),
        G::P(action0),
        // action (14 words)
        G::W(1),   // lib id
        G::W(603), // id
        G::W(7),   // kind
        G::W(0),   // use relative
        G::W(0),   // is question
        G::W(1),   // use apply to
        G::W(2),   // exe type
        G::S(S_ACT),
        G::I(4),  // code id
        G::W(1),  // argument count
        G::I(-1), // who
        G::W(0),  // relative
        G::W(0),  // is not
        G::W(0),  // unknown always zero
        // type 1: no events
        G::W(0),
    ]);
    let _ = actions;
    v
}

fn the_object(managed: Option<bool>) -> ObjectEntry {
    ObjectEntry {
        name: sr(S_OBJ),
        sprite_index: 5,
        visible: true,
        managed,
        solid: false,
        depth: -10,
        persistent: true,
        parent_index: -100,
        mask_index: -1,
        physics_enabled: true,
        physics_sensor: false,
        physics_shape: PhysicsShape::Custom,
        physics_density: 0.5,
        physics_restitution: 0.1,
        physics_group: 3,
        physics_linear_damping: 0.25,
        physics_angular_damping: 0.75,
        physics_vertices: vec![
            PhysicsVertex { x: 1.0, y: 2.0 },
            PhysicsVertex { x: 3.0, y: 4.0 },
        ],
        physics_friction: 0.2,
        physics_awake: true,
        physics_kinematic: false,
        events: vec![
            vec![EventEntry {
                subtype: 7,
                actions: vec![Action {
                    lib_id: 1,
                    action_id: 603,
                    action_kind: 7,
                    has_relative: false,
                    is_question: false,
                    applies_to: true,
                    exec_type: 2,
                    func_name: Some(sr(S_ACT)),
                    code_id: 4,
                    arg_count: 1,
                    who: -1,
                    relative: false,
                    is_not: false,
                    unknown_always_zero: 0,
                }],
            }],
            vec![],
        ],
    }
}

/// A chunk of one object: count, one pointer, the object at offset 8.
fn objt_one(managed: Option<u32>) -> Vec<G> {
    let mut v = vec![G::W(1), G::P(8)];
    v.extend(object_words(8, managed));
    v
}

#[test]
fn objt_studio1_bytecode15() {
    // No bytecode-specific or Studio 1-specific branch exists in OBJT
    // (UndertaleGameObject.cs:177-263 branches only on the 2022.5 / 2026.1 versions).
    let objt = Objt {
        objects: vec![Some(the_object(None))],
    };
    check(v_gms1(), &objt, &objt_one(None));
}

#[test]
fn objt_bytecode14_has_the_same_layout() {
    let objt = Objt {
        objects: vec![Some(the_object(None))],
    };
    check(
        ver(14, 1, 0, 0, 200, Branch::Pre2022),
        &objt,
        &objt_one(None),
    );
}

#[test]
fn objt_bytecode16_has_the_same_layout() {
    let objt = Objt {
        objects: vec![Some(the_object(None))],
    };
    check(
        ver(16, 1, 0, 0, 1539, Branch::Pre2022),
        &objt,
        &objt_one(None),
    );
}

#[test]
fn objt_gms2_before_2022_5_has_no_managed_field() {
    let objt = Objt {
        objects: vec![Some(the_object(None))],
    };
    check(v17(2, 3, 0, 0), &objt, &objt_one(None));
    check(v17(2022, 4, 0, 0), &objt, &objt_one(None));
}

#[test]
fn objt_2022_5_has_the_managed_field() {
    for managed in [false, true] {
        let objt = Objt {
            objects: vec![Some(the_object(Some(managed)))],
        };
        // UndertaleGameObject.cs:182-183: written when >= 2022.5 and < 2026.1.
        check(
            v17(2022, 5, 0, 0),
            &objt,
            &objt_one(Some(u32::from(managed))),
        );
        check(
            v17(2024, 13, 0, 0),
            &objt,
            &objt_one(Some(u32::from(managed))),
        );
    }
}

#[test]
fn objt_2026_1_drops_the_managed_field_again() {
    let objt = Objt {
        objects: vec![Some(the_object(None))],
    };
    check(v17(2026, 1, 0, 0), &objt, &objt_one(None));
}

#[test]
fn objt_null_slots_are_none() {
    // UndertalePointerList: a null pointer writes no object (UndertaleLists.cs:460-464).
    // Chunk: count 3, pointers 0, P(16), 0, the object at 16.
    let mut items = vec![G::W(3), G::W(0), G::P(16), G::W(0)];
    items.extend(object_words(16, Some(1)));
    let objt = Objt {
        objects: vec![None, Some(the_object(Some(true))), None],
    };
    check(v17(2024, 11, 0, 0), &objt, &items);
}

#[test]
fn objt_empty_chunk_is_an_empty_list() {
    check(v_gms1(), &Objt { objects: vec![] }, &[G::W(0)]);
}

#[test]
fn objt_two_objects_are_laid_out_back_to_back() {
    // The second object starts where the first ends (UndertaleLists.cs:452-485).
    let first = object_words(12, None);
    let first_len = first.len() as u32 * 4;
    let mut items = vec![G::W(2), G::P(12), G::P(12 + first_len)];
    items.extend(first);
    items.extend(object_words(12 + first_len, None));
    let objt = Objt {
        objects: vec![Some(the_object(None)), Some(the_object(None))],
    };
    check(v_gms1(), &objt, &items);
}

#[test]
fn objt_refuses_what_umt_refuses() {
    let v = v_gms1();
    let base = objt_one(None);
    // A boolean that is neither 0 nor 1 (UndertaleIO.cs:366-375): `visible` is word 4.
    let mut bad = base.clone();
    bad[2 + 2] = G::W(2);
    assert_parse_err::<Objt>(v, &bad, "boolean");
    // Parent id below -1 other than -100 (UndertaleGameObject.cs:237-238): word 8.
    let mut bad = base.clone();
    bad[2 + 6] = G::I(-5);
    assert_parse_err::<Objt>(v, &bad, "invalid parent -5");
    // Resource id below -1 (UndertaleIO.cs:105-106): sprite id is word 3.
    let mut bad = base.clone();
    bad[2 + 1] = G::I(-2);
    assert_parse_err::<Objt>(v, &bad, "resource id -2");
    // Collision shape that is not a CollisionShapeFlags member: word 12.
    let mut bad = base.clone();
    bad[2 + 10] = G::W(9);
    assert_parse_err::<Objt>(v, &bad, "PhysicsShape");
    // The first object must start right after the pointers.
    let mut bad = base.clone();
    bad[1] = G::P(12);
    assert_parse_err::<Objt>(v, &bad, "does not point at the next object");
}

#[test]
fn objt_refuses_null_pointers_in_nested_lists() {
    // The inner event list pointer of type 0 is word index 2 + 22 + 1 (see `object_words`).
    let mut bad = objt_one(None);
    let at = 2 + 24 + 1;
    assert!(
        matches!(bad[at], G::P(_)),
        "fixture index is off: {:?}",
        bad[at]
    );
    bad[at] = G::W(0);
    assert_unsupported::<Objt>(v_gms1(), &bad, "null pointer");
}

#[test]
fn objt_refuses_trailing_garbage() {
    let mut items = objt_one(None);
    items.push(G::W(0xdead));
    assert_parse_err::<Objt>(v_gms1(), &items, "after the last object");
}

#[test]
fn objt_serialize_checks_version_gating() {
    let with = Objt {
        objects: vec![Some(the_object(Some(true)))],
    };
    let without = Objt {
        objects: vec![Some(the_object(None))],
    };
    assert!(serialize(v_gms1(), &with).is_err());
    assert!(serialize(v17(2022, 5, 0, 0), &without).is_err());
    assert!(serialize(v17(2026, 1, 0, 0), &with).is_err());
    let mut bad = the_object(None);
    bad.parent_index = -7;
    assert!(serialize(
        v_gms1(),
        &Objt {
            objects: vec![Some(bad)]
        }
    )
    .is_err());
    let mut bad = the_object(None);
    bad.sprite_index = -2;
    assert!(serialize(
        v_gms1(),
        &Objt {
            objects: vec![Some(bad)]
        }
    )
    .is_err());
}

#[test]
fn objt_keeps_parent_minus_one() {
    // UMT reads -1 as "no parent" but writes -100 (UndertaleGameObject.cs:188-195); a
    // real file (bounty) stores -1, which must survive.
    let mut o = the_object(None);
    o.parent_index = -1;
    let mut items = objt_one(None);
    items[2 + 6] = G::I(-1);
    check(
        v_gms1(),
        &Objt {
            objects: vec![Some(o)],
        },
        &items,
    );
}

/// An object with 15 empty event lists, as 2.3+ files have: the shape
/// `CheckForManagedField` recognises (UndertaleChunks.cs:1299-1304).
fn fifteen_event_lists(managed: Option<u32>) -> Vec<G> {
    let m = u32::from(managed.is_some()) * 4;
    let mut v = vec![G::W(1), G::P(8)];
    v.extend([G::S(S_OBJ), G::I(-1), G::W(1)]);
    if let Some(x) = managed {
        v.push(G::W(x));
    }
    v.extend([
        G::W(0),
        G::I(0),
        G::W(0),
        G::I(-100),
        G::I(-1),
        G::W(0),
        G::W(0),
        G::W(0),
        G::F(0.5),
        G::F(0.1),
        G::W(0),
        G::F(0.1),
        G::F(0.1),
        G::W(0), // vertex count
        G::F(0.2),
        G::W(0),
        G::W(0),
    ]);
    // 20 fixed words (+ managed) after the object start at 8, then the events list.
    let events = 8 + 80 + m;
    v.push(G::W(15));
    for i in 0..15 {
        v.push(G::P(events + 4 + 60 + 4 * i));
    }
    for _ in 0..15 {
        v.push(G::W(0));
    }
    v
}

#[test]
fn objt_probe_detects_the_managed_field() {
    // 2.3 with a managed word: the events count is not where the probe expects it, so
    // the field is "probably present" and the version becomes 2022.5
    // (UndertaleChunks.cs:1291-1312).
    let v = detect::<Objt>(v17(2, 3, 0, 0), &fifteen_event_lists(Some(0)));
    assert_eq!(runtime(v), (2022, 5, 0, 0));
    // 2.3 without it: the 15 event lists line up, nothing changes.
    let v = detect::<Objt>(v17(2, 3, 0, 0), &fifteen_event_lists(None));
    assert_eq!(runtime(v), (2, 3, 0, 0));
}

#[test]
fn objt_probe_is_skipped_between_2022_5_and_2024_13() {
    // UndertaleChunks.cs:1276-1280: the check is skipped, so the version stays.
    let v = detect::<Objt>(v17(2023, 2, 0, 0), &fifteen_event_lists(Some(0)));
    assert_eq!(runtime(v), (2023, 2, 0, 0));
    // Before 2.3 it is skipped as well.
    let v = detect::<Objt>(
        ver(16, 2, 0, 0, 0, Branch::Pre2022),
        &fifteen_event_lists(None),
    );
    assert_eq!(runtime(v), (2, 0, 0, 0));
}

#[test]
fn objt_probe_detects_2026_1() {
    // >= 2024.13 and no managed field: 2026.1 (UndertaleChunks.cs:1315-1318).
    let v = detect::<Objt>(v17(2024, 13, 0, 0), &fifteen_event_lists(None));
    assert_eq!(runtime(v), (2026, 1, 0, 0));
    // With the managed field it stays 2024.13.
    let v = detect::<Objt>(v17(2024, 13, 0, 0), &fifteen_event_lists(Some(1)));
    assert_eq!(runtime(v), (2024, 13, 0, 0));
    // No objects at all: "assumes not present until shown otherwise", so 2026.1.
    let v = detect::<Objt>(v17(2024, 13, 0, 0), &[G::W(0)]);
    assert_eq!(runtime(v), (2026, 1, 0, 0));
    // But not on an older version, where an empty list shows nothing.
    let v = detect::<Objt>(v17(2, 3, 0, 0), &[G::W(0)]);
    assert_eq!(runtime(v), (2, 3, 0, 0));
}

#[test]
fn objt_null_pointer_means_2024_11() {
    // UndertaleLists.cs:606-612: a null slot in a GMS2 file raises to 2024.11.
    let mut items = vec![G::W(2), G::W(0), G::P(12)];
    items.extend(object_words(12, Some(0)));
    let v = detect::<Objt>(v17(2023, 2, 0, 0), &items);
    assert_eq!(runtime(v), (2024, 11, 0, 0));
    // Not in a Studio 1 file (there UMT only warns).
    let mut studio1 = vec![G::W(2), G::W(0), G::P(12)];
    studio1.extend(object_words(12, None));
    let v = detect::<Objt>(v_gms1(), &studio1);
    assert_eq!(runtime(v), (1, 0, 0, 1539));
    // Not when already newer.
    let v = detect::<Objt>(v17(2024, 13, 0, 0), &items);
    assert_eq!(runtime(v).0, 2024);
    assert!(v.runtime >= RuntimeVersion::new(2024, 13, 0, 0));
}

#[test]
fn list_counts_that_exceed_the_file_are_refused() {
    // A pointer-list count no file could hold must be an error, not an allocation.
    let items = [G::W(0xFFFF_FFF0)];
    assert_parse_err::<Objt>(v_gms1(), &items, "exceeds the");
    assert_parse_err::<datawin::chunks::room::Room>(v_gms1(), &items, "exceeds the");
    assert_parse_err::<datawin::chunks::uilr::Uilr>(v17(2024, 13, 0, 0), &items, "exceeds the");
}

#[path = "world_fixtures/room.rs"]
mod room;
#[path = "world_fixtures/uilr.rs"]
mod uilr;
