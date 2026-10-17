//! UILR chunk. Scaffold: replaced wholesale by the typed implementation.

/// Parsed UILR chunk.
#[derive(Debug)]
pub struct Uilr;

// Scaffold: replaced wholesale by the typed implementation of this chunk.
impl crate::chunk::ChunkData for Uilr {
    const MAGIC: [u8; 4] = *b"UILR";

    fn parse(
        _cx: &crate::context::ParseCx,
        _chunk: crate::chunk::ChunkSlice,
    ) -> crate::error::Result<Self> {
        Err(crate::error::Error::Unsupported {
            chunk: "UILR",
            message: "typed parser not implemented yet".into(),
        })
    }

    fn serialize(&self, _w: &mut crate::writer::ChunkWriter) -> crate::error::Result<()> {
        Err(crate::error::Error::Unsupported {
            chunk: "UILR",
            message: "typed serializer not implemented yet".into(),
        })
    }
}
