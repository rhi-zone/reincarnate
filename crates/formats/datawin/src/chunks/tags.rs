//! TAGS chunk: asset tags (GameMaker Studio 2.3+).
//!
//! Layout: `UndertaleChunkTAGS : UndertaleSingleChunk<UndertaleTags>`
//! (`UndertaleChunks.cs:2537-2586`): zero padding to a 4-byte boundary, the
//! version word 1, then `UndertaleTags.Serialize` / `Unserialize`
//! (`Models/UndertaleTags.cs:44-62`): a string list of all tags, then a pointer
//! list of per-asset tag lists.

use crate::chunk::{ChunkData, ChunkSlice};
use crate::chunks::dafl::{chunk_cursor, expect_object_at, expect_padding};
use crate::chunks::gen8::note_removed_object;
use crate::context::ParseCx;
use crate::cursor::Cursor;
use crate::error::{Error, Result};
use crate::string_table::StringRef;
use crate::writer::ChunkWriter;

/// The tags of one asset (`UndertaleTags.TempAssetTags`,
/// `Models/UndertaleTags.cs:84-116`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssetTags {
    /// The asset's tag id (`ID`, `UndertaleTags.cs:86`): the resource type in the
    /// top byte and the asset index below it (`GetAssetTagID`, `:19-52`).
    pub id: i32,
    /// The asset's tags (`Tags`, `UndertaleTags.cs:87`): a string list.
    pub tags: Vec<StringRef>,
}

/// Parsed TAGS chunk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tags {
    /// `Tags` (`UndertaleTags.cs:13`): every tag in the project.
    pub tags: Vec<StringRef>,
    /// `AssetTags` (`UndertaleTags.cs:14`): the tags of each tagged asset, in
    /// file order. UndertaleModTool keys them by id, so an id occurs once.
    pub asset_tags: Vec<AssetTags>,
}

fn require_gms2(is_gms2: bool) -> Result<()> {
    if is_gms2 {
        return Ok(());
    }
    Err(Error::Unsupported {
        chunk: "TAGS",
        message: "UndertaleModTool refuses a TAGS chunk in a file that is not GameMaker 2 \
                  (UndertaleChunks.cs:2543-2544, :2556-2557)"
            .into(),
    })
}

/// Skip the zero padding to a 4-byte boundary and check the version word
/// (`UndertaleChunks.cs:2559-2565`).
fn read_header(c: &mut Cursor) -> Result<()> {
    while !c.position().is_multiple_of(4) {
        if c.read_u8()? != 0 {
            return Err(Error::Parse {
                context: "TAGS",
                message: "non-zero padding byte (\"Padding error!\", UndertaleChunks.cs:2562)"
                    .into(),
            });
        }
    }
    let version = c.read_u32()?;
    if version != 1 {
        return Err(Error::Parse {
            context: "TAGS",
            message: format!("version {version}, expected 1 (UndertaleChunks.cs:2564)"),
        });
    }
    Ok(())
}

/// A simple string list (`UndertaleSimpleListString`, `UndertaleLists.cs:208-262`):
/// `count`, then one string pointer each.
fn read_string_list(cx: &ParseCx, c: &mut Cursor) -> Result<Vec<StringRef>> {
    let count = c.read_u32()?;
    let mut out = Vec::new();
    for _ in 0..count {
        out.push(cx.string(c.read_u32()?)?);
    }
    Ok(out)
}

fn write_string_list(w: &mut ChunkWriter, list: &[StringRef]) -> Result<()> {
    let count = u32::try_from(list.len()).map_err(|_| Error::Parse {
        context: "TAGS",
        message: "string list length does not fit in u32".into(),
    })?;
    w.write_u32(count);
    for &s in list {
        w.write_string(s);
    }
    Ok(())
}

impl ChunkData for Tags {
    const MAGIC: [u8; 4] = *b"TAGS";

    fn parse(cx: &ParseCx, chunk: ChunkSlice) -> Result<Self> {
        require_gms2(cx.version().is_gms2())?;
        let mut c = chunk_cursor(cx, chunk)?;
        read_header(&mut c)?;
        let tags = read_string_list(cx, &mut c)?;
        let pointers = c.read_nullable_pointer_list()?;
        let mut asset_tags: Vec<AssetTags> = Vec::new();
        for ptr in pointers {
            let Some(ptr) = ptr else {
                return Err(Error::Unsupported {
                    chunk: "TAGS",
                    message: "null entry in the asset tag list: UndertaleModTool reads it as a \
                              removed object and then dereferences it (UndertaleTags.cs:54-62)"
                        .into(),
                });
            };
            expect_object_at(&c, ptr, "TAGS", "asset tags")?;
            let id = c.read_i32()?;
            let tags = read_string_list(cx, &mut c)?;
            if asset_tags.iter().any(|a| a.id == id) {
                return Err(Error::Unsupported {
                    chunk: "TAGS",
                    message: format!(
                        "asset tag id {id:#x} occurs twice: UndertaleModTool keeps the tags in \
                         a dictionary by id and would drop one (UndertaleTags.cs:54-62)"
                    ),
                });
            }
            asset_tags.push(AssetTags { id, tags });
        }
        expect_padding(cx, &c, chunk, "TAGS")?;
        Ok(Self { tags, asset_tags })
    }

    fn serialize(&self, w: &mut ChunkWriter) -> Result<()> {
        require_gms2(w.version().is_gms2())?;
        w.align(4);
        w.write_u32(1);
        write_string_list(w, &self.tags)?;
        w.write_pointer_list(self.asset_tags.len(), |w, i| {
            let a = &self.asset_tags[i];
            w.write_i32(a.id);
            write_string_list(w, &a.tags)?;
            Ok(true)
        })
    }

    /// The null-slot probe of the asset tag pointer list
    /// (`UndertaleTags.UnserializeChildObjectCount`, `UndertaleTags.cs:65-74`;
    /// `UndertaleLists.cs:601-619`), run in the object-counting pass after the
    /// header checks of `UndertaleChunkTAGS.UnserializeObjectCount`.
    fn detect_version(cx: &ParseCx, chunk: ChunkSlice) -> Result<()> {
        require_gms2(cx.version().is_gms2())?;
        let mut c = chunk_cursor(cx, chunk)?;
        read_header(&mut c)?;
        let tag_count = c.read_u32()?;
        c.skip(4 * tag_count as usize)?;
        if c.read_nullable_pointer_list()?.iter().any(Option::is_none) {
            note_removed_object(cx);
        }
        Ok(())
    }
}
