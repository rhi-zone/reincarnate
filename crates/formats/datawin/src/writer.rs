use crate::cursor::Writer;
use crate::error::{Error, Result};
use crate::reader::ChunkIndex;

/// A chunk to be written, either from raw bytes or serialized data.
pub struct OutputChunk {
    /// 4-byte ASCII magic.
    pub magic: [u8; 4],
    /// Chunk content (without the 8-byte header).
    pub data: Vec<u8>,
}

/// Assemble a FORM file from a list of chunks.
///
/// Returns the complete file bytes including the FORM envelope, or an error if a size does not fit its u32 field.
pub fn assemble_form(chunks: &[OutputChunk]) -> Result<Vec<u8>> {
    let too_large = |what: &str| Error::Parse {
        context: "assemble_form",
        message: format!("{what} does not fit in a u32 size field"),
    };

    // Calculate total FORM content size
    let mut content_size: usize = 0;
    for c in chunks {
        content_size = content_size
            .checked_add(8)
            .and_then(|n| n.checked_add(c.data.len()))
            .ok_or_else(|| too_large("FORM content"))?;
    }
    let form_size = u32::try_from(content_size).map_err(|_| too_large("FORM content"))?;

    let mut w = Writer::with_capacity(8 + content_size);
    w.write_magic(b"FORM");
    w.write_u32(form_size);

    for chunk in chunks {
        let chunk_size = u32::try_from(chunk.data.len()).map_err(|_| too_large("chunk content"))?;
        w.write_magic(&chunk.magic);
        w.write_u32(chunk_size);
        w.write_bytes(&chunk.data);
    }

    Ok(w.into_bytes())
}

/// Extract all chunks from a parsed file as `OutputChunk`s.
///
/// This enables a raw round-trip: read → extract → assemble → identical bytes.
pub fn extract_chunks(index: &ChunkIndex, data: &[u8]) -> Result<Vec<OutputChunk>> {
    index
        .chunks()
        .iter()
        .map(|entry| {
            let start = entry.data_offset();
            let bytes = start
                .checked_add(entry.size)
                .and_then(|end| data.get(start..end))
                .ok_or(Error::UnexpectedEof {
                    offset: start,
                    need: entry.size,
                    have: data.len().saturating_sub(start),
                })?;
            Ok(OutputChunk {
                magic: entry.magic,
                data: bytes.to_vec(),
            })
        })
        .collect()
}
