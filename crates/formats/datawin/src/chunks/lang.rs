//! LANG chunk: localisation tables.
//!
//! Layout: `UndertaleChunkLANG : UndertaleSingleChunk<UndertaleLanguage>`
//! (`UndertaleChunks.cs:227-235`), the object being `UndertaleLanguage.Serialize` /
//! `Unserialize` (`Models/UndertaleGeneralInfo.cs:1106-1124`, `:1126-1146`):
//! three `u32`s (`Unknown1`, the language count, the entry count), the entry
//! identifier strings, then per language its name, region and one string per
//! entry identifier (`LanguageData`, `:1159-1206`).

use crate::chunk::{ChunkData, ChunkSlice};
use crate::chunks::dafl::{chunk_cursor, expect_padding};
use crate::context::ParseCx;
use crate::error::{Error, Result};
use crate::string_table::StringRef;
use crate::writer::ChunkWriter;

/// One language (`UndertaleLanguage.LanguageData`,
/// `UndertaleGeneralInfo.cs:1159-1206`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Language {
    /// `Name` (`UndertaleGeneralInfo.cs:1161`).
    pub name: StringRef,
    /// `Region` (`UndertaleGeneralInfo.cs:1162`).
    pub region: StringRef,
    /// `Entries` (`UndertaleGeneralInfo.cs:1163`): one string per entry
    /// identifier of the chunk, in the same order. Its length is
    /// [`Lang::entry_ids`]'s.
    pub entries: Vec<StringRef>,
}

/// Parsed LANG chunk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lang {
    /// `Unknown1` (`UndertaleGeneralInfo.cs:1098`); UndertaleModTool does not know
    /// what it is either.
    pub unknown1: u32,
    /// `EntryIDs` (`UndertaleGeneralInfo.cs:1102`). The entry count is its length.
    pub entry_ids: Vec<StringRef>,
    /// `Languages` (`UndertaleGeneralInfo.cs:1103`). The language count is its length.
    pub languages: Vec<Language>,
}

impl ChunkData for Lang {
    const MAGIC: [u8; 4] = *b"LANG";

    fn parse(cx: &ParseCx, chunk: ChunkSlice) -> Result<Self> {
        let mut c = chunk_cursor(cx, chunk)?;
        let unknown1 = c.read_u32()?;
        let language_count = c.read_u32()?;
        let entry_count = c.read_u32()?;
        let mut entry_ids = Vec::new();
        for _ in 0..entry_count {
            entry_ids.push(cx.string(c.read_u32()?)?);
        }
        let mut languages = Vec::new();
        for _ in 0..language_count {
            let name = cx.string(c.read_u32()?)?;
            let region = cx.string(c.read_u32()?)?;
            let mut entries = Vec::new();
            for _ in 0..entry_count {
                entries.push(cx.string(c.read_u32()?)?);
            }
            languages.push(Language {
                name,
                region,
                entries,
            });
        }
        expect_padding(cx, &c, chunk, "LANG")?;
        Ok(Self {
            unknown1,
            entry_ids,
            languages,
        })
    }

    fn serialize(&self, w: &mut ChunkWriter) -> Result<()> {
        let too_many = |what: &str| Error::Parse {
            context: "LANG",
            message: format!("{what} count does not fit in u32"),
        };
        w.write_u32(self.unknown1);
        w.write_u32(u32::try_from(self.languages.len()).map_err(|_| too_many("language"))?);
        w.write_u32(u32::try_from(self.entry_ids.len()).map_err(|_| too_many("entry"))?);
        for &id in &self.entry_ids {
            w.write_string(id);
        }
        for (i, l) in self.languages.iter().enumerate() {
            if l.entries.len() != self.entry_ids.len() {
                return Err(Error::Parse {
                    context: "LANG",
                    message: format!(
                        "language {i} has {} entries but the chunk has {} entry identifiers \
                         (LanguageData.Unserialize reads one per identifier, \
                         UndertaleGeneralInfo.cs:1185-1194)",
                        l.entries.len(),
                        self.entry_ids.len()
                    ),
                });
            }
            w.write_string(l.name);
            w.write_string(l.region);
            for &e in &l.entries {
                w.write_string(e);
            }
        }
        Ok(())
    }
}
