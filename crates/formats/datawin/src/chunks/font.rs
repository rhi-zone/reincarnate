//! FONT chunk: fonts and their glyphs.
//!
//! Layout: `UndertaleChunkFONT` (UndertaleChunks.cs:931-1260) over
//! `UndertaleListChunk`: one `UndertalePointerList<UndertaleFont>`
//! (UndertaleLists.cs:398-586), then, before GameMaker 2024.14, 512 bytes of
//! `Padding` (UndertaleChunks.cs:1215-1228, :1242-1245).
//!
//! A font (Models/UndertaleFont.cs:286-363) is: name and display name string
//! pointers; the size word; bold and italic as 32-bit booleans; range start
//! (`u16`), charset (`u8`), anti-aliasing (`u8`); range end (`u32`); a TPAG item
//! pointer; x and y scale (`f32`); then, by version, `AscenderOffset` (bytecode
//! 17+), `Ascender` (2022.2+), `SDFSpread` (non-LTS 2023.2+), `LineHeight`
//! (2023.6+); the glyph pointer list and its glyphs; and from 2024.14 zero
//! padding to 4 bytes.
//!
//! A glyph (:172-199) is seven 16-bit fields, from 2024.11 an extra `i16`
//! ("UnknownAlwaysZero"), and a `UndertaleSimpleListShort` of kerning pairs
//! (`u16` count, then 4 bytes each, :214-251).

use crate::chunk::{ChunkData, ChunkSlice};
use crate::chunks::tpag::{
    checked_count, expect_object_at, expect_zero_tail, note_null_pointers, parse_error,
    read_bool32, set_gms2_version, skip_alignment,
};
use crate::context::ParseCx;
use crate::cursor::Cursor;
use crate::error::{Error, Result};
use crate::string_table::StringRef;
use crate::writer::ChunkWriter;

/// Bytes of trailing chunk padding before GameMaker 2024.14
/// (UndertaleChunks.cs:1244).
pub const PADDING_LEN: usize = 512;

/// The font size word (`EmSize` and `EmSizeIsFloat`, Models/UndertaleFont.cs:26-31,
/// :290-299, :328-341).
///
/// GameMaker Studio 2.3+ stores the size as a negated float, so the word has
/// bit 31 set; older versions store an unsigned integer.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum FontSize {
    /// A plain unsigned integer (bit 31 clear).
    Integer(u32),
    /// A float, stored negated.
    Float(f32),
}

impl FontSize {
    fn from_word(word: u32) -> Self {
        if word & 0x8000_0000 != 0 {
            Self::Float(-f32::from_bits(word))
        } else {
            Self::Integer(word)
        }
    }

    fn to_word(self) -> Result<u32> {
        let word = match self {
            Self::Integer(v) => v,
            Self::Float(f) => (-f).to_bits(),
        };
        let is_float = matches!(self, Self::Float(_));
        if (word & 0x8000_0000 != 0) != is_float {
            return Err(parse_error(
                "FONT",
                format!("font size {self:?} is not representable: bit 31 of the word {word:#x} marks a float (UndertaleFont.cs:332)"),
            ));
        }
        Ok(word)
    }
}

/// Kerning pair of a glyph (`Glyph.GlyphKerning`, UndertaleFont.cs:214-251).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GlyphKerning {
    /// Code point of the preceding character (:222).
    pub character: i16,
    /// Pixels added to the existing shift (:227).
    pub shift_modifier: i16,
}

/// A glyph entry within a font (`UndertaleFont.Glyph`, :120-283).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Glyph {
    /// Unicode character code (:125).
    pub character: u16,
    /// Source X on the texture page (`SourceX`, :130).
    pub x: u16,
    /// Source Y on the texture page (`SourceY`, :135).
    pub y: u16,
    /// Width of the glyph on the texture (`SourceWidth`, :140).
    pub width: u16,
    /// Height of the glyph on the texture (`SourceHeight`, :145).
    pub height: u16,
    /// Horizontal shift when advancing to the next character (`Shift`, :151).
    pub shift: i16,
    /// Horizontal offset of the rendering (`Offset`, :156).
    pub offset: i16,
    /// "Purpose unknown, always 0" (`UnknownAlwaysZero`, :169); stored from
    /// 2024.11 (:181, :196), `None` before.
    pub unknown_always_zero: Option<i16>,
    /// Kerning pairs (`Kerning`, :161).
    pub kerning: Vec<GlyphKerning>,
}

/// A font entry in the FONT chunk (`UndertaleFont`).
#[derive(Debug, Clone, PartialEq)]
pub struct FontEntry {
    /// Reference to the font name string (code name).
    pub name: StringRef,
    /// Reference to the display name string.
    pub display_name: StringRef,
    /// The size (:26-31).
    pub size: FontSize,
    /// Whether the font is bold (:36).
    pub bold: bool,
    /// Whether the font is italic (:41).
    pub italic: bool,
    /// First character code in the range (:46).
    pub range_start: u16,
    /// Character set (`Charset`, :51).
    pub charset: u8,
    /// Anti-alias level (`AntiAliasing`, :57).
    pub antialias: u8,
    /// Last character code in the range (:62).
    pub range_end: u32,
    /// TPAG item holding the font's texture (`Texture`, :67); `None` for a
    /// null pointer.
    pub texture: Option<u32>,
    /// X scale (:72).
    pub scale_x: f32,
    /// Y scale (:77).
    pub scale_y: f32,
    /// `AscenderOffset`; present for bytecode 17+ (:113, :310).
    pub ascender_offset: Option<i32>,
    /// `Ascender`; present from 2022.2 (:86, :312).
    pub ascender: Option<u32>,
    /// `SDFSpread`; present from non-LTS 2023.2 (:95, :314).
    pub sdf_spread: Option<u32>,
    /// `LineHeight`; present from 2023.6 (:100, :316).
    pub line_height: Option<u32>,
    /// The glyphs (:105).
    pub glyphs: Vec<Glyph>,
}

/// Parsed FONT chunk.
#[derive(Debug, Clone, PartialEq)]
pub struct Font {
    /// One slot per pointer-list entry; `None` is a null pointer (an object
    /// removed by GameMaker's asset compiler, 2024.11+).
    pub fonts: Vec<Option<FontEntry>>,
    /// The 512 bytes after the font list, before 2024.14 (`Padding`,
    /// UndertaleChunks.cs:934, :1244). `None` writes UndertaleModTool's default
    /// table (u16 0..=0x7F, then 0x80 times 0x3F; :1217-1223), and is the only
    /// value allowed from 2024.14, where the padding does not exist.
    pub padding: Option<Box<[u8; PADDING_LEN]>>,
}

/// The layout switches of a font entry at a given version.
struct Layout {
    ascender_offset: bool,
    ascender: bool,
    sdf_spread: bool,
    line_height: bool,
    glyph_unknown: bool,
    align_after_font: bool,
    chunk_padding: bool,
}

impl Layout {
    fn of(v: crate::version::FormatVersion) -> Self {
        Self {
            ascender_offset: v.bytecode.0 >= 17,
            ascender: v.is_at_least(2022, 2, 0, 0),
            sdf_spread: v.is_non_lts_at_least(2023, 2, 0, 0),
            line_height: v.is_at_least(2023, 6, 0, 0),
            glyph_unknown: v.is_at_least(2024, 11, 0, 0),
            align_after_font: v.is_at_least(2024, 14, 0, 0),
            chunk_padding: !v.is_at_least(2024, 14, 0, 0),
        }
    }
}

fn read_glyph(c: &mut Cursor, l: &Layout) -> Result<Glyph> {
    let character = c.read_u16()?;
    let x = c.read_u16()?;
    let y = c.read_u16()?;
    let width = c.read_u16()?;
    let height = c.read_u16()?;
    let shift = c.read_i16()?;
    let offset = c.read_i16()?;
    let unknown_always_zero = if l.glyph_unknown {
        Some(c.read_i16()?)
    } else {
        None
    };
    let kerning_count = c.read_u16()?;
    let mut kerning = Vec::with_capacity(kerning_count as usize);
    for _ in 0..kerning_count {
        kerning.push(GlyphKerning {
            character: c.read_i16()?,
            shift_modifier: c.read_i16()?,
        });
    }
    Ok(Glyph {
        character,
        x,
        y,
        width,
        height,
        shift,
        offset,
        unknown_always_zero,
        kerning,
    })
}

fn read_font(cx: &ParseCx, c: &mut Cursor, l: &Layout) -> Result<FontEntry> {
    let name = cx.string(c.read_u32()?)?;
    let display_name = cx.string(c.read_u32()?)?;
    let size = FontSize::from_word(c.read_u32()?);
    let bold = read_bool32(c, "FONT")?;
    let italic = read_bool32(c, "FONT")?;
    let range_start = c.read_u16()?;
    let charset = c.read_u8()?;
    let antialias = c.read_u8()?;
    let range_end = c.read_u32()?;
    let texture = cx.opt_object_index(b"TPAG", c.read_u32()?)?;
    let scale_x = c.read_f32()?;
    let scale_y = c.read_f32()?;
    let ascender_offset = if l.ascender_offset {
        Some(c.read_i32()?)
    } else {
        None
    };
    let ascender = if l.ascender {
        Some(c.read_u32()?)
    } else {
        None
    };
    let sdf_spread = if l.sdf_spread {
        Some(c.read_u32()?)
    } else {
        None
    };
    let line_height = if l.line_height {
        Some(c.read_u32()?)
    } else {
        None
    };
    let glyph_count = checked_count(cx, c.read_u32()?, 4, "FONT")?;
    let mut glyph_pointers = Vec::with_capacity(glyph_count);
    for _ in 0..glyph_count {
        let p = c.read_u32()?;
        if p == 0 {
            // The version probes reject this too ("One of the glyph pointers is
            // null?", UndertaleChunks.cs:989-990, :1091); no source says what a
            // removed glyph would mean.
            return Err(Error::Unsupported {
                chunk: "FONT",
                message: "null glyph pointer: UndertaleModTool's own probes reject it \
                          (UndertaleChunks.cs:989-990)"
                    .into(),
            });
        }
        glyph_pointers.push(p);
    }
    let mut glyphs = Vec::with_capacity(glyph_count);
    for (i, p) in glyph_pointers.into_iter().enumerate() {
        expect_object_at(c, p, "FONT glyph", i)?;
        glyphs.push(read_glyph(c, l)?);
    }
    if l.align_after_font {
        skip_alignment(c, 4, "FONT")?;
    }
    Ok(FontEntry {
        name,
        display_name,
        size,
        bold,
        italic,
        range_start,
        charset,
        antialias,
        range_end,
        texture,
        scale_x,
        scale_y,
        ascender_offset,
        ascender,
        sdf_spread,
        line_height,
        glyphs,
    })
}

impl ChunkData for Font {
    const MAGIC: [u8; 4] = *b"FONT";

    fn parse(cx: &ParseCx, chunk: ChunkSlice) -> Result<Self> {
        let l = Layout::of(cx.version());
        let mut c = cx.cursor_at(chunk.start);
        let pointers = c.read_nullable_pointer_list()?;
        let mut fonts = Vec::with_capacity(pointers.len());
        for (i, ptr) in pointers.into_iter().enumerate() {
            let Some(ptr) = ptr else {
                fonts.push(None);
                continue;
            };
            expect_object_at(&c, ptr, "FONT", i)?;
            fonts.push(Some(read_font(cx, &mut c, &l)?));
        }
        let padding = if l.chunk_padding {
            let mut p = Box::new([0u8; PADDING_LEN]);
            p.copy_from_slice(c.read_bytes(PADDING_LEN)?);
            Some(p)
        } else {
            None
        };
        expect_zero_tail(cx, &c, chunk, "FONT")?;
        Ok(Self { fonts, padding })
    }

    fn serialize(&self, w: &mut ChunkWriter) -> Result<()> {
        let l = Layout::of(w.version());
        w.write_pointer_list(self.fonts.len(), |w, i| {
            let Some(f) = &self.fonts[i] else {
                return Ok(false);
            };
            write_font(w, f, &l, i)?;
            Ok(true)
        })?;
        match (&self.padding, l.chunk_padding) {
            (None, true) => {
                for i in 0..0x80u16 {
                    w.write_u16(i);
                }
                for _ in 0..0x80u16 {
                    w.write_u16(0x3f);
                }
            }
            (Some(p), true) => w.write_bytes(&p[..]),
            (None, false) => {}
            (Some(_), false) => {
                return Err(parse_error(
                    "FONT",
                    "chunk padding does not exist from 2024.14 (UndertaleChunks.cs:1215)".into(),
                ))
            }
        }
        Ok(())
    }

    /// Version probes of this chunk, in UndertaleModTool's order, all run in the
    /// object-counting pass (UndertaleChunks.cs:1254-1256; the real pass finds
    /// them done, :1233-1238):
    ///
    /// 1. `CheckForGM2022_2` (:939-1012);
    /// 2. `CheckForGM2023_6AndGM2024_11` (:1014-1157);
    /// 3. `CheckForGM2024_14` (:1159-1209);
    /// 4. the null-pointer rule of the font list (UndertaleLists.cs:600-612).
    ///
    /// The same rule also applies to each font's glyph pointer list during the
    /// counting pass (UndertaleLists.cs:600-612), but a null glyph pointer is
    /// refused by [`Font::parse`], so it can never produce a version.
    fn detect_version(cx: &ParseCx, chunk: ChunkSlice) -> Result<()> {
        check_for_2022_2(cx, chunk)?;
        check_for_2023_6_and_2024_11(cx, chunk)?;
        check_for_2024_14(cx, chunk)?;
        let mut c = cx.cursor_at(chunk.start);
        note_null_pointers(cx, &c.read_nullable_pointer_list()?)
    }
}

fn write_font(w: &mut ChunkWriter, f: &FontEntry, l: &Layout, index: usize) -> Result<()> {
    let presence = |what: &str, has: bool, wanted: bool| -> Result<()> {
        if has == wanted {
            Ok(())
        } else {
            Err(parse_error(
                "FONT",
                format!(
                    "font {index}: {what} must be {} at this version (UndertaleFont.cs:310-317)",
                    if wanted { "present" } else { "absent" }
                ),
            ))
        }
    };
    presence(
        "AscenderOffset",
        f.ascender_offset.is_some(),
        l.ascender_offset,
    )?;
    presence("Ascender", f.ascender.is_some(), l.ascender)?;
    presence("SDFSpread", f.sdf_spread.is_some(), l.sdf_spread)?;
    presence("LineHeight", f.line_height.is_some(), l.line_height)?;
    w.write_string(f.name);
    w.write_string(f.display_name);
    w.write_u32(f.size.to_word()?);
    w.write_bool32(f.bold);
    w.write_bool32(f.italic);
    w.write_u16(f.range_start);
    w.write_u8(f.charset);
    w.write_u8(f.antialias);
    w.write_u32(f.range_end);
    w.write_opt_object_ref(*b"TPAG", f.texture);
    w.write_f32(f.scale_x);
    w.write_f32(f.scale_y);
    if let Some(v) = f.ascender_offset {
        w.write_i32(v);
    }
    if let Some(v) = f.ascender {
        w.write_u32(v);
    }
    if let Some(v) = f.sdf_spread {
        w.write_u32(v);
    }
    if let Some(v) = f.line_height {
        w.write_u32(v);
    }
    let glyph_count = u32::try_from(f.glyphs.len())
        .map_err(|_| parse_error("FONT", "glyph count does not fit in u32".into()))?;
    w.write_u32(glyph_count);
    let slots = w.reserve_slots(f.glyphs.len());
    for (i, g) in f.glyphs.iter().enumerate() {
        w.patch_slot_here(slots, i)?;
        w.write_u16(g.character);
        w.write_u16(g.x);
        w.write_u16(g.y);
        w.write_u16(g.width);
        w.write_u16(g.height);
        w.write_i16(g.shift);
        w.write_i16(g.offset);
        if g.unknown_always_zero.is_some() != l.glyph_unknown {
            return Err(parse_error(
                "FONT",
                format!("font {index} glyph {i}: UnknownAlwaysZero must be present exactly from 2024.11 (UndertaleFont.cs:181)"),
            ));
        }
        if let Some(v) = g.unknown_always_zero {
            w.write_i16(v);
        }
        let n = u16::try_from(g.kerning.len())
            .map_err(|_| parse_error("FONT", "kerning count does not fit in u16".into()))?;
        // "Count of short SimpleList exceeds maximum number allowed"
        // (UndertaleLists.cs:290-294).
        if n > i16::MAX as u16 {
            return Err(parse_error(
                "FONT",
                "kerning count exceeds the short list maximum".into(),
            ));
        }
        w.write_u16(n);
        for k in &g.kerning {
            w.write_i16(k.character);
            w.write_i16(k.shift_modifier);
        }
    }
    if l.align_after_font {
        w.align(4);
    }
    Ok(())
}

/// `UndertaleChunkFONT.CheckForGM2022_2` (UndertaleChunks.cs:939-1012).
fn check_for_2022_2(cx: &ParseCx, chunk: ChunkSlice) -> Result<()> {
    let v = cx.version();
    if v.bytecode.0 < 17 || v.is_at_least(2022, 2, 0, 0) {
        return Ok(());
    }
    let mut is_2022_2 = false;
    let mut c = cx.cursor_at(chunk.start);
    let possible_font_count = c.read_u32()?;
    if possible_font_count > 0 {
        let mut first_font_pointer = 0;
        for _ in 0..possible_font_count {
            let p = c.read_u32()?;
            if p != 0 {
                first_font_pointer = p;
                break;
            }
        }
        if first_font_pointer != 0 {
            // There are 48 bytes of existing metadata.
            let mut c = cx.cursor_at(first_font_pointer as usize + 48);
            let glyphs_length = c.read_u32()?;
            is_2022_2 = true;
            if u64::from(glyphs_length) * 4 > chunk.len() as u64 {
                is_2022_2 = false;
            } else if glyphs_length != 0 {
                let mut glyph_pointers = Vec::with_capacity(glyphs_length as usize);
                for _ in 0..glyphs_length {
                    let p = c.read_u32()?;
                    if p == 0 {
                        return Err(parse_error(
                            "FONT",
                            "one of the glyph pointers is null?".into(),
                        ));
                    }
                    glyph_pointers.push(p);
                }
                for p in glyph_pointers {
                    if c.position() != p as usize {
                        is_2022_2 = false;
                        break;
                    }
                    c.skip(14)?;
                    let kerning_length = c.read_u16()?;
                    c.skip(4 * kerning_length as usize)?;
                }
            }
        }
    }
    if is_2022_2 {
        set_gms2_version(cx, (2022, 2, 0, 0), None)?;
    }
    Ok(())
}

/// `UndertaleChunkFONT.CheckForGM2023_6AndGM2024_11` (UndertaleChunks.cs:1014-1157).
fn check_for_2023_6_and_2024_11(cx: &ParseCx, chunk: ChunkSlice) -> Result<()> {
    let v = cx.version();
    if !v.is_at_least(2022, 8, 0, 0)
        || (v.is_at_least(2023, 6, 0, 0) && !v.is_at_least(2024, 6, 0, 0))
        || v.is_at_least(2024, 11, 0, 0)
    {
        return Ok(());
    }
    let position_to_return = chunk.start;
    let mut is_2023_6 = true;
    let mut is_2024_11 = false;

    let mut c = cx.cursor_at(position_to_return);
    let possible_font_count = c.read_u32()?;
    if possible_font_count == 0 {
        // No way to know anything.
        return Ok(());
    }
    let mut first_and_next: Vec<i64> = Vec::with_capacity(2);
    for _ in 0..possible_font_count {
        let p = c.read_u32()?;
        if p != 0 {
            first_and_next.push(i64::from(p));
            if first_and_next.len() == 2 {
                break;
            }
        }
    }
    if first_and_next.is_empty() {
        // No way to know anything.
        return Ok(());
    }
    if first_and_next.len() == 1 {
        // The position of the padding, i.e. the end of the font list.
        first_and_next.push(position_to_return as i64 + chunk.len() as i64 - 512);
    }

    // The LineHeight value: 48 + 4 = 52.
    let mut at = first_and_next[0] as usize + 52;
    if v.is_non_lts_at_least(2023, 2, 0, 0) {
        at += 4; // SDFSpread
    }
    let mut c = cx.cursor_at(at);
    let glyphs_length = c.read_u32()?;
    if i64::from(glyphs_length) * 4 > first_and_next[1] - c.position() as i64 {
        is_2023_6 = false;
    } else if glyphs_length != 0 {
        let mut glyph_pointers = Vec::with_capacity(glyphs_length as usize);
        for _ in 0..glyphs_length {
            let p = c.read_u32()?;
            if p == 0 {
                return Err(parse_error(
                    "FONT",
                    "one of the glyph pointers is null?".into(),
                ));
            }
            glyph_pointers.push(p);
        }
        // When this is set to true the detection logic will not run again.
        let mut is_2024_11_failed = false;
        for i in 0..glyph_pointers.len() {
            if c.position() != glyph_pointers[i] as usize {
                is_2023_6 = false;
                is_2024_11 = false;
                break;
            }
            c.skip(14)?;
            let mut kerning_length = c.read_u16()?;
            if !is_2024_11_failed {
                if !is_2024_11 {
                    // Hopefully the last thing in a font is the glyph list.
                    let pointer_next_glyph = if i < glyph_pointers.len() - 1 {
                        i64::from(glyph_pointers[i + 1])
                    } else {
                        first_and_next[1]
                    };
                    // And hopefully the last thing in a glyph is the kerning list.
                    let mut pointer_after_kerning =
                        c.position() as i64 + 4 * i64::from(kerning_length);
                    // If the kerning list does not end at the next glyph/font,
                    // kerningLength is probably bogus and UnknownAlwaysZero may
                    // be present.
                    if pointer_after_kerning != pointer_next_glyph {
                        // Discard the last read, which would be UnknownAlwaysZero.
                        kerning_length = c.read_u16()?;
                        pointer_after_kerning = c.position() as i64 + 4 * i64::from(kerning_length);
                        if pointer_after_kerning != pointer_next_glyph {
                            // `SubmitWarning` of an important warning, which
                            // UndertaleModTool turns into an error without a
                            // handler (UndertaleIO.cs:231-237).
                            return Err(parse_error(
                                "FONT",
                                "there appears to be more/less values than UnknownAlwaysZero \
                                 before the kerning list in a glyph - potential data loss \
                                 (UndertaleChunks.cs:1126-1127)"
                                    .into(),
                            ));
                        }
                        is_2024_11 = true;
                    } else {
                        is_2024_11_failed = true;
                    }
                } else {
                    // Discard the last read, which would be UnknownAlwaysZero.
                    kerning_length = c.read_u16()?;
                }
            }
            c.skip(4 * kerning_length as usize)?;
        }
    }

    if is_2024_11 {
        set_gms2_version(cx, (2024, 11, 0, 0), None)?;
    } else if is_2023_6 && !cx.version().is_at_least(2023, 6, 0, 0) {
        set_gms2_version(cx, (2023, 6, 0, 0), None)?;
    }
    Ok(())
}

/// `UndertaleChunkFONT.CheckForGM2024_14` (UndertaleChunks.cs:1159-1209).
fn check_for_2024_14(cx: &ParseCx, chunk: ChunkSlice) -> Result<()> {
    let v = cx.version();
    if !v.is_at_least(2024, 13, 0, 0) || v.is_at_least(2024, 14, 0, 0) {
        return Ok(());
    }
    // Check for new padding added (and final chunk "padding" removed) in 2024.14.
    let chunk_end_pos = chunk.end;
    let mut c = cx.cursor_at(chunk.start);
    let font_count = c.read_u32()?;
    let mut last_font_position = 0u32;
    // Scan to find the last non-null pointer.
    for _ in 0..font_count {
        let ptr = c.read_u32()?;
        if ptr != 0 {
            last_font_position = ptr;
        }
    }
    // If there is a last font, advance to the end of its data (ignoring the new
    // alignment added in 2024.14).
    if last_font_position != 0 {
        let mut c2 = cx.cursor_at(last_font_position as usize + 56);
        let glyph_count = c2.read_u32()?;
        // Advance to the last glyph in the pointer list. `(glyphCount - 1) * 4`
        // is evaluated on a uint in C#; zero glyphs reads far beyond the file.
        let skip = (u64::from(glyph_count.wrapping_sub(1))) * 4;
        c2.skip(
            usize::try_from(skip).map_err(|_| {
                parse_error("FONT", "glyph pointer list offset does not fit".into())
            })?,
        )?;
        let last_glyph = c2.read_u32()?;
        let mut c3 = cx.cursor_at(last_glyph as usize + 16);
        // Advance past kerning.
        let kerning_count = c3.read_u16()?;
        c3.skip(kerning_count as usize * 4)?;
        c = c3;
    }
    // Check for the final chunk padding being missing.
    if c.position() + 512 > chunk_end_pos {
        // No padding can fit, so this is 2024.14.
        set_gms2_version(cx, (2024, 14, 0, 0), None)?;
    }
    Ok(())
}
