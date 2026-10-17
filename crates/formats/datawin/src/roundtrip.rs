//! Round-trip verification: parse a chunk, serialize it, compare with the
//! original bytes.

use crate::chunk::{ChunkData, ChunkSlice};
use crate::datawin::DataWin;
use crate::error::{Error, Result};
use crate::writer::{ChunkWriter, Target};

/// Result of a successful per-chunk round trip.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChunkRoundTrip {
    pub magic: [u8; 4],
    /// Bytes in the original chunk content.
    pub original_len: usize,
    /// Bytes the serializer produced.
    pub serialized_len: usize,
}

/// Parse chunk `T` of `dw`, serialize it at the chunk's original position,
/// resolve cross-chunk pointers against the original file's own tables, and
/// require the result to equal the original content, allowing only trailing
/// zero bytes (the inter-chunk alignment padding that belongs to the chunk's
/// size field, `UndertaleChunkTypes.cs:31-47`). Returns `Ok(None)` when the
/// file has no chunk `T`.
///
/// Checking one chunk against the original file's tables keeps this test
/// independent of how other chunks serialize; the whole-file check is
/// [`crate::form::Form`]'s.
pub fn check_chunk_roundtrip<T: ChunkData + 'static>(
    dw: &DataWin,
) -> Result<Option<ChunkRoundTrip>> {
    let Some(entry) = dw.index().find(&T::MAGIC) else {
        return Ok(None);
    };
    let value = dw.require::<T>()?;
    let cx = dw.cx()?;
    let slice = ChunkSlice {
        start: entry.data_offset(),
        end: entry.data_offset() + entry.size,
    };
    let original = &dw.data()[slice.start..slice.end];
    let mut w = ChunkWriter::new(T::MAGIC, slice.start, dw.version()?);
    value.serialize(&mut w)?;
    let out = w.finish();
    let mut bytes = out.bytes;
    for r in &out.relocs {
        let addr = match r.target {
            Target::String(s) => cx.string_address(s)?,
            Target::Object { chunk, index } => cx.object_address(&chunk, index)?,
            Target::Blob {
                chunk,
                index,
                offset,
                addend,
            } => cx
                .blob_address(&chunk, index, offset)?
                .checked_add(addend)
                .ok_or_else(|| Error::Parse {
                    context: "round trip",
                    message: format!("{:?} overflows u32", r.target),
                })?,
        };
        bytes
            .get_mut(r.at..r.at + 4)
            .ok_or_else(|| Error::Parse {
                context: "round trip",
                message: format!("relocation at {} outside the serialized chunk", r.at),
            })?
            .copy_from_slice(&addr.to_le_bytes());
    }
    let name = String::from_utf8_lossy(&T::MAGIC).into_owned();
    let common = bytes.len().min(original.len());
    if let Some(i) = (0..common).find(|&i| bytes[i] != original[i]) {
        return Err(Error::Parse {
            context: "round trip",
            message: format!(
                "{name}: first difference at chunk offset {i:#x} (file offset {:#x}): \
                 original {:#04x}, serialized {:#04x}; lengths original {} serialized {}",
                slice.start + i,
                original[i],
                bytes[i],
                original.len(),
                bytes.len()
            ),
        });
    }
    if bytes.len() > original.len() {
        return Err(Error::Parse {
            context: "round trip",
            message: format!(
                "{name}: serialized {} bytes, original has only {}",
                bytes.len(),
                original.len()
            ),
        });
    }
    if let Some(i) = original[bytes.len()..].iter().position(|&b| b != 0) {
        return Err(Error::Parse {
            context: "round trip",
            message: format!(
                "{name}: original has non-zero byte {:#04x} at chunk offset {:#x} past the \
                 {} serialized bytes",
                original[bytes.len() + i],
                bytes.len() + i,
                bytes.len()
            ),
        });
    }
    Ok(Some(ChunkRoundTrip {
        magic: T::MAGIC,
        original_len: original.len(),
        serialized_len: bytes.len(),
    }))
}
