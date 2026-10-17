//! Hand-derived fixtures for SEQN, PSEM and PSYS.
//!
//! Every golden byte sequence below is written out word by word from the
//! UndertaleModTool layout (commit f43e12c445c37d50dc6244caa12ccab232983f3f; the
//! citing lines are in `src/chunks/{seqn,psem,psys}.rs`), never produced by the
//! serializer under test. Each fixture checks both directions: the serializer
//! must emit the golden bytes for the typed value, and the parser must turn the
//! golden bytes back into the value.
//!
//! GEN8 and the other chunks are not involved: the file context is a STRG chunk
//! plus the chunk under test, and the format version is given explicitly.

use std::fmt::Debug;

use datawin::chunk::{ChunkData, ChunkSlice};
use datawin::chunks::acrv::{
    AnimationCurve, BezierHandles, CurveChannel, CurveGraphType, CurvePoint, CurveType,
};
use datawin::chunks::psem::*;
use datawin::chunks::psys::*;
use datawin::chunks::seqn::*;
use datawin::chunks::strg::Strg;
use datawin::context::ParseCx;
use datawin::cursor::Cursor;
use datawin::version::{Branch, BytecodeVersion, FormatVersion, RuntimeVersion};
use datawin::writer::{ChunkWriter, FormWriter, Target};
use datawin::{ChunkIndex, Error, StringRef};

// ---------------------------------------------------------------------------
// Harness.
// ---------------------------------------------------------------------------

fn version(bytecode: u8, major: u32, minor: u32, release: u32, build: u32) -> FormatVersion {
    let branch = if major >= 2023 {
        Branch::Post2022
    } else {
        Branch::Pre2022
    };
    FormatVersion::new(
        BytecodeVersion(bytecode),
        RuntimeVersion::new(major, minor, release, build),
        branch,
    )
}

/// A GameMaker 2+ file (bytecode 17).
fn v17(major: u32, minor: u32, release: u32, build: u32) -> FormatVersion {
    version(17, major, minor, release, build)
}

fn f(x: f32) -> u32 {
    x.to_bits()
}

fn i(x: i32) -> u32 {
    x as u32
}

fn bytes(words: &[u32]) -> Vec<u8> {
    words.iter().flat_map(|w| w.to_le_bytes()).collect()
}

/// Addresses the golden bytes may refer to.
struct Env {
    /// Absolute file offset of the chunk's first content byte.
    base: u32,
    /// Absolute address of the character data of each string.
    s: Vec<u32>,
}

impl Env {
    /// Absolute address of the byte `rel` bytes into the chunk.
    fn at(&self, rel: u32) -> u32 {
        self.base + rel
    }
}

/// A file with only a STRG chunk holding `strings`, and the address of each string.
fn strg_file(v: FormatVersion, strings: &[&str]) -> (Vec<u8>, Vec<u32>) {
    let mut fw = FormWriter::new(v, 16);
    let mut strg = Strg::new();
    for s in strings {
        strg.push(*s);
    }
    fw.push(&strg).unwrap();
    let file = fw.finish().unwrap();
    let index = ChunkIndex::parse(&file).unwrap();
    let cx = ParseCx::new(&file, &index, v);
    let addrs = (0..strings.len() as u32)
        .map(|n| cx.string_address(StringRef(n)).unwrap())
        .collect();
    (file, addrs)
}

/// `strg` followed by an optional filler chunk of `filler` bytes (to shift the
/// next chunk off its 16-byte alignment) and then the chunk `magic`.
fn with_chunk(strg: &[u8], filler: usize, magic: &[u8; 4], content: &[u8]) -> Vec<u8> {
    let mut f = strg.to_vec();
    if filler > 0 {
        f.extend_from_slice(b"FILL");
        f.extend_from_slice(&(filler as u32).to_le_bytes());
        f.extend(std::iter::repeat_n(0u8, filler));
    }
    f.extend_from_slice(magic);
    f.extend_from_slice(&(content.len() as u32).to_le_bytes());
    f.extend_from_slice(content);
    let form = (f.len() - 8) as u32;
    f[4..8].copy_from_slice(&form.to_le_bytes());
    f
}

fn chunk_base(strg: &[u8], filler: usize) -> u32 {
    (strg.len() + if filler > 0 { 8 + filler } else { 0 } + 8) as u32
}

fn slice_of(index: &ChunkIndex, magic: &[u8; 4]) -> ChunkSlice {
    let e = index.find(magic).unwrap();
    ChunkSlice {
        start: e.data_offset(),
        end: e.data_offset() + e.size,
    }
}

/// Serialize `value` as a chunk at absolute offset `base`, resolving string
/// pointers against the file's STRG chunk.
fn serialize_at<T: ChunkData>(value: &T, v: FormatVersion, cx: &ParseCx, base: usize) -> Vec<u8> {
    let mut w = ChunkWriter::new(T::MAGIC, base, v);
    value.serialize(&mut w).unwrap();
    let out = w.finish();
    let mut b = out.bytes;
    for r in &out.relocs {
        let addr = match r.target {
            Target::String(s) => cx.string_address(s).unwrap(),
            Target::Object { .. } | Target::Blob { .. } => {
                panic!("unexpected cross-chunk reference")
            }
        };
        b[r.at..r.at + 4].copy_from_slice(&addr.to_le_bytes());
    }
    b
}

/// Both directions on one fixture: serialize `value` and compare with the golden
/// bytes, parse the golden bytes and compare with `value`. `filler` shifts the
/// chunk off alignment.
fn check<T: ChunkData + PartialEq + Debug>(
    v: FormatVersion,
    strings: &[&str],
    filler: usize,
    value: &T,
    golden: impl Fn(&Env) -> Vec<u8>,
) {
    let (strg, s) = strg_file(v, strings);
    let env = Env {
        base: chunk_base(&strg, filler),
        s,
    };
    let want = golden(&env);
    let file = with_chunk(&strg, filler, &T::MAGIC, &want);
    let index = ChunkIndex::parse(&file).unwrap();
    let cx = ParseCx::new(&file, &index, v);
    let slice = slice_of(&index, &T::MAGIC);
    assert_eq!(slice.start as u32, env.base);

    let parsed = T::parse(&cx, slice).unwrap();
    assert_eq!(&parsed, value, "parse of the golden bytes");

    let got = serialize_at(value, v, &cx, slice.start);
    assert_eq!(got, want, "serialize of the value");
}

/// Parse hand-made chunk bytes; the bytes are built from the environment.
fn parse_bytes<T: ChunkData>(
    v: FormatVersion,
    strings: &[&str],
    content: impl Fn(&Env) -> Vec<u8>,
) -> Result<T, Error> {
    let (strg, s) = strg_file(v, strings);
    let env = Env {
        base: chunk_base(&strg, 0),
        s,
    };
    let file = with_chunk(&strg, 0, &T::MAGIC, &content(&env));
    let index = ChunkIndex::parse(&file).unwrap();
    let cx = ParseCx::new(&file, &index, v);
    T::parse(&cx, slice_of(&index, &T::MAGIC))
}

/// Run the chunk's version probe from version `start` over hand-made chunk
/// bytes; returns the version afterwards, or the probe's error.
fn probe<T: ChunkData>(
    start: FormatVersion,
    strings: &[&str],
    content: impl Fn(&Env) -> Vec<u8>,
) -> Result<FormatVersion, Error> {
    let (strg, s) = strg_file(start, strings);
    let env = Env {
        base: chunk_base(&strg, 0),
        s,
    };
    let file = with_chunk(&strg, 0, &T::MAGIC, &content(&env));
    let index = ChunkIndex::parse(&file).unwrap();
    let cx = ParseCx::new(&file, &index, start);
    T::detect_version(&cx, slice_of(&index, &T::MAGIC))?;
    Ok(cx.version())
}

fn sr(n: u32) -> StringRef {
    StringRef(n)
}

fn expect_unsupported<T: Debug>(r: Result<T, Error>, chunk: &str) {
    match r {
        Err(Error::Unsupported { chunk: c, .. }) => assert_eq!(c, chunk),
        other => panic!("expected Unsupported({chunk}), got {other:?}"),
    }
}

fn expect_parse_error<T: Debug>(r: Result<T, Error>, needle: &str) {
    match r {
        Err(Error::Parse { message, .. }) => {
            assert!(
                message.contains(needle),
                "message {message:?} lacks {needle:?}"
            )
        }
        other => panic!("expected a Parse error mentioning {needle:?}, got {other:?}"),
    }
}

/// Serialize with a bare writer (no file context); only for errors.
fn serialize_err<T: ChunkData>(value: &T, v: FormatVersion) -> Error {
    let mut w = ChunkWriter::new(T::MAGIC, 0x1000, v);
    value.serialize(&mut w).unwrap_err()
}

// ---------------------------------------------------------------------------
// SEQN fixtures.
// ---------------------------------------------------------------------------

// String indices used by the SEQN fixtures.
const SQ: u32 = 0;
const GROUP: u32 = 1;
const GRP: u32 = 2;
const REAL: u32 = 3;
const POS: u32 = 4;
const M1: u32 = 5;
const M2: u32 = 6;
const EV: u32 = 7;
const FN: u32 = 8;
const ANIM: u32 = 9; // "GMAnimCurve"
const CURVE: u32 = 10;
const CH: u32 = 11;
const AUDIO: u32 = 12;
const INSTANCE: u32 = 13;
const GRAPHIC: u32 = 14;
const SEQUENCE: u32 = 15;
const SPRFR: u32 = 16;
const BOOL: u32 = 17;
const STRING: u32 = 18;
const COLOUR: u32 = 19;
const AUDFX: u32 = 20;
const PARTICLE: u32 = 21;
const TEXT: u32 = 22;
const TXT: u32 = 23;
const ASSET: u32 = 24; // "GMAssetTrack"
const CLIPMASK: u32 = 25; // "GMClipMask_Mask"
const STRVAL: u32 = 26;

const SEQ_STRINGS: &[&str] = &[
    "sq",
    "GMGroupTrack",
    "grp",
    "GMRealTrack",
    "pos",
    "m1",
    "m2",
    "ev",
    "fn",
    "GMAnimCurve",
    "curve",
    "ch",
    "GMAudioTrack",
    "GMInstanceTrack",
    "GMGraphicTrack",
    "GMSequenceTrack",
    "GMSpriteFramesTrack",
    "GMBoolTrack",
    "GMStringTrack",
    "GMColourTrack",
    "GMAudioEffectTrack",
    "GMParticleTrack",
    "GMTextTrack",
    "txt",
    "GMAssetTrack",
    "GMClipMask_Mask",
    "strval",
];

fn kf<T>(
    key: f32,
    length: f32,
    stretch: bool,
    disabled: bool,
    channels: Vec<(i32, T)>,
) -> Keyframe<T> {
    Keyframe {
        key,
        length,
        stretch,
        disabled,
        channels: channels
            .into_iter()
            .map(|(channel, value)| KeyframeChannel { channel, value })
            .collect(),
    }
}

/// A one-channel keyframe at key 0, length 1 (the shape the golden helper `leaf` writes).
fn leaf<T>(value: T) -> Keyframe<T> {
    kf(0.0, 1.0, false, false, vec![(0, value)])
}

fn empty_seq(name: Option<StringRef>) -> Sequence {
    Sequence {
        name,
        playback: PlaybackType::LOOP,
        playback_speed: 30.0,
        playback_speed_type: AnimSpeedType::FRAMES_PER_SECOND,
        length: 2.0,
        origin_x: -1,
        origin_y: 3,
        volume: 1.0,
        size: None,
        broadcast_messages: vec![],
        tracks: vec![],
        function_ids: vec![],
        moments: vec![],
    }
}

fn track(model: u32, name: Option<u32>, kind: TrackKind) -> Track {
    Track {
        model_name: sr(model),
        name: name.map(sr),
        builtin_name: TrackBuiltinName(0),
        traits: TrackTraits::NONE,
        is_creation_track: false,
        tags: vec![],
        owned_curves: vec![],
        tracks: vec![],
        kind,
    }
}

/// The eight words of a sequence before its optional size
/// (Models/UndertaleSequence.cs:108-117), for `empty_seq`.
fn seq_head(e: &Env, name: Option<u32>) -> Vec<u32> {
    vec![
        name.map_or(0, |n| e.s[n as usize]),
        1,
        f(30.0),
        0,
        f(2.0),
        i(-1),
        3,
        f(1.0),
    ]
}

/// Chunk words for a SEQN with one sequence: version, count, pointer, sequence.
fn seqn_one(e: &Env, seq: Vec<u32>) -> Vec<u8> {
    let mut w = vec![1, 1, e.at(12)];
    w.extend(seq);
    bytes(&w)
}

/// The variable parts of a track's header words.
#[derive(Default)]
struct Head<'a> {
    name: Option<u32>,
    builtin: i32,
    traits: i32,
    creation: u32,
    tags: &'a [i32],
    owned: u32,
    subs: u32,
}

/// A track's eight header words and its tags (Models/UndertaleSequence.cs:513-531).
fn track_head(e: &Env, model: u32, h: Head) -> Vec<u32> {
    let mut w = vec![
        e.s[model as usize],
        h.name.map_or(0, |n| e.s[n as usize]),
        i(h.builtin),
        i(h.traits),
        h.creation,
        h.tags.len() as u32,
        h.owned,
        h.subs,
    ];
    w.extend(h.tags.iter().map(|t| i(*t)));
    w
}

/// A keyframe at key 0, length 1, with one channel 0 holding `value` words.
fn leaf_words(value: &[u32]) -> Vec<u32> {
    let mut w = vec![f(0.0), f(1.0), 0, 0, 1, 0];
    w.extend_from_slice(value);
    w
}

/// A plain keyframe store with one leaf: list count then the keyframe.
fn store_words(value: &[u32]) -> Vec<u32> {
    let mut w = vec![1];
    w.extend(leaf_words(value));
    w
}

/// A store with an interpolation word, with one leaf.
fn cstore_words(interpolation: i32, value: &[u32]) -> Vec<u32> {
    let mut w = vec![i(interpolation), 1];
    w.extend(leaf_words(value));
    w
}

#[test]
fn seqn_sequence_with_tracks_keyframes_functions_and_moments() {
    // GameMaker 2.3.0: the version GEN8 and the SEQN chunk's presence establish
    // (UndertaleGeneralInfo.cs:450-470).
    let v = v17(2, 3, 0, 0);
    let mut sq = empty_seq(Some(sr(SQ)));
    sq.broadcast_messages = vec![kf(
        0.0,
        1.0,
        false,
        true,
        vec![(
            0,
            BroadcastMessage {
                messages: vec![Some(sr(M1)), Some(sr(M2))],
            },
        )],
    )];
    let mut group = track(GROUP, Some(GRP), TrackKind::NoKeyframes);
    group.builtin_name = TrackBuiltinName::POSITION;
    group.is_creation_track = true;
    group.tags = vec![7];
    let mut real = track(
        REAL,
        None,
        TrackKind::Real(CurveKeyframes {
            interpolation: 1,
            keyframes: vec![kf(
                0.5,
                1.0,
                false,
                false,
                vec![(
                    0,
                    RealData {
                        value: 3.0,
                        curve: CurveRef::Asset(-1),
                    },
                )],
            )],
        }),
    );
    real.builtin_name = TrackBuiltinName::GAIN;
    real.traits = TrackTraits::CHILDREN_IGNORE_ORIGIN;
    group.tracks = vec![real];
    sq.tracks = vec![group];
    sq.function_ids = vec![FunctionIdEntry {
        id: 5,
        function_name: Some(sr(FN)),
    }];
    sq.moments = vec![kf(
        1.0,
        0.0,
        true,
        false,
        vec![(
            2,
            Moment {
                events: vec![Some(sr(EV))],
            },
        )],
    )];
    let value = Seqn {
        sequences: vec![Some(sq)],
        empty_chunk: false,
    };

    check(v, SEQ_STRINGS, 0, &value, |e| {
        let mut w = seq_head(e, Some(SQ));
        // Broadcast messages (:124): one keyframe, key 0, length 1, stretch 0,
        // disabled 1, one channel (id 0) holding a two-string list.
        w.extend([
            1,
            f(0.0),
            f(1.0),
            0,
            1,
            1,
            0,
            2,
            e.s[M1 as usize],
            e.s[M2 as usize],
        ]);
        // Tracks (:126): the group track (builtin 14, traits 0, creation 1, one tag 7,
        // no owned curves, one sub-track), then no keyframes for a group.
        w.push(1);
        w.extend(track_head(
            e,
            GROUP,
            Head {
                name: Some(GRP),
                builtin: 14,
                creation: 1,
                tags: &[7],
                subs: 1,
                ..Head::default()
            },
        ));
        // The real sub-track (builtin 5, traits 1): align 4, interpolation 1, one
        // keyframe at 0.5/1.0 with channel 0: value 3.0, not embedded, asset id -1.
        w.extend(track_head(
            e,
            REAL,
            Head {
                builtin: 5,
                traits: 1,
                ..Head::default()
            },
        ));
        w.extend([1, 1, f(0.5), f(1.0), 0, 0, 1, 0, f(3.0), 0, i(-1)]);
        // Function ids (:128-132): count, then id and name.
        w.extend([1, 5, e.s[FN as usize]]);
        // Moments (:134): key 1, length 0, stretch 1, channel 2, one event.
        w.extend([1, f(1.0), f(0.0), 1, 0, 1, 2, 1, e.s[EV as usize]]);
        seqn_one(e, w)
    });
}

#[test]
fn seqn_every_keyframe_kind_and_curves_at_2_3_1() {
    let v = v17(2, 3, 1, 0);
    let curve = AnimationCurve {
        name: None,
        graph_type: CurveGraphType::GRAPH,
        channels: vec![CurveChannel {
            name: Some(sr(CH)),
            curve: CurveType::BEZIER,
            iterations: 4,
            points: vec![
                CurvePoint {
                    x: 0.0,
                    value: 1.0,
                    bezier: Some(BezierHandles {
                        x0: 0.25,
                        y0: 0.5,
                        x1: 0.75,
                        y1: 1.5,
                    }),
                },
                CurvePoint {
                    x: 1.0,
                    value: 2.0,
                    bezier: Some(BezierHandles {
                        x0: 0.0,
                        y0: 0.0,
                        x1: 2.0,
                        y1: 2.0,
                    }),
                },
            ],
        }],
    };
    let mut owner = track(GROUP, None, TrackKind::NoKeyframes);
    owner.owned_curves = vec![OwnedCurve {
        type_name: sr(ANIM),
        curve: AnimationCurve {
            name: Some(sr(CURVE)),
            graph_type: CurveGraphType::BEZIER,
            channels: vec![CurveChannel {
                name: None,
                curve: CurveType::LINEAR,
                iterations: 0,
                points: vec![],
            }],
        },
    }];
    let tracks = vec![
        owner,
        track(
            AUDIO,
            None,
            TrackKind::Audio(Keyframes {
                keyframes: vec![leaf(AudioData {
                    resource: 3,
                    mode: SoundMode::LOOPING,
                })],
            }),
        ),
        track(
            INSTANCE,
            None,
            TrackKind::Instance(Keyframes {
                keyframes: vec![leaf(ResourceData { resource: 4 })],
            }),
        ),
        track(
            GRAPHIC,
            None,
            TrackKind::Graphic(Keyframes {
                keyframes: vec![leaf(ResourceData { resource: 5 })],
            }),
        ),
        track(
            SEQUENCE,
            None,
            TrackKind::Sequence(Keyframes {
                keyframes: vec![leaf(ResourceData { resource: 6 })],
            }),
        ),
        track(
            SPRFR,
            None,
            TrackKind::SpriteFrames(Keyframes {
                keyframes: vec![leaf(SimpleIntData { value: 7 })],
            }),
        ),
        track(
            BOOL,
            None,
            TrackKind::Bool(Keyframes {
                keyframes: vec![leaf(SimpleIntData { value: 1 })],
            }),
        ),
        track(
            STRING,
            None,
            TrackKind::String(Keyframes {
                keyframes: vec![leaf(StringData {
                    value: Some(sr(STRVAL)),
                })],
            }),
        ),
        track(
            COLOUR,
            None,
            TrackKind::Colour(CurveKeyframes {
                interpolation: 0,
                keyframes: vec![leaf(IntData {
                    value: 0xFF00,
                    curve: CurveRef::Embedded(curve),
                })],
            }),
        ),
        track(
            REAL,
            None,
            TrackKind::Real(CurveKeyframes {
                interpolation: 1,
                keyframes: vec![leaf(RealData {
                    value: 2.5,
                    curve: CurveRef::Asset(2),
                })],
            }),
        ),
        track(
            AUDFX,
            None,
            TrackKind::AudioEffect(CurveKeyframes {
                interpolation: 0,
                keyframes: vec![leaf(RealData {
                    value: -1.5,
                    curve: CurveRef::Asset(-1),
                })],
            }),
        ),
        track(
            PARTICLE,
            None,
            TrackKind::Particle(Keyframes {
                keyframes: vec![leaf(ResourceData { resource: 8 })],
            }),
        ),
        track(
            TEXT,
            None,
            TrackKind::Text(Keyframes {
                keyframes: vec![leaf(TextData {
                    text: Some(sr(TXT)),
                    wrap: true,
                    alignment: 0x0102,
                    font_index: 9,
                    wrap_origin: None,
                })],
            }),
        ),
    ];
    let mut sq = empty_seq(None);
    sq.tracks = tracks;
    let value = Seqn {
        sequences: vec![Some(sq)],
        empty_chunk: false,
    };

    check(v, SEQ_STRINGS, 0, &value, |e| {
        let s = |n: u32| e.s[n as usize];
        let mut w = seq_head(e, None);
        w.push(0); // no broadcast messages
        w.push(13); // track count
                    // Owner: one owned curve (:521-529): the "GMAnimCurve" string, the curve's name,
                    // graph type 0, one channel: no name, curve 0, iterations 0, no points.
        w.extend(track_head(
            e,
            GROUP,
            Head {
                owned: 1,
                ..Head::default()
            },
        ));
        w.extend([s(ANIM), s(CURVE), 0, 1, 0, 0, 0, 0]);
        // Audio (:889-925): sound 3, a zero word, mode 1.
        w.extend(track_head(e, AUDIO, Head::default()));
        w.extend(store_words(&[3, 0, 1]));
        for (model, id) in [(INSTANCE, 4), (GRAPHIC, 5), (SEQUENCE, 6)] {
            w.extend(track_head(e, model, Head::default()));
            w.extend(store_words(&[id]));
        }
        for (model, value) in [(SPRFR, 7), (BOOL, 1)] {
            w.extend(track_head(e, model, Head::default()));
            w.extend(store_words(&[value]));
        }
        w.extend(track_head(e, STRING, Head::default()));
        w.extend(store_words(&[s(STRVAL)]));
        // Colour (:1126-1164): interpolation 0; value 0xFF00; embedded curve (:1036-1049):
        // flag 1, -1, graph type 1, one channel: name, curve 2, iterations 4, two points of
        // six words each (2.3.1 layout, Models/UndertaleAnimationCurve.cs:266-281).
        w.extend(track_head(e, COLOUR, Head::default()));
        w.extend(cstore_words(
            0,
            &[
                0xFF00,
                1,
                i(-1),
                1,
                1,
                s(CH),
                2,
                4,
                2,
                f(0.0),
                f(1.0),
                f(0.25),
                f(0.5),
                f(0.75),
                f(1.5),
                f(1.0),
                f(2.0),
                f(0.0),
                f(0.0),
                f(2.0),
                f(2.0),
            ],
        ));
        // Real with an asset curve (id 2), audio effect (stored the same way).
        w.extend(track_head(e, REAL, Head::default()));
        w.extend(cstore_words(1, &[f(2.5), 0, 2]));
        w.extend(track_head(e, AUDFX, Head::default()));
        w.extend(cstore_words(0, &[f(-1.5), 0, i(-1)]));
        w.extend(track_head(e, PARTICLE, Head::default()));
        w.extend(store_words(&[8]));
        // Text before 2024.14 (:1313-1318): text, wrap, alignment word, font index.
        w.extend(track_head(e, TEXT, Head::default()));
        w.extend(store_words(&[s(TXT), 1, 0x0102, 9]));
        w.push(0); // no function ids
        w.push(0); // no moments
        seqn_one(e, w)
    });
    // The alignment word splits into vertical (high byte) and horizontal (low byte).
    let td = TextData {
        text: None,
        wrap: false,
        alignment: 0x0102,
        font_index: 0,
        wrap_origin: None,
    };
    assert_eq!((td.alignment_v(), td.alignment_h()), (1, 2));
}

#[test]
fn seqn_curve_points_before_2_3_1_are_a_zero_word_instead_of_bezier_handles() {
    let v = v17(2, 3, 0, 0);
    let point = |x: f32, value: f32| CurvePoint {
        x,
        value,
        bezier: None,
    };
    let curve = AnimationCurve {
        name: None,
        graph_type: CurveGraphType::GRAPH,
        channels: vec![CurveChannel {
            name: Some(sr(CH)),
            curve: CurveType::SMOOTH,
            iterations: 8,
            points: vec![point(0.5, 1.0), point(1.5, 2.0)],
        }],
    };
    let mut t = track(
        REAL,
        None,
        TrackKind::Real(CurveKeyframes {
            interpolation: 0,
            keyframes: vec![leaf(RealData {
                value: 1.0,
                curve: CurveRef::Embedded(curve),
            })],
        }),
    );
    t.owned_curves = vec![OwnedCurve {
        type_name: sr(ANIM),
        curve: AnimationCurve {
            name: Some(sr(CURVE)),
            graph_type: CurveGraphType::BEZIER,
            channels: vec![CurveChannel {
                name: None,
                curve: CurveType::LINEAR,
                iterations: 1,
                points: vec![point(0.0, 0.0)],
            }],
        },
    }];
    let mut sq = empty_seq(None);
    sq.tracks = vec![t];
    let value = Seqn {
        sequences: vec![Some(sq)],
        empty_chunk: false,
    };
    check(v, SEQ_STRINGS, 0, &value, |e| {
        let s = |n: u32| e.s[n as usize];
        let mut w = seq_head(e, None);
        w.push(0);
        w.push(1);
        w.extend(track_head(
            e,
            REAL,
            Head {
                owned: 1,
                ..Head::default()
            },
        ));
        // Owned curve: marker, name, graph type 0, one channel (no name, curve 0,
        // iterations 1) with one point: x, y and the zero word (:278-279).
        w.extend([s(ANIM), s(CURVE), 0, 1, 0, 0, 1, 1, f(0.0), f(0.0), 0]);
        // Keyframes: interpolation 0; value 1.0; embedded; graph type 1; one channel:
        // name, curve 1, iterations 8, two 12-byte points.
        w.extend(cstore_words(
            0,
            &[
                f(1.0),
                1,
                i(-1),
                1,
                1,
                s(CH),
                1,
                8,
                2,
                f(0.5),
                f(1.0),
                0,
                f(1.5),
                f(2.0),
                0,
            ],
        ));
        w.push(0);
        w.push(0);
        seqn_one(e, w)
    });

    // A pre-2.3.1 point must not carry handles, and a 2.3.1 point must.
    let with_handles = CurvePoint {
        x: 0.0,
        value: 0.0,
        bezier: Some(BezierHandles {
            x0: 0.0,
            y0: 0.0,
            x1: 0.0,
            y1: 0.0,
        }),
    };
    let mut bad = value.clone();
    if let Some(Some(sq)) = bad.sequences.first_mut() {
        if let TrackKind::Real(k) = &mut sq.tracks[0].kind {
            if let CurveRef::Embedded(c) = &mut k.keyframes[0].channels[0].value.curve {
                c.channels[0].points[0] = with_handles;
            }
        }
    }
    expect_parse_error(
        Err::<(), _>(serialize_err(&bad, v)),
        "Bezier handles (2.3.1+)",
    );
    expect_parse_error(
        Err::<(), _>(serialize_err(&value, v17(2, 3, 1, 0))),
        "Bezier handles (2.3.1+)",
    );
}

#[test]
fn seqn_size_from_2024_13_and_text_wrap_origin_from_2024_14() {
    let text = |wrap_origin| {
        track(
            TEXT,
            None,
            TrackKind::Text(Keyframes {
                keyframes: vec![leaf(TextData {
                    text: Some(sr(TXT)),
                    wrap: false,
                    alignment: 0x0101,
                    font_index: 2,
                    wrap_origin,
                })],
            }),
        )
    };

    // 2024.13: width and height after the volume (Models/UndertaleSequence.cs:118-122),
    // text without wrap mode and origin.
    let v13 = v17(2024, 13, 0, 0);
    let mut sq = empty_seq(None);
    sq.size = Some(SequenceSize {
        width: 640.0,
        height: 480.0,
    });
    sq.tracks = vec![text(None)];
    let value = Seqn {
        sequences: vec![Some(sq)],
        empty_chunk: false,
    };
    check(v13, SEQ_STRINGS, 0, &value, |e| {
        let mut w = seq_head(e, None);
        w.extend([f(640.0), f(480.0)]);
        w.push(0);
        w.push(1);
        w.extend(track_head(e, TEXT, Head::default()));
        w.extend(store_words(&[e.s[TXT as usize], 0, 0x0101, 2]));
        w.push(0);
        w.push(0);
        seqn_one(e, w)
    });

    // 2024.14: text keyframes gain wrap mode and origin (:1319-1323).
    let v14 = v17(2024, 14, 0, 0);
    let mut sq = empty_seq(None);
    sq.size = Some(SequenceSize {
        width: 1.0,
        height: 2.0,
    });
    sq.tracks = vec![text(Some(TextWrapOrigin {
        wrap_mode: TextWrapMode::SPLIT_WORDS,
        origin: TextOrigin::MIDDLE_CENTER,
    }))];
    let value14 = Seqn {
        sequences: vec![Some(sq)],
        empty_chunk: false,
    };
    check(v14, SEQ_STRINGS, 0, &value14, |e| {
        let mut w = seq_head(e, None);
        w.extend([f(1.0), f(2.0)]);
        w.push(0);
        w.push(1);
        w.extend(track_head(e, TEXT, Head::default()));
        w.extend(store_words(&[e.s[TXT as usize], 0, 0x0101, 2, 1, 4]));
        w.push(0);
        w.push(0);
        seqn_one(e, w)
    });

    // The version decides which fields exist; a value that disagrees is refused.
    let e = serialize_err(&value, v17(2, 3, 0, 0));
    expect_parse_error(Err::<(), _>(e), "width/height (2024.13+)");
    let e = serialize_err(&value, v14);
    expect_parse_error(Err::<(), _>(e), "wrap mode/origin (2024.14+)");
    let e = serialize_err(&value14, v13);
    expect_parse_error(Err::<(), _>(e), "wrap mode/origin (2024.14+)");
}

#[test]
fn seqn_null_slots_empty_chunk_and_alignment() {
    // Null pointer slots are removed objects (UndertaleLists.cs:509-521): version 2024.11.
    let v = v17(2024, 11, 0, 0);
    let value = Seqn {
        sequences: vec![None, Some(empty_seq(None)), None],
        empty_chunk: false,
    };
    check(v, SEQ_STRINGS, 0, &value, |e| {
        // version, count 3, pointers 0, object, 0; the object starts after 3 slots.
        let mut w = vec![1, 3, 0, e.at(20), 0];
        w.extend(seq_head(e, None));
        w.extend([0, 0, 0, 0]); // broadcast, tracks, function ids, moments
        bytes(&w)
    });

    // A chunk of size 0 (UndertaleChunks.cs:2497-2500) is not an empty list.
    let (strg, _) = strg_file(v, SEQ_STRINGS);
    let file = with_chunk(&strg, 0, b"SEQN", &[]);
    let index = ChunkIndex::parse(&file).unwrap();
    let cx = ParseCx::new(&file, &index, v);
    let slice = slice_of(&index, b"SEQN");
    let empty = Seqn::parse(&cx, slice).unwrap();
    assert_eq!(
        empty,
        Seqn {
            sequences: vec![],
            empty_chunk: true
        }
    );
    assert!(serialize_at(&empty, v, &cx, slice.start).is_empty());
    let empty_list = Seqn {
        sequences: vec![],
        empty_chunk: false,
    };
    // version 1, count 0
    assert_eq!(
        serialize_at(&empty_list, v, &cx, slice.start),
        bytes(&[1, 0])
    );
    let contradictory = Seqn {
        sequences: vec![Some(empty_seq(None))],
        empty_chunk: true,
    };
    expect_parse_error(
        Err::<(), _>(serialize_err(&contradictory, v)),
        "empty_chunk",
    );

    // The chunk starts with `align 4` (UndertaleChunks.cs:2480-2491): at an offset that is
    // 2 mod 4 two zero bytes come first. The filler chunk is 10 bytes, so the content
    // begins 18 bytes after a 128-aligned STRG end.
    let one = Seqn {
        sequences: vec![Some(empty_seq(None))],
        empty_chunk: false,
    };
    check(v, SEQ_STRINGS, 2, &one, |e| {
        assert_eq!(e.base % 4, 2);
        let mut w = vec![1, 1, e.at(14)];
        w.extend(seq_head(e, None));
        w.extend([0, 0, 0, 0]);
        let mut out = vec![0, 0];
        out.extend(bytes(&w));
        out
    });
}

#[test]
fn seqn_refusals_and_parse_errors() {
    let v = v17(2, 3, 0, 0);
    let one_seq = |e: &Env, body: &dyn Fn(&Env) -> Vec<u32>| {
        let mut w = vec![1, 1, e.at(12)];
        w.extend(seq_head(e, None));
        w.extend(body(e));
        bytes(&w)
    };

    // SEQN exists only in GameMaker 2+ files (UndertaleChunks.cs:2483-2484): bytecode
    // 14, 15 and 16 files (GameMaker Studio 1) are refused in both directions.
    for bytecode in [14u8, 15, 16] {
        let old = version(bytecode, 1, 0, 0, 1539);
        let value = Seqn {
            sequences: vec![],
            empty_chunk: false,
        };
        let r = parse_bytes::<Seqn>(old, &[], |_| bytes(&[1, 0]));
        expect_unsupported(r, "SEQN");
        let e = serialize_err(&value, old);
        assert!(
            matches!(e, Error::Unsupported { chunk: "SEQN", .. }),
            "{e:?}"
        );
    }

    // GMAssetTrack: UndertaleModTool throws NotImplementedException (:651-652).
    let r = parse_bytes::<Seqn>(v, SEQ_STRINGS, |e| {
        one_seq(e, &|e| {
            let mut w = vec![0, 1];
            w.extend(track_head(e, ASSET, Head::default()));
            w.extend([0, 0]);
            w
        })
    });
    expect_unsupported(r, "SEQN");

    // A model name with no case in UndertaleModTool's switch reads no keyframes (:675).
    let r = parse_bytes::<Seqn>(v, SEQ_STRINGS, |e| {
        one_seq(e, &|e| {
            let mut w = vec![0, 1];
            w.extend(track_head(
                e,
                CLIPMASK,
                Head {
                    name: Some(GRP),
                    builtin: 8,
                    ..Head::default()
                },
            ));
            w.extend([0, 0]);
            w
        })
    })
    .unwrap();
    let t = &r.sequences[0].as_ref().unwrap().tracks[0];
    assert_eq!(t.kind, TrackKind::NoKeyframes);
    assert_eq!(t.model_name, sr(CLIPMASK));
    assert_eq!(t.builtin_name, TrackBuiltinName(8));

    // Version word other than 1 (UndertaleChunks.cs:2508-2509).
    let r = parse_bytes::<Seqn>(v, SEQ_STRINGS, |_| bytes(&[2, 0]));
    expect_parse_error(r, "SEQN version 1");

    // Booleans are 0 or 1 (UndertaleIO.cs:366-375).
    let r = parse_bytes::<Seqn>(v, SEQ_STRINGS, |e| {
        one_seq(e, &|e| {
            vec![
                1,
                f(0.0),
                f(0.0),
                2, // stretch
                0,
                0,
                0,
                0,
                e.s[0],
            ]
        })
    });
    expect_parse_error(r, "invalid boolean");

    // The zero word of an audio keyframe (:915).
    let r = parse_bytes::<Seqn>(v, SEQ_STRINGS, |e| {
        one_seq(e, &|e| {
            let mut w = vec![0, 1];
            w.extend(track_head(e, AUDIO, Head::default()));
            w.extend(store_words(&[3, 9, 0]));
            w.extend([0, 0]);
            w
        })
    });
    expect_parse_error(r, "Audio keyframe");

    // An embedded curve is preceded by -1 (:1058).
    let r = parse_bytes::<Seqn>(v, SEQ_STRINGS, |e| {
        one_seq(e, &|e| {
            let mut w = vec![0, 1];
            w.extend(track_head(e, REAL, Head::default()));
            w.extend(cstore_words(0, &[f(1.0), 1, 5, 0, 0]));
            w.extend([0, 0]);
            w
        })
    });
    expect_parse_error(r, "expected -1");

    // Owned curves start with the "GMAnimCurve" string (:621-623).
    let r = parse_bytes::<Seqn>(v, SEQ_STRINGS, |e| {
        one_seq(e, &|e| {
            let mut w = vec![0, 1];
            w.extend(track_head(
                e,
                GROUP,
                Head {
                    owned: 1,
                    ..Head::default()
                },
            ));
            w.extend([e.s[GRP as usize], 0, 0, 0]);
            w.extend([0, 0]);
            w
        })
    });
    expect_parse_error(r, "expected GMAnimCurve");

    // A resource id below -1 (UndertaleIO.cs:105-111).
    let r = parse_bytes::<Seqn>(v, SEQ_STRINGS, |e| {
        one_seq(e, &|e| {
            let mut w = vec![0, 1];
            w.extend(track_head(e, INSTANCE, Head::default()));
            w.extend(store_words(&[i(-2)]));
            w.extend([0, 0]);
            w
        })
    });
    expect_parse_error(r, "invalid resource id");

    // A non-zero word in a pre-2.3.1 curve point would be dropped by UndertaleModTool.
    let r = parse_bytes::<Seqn>(v, SEQ_STRINGS, |e| {
        one_seq(e, &|e| {
            let mut w = vec![0, 1];
            w.extend(track_head(
                e,
                GROUP,
                Head {
                    owned: 1,
                    ..Head::default()
                },
            ));
            w.extend([e.s[ANIM as usize], 0, 0, 1, 0, 0, 1, 1, f(0.0), f(0.0), 7]);
            w.extend([0, 0]);
            w
        })
    });
    expect_parse_error(r, "pre-2.3.1 curve point");

    // An object that does not start where the previous one ended is refused
    // (UndertaleModTool realigns with a warning, UndertaleIO.cs:647-651).
    let r = parse_bytes::<Seqn>(v, SEQ_STRINGS, |e| {
        let mut w = vec![1, 1, e.at(16), 0];
        w.extend(seq_head(e, None));
        w.extend([0, 0, 0, 0]);
        bytes(&w)
    });
    expect_parse_error(r, "realigns");

    // Non-zero bytes after the last object are not padding.
    let r = parse_bytes::<Seqn>(v, SEQ_STRINGS, |e| {
        let mut b = one_seq(e, &|_| vec![0, 0, 0, 0]);
        b.extend([0, 0, 1, 0]);
        b
    });
    expect_parse_error(r, "non-zero byte");

    // Zero bytes after the last object are padding.
    let r = parse_bytes::<Seqn>(v, SEQ_STRINGS, |e| {
        let mut b = one_seq(e, &|_| vec![0, 0, 0, 0]);
        b.extend([0; 12]);
        b
    })
    .unwrap();
    assert_eq!(r.sequences.len(), 1);

    // A string pointer that is not a STRG entry.
    let r = parse_bytes::<Seqn>(v, SEQ_STRINGS, |e| {
        let mut w = vec![1, 1, e.at(12)];
        w.extend(seq_head(e, None));
        w[3] = 0x1234;
        w.extend([0, 0, 0, 0]);
        bytes(&w)
    });
    expect_parse_error(r, "not the character data of a STRG entry");
}

/// A sequence with one track of the given kind, serialized at version `v`, as chunk
/// bytes; the probes are then run on it from a lower starting version.
fn probe_content(v: FormatVersion, kind_track: Track) -> impl Fn(&Env) -> Vec<u8> {
    let (strg, _) = strg_file(v, SEQ_STRINGS);
    let mut sq = empty_seq(None);
    sq.tracks = vec![kind_track];
    let value = Seqn {
        sequences: vec![Some(sq)],
        empty_chunk: false,
    };
    move |e: &Env| {
        let file = with_chunk(&strg, 0, b"SEQN", &[]);
        let index = ChunkIndex::parse(&file).unwrap();
        let cx = ParseCx::new(&file, &index, v);
        serialize_at(&value, v, &cx, e.base as usize)
    }
}

#[test]
fn seqn_probes() {
    let real_with_curve = |point_a: (f32, f32), bezier: Option<BezierHandles>, second: f32| {
        let mut points = vec![
            CurvePoint {
                x: point_a.0,
                value: point_a.1,
                bezier,
            },
            CurvePoint {
                x: second,
                value: 1.0,
                bezier,
            },
        ];
        points[1].bezier = bezier;
        track(
            REAL,
            None,
            TrackKind::Real(CurveKeyframes {
                interpolation: 0,
                keyframes: vec![leaf(RealData {
                    value: 0.0,
                    curve: CurveRef::Embedded(AnimationCurve {
                        name: None,
                        graph_type: CurveGraphType::GRAPH,
                        channels: vec![CurveChannel {
                            name: None,
                            curve: CurveType::LINEAR,
                            iterations: 0,
                            points,
                        }],
                    }),
                })],
            }),
        )
    };
    let handles = |x0: f32, y0: f32| {
        Some(BezierHandles {
            x0,
            y0,
            x1: 1.0,
            y1: 1.0,
        })
    };
    let v230 = v17(2, 3, 0, 0);
    let v231 = v17(2, 3, 1, 0);

    // Channel.UnserializeChildObjectCount (Models/UndertaleAnimationCurve.cs:183-211): in a
    // pre-2.3.1 file, 8 bytes into the first point a non-zero word means 2.3.1 ...
    let t = real_with_curve((0.0, 0.0), handles(0.5, 0.0), 2.0);
    let r = probe::<Seqn>(v230, SEQ_STRINGS, probe_content(v231, t)).unwrap();
    assert_eq!(r, v231);
    // ... and so does a zero word followed by a zero word (BezierX0 and BezierY0 both 0).
    let t = real_with_curve((0.0, 0.0), handles(0.0, 0.0), 2.0);
    let r = probe::<Seqn>(v230, SEQ_STRINGS, probe_content(v231, t)).unwrap();
    assert_eq!(r, v231);
    // A real 2.3.0 curve (zero word, then the next point's non-zero x) stays 2.3.0.
    let t = real_with_curve((0.0, 0.0), None, 2.0);
    let r = probe::<Seqn>(v230, SEQ_STRINGS, probe_content(v230, t)).unwrap();
    assert_eq!(r, v230);
    // Files already at 2.3.1 are not probed (the guard at :192).
    let t = real_with_curve((0.0, 0.0), handles(0.5, 0.0), 2.0);
    let later = v17(2022, 1, 0, 0);
    let r = probe::<Seqn>(later, SEQ_STRINGS, probe_content(v231, t)).unwrap();
    assert_eq!(r, later);

    // A GMTextTrack raises the version to 2022.2 (Models/UndertaleSequence.cs:666-669),
    // keeping the branch.
    let text = || {
        track(
            TEXT,
            None,
            TrackKind::Text(Keyframes {
                keyframes: vec![leaf(TextData {
                    text: None,
                    wrap: false,
                    alignment: 0,
                    font_index: 0,
                    wrap_origin: None,
                })],
            }),
        )
    };
    let r = probe::<Seqn>(v231, SEQ_STRINGS, probe_content(v231, text())).unwrap();
    assert_eq!(r.runtime, RuntimeVersion::new(2022, 2, 0, 0));
    assert_eq!(r.branch, Branch::Pre2022);
    let r = probe::<Seqn>(v231, SEQ_STRINGS, probe_content(v231, text())).unwrap();
    assert_eq!(r.bytecode, BytecodeVersion(17));
    let newer = v17(2023, 4, 0, 0);
    let r = probe::<Seqn>(newer, SEQ_STRINGS, probe_content(newer, text())).unwrap();
    assert_eq!(r, newer);

    // A null pointer in the list raises the version to 2024.11 (UndertaleLists.cs:602-614).
    let r = probe::<Seqn>(v231, SEQ_STRINGS, |e| {
        let mut w = vec![1, 2, 0, e.at(16)];
        w.extend(seq_head(e, None));
        w.extend([0, 0, 0, 0]);
        bytes(&w)
    })
    .unwrap();
    assert_eq!(r.runtime, RuntimeVersion::new(2024, 11, 0, 0));
    // An empty chunk has nothing to probe.
    let r = probe::<Seqn>(v231, SEQ_STRINGS, |_| vec![]).unwrap();
    assert_eq!(r, v231);
    // Old files are refused.
    let r = probe::<Seqn>(version(15, 1, 0, 0, 1757), &[], |_| bytes(&[1, 0]));
    expect_unsupported(r, "SEQN");
}

#[test]
fn seqn_embedded_sequence_entry_points() {
    // A sequence parsed from a cursor at the object, as sprites and rooms do.
    let v = v17(2, 3, 0, 0);
    let mut sq = empty_seq(Some(sr(SQ)));
    sq.moments = vec![kf(
        0.0,
        1.0,
        false,
        false,
        vec![(
            0,
            Moment {
                events: vec![Some(sr(EV))],
            },
        )],
    )];
    let (strg, s) = strg_file(v, SEQ_STRINGS);
    let env = Env {
        base: chunk_base(&strg, 0),
        s,
    };
    let mut w = seq_head(&env, Some(SQ));
    w.extend([0, 0, 0]); // broadcast, tracks, function ids
    w.extend([1, f(0.0), f(1.0), 0, 0, 1, 0, 1, env.s[EV as usize]]);
    let want = bytes(&w);
    // Any host chunk will do; the object starts 4 bytes in.
    let mut content = bytes(&[0xAAAA_AAAA]);
    content.extend(&want);
    let file = with_chunk(&strg, 0, b"HOST", &content);
    let index = ChunkIndex::parse(&file).unwrap();
    let cx = ParseCx::new(&file, &index, v);
    let at = env.base as usize + 4;

    let mut c: Cursor = cx.cursor_at(at);
    let parsed = Sequence::parse(&cx, &mut c).unwrap();
    assert_eq!(parsed, sq);
    assert_eq!(
        c.position(),
        at + want.len(),
        "the cursor ends after the object"
    );

    let mut c = cx.cursor_at(at);
    Sequence::probe_version(&cx, &mut c).unwrap();
    assert_eq!(c.position(), at + want.len());

    let mut wr = ChunkWriter::new(*b"HOST", env.base as usize, v);
    wr.write_u32(0xAAAA_AAAA);
    sq.serialize(&mut wr).unwrap();
    let out = wr.finish();
    let mut b = out.bytes;
    for r in &out.relocs {
        let Target::String(sref) = r.target else {
            panic!()
        };
        b[r.at..r.at + 4].copy_from_slice(&cx.string_address(sref).unwrap().to_le_bytes());
    }
    assert_eq!(b, content);
}

#[test]
fn seqn_through_form_writer() {
    // The whole path: STRG and SEQN written by FormWriter, STRG pointers resolved by it.
    let v = v17(2, 3, 0, 0);
    let mut sq = empty_seq(Some(sr(SQ)));
    sq.tracks = vec![track(
        REAL,
        Some(POS),
        TrackKind::Real(CurveKeyframes {
            interpolation: 1,
            keyframes: vec![leaf(RealData {
                value: 4.0,
                curve: CurveRef::Asset(0),
            })],
        }),
    )];
    let value = Seqn {
        sequences: vec![Some(sq)],
        empty_chunk: false,
    };
    let mut strg = Strg::new();
    for s in SEQ_STRINGS {
        strg.push(*s);
    }
    let mut fw = FormWriter::new(v, 16);
    fw.push(&strg).unwrap();
    fw.push(&value).unwrap();
    let file = fw.finish().unwrap();
    let index = ChunkIndex::parse(&file).unwrap();
    let cx = ParseCx::new(&file, &index, v);
    let parsed = Seqn::parse(&cx, slice_of(&index, b"SEQN")).unwrap();
    assert_eq!(parsed, value);
}

// ---------------------------------------------------------------------------
// PSEM fixtures.
// ---------------------------------------------------------------------------

const PS_STRINGS: &[&str] = &["emit", "emit2", "system"];

fn emitter_for(v: FormatVersion) -> Emitter {
    let at = |a, b, c, d| v.is_at_least(a, b, c, d);
    Emitter {
        name: Some(sr(0)),
        enabled: at(2023, 6, 0, 0).then_some(true),
        mode: EmitMode::BURST,
        emit_count: if at(2023, 8, 0, 0) {
            EmitCount::Amount(2.5)
        } else {
            EmitCount::Count(3)
        },
        timing: at(2023, 8, 0, 0).then_some(EmitTiming {
            emit_relative: false,
            delay_min: 1.0,
            delay_max: 2.0,
            delay_unit: TimeUnit::FRAMES,
            interval_min: 3.0,
            interval_max: 4.0,
            interval_unit: TimeUnit::SECONDS,
        }),
        distribution: Distribution::GAUSSIAN,
        shape: EmitterShape::ELLIPSE,
        region_x: 10.0,
        region_y: 11.0,
        region_width: 64.0,
        region_height: 32.0,
        rotation: 45.0,
        sprite: 12,
        texture: ParticleTexture::SMOKE,
        frame_index: 1.0,
        sprite_flags: at(2023, 4, 0, 0).then_some(SpriteFlags {
            animate: true,
            stretch: false,
            is_random: true,
        }),
        start_color: 0xFF00_00FF,
        mid_color: 0xFF00_FF00,
        end_color: 0xFFFF_0000,
        additive_blend: true,
        lifetime_min: 80.0,
        lifetime_max: 90.0,
        scale_x: 1.0,
        scale_y: 2.0,
        size: if at(2023, 8, 0, 0) {
            ParticleSize::PerAxis {
                x: SizeAxis {
                    min: 0.5,
                    max: 1.5,
                    increase: 0.25,
                    wiggle: 0.125,
                },
                y: SizeAxis {
                    min: 2.5,
                    max: 3.5,
                    increase: 0.75,
                    wiggle: 0.375,
                },
            }
        } else {
            ParticleSize::Uniform {
                min: 0.5,
                max: 1.5,
                increase: 0.25,
                wiggle: 0.125,
            }
        },
        speed_min: 5.0,
        speed_max: 6.0,
        speed_increase: 0.5,
        speed_wiggle: 0.25,
        gravity_force: 9.0,
        gravity_direction: 270.0,
        direction_min: 80.0,
        direction_max: 100.0,
        direction_increase: 1.0,
        direction_wiggle: 2.0,
        orientation_min: 3.0,
        orientation_max: 4.0,
        orientation_increase: 5.0,
        orientation_wiggle: 6.0,
        orientation_relative: true,
        spawn_on_death: 1,
        spawn_on_death_count: 2,
        spawn_on_update: -1,
        spawn_on_update_count: 1,
    }
}

/// The words of `emitter_for(v)` (Models/UndertaleParticleSystem.cs:421-503), written by
/// version: 0xB0 bytes in 2023.2, +12 for the sprite flags in 2023.4, +4 for the enabled
/// flag in 2023.6, +28 for delay and interval and +16 for per-axis sizes in 2023.8.
fn emitter_words(e: &Env, v: FormatVersion) -> Vec<u32> {
    let at = |a, b, c, d| v.is_at_least(a, b, c, d);
    let mut w = vec![e.s[0]];
    if at(2023, 6, 0, 0) {
        w.push(1); // enabled
    }
    w.push(1); // mode: burst
    if at(2023, 8, 0, 0) {
        w.extend([
            f(2.5), // emit count, a float
            0,      // emit relative
            f(1.0),
            f(2.0),
            1, // delay unit: frames
            f(3.0),
            f(4.0),
            0, // interval unit: seconds
        ]);
    } else {
        w.push(3);
    }
    w.extend([
        1,       // distribution: gaussian
        1,       // shape: ellipse
        f(10.0), // region x, y, width, height, rotation
        f(11.0),
        f(64.0),
        f(32.0),
        f(45.0),
        12, // sprite id
        12, // texture: smoke
        f(1.0),
    ]);
    if at(2023, 4, 0, 0) {
        w.extend([1, 0, 1]); // animate, stretch, random
    }
    w.extend([
        0xFF00_00FF,
        0xFF00_FF00,
        0xFFFF_0000,
        1, // additive
        f(80.0),
        f(90.0),
        f(1.0),
        f(2.0),
    ]);
    if at(2023, 8, 0, 0) {
        // min X, max X, min Y, max Y, increase X, increase Y, wiggle X, wiggle Y
        w.extend([
            f(0.5),
            f(1.5),
            f(2.5),
            f(3.5),
            f(0.25),
            f(0.75),
            f(0.125),
            f(0.375),
        ]);
    } else {
        w.extend([f(0.5), f(1.5), f(0.25), f(0.125)]);
    }
    w.extend([
        f(5.0),
        f(6.0),
        f(0.5),
        f(0.25), // speed
        f(9.0),
        f(270.0), // gravity
        f(80.0),
        f(100.0),
        f(1.0),
        f(2.0), // direction
        f(3.0),
        f(4.0),
        f(5.0),
        f(6.0), // orientation
        1,      // orientation relative
        1,      // spawn on death id
        2,
        i(-1), // spawn on update id
        1,
    ]);
    w
}

#[test]
fn psem_emitter_layout_per_version() {
    // (version, emitter size in bytes) per Models/UndertaleParticleSystem.cs and the sizes
    // UndertaleModTool tells the layouts apart by (UndertaleChunks.cs:2746-2771).
    for (v, size) in [
        (v17(2023, 2, 0, 0), 0xB0),
        (v17(2023, 4, 0, 0), 0xBC),
        (v17(2023, 6, 0, 0), 0xC0),
        (v17(2023, 8, 0, 0), 0xEC),
    ] {
        let value = Psem {
            emitters: vec![Some(emitter_for(v))],
        };
        check(v, PS_STRINGS, 0, &value, |e| {
            let words = emitter_words(e, v);
            assert_eq!(words.len() * 4, size);
            let mut w = vec![1, 1, e.at(12)];
            w.extend(words);
            bytes(&w)
        });
    }
}

#[test]
fn psem_two_emitters_and_a_null_slot() {
    let v = v17(2024, 11, 0, 0);
    let mut second = emitter_for(v);
    second.name = Some(sr(1));
    second.emit_count = EmitCount::Amount(1.0);
    let value = Psem {
        emitters: vec![Some(emitter_for(v)), None, Some(second.clone())],
    };
    check(v, PS_STRINGS, 0, &value, |e| {
        // version, count 3, three slots, then the emitters back to back.
        let mut w = vec![1, 3, e.at(20), 0, e.at(20 + 0xEC)];
        w.extend(emitter_words(e, v));
        let mut w2 = emitter_words(e, v);
        w2[0] = e.s[1];
        w2[1] = 1; // enabled
        w2[3] = f(1.0);
        w.extend(w2);
        bytes(&w)
    });
    // The second emitter's name differs: the emitter lists really are separate objects.
    assert_ne!(value.emitters[0], value.emitters[2]);
}

#[test]
fn psem_version_dependent_fields_are_checked() {
    let v28 = v17(2023, 8, 0, 0);
    let v22 = v17(2023, 2, 0, 0);
    // Float emit count before 2023.8, integer count from 2023.8.
    let e = serialize_err(
        &Psem {
            emitters: vec![Some(emitter_for(v28))],
        },
        v22,
    );
    assert!(matches!(e, Error::Parse { .. }), "{e:?}");
    let e = serialize_err(
        &Psem {
            emitters: vec![Some(emitter_for(v22))],
        },
        v28,
    );
    assert!(matches!(e, Error::Parse { .. }), "{e:?}");
    // Each gated field on its own.
    let mut em = emitter_for(v28);
    em.enabled = None;
    expect_parse_error(
        Err::<(), _>(serialize_err(
            &Psem {
                emitters: vec![Some(em)],
            },
            v28,
        )),
        "enabled flag (2023.6+)",
    );
    let mut em = emitter_for(v17(2023, 4, 0, 0));
    em.enabled = Some(true);
    expect_parse_error(
        Err::<(), _>(serialize_err(
            &Psem {
                emitters: vec![Some(em)],
            },
            v17(2023, 4, 0, 0),
        )),
        "enabled flag (2023.6+)",
    );
    let mut em = emitter_for(v22);
    em.sprite_flags = Some(SpriteFlags {
        animate: false,
        stretch: false,
        is_random: false,
    });
    expect_parse_error(
        Err::<(), _>(serialize_err(
            &Psem {
                emitters: vec![Some(em)],
            },
            v22,
        )),
        "sprite flags (2023.4+)",
    );
    let mut em = emitter_for(v28);
    em.size = ParticleSize::Uniform {
        min: 0.0,
        max: 0.0,
        increase: 0.0,
        wiggle: 0.0,
    };
    let e = serialize_err(
        &Psem {
            emitters: vec![Some(em)],
        },
        v28,
    );
    assert!(matches!(e, Error::Parse { .. }), "{e:?}");
}

#[test]
fn psem_refuses_versions_before_2023_2() {
    // The chunk exists from 2023.2 (UndertaleChunks.cs:2778, :2790, :2809). Bytecode 14, 15
    // and 16 files are GameMaker Studio 1; bytecode 17 files before 2023.2 are refused too.
    let olds = [
        version(14, 1, 0, 0, 1000),
        version(15, 1, 0, 0, 1757),
        version(16, 1, 0, 0, 1539),
        v17(2, 0, 0, 0),
        v17(2, 3, 6, 0),
        v17(2022, 8, 0, 0),
        v17(2023, 1, 0, 0),
    ];
    for old in olds {
        let r = parse_bytes::<Psem>(old, &[], |_| bytes(&[1, 0]));
        expect_unsupported(r, "PSEM");
        let e = serialize_err(&Psem { emitters: vec![] }, old);
        assert!(
            matches!(e, Error::Unsupported { chunk: "PSEM", .. }),
            "{old:?}: {e:?}"
        );
        let r = parse_bytes::<Psys>(old, &[], |_| bytes(&[1, 0]));
        expect_unsupported(r, "PSYS");
        let e = serialize_err(&Psys { systems: vec![] }, old);
        assert!(
            matches!(e, Error::Unsupported { chunk: "PSYS", .. }),
            "{old:?}: {e:?}"
        );
        let r = probe::<Psem>(old, &[], |_| bytes(&[1, 0]));
        expect_unsupported(r, "PSEM");
    }
    // The version word must be 1 (UndertaleChunks.cs:2796, :2848).
    let v = v17(2023, 8, 0, 0);
    expect_parse_error(
        parse_bytes::<Psem>(v, &[], |_| bytes(&[2, 0])),
        "PSEM version 1",
    );
    expect_parse_error(
        parse_bytes::<Psys>(v, &[], |_| bytes(&[0, 0])),
        "PSYS version 1",
    );
}

/// Chunk bytes for `n` emitters in the layout of `layout`, as the serializer would write
/// them, then zero padded to `total` bytes if it is longer than the content (the padding
/// UndertaleModTool's probe sees in the chunk length when more chunks follow).
fn psem_content(layout: FormatVersion, n: usize, total: Option<usize>) -> impl Fn(&Env) -> Vec<u8> {
    let (strg, _) = strg_file(layout, PS_STRINGS);
    let value = Psem {
        emitters: (0..n).map(|_| Some(emitter_for(layout))).collect(),
    };
    move |e: &Env| {
        let file = with_chunk(&strg, 0, b"PSEM", &[]);
        let index = ChunkIndex::parse(&file).unwrap();
        let cx = ParseCx::new(&file, &index, layout);
        let mut b = serialize_at(&value, layout, &cx, e.base as usize);
        if let Some(t) = total {
            assert!(b.len() <= t);
            b.resize(t, 0);
        }
        b
    }
}

#[test]
fn psem_probe_identifies_the_layout() {
    let v22 = v17(2023, 2, 0, 0);
    let v24 = v17(2023, 4, 0, 0);
    let v26 = v17(2023, 6, 0, 0);
    let v28 = v17(2023, 8, 0, 0);

    // No emitter: fewer than eleven means 2023.4 or later (UndertaleChunks.cs:2703-2707).
    let r = probe::<Psem>(v22, PS_STRINGS, |_| bytes(&[1, 0])).unwrap();
    assert_eq!(r, v24);

    // One emitter: the chunk length tells the layout (:2715-2745). Lengths include the
    // padding to 16 that follows a non-final chunk.
    let r = probe::<Psem>(v22, PS_STRINGS, psem_content(v28, 1, Some(0xF8))).unwrap();
    assert_eq!(r.runtime, RuntimeVersion::new(2023, 8, 0, 0));
    let r = probe::<Psem>(v22, PS_STRINGS, psem_content(v26, 1, Some(0xD8))).unwrap();
    assert_eq!(r.runtime, RuntimeVersion::new(2023, 6, 0, 0));
    let r = probe::<Psem>(v22, PS_STRINGS, psem_content(v24, 1, Some(0xC8))).unwrap();
    assert_eq!(r.runtime, RuntimeVersion::new(2023, 4, 0, 0));
    // An unknown length is an error (:2738).
    let r = probe::<Psem>(v22, PS_STRINGS, psem_content(v22, 1, None));
    expect_unsupported(r, "PSEM");

    // Several emitters: the distance between the first two pointers (:2746-2771).
    let r = probe::<Psem>(v22, PS_STRINGS, psem_content(v28, 2, None)).unwrap();
    assert_eq!(r.runtime, RuntimeVersion::new(2023, 8, 0, 0));
    let r = probe::<Psem>(v22, PS_STRINGS, psem_content(v26, 2, None)).unwrap();
    assert_eq!(r.runtime, RuntimeVersion::new(2023, 6, 0, 0));
    let r = probe::<Psem>(v22, PS_STRINGS, psem_content(v24, 2, None)).unwrap();
    assert_eq!(r.runtime, RuntimeVersion::new(2023, 4, 0, 0));
    // Eleven emitters of the 2023.2 layout keep 2023.2: "2023.2 automatically adds eleven".
    let r = probe::<Psem>(v22, PS_STRINGS, psem_content(v22, 11, None)).unwrap();
    assert_eq!(r, v22);
    // Two of them mean 2023.4 by the count rule.
    let r = probe::<Psem>(v22, PS_STRINGS, psem_content(v22, 2, None)).unwrap();
    assert_eq!(r.runtime, RuntimeVersion::new(2023, 4, 0, 0));

    // An unrecognized pointer distance is an error (:2767): patch the second pointer.
    let r = probe::<Psem>(v22, PS_STRINGS, |e| {
        let mut b = psem_content(v22, 11, None)(e);
        let second = u32::from_le_bytes(b[12..16].try_into().unwrap());
        b[12..16].copy_from_slice(&(second + 4).to_le_bytes());
        b
    });
    expect_unsupported(r, "PSEM");

    // From 2023.8 on nothing is probed (:2690-2695), even for the older sizes.
    let r = probe::<Psem>(v28, PS_STRINGS, psem_content(v22, 1, Some(0xC8))).unwrap();
    assert_eq!(r, v28);
    // A version already at 2023.6 is not lowered, and 2023.4 is not applied over it.
    let r = probe::<Psem>(v26, PS_STRINGS, |_| bytes(&[1, 0])).unwrap();
    assert_eq!(r, v26);

    // A null pointer raises the version to 2024.11 (UndertaleLists.cs:602-614).
    let r = probe::<Psem>(v28, PS_STRINGS, |e| {
        let mut w = vec![1, 2, e.at(16), 0];
        w.extend(emitter_words(e, v28));
        bytes(&w)
    })
    .unwrap();
    assert_eq!(r.runtime, RuntimeVersion::new(2024, 11, 0, 0));
}

// ---------------------------------------------------------------------------
// PSYS fixtures.
// ---------------------------------------------------------------------------

fn system(v: FormatVersion, name: u32, emitters: Vec<i32>) -> ParticleSystem {
    ParticleSystem {
        name: Some(sr(name)),
        origin_x: 4,
        origin_y: -5,
        draw_order: DrawOrder::OLD_ON_TOP,
        global_space_particles: v.is_at_least(2023, 8, 0, 0).then_some(true),
        emitters,
    }
}

#[test]
fn psys_layout_per_version() {
    // Before 2023.8 (Models/UndertaleParticleSystem.cs:50-60): name, origin, draw order, then the
    // emitter id list.
    let v = v17(2023, 2, 0, 0);
    let value = Psys {
        systems: vec![Some(system(v, 2, vec![0, 5, -1]))],
    };
    check(v, PS_STRINGS, 0, &value, |e| {
        bytes(&[1, 1, e.at(12), e.s[2], 4, i(-5), 1, 3, 0, 5, i(-1)])
    });
    // 2023.8 adds the global space flag after the draw order.
    let v = v17(2023, 8, 0, 0);
    let value = Psys {
        systems: vec![Some(system(v, 2, vec![7]))],
    };
    check(v, PS_STRINGS, 0, &value, |e| {
        bytes(&[1, 1, e.at(12), e.s[2], 4, i(-5), 1, 1, 1, 7])
    });
    // Two systems and a null slot (2024.11).
    let v = v17(2024, 11, 0, 0);
    let value = Psys {
        systems: vec![
            Some(system(v, 2, vec![])),
            None,
            Some(system(v, 0, vec![1, 2])),
        ],
    };
    check(v, PS_STRINGS, 0, &value, |e| {
        // slots at 8, 12, 16; the first system (6 words) at 20, the second at 44.
        let mut w = vec![1, 3, e.at(20), 0, e.at(44)];
        w.extend([e.s[2], 4, i(-5), 1, 1, 0]);
        w.extend([e.s[0], 4, i(-5), 1, 1, 2, 1, 2]);
        bytes(&w)
    });
    // An empty list.
    check(v, PS_STRINGS, 0, &Psys { systems: vec![] }, |_| {
        bytes(&[1, 0])
    });

    // The flag follows the version.
    let e = serialize_err(
        &Psys {
            systems: vec![Some(system(v17(2023, 8, 0, 0), 2, vec![]))],
        },
        v17(2023, 6, 0, 0),
    );
    expect_parse_error(Err::<(), _>(e), "global space particles flag (2023.8+)");
    let e = serialize_err(
        &Psys {
            systems: vec![Some(system(v17(2023, 6, 0, 0), 2, vec![]))],
        },
        v17(2023, 8, 0, 0),
    );
    expect_parse_error(Err::<(), _>(e), "global space particles flag (2023.8+)");
}

#[test]
fn psys_parse_errors_and_probe() {
    let v = v17(2023, 8, 0, 0);
    // Invalid boolean in the flag.
    let r = parse_bytes::<Psys>(v, PS_STRINGS, |e| {
        bytes(&[1, 1, e.at(12), e.s[2], 0, 0, 0, 3, 0])
    });
    expect_parse_error(r, "invalid boolean");
    // Resource ids below -1 are refused.
    let r = parse_bytes::<Psys>(v, PS_STRINGS, |e| {
        bytes(&[1, 1, e.at(12), e.s[2], 0, 0, 0, 0, 1, i(-3)])
    });
    expect_parse_error(r, "invalid resource id");
    // Null pointers raise the version in the probe.
    let r = probe::<Psys>(v, PS_STRINGS, |_| bytes(&[1, 1, 0])).unwrap();
    assert_eq!(r.runtime, RuntimeVersion::new(2024, 11, 0, 0));
    // Without nulls the probe leaves the version alone.
    let r = probe::<Psys>(v, PS_STRINGS, |_| bytes(&[1, 0])).unwrap();
    assert_eq!(r, v);
}

#[test]
fn psem_and_psys_through_form_writer() {
    // STRG, PSEM and PSYS written by FormWriter with chunk padding, then parsed back.
    let v = v17(2023, 8, 0, 0);
    let mut strg = Strg::new();
    for s in PS_STRINGS {
        strg.push(*s);
    }
    let psem = Psem {
        emitters: vec![Some(emitter_for(v)), Some(emitter_for(v))],
    };
    let psys = Psys {
        systems: vec![Some(system(v, 2, vec![0, 1]))],
    };
    let mut fw = FormWriter::new(v, 16);
    fw.push(&strg).unwrap();
    fw.push(&psem).unwrap();
    fw.push(&psys).unwrap();
    let file = fw.finish().unwrap();
    let index = ChunkIndex::parse(&file).unwrap();
    let cx = ParseCx::new(&file, &index, v);
    assert_eq!(Psem::parse(&cx, slice_of(&index, b"PSEM")).unwrap(), psem);
    assert_eq!(Psys::parse(&cx, slice_of(&index, b"PSYS")).unwrap(), psys);
    // PSEM is followed by another chunk, so its size includes the padding to 16 and the
    // trailing zero bytes are accepted.
    let e = index.find(b"PSEM").unwrap();
    assert_eq!((e.data_offset() + e.size) % 16, 0);
}
