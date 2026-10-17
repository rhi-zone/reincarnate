//! SHDR chunk: shaders.
//!
//! Layout: `UndertaleChunkSHDR` (UndertaleChunks.cs:888-929) over
//! `UndertaleListChunk`: one `UndertalePointerList<UndertaleShader>`
//! (UndertaleLists.cs:398-586). A shader (Models/UndertaleShader.cs:216-312,
//! :315-453) is:
//!
//! 1. name pointer; `u32` type with bit 31 set (:219-220);
//! 2. six source string pointers: GLSL ES vertex/fragment, GLSL
//!    vertex/fragment, HLSL9 vertex/fragment (:221-226);
//! 3. the HLSL11 vertex and pixel data pointers, 4 bytes each, no length
//!    (`Serialize(writer, false)`, :228-229, :514-523);
//! 4. the vertex attribute list: `u32` count, then one string pointer each
//!    (:231, `UndertaleSimpleList<VertexShaderAttribute>`);
//! 5. for bytecode > 13 (:233): `i32` version, then the PSSL vertex/pixel and
//!    Cg PSVita vertex/pixel data as pointer + length (8 bytes each), and for
//!    version >= 2 the Cg PS3 vertex/pixel data likewise (:235-246);
//! 6. the data blobs themselves, in field order, each preceded by zero padding
//!    to an 8-byte boundary (16 for Cg PS3) and only when its pointer is
//!    non-null (:258-311). The padding is relative to the absolute file offset.
//!
//! Blobs without a stored length (HLSL11) extend to the next blob's pointer or,
//! if the next slot is null, to the end of the entry (:347-372): so their bytes
//! include any alignment padding that follows them. The entry end is the next
//! non-null pointer of the list, or the end of the chunk
//! (`UndertaleChunkSHDR.UnserializeChunk`, UndertaleChunks.cs:892-928).

use crate::chunk::{ChunkData, ChunkSlice};
use crate::chunks::tpag::{
    checked_count, expect_object_at, expect_zero_tail, note_null_pointers, parse_error,
    read_pointer_list, skip_alignment,
};
use crate::context::ParseCx;
use crate::cursor::Cursor;
use crate::error::{Error, Result};
use crate::string_table::StringRef;
use crate::writer::{ChunkWriter, Slots};

/// `ShaderType` (Models/UndertaleShader.cs:471-504).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ShaderType {
    /// Shader uses GLSL ES.
    GlslEs = 1,
    /// Shader uses GLSL.
    Glsl = 2,
    /// Shader uses HLSL9.
    Hlsl9 = 3,
    /// Shader uses HLSL11.
    Hlsl11 = 4,
    /// Shader uses PSSL (PS4).
    Pssl = 5,
    /// Shader uses Cg for the PSVita.
    CgPsVita = 6,
    /// Shader uses Cg for the PS3.
    CgPs3 = 7,
}

impl ShaderType {
    fn from_u32(v: u32) -> Result<Self> {
        Ok(match v {
            1 => Self::GlslEs,
            2 => Self::Glsl,
            3 => Self::Hlsl9,
            4 => Self::Hlsl11,
            5 => Self::Pssl,
            6 => Self::CgPsVita,
            7 => Self::CgPs3,
            v => {
                return Err(parse_error(
                    "SHDR",
                    format!("unknown shader type {v} (UndertaleShader.cs:471-504)"),
                ))
            }
        })
    }
}

/// A shader entry (`UndertaleShader`).
///
/// The raw data fields are `None` for a null pointer. HLSL11 data has no stored
/// length and so includes any padding up to the next blob or the end of the
/// entry (UndertaleShader.cs:347-372); the other blobs have exactly their
/// stored length.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShdrEntry {
    /// `Name` (e.g. "shd_Edge").
    pub name: StringRef,
    /// `Type`, stored with bit 31 set (UndertaleShader.cs:219, :318).
    pub shader_type: ShaderType,
    /// `GLSL_ES_Vertex`.
    pub glsl_es_vertex: StringRef,
    /// `GLSL_ES_Fragment`.
    pub glsl_es_fragment: StringRef,
    /// `GLSL_Vertex`.
    pub glsl_vertex: StringRef,
    /// `GLSL_Fragment`.
    pub glsl_fragment: StringRef,
    /// `HLSL9_Vertex`.
    pub hlsl9_vertex: StringRef,
    /// `HLSL9_Fragment`.
    pub hlsl9_fragment: StringRef,
    /// `VertexShaderAttributes`: attribute names.
    pub vertex_attributes: Vec<StringRef>,
    /// `Version` of the shader entry (default 2, :96).
    pub version: i32,
    /// `HLSL11_VertexData`.
    pub hlsl11_vertex: Option<Vec<u8>>,
    /// `HLSL11_PixelData`.
    pub hlsl11_pixel: Option<Vec<u8>>,
    /// `PSSL_VertexData`.
    pub pssl_vertex: Option<Vec<u8>>,
    /// `PSSL_PixelData`.
    pub pssl_pixel: Option<Vec<u8>>,
    /// `Cg_PSVita_VertexData`.
    pub cg_psvita_vertex: Option<Vec<u8>>,
    /// `Cg_PSVita_PixelData`.
    pub cg_psvita_pixel: Option<Vec<u8>>,
    /// `Cg_PS3_VertexData`; only present in the layout when `version >= 2`.
    pub cg_ps3_vertex: Option<Vec<u8>>,
    /// `Cg_PS3_PixelData`; only present in the layout when `version >= 2`.
    pub cg_ps3_pixel: Option<Vec<u8>>,
}

/// Parsed SHDR chunk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shdr {
    /// One slot per shader id. A slot is `None` when its pointer-list entry is
    /// null (an object removed by GameMaker's asset compiler); slots keep their
    /// position so indices stay valid shader ids.
    pub shaders: Vec<Option<ShdrEntry>>,
}

/// Descriptor of one raw-data slot in the entry header.
struct BlobSlot {
    what: &'static str,
    /// Pointer from the header (0 = null).
    pointer: u32,
    /// Length from the header; `None` for HLSL11, which stores none.
    recorded: Option<u32>,
    /// Alignment mask + 1 applied before the data (UndertaleShader.cs:260, :301).
    align: usize,
}

fn read_blob_slot(
    c: &mut Cursor,
    what: &'static str,
    has_length: bool,
    align: usize,
) -> Result<BlobSlot> {
    let pointer = c.read_u32()?;
    let recorded = if has_length {
        Some(c.read_u32()?)
    } else {
        None
    };
    Ok(BlobSlot {
        what,
        pointer,
        recorded,
        align,
    })
}

/// `UndertaleRawShaderData.ReadData` (UndertaleShader.cs:550-576), plus the
/// refusal of the one case UndertaleModTool cannot write back unchanged.
fn read_blob(c: &mut Cursor, slot: &BlobSlot, next: usize, is_last: bool) -> Result<Vec<u8>> {
    skip_alignment(c, slot.align, "SHDR")?;
    if c.position() != slot.pointer as usize {
        return Err(parse_error(
            "SHDR",
            format!(
                "{} data is at {:#x} but its pointer says {:#x}",
                slot.what,
                c.position(),
                slot.pointer
            ),
        ));
    }
    let at = c.position();
    let mut length = next.checked_sub(at).ok_or_else(|| {
        parse_error(
            "SHDR",
            format!(
                "{} data at {at:#x} lies after the next data/entry end {next:#x}",
                slot.what
            ),
        )
    })?;
    let recorded = slot.recorded.unwrap_or(0) as usize;
    if recorded != 0 {
        if recorded > length {
            return Err(parse_error(
                "SHDR",
                format!(
                    "{}: stored length {recorded} exceeds the {length} bytes available",
                    slot.what
                ),
            ));
        } else if recorded < length {
            let end = at + length;
            // "Normal for the last element due to chunk padding" / "for 8-byte
            // alignment to occur on all elements prior to the last one"
            // (UndertaleShader.cs:554-566).
            if (is_last && end.is_multiple_of(16)) || (!is_last && end.is_multiple_of(8)) {
                length = recorded;
            } else {
                return Err(parse_error(
                    "SHDR",
                    format!("{}: stored length {recorded} but {length} bytes before the next data, not padding-shaped", slot.what),
                ));
            }
        }
    }
    if slot.recorded.is_some() && length != recorded {
        // `Serialize` writes `Data.Length` as the length
        // (UndertaleShader.cs:522); a different stored length (here 0 with a
        // non-null pointer) cannot be reproduced.
        return Err(Error::Unsupported {
            chunk: "SHDR",
            message: format!(
                "{} has a non-null pointer but stored length {recorded}; UndertaleModTool \
                 rewrites the length as the data length ({length}) and so cannot reproduce \
                 these bytes (UndertaleShader.cs:522, :550-576)",
                slot.what
            ),
        });
    }
    Ok(c.read_bytes(length)?.to_vec())
}

fn read_entry(cx: &ParseCx, c: &mut Cursor, entry_end: usize) -> Result<ShdrEntry> {
    let bytecode = cx.version().bytecode.0;
    if bytecode <= 13 {
        return Err(Error::Unsupported {
            chunk: "SHDR",
            message: "bytecode <= 13 shaders have no PSSL/Cg fields (UndertaleShader.cs:248-256); \
                      no corpus or fixture establishes that layout for this crate"
                .into(),
        });
    }
    let name = cx.string(c.read_u32()?)?;
    let raw_type = c.read_u32()?;
    if raw_type & 0x8000_0000 == 0 {
        return Err(parse_error(
            "SHDR",
            format!(
                "shader type word {raw_type:#x} lacks bit 31, which UndertaleModTool always \
                 writes (UndertaleShader.cs:219)"
            ),
        ));
    }
    let shader_type = ShaderType::from_u32(raw_type & 0x7FFF_FFFF)?;
    let glsl_es_vertex = cx.string(c.read_u32()?)?;
    let glsl_es_fragment = cx.string(c.read_u32()?)?;
    let glsl_vertex = cx.string(c.read_u32()?)?;
    let glsl_fragment = cx.string(c.read_u32()?)?;
    let hlsl9_vertex = cx.string(c.read_u32()?)?;
    let hlsl9_fragment = cx.string(c.read_u32()?)?;
    let hlsl11_vertex_slot = read_blob_slot(c, "HLSL11 vertex", false, 8)?;
    let hlsl11_pixel_slot = read_blob_slot(c, "HLSL11 pixel", false, 8)?;
    let attr_count = checked_count(cx, c.read_u32()?, 4, "SHDR")?;
    let mut vertex_attributes = Vec::with_capacity(attr_count);
    for _ in 0..attr_count {
        vertex_attributes.push(cx.string(c.read_u32()?)?);
    }
    let version = c.read_i32()?;
    let mut slots = vec![
        hlsl11_vertex_slot,
        hlsl11_pixel_slot,
        read_blob_slot(c, "PSSL vertex", true, 8)?,
        read_blob_slot(c, "PSSL pixel", true, 8)?,
        read_blob_slot(c, "Cg PSVita vertex", true, 8)?,
        read_blob_slot(c, "Cg PSVita pixel", true, 8)?,
    ];
    if version >= 2 {
        slots.push(read_blob_slot(c, "Cg PS3 vertex", true, 16)?);
        slots.push(read_blob_slot(c, "Cg PS3 pixel", true, 16)?);
    }
    // The data, in slot order. The end of a blob is the next slot's pointer or,
    // if that slot is null (or there is none), the entry end
    // (UndertaleShader.cs:347-452).
    let mut data: Vec<Option<Vec<u8>>> = Vec::with_capacity(8);
    for k in 0..slots.len() {
        if slots[k].pointer == 0 {
            data.push(None);
            continue;
        }
        let following = slots.get(k + 1).filter(|s| s.pointer != 0);
        let next = following.map_or(entry_end, |s| s.pointer as usize);
        let is_last = following.is_none();
        data.push(Some(read_blob(c, &slots[k], next, is_last)?));
    }
    data.resize(8, None);
    let mut data = data.into_iter();
    let mut take = || data.next().expect("eight slots");
    Ok(ShdrEntry {
        name,
        shader_type,
        glsl_es_vertex,
        glsl_es_fragment,
        glsl_vertex,
        glsl_fragment,
        hlsl9_vertex,
        hlsl9_fragment,
        vertex_attributes,
        version,
        hlsl11_vertex: take(),
        hlsl11_pixel: take(),
        pssl_vertex: take(),
        pssl_pixel: take(),
        cg_psvita_vertex: take(),
        cg_psvita_pixel: take(),
        cg_ps3_vertex: take(),
        cg_ps3_pixel: take(),
    })
}

impl ChunkData for Shdr {
    const MAGIC: [u8; 4] = *b"SHDR";

    fn parse(cx: &ParseCx, chunk: ChunkSlice) -> Result<Self> {
        let mut c = cx.cursor_at(chunk.start);
        let pointers = read_pointer_list(cx, &mut c)?;
        let present: Vec<u32> = pointers.iter().flatten().copied().collect();
        let mut shaders = Vec::with_capacity(pointers.len());
        let mut k = 0;
        for (i, ptr) in pointers.iter().enumerate() {
            let Some(ptr) = *ptr else {
                shaders.push(None);
                continue;
            };
            expect_object_at(&c, ptr, "SHDR", i)?;
            // `objectLocations[i + 1]`, the last being the chunk end
            // (UndertaleChunks.cs:912).
            let entry_end = present.get(k + 1).map_or(chunk.end, |&p| p as usize);
            k += 1;
            shaders.push(Some(read_entry(cx, &mut c, entry_end)?));
        }
        expect_zero_tail(cx, &c, chunk, "SHDR")?;
        Ok(Self { shaders })
    }

    fn serialize(&self, w: &mut ChunkWriter) -> Result<()> {
        let bytecode = w.version().bytecode.0;
        w.write_pointer_list(self.shaders.len(), |w, i| {
            let Some(s) = &self.shaders[i] else {
                return Ok(false);
            };
            write_entry(w, s, bytecode)?;
            Ok(true)
        })
    }

    fn detect_version(cx: &ParseCx, chunk: ChunkSlice) -> Result<()> {
        // SHDR has no layout probe; only the pointer list's null rule applies
        // (UndertaleLists.cs:600-612).
        let mut c = cx.cursor_at(chunk.start);
        note_null_pointers(cx, &read_pointer_list(cx, &mut c)?)
    }
}

fn write_entry(w: &mut ChunkWriter, s: &ShdrEntry, bytecode: u8) -> Result<()> {
    if bytecode <= 13 {
        return Err(Error::Unsupported {
            chunk: "SHDR",
            message: "bytecode <= 13 shaders are not supported (UndertaleShader.cs:248-256)".into(),
        });
    }
    if s.version < 2 && (s.cg_ps3_vertex.is_some() || s.cg_ps3_pixel.is_some()) {
        return Err(parse_error(
            "SHDR",
            "Cg PS3 data exists only in entries of version >= 2 (UndertaleShader.cs:242-246)"
                .into(),
        ));
    }
    w.write_string(s.name);
    w.write_u32(s.shader_type as u32 | 0x8000_0000);
    w.write_string(s.glsl_es_vertex);
    w.write_string(s.glsl_es_fragment);
    w.write_string(s.glsl_vertex);
    w.write_string(s.glsl_fragment);
    w.write_string(s.hlsl9_vertex);
    w.write_string(s.hlsl9_fragment);
    let mut pointer_slots: Vec<Slots> = Vec::with_capacity(8);
    pointer_slots.push(w.reserve_slots(1));
    pointer_slots.push(w.reserve_slots(1));
    let attr_count = u32::try_from(s.vertex_attributes.len())
        .map_err(|_| parse_error("SHDR", "attribute count does not fit in u32".into()))?;
    w.write_u32(attr_count);
    for &a in &s.vertex_attributes {
        w.write_string(a);
    }
    w.write_i32(s.version);
    let with_length: [&Option<Vec<u8>>; 4] = [
        &s.pssl_vertex,
        &s.pssl_pixel,
        &s.cg_psvita_vertex,
        &s.cg_psvita_pixel,
    ];
    let mut write_length_slot =
        |w: &mut ChunkWriter, d: &Option<Vec<u8>>| -> Result<()> {
            pointer_slots.push(w.reserve_slots(1));
            let len = d.as_ref().map_or(0, Vec::len);
            w.write_u32(u32::try_from(len).map_err(|_| {
                parse_error("SHDR", "shader data length does not fit in u32".into())
            })?);
            Ok(())
        };
    for d in with_length {
        write_length_slot(w, d)?;
    }
    if s.version >= 2 {
        write_length_slot(w, &s.cg_ps3_vertex)?;
        write_length_slot(w, &s.cg_ps3_pixel)?;
    }
    let blobs: [(&Option<Vec<u8>>, usize); 8] = [
        (&s.hlsl11_vertex, 8),
        (&s.hlsl11_pixel, 8),
        (&s.pssl_vertex, 8),
        (&s.pssl_pixel, 8),
        (&s.cg_psvita_vertex, 8),
        (&s.cg_psvita_pixel, 8),
        (&s.cg_ps3_vertex, 16),
        (&s.cg_ps3_pixel, 16),
    ];
    for (k, (data, align)) in blobs.iter().enumerate() {
        let Some(data) = data else { continue };
        let Some(&slot) = pointer_slots.get(k) else {
            // Only the Cg PS3 slots can be missing; refused above.
            return Err(parse_error("SHDR", "data without a header slot".into()));
        };
        w.align(*align);
        w.patch_slot_here(slot, 0)?;
        w.write_bytes(data);
    }
    Ok(())
}
