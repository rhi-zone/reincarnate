//! TMLN chunk. Scaffold: replaced wholesale by the typed implementation.

/// Parsed TMLN chunk.
#[derive(Debug)]
pub struct Tmln;

// Scaffold: replaced wholesale by the typed implementation of this chunk.
impl crate::chunk::ChunkData for Tmln {
    const MAGIC: [u8; 4] = *b"TMLN";

    fn parse(
        _cx: &crate::context::ParseCx,
        _chunk: crate::chunk::ChunkSlice,
    ) -> crate::error::Result<Self> {
        Err(crate::error::Error::Unsupported {
            chunk: "TMLN",
            message: "typed parser not implemented yet".into(),
        })
    }

    fn serialize(&self, _w: &mut crate::writer::ChunkWriter) -> crate::error::Result<()> {
        Err(crate::error::Error::Unsupported {
            chunk: "TMLN",
            message: "typed serializer not implemented yet".into(),
        })
    }
}
