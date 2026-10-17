//! OPTN fixtures. Layout: `UndertaleOptions.Serialize`
//! (`UndertaleGeneralInfo.cs:935-994`).

use crate::support::*;
use datawin::chunks::optn::{OptionConstant, OptionsFlags, Optn, OptnFormat};
use datawin::Error;

fn modern(images: [Option<u32>; 3]) -> Optn {
    Optn {
        format: OptnFormat::Modern {
            shader_extension_version: 2,
        },
        info: OptionsFlags::USE_NEW_AUDIO
            | OptionsFlags::INTERPOLATE_PIXELS
            | OptionsFlags::LEGACY_OTHER_BEHAVIOR,
        scale: 3,
        window_color: 0x0011_2233,
        color_depth: 32,
        resolution: 1,
        frequency: 60,
        vertex_sync: 1,
        priority: 5,
        back_image: images[0],
        front_image: images[1],
        load_image: images[2],
        load_alpha: 255,
        constants: vec![
            OptionConstant {
                name: s(0),
                value: s(1),
            },
            OptionConstant {
                name: s(2),
                value: s(3),
            },
        ],
    }
}

/// The modern layout (`UndertaleGeneralInfo.cs:937-953`): 60 bytes of fields, then
/// the constants.
fn modern_golden(images: [u32; 3]) -> Vec<u8> {
    G::new()
        .u32(0x8000_0000) // ShaderExtensionFlag = int.MinValue
        .u32(2) // ShaderExtensionVersion
        .u64(0x2 | 0x4 | 0x1_0000_0000) // Info: InterpolatePixels | UseNewAudio | LegacyOtherBehavior
        .i32(3) // Scale
        .u32(0x0011_2233) // WindowColor
        .u32(32) // ColorDepth
        .u32(1) // Resolution
        .u32(60) // Frequency
        .u32(1) // VertexSync
        .u32(5) // Priority
        .u32(images[0]) // BackImage (TextureEntry: a TPAG pointer)
        .u32(images[1]) // FrontImage
        .u32(images[2]) // LoadImage
        .u32(255) // LoadAlpha
        .u32(2) // Constants
        .sp(0)
        .sp(1)
        .sp(2)
        .sp(3)
        .0
}

#[test]
fn modern_layout_with_texture_references() {
    // OPTN's content is 60 + 4 + 2 * 8 = 80 bytes from 136, ending at 216; with
    // no chunk padding (GameMaker Studio 1) the fake TPAG chunk's header is at 216
    // and its content at 224: count (224), three pointers (228, 232, 236), then
    // its three objects at 240, 244, 248.
    let v = modern([Some(2), None, Some(0)]);
    let golden = modern_golden([248, 0, 240]);
    for version in [gms1(15, 1757), gms1(16, 1539)] {
        check_padded(version, &v, &golden, &FakeList::<TPAG>::all(3), 0);
    }
}

#[test]
fn modern_layout_in_a_gms2_file_is_padded_to_the_next_chunk() {
    // 136 + 80 = 216; the next chunk starts at 224.
    let v = modern([None, None, None]);
    let golden = modern_golden([0, 0, 0]);
    check_padded(
        gms2(2023, 2, 0, 0),
        &v,
        &golden,
        &FakeList::<TPAG>::all(0),
        8,
    );
}

#[test]
fn unknown_option_bits_are_kept() {
    let mut v = modern([None, None, None]);
    v.info = OptionsFlags::from_bits_retain(1 << 40);
    let mut golden = modern_golden([0, 0, 0]);
    golden[8..16].copy_from_slice(&(1u64 << 40).to_le_bytes());
    check(gms1(15, 1757), &v, &golden);
}

fn legacy() -> Optn {
    Optn {
        format: OptnFormat::Legacy,
        info: OptionsFlags::FULL_SCREEN
            | OptionsFlags::SHOW_CURSOR
            | OptionsFlags::STAY_ON_TOP
            | OptionsFlags::NO_BUTTONS
            | OptionsFlags::HELP_KEY
            | OptionsFlags::FREEZE
            | OptionsFlags::LOAD_TRANSPARENT
            | OptionsFlags::WRITE_ERRORS,
        scale: 2,
        window_color: 0x0011_2233,
        color_depth: 32,
        resolution: 3,
        frequency: 60,
        vertex_sync: 1,
        priority: 2,
        back_image: Some(0),
        front_image: None,
        load_image: None,
        load_alpha: 128,
        constants: vec![OptionConstant {
            name: s(4),
            value: s(5),
        }],
    }
}

/// The legacy layout, one word per field in the order of
/// `UndertaleGeneralInfo.cs:957-991`; booleans are 32-bit 0/1.
fn legacy_golden(back: u32) -> G {
    G::new()
        .u32(1) // FullScreen
        .u32(0) // InterpolatePixels
        .u32(0) // UseNewAudio
        .u32(0) // NoBorder
        .u32(1) // ShowCursor
        .i32(2) // Scale
        .u32(0) // Sizeable
        .u32(1) // StayOnTop
        .u32(0x0011_2233) // WindowColor
        .u32(0) // ChangeResolution
        .u32(32) // ColorDepth
        .u32(3) // Resolution
        .u32(60) // Frequency
        .u32(1) // NoButtons
        .u32(1) // VertexSync
        .u32(0) // ScreenKey
        .u32(1) // HelpKey
        .u32(0) // QuitKey
        .u32(0) // SaveKey
        .u32(0) // ScreenShotKey
        .u32(0) // CloseSec
        .u32(2) // Priority
        .u32(1) // Freeze
        .u32(0) // ShowProgress
        .u32(back) // BackImage
        .u32(0) // FrontImage
        .u32(0) // LoadImage
        .u32(1) // LoadTransparent
        .u32(128) // LoadAlpha
        .u32(0) // ScaleProgress
        .u32(0) // DisplayErrors
        .u32(1) // WriteErrors
        .u32(0) // AbortErrors
        .u32(0) // VariableErrors
        .u32(0) // CreationEventOrder
        .u32(1) // Constants
        .sp(4)
        .sp(5)
}

#[test]
fn legacy_layout() {
    // 140 bytes of fields + 4 + 8 = 152 from 136, ending at 288; the fake TPAG
    // chunk's content is at 296: count (296), one pointer (300), its object (304).
    let golden = legacy_golden(304).0;
    assert_eq!(golden.len(), 152);
    check_padded(
        gms1(14, 0),
        &legacy(),
        &golden,
        &FakeList::<TPAG>::all(1),
        0,
    );
}

#[test]
fn legacy_layout_cannot_express_newer_flags() {
    let mut v = legacy();
    v.info |= OptionsFlags::USE_FRONT_TOUCH;
    assert_unsupported(build_one(gms1(14, 0), &v), "OPTN");
}

#[test]
fn a_legacy_boolean_other_than_0_and_1_is_refused() {
    let mut golden = legacy_golden(0).0;
    golden[4..8].copy_from_slice(&2u32.to_le_bytes()); // InterpolatePixels = 2
    let file = raw_form(&[(*b"OPTN", golden)]);
    assert_err_contains(parse::<Optn>(&file, gms1(14, 0)), "boolean field is 2");
    // The first word is a boolean too unless it is int.MinValue.
    let mut golden = legacy_golden(0).0;
    golden[0..4].copy_from_slice(&5u32.to_le_bytes());
    let file = raw_form(&[(*b"OPTN", golden)]);
    assert_err_contains(parse::<Optn>(&file, gms1(14, 0)), "boolean field is 5");
}

#[test]
fn a_texture_pointer_must_land_on_a_tpag_object() {
    let mut golden = modern_golden([0, 0, 0]);
    golden[44..48].copy_from_slice(&999u32.to_le_bytes()); // BackImage
                                                           // With a TPAG chunk, the pointer is not one of its objects ...
    let tpag = G::new().u32(0).0;
    let file = raw_form(&[(*b"OPTN", golden.clone()), (*b"TPAG", tpag)]);
    assert_err_contains(
        parse::<Optn>(&file, gms1(15, 1757)),
        "is not an object of TPAG",
    );
    // ... and without one it cannot be resolved at all.
    let file = raw_form(&[(*b"OPTN", golden)]);
    assert!(matches!(
        parse::<Optn>(&file, gms1(15, 1757)),
        Err(Error::ChunkNotFound { .. })
    ));
}

#[test]
fn no_constants() {
    let mut v = modern([None, None, None]);
    v.constants.clear();
    let mut golden = modern_golden([0, 0, 0]);
    golden.truncate(60);
    golden.extend_from_slice(&0u32.to_le_bytes());
    check(gms1(15, 466), &v, &golden);
}

#[test]
fn the_legacy_flag_set_is_exactly_what_the_legacy_layout_has() {
    // 24 flags are separate booleans (the 24 boolean entries of the layout above).
    assert_eq!(OptionsFlags::LEGACY.bits().count_ones(), 24);
}
