//! TGIN chunk. Scaffold: replaced wholesale by the typed implementation.

/// Parsed TGIN chunk.
#[derive(Debug)]
pub struct Tgin;

// Scaffold: replaced wholesale by the typed implementation of this chunk.
impl crate::chunk::ChunkData for Tgin {
    const MAGIC: [u8; 4] = *b"TGIN";

    fn parse(
        _cx: &crate::context::ParseCx,
        _chunk: crate::chunk::ChunkSlice,
    ) -> crate::error::Result<Self> {
        Err(crate::error::Error::Unsupported {
            chunk: "TGIN",
            message: "typed parser not implemented yet".into(),
        })
    }

    fn serialize(&self, _w: &mut crate::writer::ChunkWriter) -> crate::error::Result<()> {
        Err(crate::error::Error::Unsupported {
            chunk: "TGIN",
            message: "typed serializer not implemented yet".into(),
        })
    }
}
