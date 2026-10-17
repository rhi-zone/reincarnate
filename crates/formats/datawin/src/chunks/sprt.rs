//! SPRT chunk: sprites.
//!
//! Layout: `UndertaleChunkSPRT` (UndertaleChunks.cs:595-760) over
//! `UndertaleListChunk`: one `UndertalePointerList<UndertaleSprite>`
//! (UndertaleLists.cs:398-586) whose objects are `PrePaddedObject`s: each
//! sprite is preceded by zero padding to 4 bytes (`SerializePrePadding`,
//! Models/UndertaleSprite.cs:1021-1031; UndertaleLists.cs:466-470).
//!
//! A sprite (Models/UndertaleSprite.cs:374-546, :593-780) starts with name,
//! width, height, four margins, transparent/smooth/preload (32-bit booleans),
//! bounding box mode, separation mask type and origin. The next word is the
//! texture count of a plain sprite, or `-1`, which marks a "special" sprite
//! (:609): then follow `SVersion`, the sprite type and, in GMS2, the playback
//! speed, speed type and (by `SVersion`) the sequence and nine-slice offsets,
//! then the type's own data, then the sequence and nine-slice data the offsets
//! point at.
//!
//! A GMS2 sprite of `SVersion >= 2` can embed a sequence (`UndertaleSequence`
//! with its tracks, keyframes and animation curves); it is the [`sequence`]
//! module here.

use crate::chunk::{ChunkData, ChunkSlice};
use crate::chunks::tpag::{
    checked_count, expect_object_at, expect_zero_tail, note_null_pointers, parse_error,
    read_bool32, read_pointer_list, set_gms2_version, skip_alignment,
};
use crate::context::ParseCx;
use crate::cursor::Cursor;
use crate::error::{Error, Result};
use crate::string_table::StringRef;
use crate::version::{FormatVersion, RuntimeVersion};
use crate::writer::ChunkWriter;

// ---------------------------------------------------------------------------
// Enums and small records
// ---------------------------------------------------------------------------

/// Separation mask type (`SepMaskType`, Models/UndertaleSprite.cs:303-308).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SepMaskType {
    /// Axis-aligned rectangle.
    AxisAlignedRect = 0,
    /// Precise per-pixel masks.
    Precise = 1,
    /// Rotated rectangle.
    RotatedRect = 2,
}

impl SepMaskType {
    fn from_u32(v: u32) -> Result<Self> {
        match v {
            0 => Ok(Self::AxisAlignedRect),
            1 => Ok(Self::Precise),
            2 => Ok(Self::RotatedRect),
            v => Err(parse_error(
                "SPRT",
                format!("unknown separation mask type {v} (UndertaleSprite.cs:303-308)"),
            )),
        }
    }
}

/// Unit of the playback speed (`AnimSpeedType`, Models/UndertaleSprite.cs:14-18).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnimSpeedType {
    /// Frames per second.
    FramesPerSecond = 0,
    /// Frames per game frame.
    FramesPerGameFrame = 1,
}

impl AnimSpeedType {
    fn from_u32(v: u32) -> Result<Self> {
        match v {
            0 => Ok(Self::FramesPerSecond),
            1 => Ok(Self::FramesPerGameFrame),
            v => Err(parse_error(
                "SPRT",
                format!("unknown animation speed type {v} (UndertaleSprite.cs:14-18)"),
            )),
        }
    }
}

/// Playback speed of a GMS2 special sprite (`GMS2PlaybackSpeed`,
/// `GMS2PlaybackSpeedType`; UndertaleSprite.cs:145-146, :619-620).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Playback {
    /// `GMS2PlaybackSpeed` (default 15).
    pub speed: f32,
    /// `GMS2PlaybackSpeedType`.
    pub speed_type: AnimSpeedType,
}

/// How a nine-slice region tiles (`NineSlice.TileMode`, UndertaleSprite.cs:1046-1053).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TileMode {
    /// Stretch.
    Stretch = 0,
    /// Repeat.
    Repeat = 1,
    /// Mirror.
    Mirror = 2,
    /// Blank repeat.
    BlankRepeat = 3,
    /// Hide.
    Hide = 4,
}

impl TileMode {
    fn from_i32(v: i32) -> Result<Self> {
        match v {
            0 => Ok(Self::Stretch),
            1 => Ok(Self::Repeat),
            2 => Ok(Self::Mirror),
            3 => Ok(Self::BlankRepeat),
            4 => Ok(Self::Hide),
            v => Err(parse_error(
                "SPRT",
                format!("unknown nine-slice tile mode {v} (UndertaleSprite.cs:1046-1053)"),
            )),
        }
    }
}

/// Nine-slice data, `SVersion >= 3` (`NineSlice`, UndertaleSprite.cs:1034-1078).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NineSlice {
    /// `Left`.
    pub left: i32,
    /// `Top`.
    pub top: i32,
    /// `Right`.
    pub right: i32,
    /// `Bottom`.
    pub bottom: i32,
    /// `Enabled`.
    pub enabled: bool,
    /// `TileModes`.
    pub tile_modes: [TileMode; 5],
}

/// The frames and collision masks of a sprite (the layout shared by plain
/// sprites and special sprites of type "normal", UndertaleSprite.cs:543-544,
/// :417-418, :548-566, :949-980).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpriteFrames {
    /// `Textures`: one TPAG item index per frame (:135); `None` for a null
    /// pointer (`TextureEntry.Texture`, :316).
    pub tpag_indices: Vec<Option<u32>>,
    /// `CollisionMasks`: each mask is `(w + 7) / 8 * h` bytes, with the
    /// dimensions of the sprite or, from 2024.6, of its bounding box (:919-926).
    pub masks: Vec<Vec<u8>>,
}

// ---------------------------------------------------------------------------
// Spine
// ---------------------------------------------------------------------------

/// One Spine atlas page (`UndertaleSpineTextureEntry`, UndertaleSprite.cs:1082-1165).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpinePage {
    /// `PageWidth`.
    pub page_width: i32,
    /// `PageHeight`.
    pub page_height: i32,
    /// The atlas image, or its length in the sprite's texture entry.
    pub data: SpinePageData,
}

/// What a Spine page stores (UndertaleSprite.cs:1110-1134).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpinePageData {
    /// `TexBlob`: a length-prefixed PNG or GameMaker QOI blob (before non-LTS 2023.1).
    Blob(Vec<u8>),
    /// `TextureEntryLength`: from non-LTS 2023.1 (:1114-1117).
    EntryLength(i32),
}

/// The Spine atlas pages, by format version (UndertaleSprite.cs:440-475, :677-713).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpinePages {
    /// Version 1: one PNG atlas, stored inline.
    V1 {
        /// `PageWidth`.
        page_width: i32,
        /// `PageHeight`.
        page_height: i32,
        /// `TexBlob`.
        tex_blob: Vec<u8>,
    },
    /// Version 2: any number of atlases.
    V2(Vec<SpinePage>),
    /// Version 3: atlases that may be QOI blobs; the cache version is 1
    /// (UndertaleSprite.cs:668).
    V3(Vec<SpinePage>),
}

/// A Spine sprite (`SpriteType.Spine`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpineSprite {
    /// The sprite's texture entries, stored from non-LTS 2023.1 (:431-432,
    /// :658-662); `None` before.
    pub textures: Option<Vec<Option<u32>>>,
    /// `SpineJSON`. Stored obfuscated (:568-590); valid UTF-8 is required, since
    /// UndertaleModTool converts the bytes to a string.
    pub json: String,
    /// `SpineAtlas`, stored like the JSON.
    pub atlas: String,
    /// The atlas pages.
    pub pages: SpinePages,
}

// ---------------------------------------------------------------------------
// SWF (UndertaleSprite.cs:1169-1341, :2041-2326)
// ---------------------------------------------------------------------------

/// A 3x3 transformation matrix (`UndertaleVectorMatrix33`, :1199-1218).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Matrix33(pub [f32; 9]);

/// A colour transform (`UndertaleYYSWFMatrixColor`, :1170-1196).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MatrixColor {
    /// `Additive`.
    pub additive: [i32; 4],
    /// `Multiply`.
    pub multiply: [i32; 4],
}

/// An object placed in a timeline frame (`UndertaleYYSWFTimelineObject`, :1221-1263).
#[derive(Debug, Clone, PartialEq)]
pub struct TimelineObject {
    /// `CharID`.
    pub char_id: i32,
    /// `CharIndex`.
    pub char_index: i32,
    /// `Depth`.
    pub depth: i32,
    /// `ClippingDepth`.
    pub clipping_depth: i32,
    /// `ColorMatrix`.
    pub color_matrix: MatrixColor,
    /// `MinX`.
    pub min_x: f32,
    /// `MaxX`.
    pub max_x: f32,
    /// `MinY`.
    pub min_y: f32,
    /// `MaxY`.
    pub max_y: f32,
    /// `TransformationMatrix`.
    pub transformation_matrix: Matrix33,
}

/// A timeline frame (`UndertaleYYSWFTimelineFrame`, :1266-1302).
#[derive(Debug, Clone, PartialEq)]
pub struct TimelineFrame {
    /// `MinX`.
    pub min_x: f32,
    /// `MaxX`.
    pub max_x: f32,
    /// `MinY`.
    pub min_y: f32,
    /// `MaxY`.
    pub max_y: f32,
    /// `FrameObjects`.
    pub objects: Vec<TimelineObject>,
}

/// A point with `f32` coordinates (`UndertaleVector2F`, :1638-1662).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Vec2F {
    /// `X`.
    pub x: f32,
    /// `Y`.
    pub y: f32,
}

/// A point with `i32` coordinates (`UndertaleVector2`, :1611-1635).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Vec2I {
    /// `X`.
    pub x: i32,
    /// `Y`.
    pub y: i32,
}

/// RGBA colour bytes (`UndertaleVectorSolidFillData`, `UndertaleVectorLineStyleData`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgba {
    /// Red.
    pub red: u8,
    /// Green.
    pub green: u8,
    /// Blue.
    pub blue: u8,
    /// Alpha.
    pub alpha: u8,
}

/// Gradient kind (`UndertaleVectorGradientFillType`, :1369-1373).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GradientFillType {
    /// Linear.
    Linear = 0,
    /// Radial.
    Radial = 1,
}

/// Bitmap fill kind (`UndertaleVectorBitmapFillType`, :1361-1367).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BitmapFillType {
    /// Repeat.
    Repeat = 0,
    /// Clamp.
    Clamp = 1,
    /// Repeat with point sampling.
    RepeatPoint = 2,
    /// Clamp with point sampling.
    ClampPoint = 3,
}

/// A gradient record (`UndertaleVectorGradientRecord`, :1403-1430).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GradientRecord {
    /// `Ratio`.
    pub ratio: i32,
    /// The colour.
    pub color: Rgba,
}

/// A fill style (`UndertaleVectorFillData`, :1504-1575). The invalid fill type
/// is refused: reading it only warns and loses the data (:1567-1572).
#[derive(Debug, Clone, PartialEq)]
pub enum FillStyle {
    /// `FillSolid`.
    Solid(Rgba),
    /// `FillGradient` (:1433-1477).
    Gradient {
        /// `GradientFillType`.
        kind: GradientFillType,
        /// `TPEIndex`; stored from 2022.1.
        tpe_index: Option<i32>,
        /// `TransformationMatrix`.
        transformation_matrix: Matrix33,
        /// `Records`.
        records: Vec<GradientRecord>,
    },
    /// `FillBitmap` (:1480-1501).
    Bitmap {
        /// `BitmapFillType`.
        kind: BitmapFillType,
        /// `CharID`.
        char_id: i32,
        /// `TransformationMatrix`.
        transformation_matrix: Matrix33,
    },
}

/// A style group (`UndertaleStyleGroup<T>`, :1984-2039).
#[derive(Debug, Clone, PartialEq)]
pub struct StyleGroup<T> {
    /// `FillStyles`.
    pub fill_styles: Vec<FillStyle>,
    /// `LineStyles`.
    pub line_styles: Vec<Rgba>,
    /// `Subshapes`.
    pub subshapes: Vec<T>,
}

/// A shape (`UndertaleShapeData<T>`, :1927-1960).
#[derive(Debug, Clone, PartialEq)]
pub struct ShapeData<T> {
    /// `MinX`.
    pub min_x: f32,
    /// `MaxX`.
    pub max_x: f32,
    /// `MinY`.
    pub min_y: f32,
    /// `MaxY`.
    pub max_y: f32,
    /// `StyleGroups`.
    pub style_groups: Vec<StyleGroup<T>>,
}

/// A sub-shape of a YYSWF shape (`UndertaleYYSWFSubShapeData`, :1665-1817).
#[derive(Debug, Clone, PartialEq)]
pub struct SwfSubShape {
    /// `FillStyleOne`.
    pub fill_style_one: i32,
    /// `FillStyleTwo`.
    pub fill_style_two: i32,
    /// `LineStyle`.
    pub line_style: i32,
    /// `Points`.
    pub points: Vec<Vec2F>,
    /// `Lines`.
    pub lines: Vec<Vec2I>,
    /// `Triangles`: vertex indices, three per triangle.
    pub triangles: Vec<i32>,
    /// `LinePoints`.
    pub line_points: Vec<Vec2F>,
    /// `LineTriangles`: three per triangle.
    pub line_triangles: Vec<i32>,
    /// `AALines`.
    pub aa_lines: Vec<Vec2I>,
    /// `AAVectors`.
    pub aa_vectors: Vec<Vec2F>,
    /// `LineAALines`.
    pub line_aa_lines: Vec<Vec2I>,
    /// `LineAAVectors`.
    pub line_aa_vectors: Vec<Vec2F>,
}

/// The bitmap type of a YYSWF bitmap (`UndertaleYYSWFBitmapType`, :2041-2053).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SwfBitmapType {
    /// `TypeJPEGNoHeader`.
    JpegNoHeader = 0,
    /// `TypeJPEG`.
    Jpeg = 1,
    /// `TypeJPEGWithAlpha`.
    JpegWithAlpha = 2,
    /// `TypePNG`.
    Png = 3,
    /// `TypeGIF`.
    Gif = 4,
    /// `TypeLossless8bit`.
    Lossless8bit = 5,
    /// `TypeLossless15bit`.
    Lossless15bit = 6,
    /// `TypeLossless24bit`.
    Lossless24bit = 7,
    /// `TypeLossless8bitA`.
    Lossless8bitA = 8,
    /// `TypeLossless32bit`.
    Lossless32bit = 9,
}

/// Where a YYSWF bitmap's pixels are (UndertaleSprite.cs:2056-2127).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SwfBitmapStorage {
    /// `TPEIndex`, from 2022.1.
    TpeIndex(i32),
    /// The data inline (before 2022.1): lengths, bytes, 4-byte alignment.
    Inline {
        /// `ImageData` (empty = absent).
        image: Vec<u8>,
        /// `AlphaData` (empty = absent).
        alpha: Vec<u8>,
        /// `ColorPaletteData` (empty = absent).
        color_palette: Vec<u8>,
    },
}

/// A YYSWF bitmap (`UndertaleYYSWFBitmapData`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SwfBitmap {
    /// `Type`.
    pub bitmap_type: SwfBitmapType,
    /// `Width`.
    pub width: i32,
    /// `Height`.
    pub height: i32,
    /// The pixels.
    pub storage: SwfBitmapStorage,
}

/// A used item of a YYSWF timeline (`UndertaleYYSWFItem`, :2131-2204). Font,
/// text field, sprite and invalid items are refused: reading them only warns
/// and loses the data (:2187-2195).
#[derive(Debug, Clone, PartialEq)]
pub enum SwfItem {
    /// `ItemShape`.
    Shape {
        /// `ID`.
        id: i32,
        /// `ShapeData`.
        shape: ShapeData<SwfSubShape>,
    },
    /// `ItemBitmap`.
    Bitmap {
        /// `ID`.
        id: i32,
        /// `BitmapData`.
        bitmap: SwfBitmap,
    },
}

/// A YYSWF timeline (`UndertaleYYSWFTimeline`, :2207-2278).
#[derive(Debug, Clone, PartialEq)]
pub struct SwfTimeline {
    /// `UsedItems`.
    pub used_items: Vec<SwfItem>,
    /// `Framerate`.
    pub framerate: i32,
    /// `MinX`.
    pub min_x: f32,
    /// `MaxX`.
    pub max_x: f32,
    /// `MinY`.
    pub min_y: f32,
    /// `MaxY`.
    pub max_y: f32,
    /// `MaskWidth`.
    pub mask_width: i32,
    /// `MaskHeight`.
    pub mask_height: i32,
    /// `Frames`.
    pub frames: Vec<TimelineFrame>,
    /// `CollisionMasks`: the RLE data of each mask (`UndertaleYYSWFCollisionMask`,
    /// :1305-1341).
    pub collision_masks: Vec<Vec<u8>>,
}

/// The SWF data of a sprite (`UndertaleYYSWF`, :2281-2326).
#[derive(Debug, Clone, PartialEq)]
pub struct Yyswf {
    /// `JPEGTable` (empty = absent).
    pub jpeg_table: Vec<u8>,
    /// `Version` (7 or 8).
    pub version: i32,
    /// `Timeline`.
    pub timeline: SwfTimeline,
}

/// A SWF sprite (`SpriteType.SWF`, UndertaleSprite.cs:420-424, :639-653).
#[derive(Debug, Clone, PartialEq)]
pub struct SwfSprite {
    /// `SWFVersion` (7 or 8).
    pub swf_version: i32,
    /// `Textures`; stored exactly when `swf_version` is 8.
    pub textures: Option<Vec<Option<u32>>>,
    /// `YYSWF`.
    pub yyswf: Yyswf,
}

// ---------------------------------------------------------------------------
// Vector
// ---------------------------------------------------------------------------

/// A sub-shape of a vector shape (`UndertaleVectorSubShapeData`, :1820-1924).
#[derive(Debug, Clone, PartialEq)]
pub struct VectorSubShape {
    /// `FillStyleOne`.
    pub fill_style_one: i32,
    /// `FillStyleTwo`.
    pub fill_style_two: i32,
    /// `LineStyle`.
    pub line_style: i32,
    /// `Points`.
    pub points: Vec<Vec2F>,
    /// `PointColors`.
    pub point_colors: Vec<u32>,
    /// `Triangles`: three indices per triangle.
    pub triangles: Vec<i32>,
    /// `AALines`.
    pub aa_lines: Vec<Vec2I>,
    /// `AAVectors`.
    pub aa_vectors: Vec<Vec2F>,
}

/// A vector shape (`UndertaleVectorShapeData`, :1963-1981).
#[derive(Debug, Clone, PartialEq)]
pub struct VectorShape {
    /// `Version` (3 or 4).
    pub version: i32,
    /// The shape.
    pub shape: ShapeData<VectorSubShape>,
}

/// A vector sprite (`SpriteType.Vector`, UndertaleSprite.cs:478-519, :716-759).
#[derive(Debug, Clone, PartialEq)]
pub struct VectorSprite {
    /// `Textures`.
    pub textures: Vec<Option<u32>>,
    /// `VectorFrameToShapeMap`; stored for vector version 4 only (before it is
    /// implicitly `[0]`, :743).
    pub frame_to_shape_map: Option<Vec<i32>>,
    /// `VectorShapes`; exactly one before vector version 4 (:498).
    pub shapes: Vec<VectorShape>,
    /// `VectorCollisionMaskWidth`.
    pub collision_mask_width: i32,
    /// `VectorCollisionMaskHeight`.
    pub collision_mask_height: i32,
    /// `VectorCollisionMaskRLEData`; at most one before vector version 4 (:507-510).
    pub collision_mask_rle: Vec<Vec<u8>>,
    /// `VectorVersion` (3 or 4).
    pub version: i32,
}

// ---------------------------------------------------------------------------
// Sprites
// ---------------------------------------------------------------------------

/// The type-specific data of a special sprite (`SpriteType`, UndertaleSprite.cs:280-298).
#[derive(Debug, Clone, PartialEq)]
pub enum SpriteKind {
    /// `Normal`.
    Normal(SpriteFrames),
    /// `SWF`.
    Swf(SwfSprite),
    /// `Spine`.
    Spine(SpineSprite),
    /// `Vector`.
    Vector(VectorSprite),
}

/// A special sprite: the word after the origin is `-1` (UndertaleSprite.cs:390-540, :609-773).
#[derive(Debug, Clone, PartialEq)]
pub struct SpecialSprite {
    /// `SVersion` (:143).
    pub version: u32,
    /// `GMS2PlaybackSpeed` and its type; stored exactly in GMS2 files (:398-401).
    pub playback: Option<Playback>,
    /// The type-specific data.
    pub kind: SpriteKind,
    /// `V2Sequence`; its offset is stored from `SVersion` 2 in GMS2 files
    /// (:402-405), and `None` there is offset 0.
    pub sequence: Option<Sequence>,
    /// `V3NineSlice`; its offset is stored from `SVersion` 3 in GMS2 files
    /// (:406-409), and `None` there is offset 0.
    pub nine_slice: Option<NineSlice>,
}

/// The body of a sprite after the origin.
#[derive(Debug, Clone, PartialEq)]
pub enum SpriteBody {
    /// A plain sprite (`IsSpecialType == false`, :541-545).
    Plain(SpriteFrames),
    /// A special sprite.
    Special(Box<SpecialSprite>),
}

/// A sprite entry in the SPRT chunk (`UndertaleSprite`).
#[derive(Debug, Clone, PartialEq)]
pub struct SpriteEntry {
    /// Reference to the sprite name string (:28).
    pub name: StringRef,
    /// Sprite width in pixels (:33).
    pub width: u32,
    /// Sprite height in pixels (:38).
    pub height: u32,
    /// Bounding box left (`MarginLeft`, :43).
    pub bbox_left: i32,
    /// Bounding box right (`MarginRight`, :48).
    pub bbox_right: i32,
    /// Bounding box bottom (`MarginBottom`, :53).
    pub bbox_bottom: i32,
    /// Bounding box top (`MarginTop`, :58).
    pub bbox_top: i32,
    /// Whether the sprite is transparent (:63).
    pub transparent: bool,
    /// Whether to smooth edges (:68).
    pub smooth: bool,
    /// Whether to preload the sprite (:73).
    pub preload: bool,
    /// Bounding box mode (:78).
    pub bbox_mode: u32,
    /// Separation mask type (`SepMasks`, :83).
    pub sep_masks: SepMaskType,
    /// Origin X (:89).
    pub origin_x: i32,
    /// Origin Y (:94).
    pub origin_y: i32,
    /// Everything after the origin.
    pub body: SpriteBody,
}

/// Parsed SPRT chunk.
#[derive(Debug, Clone, PartialEq)]
pub struct Sprt {
    /// One slot per pointer-list entry; `None` is a null pointer (an object
    /// removed by GameMaker's asset compiler, 2024.11+).
    pub sprites: Vec<Option<SpriteEntry>>,
}

// ---------------------------------------------------------------------------
// Reading
// ---------------------------------------------------------------------------

/// Reader state shared by the sprite readers.
struct Rd<'a, 'b> {
    cx: &'a ParseCx<'b>,
    c: Cursor<'b>,
    v: FormatVersion,
    /// Versions the data being read implies (the probes UndertaleModTool runs
    /// while reading sequences).
    raised: Raised,
}

/// Versions that reading a sequence found.
#[derive(Default)]
struct Raised {
    /// Animation curves with Bezier handles (count pass,
    /// UndertaleAnimationCurve.cs:192-211).
    v2_3_1: bool,
    /// A text track (real pass, UndertaleSequence.cs:667-668).
    v2022_2: bool,
}

impl Rd<'_, '_> {
    fn count(&mut self, min_elem: usize) -> Result<usize> {
        let n = self.c.read_i32()?;
        let n =
            usize::try_from(n).map_err(|_| parse_error("SPRT", format!("negative count {n}")))?;
        checked_count(
            self.cx,
            u32::try_from(n).expect("i32 fits"),
            min_elem,
            "SPRT",
        )
    }

    fn texture_list(&mut self) -> Result<Vec<Option<u32>>> {
        let n = checked_count(self.cx, self.c.read_u32()?, 4, "SPRT")?;
        let mut v = Vec::with_capacity(n);
        for _ in 0..n {
            v.push(self.cx.opt_object_index(b"TPAG", self.c.read_u32()?)?);
        }
        Ok(v)
    }

    fn bytes(&mut self, n: usize) -> Result<Vec<u8>> {
        Ok(self.c.read_bytes(n)?.to_vec())
    }

    fn f32s<const N: usize>(&mut self) -> Result<[f32; N]> {
        let mut a = [0f32; N];
        for x in &mut a {
            *x = self.c.read_f32()?;
        }
        Ok(a)
    }

    fn i32s<const N: usize>(&mut self) -> Result<[i32; N]> {
        let mut a = [0i32; N];
        for x in &mut a {
            *x = self.c.read_i32()?;
        }
        Ok(a)
    }

    fn align4(&mut self) -> Result<()> {
        skip_alignment(&mut self.c, 4, "SPRT")
    }

    fn rgba(&mut self) -> Result<Rgba> {
        Ok(Rgba {
            red: self.c.read_u8()?,
            green: self.c.read_u8()?,
            blue: self.c.read_u8()?,
            alpha: self.c.read_u8()?,
        })
    }

    fn vec2f(&mut self) -> Result<Vec2F> {
        Ok(Vec2F {
            x: self.c.read_f32()?,
            y: self.c.read_f32()?,
        })
    }

    fn vec2i(&mut self) -> Result<Vec2I> {
        Ok(Vec2I {
            x: self.c.read_i32()?,
            y: self.c.read_i32()?,
        })
    }

    fn matrix(&mut self) -> Result<Matrix33> {
        Ok(Matrix33(self.f32s::<9>()?))
    }

    fn list<T>(&mut self, n: usize, mut f: impl FnMut(&mut Self) -> Result<T>) -> Result<Vec<T>> {
        let mut v = Vec::with_capacity(n);
        for _ in 0..n {
            v.push(f(self)?);
        }
        Ok(v)
    }
}

/// Dimensions of a sprite as far as masks are concerned.
#[derive(Clone, Copy)]
struct MaskDims {
    width: u32,
    height: u32,
    left: i32,
    right: i32,
    bottom: i32,
    top: i32,
}

impl MaskDims {
    /// `CalculateMaskDimensions` (UndertaleSprite.cs:919-926), as a byte length
    /// per mask (`(w + 7) / 8 * h`, :957).
    fn mask_len(&self, v: FormatVersion) -> Result<usize> {
        let (w, h) = if v.is_at_least(2024, 6, 0, 0) {
            (
                i64::from(self.right) - i64::from(self.left) + 1,
                i64::from(self.bottom) - i64::from(self.top) + 1,
            )
        } else {
            (i64::from(self.width as i32), i64::from(self.height as i32))
        };
        let len = (w + 7) / 8 * h;
        usize::try_from(len).map_err(|_| {
            parse_error(
                "SPRT",
                format!("collision mask dimensions {w}x{h} give a negative mask size"),
            )
        })
    }
}

fn read_frames(r: &mut Rd, dims: &MaskDims) -> Result<SpriteFrames> {
    let tpag_indices = r.texture_list()?;
    // ReadMaskData (UndertaleSprite.cs:949-980).
    let mask_count = r.c.read_u32()? as usize;
    let len = dims.mask_len(r.v)?;
    if mask_count > r.cx.file().len() || len.saturating_mul(mask_count) > r.cx.file().len() {
        return Err(parse_error(
            "SPRT",
            format!("{mask_count} masks of {len} bytes cannot fit in the file"),
        ));
    }
    let mut masks = Vec::with_capacity(mask_count);
    for _ in 0..mask_count {
        masks.push(r.bytes(len)?);
    }
    // Padding of the total to 4 bytes, which must be zero ("Mask padding").
    let total = len * mask_count;
    for _ in 0..(4 - total % 4) % 4 {
        if r.c.read_u8()? != 0 {
            return Err(parse_error(
                "SPRT",
                "mask padding is not zero (UndertaleSprite.cs:965-972)".into(),
            ));
        }
    }
    Ok(SpriteFrames {
        tpag_indices,
        masks,
    })
}

fn decode_spine_blob(mut blob: Vec<u8>) -> Vec<u8> {
    // UndertaleSprite.cs:568-578.
    let mut k: u32 = 42;
    for b in &mut blob {
        *b = b.wrapping_sub(k as u8);
        k = k.wrapping_mul(k.wrapping_add(1));
    }
    blob
}

fn encode_spine_blob(mut blob: Vec<u8>) -> Vec<u8> {
    // UndertaleSprite.cs:580-590.
    let mut k: u32 = 42;
    for b in &mut blob {
        *b = b.wrapping_add(k as u8);
        k = k.wrapping_mul(k.wrapping_add(1));
    }
    blob
}

fn spine_text(blob: Vec<u8>, what: &str) -> Result<String> {
    String::from_utf8(decode_spine_blob(blob)).map_err(|_| {
        parse_error(
            "SPRT",
            format!("Spine {what} is not valid UTF-8; UndertaleModTool would convert it lossily (UndertaleSprite.cs:687-688)"),
        )
    })
}

fn read_spine(r: &mut Rd) -> Result<SpineSprite> {
    r.align4()?;
    let textures = if r.v.is_non_lts_at_least(2023, 1, 0, 0) {
        Some(r.texture_list()?)
    } else {
        None
    };
    let spine_version = r.c.read_i32()?;
    if !(1..=3).contains(&spine_version) {
        return Err(parse_error(
            "SPRT",
            format!("invalid Spine format version number, expected 3, 2 or 1, got {spine_version}"),
        ));
    }
    if spine_version >= 3 {
        let cache = r.c.read_i32()?;
        if cache != 1 {
            return Err(parse_error(
                "SPRT",
                format!("invalid Spine cache format version number, expected 1, got {cache}"),
            ));
        }
    }
    let json_len = r.count(1)?;
    let atlas_len = r.count(1)?;
    // The count in versions 2 and 3, the size in bytes in version 1.
    let textures_field = r.c.read_i32()?;
    let (json, atlas, pages) = match spine_version {
        1 => {
            let page_width = r.c.read_i32()?;
            let page_height = r.c.read_i32()?;
            let json = spine_text(r.bytes(json_len)?, "JSON")?;
            let atlas = spine_text(r.bytes(atlas_len)?, "atlas")?;
            let tex_len = usize::try_from(textures_field)
                .map_err(|_| parse_error("SPRT", "negative Spine texture size".into()))?;
            let tex_blob = r.bytes(tex_len)?;
            (
                json,
                atlas,
                SpinePages::V1 {
                    page_width,
                    page_height,
                    tex_blob,
                },
            )
        }
        _ => {
            let json = spine_text(r.bytes(json_len)?, "JSON")?;
            let atlas = spine_text(r.bytes(atlas_len)?, "atlas")?;
            let n = usize::try_from(textures_field)
                .map_err(|_| parse_error("SPRT", "negative Spine texture count".into()))?;
            let n = checked_count(r.cx, u32::try_from(n).expect("i32 fits"), 8, "SPRT")?;
            let mut pages = Vec::with_capacity(n);
            for _ in 0..n {
                let page_width = r.c.read_i32()?;
                let page_height = r.c.read_i32()?;
                let data = if r.v.is_non_lts_at_least(2023, 1, 0, 0) {
                    SpinePageData::EntryLength(r.c.read_i32()?)
                } else {
                    let len = r.count(1)?;
                    SpinePageData::Blob(r.bytes(len)?)
                };
                pages.push(SpinePage {
                    page_width,
                    page_height,
                    data,
                });
            }
            if spine_version == 2 {
                (json, atlas, SpinePages::V2(pages))
            } else {
                (json, atlas, SpinePages::V3(pages))
            }
        }
    };
    Ok(SpineSprite {
        textures,
        json,
        atlas,
        pages,
    })
}

fn read_shape<T>(r: &mut Rd, mut sub: impl FnMut(&mut Rd) -> Result<T>) -> Result<ShapeData<T>> {
    let [min_x, max_x, min_y, max_y] = r.f32s::<4>()?;
    let groups = r.count(12)?;
    let mut style_groups = Vec::with_capacity(groups);
    for _ in 0..groups {
        let f = r.count(4)?;
        let l = r.count(4)?;
        let s = r.count(4)?;
        let mut fill_styles = Vec::with_capacity(f);
        for _ in 0..f {
            fill_styles.push(read_fill(r)?);
        }
        let line_styles = r.list(l, |r| r.rgba())?;
        let mut subshapes = Vec::with_capacity(s);
        for _ in 0..s {
            subshapes.push(sub(r)?);
        }
        style_groups.push(StyleGroup {
            fill_styles,
            line_styles,
            subshapes,
        });
    }
    Ok(ShapeData {
        min_x,
        max_x,
        min_y,
        max_y,
        style_groups,
    })
}

fn read_fill(r: &mut Rd) -> Result<FillStyle> {
    match r.c.read_i32()? {
        1 => Ok(FillStyle::Solid(r.rgba()?)),
        2 => {
            let kind = match r.c.read_i32()? {
                0 => GradientFillType::Linear,
                1 => GradientFillType::Radial,
                v => {
                    return Err(parse_error(
                        "SPRT",
                        format!("unknown gradient fill type {v}"),
                    ))
                }
            };
            let tpe_index = if r.v.is_at_least(2022, 1, 0, 0) {
                Some(r.c.read_i32()?)
            } else {
                None
            };
            let transformation_matrix = r.matrix()?;
            let n = r.count(5)?;
            let records = r.list(n, |r| {
                Ok(GradientRecord {
                    ratio: r.c.read_i32()?,
                    color: r.rgba()?,
                })
            })?;
            Ok(FillStyle::Gradient {
                kind,
                tpe_index,
                transformation_matrix,
                records,
            })
        }
        3 => {
            let kind = match r.c.read_i32()? {
                0 => BitmapFillType::Repeat,
                1 => BitmapFillType::Clamp,
                2 => BitmapFillType::RepeatPoint,
                3 => BitmapFillType::ClampPoint,
                v => return Err(parse_error("SPRT", format!("unknown bitmap fill type {v}"))),
            };
            Ok(FillStyle::Bitmap {
                kind,
                char_id: r.c.read_i32()?,
                transformation_matrix: r.matrix()?,
            })
        }
        t => Err(Error::Unsupported {
            chunk: "SPRT",
            message: format!(
                "vector fill style type {t}: UndertaleModTool only warns and loses the data \
                 (UndertaleSprite.cs:1567-1572)"
            ),
        }),
    }
}

fn read_swf_sub_shape(r: &mut Rd) -> Result<SwfSubShape> {
    let [fill_style_one, fill_style_two, line_style] = r.i32s::<3>()?;
    let points = r.count(8)?;
    let lines = r.count(8)?;
    let triangles = r
        .count(12)?
        .checked_mul(3)
        .ok_or_else(|| parse_error("SPRT", "triangle count overflows".into()))?;
    let line_points = r.count(8)?;
    let line_triangles = r
        .count(12)?
        .checked_mul(3)
        .ok_or_else(|| parse_error("SPRT", "triangle count overflows".into()))?;
    let aa_lines = r.count(8)?;
    let aa_vectors = r.count(8)?;
    let line_aa_lines = r.count(8)?;
    let line_aa_vectors = r.count(8)?;
    Ok(SwfSubShape {
        fill_style_one,
        fill_style_two,
        line_style,
        points: r.list(points, |r| r.vec2f())?,
        lines: r.list(lines, |r| r.vec2i())?,
        triangles: r.list(triangles, |r| r.c.read_i32())?,
        line_points: r.list(line_points, |r| r.vec2f())?,
        line_triangles: r.list(line_triangles, |r| r.c.read_i32())?,
        aa_lines: r.list(aa_lines, |r| r.vec2i())?,
        aa_vectors: r.list(aa_vectors, |r| r.vec2f())?,
        line_aa_lines: r.list(line_aa_lines, |r| r.vec2i())?,
        line_aa_vectors: r.list(line_aa_vectors, |r| r.vec2f())?,
    })
}

fn read_swf_bitmap(r: &mut Rd) -> Result<SwfBitmap> {
    let bitmap_type = match r.c.read_i32()? {
        0 => SwfBitmapType::JpegNoHeader,
        1 => SwfBitmapType::Jpeg,
        2 => SwfBitmapType::JpegWithAlpha,
        3 => SwfBitmapType::Png,
        4 => SwfBitmapType::Gif,
        5 => SwfBitmapType::Lossless8bit,
        6 => SwfBitmapType::Lossless15bit,
        7 => SwfBitmapType::Lossless24bit,
        8 => SwfBitmapType::Lossless8bitA,
        9 => SwfBitmapType::Lossless32bit,
        v => {
            return Err(parse_error(
                "SPRT",
                format!("unknown YYSWF bitmap type {v}"),
            ))
        }
    };
    let width = r.c.read_i32()?;
    let height = r.c.read_i32()?;
    let storage = if r.v.is_at_least(2022, 1, 0, 0) {
        SwfBitmapStorage::TpeIndex(r.c.read_i32()?)
    } else {
        let image_len = r.c.read_i32()?;
        let alpha_len = r.c.read_i32()?;
        let palette_len = r.c.read_i32()?;
        // Lengths of 0 or less mean absent (:2118-2123); negative lengths do
        // not occur in what UndertaleModTool writes back.
        let part = |r: &mut Rd, len: i32| -> Result<Vec<u8>> {
            if len < 0 {
                return Err(parse_error(
                    "SPRT",
                    "negative YYSWF bitmap data length".into(),
                ));
            }
            r.bytes(len as usize)
        };
        let image = part(r, image_len)?;
        let alpha = part(r, alpha_len)?;
        let color_palette = part(r, palette_len)?;
        r.align4()?;
        SwfBitmapStorage::Inline {
            image,
            alpha,
            color_palette,
        }
    };
    Ok(SwfBitmap {
        bitmap_type,
        width,
        height,
        storage,
    })
}

fn read_yyswf(r: &mut Rd) -> Result<Yyswf> {
    r.align4()?;
    let word = r.c.read_i32()?;
    if word >= 0 {
        return Err(parse_error(
            "SPRT",
            "the YYSWF JPEG table length lacks bit 31, which UndertaleModTool always writes (UndertaleSprite.cs:2291)".into(),
        ));
    }
    let jpeg_len = (word & i32::MAX) as usize;
    let version = r.c.read_i32()?;
    if version != 7 && version != 8 {
        return Err(parse_error(
            "SPRT",
            format!("invalid YYSWF version data, expected 7 or 8, got {version}"),
        ));
    }
    let jpeg_table = r.bytes(jpeg_len)?;
    r.align4()?;
    // UndertaleYYSWFTimeline.Unserialize (:2246-2277).
    let used = r.count(8)?;
    let mut used_items = Vec::with_capacity(used);
    for _ in 0..used {
        let item_type = r.c.read_i32()?;
        let id = r.c.read_i32()?;
        used_items.push(match item_type {
            1 => SwfItem::Shape {
                id,
                shape: read_shape(r, read_swf_sub_shape)?,
            },
            2 => SwfItem::Bitmap {
                id,
                bitmap: read_swf_bitmap(r)?,
            },
            t => {
                return Err(Error::Unsupported {
                    chunk: "SPRT",
                    message: format!(
                        "YYSWF item type {t}: UndertaleModTool only warns and loses the data \
                         (UndertaleSprite.cs:2187-2195)"
                    ),
                })
            }
        });
    }
    let framerate = r.c.read_i32()?;
    let frame_count = r.count(20)?;
    let [min_x, max_x, min_y, max_y] = r.f32s::<4>()?;
    let mask_count = r.count(4)?;
    let mask_width = r.c.read_i32()?;
    let mask_height = r.c.read_i32()?;
    let mut frames = Vec::with_capacity(frame_count);
    for _ in 0..frame_count {
        let objects = r.count(0x58)?;
        let [fmin_x, fmax_x, fmin_y, fmax_y] = r.f32s::<4>()?;
        let objects = r.list(objects, |r| {
            let [char_id, char_index, depth, clipping_depth] = r.i32s::<4>()?;
            let additive = r.i32s::<4>()?;
            let multiply = r.i32s::<4>()?;
            let [min_x, max_x, min_y, max_y] = r.f32s::<4>()?;
            Ok(TimelineObject {
                char_id,
                char_index,
                depth,
                clipping_depth,
                color_matrix: MatrixColor { additive, multiply },
                min_x,
                max_x,
                min_y,
                max_y,
                transformation_matrix: r.matrix()?,
            })
        })?;
        frames.push(TimelineFrame {
            min_x: fmin_x,
            max_x: fmax_x,
            min_y: fmin_y,
            max_y: fmax_y,
            objects,
        });
    }
    let mut collision_masks = Vec::with_capacity(mask_count);
    for _ in 0..mask_count {
        let len = r.c.read_i32()?;
        if len < 0 {
            return Err(Error::Unsupported {
                chunk: "SPRT",
                message: "negative YYSWF collision mask length: UndertaleModTool reads it as an \
                          absent mask and writes nothing back (UndertaleSprite.cs:1332-1339)"
                    .into(),
            });
        }
        collision_masks.push(r.bytes(len as usize)?);
        r.align4()?;
    }
    Ok(Yyswf {
        jpeg_table,
        version,
        timeline: SwfTimeline {
            used_items,
            framerate,
            min_x,
            max_x,
            min_y,
            max_y,
            mask_width,
            mask_height,
            frames,
            collision_masks,
        },
    })
}

fn read_vector_sub_shape(r: &mut Rd) -> Result<VectorSubShape> {
    let [fill_style_one, fill_style_two, line_style] = r.i32s::<3>()?;
    let points = r.count(8)?;
    let point_colors = r.count(4)?;
    // Counts UndertaleModTool reads and drops (UndertaleSprite.cs:1885-1892):
    // it writes zeros (:1841-1847), so anything else cannot be reproduced.
    let dropped_a = r.c.read_i32()?;
    let triangles = r
        .count(12)?
        .checked_mul(3)
        .ok_or_else(|| parse_error("SPRT", "triangle count overflows".into()))?;
    let dropped_b = r.c.read_i32()?;
    let dropped_c = r.c.read_i32()?;
    let aa_lines = r.count(8)?;
    let aa_vectors = r.count(8)?;
    let dropped_d = r.c.read_i32()?;
    let dropped_e = r.c.read_i32()?;
    if [dropped_a, dropped_b, dropped_c, dropped_d, dropped_e] != [0; 5] {
        return Err(Error::Unsupported {
            chunk: "SPRT",
            message: "a vector sub-shape has non-zero counts that UndertaleModTool reads and \
                      drops (UndertaleSprite.cs:1885-1892)"
                .into(),
        });
    }
    Ok(VectorSubShape {
        fill_style_one,
        fill_style_two,
        line_style,
        points: r.list(points, |r| r.vec2f())?,
        point_colors: r.list(point_colors, |r| r.c.read_u32())?,
        triangles: r.list(triangles, |r| r.c.read_i32())?,
        aa_lines: r.list(aa_lines, |r| r.vec2i())?,
        aa_vectors: r.list(aa_vectors, |r| r.vec2f())?,
    })
}

fn read_vector_shape(r: &mut Rd) -> Result<VectorShape> {
    r.align4()?;
    let version = r.c.read_i32()?;
    if version != 3 && version != 4 {
        return Err(parse_error(
            "SPRT",
            format!("invalid shape format version number, expected 3 or 4, got {version}"),
        ));
    }
    Ok(VectorShape {
        version,
        shape: read_shape(r, read_vector_sub_shape)?,
    })
}

fn read_vector(r: &mut Rd) -> Result<VectorSprite> {
    let version = r.c.read_i32()?;
    if version != 3 && version != 4 {
        return Err(parse_error(
            "SPRT",
            format!("invalid vector format version number, expected 3 or 4, got {version}"),
        ));
    }
    let textures = r.texture_list()?;
    let (frame_to_shape_map, shapes) = if version >= 4 {
        let n = r.count(4)?;
        let map = r.list(n, |r| r.c.read_i32())?;
        let n = r.count(16)?;
        let mut shapes = Vec::with_capacity(n);
        for _ in 0..n {
            shapes.push(read_vector_shape(r)?);
        }
        (Some(map), shapes)
    } else {
        (None, vec![read_vector_shape(r)?])
    };
    let mask_count = if version >= 4 {
        r.count(4)?
    } else if read_bool32(&mut r.c, "SPRT")? {
        1
    } else {
        0
    };
    let collision_mask_width = r.c.read_i32()?;
    let collision_mask_height = r.c.read_i32()?;
    let mut collision_mask_rle = Vec::with_capacity(mask_count);
    for _ in 0..mask_count {
        let len = r.count(0)?;
        collision_mask_rle.push(r.bytes(len)?);
        r.align4()?;
    }
    Ok(VectorSprite {
        textures,
        frame_to_shape_map,
        shapes,
        collision_mask_width,
        collision_mask_height,
        collision_mask_rle,
        version,
    })
}

fn read_sprite(cx: &ParseCx, c: Cursor, v: FormatVersion) -> Result<(SpriteEntry, usize)> {
    let mut r = Rd {
        cx,
        c,
        v,
        raised: Raised::default(),
    };
    let name = cx.string(r.c.read_u32()?)?;
    let width = r.c.read_u32()?;
    let height = r.c.read_u32()?;
    let bbox_left = r.c.read_i32()?;
    let bbox_right = r.c.read_i32()?;
    let bbox_bottom = r.c.read_i32()?;
    let bbox_top = r.c.read_i32()?;
    let transparent = read_bool32(&mut r.c, "SPRT")?;
    let smooth = read_bool32(&mut r.c, "SPRT")?;
    let preload = read_bool32(&mut r.c, "SPRT")?;
    let bbox_mode = r.c.read_u32()?;
    let sep_masks = SepMaskType::from_u32(r.c.read_u32()?)?;
    let origin_x = r.c.read_i32()?;
    let origin_y = r.c.read_i32()?;
    let dims = MaskDims {
        width,
        height,
        left: bbox_left,
        right: bbox_right,
        bottom: bbox_bottom,
        top: bbox_top,
    };
    let body = if r.c.read_i32()? == -1 {
        let sprite_version = r.c.read_u32()?;
        let sprite_type = r.c.read_u32()?;
        let mut playback = None;
        let mut sequence_offset = 0;
        let mut nine_slice_offset = 0;
        if v.is_gms2() {
            playback = Some(Playback {
                speed: r.c.read_f32()?,
                speed_type: AnimSpeedType::from_u32(r.c.read_u32()?)?,
            });
            if sprite_version >= 2 {
                sequence_offset = r.c.read_i32()?;
                if sprite_version >= 3 {
                    nine_slice_offset = r.c.read_i32()?;
                }
            }
        }
        let kind = match sprite_type {
            0 => SpriteKind::Normal(read_frames(&mut r, &dims)?),
            1 => {
                let swf_version = r.c.read_i32()?;
                if swf_version != 7 && swf_version != 8 {
                    return Err(parse_error("SPRT", format!("invalid SWF sprite format, expected 7 or 8, got {swf_version}")));
                }
                let textures = if swf_version == 8 { Some(r.texture_list()?) } else { None };
                SpriteKind::Swf(SwfSprite { swf_version, textures, yyswf: read_yyswf(&mut r)? })
            }
            2 => SpriteKind::Spine(read_spine(&mut r)?),
            3 => SpriteKind::Vector(read_vector(&mut r)?),
            t => {
                return Err(Error::Unsupported {
                    chunk: "SPRT",
                    message: format!("unknown sprite type {t}: UndertaleModTool reads no data for it (UndertaleSprite.cs:633-760)"),
                })
            }
        };
        let sequence = if sequence_offset != 0 {
            expect_object_at(&r.c, sequence_offset as u32, "SPRT sequence", 0)?;
            if r.c.read_i32()? != 1 {
                return Err(parse_error(
                    "SPRT",
                    "sequence data unserialization error - expected 1 (UndertaleSprite.cs:764-765)"
                        .into(),
                ));
            }
            Some(sequence::read_sequence(&mut r)?)
        } else {
            None
        };
        let nine_slice = if nine_slice_offset != 0 {
            expect_object_at(&r.c, nine_slice_offset as u32, "SPRT nine-slice", 0)?;
            let [left, top, right, bottom] = r.i32s::<4>()?;
            let enabled = read_bool32(&mut r.c, "SPRT")?;
            let modes = r.i32s::<5>()?;
            let mut tile_modes = [TileMode::Stretch; 5];
            for (m, &raw) in tile_modes.iter_mut().zip(&modes) {
                *m = TileMode::from_i32(raw)?;
            }
            Some(NineSlice {
                left,
                top,
                right,
                bottom,
                enabled,
                tile_modes,
            })
        } else {
            None
        };
        SpriteBody::Special(Box::new(SpecialSprite {
            version: sprite_version,
            playback,
            kind,
            sequence,
            nine_slice,
        }))
    } else {
        // "Reader.Position -= 4": the word was the texture count.
        r.c.seek(r.c.position() - 4);
        SpriteBody::Plain(read_frames(&mut r, &dims)?)
    };
    let end = r.c.position();
    Ok((
        SpriteEntry {
            name,
            width,
            height,
            bbox_left,
            bbox_right,
            bbox_bottom,
            bbox_top,
            transparent,
            smooth,
            preload,
            bbox_mode,
            sep_masks,
            origin_x,
            origin_y,
            body,
        },
        end,
    ))
}

// ---------------------------------------------------------------------------
// Writing
// ---------------------------------------------------------------------------

fn put_len(w: &mut ChunkWriter, n: usize, what: &str) -> Result<()> {
    let n =
        u32::try_from(n).map_err(|_| parse_error("SPRT", format!("{what} does not fit in u32")))?;
    w.write_u32(n);
    Ok(())
}

fn put_texture_list(w: &mut ChunkWriter, list: &[Option<u32>]) -> Result<()> {
    put_len(w, list.len(), "texture count")?;
    for &t in list {
        w.write_opt_object_ref(*b"TPAG", t);
    }
    Ok(())
}

fn write_frames(w: &mut ChunkWriter, f: &SpriteFrames, dims: &MaskDims) -> Result<()> {
    put_texture_list(w, &f.tpag_indices)?;
    put_len(w, f.masks.len(), "mask count")?;
    let len = dims.mask_len(w.version())?;
    for (i, m) in f.masks.iter().enumerate() {
        if m.len() != len {
            return Err(parse_error(
                "SPRT",
                format!("mask {i} has {} bytes but the sprite's mask size is {len} (UndertaleSprite.cs:564-565)", m.len()),
            ));
        }
        w.write_bytes(m);
    }
    for _ in 0..(4 - len * f.masks.len() % 4) % 4 {
        w.write_u8(0);
    }
    Ok(())
}

fn write_spine(w: &mut ChunkWriter, s: &SpineSprite) -> Result<()> {
    let v = w.version();
    w.align(4);
    let in_sprite = v.is_non_lts_at_least(2023, 1, 0, 0);
    if s.textures.is_some() != in_sprite {
        return Err(parse_error("SPRT", "the Spine sprite's texture list must be present exactly from non-LTS 2023.1 (UndertaleSprite.cs:431)".into()));
    }
    if let Some(t) = &s.textures {
        put_texture_list(w, t)?;
    }
    let json = encode_spine_blob(s.json.clone().into_bytes());
    let atlas = encode_spine_blob(s.atlas.clone().into_bytes());
    let i32_len = |n: usize| {
        i32::try_from(n).map_err(|_| parse_error("SPRT", "length does not fit in i32".into()))
    };
    match &s.pages {
        SpinePages::V1 {
            page_width,
            page_height,
            tex_blob,
        } => {
            w.write_i32(1);
            w.write_i32(i32_len(json.len())?);
            w.write_i32(i32_len(atlas.len())?);
            w.write_i32(i32_len(tex_blob.len())?);
            w.write_i32(*page_width);
            w.write_i32(*page_height);
            w.write_bytes(&json);
            w.write_bytes(&atlas);
            w.write_bytes(tex_blob);
        }
        SpinePages::V2(pages) | SpinePages::V3(pages) => {
            let version = if matches!(s.pages, SpinePages::V2(_)) {
                2
            } else {
                3
            };
            w.write_i32(version);
            if version >= 3 {
                w.write_i32(1);
            }
            w.write_i32(i32_len(json.len())?);
            w.write_i32(i32_len(atlas.len())?);
            w.write_i32(i32_len(pages.len())?);
            w.write_bytes(&json);
            w.write_bytes(&atlas);
            for p in pages {
                w.write_i32(p.page_width);
                w.write_i32(p.page_height);
                match (&p.data, in_sprite) {
                    (SpinePageData::EntryLength(l), true) => w.write_i32(*l),
                    (SpinePageData::Blob(b), false) => {
                        w.write_i32(i32_len(b.len())?);
                        w.write_bytes(b);
                    }
                    _ => {
                        return Err(parse_error("SPRT", "a Spine page stores an entry length exactly from non-LTS 2023.1 and a blob before (UndertaleSprite.cs:1114-1122)".into()))
                    }
                }
            }
        }
    }
    Ok(())
}

fn put_matrix(w: &mut ChunkWriter, m: &Matrix33) {
    for &x in &m.0 {
        w.write_f32(x);
    }
}

fn put_rgba(w: &mut ChunkWriter, c: Rgba) {
    w.write_u8(c.red);
    w.write_u8(c.green);
    w.write_u8(c.blue);
    w.write_u8(c.alpha);
}

fn put_vec2f(w: &mut ChunkWriter, p: &Vec2F) {
    w.write_f32(p.x);
    w.write_f32(p.y);
}

fn put_vec2i(w: &mut ChunkWriter, p: &Vec2I) {
    w.write_i32(p.x);
    w.write_i32(p.y);
}

fn put_i32_len(w: &mut ChunkWriter, n: usize) -> Result<()> {
    w.write_i32(
        i32::try_from(n).map_err(|_| parse_error("SPRT", "count does not fit in i32".into()))?,
    );
    Ok(())
}

fn put_tri_count(w: &mut ChunkWriter, indices: &[i32]) -> Result<()> {
    if !indices.len().is_multiple_of(3) {
        return Err(parse_error("SPRT", "a triangle index list must have a multiple of 3 entries (UndertaleSprite.cs:1692, :1842)".into()));
    }
    put_i32_len(w, indices.len() / 3)
}

fn write_fill(w: &mut ChunkWriter, f: &FillStyle) -> Result<()> {
    match f {
        FillStyle::Solid(c) => {
            w.write_i32(1);
            put_rgba(w, *c);
        }
        FillStyle::Gradient {
            kind,
            tpe_index,
            transformation_matrix,
            records,
        } => {
            w.write_i32(2);
            w.write_i32(*kind as i32);
            if tpe_index.is_some() != w.version().is_at_least(2022, 1, 0, 0) {
                return Err(parse_error("SPRT", "a gradient fill's TPEIndex must be present exactly from 2022.1 (UndertaleSprite.cs:1451)".into()));
            }
            if let Some(i) = tpe_index {
                w.write_i32(*i);
            }
            put_matrix(w, transformation_matrix);
            put_i32_len(w, records.len())?;
            for r in records {
                w.write_i32(r.ratio);
                put_rgba(w, r.color);
            }
        }
        FillStyle::Bitmap {
            kind,
            char_id,
            transformation_matrix,
        } => {
            w.write_i32(3);
            w.write_i32(*kind as i32);
            w.write_i32(*char_id);
            put_matrix(w, transformation_matrix);
        }
    }
    Ok(())
}

fn write_shape<T>(
    w: &mut ChunkWriter,
    s: &ShapeData<T>,
    mut sub: impl FnMut(&mut ChunkWriter, &T) -> Result<()>,
) -> Result<()> {
    w.write_f32(s.min_x);
    w.write_f32(s.max_x);
    w.write_f32(s.min_y);
    w.write_f32(s.max_y);
    put_i32_len(w, s.style_groups.len())?;
    for g in &s.style_groups {
        put_i32_len(w, g.fill_styles.len())?;
        put_i32_len(w, g.line_styles.len())?;
        put_i32_len(w, g.subshapes.len())?;
        for f in &g.fill_styles {
            write_fill(w, f)?;
        }
        for l in &g.line_styles {
            put_rgba(w, *l);
        }
        for t in &g.subshapes {
            sub(w, t)?;
        }
    }
    Ok(())
}

fn write_swf_sub_shape(w: &mut ChunkWriter, s: &SwfSubShape) -> Result<()> {
    w.write_i32(s.fill_style_one);
    w.write_i32(s.fill_style_two);
    w.write_i32(s.line_style);
    put_i32_len(w, s.points.len())?;
    put_i32_len(w, s.lines.len())?;
    put_tri_count(w, &s.triangles)?;
    put_i32_len(w, s.line_points.len())?;
    put_tri_count(w, &s.line_triangles)?;
    put_i32_len(w, s.aa_lines.len())?;
    put_i32_len(w, s.aa_vectors.len())?;
    put_i32_len(w, s.line_aa_lines.len())?;
    put_i32_len(w, s.line_aa_vectors.len())?;
    s.points.iter().for_each(|p| put_vec2f(w, p));
    s.lines.iter().for_each(|p| put_vec2i(w, p));
    s.triangles.iter().for_each(|&t| w.write_i32(t));
    s.line_points.iter().for_each(|p| put_vec2f(w, p));
    s.line_triangles.iter().for_each(|&t| w.write_i32(t));
    s.aa_lines.iter().for_each(|p| put_vec2i(w, p));
    s.aa_vectors.iter().for_each(|p| put_vec2f(w, p));
    s.line_aa_lines.iter().for_each(|p| put_vec2i(w, p));
    s.line_aa_vectors.iter().for_each(|p| put_vec2f(w, p));
    Ok(())
}

fn write_vector_sub_shape(w: &mut ChunkWriter, s: &VectorSubShape) -> Result<()> {
    w.write_i32(s.fill_style_one);
    w.write_i32(s.fill_style_two);
    w.write_i32(s.line_style);
    put_i32_len(w, s.points.len())?;
    put_i32_len(w, s.point_colors.len())?;
    w.write_i32(0);
    put_tri_count(w, &s.triangles)?;
    w.write_i32(0);
    w.write_i32(0);
    put_i32_len(w, s.aa_lines.len())?;
    put_i32_len(w, s.aa_vectors.len())?;
    w.write_i32(0);
    w.write_i32(0);
    s.points.iter().for_each(|p| put_vec2f(w, p));
    s.point_colors.iter().for_each(|&c| w.write_u32(c));
    s.triangles.iter().for_each(|&t| w.write_i32(t));
    s.aa_lines.iter().for_each(|p| put_vec2i(w, p));
    s.aa_vectors.iter().for_each(|p| put_vec2f(w, p));
    Ok(())
}

fn write_swf_bitmap(w: &mut ChunkWriter, b: &SwfBitmap) -> Result<()> {
    w.write_i32(b.bitmap_type as i32);
    w.write_i32(b.width);
    w.write_i32(b.height);
    match (&b.storage, w.version().is_at_least(2022, 1, 0, 0)) {
        (SwfBitmapStorage::TpeIndex(i), true) => w.write_i32(*i),
        (SwfBitmapStorage::Inline { image, alpha, color_palette }, false) => {
            put_i32_len(w, image.len())?;
            put_i32_len(w, alpha.len())?;
            put_i32_len(w, color_palette.len())?;
            w.write_bytes(image);
            w.write_bytes(alpha);
            w.write_bytes(color_palette);
            w.align(4);
        }
        _ => {
            return Err(parse_error("SPRT", "a YYSWF bitmap stores a TPE index exactly from 2022.1 and inline data before (UndertaleSprite.cs:2108-2126)".into()))
        }
    }
    Ok(())
}

fn write_yyswf(w: &mut ChunkWriter, s: &Yyswf) -> Result<()> {
    w.align(4);
    let len = i32::try_from(s.jpeg_table.len())
        .map_err(|_| parse_error("SPRT", "JPEG table does not fit in i32".into()))?;
    w.write_i32(len | i32::MIN);
    w.write_i32(s.version);
    w.write_bytes(&s.jpeg_table);
    w.align(4);
    let t = &s.timeline;
    put_i32_len(w, t.used_items.len())?;
    for item in &t.used_items {
        match item {
            SwfItem::Shape { id, shape } => {
                w.write_i32(1);
                w.write_i32(*id);
                write_shape(w, shape, write_swf_sub_shape)?;
            }
            SwfItem::Bitmap { id, bitmap } => {
                w.write_i32(2);
                w.write_i32(*id);
                write_swf_bitmap(w, bitmap)?;
            }
        }
    }
    w.write_i32(t.framerate);
    put_i32_len(w, t.frames.len())?;
    w.write_f32(t.min_x);
    w.write_f32(t.max_x);
    w.write_f32(t.min_y);
    w.write_f32(t.max_y);
    put_i32_len(w, t.collision_masks.len())?;
    w.write_i32(t.mask_width);
    w.write_i32(t.mask_height);
    for f in &t.frames {
        put_i32_len(w, f.objects.len())?;
        w.write_f32(f.min_x);
        w.write_f32(f.max_x);
        w.write_f32(f.min_y);
        w.write_f32(f.max_y);
        for o in &f.objects {
            w.write_i32(o.char_id);
            w.write_i32(o.char_index);
            w.write_i32(o.depth);
            w.write_i32(o.clipping_depth);
            o.color_matrix.additive.iter().for_each(|&x| w.write_i32(x));
            o.color_matrix.multiply.iter().for_each(|&x| w.write_i32(x));
            w.write_f32(o.min_x);
            w.write_f32(o.max_x);
            w.write_f32(o.min_y);
            w.write_f32(o.max_y);
            put_matrix(w, &o.transformation_matrix);
        }
    }
    for m in &t.collision_masks {
        put_i32_len(w, m.len())?;
        w.write_bytes(m);
        w.align(4);
    }
    Ok(())
}

fn write_vector(w: &mut ChunkWriter, s: &VectorSprite) -> Result<()> {
    w.write_i32(s.version);
    put_texture_list(w, &s.textures)?;
    if s.version >= 4 {
        let map = s.frame_to_shape_map.as_ref().ok_or_else(|| {
            parse_error(
                "SPRT",
                "vector version 4 stores a frame-to-shape map (UndertaleSprite.cs:483-490)".into(),
            )
        })?;
        put_i32_len(w, map.len())?;
        map.iter().for_each(|&n| w.write_i32(n));
        put_i32_len(w, s.shapes.len())?;
        for sh in &s.shapes {
            write_vector_shape(w, sh)?;
        }
    } else {
        if s.frame_to_shape_map.is_some() || s.shapes.len() != 1 {
            return Err(parse_error("SPRT", "before vector version 4 there is exactly one shape and no frame-to-shape map (UndertaleSprite.cs:496-499)".into()));
        }
        write_vector_shape(w, &s.shapes[0])?;
        if s.collision_mask_rle.len() > 1 {
            return Err(parse_error("SPRT", "before vector version 4 there is at most one collision mask (UndertaleSprite.cs:507-510)".into()));
        }
    }
    put_i32_len(w, s.collision_mask_rle.len())?;
    w.write_i32(s.collision_mask_width);
    w.write_i32(s.collision_mask_height);
    for m in &s.collision_mask_rle {
        put_i32_len(w, m.len())?;
        w.write_bytes(m);
        w.align(4);
    }
    Ok(())
}

fn write_vector_shape(w: &mut ChunkWriter, s: &VectorShape) -> Result<()> {
    w.align(4);
    w.write_i32(s.version);
    write_shape(w, &s.shape, write_vector_sub_shape)
}

fn write_sprite(w: &mut ChunkWriter, s: &SpriteEntry) -> Result<()> {
    let v = w.version();
    w.write_string(s.name);
    w.write_u32(s.width);
    w.write_u32(s.height);
    w.write_i32(s.bbox_left);
    w.write_i32(s.bbox_right);
    w.write_i32(s.bbox_bottom);
    w.write_i32(s.bbox_top);
    w.write_bool32(s.transparent);
    w.write_bool32(s.smooth);
    w.write_bool32(s.preload);
    w.write_u32(s.bbox_mode);
    w.write_u32(s.sep_masks as u32);
    w.write_i32(s.origin_x);
    w.write_i32(s.origin_y);
    let dims = MaskDims {
        width: s.width,
        height: s.height,
        left: s.bbox_left,
        right: s.bbox_right,
        bottom: s.bbox_bottom,
        top: s.bbox_top,
    };
    match &s.body {
        SpriteBody::Plain(f) => write_frames(w, f, &dims),
        SpriteBody::Special(sp) => {
            w.write_i32(-1);
            w.write_u32(sp.version);
            let type_code = match sp.kind {
                SpriteKind::Normal(_) => 0,
                SpriteKind::Swf(_) => 1,
                SpriteKind::Spine(_) => 2,
                SpriteKind::Vector(_) => 3,
            };
            w.write_u32(type_code);
            if sp.playback.is_some() != v.is_gms2() {
                return Err(parse_error(
                    "SPRT",
                    "the playback speed is stored exactly in GMS2 files (UndertaleSprite.cs:398)"
                        .into(),
                ));
            }
            let mut sequence_slot = None;
            let mut nine_slot = None;
            if let Some(p) = &sp.playback {
                w.write_f32(p.speed);
                w.write_u32(p.speed_type as u32);
                if sp.version >= 2 {
                    sequence_slot = Some(w.reserve_slots(1));
                    if sp.version >= 3 {
                        nine_slot = Some(w.reserve_slots(1));
                    }
                }
            }
            if sp.sequence.is_some() && sequence_slot.is_none() {
                return Err(parse_error(
                    "SPRT",
                    "a sequence needs a GMS2 sprite of SVersion 2+ (UndertaleSprite.cs:402-405)"
                        .into(),
                ));
            }
            if sp.nine_slice.is_some() && nine_slot.is_none() {
                return Err(parse_error(
                    "SPRT",
                    "a nine-slice needs a GMS2 sprite of SVersion 3+ (UndertaleSprite.cs:406-409)"
                        .into(),
                ));
            }
            match &sp.kind {
                SpriteKind::Normal(f) => write_frames(w, f, &dims)?,
                SpriteKind::Swf(swf) => {
                    w.write_i32(swf.swf_version);
                    if swf.textures.is_some() != (swf.swf_version == 8) {
                        return Err(parse_error("SPRT", "a SWF sprite stores its textures exactly for SWF version 8 (UndertaleSprite.cs:422)".into()));
                    }
                    if let Some(t) = &swf.textures {
                        put_texture_list(w, t)?;
                    }
                    write_yyswf(w, &swf.yyswf)?;
                }
                SpriteKind::Spine(s) => write_spine(w, s)?,
                SpriteKind::Vector(vec) => write_vector(w, vec)?,
            }
            if let (Some(seq), Some(slot)) = (&sp.sequence, sequence_slot) {
                // The offset points at the `1` that precedes the sequence
                // (UndertaleSprite.cs:523-531).
                w.patch_slot_here(slot, 0)?;
                w.write_i32(1);
                sequence::write_sequence(w, seq)?;
            }
            if let (Some(n), Some(slot)) = (&sp.nine_slice, nine_slot) {
                w.patch_slot_here(slot, 0)?;
                w.write_i32(n.left);
                w.write_i32(n.top);
                w.write_i32(n.right);
                w.write_i32(n.bottom);
                w.write_bool32(n.enabled);
                for m in n.tile_modes {
                    w.write_i32(m as i32);
                }
            }
            Ok(())
        }
    }
}

// ---------------------------------------------------------------------------
// Chunk
// ---------------------------------------------------------------------------

impl ChunkData for Sprt {
    const MAGIC: [u8; 4] = *b"SPRT";

    fn parse(cx: &ParseCx, chunk: ChunkSlice) -> Result<Self> {
        let v = cx.version();
        let mut c = cx.cursor_at(chunk.start);
        let pointers = read_pointer_list(cx, &mut c)?;
        let mut sprites = Vec::with_capacity(pointers.len());
        for (i, ptr) in pointers.into_iter().enumerate() {
            let Some(ptr) = ptr else {
                sprites.push(None);
                continue;
            };
            // PrePaddedObject.UnserializePrePadding (UndertaleSprite.cs:1027-1031).
            skip_alignment(&mut c, 4, "SPRT")?;
            expect_object_at(&c, ptr, "SPRT", i)?;
            let (sprite, end) = read_sprite(cx, c.clone(), v)?;
            c.seek(end);
            sprites.push(Some(sprite));
        }
        expect_zero_tail(cx, &c, chunk, "SPRT")?;
        Ok(Self { sprites })
    }

    fn serialize(&self, w: &mut ChunkWriter) -> Result<()> {
        put_len(w, self.sprites.len(), "sprite count")?;
        let slots = w.reserve_slots(self.sprites.len());
        for (i, s) in self.sprites.iter().enumerate() {
            let Some(s) = s else { continue };
            // SerializePrePadding (UndertaleSprite.cs:1021-1024).
            w.align(4);
            w.begin_object(slots, i)?;
            write_sprite(w, s)?;
        }
        Ok(())
    }

    /// Version probes of this chunk, in UndertaleModTool's order:
    ///
    /// 1. `CheckForGM2024_6` (UndertaleChunks.cs:600-742), object-counting pass
    ///    (:756); the real pass finds it done (:746-747);
    /// 2. the null-pointer rule of the sprite list (UndertaleLists.cs:600-612);
    /// 3. `SetGMS2Version(2, 3, 2)` for `SVersion >= 3` GMS2 sprites, counting
    ///    pass (`UnserializeChildObjectCount`, UndertaleSprite.cs:815-816);
    /// 4. `SetGMS2Version(2024, 14)` for vector sprites of vector version 4 or
    ///    newer, **real pass only** (`Unserialize`, UndertaleSprite.cs:720-721).
    fn detect_version(cx: &ParseCx, chunk: ChunkSlice) -> Result<()> {
        check_for_2024_6(cx, chunk)?;
        let mut c = cx.cursor_at(chunk.start);
        let pointers = read_pointer_list(cx, &mut c)?;
        note_null_pointers(cx, &pointers)?;
        let mut vector_4 = false;
        let mut sequences = Vec::new();
        for ptr in pointers.into_iter().flatten() {
            // Sprite header: name, width, height, 4 margins, 3 booleans, bbox
            // mode, separation mask, origin x/y (14 words), then the marker.
            let mut c = cx.cursor_at(ptr as usize + 56);
            if c.read_i32()? != -1 {
                continue;
            }
            let sprite_version = c.read_u32()?;
            let sprite_type = c.read_u32()?;
            if cx.version().is_gms2() {
                c.skip(8)?; // playback speed values
                if sprite_version >= 2 {
                    let sequence_offset = c.read_i32()?;
                    if sequence_offset != 0 {
                        sequences.push(usize::try_from(sequence_offset).map_err(|_| {
                            parse_error(
                                "SPRT",
                                format!("negative sequence offset {sequence_offset}"),
                            )
                        })?);
                    }
                    if sprite_version >= 3 {
                        if !cx.version().is_at_least(2, 3, 2, 0) {
                            set_gms2_version(cx, (2, 3, 2, 0), None)?;
                        }
                        c.skip(4)?; // nine-slice offset
                    }
                }
            }
            if sprite_type == 3 && c.read_i32()? >= 4 {
                vector_4 = true;
            }
        }
        // Embedded sequences are walked by the counting pass, which raises the
        // version to 2.3.1 when it meets animation curves with Bezier handles
        // (UndertaleSprite.cs:893-898); a text track raises it to 2022.2 in the
        // real pass (UndertaleSequence.cs:667-668).
        let mut text_track = false;
        for offset in sequences {
            let mut r = Rd {
                cx,
                c: cx.cursor_at(offset),
                v: cx.version(),
                raised: Raised::default(),
            };
            if r.c.read_i32()? != 1 {
                return Err(parse_error(
                    "SPRT",
                    "sequence data count unserialization error - expected 1 (UndertaleSprite.cs:895-896)"
                        .into(),
                ));
            }
            sequence::read_sequence(&mut r)?;
            if r.raised.v2_3_1 && !cx.version().is_at_least(2, 3, 1, 0) {
                set_gms2_version(cx, (2, 3, 1, 0), None)?;
            }
            text_track |= r.raised.v2022_2;
        }
        if text_track && !cx.version().is_at_least(2022, 2, 0, 0) {
            set_gms2_version(cx, (2022, 2, 0, 0), None)?;
        }
        if vector_4 && !cx.version().is_at_least(2024, 14, 0, 0) {
            set_gms2_version(cx, (2024, 14, 0, 0), None)?;
        }
        Ok(())
    }
}

/// `UndertaleChunkSPRT.CheckForGM2024_6` (UndertaleChunks.cs:600-742).
fn check_for_2024_6(cx: &ParseCx, chunk: ChunkSlice) -> Result<()> {
    let v = cx.version();
    if !v.is_non_lts_at_least(2023, 2, 0, 0) || v.is_at_least(2024, 6, 0, 0) {
        return Ok(());
    }
    let chunk_start_pos = chunk.start as u64;
    let sprite_count = cx.cursor_at(chunk.start).read_u32()?;
    for i in 0..sprite_count {
        // Go to the sprite's start position.
        let mut c = cx.cursor_at(chunk.start + 4 + 4 * i as usize);
        let sprite_ptr = c.read_u32()?;
        if sprite_ptr == 0 {
            continue;
        }
        let mut next_sprite_ptr = 0u32;
        let mut j = i;
        while next_sprite_ptr == 0 {
            j += 1;
            if j >= sprite_count {
                break;
            }
            next_sprite_ptr = c.read_u32()?;
        }
        // Skip past "Name".
        let mut c = cx.cursor_at(sprite_ptr as usize + 4);

        // Check whether the bbox size differs from the width/height.
        let width = c.read_u32()?;
        let height = c.read_u32()?;
        let margin_left = c.read_i32()?;
        let margin_right = c.read_i32()?;
        let margin_bottom = c.read_i32()?;
        let margin_top = c.read_i32()?;
        let bbox_width = margin_right.wrapping_sub(margin_left).wrapping_add(1);
        let bbox_height = margin_bottom.wrapping_sub(margin_top).wrapping_add(1);
        let (normal_width, normal_height) = (width as i32, height as i32);
        if bbox_width == normal_width && bbox_height == normal_height {
            // We can't determine anything from this sprite.
            continue;
        }

        c.skip(28)?;
        if c.read_i32()? != -1 {
            return Err(parse_error(
                "SPRT",
                "expected special sprite type (UndertaleChunks.cs:645)".into(),
            ));
        }
        let s_version = c.read_u32()?;
        let s_sprite_type = c.read_u32()?;
        if s_sprite_type != 0 {
            // We can't determine anything from this sprite.
            continue;
        }
        c.skip(8)?; // playback speed values
        if s_version != 3 {
            return Err(parse_error(
                "SPRT",
                "expected sprite version 3 (UndertaleChunks.cs:661)".into(),
            ));
        }
        let sequence_offset = c.read_u32()?;
        let nine_slice_offset = c.read_u32()?;

        // Skip past the texture pointers.
        let texture_count = c.read_u32()?;
        c.skip(texture_count as usize * 4)?;

        // Calculate how much space the "full" and "bbox" mask data take up.
        let mask_count = c.read_u32()?;
        if mask_count == 0 {
            // We can't determine anything from this sprite.
            continue;
        }
        let round4 = |n: u32| {
            if !n.is_multiple_of(4) {
                n.wrapping_add(4 - n % 4)
            } else {
                n
            }
        };
        let mask_bytes =
            |w: i32, h: i32| -> u32 { (((w.wrapping_add(7)) / 8).wrapping_mul(h)) as u32 };
        let full_length = round4(mask_bytes(normal_width, normal_height).wrapping_mul(mask_count));
        let bbox_length = round4(mask_bytes(bbox_width, bbox_height).wrapping_mul(mask_count));

        // Calculate the expected end offset.
        let mut end_offset_lenient = false;
        let expected_end_offset: i64 = if sequence_offset != 0 {
            i64::from(sequence_offset)
        } else if nine_slice_offset != 0 {
            i64::from(nine_slice_offset)
        } else if next_sprite_ptr != 0 {
            i64::from(next_sprite_ptr)
        } else {
            // Use the chunk length, and be lenient with it (chunk padding).
            end_offset_lenient = true;
            chunk_start_pos as i64 + chunk.len() as i64
        };

        // If the "full" mask data runs past the expected end offset, and the
        // "bbox" mask data does not, then this is 2024.6. Otherwise, stop
        // processing and assume this is not 2024.6.
        let full_end_pos = c.position() as i64 + i64::from(full_length);
        if full_end_pos == expected_end_offset {
            // "Full" mask data is valid.
            break;
        }
        if end_offset_lenient
            && full_end_pos % 16 != 0
            && full_end_pos + (16 - full_end_pos % 16) == expected_end_offset
        {
            // "Full" mask data doesn't exactly line up, but works if rounded up
            // to the next chunk padding.
            break;
        }
        let bbox_end_pos = c.position() as i64 + i64::from(bbox_length);
        if bbox_end_pos == expected_end_offset {
            // "Bbox" mask data is valid.
            set_gms2_version(cx, (2024, 6, 0, 0), None)?;
            break;
        }
        if end_offset_lenient
            && bbox_end_pos % 16 != 0
            && bbox_end_pos + (16 - bbox_end_pos % 16) == expected_end_offset
        {
            set_gms2_version(cx, (2024, 6, 0, 0), None)?;
            break;
        }
        // Neither option seems to have worked...
        return Err(parse_error(
            "SPRT",
            "failed to detect mask type in 2024.6 detection (UndertaleChunks.cs:737)".into(),
        ));
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// Embedded sequences
// ---------------------------------------------------------------------------

/// The sequence a GMS2 sprite of `SVersion` 2+ can embed (`V2Sequence`),
/// `UndertaleSequence` and what it contains (Models/UndertaleSequence.cs).
///
/// The same object is what the SEQN chunk lists; this module is what SPRT needs
/// of it. Strings are references into STRG, resource ids are plain `i32`s into
/// the chunk of the resource's kind, as the format stores them.
pub mod sequence {
    use super::*;

    /// Playback mode (`UndertaleSequence.PlaybackType`, UndertaleSequence.cs:16-32).
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum PlaybackType {
        /// Plays one time and stops.
        Oneshot = 0,
        /// Loops to the beginning.
        Loop = 1,
        /// Reverses direction at either end.
        Pingpong = 2,
    }

    impl PlaybackType {
        fn from_u32(v: u32) -> Result<Self> {
            match v {
                0 => Ok(Self::Oneshot),
                1 => Ok(Self::Loop),
                2 => Ok(Self::Pingpong),
                v => Err(parse_error(
                    "SPRT",
                    format!("unknown sequence playback type {v} (UndertaleSequence.cs:16-32)"),
                )),
            }
        }
    }

    /// A sequence (`UndertaleSequence`, UndertaleSequence.cs:108-168).
    #[derive(Debug, Clone, PartialEq)]
    pub struct Sequence {
        /// `Name`.
        pub name: StringRef,
        /// `Playback`.
        pub playback: PlaybackType,
        /// `PlaybackSpeed`.
        pub playback_speed: f32,
        /// `PlaybackSpeedType`.
        pub playback_speed_type: AnimSpeedType,
        /// `Length`.
        pub length: f32,
        /// `OriginX`.
        pub origin_x: i32,
        /// `OriginY`.
        pub origin_y: i32,
        /// `Volume`.
        pub volume: f32,
        /// `Width` and `Height`; stored from 2024.13 (:118-122).
        pub size: Option<(f32, f32)>,
        /// `BroadcastMessages`.
        pub broadcast_messages: Vec<Keyframe<BroadcastMessage>>,
        /// `Tracks`.
        pub tracks: Vec<Track>,
        /// `FunctionIDs`.
        pub function_ids: Vec<FunctionId>,
        /// `Moments`.
        pub moments: Vec<Keyframe<Moment>>,
    }

    /// A function id entry (`FunctionIDEntry`, :1369-1394).
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct FunctionId {
        /// `ID`.
        pub id: i32,
        /// `FunctionName`.
        pub name: StringRef,
    }

    /// A keyframe: a time, a duration and values per channel
    /// (`Keyframe<T>`, :236-357).
    #[derive(Debug, Clone, PartialEq)]
    pub struct Keyframe<T> {
        /// `Key`: start time.
        pub key: f32,
        /// `Length`: duration.
        pub length: f32,
        /// `Stretch`.
        pub stretch: bool,
        /// `Disabled`.
        pub disabled: bool,
        /// `Channels`.
        pub channels: Vec<KeyframeChannel<T>>,
    }

    /// A channel of a keyframe (`KeyframeChannel`, :269-299).
    #[derive(Debug, Clone, PartialEq)]
    pub struct KeyframeChannel<T> {
        /// `Channel`: the channel id.
        pub channel: i32,
        /// `Value`.
        pub value: T,
    }

    /// Broadcast message keyframe data (`BroadcastMessage`, :362-387).
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct BroadcastMessage {
        /// `Messages`.
        pub messages: Vec<StringRef>,
    }

    /// Moment keyframe data (`Moment`, :392-417).
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct Moment {
        /// `Events`.
        pub events: Vec<StringRef>,
    }

    /// Audio keyframe data (`AudioKeyframes.Data`, :889-925).
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct AudioData {
        /// The SOND resource id.
        pub sound: i32,
        /// `Mode` (0 play once, 1 looping).
        pub mode: i32,
    }

    /// A resource id keyframe value (instance, graphic, sequence and particle
    /// tracks, `ResourceData<T, ChunkT>`, :827-853).
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct ResourceId(pub i32);

    /// A plain integer keyframe value (sprite frame and bool tracks,
    /// `SimpleIntData`, :858-879).
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct IntValue(pub i32);

    /// A string keyframe value (`StringKeyframes.Data`, :991-1012).
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct StringValue(pub StringRef);

    /// An animation curve a keyframe value can use (`CurveData`, :1018-1088).
    #[derive(Debug, Clone, PartialEq)]
    pub enum CurveRef {
        /// `IsCurveEmbedded`: the curve is stored in the keyframe.
        Embedded(AnimationCurve),
        /// An ACRV resource id (`AssetAnimCurve`).
        Asset(i32),
    }

    /// An integer keyframe value with a curve (`IntData`, :1093-1121).
    #[derive(Debug, Clone, PartialEq)]
    pub struct CurveInt {
        /// `Value`.
        pub value: i32,
        /// The curve.
        pub curve: CurveRef,
    }

    /// A float keyframe value with a curve (`RealData`, :1169-1197).
    #[derive(Debug, Clone, PartialEq)]
    pub struct CurveReal {
        /// `Value`.
        pub value: f32,
        /// The curve.
        pub curve: CurveRef,
    }

    /// Text keyframe data (`TextKeyframes.Data`, :1270-1352).
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct TextData {
        /// `Text`.
        pub text: StringRef,
        /// `Wrap`.
        pub wrap: bool,
        /// The packed alignment word (vertical in bits 8-15, horizontal in
        /// bits 0-7; `_alignment`, :1273).
        pub alignment: i32,
        /// `FontIndex`.
        pub font_index: i32,
        /// `WrapMode` and `Origin`; stored from 2024.14 (:1319-1323).
        pub wrap_mode_and_origin: Option<(i32, i32)>,
    }

    /// The keyframe store of a track, by the track's model
    /// (UndertaleSequence.cs:543-581, :634-676).
    #[derive(Debug, Clone, PartialEq)]
    pub enum TrackKeyframes {
        /// `GMAudioTrack`.
        Audio(Vec<Keyframe<AudioData>>),
        /// `GMInstanceTrack`.
        Instance(Vec<Keyframe<ResourceId>>),
        /// `GMGraphicTrack`.
        Graphic(Vec<Keyframe<ResourceId>>),
        /// `GMSequenceTrack`.
        Sequence(Vec<Keyframe<ResourceId>>),
        /// `GMSpriteFramesTrack`.
        SpriteFrames(Vec<Keyframe<IntValue>>),
        /// `GMBoolTrack`.
        Bool(Vec<Keyframe<IntValue>>),
        /// `GMStringTrack`.
        String(Vec<Keyframe<StringValue>>),
        /// `GMColourTrack` (`IntKeyframes`, :1126-1164).
        Colour {
            /// `Interpolation`: 0 none, 1 linear.
            interpolation: i32,
            /// The keyframes.
            keyframes: Vec<Keyframe<CurveInt>>,
        },
        /// `GMRealTrack` and `GMAudioEffectTrack` (`RealKeyframes`, :1202-1240).
        Real {
            /// `Interpolation`: 0 none, 1 linear.
            interpolation: i32,
            /// The keyframes.
            keyframes: Vec<Keyframe<CurveReal>>,
        },
        /// `GMTextTrack` (2022.2+).
        Text(Vec<Keyframe<TextData>>),
        /// `GMParticleTrack` (2023.2+).
        Particle(Vec<Keyframe<ResourceId>>),
    }

    /// A track (`UndertaleSequence.Track`, :422-775).
    #[derive(Debug, Clone, PartialEq)]
    pub struct Track {
        /// `ModelName`: the type of track, e.g. "GMGroupTrack", "GMRealTrack".
        /// Decides which [`TrackKeyframes`] the track has; no keyframes for
        /// models UndertaleModTool does not list ("GMGroupTrack",
        /// "GMClipMaskTrack", :675). The text of the string is not available to
        /// the serializer: `keyframes` is authoritative there.
        pub model_name: StringRef,
        /// `Name`.
        pub name: StringRef,
        /// `BuiltinName`.
        pub builtin_name: i32,
        /// `Traits`.
        pub traits: i32,
        /// `IsCreationTrack`.
        pub is_creation_track: bool,
        /// `Tags`.
        pub tags: Vec<i32>,
        /// `OwnedResources`: animation curves.
        pub owned_resources: Vec<OwnedCurve>,
        /// Sub-tracks (`Tracks`).
        pub tracks: Vec<Track>,
        /// `Keyframes`.
        pub keyframes: Option<TrackKeyframes>,
    }

    /// An animation curve owned by a track: the string "GMAnimCurve" and the
    /// curve with its name (:528-537, :618-627).
    #[derive(Debug, Clone, PartialEq)]
    pub struct OwnedCurve {
        /// The "GMAnimCurve" string.
        pub type_name: StringRef,
        /// `Name`.
        pub name: StringRef,
        /// The curve.
        pub curve: AnimationCurve,
    }

    /// An animation curve without a name (`UndertaleAnimationCurve`,
    /// UndertaleAnimationCurve.cs:11-97).
    #[derive(Debug, Clone, PartialEq)]
    pub struct AnimationCurve {
        /// `GraphType` (0 bezier, 1 graph).
        pub graph_type: u32,
        /// `Channels`.
        pub channels: Vec<CurveChannel>,
    }

    /// A curve channel (`Channel`, UndertaleAnimationCurve.cs:124-299).
    #[derive(Debug, Clone, PartialEq)]
    pub struct CurveChannel {
        /// `Name`.
        pub name: StringRef,
        /// `Curve` type (0 linear, 1 smooth, 2 bezier).
        pub curve: u32,
        /// `Iterations`.
        pub iterations: u32,
        /// `Points`.
        pub points: Vec<CurvePoint>,
    }

    /// A curve point (`Point`, UndertaleAnimationCurve.cs:233-297).
    #[derive(Debug, Clone, Copy, PartialEq)]
    pub struct CurvePoint {
        /// `X`.
        pub x: f32,
        /// `Value`.
        pub value: f32,
        /// `BezierX0`, `BezierY0`, `BezierX1`, `BezierY1`; stored from 2.3.1
        /// (before it, a zero word takes their place).
        pub bezier: Option<[f32; 4]>,
    }

    // ----- reading -----------------------------------------------------------

    /// The text of the STRG entry whose characters `ptr` points at
    /// (`ForceReadString`, UndertaleSequence.cs:588-602).
    fn string_text<'a>(r: &Rd<'_, 'a>, ptr: u32) -> Result<&'a str> {
        let file = r.cx.file();
        let at = ptr as usize;
        let len = at
            .checked_sub(4)
            .and_then(|p| file.get(p..at))
            .map(|b| u32::from_le_bytes(b.try_into().expect("4 bytes")) as usize)
            .ok_or_else(|| parse_error("SPRT", "string pointer outside the file".into()))?;
        let bytes = file
            .get(at..at + len)
            .ok_or_else(|| parse_error("SPRT", "string runs past the file".into()))?;
        std::str::from_utf8(bytes)
            .map_err(|_| parse_error("SPRT", "track model name is not UTF-8".into()))
    }

    trait KeyframeValue: Sized {
        fn read(r: &mut Rd) -> Result<Self>;
        fn write(&self, w: &mut ChunkWriter) -> Result<()>;
    }

    fn read_string_list(r: &mut Rd) -> Result<Vec<StringRef>> {
        let n = checked_count(r.cx, r.c.read_u32()?, 4, "SPRT")?;
        r.list(n, |r| r.cx.string(r.c.read_u32()?))
    }

    fn write_string_list(w: &mut ChunkWriter, list: &[StringRef]) -> Result<()> {
        put_len(w, list.len(), "string list length")?;
        list.iter().for_each(|&s| w.write_string(s));
        Ok(())
    }

    impl KeyframeValue for BroadcastMessage {
        fn read(r: &mut Rd) -> Result<Self> {
            Ok(Self {
                messages: read_string_list(r)?,
            })
        }
        fn write(&self, w: &mut ChunkWriter) -> Result<()> {
            write_string_list(w, &self.messages)
        }
    }

    impl KeyframeValue for Moment {
        fn read(r: &mut Rd) -> Result<Self> {
            Ok(Self {
                events: read_string_list(r)?,
            })
        }
        fn write(&self, w: &mut ChunkWriter) -> Result<()> {
            write_string_list(w, &self.events)
        }
    }

    /// A resource id as `UndertaleResourceById.UnserializeById` accepts it
    /// (UndertaleIO.cs:103-109).
    fn read_resource_id(r: &mut Rd) -> Result<i32> {
        let id = r.c.read_i32()?;
        if id < -1 {
            return Err(parse_error("SPRT", format!("invalid resource id {id}")));
        }
        Ok(id)
    }

    fn write_resource_id(w: &mut ChunkWriter, id: i32) -> Result<()> {
        if id < -1 {
            return Err(parse_error("SPRT", format!("invalid resource id {id}")));
        }
        w.write_i32(id);
        Ok(())
    }

    impl KeyframeValue for AudioData {
        fn read(r: &mut Rd) -> Result<Self> {
            let sound = read_resource_id(r)?;
            if r.c.read_u32()? != 0 {
                return Err(parse_error(
                    "SPRT",
                    "expected 0 in Audio keyframe (UndertaleSequence.cs:914-915)".into(),
                ));
            }
            Ok(Self {
                sound,
                mode: r.c.read_i32()?,
            })
        }
        fn write(&self, w: &mut ChunkWriter) -> Result<()> {
            write_resource_id(w, self.sound)?;
            w.write_i32(0);
            w.write_i32(self.mode);
            Ok(())
        }
    }

    impl KeyframeValue for ResourceId {
        fn read(r: &mut Rd) -> Result<Self> {
            Ok(Self(read_resource_id(r)?))
        }
        fn write(&self, w: &mut ChunkWriter) -> Result<()> {
            write_resource_id(w, self.0)
        }
    }

    impl KeyframeValue for IntValue {
        fn read(r: &mut Rd) -> Result<Self> {
            Ok(Self(r.c.read_i32()?))
        }
        fn write(&self, w: &mut ChunkWriter) -> Result<()> {
            w.write_i32(self.0);
            Ok(())
        }
    }

    impl KeyframeValue for StringValue {
        fn read(r: &mut Rd) -> Result<Self> {
            Ok(Self(r.cx.string(r.c.read_u32()?)?))
        }
        fn write(&self, w: &mut ChunkWriter) -> Result<()> {
            w.write_string(self.0);
            Ok(())
        }
    }

    impl KeyframeValue for CurveInt {
        fn read(r: &mut Rd) -> Result<Self> {
            Ok(Self {
                value: r.c.read_i32()?,
                curve: read_curve_ref(r)?,
            })
        }
        fn write(&self, w: &mut ChunkWriter) -> Result<()> {
            w.write_i32(self.value);
            write_curve_ref(w, &self.curve)
        }
    }

    impl KeyframeValue for CurveReal {
        fn read(r: &mut Rd) -> Result<Self> {
            Ok(Self {
                value: r.c.read_f32()?,
                curve: read_curve_ref(r)?,
            })
        }
        fn write(&self, w: &mut ChunkWriter) -> Result<()> {
            w.write_f32(self.value);
            write_curve_ref(w, &self.curve)
        }
    }

    impl KeyframeValue for TextData {
        fn read(r: &mut Rd) -> Result<Self> {
            let text = r.cx.string(r.c.read_u32()?)?;
            let wrap = read_bool32(&mut r.c, "SPRT")?;
            let alignment = r.c.read_i32()?;
            let font_index = r.c.read_i32()?;
            let wrap_mode_and_origin = if r.v.is_at_least(2024, 14, 0, 0) {
                Some((r.c.read_i32()?, r.c.read_i32()?))
            } else {
                None
            };
            Ok(Self {
                text,
                wrap,
                alignment,
                font_index,
                wrap_mode_and_origin,
            })
        }
        fn write(&self, w: &mut ChunkWriter) -> Result<()> {
            w.write_string(self.text);
            w.write_bool32(self.wrap);
            w.write_i32(self.alignment);
            w.write_i32(self.font_index);
            if self.wrap_mode_and_origin.is_some() != w.version().is_at_least(2024, 14, 0, 0) {
                return Err(parse_error("SPRT", "text keyframe wrap mode and origin are stored exactly from 2024.14 (UndertaleSequence.cs:1319)".into()));
            }
            if let Some((mode, origin)) = self.wrap_mode_and_origin {
                w.write_i32(mode);
                w.write_i32(origin);
            }
            Ok(())
        }
    }

    fn read_curve_ref(r: &mut Rd) -> Result<CurveRef> {
        if read_bool32(&mut r.c, "SPRT")? {
            // The curve data is embedded here.
            if r.c.read_i32()? != -1 {
                return Err(parse_error("SPRT", "expected -1 before an embedded animation curve (UndertaleSequence.cs:1057-1058)".into()));
            }
            Ok(CurveRef::Embedded(read_curve(r)?))
        } else {
            Ok(CurveRef::Asset(read_resource_id(r)?))
        }
    }

    fn write_curve_ref(w: &mut ChunkWriter, c: &CurveRef) -> Result<()> {
        match c {
            CurveRef::Embedded(curve) => {
                w.write_bool32(true);
                w.write_i32(-1);
                write_curve(w, curve)
            }
            CurveRef::Asset(id) => {
                w.write_bool32(false);
                write_resource_id(w, *id)
            }
        }
    }

    /// `UndertaleAnimationCurve.Unserialize(reader, includeName = false)`
    /// (UndertaleAnimationCurve.cs:73-79) and its channels.
    fn read_curve(r: &mut Rd) -> Result<AnimationCurve> {
        let graph_type = r.c.read_u32()?;
        let n = checked_count(r.cx, r.c.read_u32()?, 16, "SPRT")?;
        let channels = r.list(n, read_channel)?;
        Ok(AnimationCurve {
            graph_type,
            channels,
        })
    }

    fn write_curve(w: &mut ChunkWriter, c: &AnimationCurve) -> Result<()> {
        w.write_u32(c.graph_type);
        put_len(w, c.channels.len(), "channel count")?;
        for ch in &c.channels {
            w.write_string(ch.name);
            w.write_u32(ch.curve);
            w.write_u32(ch.iterations);
            put_len(w, ch.points.len(), "point count")?;
            for p in &ch.points {
                w.write_f32(p.x);
                w.write_f32(p.value);
                // From 2.3.1 four Bezier floats, before it a zero word
                // (UndertaleAnimationCurve.cs:266-280).
                if p.bezier.is_some() != w.version().is_at_least(2, 3, 1, 0) {
                    return Err(parse_error("SPRT", "curve point Bezier handles are stored exactly from 2.3.1 (UndertaleAnimationCurve.cs:271)".into()));
                }
                match p.bezier {
                    Some(b) => b.iter().for_each(|&x| w.write_f32(x)),
                    None => w.write_i32(0),
                }
            }
        }
        Ok(())
    }

    fn read_channel(r: &mut Rd) -> Result<CurveChannel> {
        let name = r.cx.string(r.c.read_u32()?)?;
        let curve = r.c.read_u32()?;
        let iterations = r.c.read_u32()?;
        let n = r.c.read_u32()?;
        // The counting pass raises the version to 2.3.1 from the points' data
        // (UndertaleAnimationCurve.cs:192-211); the probe performs it as it reads.
        if !r.v.is_at_least(2, 3, 1, 0) && n > 0 {
            let mut peek = r.c.clone();
            peek.skip(8)?;
            let third = peek.read_u32()?;
            if third != 0 || peek.read_u32()? == 0 {
                r.v.runtime = RuntimeVersion::new(2, 3, 1, 0);
                r.raised.v2_3_1 = true;
            }
        }
        let n = checked_count(r.cx, n, 12, "SPRT")?;
        let has_bezier = r.v.is_at_least(2, 3, 1, 0);
        let points = r.list(n, |r| {
            let x = r.c.read_f32()?;
            let value = r.c.read_f32()?;
            let bezier = if has_bezier {
                Some(r.f32s::<4>()?)
            } else {
                if r.c.read_i32()? != 0 {
                    return Err(Error::Unsupported {
                        chunk: "SPRT",
                        message: "a curve point has a non-zero word where UndertaleModTool skips four bytes before 2.3.1 (UndertaleAnimationCurve.cs:283-297)".into(),
                    });
                }
                None
            };
            Ok(CurvePoint { x, value, bezier })
        })?;
        Ok(CurveChannel {
            name,
            curve,
            iterations,
            points,
        })
    }

    fn read_keyframes<T: KeyframeValue>(r: &mut Rd) -> Result<Vec<Keyframe<T>>> {
        let n = checked_count(r.cx, r.c.read_u32()?, 20, "SPRT")?;
        r.list(n, |r| {
            let key = r.c.read_f32()?;
            let length = r.c.read_f32()?;
            let stretch = read_bool32(&mut r.c, "SPRT")?;
            let disabled = read_bool32(&mut r.c, "SPRT")?;
            let m = checked_count(r.cx, r.c.read_u32()?, 4, "SPRT")?;
            let channels = r.list(m, |r| {
                Ok(KeyframeChannel {
                    channel: r.c.read_i32()?,
                    value: T::read(r)?,
                })
            })?;
            Ok(Keyframe {
                key,
                length,
                stretch,
                disabled,
                channels,
            })
        })
    }

    fn write_keyframes<T: KeyframeValue>(w: &mut ChunkWriter, list: &[Keyframe<T>]) -> Result<()> {
        put_len(w, list.len(), "keyframe count")?;
        for k in list {
            w.write_f32(k.key);
            w.write_f32(k.length);
            w.write_bool32(k.stretch);
            w.write_bool32(k.disabled);
            put_len(w, k.channels.len(), "channel count")?;
            for ch in &k.channels {
                w.write_i32(ch.channel);
                ch.value.write(w)?;
            }
        }
        Ok(())
    }

    /// `TrackKeyframes<T>`: alignment to 4, then the list.
    fn read_store<T: KeyframeValue>(r: &mut Rd) -> Result<Vec<Keyframe<T>>> {
        r.align4()?;
        read_keyframes(r)
    }

    fn read_track(r: &mut Rd) -> Result<Track> {
        let model_ptr = r.c.read_u32()?;
        let model_name = r.cx.string(model_ptr)?;
        let model = string_text(r, model_ptr)?;
        let name = r.cx.string(r.c.read_u32()?)?;
        let builtin_name = r.c.read_i32()?;
        let traits = r.c.read_i32()?;
        let is_creation_track = read_bool32(&mut r.c, "SPRT")?;
        let tag_count = r.count(4)?;
        let owned_count = r.count(4)?;
        let track_count = r.count(4)?;
        let tags = r.list(tag_count, |r| r.c.read_i32())?;
        let owned_resources = r.list(owned_count, |r| {
            let ptr = r.c.read_u32()?;
            let type_name = r.cx.string(ptr)?;
            if string_text(r, ptr)? != "GMAnimCurve" {
                return Err(parse_error(
                    "SPRT",
                    "expected GMAnimCurve (UndertaleSequence.cs:622-623)".into(),
                ));
            }
            let name = r.cx.string(r.c.read_u32()?)?;
            Ok(OwnedCurve {
                type_name,
                name,
                curve: read_curve(r)?,
            })
        })?;
        let tracks = r.list(track_count, read_track)?;
        let keyframes = match model {
            "GMAudioTrack" => Some(TrackKeyframes::Audio(read_store(r)?)),
            "GMInstanceTrack" => Some(TrackKeyframes::Instance(read_store(r)?)),
            "GMGraphicTrack" => Some(TrackKeyframes::Graphic(read_store(r)?)),
            "GMSequenceTrack" => Some(TrackKeyframes::Sequence(read_store(r)?)),
            "GMSpriteFramesTrack" => Some(TrackKeyframes::SpriteFrames(read_store(r)?)),
            "GMAssetTrack" => {
                return Err(Error::Unsupported {
                    chunk: "SPRT",
                    message: "GMAssetTrack: UndertaleModTool does not implement it (UndertaleSequence.cs:651-652)".into(),
                })
            }
            "GMBoolTrack" => Some(TrackKeyframes::Bool(read_store(r)?)),
            "GMStringTrack" => Some(TrackKeyframes::String(read_store(r)?)),
            "GMColourTrack" => {
                r.align4()?;
                let interpolation = r.c.read_i32()?;
                Some(TrackKeyframes::Colour { interpolation, keyframes: read_keyframes(r)? })
            }
            "GMRealTrack" | "GMAudioEffectTrack" => {
                r.align4()?;
                let interpolation = r.c.read_i32()?;
                Some(TrackKeyframes::Real { interpolation, keyframes: read_keyframes(r)? })
            }
            "GMTextTrack" => {
                // Introduced in 2022.2 (UndertaleSequence.cs:667-668).
                if !r.v.is_at_least(2022, 2, 0, 0) {
                    r.v.runtime = RuntimeVersion::new(2022, 2, 0, 0);
                    r.raised.v2022_2 = true;
                }
                Some(TrackKeyframes::Text(read_store(r)?))
            }
            "GMParticleTrack" => Some(TrackKeyframes::Particle(read_store(r)?)),
            // "GMGroupTrack" and "GMClipMaskTrack" have null keyframes.
            _ => None,
        };
        Ok(Track {
            model_name,
            name,
            builtin_name,
            traits,
            is_creation_track,
            tags,
            owned_resources,
            tracks,
            keyframes,
        })
    }

    fn write_track(w: &mut ChunkWriter, t: &Track) -> Result<()> {
        w.write_string(t.model_name);
        w.write_string(t.name);
        w.write_i32(t.builtin_name);
        w.write_i32(t.traits);
        w.write_bool32(t.is_creation_track);
        put_i32_len(w, t.tags.len())?;
        put_i32_len(w, t.owned_resources.len())?;
        put_i32_len(w, t.tracks.len())?;
        t.tags.iter().for_each(|&i| w.write_i32(i));
        for o in &t.owned_resources {
            w.write_string(o.type_name);
            w.write_string(o.name);
            write_curve(w, &o.curve)?;
        }
        for sub in &t.tracks {
            write_track(w, sub)?;
        }
        match &t.keyframes {
            None => {}
            Some(TrackKeyframes::Audio(k)) => {
                w.align(4);
                write_keyframes(w, k)?;
            }
            Some(TrackKeyframes::Instance(k))
            | Some(TrackKeyframes::Graphic(k))
            | Some(TrackKeyframes::Sequence(k))
            | Some(TrackKeyframes::Particle(k)) => {
                w.align(4);
                write_keyframes(w, k)?;
            }
            Some(TrackKeyframes::SpriteFrames(k)) | Some(TrackKeyframes::Bool(k)) => {
                w.align(4);
                write_keyframes(w, k)?;
            }
            Some(TrackKeyframes::String(k)) => {
                w.align(4);
                write_keyframes(w, k)?;
            }
            Some(TrackKeyframes::Colour {
                interpolation,
                keyframes,
            }) => {
                w.align(4);
                w.write_i32(*interpolation);
                write_keyframes(w, keyframes)?;
            }
            Some(TrackKeyframes::Real {
                interpolation,
                keyframes,
            }) => {
                w.align(4);
                w.write_i32(*interpolation);
                write_keyframes(w, keyframes)?;
            }
            Some(TrackKeyframes::Text(k)) => {
                w.align(4);
                write_keyframes(w, k)?;
            }
        }
        Ok(())
    }

    /// Read the sequence at the cursor (after the `1` word that precedes it).
    pub(super) fn read_sequence(r: &mut Rd) -> Result<Sequence> {
        let name = r.cx.string(r.c.read_u32()?)?;
        let playback = PlaybackType::from_u32(r.c.read_u32()?)?;
        let playback_speed = r.c.read_f32()?;
        let playback_speed_type = AnimSpeedType::from_u32(r.c.read_u32()?)?;
        let length = r.c.read_f32()?;
        let origin_x = r.c.read_i32()?;
        let origin_y = r.c.read_i32()?;
        let volume = r.c.read_f32()?;
        let size = if r.v.is_at_least(2024, 13, 0, 0) {
            Some((r.c.read_f32()?, r.c.read_f32()?))
        } else {
            None
        };
        let broadcast_messages = read_keyframes(r)?;
        let n = checked_count(r.cx, r.c.read_u32()?, 4, "SPRT")?;
        let tracks = r.list(n, read_track)?;
        let n = r.count(8)?;
        let function_ids = r.list(n, |r| {
            Ok(FunctionId {
                id: r.c.read_i32()?,
                name: r.cx.string(r.c.read_u32()?)?,
            })
        })?;
        let moments = read_keyframes(r)?;
        Ok(Sequence {
            name,
            playback,
            playback_speed,
            playback_speed_type,
            length,
            origin_x,
            origin_y,
            volume,
            size,
            broadcast_messages,
            tracks,
            function_ids,
            moments,
        })
    }

    pub(super) fn write_sequence(w: &mut ChunkWriter, s: &Sequence) -> Result<()> {
        w.write_string(s.name);
        w.write_u32(s.playback as u32);
        w.write_f32(s.playback_speed);
        w.write_u32(s.playback_speed_type as u32);
        w.write_f32(s.length);
        w.write_i32(s.origin_x);
        w.write_i32(s.origin_y);
        w.write_f32(s.volume);
        if s.size.is_some() != w.version().is_at_least(2024, 13, 0, 0) {
            return Err(parse_error("SPRT", "a sequence's width and height are stored exactly from 2024.13 (UndertaleSequence.cs:118)".into()));
        }
        if let Some((width, height)) = s.size {
            w.write_f32(width);
            w.write_f32(height);
        }
        write_keyframes(w, &s.broadcast_messages)?;
        put_len(w, s.tracks.len(), "track count")?;
        for t in &s.tracks {
            write_track(w, t)?;
        }
        put_i32_len(w, s.function_ids.len())?;
        for f in &s.function_ids {
            w.write_i32(f.id);
            w.write_string(f.name);
        }
        write_keyframes(w, &s.moments)
    }
}

pub use sequence::Sequence;
