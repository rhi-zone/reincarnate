use crate::cursor::Cursor;
use crate::error::Result;

/// Parsed GLOB chunk — global script IDs.
#[derive(Debug)]
pub struct Glob {
    /// Global script indices (into the CODE chunk).
    pub script_ids: Vec<u32>,
}

impl Glob {
    /// Parse the GLOB chunk.
    ///
    /// `chunk_data` is the raw chunk content (after the 8-byte header).
    pub fn parse(chunk_data: &[u8]) -> Result<Self> {
        let mut c = Cursor::new(chunk_data);
        let count = c.read_u32()? as usize;
        let mut script_ids = Vec::with_capacity(count);
        for _ in 0..count {
            script_ids.push(c.read_u32()?);
        }
        Ok(Self { script_ids })
    }
}

// Scaffold: replaced wholesale by the typed implementation of this chunk.
impl crate::chunk::ChunkData for Glob {
    const MAGIC: [u8; 4] = *b"GLOB";

    fn parse(
        _cx: &crate::context::ParseCx,
        _chunk: crate::chunk::ChunkSlice,
    ) -> crate::error::Result<Self> {
        Err(crate::error::Error::Unsupported {
            chunk: "GLOB",
            message: "typed parser not implemented yet".into(),
        })
    }

    fn serialize(&self, _w: &mut crate::writer::ChunkWriter) -> crate::error::Result<()> {
        Err(crate::error::Error::Unsupported {
            chunk: "GLOB",
            message: "typed serializer not implemented yet".into(),
        })
    }
}
