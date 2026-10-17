//! OPTN chunk: game options.
//!
//! Layout: `UndertaleChunkOPTN : UndertaleSingleChunk<UndertaleOptions>`
//! (`UndertaleChunks.cs:222-225`), the object being `UndertaleOptions.Serialize` /
//! `Unserialize` (`Models/UndertaleGeneralInfo.cs:935-994`, `:997-1059`). There
//! are two layouts, told apart by the first word: `int.MinValue` is the current
//! one, anything else is the legacy GameMaker 8 style one whose flags are
//! separate 32-bit booleans (`UndertaleGeneralInfo.cs:999-1000`).

use bitflags::bitflags;

use crate::chunk::{ChunkData, ChunkSlice};
use crate::chunks::dafl::{chunk_cursor, expect_padding};
use crate::context::ParseCx;
use crate::cursor::Cursor;
use crate::error::{Error, Result};
use crate::string_table::StringRef;
use crate::writer::ChunkWriter;

bitflags! {
    /// `UndertaleOptions.OptionsFlags` (`UndertaleGeneralInfo.cs:749-813`).
    /// Unknown bits are kept.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
    pub struct OptionsFlags: u64 {
        /// UMT `FullScreen` (`UndertaleGeneralInfo.cs:755`).
        const FULL_SCREEN = 0x1;
        /// UMT `InterpolatePixels` (`UndertaleGeneralInfo.cs:759`).
        const INTERPOLATE_PIXELS = 0x2;
        /// UMT `UseNewAudio` (`UndertaleGeneralInfo.cs:763`).
        const USE_NEW_AUDIO = 0x4;
        /// UMT `NoBorder` (`UndertaleGeneralInfo.cs:767`).
        const NO_BORDER = 0x8;
        /// UMT `ShowCursor` (`UndertaleGeneralInfo.cs:771`).
        const SHOW_CURSOR = 0x10;
        /// UMT `Sizeable` (`UndertaleGeneralInfo.cs:775`).
        const SIZEABLE = 0x20;
        /// UMT `StayOnTop` (`UndertaleGeneralInfo.cs:779`).
        const STAY_ON_TOP = 0x40;
        /// UMT `ChangeResolution` (`UndertaleGeneralInfo.cs:783`).
        const CHANGE_RESOLUTION = 0x80;
        /// UMT `NoButtons` (`UndertaleGeneralInfo.cs:785`).
        const NO_BUTTONS = 0x100;
        /// UMT `ScreenKey` (`UndertaleGeneralInfo.cs:786`).
        const SCREEN_KEY = 0x200;
        /// UMT `HelpKey` (`UndertaleGeneralInfo.cs:787`).
        const HELP_KEY = 0x400;
        /// UMT `QuitKey` (`UndertaleGeneralInfo.cs:788`).
        const QUIT_KEY = 0x800;
        /// UMT `SaveKey` (`UndertaleGeneralInfo.cs:789`).
        const SAVE_KEY = 0x1000;
        /// UMT `ScreenShotKey` (`UndertaleGeneralInfo.cs:790`).
        const SCREEN_SHOT_KEY = 0x2000;
        /// UMT `CloseSec` (`UndertaleGeneralInfo.cs:791`).
        const CLOSE_SEC = 0x4000;
        /// UMT `Freeze` (`UndertaleGeneralInfo.cs:792`).
        const FREEZE = 0x8000;
        /// UMT `ShowProgress` (`UndertaleGeneralInfo.cs:793`).
        const SHOW_PROGRESS = 0x10000;
        /// UMT `LoadTransparent` (`UndertaleGeneralInfo.cs:794`).
        const LOAD_TRANSPARENT = 0x20000;
        /// UMT `ScaleProgress` (`UndertaleGeneralInfo.cs:795`).
        const SCALE_PROGRESS = 0x40000;
        /// UMT `DisplayErrors` (`UndertaleGeneralInfo.cs:796`).
        const DISPLAY_ERRORS = 0x80000;
        /// UMT `WriteErrors` (`UndertaleGeneralInfo.cs:797`).
        const WRITE_ERRORS = 0x100000;
        /// UMT `AbortErrors` (`UndertaleGeneralInfo.cs:798`).
        const ABORT_ERRORS = 0x200000;
        /// UMT `VariableErrors` (`UndertaleGeneralInfo.cs:799`).
        const VARIABLE_ERRORS = 0x400000;
        /// UMT `CreationEventOrder` (`UndertaleGeneralInfo.cs:800`).
        const CREATION_EVENT_ORDER = 0x800000;
        /// UMT `UseFrontTouch` (`UndertaleGeneralInfo.cs:801`).
        const USE_FRONT_TOUCH = 0x1000000;
        /// UMT `UseRearTouch` (`UndertaleGeneralInfo.cs:802`).
        const USE_REAR_TOUCH = 0x2000000;
        /// UMT `UseFastCollision` (`UndertaleGeneralInfo.cs:803`).
        const USE_FAST_COLLISION = 0x4000000;
        /// UMT `FastCollisionCompatibility` (`UndertaleGeneralInfo.cs:804`).
        const FAST_COLLISION_COMPATIBILITY = 0x8000000;
        /// UMT `DisableSandbox` (`UndertaleGeneralInfo.cs:805`).
        const DISABLE_SANDBOX = 0x10000000;
        /// UMT `EnableCopyOnWrite` (`UndertaleGeneralInfo.cs:806`).
        const ENABLE_COPY_ON_WRITE = 0x20000000;
        /// UMT `LegacyJsonParsing` (`UndertaleGeneralInfo.cs:807`).
        const LEGACY_JSON_PARSING = 0x40000000;
        /// UMT `LegacyNumberConversion` (`UndertaleGeneralInfo.cs:808`).
        const LEGACY_NUMBER_CONVERSION = 0x80000000;
        /// UMT `LegacyOtherBehavior` (`UndertaleGeneralInfo.cs:809`).
        const LEGACY_OTHER_BEHAVIOR = 0x100000000;
        /// UMT `AudioErrorBehavior` (`UndertaleGeneralInfo.cs:810`).
        const AUDIO_ERROR_BEHAVIOR = 0x200000000;
        /// UMT `AllowInstanceChange` (`UndertaleGeneralInfo.cs:811`).
        const ALLOW_INSTANCE_CHANGE = 0x400000000;
        /// UMT `LegacyPrimitiveDrawing` (`UndertaleGeneralInfo.cs:812`).
        const LEGACY_PRIMITIVE_DRAWING = 0x800000000;
    }
}

impl OptionsFlags {
    /// The flags the legacy layout can express: the ones it reads and writes as
    /// separate booleans (`UndertaleGeneralInfo.cs:955-992`, `:1019-1058`).
    pub const LEGACY: Self = Self::FULL_SCREEN
        .union(Self::INTERPOLATE_PIXELS)
        .union(Self::USE_NEW_AUDIO)
        .union(Self::NO_BORDER)
        .union(Self::SHOW_CURSOR)
        .union(Self::SIZEABLE)
        .union(Self::STAY_ON_TOP)
        .union(Self::CHANGE_RESOLUTION)
        .union(Self::NO_BUTTONS)
        .union(Self::SCREEN_KEY)
        .union(Self::HELP_KEY)
        .union(Self::QUIT_KEY)
        .union(Self::SAVE_KEY)
        .union(Self::SCREEN_SHOT_KEY)
        .union(Self::CLOSE_SEC)
        .union(Self::FREEZE)
        .union(Self::SHOW_PROGRESS)
        .union(Self::LOAD_TRANSPARENT)
        .union(Self::SCALE_PROGRESS)
        .union(Self::DISPLAY_ERRORS)
        .union(Self::WRITE_ERRORS)
        .union(Self::ABORT_ERRORS)
        .union(Self::VARIABLE_ERRORS)
        .union(Self::CREATION_EVENT_ORDER);
}

/// A named constant (`UndertaleOptions.Constant`, `UndertaleGeneralInfo.cs:897-932`):
/// two string pointers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OptionConstant {
    /// `Name` (`UndertaleGeneralInfo.cs:903`).
    pub name: StringRef,
    /// `Value` (`UndertaleGeneralInfo.cs:908`).
    pub value: StringRef,
}

/// Which of the two OPTN layouts the chunk uses (`NewFormat`,
/// `UndertaleGeneralInfo.cs:891`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OptnFormat {
    /// The current layout: `int.MinValue` (`ShaderExtensionFlag`,
    /// `UndertaleGeneralInfo.cs:818`; it is what selects this layout, so it is
    /// not a field), then the shader extension version and the flags as one `u64`.
    Modern {
        /// `ShaderExtensionVersion` (`UndertaleGeneralInfo.cs:823`, read at `:1004`).
        shader_extension_version: i32,
    },
    /// The GameMaker 8 style layout (`UndertaleGeneralInfo.cs:955-992`): the
    /// flags are 32-bit booleans interleaved with the numeric options, so only
    /// [`OptionsFlags::LEGACY`] can be expressed.
    Legacy,
}

/// Parsed OPTN chunk.
#[derive(Debug, Clone, PartialEq)]
pub struct Optn {
    /// Which layout the chunk uses.
    pub format: OptnFormat,
    /// `Info` (`UndertaleGeneralInfo.cs:828`). Under [`OptnFormat::Legacy`] only
    /// [`OptionsFlags::LEGACY`] bits can be set.
    pub info: OptionsFlags,
    /// `Scale` (`UndertaleGeneralInfo.cs:833`).
    pub scale: i32,
    /// `WindowColor` (`UndertaleGeneralInfo.cs:838`).
    pub window_color: u32,
    /// `ColorDepth` (`UndertaleGeneralInfo.cs:843`).
    pub color_depth: u32,
    /// `Resolution` (`UndertaleGeneralInfo.cs:848`).
    pub resolution: u32,
    /// `Frequency` (`UndertaleGeneralInfo.cs:853`).
    pub frequency: u32,
    /// `VertexSync` (`UndertaleGeneralInfo.cs:858`).
    pub vertex_sync: u32,
    /// `Priority` (`UndertaleGeneralInfo.cs:863`).
    pub priority: u32,
    /// `BackImage` (`UndertaleGeneralInfo.cs:868`): an `UndertaleSprite.TextureEntry`,
    /// a nullable pointer to a TPAG item (`UndertaleSprite.cs:311-337`), held as
    /// the item's slot index.
    pub back_image: Option<u32>,
    /// `FrontImage` (`UndertaleGeneralInfo.cs:873`); see [`Optn::back_image`].
    pub front_image: Option<u32>,
    /// `LoadImage` (`UndertaleGeneralInfo.cs:878`); see [`Optn::back_image`].
    pub load_image: Option<u32>,
    /// `LoadAlpha` (`UndertaleGeneralInfo.cs:883`).
    pub load_alpha: u32,
    /// `Constants` (`UndertaleGeneralInfo.cs:888`): a simple list (count, then
    /// the entries inline).
    pub constants: Vec<OptionConstant>,
}

/// One field of the legacy layout: a boolean flag or a numeric/image field.
#[derive(Clone, Copy)]
enum LegacyField {
    Flag(OptionsFlags),
    Scale,
    WindowColor,
    ColorDepth,
    Resolution,
    Frequency,
    VertexSync,
    Priority,
    BackImage,
    FrontImage,
    LoadImage,
    LoadAlpha,
}

/// The legacy field order (`UndertaleGeneralInfo.cs:1019-1058`; the writer's
/// order at `:955-992` is the same).
const LEGACY_ORDER: [LegacyField; 35] = [
    LegacyField::Flag(OptionsFlags::FULL_SCREEN),
    LegacyField::Flag(OptionsFlags::INTERPOLATE_PIXELS),
    LegacyField::Flag(OptionsFlags::USE_NEW_AUDIO),
    LegacyField::Flag(OptionsFlags::NO_BORDER),
    LegacyField::Flag(OptionsFlags::SHOW_CURSOR),
    LegacyField::Scale,
    LegacyField::Flag(OptionsFlags::SIZEABLE),
    LegacyField::Flag(OptionsFlags::STAY_ON_TOP),
    LegacyField::WindowColor,
    LegacyField::Flag(OptionsFlags::CHANGE_RESOLUTION),
    LegacyField::ColorDepth,
    LegacyField::Resolution,
    LegacyField::Frequency,
    LegacyField::Flag(OptionsFlags::NO_BUTTONS),
    LegacyField::VertexSync,
    LegacyField::Flag(OptionsFlags::SCREEN_KEY),
    LegacyField::Flag(OptionsFlags::HELP_KEY),
    LegacyField::Flag(OptionsFlags::QUIT_KEY),
    LegacyField::Flag(OptionsFlags::SAVE_KEY),
    LegacyField::Flag(OptionsFlags::SCREEN_SHOT_KEY),
    LegacyField::Flag(OptionsFlags::CLOSE_SEC),
    LegacyField::Priority,
    LegacyField::Flag(OptionsFlags::FREEZE),
    LegacyField::Flag(OptionsFlags::SHOW_PROGRESS),
    LegacyField::BackImage,
    LegacyField::FrontImage,
    LegacyField::LoadImage,
    LegacyField::Flag(OptionsFlags::LOAD_TRANSPARENT),
    LegacyField::LoadAlpha,
    LegacyField::Flag(OptionsFlags::SCALE_PROGRESS),
    LegacyField::Flag(OptionsFlags::DISPLAY_ERRORS),
    LegacyField::Flag(OptionsFlags::WRITE_ERRORS),
    LegacyField::Flag(OptionsFlags::ABORT_ERRORS),
    LegacyField::Flag(OptionsFlags::VARIABLE_ERRORS),
    LegacyField::Flag(OptionsFlags::CREATION_EVENT_ORDER),
];

fn read_bool32(c: &mut Cursor) -> Result<bool> {
    match c.read_u32()? {
        0 => Ok(false),
        1 => Ok(true),
        v => Err(Error::Parse {
            context: "OPTN",
            message: format!(
                "boolean field is {v}, not 0 or 1 (UndertaleReader.ReadBoolean, \
                 UndertaleIO.cs:366-375)"
            ),
        }),
    }
}

impl ChunkData for Optn {
    const MAGIC: [u8; 4] = *b"OPTN";

    fn parse(cx: &ParseCx, chunk: ChunkSlice) -> Result<Self> {
        let mut c = chunk_cursor(cx, chunk)?;
        let mut value = Self {
            format: OptnFormat::Legacy,
            info: OptionsFlags::empty(),
            scale: 0,
            window_color: 0,
            color_depth: 0,
            resolution: 0,
            frequency: 0,
            vertex_sync: 0,
            priority: 0,
            back_image: None,
            front_image: None,
            load_image: None,
            load_alpha: 0,
            constants: Vec::new(),
        };
        let image = |c: &mut Cursor| cx.opt_object_index(b"TPAG", c.read_u32()?);
        if c.read_i32()? == i32::MIN {
            // UndertaleGeneralInfo.cs:1001-1018.
            let shader_extension_version = c.read_i32()?;
            value.format = OptnFormat::Modern {
                shader_extension_version,
            };
            value.info = OptionsFlags::from_bits_retain(c.read_u64()?);
            value.scale = c.read_i32()?;
            value.window_color = c.read_u32()?;
            value.color_depth = c.read_u32()?;
            value.resolution = c.read_u32()?;
            value.frequency = c.read_u32()?;
            value.vertex_sync = c.read_u32()?;
            value.priority = c.read_u32()?;
            value.back_image = image(&mut c)?;
            value.front_image = image(&mut c)?;
            value.load_image = image(&mut c)?;
            value.load_alpha = c.read_u32()?;
        } else {
            // The first word was only peeked (`reader.Position -= 4`,
            // UndertaleGeneralInfo.cs:1000).
            c.seek(chunk.start);
            for field in &LEGACY_ORDER {
                match *field {
                    LegacyField::Flag(f) => {
                        if read_bool32(&mut c)? {
                            value.info |= f;
                        }
                    }
                    LegacyField::Scale => value.scale = c.read_i32()?,
                    LegacyField::WindowColor => value.window_color = c.read_u32()?,
                    LegacyField::ColorDepth => value.color_depth = c.read_u32()?,
                    LegacyField::Resolution => value.resolution = c.read_u32()?,
                    LegacyField::Frequency => value.frequency = c.read_u32()?,
                    LegacyField::VertexSync => value.vertex_sync = c.read_u32()?,
                    LegacyField::Priority => value.priority = c.read_u32()?,
                    LegacyField::BackImage => value.back_image = image(&mut c)?,
                    LegacyField::FrontImage => value.front_image = image(&mut c)?,
                    LegacyField::LoadImage => value.load_image = image(&mut c)?,
                    LegacyField::LoadAlpha => value.load_alpha = c.read_u32()?,
                }
            }
        }
        let count = c.read_u32()?;
        for _ in 0..count {
            let name = cx.string(c.read_u32()?)?;
            let value_ref = cx.string(c.read_u32()?)?;
            value.constants.push(OptionConstant {
                name,
                value: value_ref,
            });
        }
        expect_padding(cx, &c, chunk, "OPTN")?;
        Ok(value)
    }

    fn serialize(&self, w: &mut ChunkWriter) -> Result<()> {
        match self.format {
            OptnFormat::Modern {
                shader_extension_version,
            } => {
                w.write_i32(i32::MIN);
                w.write_i32(shader_extension_version);
                w.write_u64(self.info.bits());
                w.write_i32(self.scale);
                w.write_u32(self.window_color);
                w.write_u32(self.color_depth);
                w.write_u32(self.resolution);
                w.write_u32(self.frequency);
                w.write_u32(self.vertex_sync);
                w.write_u32(self.priority);
                w.write_opt_object_ref(*b"TPAG", self.back_image);
                w.write_opt_object_ref(*b"TPAG", self.front_image);
                w.write_opt_object_ref(*b"TPAG", self.load_image);
                w.write_u32(self.load_alpha);
            }
            OptnFormat::Legacy => {
                let lost = self.info.difference(OptionsFlags::LEGACY);
                if !lost.is_empty() {
                    return Err(Error::Unsupported {
                        chunk: "OPTN",
                        message: format!(
                            "flags {lost:?} cannot be expressed in the legacy layout \
                             (UndertaleGeneralInfo.cs:955-992); UndertaleModTool drops them"
                        ),
                    });
                }
                for field in &LEGACY_ORDER {
                    match *field {
                        LegacyField::Flag(f) => w.write_bool32(self.info.contains(f)),
                        LegacyField::Scale => w.write_i32(self.scale),
                        LegacyField::WindowColor => w.write_u32(self.window_color),
                        LegacyField::ColorDepth => w.write_u32(self.color_depth),
                        LegacyField::Resolution => w.write_u32(self.resolution),
                        LegacyField::Frequency => w.write_u32(self.frequency),
                        LegacyField::VertexSync => w.write_u32(self.vertex_sync),
                        LegacyField::Priority => w.write_u32(self.priority),
                        LegacyField::BackImage => w.write_opt_object_ref(*b"TPAG", self.back_image),
                        LegacyField::FrontImage => {
                            w.write_opt_object_ref(*b"TPAG", self.front_image)
                        }
                        LegacyField::LoadImage => w.write_opt_object_ref(*b"TPAG", self.load_image),
                        LegacyField::LoadAlpha => w.write_u32(self.load_alpha),
                    }
                }
            }
        }
        let count = u32::try_from(self.constants.len()).map_err(|_| Error::Parse {
            context: "OPTN",
            message: "constant count does not fit in u32".into(),
        })?;
        w.write_u32(count);
        for k in &self.constants {
            w.write_string(k.name);
            w.write_string(k.value);
        }
        Ok(())
    }
}
