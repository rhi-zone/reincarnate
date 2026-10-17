//! TXTR chunk: texture pages.
//!
//! Layout: `UndertaleChunkTXTR` (UndertaleChunks.cs:1987-2213) over
//! `UndertaleListChunk`. The chunk is
//!
//! 1. an `UndertalePointerList<UndertaleEmbeddedTexture>`
//!    (UndertaleLists.cs:398-586) of entries (Models/UndertaleEmbeddedTexture.cs:97-138);
//! 2. the texture blobs of the embedded entries, in entry order, each preceded
//!    by zero padding to a 128-byte boundary (`SerializeBlob`, :144-172;
//!    UndertaleChunks.cs:2073-2075);
//! 3. zero padding to a 4-byte boundary (:2077-2080).
//!
//! An entry is `Scaled` (`u32`); from GMS2 2.0.6 `GeneratedMips` (`u32`); from
//! 2022.3 the block size (`u32`); from 2022.9 width, height and index in group
//! (`i32` each); and the blob pointer, 0 for a texture stored outside the data
//! file. The entry size follows from the version, not from pointer spacing.
//!
//! The blob is an image in one of the formats of `GMImage`
//! (`UndertaleModLib/Util/GMImage.cs:285-474`).

use crate::chunk::{ChunkData, ChunkSlice};
use crate::chunks::tpag::{
    expect_object_at, expect_zero_tail, note_null_pointers, parse_error, read_pointer_list,
    set_gms2_version, skip_alignment,
};
use crate::context::ParseCx;
use crate::cursor::Cursor;
use crate::error::{Error, Result};
use crate::version::FormatVersion;
use crate::writer::{ChunkWriter, Slots};

/// Alignment of the blobs (UndertaleEmbeddedTexture.cs:156, :185).
const BLOB_ALIGNMENT: usize = 0x80;

/// `GMImage.MaxImageDimension` (GMImage.cs:71).
const MAX_IMAGE_DIMENSION: u32 = 16384;

/// PNG magic (GMImage.cs:76).
const MAGIC_PNG: [u8; 8] = [137, 80, 78, 71, 13, 10, 26, 10];
/// QOI magic, "fioq" (GMImage.cs:81).
const MAGIC_QOI: &[u8; 4] = b"fioq";
/// BZip2 + QOI magic, "2zoq" (GMImage.cs:86).
const MAGIC_BZ2_QOI: &[u8; 4] = b"2zoq";
/// DDS magic (GMImage.cs:96).
const MAGIC_DDS: &[u8; 4] = b"DDS ";
/// The BZip2 stream footer, the square root of pi (GMImage.cs:91).
const MAGIC_BZ2_FOOTER: [u8; 6] = [0x17, 0x72, 0x45, 0x38, 0x50, 0x90];

/// An image blob, in the file format `GMImage.FromBinaryReader` recognises.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TextureImage {
    /// A PNG file, stored verbatim (GMImage.cs:295-316).
    Png(Vec<u8>),
    /// GameMaker's QOI variant, stored verbatim including its 12-byte header
    /// (`fioq`, width, height as `i16`, `u32` payload length; :347-355, :563-588).
    Qoi(Vec<u8>),
    /// BZip2-compressed QOI (:319-344, :989-1003). On disk: `2zoq`, width and
    /// height as `u16`, from 2022.5 the uncompressed size as `i32`, then the
    /// BZip2 stream; the stream's end is found from its footer (:147-272).
    Bz2Qoi {
        /// Image width from the header (at most 16384).
        width: u16,
        /// Image height from the header (at most 16384).
        height: u16,
        /// Size of the stream when decompressed; stored from 2022.5 only.
        uncompressed_size: Option<i32>,
        /// The BZip2 stream, without the header.
        data: Vec<u8>,
    },
    /// A DDS file, stored verbatim (:358-469).
    Dds(Vec<u8>),
    /// "Unknown or unsupported file format. Will be represented by raw bytes,
    /// including any padding" (:44-50, :471-473): everything up to the end of
    /// the blob's extent.
    Unknown(Vec<u8>),
}

/// Where a texture entry's pixels are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TextureData {
    /// The blob pointer is 0: the texture is stored outside the data file
    /// (`TextureExternal`, UndertaleEmbeddedTexture.cs:63, :137). From 2022.3
    /// the entry still stores a block size, which UndertaleModTool keeps as it
    /// read it (:149-152).
    External {
        /// The stored block size; `Some` exactly from 2022.3.
        block_size: Option<u32>,
    },
    /// The texture is a blob in this chunk. From 2022.3 the entry's block size
    /// is the length of the written image (:162-170) and is not stored here.
    Embedded(TextureImage),
}

/// Dimensions and position of a texture in its group, GameMaker 2022.9+
/// (`TextureWidth`, `TextureHeight`, `IndexInGroup`;
/// UndertaleEmbeddedTexture.cs:72-84).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextureGroupSlot {
    /// `TextureWidth`.
    pub width: i32,
    /// `TextureHeight`.
    pub height: i32,
    /// `IndexInGroup`.
    pub index_in_group: i32,
}

/// A texture page entry (`UndertaleEmbeddedTexture`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmbeddedTexture {
    /// `Scaled` (UndertaleEmbeddedTexture.cs:30).
    pub scaled: u32,
    /// `GeneratedMips`; present from GMS2 2.0.6 (:36, :100).
    pub generated_mips: Option<u32>,
    /// Width, height and index in group; present from 2022.9 (:109-114).
    pub group_slot: Option<TextureGroupSlot>,
    /// The texture's pixels.
    pub data: TextureData,
}

/// Parsed TXTR chunk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Txtr {
    /// The texture pages, in order.
    pub textures: Vec<EmbeddedTexture>,
}

struct EntryLayout {
    mips: bool,
    block_size: bool,
    group_slot: bool,
    gm2022_5: bool,
}

impl EntryLayout {
    fn of(v: FormatVersion) -> Self {
        Self {
            mips: v.is_at_least(2, 0, 6, 0),
            block_size: v.is_at_least(2022, 3, 0, 0),
            group_slot: v.is_at_least(2022, 9, 0, 0),
            gm2022_5: v.is_at_least(2022, 5, 0, 0),
        }
    }
}

struct RawEntry {
    scaled: u32,
    generated_mips: Option<u32>,
    block_size: Option<u32>,
    group_slot: Option<TextureGroupSlot>,
    blob: u32,
}

impl ChunkData for Txtr {
    const MAGIC: [u8; 4] = *b"TXTR";

    fn parse(cx: &ParseCx, chunk: ChunkSlice) -> Result<Self> {
        let l = EntryLayout::of(cx.version());
        let mut c = cx.cursor_at(chunk.start);
        let pointers = read_pointer_list(cx, &mut c)?;
        let mut raw = Vec::with_capacity(pointers.len());
        for (i, ptr) in pointers.into_iter().enumerate() {
            let Some(ptr) = ptr else {
                // `UnserializeChunk` dereferences every entry (UndertaleChunks.cs:2149-2154).
                return Err(Error::Unsupported {
                    chunk: "TXTR",
                    message: format!(
                        "null texture entry {i}: UndertaleModTool dereferences every entry when \
                         reading the blobs and fails (UndertaleChunks.cs:2147-2154)"
                    ),
                });
            };
            expect_object_at(&c, ptr, "TXTR", i)?;
            let scaled = c.read_u32()?;
            let generated_mips = if l.mips { Some(c.read_u32()?) } else { None };
            let block_size = if l.block_size {
                Some(c.read_u32()?)
            } else {
                None
            };
            let group_slot = if l.group_slot {
                Some(TextureGroupSlot {
                    width: c.read_i32()?,
                    height: c.read_i32()?,
                    index_in_group: c.read_i32()?,
                })
            } else {
                None
            };
            raw.push(RawEntry {
                scaled,
                generated_mips,
                block_size,
                group_slot,
                blob: c.read_u32()?,
            });
        }
        // The blobs (UndertaleChunks.cs:2146-2193).
        let mut textures = Vec::with_capacity(raw.len());
        for (i, e) in raw.iter().enumerate() {
            let data = if e.blob == 0 {
                TextureData::External {
                    block_size: e.block_size,
                }
            } else {
                // Upper bound of the blob's extent: the recorded size if there is
                // one, else the next embedded blob, else the end of the chunk.
                let max_end = match e.block_size.filter(|&s| s > 0) {
                    Some(size) => e.blob as usize + size as usize,
                    None => raw[i + 1..]
                        .iter()
                        .find(|n| n.blob != 0)
                        .map_or(chunk.end, |n| n.blob as usize),
                };
                skip_alignment_abs(&mut c, BLOB_ALIGNMENT)?;
                expect_object_at(&c, e.blob, "TXTR blob", i)?;
                let image = read_image(&mut c, max_end, l.gm2022_5)?;
                if let Some(size) = e.block_size.filter(|&s| s > 0) {
                    // The writer stores the length of the written image
                    // (UndertaleEmbeddedTexture.cs:162-170).
                    let written = image_len(&image, l.gm2022_5);
                    if written != size as usize {
                        return Err(Error::Unsupported {
                            chunk: "TXTR",
                            message: format!(
                                "texture {i}: the stored block size is {size} but the image is {written} \
                                 bytes; UndertaleModTool rewrites the block size as the image length \
                                 (UndertaleEmbeddedTexture.cs:162-170) and cannot reproduce this"
                            ),
                        });
                    }
                }
                TextureData::Embedded(image)
            };
            textures.push(EmbeddedTexture {
                scaled: e.scaled,
                generated_mips: e.generated_mips,
                group_slot: e.group_slot,
                data,
            });
        }
        // Padding to 4 bytes (UndertaleChunks.cs:2195-2199).
        skip_alignment(&mut c, 4, "TXTR")?;
        expect_zero_tail(cx, &c, chunk, "TXTR")?;
        Ok(Self { textures })
    }

    fn serialize(&self, w: &mut ChunkWriter) -> Result<()> {
        let v = w.version();
        let l = EntryLayout::of(v);
        let mut blob_slots: Vec<Option<(Slots, Option<usize>)>> =
            Vec::with_capacity(self.textures.len());
        w.write_pointer_list(self.textures.len(), |w, i| {
            let t = &self.textures[i];
            let presence = |what: &str, has: bool, wanted: bool| -> Result<()> {
                if has == wanted {
                    Ok(())
                } else {
                    Err(parse_error(
                        "TXTR",
                        format!("texture {i}: {what} must be {} at this version (UndertaleEmbeddedTexture.cs:97-119)",
                            if wanted { "present" } else { "absent" }),
                    ))
                }
            };
            presence("GeneratedMips", t.generated_mips.is_some(), l.mips)?;
            presence("the group slot", t.group_slot.is_some(), l.group_slot)?;
            w.write_u32(t.scaled);
            if let Some(m) = t.generated_mips {
                w.write_u32(m);
            }
            let mut block_size_at = None;
            if l.block_size {
                block_size_at = Some(w.pos());
                match &t.data {
                    TextureData::External { block_size } => {
                        presence("the external block size", block_size.is_some(), true)?;
                        w.write_u32(block_size.unwrap_or(0));
                    }
                    // Overwritten with the image length once it is written.
                    TextureData::Embedded(_) => w.write_u32(0),
                }
            } else if let TextureData::External { block_size: Some(_) } = &t.data {
                presence("the external block size", true, false)?;
            }
            if let Some(g) = &t.group_slot {
                w.write_i32(g.width);
                w.write_i32(g.height);
                w.write_i32(g.index_in_group);
            }
            let slots = w.reserve_slots(1);
            blob_slots.push(match &t.data {
                TextureData::External { .. } => None,
                TextureData::Embedded(_) => Some((slots, block_size_at)),
            });
            Ok(true)
        })?;
        for (t, slot) in self.textures.iter().zip(&blob_slots) {
            let (TextureData::Embedded(image), Some((slots, block_size_at))) = (&t.data, slot)
            else {
                continue;
            };
            w.align(BLOB_ALIGNMENT);
            w.patch_slot_here(*slots, 0)?;
            let start = w.pos();
            write_image(w, image, l.gm2022_5)?;
            if let Some(at) = block_size_at {
                let len = u32::try_from(w.pos() - start)
                    .map_err(|_| parse_error("TXTR", "texture does not fit in u32".into()))?;
                w.patch_u32(*at, len)?;
            }
        }
        w.align(4);
        Ok(())
    }

    /// Version probes of this chunk, in UndertaleModTool's order, run in the
    /// object-counting pass (UndertaleChunks.cs:2207-2208; the real pass finds
    /// them done, :2137-2141):
    ///
    /// 1. `CheckFor2022_3And5` (:1994-2067);
    /// 2. `CheckForGMS2_0_6` (:2086-2131);
    /// 3. the null-pointer rule of the entry list (UndertaleLists.cs:600-612).
    fn detect_version(cx: &ParseCx, chunk: ChunkSlice) -> Result<()> {
        check_for_2022_3_and_5(cx, chunk)?;
        check_for_gms2_0_6(cx, chunk)?;
        let mut c = cx.cursor_at(chunk.start);
        note_null_pointers(cx, &read_pointer_list(cx, &mut c)?)
    }
}

/// `Align` from the absolute offset (the reader's `AbsPosition`).
fn skip_alignment_abs(c: &mut Cursor, align: usize) -> Result<()> {
    skip_alignment(c, align, "TXTR")
}

fn image_len(image: &TextureImage, gm2022_5: bool) -> usize {
    match image {
        TextureImage::Png(d)
        | TextureImage::Qoi(d)
        | TextureImage::Dds(d)
        | TextureImage::Unknown(d) => d.len(),
        TextureImage::Bz2Qoi { data, .. } => 8 + if gm2022_5 { 4 } else { 0 } + data.len(),
    }
}

fn write_image(w: &mut ChunkWriter, image: &TextureImage, gm2022_5: bool) -> Result<()> {
    match image {
        TextureImage::Png(d)
        | TextureImage::Qoi(d)
        | TextureImage::Dds(d)
        | TextureImage::Unknown(d) => w.write_bytes(d),
        TextureImage::Bz2Qoi {
            width,
            height,
            uncompressed_size,
            data,
        } => {
            if uncompressed_size.is_some() != gm2022_5 {
                return Err(parse_error(
                    "TXTR",
                    "the BZip2 uncompressed size must be present exactly from 2022.5 (GMImage.cs:994-1001)"
                        .into(),
                ));
            }
            w.write_bytes(MAGIC_BZ2_QOI);
            w.write_u16(*width);
            w.write_u16(*height);
            if let Some(size) = uncompressed_size {
                w.write_i32(*size);
            }
            w.write_bytes(data);
        }
    }
    Ok(())
}

fn check_dimension(what: &str, v: i64) -> Result<()> {
    if (0..=i64::from(MAX_IMAGE_DIMENSION)).contains(&v) {
        Ok(())
    } else {
        Err(parse_error("TXTR", format!("{what} out of range ({v})")))
    }
}

/// `GMImage.FromBinaryReader` (GMImage.cs:285-474): read the image that starts
/// at the cursor and ends at or before `max_end`.
fn read_image(c: &mut Cursor, max_end: usize, gm2022_5: bool) -> Result<TextureImage> {
    let start = c.position();
    let header = c.read_bytes(8)?;

    // PNG: no overall length, so walk the chunks until IEND.
    if header == MAGIC_PNG {
        loop {
            let len = u32::from_be_bytes(c.read_bytes(4)?.try_into().expect("4 bytes"));
            let kind = c.read_u32()?;
            c.skip(len as usize + 4)?;
            if kind == 0x444e_4549 {
                break;
            }
        }
        let len = c.position() - start;
        let data = c.data()[start..start + len].to_vec();
        // GMImage.FromPng (:497-528).
        if data.len() < 24 {
            return Err(parse_error("TXTR", "PNG data is too short".into()));
        }
        check_dimension(
            "width",
            i64::from(i32::from_be_bytes(data[16..20].try_into().expect("4"))),
        )?;
        check_dimension(
            "height",
            i64::from(i32::from_be_bytes(data[20..24].try_into().expect("4"))),
        )?;
        return Ok(TextureImage::Png(data));
    }

    // QOI + BZip2.
    if &header[..4] == MAGIC_BZ2_QOI {
        let width = u16::from_le_bytes([header[4], header[5]]);
        let height = u16::from_le_bytes([header[6], header[7]]);
        let (uncompressed_size, header_size) = if gm2022_5 {
            (Some(c.read_i32()?), 12)
        } else {
            (None, 8)
        };
        let end_of_stream = find_end_of_bz2_stream(c.data(), start + header_size, max_end)?;
        let compressed = end_of_stream - (start + header_size);
        check_dimension("width", i64::from(width))?;
        check_dimension("height", i64::from(height))?;
        let data = c.read_bytes(compressed)?.to_vec();
        return Ok(TextureImage::Bz2Qoi {
            width,
            height,
            uncompressed_size,
            data,
        });
    }

    // QOI.
    if &header[..4] == MAGIC_QOI {
        let payload = c.read_u32()?;
        let total = 12usize + payload as usize;
        let data = c
            .data()
            .get(start..start + total)
            .ok_or_else(|| parse_error("TXTR", "QOI data runs past the file".into()))?
            .to_vec();
        check_dimension("width", i64::from(i16::from_le_bytes([data[4], data[5]])))?;
        check_dimension("height", i64::from(i16::from_le_bytes([data[6], data[7]])))?;
        c.seek(start + total);
        return Ok(TextureImage::Qoi(data));
    }

    // DDS.
    if &header[..4] == MAGIC_DDS {
        let flags = c.read_u32()?;
        let height = c.read_u32()?;
        let width = c.read_u32()?;
        let pitch_or_linear_size = c.read_u32()?;
        c.skip(4)?; // depth
        let mip_map_count = c.read_u32()?;
        c.skip(48)?; // reserved and the pixel format size
        let pixel_format_flags = c.read_u32()?;
        let pixel_format_four_cc = c.read_u32()?;
        c.skip(40)?; // to the end of the header
                     // DDPF_FOURCC 0x4, DX10 0x30315844: the DX10 header follows.
        if pixel_format_flags & 0x4 != 0 && pixel_format_four_cc == 0x3031_5844 {
            c.skip(20)?;
        }
        let mut size = (c.position() - start) as i64;
        // DDSD_LINEARSIZE == 0x80000.
        if flags & 0x80000 != 0 {
            size += i64::from(pitch_or_linear_size as i32);
        } else {
            size += i64::from(pitch_or_linear_size.wrapping_mul(height) as i32);
        }
        if mip_map_count > 0 {
            // DXT1 == 0x31545844.
            let pixel_size: i64 = if pixel_format_four_cc == 0x3154_5844 {
                8
            } else {
                16
            };
            let mut w = i64::from(width as i32);
            let mut h = i64::from(height as i32);
            // Starting at 1 because the mipmap count includes the main texture.
            // Once a level is 1x1 every further level adds the same
            // `pixel_size`, so those are added in one step instead of looping
            // over a count the file controls (GMImage.cs:421-429).
            let mut remaining = i64::from(mip_map_count) - 1;
            while remaining > 0 && !(w == 1 && h == 1) {
                w /= 2;
                h /= 2;
                if w == 0 {
                    w = 1;
                }
                if h == 0 {
                    h = 1;
                }
                size += ((w + 3) / 4) * ((h + 3) / 4) * pixel_size;
                remaining -= 1;
            }
            size += remaining * pixel_size;
        }
        // Before reading, check that the padding is as expected (:431-462).
        let padding_start = start as i64 + size;
        let padding_size = max_end as i64 - padding_start;
        let mut padding_error = false;
        if padding_size > 127 {
            padding_error = true;
        } else if padding_size > 0 {
            let p = c
                .data()
                .get(padding_start as usize..(padding_start + padding_size) as usize)
                .ok_or_else(|| parse_error("TXTR", "DDS padding runs past the file".into()))?;
            padding_error = p.iter().any(|&b| b != 0);
        }
        if padding_error {
            size += padding_size;
        }
        let size = usize::try_from(size)
            .map_err(|_| parse_error("TXTR", "DDS size is negative".into()))?;
        let data = c
            .data()
            .get(start..start + size)
            .ok_or_else(|| parse_error("TXTR", "DDS data runs past the file".into()))?
            .to_vec();
        c.seek(start + size);
        return Ok(TextureImage::Dds(data));
    }

    // Unknown: everything up to the end of the extent.
    let len = max_end.checked_sub(start).ok_or_else(|| {
        parse_error(
            "TXTR",
            "unknown-format texture starts after its extent".into(),
        )
    })?;
    c.seek(start);
    Ok(TextureImage::Unknown(c.read_bytes(len)?.to_vec()))
}

/// `GMImage.FindEndOfBZ2Search` (GMImage.cs:147-229): the exact end of the
/// BZip2 stream that ends, ignoring trailing zeros, at `end_data_position`.
fn find_end_of_bz2_search(file: &[u8], end_data_position: usize) -> Result<usize> {
    let from = end_data_position
        .checked_sub(16)
        .ok_or_else(|| parse_error("TXTR", "BZip2 stream too close to the file start".into()))?;
    let data = file
        .get(from..end_data_position)
        .ok_or_else(|| parse_error("TXTR", "BZip2 stream runs past the file".into()))?;
    let n = data.len() as isize;
    // Search for the magic bit by bit (it is not always byte-aligned).
    let mut search_start_position = n - 1;
    let mut search_start_bit_position = 0u32;
    while search_start_position >= 0 {
        let mut found = false;
        let mut bit_position = search_start_bit_position;
        let mut search_position = search_start_position;
        let mut magic_bit_position = 0u32;
        let mut magic_position = MAGIC_BZ2_FOOTER.len() as isize - 1;
        while search_position >= 0 {
            let current_bit = data[search_position as usize] & (1 << bit_position) != 0;
            let magic_current_bit =
                MAGIC_BZ2_FOOTER[magic_position as usize] & (1 << magic_bit_position) != 0;
            if current_bit != magic_current_bit {
                break;
            }
            magic_bit_position += 1;
            if magic_bit_position >= 8 {
                magic_bit_position = 0;
                magic_position -= 1;
            }
            if magic_position < 0 {
                found = true;
                break;
            }
            bit_position += 1;
            if bit_position >= 8 {
                bit_position = 0;
                search_position -= 1;
            }
        }
        if found {
            const FOOTER_BYTE_LENGTH: isize = 10;
            let mut end_of_bz2_stream = search_position + FOOTER_BYTE_LENGTH;
            if bit_position != 7 {
                // The footer started partway through a byte, so it ends partway
                // through the last byte; the unused bits are padding.
                end_of_bz2_stream += 1;
            }
            return Ok(from + end_of_bz2_stream as usize);
        }
        search_start_bit_position += 1;
        if search_start_bit_position >= 8 {
            search_start_bit_position = 0;
            search_start_position -= 1;
        }
    }
    Err(parse_error(
        "TXTR",
        "failed to find BZip2 footer magic".into(),
    ))
}

/// `GMImage.FindEndOfBZ2Stream` (GMImage.cs:234-272).
fn find_end_of_bz2_stream(file: &[u8], start: usize, max_end: usize) -> Result<usize> {
    if start >= max_end {
        return Err(parse_error(
            "TXTR",
            "BZip2 stream starts after its extent".into(),
        ));
    }
    // Read backwards from the extent's end, in up to 256-byte chunks, to find
    // the end of the non-zero data.
    const MAX_CHUNK_SIZE: usize = 256;
    let mut chunk_start = start.max(max_end.saturating_sub(MAX_CHUNK_SIZE));
    let chunk_size = max_end - chunk_start;
    loop {
        let chunk = file
            .get(chunk_start..chunk_start + chunk_size)
            .ok_or_else(|| parse_error("TXTR", "BZip2 extent runs past the file".into()))?;
        // The first non-zero byte at the end.
        if let Some(position) = chunk.iter().rposition(|&b| b != 0) {
            return find_end_of_bz2_search(file, chunk_start + position + 1);
        }
        // Move backwards to the next chunk.
        chunk_start = start.max(chunk_start.saturating_sub(MAX_CHUNK_SIZE));
        if chunk_start <= start {
            break;
        }
    }
    Err(parse_error("TXTR", "failed to find non-zero data".into()))
}

/// `UndertaleChunkTXTR.CheckFor2022_3And5` (UndertaleChunks.cs:1994-2067).
fn check_for_2022_3_and_5(cx: &ParseCx, chunk: ChunkSlice) -> Result<()> {
    let v = cx.version();
    if !v.is_at_least(2, 3, 0, 0) || v.is_at_least(2022, 3, 0, 0) {
        return Ok(());
    }
    let position_to_return = chunk.start;
    let mut c = cx.cursor_at(position_to_return);

    // Check for the 2022.3 format.
    let mut is_2022_3 = false;
    let tex_count = c.read_u32()?;
    if tex_count == 1 {
        // If no textures exist, this could false positive.
        // Jump to either padding or length, depending on the version.
        c.skip(16)?;
        if c.read_u32()? > 0 {
            // Whether it is padding or length.
            is_2022_3 = true;
        }
    } else if tex_count > 1 {
        let first_tex = c.read_u32()?;
        let second_tex = c.read_u32()?;
        if first_tex.wrapping_add(16) == second_tex {
            is_2022_3 = true;
        }
    }

    if is_2022_3 {
        set_gms2_version(cx, (2022, 3, 0, 0), None)?;
        // Also check for the 2022.5 format.
        for i in 0..tex_count {
            // Go to each texture, and then to each texture's data.
            let mut c = cx.cursor_at(position_to_return + 4 + 4 * i as usize);
            let entry = c.read_u32()? as usize + 12; // go to the texture, at an offset
            let mut c = cx.cursor_at(entry);
            let data = c.read_u32()? as usize; // go to the texture data
            let mut c = cx.cursor_at(data);
            let header = c.read_bytes(4)?;
            if header != MAGIC_BZ2_QOI {
                // Nothing useful, check the next texture.
                continue;
            }
            c.skip(4)?; // width and height
                        // Now check the actual BZ2 headers.
            let is_2022_5 = bz2_header_is_2022_5(&mut c)?;
            if is_2022_5 {
                set_gms2_version(cx, (2022, 5, 0, 0), None)?;
            }
            // Checked one QOI+BZ2 texture. No need to check any more.
            break;
        }
    }
    Ok(())
}

/// `UndertaleChunkTXTR.CheckForGMS2_0_6` (UndertaleChunks.cs:2086-2131).
fn check_for_gms2_0_6(cx: &ParseCx, chunk: ChunkSlice) -> Result<()> {
    let v = cx.version();
    if !v.is_gms2() || v.is_at_least(2, 0, 6, 0) {
        return Ok(());
    }
    let mut no_generated_mips = false;
    let mut c = cx.cursor_at(chunk.start);
    let count = c.read_u32()?;
    if count == 0 {
        return Ok(());
    }
    if count >= 2 {
        let first_ptr = c.read_u32()?;
        let second_ptr = c.read_u32()?;
        // 2 < version < 2.2: "Scaled" + "_textureData" -> 8.
        if second_ptr.wrapping_sub(first_ptr) == 8 {
            no_generated_mips = true;
        }
    } else {
        // Go to the first texture pointer (+ the minimal texture entry size).
        let mut c = cx.cursor_at(c.read_u32()? as usize + 8);
        // A zero instead of the texture data pointer (which cannot be zero).
        if c.read_u32()? == 0 {
            no_generated_mips = true;
        }
    }
    if !no_generated_mips {
        set_gms2_version(cx, (2, 0, 6, 0), None)?;
    }
    Ok(())
}

/// The BZip2 header check of `CheckFor2022_3And5` (UndertaleChunks.cs:2038-2054):
/// 2022.5 stores the uncompressed size in front of the stream, so a stream that
/// does not start with a BZip2 block header at this position is 2022.5.
fn bz2_header_is_2022_5(c: &mut Cursor) -> Result<bool> {
    if c.read_u8()? != b'B' || c.read_u8()? != b'Z' || c.read_u8()? != b'h' {
        return Ok(true);
    }
    c.skip(1)?;
    // Digits of pi... (block header)
    let u24 = |c: &mut Cursor| -> Result<u32> {
        let b = c.read_bytes(3)?;
        Ok(u32::from(b[0]) | u32::from(b[1]) << 8 | u32::from(b[2]) << 16)
    };
    Ok(u24(c)? != 0x59_4131 || u24(c)? != 0x59_5326)
}
