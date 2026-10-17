use crate::cursor::Cursor;
use crate::error::{Error, Result};
use crate::string_table::StringRef;
use crate::version::BytecodeVersion;

/// The `kind` word seen on every shader in every corpus data.win.
const VERIFIED_KIND: u32 = 0x8000_0001;

/// A shader entry in the SHDR chunk.
///
/// Each source field is a reference to a string in STRG. The layout (name,
/// kind, then six source strings in this order) is verified against real
/// bytes for BC15 (VA-11 Hall-A, Risk of Rain) and BC17 (Dead Estate, Schism,
/// MINDWAVE, Max Manos 2, Nubby's, Just Hit The Button).
#[derive(Debug)]
pub struct ShdrEntry {
    /// Reference to the shader name string (e.g. "shd_Edge").
    pub name: StringRef,
    /// Raw kind word. Always `0x80000001` in every verified corpus; parsing
    /// any other value is an error because the layout is then unverified.
    pub kind: u32,
    /// GLSL ES vertex shader source.
    pub glsl_es_vertex: StringRef,
    /// GLSL ES fragment shader source.
    pub glsl_es_fragment: StringRef,
    /// GLSL (desktop, `#version 120`) vertex shader source.
    pub glsl_vertex: StringRef,
    /// GLSL (desktop, `#version 120`) fragment shader source.
    pub glsl_fragment: StringRef,
    /// HLSL9 vertex shader source.
    pub hlsl9_vertex: StringRef,
    /// HLSL9 fragment shader source.
    pub hlsl9_fragment: StringRef,
}

/// Parsed SHDR chunk.
#[derive(Debug)]
pub struct Shdr {
    /// One slot per shader id. A slot is `None` when its pointer-list entry
    /// is null (a shader with no data, e.g. stripped from the build); slots
    /// keep their position so indices stay valid shader ids.
    pub shaders: Vec<Option<ShdrEntry>>,
}

impl Shdr {
    /// Parse the SHDR chunk.
    ///
    /// Entry layout is only verified for bytecode versions 15 and 17; a chunk
    /// with entries under any other version is an error.
    pub fn parse(chunk_data: &[u8], data: &[u8], version: BytecodeVersion) -> Result<Self> {
        let mut c = Cursor::new(chunk_data);
        let pointers = c.read_nullable_pointer_list()?;

        let mut shaders = Vec::with_capacity(pointers.len());
        for ptr in pointers {
            let Some(ptr) = ptr else {
                shaders.push(None);
                continue;
            };
            if version != BytecodeVersion::V15 && version != BytecodeVersion::V17 {
                return Err(Error::Parse {
                    context: "SHDR",
                    message: format!(
                        "shader entry layout is unverified for bytecode version {version}"
                    ),
                });
            }
            let mut ec = Cursor::new(data);
            ec.seek(ptr as usize);
            let name = StringRef(ec.read_u32()?);
            let kind = ec.read_u32()?;
            if kind != VERIFIED_KIND {
                return Err(Error::Parse {
                    context: "SHDR",
                    message: format!(
                        "shader entry at {ptr:#x} has kind {kind:#x}; only {VERIFIED_KIND:#x} has a verified layout"
                    ),
                });
            }
            // Words after the six sources (HLSL11 data offsets, vertex
            // attribute names, ...) are not read.
            shaders.push(Some(ShdrEntry {
                name,
                kind,
                glsl_es_vertex: StringRef(ec.read_u32()?),
                glsl_es_fragment: StringRef(ec.read_u32()?),
                glsl_vertex: StringRef(ec.read_u32()?),
                glsl_fragment: StringRef(ec.read_u32()?),
                hlsl9_vertex: StringRef(ec.read_u32()?),
                hlsl9_fragment: StringRef(ec.read_u32()?),
            }));
        }

        Ok(Self { shaders })
    }
}

// Scaffold: replaced wholesale by the typed implementation of this chunk.
impl crate::chunk::ChunkData for Shdr {
    const MAGIC: [u8; 4] = *b"SHDR";

    fn parse(
        _cx: &crate::context::ParseCx,
        _chunk: crate::chunk::ChunkSlice,
    ) -> crate::error::Result<Self> {
        Err(crate::error::Error::Unsupported {
            chunk: "SHDR",
            message: "typed parser not implemented yet".into(),
        })
    }

    fn serialize(&self, _w: &mut crate::writer::ChunkWriter) -> crate::error::Result<()> {
        Err(crate::error::Error::Unsupported {
            chunk: "SHDR",
            message: "typed serializer not implemented yet".into(),
        })
    }
}
