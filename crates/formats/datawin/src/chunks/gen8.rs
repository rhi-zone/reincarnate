//! GEN8 chunk: general info about the data file.
//!
//! Layout: `UndertaleChunkGEN8 : UndertaleSingleChunk<UndertaleGeneralInfo>`
//! (`UndertaleChunks.cs:200-221`), the object being
//! `UndertaleGeneralInfo.Serialize` / `Unserialize`
//! (`Models/UndertaleGeneralInfo.cs:473-543`, `:546-645`).
//!
//! GEN8 is the first chunk and feeds version detection ([`crate::detect`]), so
//! this parser depends only on what [`crate::detect::initial_version`] yields:
//! whether the file is GameMaker 2 (`Major >= 2`) is decided by the stored
//! version or by the chunk set (`TestForCommonGMSVersions`,
//! `UndertaleGeneralInfo.cs:450-470`), and no later probe can change it.
//!
//! The GameMaker 2 tail carries a "random UID" that
//! `UndertaleGeneralInfo` derives from the timestamp, game id, window width,
//! room count and info flags with `System.Random` (`UndertaleGeneralInfo.cs:
//! 511-541`, verified on read at `:604-641`). It is not a field here: it is
//! recomputed on serialization and checked on parse, exactly as UndertaleModTool
//! does; the one free bit of it, whether the info number's timestamp was offset
//! by 1000, is [`Gms2Info::info_timestamp_offset`].

use bitflags::bitflags;

use crate::chunk::{ChunkData, ChunkSlice};
use crate::chunks::dafl::{chunk_cursor, expect_padding};
use crate::context::ParseCx;
use crate::error::{Error, Result};
use crate::string_table::StringRef;
use crate::version::{BytecodeVersion, RuntimeVersion};
use crate::writer::ChunkWriter;

bitflags! {
    /// `UndertaleGeneralInfo.InfoFlags` (`UndertaleGeneralInfo.cs:20-112`).
    /// Unknown bits are kept.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
    pub struct InfoFlags: u32 {
        /// UMT `Fullscreen` (`UndertaleGeneralInfo.cs:25`).
        const FULLSCREEN = 0x1;
        /// UMT `SyncVertex1` (`UndertaleGeneralInfo.cs:30`).
        const SYNC_VERTEX1 = 0x2;
        /// UMT `SyncVertex2` (`UndertaleGeneralInfo.cs:35`).
        const SYNC_VERTEX2 = 0x4;
        /// UMT `Interpolate` (`UndertaleGeneralInfo.cs:40`).
        const INTERPOLATE = 0x8;
        /// UMT `Scale` (`UndertaleGeneralInfo.cs:45`).
        const SCALE = 0x10;
        /// UMT `ShowCursor` (`UndertaleGeneralInfo.cs:50`).
        const SHOW_CURSOR = 0x20;
        /// UMT `Sizeable` (`UndertaleGeneralInfo.cs:55`).
        const SIZEABLE = 0x40;
        /// UMT `ScreenKey` (`UndertaleGeneralInfo.cs:60`).
        const SCREEN_KEY = 0x80;
        /// UMT `SyncVertex3` (`UndertaleGeneralInfo.cs:62`).
        const SYNC_VERTEX3 = 0x100;
        /// UMT `StudioVersionB1` (`UndertaleGeneralInfo.cs:63`).
        const STUDIO_VERSION_B1 = 0x200;
        /// UMT `StudioVersionB2` (`UndertaleGeneralInfo.cs:64`).
        const STUDIO_VERSION_B2 = 0x400;
        /// UMT `StudioVersionB3` (`UndertaleGeneralInfo.cs:65`).
        const STUDIO_VERSION_B3 = 0x800;
        /// UMT `StudioVersionMask` (`UndertaleGeneralInfo.cs:70`).
        const STUDIO_VERSION_MASK = 0xe00;
        /// UMT `SteamEnabled` (`UndertaleGeneralInfo.cs:75`).
        const STEAM_ENABLED = 0x1000;
        /// UMT `UseAppDataSaveLocation` (`UndertaleGeneralInfo.cs:80`).
        const USE_APP_DATA_SAVE_LOCATION = 0x2000;
        /// UMT `BorderlessWindow` (`UndertaleGeneralInfo.cs:85`).
        const BORDERLESS_WINDOW = 0x4000;
        /// UMT `JavaScriptMode` (`UndertaleGeneralInfo.cs:90`).
        const JAVASCRIPT_MODE = 0x8000;
        /// UMT `GameRunFromGMS2IDE` (`UndertaleGeneralInfo.cs:95`).
        const GAME_RUN_FROM_GMS2_IDE = 0x10000;
        /// UMT `TransparentBackground` (`UndertaleGeneralInfo.cs:106`).
        const TRANSPARENT_BACKGROUND = 0x20000;
        /// UMT `WindowsD3DSwapEffectDiscard` (`UndertaleGeneralInfo.cs:111`).
        const WINDOWS_D3D_SWAP_EFFECT_DISCARD = 0x40000;
    }
}

bitflags! {
    /// `UndertaleGeneralInfo.FunctionClassification`
    /// (`UndertaleGeneralInfo.cs:117-193`). Unknown bits are kept. UndertaleModTool's
    /// `UNUSED5` constant (`2310346608841064448`, `0x2010000000000000`) overlaps
    /// `STEAM` and `CLOUD_SAVING`; it is reproduced as written there.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
    pub struct FunctionClassification: u64 {
        /// UMT `Internet` (`UndertaleGeneralInfo.cs:121`).
        const INTERNET = 0x1;
        /// UMT `Joystick` (`UndertaleGeneralInfo.cs:122`).
        const JOYSTICK = 0x2;
        /// UMT `Gamepad` (`UndertaleGeneralInfo.cs:123`).
        const GAMEPAD = 0x4;
        /// UMT `Immersion` (`UndertaleGeneralInfo.cs:124`).
        const IMMERSION = 0x8;
        /// UMT `Screengrab` (`UndertaleGeneralInfo.cs:125`).
        const SCREENGRAB = 0x10;
        /// UMT `Math` (`UndertaleGeneralInfo.cs:126`).
        const MATH = 0x20;
        /// UMT `Action` (`UndertaleGeneralInfo.cs:127`).
        const ACTION = 0x40;
        /// UMT `MatrixD3D` (`UndertaleGeneralInfo.cs:128`).
        const MATRIX_D3D = 0x80;
        /// UMT `D3DModel` (`UndertaleGeneralInfo.cs:129`).
        const D3D_MODEL = 0x100;
        /// UMT `DataStructures` (`UndertaleGeneralInfo.cs:130`).
        const DATA_STRUCTURES = 0x200;
        /// UMT `File` (`UndertaleGeneralInfo.cs:131`).
        const FILE = 0x400;
        /// UMT `INI` (`UndertaleGeneralInfo.cs:132`).
        const INI = 0x800;
        /// UMT `Filename` (`UndertaleGeneralInfo.cs:133`).
        const FILENAME = 0x1000;
        /// UMT `Directory` (`UndertaleGeneralInfo.cs:134`).
        const DIRECTORY = 0x2000;
        /// UMT `Environment` (`UndertaleGeneralInfo.cs:135`).
        const ENVIRONMENT = 0x4000;
        /// UMT `UNUSED1` (`UndertaleGeneralInfo.cs:136`).
        const UNUSED1 = 0x8000;
        /// UMT `HTTP` (`UndertaleGeneralInfo.cs:137`).
        const HTTP = 0x10000;
        /// UMT `Encoding` (`UndertaleGeneralInfo.cs:138`).
        const ENCODING = 0x20000;
        /// UMT `UIDialog` (`UndertaleGeneralInfo.cs:139`).
        const UI_DIALOG = 0x40000;
        /// UMT `MotionPlanning` (`UndertaleGeneralInfo.cs:140`).
        const MOTION_PLANNING = 0x80000;
        /// UMT `ShapeCollision` (`UndertaleGeneralInfo.cs:141`).
        const SHAPE_COLLISION = 0x100000;
        /// UMT `Instance` (`UndertaleGeneralInfo.cs:142`).
        const INSTANCE = 0x200000;
        /// UMT `Room` (`UndertaleGeneralInfo.cs:143`).
        const ROOM = 0x400000;
        /// UMT `Game` (`UndertaleGeneralInfo.cs:144`).
        const GAME = 0x800000;
        /// UMT `Display` (`UndertaleGeneralInfo.cs:145`).
        const DISPLAY = 0x1000000;
        /// UMT `Device` (`UndertaleGeneralInfo.cs:146`).
        const DEVICE = 0x2000000;
        /// UMT `Window` (`UndertaleGeneralInfo.cs:147`).
        const WINDOW = 0x4000000;
        /// UMT `DrawColor` (`UndertaleGeneralInfo.cs:148`).
        const DRAW_COLOR = 0x8000000;
        /// UMT `Texture` (`UndertaleGeneralInfo.cs:149`).
        const TEXTURE = 0x10000000;
        /// UMT `Layer` (`UndertaleGeneralInfo.cs:150`).
        const LAYER = 0x20000000;
        /// UMT `String` (`UndertaleGeneralInfo.cs:151`).
        const STRING = 0x40000000;
        /// UMT `Tiles` (`UndertaleGeneralInfo.cs:152`).
        const TILES = 0x80000000;
        /// UMT `Surface` (`UndertaleGeneralInfo.cs:153`).
        const SURFACE = 0x100000000;
        /// UMT `Skeleton` (`UndertaleGeneralInfo.cs:154`).
        const SKELETON = 0x200000000;
        /// UMT `IO` (`UndertaleGeneralInfo.cs:155`).
        const IO = 0x400000000;
        /// UMT `Variables` (`UndertaleGeneralInfo.cs:156`).
        const VARIABLES = 0x800000000;
        /// UMT `Array` (`UndertaleGeneralInfo.cs:157`).
        const ARRAY = 0x1000000000;
        /// UMT `ExternalCall` (`UndertaleGeneralInfo.cs:158`).
        const EXTERNAL_CALL = 0x2000000000;
        /// UMT `Notification` (`UndertaleGeneralInfo.cs:159`).
        const NOTIFICATION = 0x4000000000;
        /// UMT `Date` (`UndertaleGeneralInfo.cs:160`).
        const DATE = 0x8000000000;
        /// UMT `Particle` (`UndertaleGeneralInfo.cs:161`).
        const PARTICLE = 0x10000000000;
        /// UMT `Sprite` (`UndertaleGeneralInfo.cs:162`).
        const SPRITE = 0x20000000000;
        /// UMT `Clickable` (`UndertaleGeneralInfo.cs:163`).
        const CLICKABLE = 0x40000000000;
        /// UMT `LegacySound` (`UndertaleGeneralInfo.cs:164`).
        const LEGACY_SOUND = 0x80000000000;
        /// UMT `Audio` (`UndertaleGeneralInfo.cs:165`).
        const AUDIO = 0x100000000000;
        /// UMT `Event` (`UndertaleGeneralInfo.cs:166`).
        const EVENT = 0x200000000000;
        /// UMT `UNUSED2` (`UndertaleGeneralInfo.cs:167`).
        const UNUSED2 = 0x400000000000;
        /// UMT `FreeType` (`UndertaleGeneralInfo.cs:168`).
        const FREE_TYPE = 0x800000000000;
        /// UMT `Analytics` (`UndertaleGeneralInfo.cs:169`).
        const ANALYTICS = 0x1000000000000;
        /// UMT `UNUSED3` (`UndertaleGeneralInfo.cs:170`).
        const UNUSED3 = 0x2000000000000;
        /// UMT `UNUSED4` (`UndertaleGeneralInfo.cs:171`).
        const UNUSED4 = 0x4000000000000;
        /// UMT `Achievement` (`UndertaleGeneralInfo.cs:172`).
        const ACHIEVEMENT = 0x8000000000000;
        /// UMT `CloudSaving` (`UndertaleGeneralInfo.cs:173`).
        const CLOUD_SAVING = 0x10000000000000;
        /// UMT `Ads` (`UndertaleGeneralInfo.cs:174`).
        const ADS = 0x20000000000000;
        /// UMT `OS` (`UndertaleGeneralInfo.cs:175`).
        const OS = 0x40000000000000;
        /// UMT `IAP` (`UndertaleGeneralInfo.cs:176`).
        const IAP = 0x80000000000000;
        /// UMT `Facebook` (`UndertaleGeneralInfo.cs:177`).
        const FACEBOOK = 0x100000000000000;
        /// UMT `Physics` (`UndertaleGeneralInfo.cs:178`).
        const PHYSICS = 0x200000000000000;
        /// UMT `FlashAA` (`UndertaleGeneralInfo.cs:179`).
        const FLASH_AA = 0x400000000000000;
        /// UMT `Console` (`UndertaleGeneralInfo.cs:180`).
        const CONSOLE = 0x800000000000000;
        /// UMT `Buffer` (`UndertaleGeneralInfo.cs:181`).
        const BUFFER = 0x1000000000000000;
        /// UMT `Steam` (`UndertaleGeneralInfo.cs:182`).
        const STEAM = 0x2000000000000000;
        /// UMT `UNUSED5` (`UndertaleGeneralInfo.cs:183`).
        const UNUSED5 = 0x2010000000000000;
        /// UMT `Shaders` (`UndertaleGeneralInfo.cs:184`).
        const SHADERS = 0x4000000000000000;
        /// UMT `VertexBuffers` (`UndertaleGeneralInfo.cs:185`).
        const VERTEX_BUFFERS = 0x8000000000000000;
    }
}

/// The GameMaker 2 tail of GEN8, present exactly when the file is GameMaker 2
/// (`Major >= 2`, `UndertaleGeneralInfo.cs:511`, `:604`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Gms2Info {
    /// Whether the info number inside the random UID has the 1000 second
    /// timestamp offset (`InfoTimestampOffset`, `UndertaleGeneralInfo.cs:448`;
    /// read at `:620-627`). UndertaleModTool writes it as `true` unless the file
    /// said otherwise.
    pub info_timestamp_offset: bool,
    /// `GMS2FPS` (`UndertaleGeneralInfo.cs:433`, read at `:639`).
    pub fps: f32,
    /// `GMS2AllowStatistics` (`UndertaleGeneralInfo.cs:438`, read at `:640`), a 32-bit boolean.
    pub allow_statistics: bool,
    /// `GMS2GameGUID` (`UndertaleGeneralInfo.cs:443`, read at `:641`).
    pub game_guid: [u8; 16],
}

/// Parsed GEN8 chunk.
#[derive(Debug, Clone, PartialEq)]
pub struct Gen8 {
    /// `IsDebuggerDisabled` (`UndertaleGeneralInfo.cs:284`), one byte (0 or 1).
    pub is_debug_disabled: bool,
    /// `BytecodeVersion` (`:293`). 13 through 17 are the versions
    /// UndertaleModTool's layout code covers (`UndertaleChunks.cs:212-214`);
    /// others are refused.
    pub bytecode_version: BytecodeVersion,
    /// `Padding` (`:294-299`): the two bytes after the bytecode version.
    pub padding: u16,
    /// `FileName` (`:304`).
    pub filename: StringRef,
    /// `Config` (`:309`).
    pub config: StringRef,
    /// `LastObj` (`:314`).
    pub last_obj: u32,
    /// `LastTile` (`:319`).
    pub last_tile: u32,
    /// `GameID` (`:324`).
    pub game_id: u32,
    /// `DirectPlayGuid` (`:330`), the 16 bytes of `Guid.ToByteArray`.
    pub guid: [u8; 16],
    /// `Name` (`:335`).
    pub name: StringRef,
    /// The version fields as the file stores them (`Version.Unserialize`,
    /// `:262-268`). For GameMaker 2 files this is `2.0.0.0`
    /// (`UndertaleGeneralInfo.cs:488-489`); the detected version lives in
    /// [`crate::version::FormatVersion`], not here.
    pub major: u32,
    /// See [`Gen8::major`].
    pub minor: u32,
    /// See [`Gen8::major`].
    pub release: u32,
    /// See [`Gen8::major`].
    pub build: u32,
    /// `DefaultWindowWidth` (`:371`).
    pub default_window_width: u32,
    /// `DefaultWindowHeight` (`:376`).
    pub default_window_height: u32,
    /// `Info` (`:381`).
    pub info: InfoFlags,
    /// `LicenseCRC32` (`:391`).
    pub license_crc32: u32,
    /// `LicenseMD5` (`:386`).
    pub license_md5: [u8; 16],
    /// `Timestamp` (`:396`): the compile time as a UNIX timestamp.
    pub timestamp: u64,
    /// `DisplayName` (`:401`).
    pub display_name: StringRef,
    /// `ActiveTargets` (`:403`).
    pub active_targets: u64,
    /// `FunctionClassifications` (`:408`).
    pub function_classifications: FunctionClassification,
    /// `SteamAppID` (`:413`).
    pub steam_app_id: i32,
    /// `DebuggerPort` (`:418`), present only when `BytecodeVersion >= 14`
    /// (`UndertaleGeneralInfo.cs:508`, `:601`).
    pub debugger_port: Option<u32>,
    /// `RoomOrder` (`:423`): a simple list of ROOM resource ids
    /// (`UndertaleSimpleResourcesList`, `UndertaleLists.cs:688-695`;
    /// `UndertaleResourceById`, `UndertaleIO.cs:26-175`); -1 is "no room".
    pub room_order: Vec<i32>,
    /// The GameMaker 2 tail; `Some` exactly when the file is GameMaker 2.
    pub gms2: Option<Gms2Info>,
}

/// `System.Random(int seed)` as .NET implements it for an explicit seed
/// (`Random.CompatImpl.cs`, `CompatPrng`, dotnet/runtime): Knuth's subtractive
/// generator. `UndertaleGeneralInfo` uses it for the GameMaker 2 random UID.
struct DotNetRandom {
    seed_array: [i32; 56],
    inext: usize,
    inextp: usize,
}

impl DotNetRandom {
    fn new(seed: i32) -> Self {
        let mut seed_array = [0i32; 56];
        let subtraction = if seed == i32::MIN {
            i32::MAX
        } else {
            seed.abs()
        };
        let mut mj = 161_803_398i32.wrapping_sub(subtraction);
        seed_array[55] = mj;
        let mut mk = 1i32;
        let mut ii = 0usize;
        for _ in 1..55 {
            ii += 21;
            if ii >= 55 {
                ii -= 55;
            }
            seed_array[ii] = mk;
            mk = mj.wrapping_sub(mk);
            if mk < 0 {
                mk = mk.wrapping_add(i32::MAX);
            }
            mj = seed_array[ii];
        }
        for _ in 1..5 {
            for i in 1..56 {
                let mut n = i + 30;
                if n >= 55 {
                    n -= 55;
                }
                seed_array[i] = seed_array[i].wrapping_sub(seed_array[1 + n]);
                if seed_array[i] < 0 {
                    seed_array[i] = seed_array[i].wrapping_add(i32::MAX);
                }
            }
        }
        Self {
            seed_array,
            inext: 0,
            inextp: 21,
        }
    }

    /// `Random.Next()`: a non-negative `int`.
    fn next(&mut self) -> i32 {
        self.inext += 1;
        if self.inext >= 56 {
            self.inext = 1;
        }
        self.inextp += 1;
        if self.inextp >= 56 {
            self.inextp = 1;
        }
        let mut ret = self.seed_array[self.inext].wrapping_sub(self.seed_array[self.inextp]);
        if ret == i32::MAX {
            ret -= 1;
        }
        if ret < 0 {
            ret = ret.wrapping_add(i32::MAX);
        }
        self.seed_array[self.inext] = ret;
        ret
    }
}

impl Gen8 {
    /// The 40 bytes of the GameMaker 2 random UID that `UndertaleGeneralInfo`
    /// writes (`UndertaleGeneralInfo.cs:511-541`) for the given values.
    fn random_uid(&self, info_timestamp_offset: bool) -> Result<[u8; 40]> {
        let mut random = DotNetRandom::new((self.timestamp & 0xFFFF_FFFF) as u32 as i32);
        let hi = i64::from(random.next());
        let lo = i64::from(random.next());
        let first = hi << 32 | lo;
        // Math.Abs((int)((long)Timestamp & 65535L) / 7 + (int)(GameID - DefaultWindowWidth)
        //          + RoomOrder.Count) % 4, unchecked (UndertaleGeneralInfo.cs:517).
        let sum = ((self.timestamp & 65535) as i32 / 7)
            .wrapping_add(self.game_id.wrapping_sub(self.default_window_width) as i32)
            .wrapping_add(self.room_order.len() as i32);
        if sum == i32::MIN {
            return Err(Error::Parse {
                context: "GEN8",
                message: "random UID info location overflows (Math.Abs(int.MinValue), \
                          UndertaleGeneralInfo.cs:517)"
                    .into(),
            });
        }
        let info_location = (sum.abs() % 4) as usize;
        let mut out = [0u8; 40];
        out[..8].copy_from_slice(&first.to_le_bytes());
        for i in 0..4 {
            let at = 8 + 8 * i;
            if i == info_location {
                let n = self.info_number(first, info_timestamp_offset);
                out[at..at + 8].copy_from_slice(&n.to_le_bytes());
            } else {
                let a = random.next();
                let b = random.next();
                out[at..at + 4].copy_from_slice(&a.to_le_bytes());
                out[at + 4..at + 8].copy_from_slice(&b.to_le_bytes());
            }
        }
        Ok(out)
    }

    /// `UndertaleGeneralInfo.GetInfoNumber` (`UndertaleGeneralInfo.cs:663-686`).
    fn info_number(&self, first_random: i64, info_timestamp_offset: bool) -> i64 {
        let mut n = self.timestamp as i64;
        if info_timestamp_offset {
            n = n.wrapping_sub(1000);
        }
        let t = n as u64;
        let t = ((t << 56) & 0xFF00_0000_0000_0000)
            | ((t >> 8) & 0x00FF_0000_0000_0000)
            | ((t << 32) & 0x0000_FF00_0000_0000)
            | ((t >> 16) & 0x0000_00FF_0000_0000)
            | ((t << 8) & 0x0000_0000_FF00_0000)
            | ((t >> 24) & 0x0000_0000_00FF_0000)
            | ((t >> 16) & 0x0000_0000_0000_FF00)
            | ((t >> 32) & 0x0000_0000_0000_00FF);
        let mut n = t as i64;
        n ^= first_random;
        n = !n;
        let game_id = i64::from(self.game_id);
        n ^= game_id << 32 | game_id;
        // `uint + int` is `long` in C#.
        let info = i64::from(self.info.bits() as i32);
        let w = i64::from(self.default_window_width) + info;
        let h = i64::from(self.default_window_height) + info;
        n ^= w << 48 | h << 32 | h << 16 | w;
        n ^= i64::from(self.bytecode_version.0);
        n
    }
}

impl ChunkData for Gen8 {
    const MAGIC: [u8; 4] = *b"GEN8";

    fn parse(cx: &ParseCx, chunk: ChunkSlice) -> Result<Self> {
        let mut c = chunk_cursor(cx, chunk)?;
        let is_debug_disabled = match c.read_u8()? {
            0 => false,
            1 => true,
            v => {
                return Err(Error::Parse {
                    context: "GEN8",
                    message: format!(
                        "IsDebuggerDisabled byte is {v}; UndertaleModTool keeps only `!= 0`, so \
                         values other than 0 and 1 would not round-trip"
                    ),
                })
            }
        };
        let bytecode_version = BytecodeVersion(c.read_u8()?);
        if !(13..=17).contains(&bytecode_version.0) {
            return Err(Error::Unsupported {
                chunk: "GEN8",
                message: format!(
                    "bytecode version {}: UndertaleModTool flags versions outside 13..=17 as \
                     unsupported (UndertaleChunks.cs:212-214)",
                    bytecode_version.0
                ),
            });
        }
        let padding = c.read_u16()?;
        let filename = cx.string(c.read_u32()?)?;
        let config = cx.string(c.read_u32()?)?;
        let last_obj = c.read_u32()?;
        let last_tile = c.read_u32()?;
        let game_id = c.read_u32()?;
        let mut guid = [0u8; 16];
        guid.copy_from_slice(c.read_bytes(16)?);
        let name = cx.string(c.read_u32()?)?;
        let major = c.read_u32()?;
        let minor = c.read_u32()?;
        let release = c.read_u32()?;
        let build = c.read_u32()?;
        let default_window_width = c.read_u32()?;
        let default_window_height = c.read_u32()?;
        let info = InfoFlags::from_bits_retain(c.read_u32()?);
        let license_crc32 = c.read_u32()?;
        let mut license_md5 = [0u8; 16];
        license_md5.copy_from_slice(c.read_bytes(16)?);
        let timestamp = c.read_u64()?;
        let display_name = cx.string(c.read_u32()?)?;
        let active_targets = c.read_u64()?;
        let function_classifications = FunctionClassification::from_bits_retain(c.read_u64()?);
        let steam_app_id = c.read_i32()?;
        let debugger_port = if bytecode_version.0 >= 14 {
            Some(c.read_u32()?)
        } else {
            None
        };
        let room_count = c.read_u32()?;
        let mut room_order = Vec::new();
        for _ in 0..room_count {
            let id = c.read_i32()?;
            if id < -1 {
                return Err(Error::Parse {
                    context: "GEN8",
                    message: format!(
                        "invalid room resource id {id} (UndertaleResourceById.UnserializeById, \
                         UndertaleIO.cs:103-109)"
                    ),
                });
            }
            room_order.push(id);
        }
        let mut value = Self {
            is_debug_disabled,
            bytecode_version,
            padding,
            filename,
            config,
            last_obj,
            last_tile,
            game_id,
            guid,
            name,
            major,
            minor,
            release,
            build,
            default_window_width,
            default_window_height,
            info,
            license_crc32,
            license_md5,
            timestamp,
            display_name,
            active_targets,
            function_classifications,
            steam_app_id,
            debugger_port,
            room_order,
            gms2: None,
        };
        if cx.version().is_gms2() {
            let mut uid = [0u8; 40];
            uid.copy_from_slice(c.read_bytes(40)?);
            let info_timestamp_offset = if uid == value.random_uid(true)? {
                true
            } else if uid == value.random_uid(false)? {
                false
            } else {
                return Err(Error::Parse {
                    context: "GEN8",
                    message: "random UID does not match the value derived from the timestamp, \
                              game id, window width, room count and info flags \
                              (\"Unexpected random UID\", UndertaleGeneralInfo.cs:604-641)"
                        .into(),
                });
            };
            let fps = c.read_f32()?;
            let allow_statistics = match c.read_u32()? {
                0 => false,
                1 => true,
                v => {
                    return Err(Error::Parse {
                        context: "GEN8",
                        message: format!(
                            "GMS2AllowStatistics is {v}, not a 32-bit boolean \
                             (UndertaleReader.ReadBoolean, UndertaleIO.cs:366-375)"
                        ),
                    })
                }
            };
            let mut game_guid = [0u8; 16];
            game_guid.copy_from_slice(c.read_bytes(16)?);
            value.gms2 = Some(Gms2Info {
                info_timestamp_offset,
                fps,
                allow_statistics,
                game_guid,
            });
        }
        expect_padding(cx, &c, chunk, "GEN8")?;
        Ok(value)
    }

    fn serialize(&self, w: &mut ChunkWriter) -> Result<()> {
        w.write_u8(u8::from(self.is_debug_disabled));
        w.write_u8(self.bytecode_version.0);
        w.write_u16(self.padding);
        w.write_string(self.filename);
        w.write_string(self.config);
        w.write_u32(self.last_obj);
        w.write_u32(self.last_tile);
        w.write_u32(self.game_id);
        w.write_bytes(&self.guid);
        w.write_string(self.name);
        w.write_u32(self.major);
        w.write_u32(self.minor);
        w.write_u32(self.release);
        w.write_u32(self.build);
        w.write_u32(self.default_window_width);
        w.write_u32(self.default_window_height);
        w.write_u32(self.info.bits());
        w.write_u32(self.license_crc32);
        w.write_bytes(&self.license_md5);
        w.write_u64(self.timestamp);
        w.write_string(self.display_name);
        w.write_u64(self.active_targets);
        w.write_u64(self.function_classifications.bits());
        w.write_i32(self.steam_app_id);
        match (self.bytecode_version.0 >= 14, self.debugger_port) {
            (true, Some(port)) => w.write_u32(port),
            (false, None) => {}
            (present, _) => {
                return Err(Error::Parse {
                    context: "GEN8",
                    message: format!(
                        "debugger port {} for bytecode version {} (present exactly when >= 14, \
                         UndertaleGeneralInfo.cs:508)",
                        if present { "missing" } else { "given" },
                        self.bytecode_version.0
                    ),
                })
            }
        }
        let count = u32::try_from(self.room_order.len()).map_err(|_| Error::Parse {
            context: "GEN8",
            message: "room count does not fit in u32".into(),
        })?;
        w.write_u32(count);
        for &id in &self.room_order {
            w.write_i32(id);
        }
        match (w.version().is_gms2(), &self.gms2) {
            (true, Some(g)) => {
                w.write_bytes(&self.random_uid(g.info_timestamp_offset)?);
                w.write_f32(g.fps);
                w.write_bool32(g.allow_statistics);
                w.write_bytes(&g.game_guid);
            }
            (false, None) => {}
            (gms2, _) => {
                return Err(Error::Parse {
                    context: "GEN8",
                    message: format!(
                        "GameMaker 2 tail {} for a {} file (present exactly when Major >= 2, \
                         UndertaleGeneralInfo.cs:511)",
                        if gms2 { "missing" } else { "given" },
                        if gms2 {
                            "GameMaker 2"
                        } else {
                            "pre-GameMaker 2"
                        }
                    ),
                })
            }
        }
        Ok(())
    }

    /// The one probe that reads GEN8 beyond `TestForCommonGMSVersions`
    /// (already applied by [`crate::detect::initial_version`]): a room-order
    /// entry that references a removed (null) ROOM slot proves GameMaker
    /// 2024.11 (`UndertaleResourceById.PostUnserialize`, `UndertaleIO.cs:
    /// 126-140`). In UndertaleModTool this runs in the real pass, after every
    /// chunk has been read.
    fn detect_version(cx: &ParseCx, chunk: ChunkSlice) -> Result<()> {
        let gen8 = Self::parse(cx, chunk)?;
        for &id in &gen8.room_order {
            if id_refs_removed_object(cx, b"ROOM", id)? {
                note_removed_object(cx);
            }
        }
        Ok(())
    }
}

/// Raise the version to 2024.11 for a GameMaker 2 file, as every site in
/// UndertaleModTool that meets a removed object does
/// (`UndertaleLists.cs:508-520`, `:601-619`, `UndertaleIO.cs:126-140`):
/// `if IsGameMaker2() && !IsVersionAtLeast(2024, 11) SetGMS2Version(2024, 11)`.
pub(crate) fn note_removed_object(cx: &ParseCx) {
    let v = cx.version();
    if v.is_gms2() && !v.is_at_least(2024, 11, 0, 0) {
        set_gms2_version(cx, 2024, 11, 0, 0);
    }
}

/// `UndertaleData.SetGMS2Version(major, minor, release, build)`
/// (`UndertaleData.cs:529-546`) without the LTS argument: replaces the runtime
/// version, leaves the branch.
pub(crate) fn set_gms2_version(cx: &ParseCx, major: u32, minor: u32, release: u32, build: u32) {
    let mut v = cx.version();
    v.runtime = RuntimeVersion::new(major, minor, release, build);
    cx.set_version(v);
}

/// Whether resource id `id` (an `UndertaleResourceById` into the pointer-list
/// chunk `magic`) refers to a removed (null) slot. An id that is negative, out
/// of range, or whose chunk is absent refers to nothing
/// (`UndertaleResourceById.PostUnserialize`, `UndertaleIO.cs:111-142`).
pub(crate) fn id_refs_removed_object(cx: &ParseCx, magic: &[u8; 4], id: i32) -> Result<bool> {
    let Ok(index) = u32::try_from(id) else {
        return Ok(false);
    };
    let Some(slice) = cx.chunk(magic) else {
        return Ok(false);
    };
    let mut c = cx.cursor_at(slice.start);
    let count = c.read_u32()?;
    if index >= count {
        return Ok(false);
    }
    c.skip(4 * index as usize)?;
    Ok(c.read_u32()? == 0)
}
