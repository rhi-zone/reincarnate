//! AUDO chunk: embedded audio files.
//!
//! Layout: `UndertaleChunkAUDO` (UndertaleChunks.cs:2215-2240) over
//! `UndertaleListChunk<UndertaleEmbeddedAudio>`: an `UndertalePointerList`
//! (UndertaleLists.cs:422-490 write, 493-585 read). Each object
//! (Models/UndertaleEmbeddedAudio.cs:24-28, :38-43) is a `u32` byte length and
//! the bytes. `UndertaleEmbeddedAudio` is a `PaddedObject`: after every object
//! except the one in the last slot, zero bytes pad the absolute position to a
//! multiple of 4 (Models/UndertaleEmbeddedAudio.cs:31-35, :46-50; the rule and
//! its exception are UndertaleLists.cs:474-483, :569-579).

use crate::chunk::{ChunkData, ChunkSlice};
use crate::chunks::sond::layout;
use crate::context::ParseCx;
use crate::error::Result;
use crate::writer::ChunkWriter;

/// One embedded audio file (`UndertaleEmbeddedAudio`). UMT's `Name` field is not
/// stored in the file (UndertaleChunks.cs:2224-2230 invents "EmbeddedSound N").
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioEntry {
    /// The file's bytes (`Data`, Models/UndertaleEmbeddedAudio.cs:19-20).
    pub data: Vec<u8>,
}

/// Parsed AUDO chunk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Audo {
    /// The audio slots in pointer-list order; a SOND entry's `audio_id` indexes
    /// this list. `None` is a removed slot (zero pointer, 2024.11+).
    pub entries: Vec<Option<AudioEntry>>,
}

impl Audo {
    /// The bytes of entry `index`, if the slot exists and is present.
    pub fn audio_data(&self, index: usize) -> Option<&[u8]> {
        self.entries.get(index)?.as_ref().map(|e| e.data.as_slice())
    }
}

impl ChunkData for Audo {
    const MAGIC: [u8; 4] = *b"AUDO";

    fn parse(cx: &ParseCx, chunk: ChunkSlice) -> Result<Self> {
        let mut c = cx.cursor_at(chunk.start);
        let pointers = layout::pointer_table(&mut c, chunk, "AUDO")?;
        let count = pointers.len();
        let mut entries = Vec::with_capacity(count);
        for (j, ptr) in pointers.into_iter().enumerate() {
            let Some(p) = ptr else {
                entries.push(None);
                continue;
            };
            layout::at_pointer(&c, p, "AUDO")?;
            let len = c.read_u32()? as usize;
            layout::room(&c, chunk, len, 1, "AUDO")?;
            let data = c.read_bytes(len)?.to_vec();
            if j != count - 1 {
                layout::zero_padding(&mut c, 4, "AUDO")?;
            }
            entries.push(Some(AudioEntry { data }));
        }
        layout::finish(cx, &c, chunk, "AUDO")?;
        Ok(Self { entries })
    }

    fn serialize(&self, w: &mut ChunkWriter) -> Result<()> {
        let count = self.entries.len();
        w.write_pointer_list(count, |w, j| match &self.entries[j] {
            None => Ok(false),
            Some(e) => {
                let len = u32::try_from(e.data.len()).map_err(|_| crate::Error::Parse {
                    context: "AUDO",
                    message: "audio length does not fit in u32".into(),
                })?;
                w.write_u32(len);
                w.write_bytes(&e.data);
                if j != count - 1 {
                    w.align(4);
                }
                Ok(true)
            }
        })
    }

    /// The null-pointer scan of `UndertalePointerList.Unserialize`
    /// (UndertaleLists.cs:505-520), which raises a GMS2 file to 2024.11 on a removed
    /// slot. UMT runs it in the real pass: AUDO's `UnserializeObjectCount`
    /// (UndertaleChunks.cs:2236-2240) only reads the count and does not scan.
    fn detect_version(cx: &ParseCx, chunk: ChunkSlice) -> Result<()> {
        layout::scan_null_pointers(cx, &mut cx.cursor_at(chunk.start))?;
        Ok(())
    }
}
