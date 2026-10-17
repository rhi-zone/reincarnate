use crate::cursor::Cursor;
use crate::error::{Error, Result};
use crate::string_table::StringRef;
use crate::version::BytecodeVersion;

/// A glyph entry within a font.
#[derive(Debug, Clone)]
pub struct Glyph {
    /// Unicode character code.
    pub character: u16,
    /// Source X on the texture page.
    pub x: u16,
    /// Source Y on the texture page.
    pub y: u16,
    /// Width of the glyph on the texture.
    pub width: u16,
    /// Height of the glyph on the texture.
    pub height: u16,
    /// Horizontal shift when rendering.
    pub shift: i16,
    /// Horizontal advance after rendering.
    pub offset: i16,
}

/// A font entry in the FONT chunk.
#[derive(Debug)]
pub struct FontEntry {
    /// Reference to the font name string (code name).
    pub name: StringRef,
    /// Reference to the display name string.
    pub display_name: StringRef,
    /// Font size in points.
    pub size: u32,
    /// Whether the font is bold.
    pub bold: bool,
    /// Whether the font is italic.
    pub italic: bool,
    /// First character code in the range.
    pub range_start: u16,
    /// Character set/codepage.
    pub charset: u8,
    /// Anti-alias level.
    pub antialias: u8,
    /// Last character code in the range.
    pub range_end: u32,
    /// Absolute file offset of the TPAG entry holding this font's texture
    /// (verified to be an entry of the TPAG pointer list in every corpus).
    pub tpag_ptr: u32,
    /// Scale factors (x, y). Both typically 1.0.
    pub scale_x: f32,
    pub scale_y: f32,
    /// Glyph definitions.
    pub glyphs: Vec<Glyph>,
}

/// Parsed FONT chunk.
#[derive(Debug)]
pub struct Font {
    /// Font entries.
    pub fonts: Vec<FontEntry>,
}

impl Font {
    /// Parse the FONT chunk.
    ///
    /// `chunk_data` is the raw chunk content (after the 8-byte header) and
    /// `chunk_data_offset` its absolute file offset. `data` is the full file
    /// data (for following absolute pointers).
    ///
    /// Entry layout is verified for bytecode versions 15 and 16 (glyph list
    /// directly after `scale_y`) and 17 (four extra words between `scale_y`
    /// and the glyph list, not read); entries under any other version are an
    /// error. Every glyph pointer must lie inside the chunk.
    pub fn parse(
        chunk_data: &[u8],
        chunk_data_offset: usize,
        data: &[u8],
        version: BytecodeVersion,
    ) -> Result<Self> {
        let mut c = Cursor::new(chunk_data);
        let pointers = c.read_pointer_list()?;

        let extra_words = match version.0 {
            15 | 16 => 0,
            17 => 4,
            _ if pointers.is_empty() => 0,
            v => {
                return Err(Error::Parse {
                    context: "FONT",
                    message: format!("font entry layout is unverified for bytecode version {v}"),
                })
            }
        };
        let chunk = chunk_data_offset..chunk_data_offset + chunk_data.len();

        let mut fonts = Vec::with_capacity(pointers.len());
        for ptr in pointers {
            let font = Self::parse_font(data, ptr as usize, extra_words, &chunk)?;
            fonts.push(font);
        }

        Ok(Self { fonts })
    }

    fn parse_font(
        data: &[u8],
        offset: usize,
        extra_words: usize,
        chunk: &std::ops::Range<usize>,
    ) -> Result<FontEntry> {
        let mut c = Cursor::new(data);
        c.seek(offset);

        let name = StringRef(c.read_u32()?);
        let display_name = StringRef(c.read_u32()?);
        let size = c.read_u32()?;
        let bold = c.read_u32()? != 0;
        let italic = c.read_u32()? != 0;
        let range_start = c.read_u16()?;
        let charset = c.read_u8()?;
        let antialias = c.read_u8()?;
        let range_end = c.read_u32()?;
        let tpag_ptr = c.read_u32()?;
        let scale_x = c.read_f32()?;
        let scale_y = c.read_f32()?;

        // Words between scale_y and the glyph list (BC17 only); meaning unverified.
        c.skip(4 * extra_words)?;

        // Glyph pointer list
        let glyph_ptrs = c.read_pointer_list()?;
        let mut glyphs = Vec::with_capacity(glyph_ptrs.len());
        for gp in glyph_ptrs {
            if !chunk.contains(&(gp as usize)) {
                return Err(Error::Parse {
                    context: "FONT",
                    message: format!(
                        "glyph pointer {gp:#x} of the font at {offset:#x} lies outside the FONT chunk; entry layout does not match"
                    ),
                });
            }
            let mut gc = Cursor::new(data);
            gc.seek(gp as usize);
            let character = gc.read_u16()?;
            let x = gc.read_u16()?;
            let y = gc.read_u16()?;
            let width = gc.read_u16()?;
            let height = gc.read_u16()?;
            let shift = gc.read_i16()?;
            let offset = gc.read_i16()?;
            glyphs.push(Glyph {
                character,
                x,
                y,
                width,
                height,
                shift,
                offset,
            });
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
            tpag_ptr,
            scale_x,
            scale_y,
            glyphs,
        })
    }
}

// Scaffold: replaced wholesale by the typed implementation of this chunk.
impl crate::chunk::ChunkData for Font {
    const MAGIC: [u8; 4] = *b"FONT";

    fn parse(
        _cx: &crate::context::ParseCx,
        _chunk: crate::chunk::ChunkSlice,
    ) -> crate::error::Result<Self> {
        Err(crate::error::Error::Unsupported {
            chunk: "FONT",
            message: "typed parser not implemented yet".into(),
        })
    }

    fn serialize(&self, _w: &mut crate::writer::ChunkWriter) -> crate::error::Result<()> {
        Err(crate::error::Error::Unsupported {
            chunk: "FONT",
            message: "typed serializer not implemented yet".into(),
        })
    }
}
