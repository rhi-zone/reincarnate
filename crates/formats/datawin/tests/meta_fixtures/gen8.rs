//! GEN8 fixtures. Layout: `UndertaleGeneralInfo.Serialize`
//! (`UndertaleGeneralInfo.cs:473-543`).

use crate::support::*;
use datawin::chunks::gen8::{FunctionClassification, Gen8, Gms2Info, InfoFlags};
use datawin::version::BytecodeVersion;
use datawin::RuntimeVersion;

fn bytes16(start: u8) -> [u8; 16] {
    std::array::from_fn(|i| start + i as u8)
}

/// The parameters that vary between the fixtures; everything else is fixed.
#[derive(Clone)]
struct P {
    bytecode: u8,
    version: [u32; 4],
    game_id: u32,
    width: u32,
    height: u32,
    info: u32,
    timestamp: u64,
    port: Option<u32>,
    rooms: Vec<i32>,
    /// The GameMaker 2 tail: the 40 UID bytes, the statistics word.
    tail: Option<(Vec<u8>, u32)>,
}

impl P {
    fn gms1(bytecode: u8) -> Self {
        Self {
            bytecode,
            version: [1, 0, 0, 1763],
            game_id: 4660,
            width: 640,
            height: 480,
            info: 0x9,
            timestamp: 1_700_000_000,
            port: (bytecode >= 14).then_some(6502),
            rooms: vec![3, -1, 7],
            tail: None,
        }
    }

    fn gms2(rooms: Vec<i32>, uid: &str) -> Self {
        Self {
            bytecode: 17,
            version: [2, 0, 0, 0],
            rooms,
            tail: Some((hex(uid), 1)),
            ..Self::gms1(17)
        }
    }

    /// The value these parameters describe.
    fn value(&self) -> Gen8 {
        Gen8 {
            is_debug_disabled: true,
            bytecode_version: BytecodeVersion(self.bytecode),
            padding: 0xBEEF,
            filename: s(0),
            config: s(1),
            last_obj: 100,
            last_tile: 200,
            game_id: self.game_id,
            guid: bytes16(0x10),
            name: s(2),
            major: self.version[0],
            minor: self.version[1],
            release: self.version[2],
            build: self.version[3],
            default_window_width: self.width,
            default_window_height: self.height,
            info: InfoFlags::from_bits_retain(self.info),
            license_crc32: 0xAABB_CCDD,
            license_md5: bytes16(0x20),
            timestamp: self.timestamp,
            display_name: s(3),
            active_targets: 0x0102_0304_0506_0708,
            function_classifications: FunctionClassification::INTERNET
                | FunctionClassification::MATH,
            steam_app_id: -2,
            debugger_port: self.port,
            room_order: self.rooms.clone(),
            gms2: self.tail.as_ref().map(|(_, stats)| Gms2Info {
                info_timestamp_offset: true,
                fps: 60.0,
                allow_statistics: *stats != 0,
                game_guid: bytes16(0x30),
            }),
        }
    }

    /// The golden bytes, field by field in the order of
    /// `UndertaleGeneralInfo.Serialize` (`UndertaleGeneralInfo.cs:475-541`).
    fn golden(&self) -> Vec<u8> {
        let mut g = G::new()
            .u8(1) // IsDebuggerDisabled
            .u8(self.bytecode) // BytecodeVersion
            .u16(0xBEEF) // Padding
            .sp(0) // FileName
            .sp(1) // Config
            .u32(100) // LastObj
            .u32(200) // LastTile
            .u32(self.game_id) // GameID
            .raw(&bytes16(0x10)) // DirectPlayGuid
            .sp(2) // Name
            .u32(self.version[0]) // Version.Major (2 for GameMaker 2)
            .u32(self.version[1])
            .u32(self.version[2])
            .u32(self.version[3])
            .u32(self.width) // DefaultWindowWidth
            .u32(self.height) // DefaultWindowHeight
            .u32(self.info) // Info
            .u32(0xAABB_CCDD) // LicenseCRC32
            .raw(&bytes16(0x20)) // LicenseMD5
            .u64(self.timestamp) // Timestamp
            .sp(3) // DisplayName
            .u64(0x0102_0304_0506_0708) // ActiveTargets
            .u64(0x1 | 0x20) // FunctionClassifications: Internet | Math
            .i32(-2); // SteamAppID
        if let Some(p) = self.port {
            g = g.u32(p); // DebuggerPort, BytecodeVersion >= 14
        }
        g = g.u32(self.rooms.len() as u32); // RoomOrder
        for &r in &self.rooms {
            g = g.i32(r);
        }
        if let Some((uid, stats)) = &self.tail {
            g = g
                .raw(uid) // GMS2RandomUID: 5 x 8 bytes
                .f32(60.0) // GMS2FPS
                .u32(*stats) // GMS2AllowStatistics, a 32-bit boolean
                .raw(&bytes16(0x30)); // GMS2GameGUID
        }
        g.0
    }
}

#[test]
fn bytecode_13_has_no_debugger_port() {
    let p = P::gms1(13);
    check(gms1(13, 1763), &p.value(), &p.golden());
}

#[test]
fn bytecode_14_15_16_have_a_debugger_port() {
    for bytecode in [14, 15, 16] {
        let p = P::gms1(bytecode);
        check(gms1(bytecode, 1763), &p.value(), &p.golden());
    }
}

/// UID of the mindwave data file (GameMaker 2, 2 rooms): UndertaleModTool
/// verifies the relation between these bytes and timestamp 1744403480, game
/// id 0, window width 480, 2 rooms, info 0x30 on every load
/// (`UndertaleGeneralInfo.cs:604-641`); the bytes are the file's own.
const MINDWAVE_UID: &str =
    "1e6d1738faff3e6be0f7d63f3b79d1a689e8eb6a96b1f539d47e6069b2aea4593b7a533592db8049";

fn mindwave() -> P {
    P {
        game_id: 0,
        width: 480,
        height: 270,
        info: 0x30,
        timestamp: 1_744_403_480,
        ..P::gms2(vec![0, 1], MINDWAVE_UID)
    }
}

#[test]
fn gms2_tail_with_a_uid_taken_from_a_real_file() {
    let p = mindwave();
    check(gms2(2023, 2, 0, 0), &p.value(), &p.golden());
}

/// UIDs for timestamp 1700000000, game id 4660, window 640 x 480, info
/// 0x1000, bytecode 17 and 3, 4, 5, 6 rooms (the info number lands in slot
/// 0, 1, 2, 3). They come from an independent port of the C# source
/// (`UndertaleGeneralInfo.cs:511-541`, `:663-686`, and .NET's seeded
/// `System.Random`) that reproduces the real UIDs of all seven GameMaker 2
/// data files in the local corpus.
#[test]
fn gms2_uid_info_number_slot_follows_the_room_count() {
    let uids = [
        "0ef4365cb4b3836c546e29e19fa2fc9966953a4ae568d646da8155671476aa7566513767d50d201d",
        "0ef4365cb4b3836c66953a4ae568d646546e29e19fa2fc99da8155671476aa7566513767d50d201d",
        "0ef4365cb4b3836c66953a4ae568d646da8155671476aa75546e29e19fa2fc9966513767d50d201d",
        "0ef4365cb4b3836c66953a4ae568d646da8155671476aa7566513767d50d201d546e29e19fa2fc99",
    ];
    for (i, uid) in uids.into_iter().enumerate() {
        let rooms: Vec<i32> = (0..3 + i as i32).collect();
        let p = P {
            game_id: 4660,
            width: 640,
            height: 480,
            info: 0x1000,
            timestamp: 1_700_000_000,
            ..P::gms2(rooms, uid)
        };
        check(gms2(2023, 2, 0, 0), &p.value(), &p.golden());
    }
}

#[test]
fn gms2_uid_without_the_timestamp_offset() {
    // Slot 0 of the previous fixture (3 rooms), InfoTimestampOffset false:
    // only the info number differs.
    let p = P {
        game_id: 4660,
        width: 640,
        height: 480,
        info: 0x1000,
        timestamp: 1_700_000_000,
        ..P::gms2(
            vec![0, 1, 2],
            "0ef4365cb4b3836c546e29e19fbefc8166953a4ae568d646da8155671476aa7566513767d50d201d",
        )
    };
    let mut v = p.value();
    v.gms2.as_mut().unwrap().info_timestamp_offset = false;
    check(gms2(2023, 2, 0, 0), &v, &p.golden());
}

#[test]
fn gms2_statistics_flag_is_a_32_bit_boolean() {
    let mut p = mindwave();
    p.tail.as_mut().unwrap().1 = 0;
    check(gms2(2023, 2, 0, 0), &p.value(), &p.golden());
    // Any word other than 0 and 1 is refused (UndertaleReader.ReadBoolean).
    p.tail.as_mut().unwrap().1 = 2;
    let file = raw_form(&[(*b"GEN8", p.golden())]);
    assert_err_contains(
        parse::<Gen8>(&file, gms2(2023, 2, 0, 0)),
        "not a 32-bit boolean",
    );
}

#[test]
fn a_tampered_uid_is_refused() {
    let mut p = mindwave();
    p.tail.as_mut().unwrap().0[0] ^= 1;
    let file = raw_form(&[(*b"GEN8", p.golden())]);
    assert_err_contains(parse::<Gen8>(&file, gms2(2023, 2, 0, 0)), "random UID");
}

#[test]
fn the_gms2_tail_exists_exactly_for_gms2_files() {
    // A GameMaker 2 file needs the tail ...
    let mut v = mindwave().value();
    v.gms2 = None;
    assert_err_contains(
        build_one(gms2(2023, 2, 0, 0), &v),
        "GameMaker 2 tail missing",
    );
    // ... and a GameMaker Studio file must not have one.
    let mut v = P::gms1(15).value();
    v.gms2 = mindwave().value().gms2;
    assert_err_contains(build_one(gms1(15, 1763), &v), "GameMaker 2 tail given");
}

#[test]
fn the_debugger_port_exists_exactly_from_bytecode_14() {
    let mut v = P::gms1(15).value();
    v.debugger_port = None;
    assert_err_contains(build_one(gms1(15, 1763), &v), "debugger port missing");
    let mut v = P::gms1(13).value();
    v.debugger_port = Some(1);
    assert_err_contains(build_one(gms1(13, 1763), &v), "debugger port given");
}

#[test]
fn bytecode_versions_outside_13_to_17_are_refused() {
    for bytecode in [12u8, 18] {
        let file = raw_form(&[(*b"GEN8", vec![1, bytecode, 0, 0])]);
        assert_unsupported(parse::<Gen8>(&file, gms1(15, 1763)), "GEN8");
    }
}

#[test]
fn values_that_do_not_survive_a_round_trip_are_refused() {
    // IsDebuggerDisabled is read as `!= 0`: a byte of 2 would come back as 1.
    let mut golden = P::gms1(15).golden();
    golden[0] = 2;
    let file = raw_form(&[(*b"GEN8", golden)]);
    assert_err_contains(parse::<Gen8>(&file, gms1(15, 1763)), "IsDebuggerDisabled");
    // A room id below -1 is "Invalid value for resource ID".
    let mut p = P::gms1(15);
    p.rooms = vec![-2];
    let file = raw_form(&[(*b"GEN8", p.golden())]);
    assert_err_contains(
        parse::<Gen8>(&file, gms1(15, 1763)),
        "invalid room resource id",
    );
}

#[test]
fn trailing_bytes_that_are_not_padding_are_refused() {
    // GameMaker Studio 1 formats do not pad chunks.
    let mut golden = P::gms1(15).golden();
    golden.push(0);
    let file = raw_form(&[(*b"GEN8", golden)]);
    assert_err_contains(parse::<Gen8>(&file, gms1(15, 1763)), "does not pad");
    // GameMaker 2 pads with fewer than 16 zero bytes.
    let mut golden = mindwave().golden();
    golden.extend([0, 0, 1]);
    let file = raw_form(&[(*b"GEN8", golden)]);
    assert_err_contains(
        parse::<Gen8>(&file, gms2(2023, 2, 0, 0)),
        "not alignment padding",
    );
}

#[test]
fn zero_padding_after_a_gms2_chunk_is_accepted_and_not_rewritten() {
    let p = mindwave();
    check_padded(
        gms2(2023, 2, 0, 0),
        &p.value(),
        &p.golden(),
        &FakeList::<ROOM>::all(0),
        // GEN8's content is 204 bytes from 136, ending at 340; the next chunk
        // starts at the next multiple of 16, 352.
        12,
    );
}

#[test]
fn a_removed_room_in_the_room_order_proves_2024_11() {
    // The room order is [0, 1]. ROOM has two slots; slot 1 is a removed (null)
    // slot.
    let v = mindwave().value();
    let file = build(gms2(2023, 2, 0, 0), |w| {
        w.push(&v)?;
        w.push(&FakeList::<ROOM> {
            present: vec![true, false],
        })
    })
    .unwrap();
    assert_eq!(
        detect::<Gen8>(&file, gms2(2023, 2, 0, 0)).unwrap().runtime,
        RuntimeVersion::new(2024, 11, 0, 0)
    );
    // No removed slot referenced: the version is unchanged.
    let file = build(gms2(2023, 2, 0, 0), |w| {
        w.push(&v)?;
        w.push(&FakeList::<ROOM>::all(2))
    })
    .unwrap();
    assert_eq!(
        detect::<Gen8>(&file, gms2(2023, 2, 0, 0)).unwrap(),
        gms2(2023, 2, 0, 0)
    );
}

#[test]
fn a_removed_room_in_a_gms1_file_does_not_change_the_version() {
    let mut p = P::gms1(15);
    p.rooms = vec![0, 1];
    let file = build(gms1(15, 1763), |w| {
        w.push(&p.value())?;
        w.push(&FakeList::<ROOM> {
            present: vec![true, false],
        })
    })
    .unwrap();
    assert_eq!(
        detect::<Gen8>(&file, gms1(15, 1763)).unwrap(),
        gms1(15, 1763)
    );
}
