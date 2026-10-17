//! TAGS chunk: asset tags (GameMaker Studio 2.3+).
//!
//! Layout: `UndertaleChunkTAGS : UndertaleSingleChunk<UndertaleTags>`
//! (`UndertaleChunks.cs:2537-2586`): zero padding to a 4-byte boundary, the
//! version word 1, then `UndertaleTags.Serialize` / `Unserialize`
//! (`Models/UndertaleTags.cs:44-62`): a string list of all tags, then a pointer
//! list of per-asset tag lists.

use crate::chunk::{ChunkData, ChunkSlice};
use crate::context::ParseCx;
use crate::cursor::Cursor;
use crate::error::{Error, Result, Site};
use crate::layout::{expect_padding, expect_version_1, require_gms2};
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

/// Where UndertaleModTool refuses TAGS outside GameMaker 2.
const REQUIRE_GMS2: &str = "UndertaleChunks.cs:2543-2544, :2556-2557";

/// Skip the zero padding to a 4-byte boundary and check the version word
/// (`UndertaleChunks.cs:2559-2565`).
fn read_header(c: &mut Cursor) -> Result<()> {
    c.skip_zero_padding(4, "TAGS")?;
    expect_version_1(c, "TAGS", "UndertaleChunks.cs:2564")
}

impl ChunkData for Tags {
    const MAGIC: [u8; 4] = *b"TAGS";

    fn parse(cx: &ParseCx, chunk: ChunkSlice) -> Result<Self> {
        require_gms2(cx.version(), "TAGS", REQUIRE_GMS2)?;
        let mut c = cx.chunk_cursor(chunk)?;
        read_header(&mut c)?;
        let tags = cx.read_string_list(&mut c, "TAGS")?;
        let pointers = c.read_nullable_pointer_list("TAGS")?;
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
            c.expect_object_at(ptr, Site::new("TAGS", "asset tags"))?;
            let id = c.read_i32()?;
            let tags = cx.read_string_list(&mut c, "TAGS")?;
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
        require_gms2(w.version(), "TAGS", REQUIRE_GMS2)?;
        w.align(4);
        w.write_u32(1);
        w.write_string_list(&self.tags, "TAGS")?;
        w.write_pointer_list(self.asset_tags.len(), |w, i| {
            let a = &self.asset_tags[i];
            w.write_i32(a.id);
            w.write_string_list(&a.tags, "TAGS")?;
            Ok(true)
        })
    }

    /// The null-slot probe of the asset tag pointer list
    /// (`UndertaleTags.UnserializeChildObjectCount`, `UndertaleTags.cs:65-74`;
    /// `UndertaleLists.cs:601-619`), run in the object-counting pass after the
    /// header checks of `UndertaleChunkTAGS.UnserializeObjectCount`.
    fn detect_version(cx: &ParseCx, chunk: ChunkSlice) -> Result<()> {
        require_gms2(cx.version(), "TAGS", REQUIRE_GMS2)?;
        let mut c = cx.chunk_cursor(chunk)?;
        read_header(&mut c)?;
        let tag_count = c.read_count(4, "TAGS")?;
        c.skip(4 * tag_count)?;
        cx.scan_pointer_list(&mut c)?;
        Ok(())
    }
}
