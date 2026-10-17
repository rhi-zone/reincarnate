//! Hand-built fixtures for the audio group: SOND, AUDO, PATH, TMLN, ACRV, FEDS.
//!
//! Each golden byte sequence below is written out word by word from the
//! UndertaleModTool layout (cited in the chunk modules), with pointers as
//! `base + offset`; none of them is produced by this crate's serializer. A case
//! checks
//!
//! 1. `ChunkWriter` output at an explicit base equals the golden bytes, and the
//!    recorded string relocations are the expected (offset, string) pairs;
//! 2. a file assembled with `FormWriter` carries the golden bytes with the real
//!    string addresses patched in;
//! 3. parsing that file gives back the value.
//!
//! `Form::parse` is not used: GEN8 and the other chunks are not this group's, so
//! parsing runs through `ParseCx` with an explicit `FormatVersion`.

use datawin::chunk::{ChunkData, ChunkSlice};
use datawin::chunks::acrv::{
    Acrv, AnimationCurve, BezierHandles, CurveChannel, CurveGraphType, CurvePoint, CurveType,
};
use datawin::chunks::audo::{AudioEntry, Audo};
use datawin::chunks::feds::{Feds, FilterEffect};
use datawin::chunks::path::{Path, PathEntry, PathPoint};
use datawin::chunks::sond::{Sond, SoundEntry, SoundGroup};
use datawin::chunks::strg::Strg;
use datawin::chunks::tmln::{TimelineAction, TimelineEntry, TimelineMoment, Tmln};
use datawin::context::ParseCx;
use datawin::writer::{assemble_form, ChunkWriter, FormWriter, OutputChunk, Reloc, Target};
use datawin::{
    Branch, BytecodeVersion, ChunkIndex, Error, FormatVersion, Result, RuntimeVersion, StringRef,
};

// ---- helpers ----------------------------------------------------------------

const F1: u32 = 0x3f80_0000; // 1.0
const F2: u32 = 0x4000_0000; // 2.0
const F3: u32 = 0x4040_0000; // 3.0
const F4: u32 = 0x4080_0000; // 4.0
const FH: u32 = 0x3f00_0000; // 0.5
const FN1: u32 = 0xbf80_0000; // -1.0
const F25: u32 = 0x4020_0000; // 2.5

fn ver(bytecode: u8, rt: (u32, u32, u32, u32), branch: Branch) -> FormatVersion {
    FormatVersion::new(
        BytecodeVersion(bytecode),
        RuntimeVersion::new(rt.0, rt.1, rt.2, rt.3),
        branch,
    )
}

/// GMS 1.4 era (Undertale is 1.0.1804, bytecode 16): the builtin sound group is 0.
fn v_gms1(bytecode: u8) -> FormatVersion {
    ver(bytecode, (1, 0, 0, 1804), Branch::Pre2022)
}
/// GMS 1 before build 1250: the builtin sound group is 1.
fn v_gms1_old() -> FormatVersion {
    ver(14, (1, 0, 0, 0), Branch::Pre2022)
}
fn v_2_3_0() -> FormatVersion {
    ver(17, (2, 3, 0, 0), Branch::Pre2022)
}
fn v_2_3_6() -> FormatVersion {
    ver(17, (2, 3, 6, 0), Branch::Pre2022)
}
fn v_2023_2() -> FormatVersion {
    ver(17, (2023, 2, 0, 0), Branch::Post2022)
}
fn v_2024_6() -> FormatVersion {
    ver(17, (2024, 6, 0, 0), Branch::Post2022)
}
fn v_2024_11() -> FormatVersion {
    ver(17, (2024, 11, 0, 0), Branch::Post2022)
}

fn words(w: &[u32]) -> Vec<u8> {
    w.iter().flat_map(|x| x.to_le_bytes()).collect()
}

fn strg(strings: &[&str]) -> Strg {
    let mut s = Strg::new();
    for x in strings {
        s.push(*x);
    }
    s
}

fn s(i: u32) -> Option<StringRef> {
    Some(StringRef(i))
}

fn align_of(v: FormatVersion) -> usize {
    if v.pads_chunks() {
        16
    } else {
        1
    }
}

/// STRG followed by whatever `f` pushes; chunks are padded as the version dictates.
fn build(
    version: FormatVersion,
    strg: &Strg,
    f: impl FnOnce(&mut FormWriter) -> Result<()>,
) -> Vec<u8> {
    let mut w = FormWriter::new(version, align_of(version));
    w.push(strg).unwrap();
    f(&mut w).unwrap();
    w.finish().unwrap()
}

fn slice_of(file: &[u8], magic: &[u8; 4]) -> ChunkSlice {
    let index = ChunkIndex::parse(file).unwrap();
    let e = index.find(magic).expect("chunk present");
    ChunkSlice {
        start: e.data_offset(),
        end: e.data_offset() + e.size,
    }
}

fn parse<T: ChunkData>(file: &[u8], version: FormatVersion) -> Result<T> {
    let index = ChunkIndex::parse(file)?;
    let cx = ParseCx::new(file, &index, version);
    let slice = slice_of(file, &T::MAGIC);
    T::parse(&cx, slice)
}

/// The version after `T::detect_version` ran from `version`.
fn detect<T: ChunkData>(file: &[u8], version: FormatVersion) -> Result<FormatVersion> {
    let index = ChunkIndex::parse(file)?;
    let cx = ParseCx::new(file, &index, version);
    T::detect_version(&cx, slice_of(file, &T::MAGIC))?;
    Ok(cx.version())
}

fn rt(v: FormatVersion) -> (u32, u32, u32, u32) {
    (
        v.runtime.major,
        v.runtime.minor,
        v.runtime.release,
        v.runtime.build,
    )
}

fn set_word(file: &mut [u8], at: usize, v: u32) {
    file[at..at + 4].copy_from_slice(&v.to_le_bytes());
}

/// Append bytes to the last chunk (and to the FORM) without padding rules.
fn extend_last_chunk(file: &mut Vec<u8>, last_chunk_header: usize, extra: &[u8]) {
    file.extend_from_slice(extra);
    let size = u32::from_le_bytes(
        file[last_chunk_header + 4..last_chunk_header + 8]
            .try_into()
            .unwrap(),
    );
    set_word(file, last_chunk_header + 4, size + extra.len() as u32);
    let form = (file.len() - 8) as u32;
    set_word(file, 4, form);
}

/// Append a raw chunk to a file whose chunks are not padded.
fn append_chunk(mut file: Vec<u8>, magic: &[u8; 4], content: &[u8]) -> Vec<u8> {
    file.extend_from_slice(magic);
    file.extend_from_slice(&(content.len() as u32).to_le_bytes());
    file.extend_from_slice(content);
    let form = (file.len() - 8) as u32;
    set_word(&mut file, 4, form);
    file
}

/// Serialize `value` at `base` with `ChunkWriter`.
fn serialize_at<T: ChunkData>(
    value: &T,
    base: usize,
    version: FormatVersion,
) -> Result<datawin::writer::ChunkOutput> {
    let mut w = ChunkWriter::new(T::MAGIC, base, version);
    value.serialize(&mut w)?;
    Ok(w.finish())
}

/// The three checks described in the module docs. `golden(base, string_addresses)`
/// is the hand-derived chunk content; `relocs` lists (chunk offset, string index)
/// of every string pointer in it.
fn check_case<T: ChunkData + PartialEq + std::fmt::Debug>(
    version: FormatVersion,
    strings: &[&str],
    value: &T,
    golden: impl Fn(u32, &[u32]) -> Vec<u8>,
    relocs: &[(usize, u32)],
) {
    // 1. ChunkWriter at an explicit base, string words left zero.
    let base = 0x40;
    let out = serialize_at(value, base, version).unwrap();
    let zeros = vec![0; strings.len()];
    assert_eq!(
        out.bytes,
        golden(base as u32, &zeros),
        "ChunkWriter bytes at base {base:#x}"
    );
    let expected: Vec<Reloc> = relocs
        .iter()
        .map(|&(at, i)| Reloc {
            at,
            target: Target::String(StringRef(i)),
        })
        .collect();
    assert_eq!(out.relocs, expected, "string relocations");

    // 2. A real file.
    let st = strg(strings);
    let file = build(version, &st, |w| w.push(value));
    let slice = slice_of(&file, &T::MAGIC);
    let index = ChunkIndex::parse(&file).unwrap();
    let cx = ParseCx::new(&file, &index, version);
    let addrs: Vec<u32> = (0..strings.len() as u32)
        .map(|i| cx.string_address(StringRef(i)).unwrap())
        .collect();
    assert_eq!(
        &file[slice.start..slice.end],
        golden(slice.start as u32, &addrs).as_slice(),
        "file content"
    );

    // 3. Parse.
    assert_eq!(&T::parse(&cx, slice).unwrap(), value);
}

fn is_parse_err<T>(r: Result<T>) -> bool {
    matches!(r, Err(Error::Parse { .. }))
}

fn is_unsupported<T>(r: Result<T>, chunk: &str) -> bool {
    matches!(r, Err(Error::Unsupported { chunk: c, .. }) if c == chunk)
}

// ---- SOND -------------------------------------------------------------------

/// Bytecode 14, regular sound: the group id is stored
/// (Models/UndertaleSound.cs:176-177, :201-203).
#[test]
fn sond_bytecode_14_regular_group_id() {
    let value = Sond {
        sounds: vec![Some(SoundEntry {
            name: s(0),
            flags: 0x64,
            type_name: s(1),
            file_name: s(2),
            effects: 0,
            volume: 1.0,
            pitch: 0.5,
            group: SoundGroup::AudioGroup(0),
            audio_id: 7,
            audio_length: None,
        })],
    };
    check_case(
        v_gms1_old(),
        &["snd", ".ogg", "snd.ogg"],
        &value,
        |b, a| words(&[1, b + 8, a[0], 0x64, a[1], a[2], 0, F1, FH, 0, 7]),
        &[(8, 0), (16, 1), (20, 2)],
    );
}

/// Bytecode 15, legacy sounds: the preload flag is stored instead of a group
/// (Models/UndertaleSound.cs:178-179, :206-211). Null strings are zero words.
#[test]
fn sond_bytecode_15_preload_two_sounds() {
    let value = Sond {
        sounds: vec![
            Some(SoundEntry {
                name: s(0),
                flags: 0,
                type_name: s(1),
                file_name: None,
                effects: 1,
                volume: 1.0,
                pitch: 1.0,
                group: SoundGroup::Preload(true),
                audio_id: 3,
                audio_length: None,
            }),
            Some(SoundEntry {
                name: None,
                flags: 1,
                type_name: None,
                file_name: None,
                effects: 0,
                volume: 0.5,
                pitch: -1.0,
                group: SoundGroup::Preload(false),
                audio_id: -1,
                audio_length: None,
            }),
        ],
    };
    check_case(
        v_gms1(15),
        &["a", ".wav"],
        &value,
        |b, a| {
            let mut v = words(&[2, b + 12, b + 48]);
            v.extend(words(&[a[0], 0, a[1], 0, 1, F1, F1, 1, 3]));
            v.extend(words(&[0, 1, 0, 0, 0, FH, FN1, 0, 0xffff_ffff]));
            v
        },
        &[(12, 0), (20, 1)],
    );
}

/// Bytecode 16 (Undertale): regular sound in a non-builtin audio group.
#[test]
fn sond_bytecode_16_regular_other_group() {
    let value = Sond {
        sounds: vec![Some(SoundEntry {
            name: s(0),
            flags: 0x65,
            type_name: s(1),
            file_name: s(2),
            effects: 0,
            volume: 1.0,
            pitch: 1.0,
            group: SoundGroup::AudioGroup(2),
            audio_id: 100,
            audio_length: None,
        })],
    };
    check_case(
        v_gms1(16),
        &["mus", ".ogg", "mus.ogg"],
        &value,
        |b, a| words(&[1, b + 8, a[0], 0x65, a[1], a[2], 0, F1, F1, 2, 100]),
        &[(8, 0), (16, 1), (20, 2)],
    );
}

/// Bytecode 17, GameMaker 2.3.6: the 36-byte sound.
#[test]
fn sond_bytecode_17_before_2024_6() {
    let value = Sond {
        sounds: vec![Some(SoundEntry {
            name: s(0),
            flags: 0x64,
            type_name: s(1),
            file_name: s(2),
            effects: 0,
            volume: 1.0,
            pitch: 0.5,
            group: SoundGroup::AudioGroup(0),
            audio_id: 5,
            audio_length: None,
        })],
    };
    check_case(
        v_2_3_6(),
        &["snd", ".ogg", "snd.ogg"],
        &value,
        |b, a| words(&[1, b + 8, a[0], 0x64, a[1], a[2], 0, F1, FH, 0, 5]),
        &[(8, 0), (16, 1), (20, 2)],
    );
}

/// 2024.6 adds `AudioLength`: sounds are 40 bytes (Models/UndertaleSound.cs:186-187, :222-223).
#[test]
fn sond_2024_6_audio_length() {
    let value = Sond {
        sounds: vec![
            Some(SoundEntry {
                name: s(0),
                flags: 0x64,
                type_name: s(1),
                file_name: s(2),
                effects: 0,
                volume: 1.0,
                pitch: 1.0,
                group: SoundGroup::AudioGroup(0),
                audio_id: 1,
                audio_length: Some(2.5),
            }),
            Some(SoundEntry {
                name: None,
                flags: 0x64,
                type_name: None,
                file_name: None,
                effects: 0,
                volume: 1.0,
                pitch: 1.0,
                group: SoundGroup::AudioGroup(0),
                audio_id: 2,
                audio_length: Some(0.5),
            }),
        ],
    };
    check_case(
        v_2024_6(),
        &["a", ".ogg", "a.ogg"],
        &value,
        |b, a| {
            let mut v = words(&[2, b + 12, b + 52]);
            v.extend(words(&[a[0], 0x64, a[1], a[2], 0, F1, F1, 0, 1, F25]));
            v.extend(words(&[0, 0x64, 0, 0, 0, F1, F1, 0, 2, FH]));
            v
        },
        &[(12, 0), (20, 1), (24, 2)],
    );
}

/// 2024.11 null slots: zero pointer, no object, and the slot keeps its index.
#[test]
fn sond_null_slots() {
    let snd = || SoundEntry {
        name: s(0),
        flags: 0x64,
        type_name: None,
        file_name: None,
        effects: 0,
        volume: 1.0,
        pitch: 1.0,
        group: SoundGroup::AudioGroup(0),
        audio_id: 0,
        audio_length: Some(0.5),
    };
    let value = Sond {
        sounds: vec![Some(snd()), None, Some(snd())],
    };
    check_case(
        v_2024_11(),
        &["a"],
        &value,
        |b, a| {
            let mut v = words(&[3, b + 16, 0, b + 56]);
            v.extend(words(&[a[0], 0x64, 0, 0, 0, F1, F1, 0, 0, FH]));
            v.extend(words(&[a[0], 0x64, 0, 0, 0, F1, F1, 0, 0, FH]));
            v
        },
        &[(16, 0), (56, 0)],
    );
}

/// An empty list is just the count.
#[test]
fn sond_empty() {
    check_case(
        v_2_3_6(),
        &[],
        &Sond { sounds: vec![] },
        |_, _| words(&[0]),
        &[],
    );
}

/// Float payloads (even NaNs) survive a round trip bit for bit.
#[test]
fn sond_nan_bits_round_trip() {
    let st = strg(&["a"]);
    let value = Sond {
        sounds: vec![Some(SoundEntry {
            name: s(0),
            flags: 0x64,
            type_name: None,
            file_name: None,
            effects: 0,
            volume: f32::from_bits(0x7fc0_1234),
            pitch: f32::from_bits(0xffc0_0001),
            group: SoundGroup::AudioGroup(0),
            audio_id: 0,
            audio_length: None,
        })],
    };
    let file = build(v_2_3_6(), &st, |w| w.push(&value));
    let slice = slice_of(&file, b"SOND");
    let parsed: Sond = parse(&file, v_2_3_6()).unwrap();
    let out = serialize_at(&parsed, slice.start, v_2_3_6()).unwrap();
    assert_eq!(out.bytes.len(), slice.len());
    let sound = parsed.sounds[0].as_ref().unwrap();
    assert_eq!(sound.volume.to_bits(), 0x7fc0_1234);
    assert_eq!(sound.pitch.to_bits(), 0xffc0_0001);
    assert_eq!(&out.bytes[28..32], &0x7fc0_1234u32.to_le_bytes());
    assert_eq!(&out.bytes[32..36], &0xffc0_0001u32.to_le_bytes());
}

#[test]
fn sond_refuses_bad_files() {
    // Undertale-like: bytecode 16, builtin group 0.
    let st = strg(&["mus", ".ogg", "mus.ogg"]);
    let value = Sond {
        sounds: vec![Some(SoundEntry {
            name: s(0),
            flags: 0x64,
            type_name: s(1),
            file_name: s(2),
            effects: 0,
            volume: 1.0,
            pitch: 1.0,
            group: SoundGroup::AudioGroup(1),
            audio_id: 4,
            audio_length: None,
        })],
    };
    let v = v_gms1(16);
    let good = build(v, &st, |w| w.push(&value));
    let at = slice_of(&good, b"SOND").start;
    assert!(parse::<Sond>(&good, v).is_ok());
    // Offsets in the object: pointer table 8, name 8, flags 12, ..., group 36, audio 40.
    let (group, audio) = (at + 8 + 28, at + 8 + 32);

    // Resource ids below -1 are refused (UndertaleIO.cs:103-109).
    let mut f = good.clone();
    set_word(&mut f, group, 0xffff_fffe);
    assert!(is_parse_err(parse::<Sond>(&f, v)));

    // The audio file id goes through UndertaleResourceById only in the builtin
    // group (0 here); in another group a raw Int32 is read (Models/UndertaleSound.cs:213-220).
    let mut f = good.clone();
    set_word(&mut f, audio, 0xffff_fffb);
    assert_eq!(
        parse::<Sond>(&f, v).unwrap().sounds[0]
            .as_ref()
            .unwrap()
            .audio_id,
        -5
    );
    set_word(&mut f, group, 0);
    assert!(is_parse_err(parse::<Sond>(&f, v)));

    // The builtin group is 1 before GMS 1.0.1250 (UndertaleData.cs:625-630): the same
    // bytes with group 0 are then not builtin, with group 1 they are.
    let old = v_gms1_old();
    assert!(parse::<Sond>(&f, old).is_ok());
    let mut f = good.clone();
    set_word(&mut f, audio, 0xffff_fffb);
    assert!(is_parse_err(parse::<Sond>(&f, old)));

    // An object that is not where its pointer says.
    let mut f = good.clone();
    set_word(&mut f, at + 4, (at + 9) as u32);
    assert!(is_parse_err(parse::<Sond>(&f, v)));

    // A string pointer that is not a STRG entry.
    let mut f = good.clone();
    set_word(&mut f, at + 8, 3);
    assert!(is_parse_err(parse::<Sond>(&f, v)));

    // A legacy preload flag must be 0 or 1 (UndertaleIO.cs:366-375).
    let legacy = Sond {
        sounds: vec![Some(SoundEntry {
            name: s(0),
            flags: 0,
            type_name: None,
            file_name: None,
            effects: 0,
            volume: 1.0,
            pitch: 1.0,
            group: SoundGroup::Preload(true),
            audio_id: 0,
            audio_length: None,
        })],
    };
    let mut f = build(v, &st, |w| w.push(&legacy));
    assert!(parse::<Sond>(&f, v).is_ok());
    set_word(&mut f, at + 8 + 28, 2);
    assert!(is_parse_err(parse::<Sond>(&f, v)));

    // Bytes after the objects in a format that does not pad chunks.
    let mut f = good.clone();
    let header = f.len() - (slice_of(&good, b"SOND").len() + 8);
    extend_last_chunk(&mut f, header, &[0, 0, 0, 0]);
    assert!(is_parse_err(parse::<Sond>(&f, v)));

    // A chunk too short for its count.
    let f = assemble_form(&[
        OutputChunk {
            magic: *b"STRG",
            data: words(&[0]),
        },
        OutputChunk {
            magic: *b"SOND",
            data: vec![],
        },
    ])
    .unwrap();
    assert!(is_parse_err(parse::<Sond>(&f, v)));
}

/// In a padded format only zero alignment padding may follow the objects.
#[test]
fn sond_padding_must_be_zero() {
    let st = strg(&["a"]);
    let value = Sond {
        sounds: vec![Some(SoundEntry {
            name: s(0),
            flags: 0x64,
            type_name: None,
            file_name: None,
            effects: 0,
            volume: 1.0,
            pitch: 1.0,
            group: SoundGroup::AudioGroup(0),
            audio_id: 0,
            audio_length: None,
        })],
    };
    let v = v_2_3_6();
    let mut f = build(v, &st, |w| {
        w.push(&value)?;
        w.push(&Path { paths: vec![] })
    });
    let slice = slice_of(&f, b"SOND");
    // 4 + 4 + 36 content bytes from a start that is 8 mod 16: 12 bytes of padding.
    assert_eq!(slice.len(), 48 + 8);
    assert!(parse::<Sond>(&f, v).is_ok());
    f[slice.end - 1] = 1;
    assert!(is_parse_err(parse::<Sond>(&f, v)));
}

#[test]
fn sond_serialize_refuses_inconsistent_values() {
    let write = |entry: SoundEntry, v: FormatVersion| {
        serialize_at(
            &Sond {
                sounds: vec![Some(entry)],
            },
            0x40,
            v,
        )
        .map(|_| ())
    };
    // Regular flags need a group id, other flags the preload flag.
    assert!(write(
        SoundEntry {
            name: None,
            flags: 0x64,
            type_name: None,
            file_name: None,
            effects: 0,
            volume: 1.0,
            pitch: 1.0,
            group: SoundGroup::Preload(true),
            audio_id: 0,
            audio_length: None
        },
        v_2_3_6()
    )
    .is_err());
    assert!(write(
        SoundEntry {
            name: None,
            flags: 0,
            type_name: None,
            file_name: None,
            effects: 0,
            volume: 1.0,
            pitch: 1.0,
            group: SoundGroup::AudioGroup(0),
            audio_id: 0,
            audio_length: None
        },
        v_2_3_6()
    )
    .is_err());
    // AudioLength exists exactly from 2024.6.
    assert!(write(
        SoundEntry {
            name: None,
            flags: 0x64,
            type_name: None,
            file_name: None,
            effects: 0,
            volume: 1.0,
            pitch: 1.0,
            group: SoundGroup::AudioGroup(0),
            audio_id: 0,
            audio_length: Some(1.0)
        },
        v_2_3_6()
    )
    .is_err());
    assert!(write(
        SoundEntry {
            name: None,
            flags: 0x64,
            type_name: None,
            file_name: None,
            effects: 0,
            volume: 1.0,
            pitch: 1.0,
            group: SoundGroup::AudioGroup(0),
            audio_id: 0,
            audio_length: None
        },
        v_2024_6()
    )
    .is_err());
}

fn sound_at_2024_6(audio_length: f32) -> Sond {
    Sond {
        sounds: vec![Some(SoundEntry {
            name: None,
            flags: 0x64,
            type_name: None,
            file_name: None,
            effects: 0,
            volume: 1.0,
            pitch: 1.0,
            group: SoundGroup::AudioGroup(0),
            audio_id: 0,
            audio_length: Some(audio_length),
        })],
    }
}

fn two_sounds(v: FormatVersion) -> Sond {
    let len = v.is_at_least(2024, 6, 0, 0).then_some(1.0);
    let one = || SoundEntry {
        name: None,
        flags: 0x64,
        type_name: None,
        file_name: None,
        effects: 0,
        volume: 1.0,
        pitch: 1.0,
        group: SoundGroup::AudioGroup(0),
        audio_id: 0,
        audio_length: len,
    };
    Sond {
        sounds: vec![Some(one()), Some(one())],
    }
}

/// `CheckForGM2024_6` (UndertaleChunks.cs:407-455).
#[test]
fn sond_probe_2024_6() {
    let st = strg(&[]);
    // Two sounds 40 bytes apart: the first one's old end is 4 below the next start.
    let f = build(v_2024_6(), &st, |w| w.push(&two_sounds(v_2024_6())));
    assert_eq!(rt(detect::<Sond>(&f, v_2023_2()).unwrap()), (2024, 6, 0, 0));
    // Two sounds 36 bytes apart: still 2023.2.
    let f = build(v_2023_2(), &st, |w| w.push(&two_sounds(v_2023_2())));
    assert_eq!(rt(detect::<Sond>(&f, v_2023_2()).unwrap()), (2023, 2, 0, 0));
    // The check applies only to non-LTS 2023.2+ below 2024.6.
    let f = build(v_2024_6(), &st, |w| w.push(&two_sounds(v_2024_6())));
    let lts = ver(17, (2023, 2, 0, 0), Branch::Lts2022);
    assert_eq!(rt(detect::<Sond>(&f, lts).unwrap()), (2023, 2, 0, 0));
    let pre = ver(17, (2, 3, 6, 0), Branch::Pre2022);
    assert_eq!(rt(detect::<Sond>(&f, pre).unwrap()), (2, 3, 6, 0));
    // The branch is not touched by SetGMS2Version.
    assert_eq!(
        detect::<Sond>(&f, v_2023_2()).unwrap().branch,
        Branch::Post2022
    );

    // One sound: a nonzero value where the old end-of-sound padding is. The SOND
    // chunk must be followed by another chunk so that it is padded with zeros.
    let with_next = |len: f32, v: FormatVersion| {
        build(v, &st, |w| {
            w.push(&sound_at_2024_6(len))?;
            w.push(&Path { paths: vec![] })
        })
    };
    let f = with_next(0.5, v_2024_6());
    assert_eq!(rt(detect::<Sond>(&f, v_2023_2()).unwrap()), (2024, 6, 0, 0));
    // UMT cannot tell a single 2024.6 sound with `AudioLength` 0.0 from a 2023.2
    // one; the probe reproduces that.
    let f = with_next(0.0, v_2024_6());
    assert_eq!(rt(detect::<Sond>(&f, v_2023_2()).unwrap()), (2023, 2, 0, 0));
}

/// A single sound whose end is not at 4 mod 16 is an error (UndertaleChunks.cs:446-449).
#[test]
fn sond_probe_single_sound_alignment() {
    // Content at 16: count at 16, pointer at 20, sound at 24, its old end at 60.
    let mut content = words(&[1, 24]);
    content.extend(vec![0; 36]);
    let f = assemble_form(&[OutputChunk {
        magic: *b"SOND",
        data: content,
    }])
    .unwrap();
    assert!(is_parse_err(detect::<Sond>(&f, v_2023_2())));

    // Sound at 32: old end at 68, 4 mod 16. A nonzero word there is 2024.6.
    let mut content = words(&[1, 32, 0, 0]);
    content.extend(vec![0; 36]);
    content.extend(words(&[F1]));
    let f = assemble_form(&[OutputChunk {
        magic: *b"SOND",
        data: content,
    }])
    .unwrap();
    assert_eq!(rt(detect::<Sond>(&f, v_2023_2()).unwrap()), (2024, 6, 0, 0));
}

/// A zero pointer in a GMS2 list raises the version to 2024.11
/// (UndertaleLists.cs:597-632); before GMS2 it only warns.
#[test]
fn sond_probe_null_slot_means_2024_11() {
    let st = strg(&[]);
    let value = |v: FormatVersion| {
        let mut sounds = two_sounds(v).sounds;
        sounds.insert(1, None);
        Sond { sounds }
    };
    let f = build(v_2024_6(), &st, |w| w.push(&value(v_2024_6())));
    assert_eq!(
        rt(detect::<Sond>(&f, v_2024_6()).unwrap()),
        (2024, 11, 0, 0)
    );
    let f = build(v_gms1(15), &st, |w| {
        w.push(&Sond {
            sounds: vec![None, None],
        })
    });
    assert_eq!(rt(detect::<Sond>(&f, v_gms1(15)).unwrap()), (1, 0, 0, 1804));
}

/// `UndertaleResourceById.PostUnserialize` (UndertaleIO.cs:111-139): a reference
/// to a removed AUDO or AGRP slot raises a GMS2 file to 2024.11.
#[test]
fn sond_probe_reference_to_removed_slot() {
    let st = strg(&[]);
    let v = v_2024_6();
    let ref_sound = |group: i32, audio: i32| Sond {
        sounds: vec![Some(SoundEntry {
            name: None,
            flags: 0x64,
            type_name: None,
            file_name: None,
            effects: 0,
            volume: 1.0,
            pitch: 1.0,
            group: SoundGroup::AudioGroup(group),
            audio_id: audio,
            audio_length: Some(1.0),
        })],
    };
    let audo = Audo {
        entries: vec![Some(AudioEntry { data: vec![1] }), None],
    };
    let file = |sond: &Sond| {
        build(v, &st, |w| {
            w.push(sond)?;
            w.push(&audo)
        })
    };
    // audio id 1 is the removed slot, 0 is present, 7 is out of range.
    assert_eq!(
        rt(detect::<Sond>(&file(&ref_sound(0, 1)), v).unwrap()),
        (2024, 11, 0, 0)
    );
    assert_eq!(
        rt(detect::<Sond>(&file(&ref_sound(0, 0)), v).unwrap()),
        (2024, 6, 0, 0)
    );
    assert_eq!(
        rt(detect::<Sond>(&file(&ref_sound(0, 7)), v).unwrap()),
        (2024, 6, 0, 0)
    );
    assert_eq!(
        rt(detect::<Sond>(&file(&ref_sound(0, -1)), v).unwrap()),
        (2024, 6, 0, 0)
    );
    // A non-builtin group reads the audio id as a raw Int32: no resolution.
    assert_eq!(
        rt(detect::<Sond>(&file(&ref_sound(1, 1)), v).unwrap()),
        (2024, 6, 0, 0)
    );

    // Audio group references: an AGRP with a removed slot...
    let agrp_removed = append_chunk(
        build(v, &st, |w| {
            w.push(&ref_sound(1, 0))?;
            w.push(&Audo {
                entries: vec![Some(AudioEntry { data: vec![1] })],
            })
        }),
        b"AGRP",
        &words(&[2, 0x1000, 0]),
    );
    assert_eq!(
        rt(detect::<Sond>(&agrp_removed, v).unwrap()),
        (2024, 11, 0, 0)
    );
    // ... and the special case of an empty AGRP and the builtin group id
    // (UndertaleIO.cs:116-120): no removed slot is inferred, whatever the id.
    let agrp_empty = |group| {
        append_chunk(
            build(v, &st, |w| {
                w.push(&ref_sound(group, 0))?;
                w.push(&Audo {
                    entries: vec![Some(AudioEntry { data: vec![1] })],
                })
            }),
            b"AGRP",
            &words(&[0]),
        )
    };
    assert_eq!(
        rt(detect::<Sond>(&agrp_empty(0), v).unwrap()),
        (2024, 6, 0, 0)
    );
    assert_eq!(
        rt(detect::<Sond>(&agrp_empty(3), v).unwrap()),
        (2024, 6, 0, 0)
    );
}

// ---- AUDO -------------------------------------------------------------------

fn audio(bytes: &[u8]) -> Option<AudioEntry> {
    Some(AudioEntry {
        data: bytes.to_vec(),
    })
}

/// Objects are padded to 4 (absolute) except the one in the last slot
/// (Models/UndertaleEmbeddedAudio.cs:31-35; UndertaleLists.cs:474-483).
#[test]
fn audo_padding_between_objects() {
    let value = Audo {
        entries: vec![audio(&[1, 2, 3]), audio(&[4, 5, 6, 7]), audio(&[8])],
    };
    let golden = |b: u32, _: &[u32]| {
        let mut v = words(&[3, b + 16, b + 24, b + 32]);
        v.extend([3, 0, 0, 0, 1, 2, 3, 0]); // length 3, bytes, one pad byte
        v.extend([4, 0, 0, 0, 4, 5, 6, 7]); // already aligned
        v.extend([1, 0, 0, 0, 8]); // last object: no padding
        v
    };
    for v in [v_gms1(15), v_gms1(16), v_2_3_6(), v_2024_6()] {
        check_case(v, &[], &value, golden, &[]);
    }
}

#[test]
fn audo_last_object_gets_no_padding() {
    let value = Audo {
        entries: vec![audio(&[1, 2, 3])],
    };
    check_case(
        v_2_3_6(),
        &[],
        &value,
        |b, _| {
            let mut v = words(&[1, b + 8]);
            v.extend([3, 0, 0, 0, 1, 2, 3]);
            v
        },
        &[],
    );
}

/// "Last" is the last slot, present or not (UndertaleLists.cs:476-483): an object
/// before a trailing null slot is padded.
#[test]
fn audo_null_slots() {
    check_case(
        v_2024_11(),
        &[],
        &Audo {
            entries: vec![audio(&[1, 2, 3]), None],
        },
        |b, _| {
            let mut v = words(&[2, b + 12, 0]);
            v.extend([3, 0, 0, 0, 1, 2, 3, 0]);
            v
        },
        &[],
    );
    check_case(
        v_2024_11(),
        &[],
        &Audo {
            entries: vec![None, audio(&[9])],
        },
        |b, _| {
            let mut v = words(&[2, 0, b + 12]);
            v.extend([1, 0, 0, 0, 9]);
            v
        },
        &[],
    );
    check_case(
        v_2024_11(),
        &[],
        &Audo {
            entries: vec![audio(&[]), audio(&[])],
        },
        |b, _| words(&[2, b + 12, b + 16, 0, 0]),
        &[],
    );
}

#[test]
fn audo_empty() {
    check_case(
        v_2_3_6(),
        &[],
        &Audo { entries: vec![] },
        |_, _| words(&[0]),
        &[],
    );
}

#[test]
fn audo_refuses_bad_files() {
    let st = strg(&[]);
    let value = Audo {
        entries: vec![audio(&[1, 2, 3]), audio(&[4])],
    };
    let v = v_2_3_6();
    let good = build(v, &st, |w| w.push(&value));
    let at = slice_of(&good, b"AUDO").start;
    assert!(parse::<Audo>(&good, v).is_ok());
    // Padding after the first object (header 12 bytes, length 4, 3 bytes).
    let mut f = good.clone();
    f[at + 12 + 4 + 3] = 1;
    assert!(is_parse_err(parse::<Audo>(&f, v)));
    // A length that runs past the chunk.
    let mut f = good.clone();
    set_word(&mut f, at + 12, 1000);
    assert!(is_parse_err(parse::<Audo>(&f, v)));
    // A misplaced object.
    let mut f = good.clone();
    set_word(&mut f, at + 8, (at + 13) as u32);
    assert!(is_parse_err(parse::<Audo>(&f, v)));
    // The accessor by slot.
    let audo: Audo = parse(&good, v).unwrap();
    assert_eq!(audo.audio_data(0), Some(&[1u8, 2, 3][..]));
    assert_eq!(audo.audio_data(2), None);
}

/// AUDO's own null scan runs in UMT's real pass (UndertaleLists.cs:505-520).
#[test]
fn audo_probe_null_slot_means_2024_11() {
    let st = strg(&[]);
    let f = build(v_2_3_6(), &st, |w| {
        w.push(&Audo {
            entries: vec![None, audio(&[1])],
        })
    });
    assert_eq!(rt(detect::<Audo>(&f, v_2_3_6()).unwrap()), (2024, 11, 0, 0));
    let f = build(v_2_3_6(), &st, |w| {
        w.push(&Audo {
            entries: vec![audio(&[1])],
        })
    });
    assert_eq!(rt(detect::<Audo>(&f, v_2_3_6()).unwrap()), (2, 3, 6, 0));
}

// ---- PATH -------------------------------------------------------------------

fn path_value() -> Path {
    Path {
        paths: vec![
            Some(PathEntry {
                name: s(0),
                is_smooth: true,
                is_closed: false,
                precision: 4,
                points: vec![
                    PathPoint {
                        x: 1.0,
                        y: 2.0,
                        speed: 1.0,
                    },
                    PathPoint {
                        x: 0.5,
                        y: -1.0,
                        speed: 2.0,
                    },
                ],
            }),
            Some(PathEntry {
                name: None,
                is_smooth: false,
                is_closed: true,
                precision: 8,
                points: vec![],
            }),
        ],
    }
}

/// The layout does not depend on the bytecode version (Models/UndertalePath.cs:93-110).
#[test]
fn path_all_bytecode_versions() {
    for v in [v_gms1_old(), v_gms1(15), v_gms1(16), v_2_3_6(), v_2024_6()] {
        check_case(
            v,
            &["path"],
            &path_value(),
            |b, a| {
                let mut w = words(&[2, b + 12, b + 56]);
                w.extend(words(&[a[0], 1, 0, 4, 2, F1, F2, F1, FH, FN1, F2]));
                w.extend(words(&[0, 0, 1, 8, 0]));
                w
            },
            &[(12, 0)],
        );
    }
}

#[test]
fn path_null_slot_and_empty() {
    check_case(
        v_2024_11(),
        &[],
        &Path {
            paths: vec![
                None,
                Some(PathEntry {
                    name: None,
                    is_smooth: false,
                    is_closed: false,
                    precision: 4,
                    points: vec![],
                }),
            ],
        },
        |b, _| words(&[2, 0, b + 12, 0, 0, 0, 4, 0]),
        &[],
    );
    check_case(
        v_2_3_6(),
        &[],
        &Path { paths: vec![] },
        |_, _| words(&[0]),
        &[],
    );
}

#[test]
fn path_refuses_bad_files() {
    let st = strg(&["path"]);
    let v = v_gms1(15);
    let good = build(v, &st, |w| w.push(&path_value()));
    let at = slice_of(&good, b"PATH").start;
    assert!(parse::<Path>(&good, v).is_ok());
    // Booleans are 0 or 1.
    let mut f = good.clone();
    set_word(&mut f, at + 12 + 4, 2);
    assert!(is_parse_err(parse::<Path>(&f, v)));
    let mut f = good.clone();
    set_word(&mut f, at + 12 + 8, 5);
    assert!(is_parse_err(parse::<Path>(&f, v)));
    // A point count that does not fit in the chunk.
    let mut f = good.clone();
    set_word(&mut f, at + 12 + 16, 1_000_000);
    assert!(is_parse_err(parse::<Path>(&f, v)));
    // A misplaced second object.
    let mut f = good.clone();
    set_word(&mut f, at + 8, (at + 57) as u32);
    assert!(is_parse_err(parse::<Path>(&f, v)));
}

#[test]
fn path_probe_null_slot_means_2024_11() {
    let st = strg(&[]);
    let f = build(v_2_3_6(), &st, |w| w.push(&Path { paths: vec![None] }));
    assert_eq!(rt(detect::<Path>(&f, v_2_3_6()).unwrap()), (2024, 11, 0, 0));
}

// ---- TMLN -------------------------------------------------------------------

fn action_one() -> TimelineAction {
    TimelineAction {
        lib_id: 1,
        id: 603,
        kind: 7,
        use_relative: false,
        is_question: false,
        use_apply_to: true,
        exe_type: 2,
        action_name: s(1),
        code_id: 4,
        argument_count: 1,
        who: -1,
        relative: false,
        is_not: false,
        unknown_always_zero: 0,
    }
}

fn action_two() -> TimelineAction {
    TimelineAction {
        lib_id: 10,
        id: 20,
        kind: 30,
        use_relative: true,
        is_question: true,
        use_apply_to: false,
        exe_type: 40,
        action_name: None,
        code_id: -1,
        argument_count: 50,
        who: -2,
        relative: true,
        is_not: true,
        unknown_always_zero: 60,
    }
}

fn tmln_value() -> Tmln {
    Tmln {
        timelines: vec![Some(TimelineEntry {
            name: s(0),
            moments: vec![
                TimelineMoment {
                    step: 5,
                    actions: vec![Some(action_one())],
                },
                TimelineMoment {
                    step: 10,
                    actions: vec![Some(action_two()), None],
                },
            ],
        })],
    }
}

/// Models/UndertaleTimeline.cs:99-118: name, moment count, all (step, pointer)
/// pairs, then the action lists the pointers point at.
#[test]
fn tmln_layout_on_every_bytecode_version() {
    for v in [v_gms1(15), v_gms1(16), v_2_3_6()] {
        check_case(
            v,
            &["t", ""],
            &tmln_value(),
            |b, a| {
                let mut w = words(&[1, b + 8, a[0], 2, 5, b + 32, 10, b + 96]);
                // list 0 at b+32: one action at b+40
                w.extend(words(&[1, b + 40]));
                w.extend(words(&[
                    1,
                    603,
                    7,
                    0,
                    0,
                    1,
                    2,
                    a[1],
                    4,
                    1,
                    0xffff_ffff,
                    0,
                    0,
                    0,
                ]));
                // list 1 at b+96: an action at b+108 and a null slot
                w.extend(words(&[2, b + 108, 0]));
                w.extend(words(&[
                    10,
                    20,
                    30,
                    1,
                    1,
                    0,
                    40,
                    0,
                    0xffff_ffff,
                    50,
                    0xffff_fffe,
                    1,
                    1,
                    60,
                ]));
                w
            },
            &[(8, 0), (68, 1)],
        );
    }
}

#[test]
fn tmln_null_slot_empty_timeline_and_empty_action_list() {
    check_case(
        v_2024_11(),
        &[],
        &Tmln {
            timelines: vec![
                None,
                Some(TimelineEntry {
                    name: None,
                    moments: vec![],
                }),
            ],
        },
        |b, _| words(&[2, 0, b + 12, 0, 0]),
        &[],
    );
    check_case(
        v_2_3_6(),
        &[],
        &Tmln {
            timelines: vec![Some(TimelineEntry {
                name: None,
                moments: vec![TimelineMoment {
                    step: 1,
                    actions: vec![],
                }],
            })],
        },
        |b, _| words(&[1, b + 8, 0, 1, 1, b + 24, 0]),
        &[],
    );
    check_case(
        v_gms1(15),
        &[],
        &Tmln { timelines: vec![] },
        |_, _| words(&[0]),
        &[],
    );
}

#[test]
fn tmln_refuses_bad_files() {
    let st = strg(&["t", ""]);
    let v = v_2_3_6();
    let good = build(v, &st, |w| w.push(&tmln_value()));
    let at = slice_of(&good, b"TMLN").start;
    assert!(parse::<Tmln>(&good, v).is_ok());
    // "Invalid action list pointer" (Models/UndertaleTimeline.cs:139-140).
    let mut f = good.clone();
    set_word(&mut f, at + 8 + 12, (at + 33) as u32);
    assert!(is_parse_err(parse::<Tmln>(&f, v)));
    // A negative moment count.
    let mut f = good.clone();
    set_word(&mut f, at + 8 + 4, 0xffff_ffff);
    assert!(is_parse_err(parse::<Tmln>(&f, v)));
    // A moment count that does not fit.
    let mut f = good.clone();
    set_word(&mut f, at + 8 + 4, 1_000_000);
    assert!(is_parse_err(parse::<Tmln>(&f, v)));
    // Action booleans are 0 or 1; the first action starts at 40, use_relative is at +12.
    let mut f = good.clone();
    set_word(&mut f, at + 40 + 12, 3);
    assert!(is_parse_err(parse::<Tmln>(&f, v)));
    // Code ids below -1 (UndertaleIO.cs:103-109); code_id is at +32.
    let mut f = good.clone();
    set_word(&mut f, at + 40 + 32, 0xffff_fffe);
    assert!(is_parse_err(parse::<Tmln>(&f, v)));
}

#[test]
fn tmln_probes() {
    let st = strg(&["t", ""]);
    let v = v_2_3_6();
    // A removed timeline slot.
    let f = build(v, &st, |w| {
        w.push(&Tmln {
            timelines: vec![None, tmln_value().timelines[0].clone()],
        })
    });
    assert_eq!(rt(detect::<Tmln>(&f, v).unwrap()), (2024, 11, 0, 0));
    // A removed action slot (the nested list's own scan).
    let f = build(v, &st, |w| w.push(&tmln_value()));
    assert_eq!(rt(detect::<Tmln>(&f, v).unwrap()), (2024, 11, 0, 0));
    // No removed slot anywhere.
    let mut value = tmln_value();
    value.timelines[0].as_mut().unwrap().moments[1]
        .actions
        .pop();
    let f = build(v, &st, |w| w.push(&value));
    assert_eq!(rt(detect::<Tmln>(&f, v).unwrap()), (2, 3, 6, 0));
    // An action whose code id names a removed CODE slot (real pass in UMT). The
    // unaligned file has CODE appended last.
    let f = build_unpadded(v, &st, &value);
    let with_code = |slots: &[u32]| {
        let mut c = vec![slots.len() as u32];
        c.extend(slots);
        append_chunk(f.clone(), b"CODE", &words(&c))
    };
    // action_one has code id 4; action_two has -1.
    assert_eq!(
        rt(detect::<Tmln>(&with_code(&[0x100, 0, 0x100, 0x100, 0]), v).unwrap()),
        (2024, 11, 0, 0)
    );
    assert_eq!(
        rt(detect::<Tmln>(&with_code(&[0x100, 0, 0x100, 0x100, 0x100]), v).unwrap()),
        (2, 3, 6, 0)
    );
    // Out of range ids are only a warning in UMT.
    assert_eq!(
        rt(detect::<Tmln>(&with_code(&[0x100]), v).unwrap()),
        (2, 3, 6, 0)
    );
}

fn build_unpadded(version: FormatVersion, st: &Strg, value: &Tmln) -> Vec<u8> {
    let mut w = FormWriter::new(version, 1);
    w.push(st).unwrap();
    w.push(value).unwrap();
    w.finish().unwrap()
}

// ---- ACRV -------------------------------------------------------------------

fn bez(x0: f32, y0: f32, x1: f32, y1: f32) -> Option<BezierHandles> {
    Some(BezierHandles { x0, y0, x1, y1 })
}

fn pt(x: f32, value: f32, bezier: Option<BezierHandles>) -> CurvePoint {
    CurvePoint { x, value, bezier }
}

fn acrv_value(with_bezier: bool) -> Acrv {
    let b = |h: Option<BezierHandles>| if with_bezier { h } else { None };
    Acrv {
        curves: vec![
            Some(AnimationCurve {
                name: s(0),
                graph_type: CurveGraphType(1),
                channels: vec![
                    CurveChannel {
                        name: s(1),
                        curve: CurveType(2),
                        iterations: 8,
                        points: vec![
                            pt(0.0, 0.0, b(bez(1.0, 2.0, 3.0, 4.0))),
                            pt(1.0, 1.0, b(bez(0.5, 0.5, 1.0, 1.0))),
                        ],
                    },
                    CurveChannel {
                        name: None,
                        curve: CurveType(0),
                        iterations: 1,
                        points: vec![],
                    },
                ],
            }),
            None,
        ],
    }
}

/// 2.3.1 and later: 24-byte points (Models/UndertaleAnimationCurve.cs:266-281).
#[test]
fn acrv_points_from_2_3_1() {
    for v in [
        ver(17, (2, 3, 1, 0), Branch::Pre2022),
        v_2_3_6(),
        v_2024_11(),
    ] {
        check_case(
            v,
            &["curve", "channel"],
            &acrv_value(true),
            |b, a| {
                let mut w = words(&[1, 2, b + 16, 0]);
                w.extend(words(&[a[0], 1, 2]));
                w.extend(words(&[a[1], 2, 8, 2]));
                w.extend(words(&[0, 0, F1, F2, F3, F4]));
                w.extend(words(&[F1, F1, FH, FH, F1, F1]));
                w.extend(words(&[0, 0, 1, 0]));
                w
            },
            &[(16, 0), (28, 1)],
        );
    }
}

/// Before 2.3.1: 12-byte points, a zero `u32` in place of the handles
/// (Models/UndertaleAnimationCurve.cs:276-278, :295).
#[test]
fn acrv_points_before_2_3_1() {
    check_case(
        v_2_3_0(),
        &["curve", "channel"],
        &acrv_value(false),
        |b, a| {
            let mut w = words(&[1, 2, b + 16, 0]);
            w.extend(words(&[a[0], 1, 2]));
            w.extend(words(&[a[1], 2, 8, 2]));
            w.extend(words(&[0, 0, 0, F1, F1, 0]));
            w.extend(words(&[0, 0, 1, 0]));
            w
        },
        &[(16, 0), (28, 1)],
    );
}

#[test]
fn acrv_empty_and_header_padding() {
    check_case(
        v_2_3_6(),
        &[],
        &Acrv { curves: vec![] },
        |_, _| words(&[1, 0]),
        &[],
    );

    // The chunk starts at 26, 2 mod 4: two zero bytes pad to 28
    // (UndertaleChunks.cs:2425-2435, :2438-2446).
    let value = Acrv {
        curves: vec![Some(AnimationCurve {
            name: None,
            graph_type: CurveGraphType(0),
            channels: vec![],
        })],
    };
    let out = serialize_at(&value, 26, v_2_3_6()).unwrap();
    let mut golden = vec![0, 0];
    golden.extend(words(&[1, 1, 40, 0, 0, 0]));
    assert_eq!(out.bytes, golden);
    let mut file = assemble_form(&[
        OutputChunk {
            magic: *b"PAD0",
            data: vec![0, 0],
        },
        OutputChunk {
            magic: *b"ACRV",
            data: golden.clone(),
        },
    ])
    .unwrap();
    assert_eq!(slice_of(&file, b"ACRV").start, 26);
    assert_eq!(parse::<Acrv>(&file, v_2_3_6()).unwrap(), value);
    // Padding must be zero.
    file[26] = 1;
    assert!(is_parse_err(parse::<Acrv>(&file, v_2_3_6())));
}

#[test]
fn acrv_refuses_bad_files() {
    let st = strg(&["curve", "channel"]);
    let v = v_2_3_6();
    let good = build(v, &st, |w| w.push(&acrv_value(true)));
    let at = slice_of(&good, b"ACRV").start;
    assert!(parse::<Acrv>(&good, v).is_ok());
    // Version must be 1.
    let mut f = good.clone();
    set_word(&mut f, at, 2);
    assert!(is_parse_err(parse::<Acrv>(&f, v)));
    // A channel count that does not fit.
    let mut f = good.clone();
    set_word(&mut f, at + 24, 1_000_000);
    assert!(is_parse_err(parse::<Acrv>(&f, v)));
    // Pre-2.3.1 points have a zero where UMT skips four bytes: a nonzero word has no field.
    let old = build(v_2_3_0(), &st, |w| w.push(&acrv_value(false)));
    let at = slice_of(&old, b"ACRV").start;
    assert!(parse::<Acrv>(&old, v_2_3_0()).is_ok());
    let mut f = old.clone();
    set_word(&mut f, at + 44 + 8, 9);
    assert!(is_parse_err(parse::<Acrv>(&f, v_2_3_0())));
    // Not GameMaker 2: the chunk is refused (UndertaleChunks.cs:2439-2441).
    assert!(is_unsupported(parse::<Acrv>(&good, v_gms1(16)), "ACRV"));
    assert!(is_unsupported(
        serialize_at(&acrv_value(true), 0x40, v_gms1(16)),
        "ACRV"
    ));
    // Handles exactly from 2.3.1.
    assert!(serialize_at(&acrv_value(true), 0x40, v_2_3_0()).is_err());
    assert!(serialize_at(&acrv_value(false), 0x40, v_2_3_6()).is_err());
    // A chunk too short for its header.
    let f = assemble_form(&[OutputChunk {
        magic: *b"ACRV",
        data: vec![],
    }])
    .unwrap();
    assert!(is_parse_err(parse::<Acrv>(&f, v_2_3_6())));
}

fn curve(name: Option<StringRef>, channels: Vec<CurveChannel>) -> Option<AnimationCurve> {
    Some(AnimationCurve {
        name,
        graph_type: CurveGraphType(0),
        channels,
    })
}

fn channel_with(points: Vec<CurvePoint>) -> CurveChannel {
    CurveChannel {
        name: None,
        curve: CurveType(0),
        iterations: 1,
        points,
    }
}

/// `CheckForGMS2_3_1` (UndertaleChunks.cs:2388-2423), as the code behaves: it reads
/// the first curve's channel count, not a point.
#[test]
fn acrv_probe_chunk_level() {
    let st = strg(&["n"]);
    let from = v_2_3_0();
    // First curve has channels: nonzero word 8 bytes into the curve.
    let f = build(v_2_3_6(), &st, |w| {
        w.push(&Acrv {
            curves: vec![curve(None, vec![channel_with(vec![])])],
        })
    });
    assert_eq!(rt(detect::<Acrv>(&f, from).unwrap()), (2, 3, 1, 0));
    // No channels, and the next word (the second curve's name) is zero.
    let f = build(v_2_3_0(), &st, |w| {
        w.push(&Acrv {
            curves: vec![curve(None, vec![]), curve(None, vec![])],
        })
    });
    assert_eq!(rt(detect::<Acrv>(&f, from).unwrap()), (2, 3, 1, 0));
    // No channels and the next word is nonzero: stays 2.3.0.
    let f = build(v_2_3_0(), &st, |w| {
        w.push(&Acrv {
            curves: vec![curve(None, vec![]), curve(s(0), vec![])],
        })
    });
    assert_eq!(rt(detect::<Acrv>(&f, from).unwrap()), (2, 3, 0, 0));
    // Already 2.3.1: skipped.
    let f = build(v_2_3_6(), &st, |w| {
        w.push(&Acrv {
            curves: vec![curve(None, vec![channel_with(vec![])])],
        })
    });
    assert_eq!(rt(detect::<Acrv>(&f, v_2_3_6()).unwrap()), (2, 3, 6, 0));
    // No curves.
    let f = build(v_2_3_0(), &st, |w| w.push(&Acrv { curves: vec![] }));
    assert_eq!(rt(detect::<Acrv>(&f, from).unwrap()), (2, 3, 0, 0));
}

/// The duplicate check in `Channel.UnserializeChildObjectCount`
/// (Models/UndertaleAnimationCurve.cs:183-228), which looks at the first point of
/// each channel.
#[test]
fn acrv_probe_channel_level() {
    let st = strg(&["n"]);
    let from = v_2_3_0();
    // The first curve has no channels and the second one's name is nonzero, so the
    // chunk-level check stays quiet and the channel check decides.
    let file = |handles: Option<BezierHandles>| {
        build(v_2_3_6(), &st, |w| {
            w.push(&Acrv {
                curves: vec![
                    curve(None, vec![]),
                    curve(s(0), vec![channel_with(vec![pt(0.0, 0.0, handles)])]),
                ],
            })
        })
    };
    // BezierX0 nonzero: 2.3.1.
    assert_eq!(
        rt(detect::<Acrv>(&file(bez(1.0, 0.0, 0.0, 0.0)), from).unwrap()),
        (2, 3, 1, 0)
    );
    // BezierX0 zero and BezierY0 zero: 2.3.1.
    assert_eq!(
        rt(detect::<Acrv>(&file(bez(0.0, 0.0, 1.0, 1.0)), from).unwrap()),
        (2, 3, 1, 0)
    );
    // BezierX0 zero, BezierY0 nonzero: no conclusion.
    assert_eq!(
        rt(detect::<Acrv>(&file(bez(0.0, 1.0, 0.0, 0.0)), from).unwrap()),
        (2, 3, 0, 0)
    );
}

#[test]
fn acrv_probe_null_slot_and_gms2_requirement() {
    let st = strg(&[]);
    let f = build(v_2_3_6(), &st, |w| {
        w.push(&Acrv {
            curves: vec![None, curve(None, vec![])],
        })
    });
    assert_eq!(rt(detect::<Acrv>(&f, v_2_3_6()).unwrap()), (2024, 11, 0, 0));
    assert!(is_unsupported(detect::<Acrv>(&f, v_gms1(16)), "ACRV"));
}

// ---- FEDS -------------------------------------------------------------------

#[test]
fn feds_layout() {
    let value = Feds {
        effects: vec![
            Some(FilterEffect {
                name: s(0),
                value: s(1),
            }),
            None,
            Some(FilterEffect {
                name: None,
                value: s(2),
            }),
        ],
    };
    for v in [v_2_3_6(), v_2024_11()] {
        check_case(
            v,
            &["fx_blur", "blur", "v"],
            &value,
            |b, a| words(&[1, 3, b + 20, 0, b + 28, a[0], a[1], 0, a[2]]),
            &[(20, 0), (24, 1), (32, 2)],
        );
    }
    check_case(
        v_2_3_6(),
        &[],
        &Feds { effects: vec![] },
        |_, _| words(&[1, 0]),
        &[],
    );
}

#[test]
fn feds_refusals_and_padding() {
    let st = strg(&["a"]);
    let value = Feds {
        effects: vec![Some(FilterEffect {
            name: s(0),
            value: None,
        })],
    };
    let v = v_2_3_6();
    let good = build(v, &st, |w| w.push(&value));
    let at = slice_of(&good, b"FEDS").start;
    assert!(parse::<Feds>(&good, v).is_ok());
    let mut f = good.clone();
    set_word(&mut f, at, 3);
    assert!(is_parse_err(parse::<Feds>(&f, v)));
    // Not GameMaker 2.
    assert!(is_unsupported(parse::<Feds>(&good, v_gms1(16)), "FEDS"));
    assert!(is_unsupported(
        serialize_at(&value, 0x40, v_gms1(16)),
        "FEDS"
    ));

    // Padding to 4 before the version, as for ACRV (UndertaleChunks.cs:2592-2602).
    let out = serialize_at(&Feds { effects: vec![] }, 26, v).unwrap();
    assert_eq!(out.bytes, [vec![0, 0], words(&[1, 0])].concat());
}

#[test]
fn feds_probe_null_slot_means_2024_11() {
    let st = strg(&[]);
    let f = build(v_2_3_6(), &st, |w| {
        w.push(&Feds {
            effects: vec![None],
        })
    });
    assert_eq!(rt(detect::<Feds>(&f, v_2_3_6()).unwrap()), (2024, 11, 0, 0));
    assert_eq!(
        rt(detect::<Feds>(&f, v_2024_11()).unwrap()),
        (2024, 11, 0, 0)
    );
}
