//! The per-chunk round trip on every corpus. Declare it in a test file that needs it as
//! `#[path = "common/roundtrip.rs"] mod roundtrip;` next to `mod common;`.

use datawin::chunk::ChunkData;
use datawin::roundtrip::check_chunk_roundtrip;

use crate::common::each_corpus;

/// Round-trip chunk `T` on every present corpus (see
/// [`datawin::roundtrip::check_chunk_roundtrip`]). A corpus without the chunk is
/// reported as such, not counted as a pass for that chunk.
pub fn assert_chunk_roundtrip<T: ChunkData + 'static>() {
    let magic = String::from_utf8_lossy(&T::MAGIC).into_owned();
    let mut with_chunk = 0;
    each_corpus(
        &format!("{magic} round trip"),
        |_, dw| match check_chunk_roundtrip::<T>(dw) {
            Ok(Some(r)) => {
                with_chunk += 1;
                Ok(format!(
                    "byte-identical ({} bytes, {} padding)",
                    r.serialized_len,
                    r.original_len - r.serialized_len
                ))
            }
            Ok(None) => Ok("no such chunk in this file".into()),
            Err(e) => Err(e.to_string()),
        },
    );
    assert!(
        with_chunk > 0,
        "{magic}: no present corpus has this chunk; nothing was round-tripped"
    );
}
