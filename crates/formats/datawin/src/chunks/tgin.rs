//! TGIN chunk: texture group info (GameMaker Studio 2.2.1+).
//!
//! Layout: `UndertaleChunkTGIN` (UndertaleChunks.cs:2277-2378) over
//! `UndertaleListChunk`: `u32 version` (1, :2345 / :2355-2356), then an
//! `UndertalePointerList<UndertaleTextureGroupInfo>` (UndertaleLists.cs:398-586).
//!
//! Each entry (Models/UndertaleTextureGroupInfo.cs:123-176) is: name string
//! pointer; from 2022.9 the directory and extension string pointers and the
//! load type; then pointers to the id lists of texture pages, sprites, (unless
//! non-LTS 2023.1+) spine sprites, fonts and tilesets. The id lists
//! (`UndertaleSimpleResourcesList`, UndertaleLists.cs:691-694, a simple list of
//! `i32` resource ids) follow the entry in the same order.

use crate::chunk::{ChunkData, ChunkSlice};
use crate::chunks::tpag::{
    checked_count, expect_object_at, expect_zero_tail, note_null_pointers, parse_error,
    read_pointer_list, set_gms2_version,
};
use crate::context::ParseCx;
use crate::cursor::Cursor;
use crate::error::{Error, Result};
use crate::string_table::StringRef;
use crate::writer::ChunkWriter;

/// Where the textures of a group live (`TextureGroupLoadType`,
/// Models/UndertaleTextureGroupInfo.cs:92-108).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextureGroupLoadType {
    /// The texture data is inside the data file.
    InFile = 0,
    /// The textures of the group are in one external file.
    SeparateGroup = 1,
    /// The textures of the group are in separate external files.
    SeparateTextures = 2,
}

impl TextureGroupLoadType {
    fn from_i32(v: i32) -> Result<Self> {
        match v {
            0 => Ok(Self::InFile),
            1 => Ok(Self::SeparateGroup),
            2 => Ok(Self::SeparateTextures),
            v => Err(parse_error(
                "TGIN",
                format!(
                    "unknown texture group load type {v} (UndertaleTextureGroupInfo.cs:92-108)"
                ),
            )),
        }
    }
}

/// The on-disk location fields that exist from GameMaker 2022.9
/// (UndertaleTextureGroupInfo.cs:127-132).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TextureGroupFiles {
    /// `Directory`: directory of the texture files (:77).
    pub directory: StringRef,
    /// `Extension`: file extension of the texture files (:82).
    pub extension: StringRef,
    /// `LoadType` (:87).
    pub load_type: TextureGroupLoadType,
}

/// One texture group (`UndertaleTextureGroupInfo`).
///
/// The id lists hold resource ids into TXTR, SPRT, FONT and BGND as the format
/// stores them (`UndertaleResourceById`, UndertaleIO.cs:26-172); they are not
/// checked against the target chunks' lengths.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextureGroupInfo {
    /// `Name` (:47).
    pub name: StringRef,
    /// 2022.9+: `Directory`, `Extension`, `LoadType`; `None` before.
    pub files: Option<TextureGroupFiles>,
    /// `TexturePages`: TXTR ids (:52).
    pub texture_pages: Vec<i32>,
    /// `Sprites`: SPRT ids (:57).
    pub sprites: Vec<i32>,
    /// `SpineSprites`: SPRT ids (:62). The list exists unless the file is
    /// non-LTS 2023.1 or newer (:136, :164); `None` there.
    pub spine_sprites: Option<Vec<i32>>,
    /// `Fonts`: FONT ids (:67).
    pub fonts: Vec<i32>,
    /// `Tilesets`: BGND ids (:72).
    pub tilesets: Vec<i32>,
}

/// Parsed TGIN chunk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tgin {
    /// One slot per pointer-list entry; `None` is a null pointer (a removed
    /// object, 2024.11+; `FindAllTextureInfo` skips them,
    /// Models/UndertaleEmbeddedTexture.cs:223-230).
    pub groups: Vec<Option<TextureGroupInfo>>,
}

fn read_id_list(cx: &ParseCx, c: &mut Cursor, ptr: u32, what: &str) -> Result<Vec<i32>> {
    expect_object_at(c, ptr, "TGIN", 0).map_err(|e| match e {
        Error::Parse { context, message } => {
            parse_error(context, format!("{what} list: {message}"))
        }
        e => e,
    })?;
    let count = checked_count(cx, c.read_u32()?, 4, "TGIN")?;
    let mut ids = Vec::with_capacity(count);
    for _ in 0..count {
        let id = c.read_i32()?;
        // UndertaleResourceById.UnserializeById (UndertaleIO.cs:103-109).
        if id < -1 {
            return Err(parse_error(
                "TGIN",
                format!("invalid resource id {id} in the {what} list"),
            ));
        }
        ids.push(id);
    }
    Ok(ids)
}

fn write_id_list(w: &mut ChunkWriter, ids: &[i32]) -> Result<()> {
    let count = u32::try_from(ids.len())
        .map_err(|_| parse_error("TGIN", "id list length does not fit in u32".into()))?;
    w.write_u32(count);
    for &id in ids {
        // The reader refuses ids below -1 (UndertaleIO.cs:105-106).
        if id < -1 {
            return Err(parse_error("TGIN", format!("invalid resource id {id}")));
        }
        w.write_i32(id);
    }
    Ok(())
}

impl ChunkData for Tgin {
    const MAGIC: [u8; 4] = *b"TGIN";

    fn parse(cx: &ParseCx, chunk: ChunkSlice) -> Result<Self> {
        let v = cx.version();
        require_gms2(v.is_gms2())?;
        let mut c = cx.cursor_at(chunk.start);
        read_version(&mut c)?;
        let pointers = read_pointer_list(cx, &mut c)?;
        let has_files = v.is_at_least(2022, 9, 0, 0);
        let has_spine = !v.is_non_lts_at_least(2023, 1, 0, 0);
        let mut groups = Vec::with_capacity(pointers.len());
        for (i, ptr) in pointers.into_iter().enumerate() {
            let Some(ptr) = ptr else {
                groups.push(None);
                continue;
            };
            expect_object_at(&c, ptr, "TGIN", i)?;
            let name = cx.string(c.read_u32()?)?;
            let files = if has_files {
                Some(TextureGroupFiles {
                    directory: cx.string(c.read_u32()?)?,
                    extension: cx.string(c.read_u32()?)?,
                    load_type: TextureGroupLoadType::from_i32(c.read_i32()?)?,
                })
            } else {
                None
            };
            let texture_pages_ptr = c.read_u32()?;
            let sprites_ptr = c.read_u32()?;
            let spine_ptr = if has_spine { Some(c.read_u32()?) } else { None };
            let fonts_ptr = c.read_u32()?;
            let tilesets_ptr = c.read_u32()?;
            let texture_pages = read_id_list(cx, &mut c, texture_pages_ptr, "texture page")?;
            let sprites = read_id_list(cx, &mut c, sprites_ptr, "sprite")?;
            let spine_sprites = match spine_ptr {
                Some(p) => Some(read_id_list(cx, &mut c, p, "spine sprite")?),
                None => None,
            };
            let fonts = read_id_list(cx, &mut c, fonts_ptr, "font")?;
            let tilesets = read_id_list(cx, &mut c, tilesets_ptr, "tileset")?;
            groups.push(Some(TextureGroupInfo {
                name,
                files,
                texture_pages,
                sprites,
                spine_sprites,
                fonts,
                tilesets,
            }));
        }
        expect_zero_tail(cx, &c, chunk, "TGIN")?;
        Ok(Self { groups })
    }

    fn serialize(&self, w: &mut ChunkWriter) -> Result<()> {
        let v = w.version();
        require_gms2(v.is_gms2())?;
        let has_files = v.is_at_least(2022, 9, 0, 0);
        let has_spine = !v.is_non_lts_at_least(2023, 1, 0, 0);
        w.write_u32(1);
        w.write_pointer_list(self.groups.len(), |w, i| {
            let Some(g) = &self.groups[i] else {
                return Ok(false);
            };
            if g.files.is_some() != has_files {
                return Err(parse_error(
                    "TGIN",
                    format!(
                        "group {i}: directory/extension/load type must be present exactly from \
                         2022.9 (UndertaleTextureGroupInfo.cs:127-132)"
                    ),
                ));
            }
            if g.spine_sprites.is_some() != has_spine {
                return Err(parse_error(
                    "TGIN",
                    format!(
                        "group {i}: the spine sprite list must be present exactly unless the \
                         file is non-LTS 2023.1+ (UndertaleTextureGroupInfo.cs:136)"
                    ),
                ));
            }
            w.write_string(g.name);
            if let Some(f) = &g.files {
                w.write_string(f.directory);
                w.write_string(f.extension);
                w.write_i32(f.load_type as i32);
            }
            // The five pointers, then the lists they point at, in order
            // (UndertaleTextureGroupInfo.cs:134-146).
            let mut lists: Vec<&[i32]> = vec![&g.texture_pages, &g.sprites];
            if let Some(s) = &g.spine_sprites {
                lists.push(s);
            }
            lists.push(&g.fonts);
            lists.push(&g.tilesets);
            let slots = w.reserve_slots(lists.len());
            for (k, ids) in lists.iter().enumerate() {
                w.patch_slot_here(slots, k)?;
                write_id_list(w, ids)?;
            }
            Ok(true)
        })
    }

    /// `UndertaleChunkTGIN.CheckFor2022_9And2023` (UndertaleChunks.cs:2282-2338),
    /// run in UndertaleModTool's object-counting pass (:2374) after the version
    /// word has been read and checked (:2369-2372). The real pass reads it again
    /// only if the counting pass did not (:2358-2359), so it is one site.
    fn detect_version(cx: &ParseCx, chunk: ChunkSlice) -> Result<()> {
        require_gms2(cx.version().is_gms2())?;
        let mut c = cx.cursor_at(chunk.start);
        read_version(&mut c)?;
        let return_position = c.position();

        if !cx.version().is_at_least(2, 3, 0, 0) || cx.version().is_non_lts_at_least(2023, 1, 0, 0)
        {
            note_null_pointers_of_chunk(cx, return_position)?;
            return Ok(());
        }

        // Check for 2022.9.
        let mut is_2022_9 = false;
        let tgin_count = c.read_u32()?;
        if tgin_count > 0 {
            let tgin_ptr = c.read_u32()?;
            let second_tgin_ptr = if tgin_count >= 2 {
                c.read_u32()?
            } else {
                // `returnPosition + this.Length`: the chunk length includes the
                // version word and any padding (UndertaleChunks.cs:2299).
                u32::try_from(return_position + chunk.len())
                    .map_err(|_| parse_error("TGIN", "chunk end does not fit in u32".into()))?
            };
            let mut at = cx.cursor_at(tgin_ptr as usize + 4);
            // The pointer at this address must point inside the object; if not,
            // the entry has the newer layout (:2302-2310).
            let ptr = at.read_u32()?;
            if ptr < tgin_ptr || ptr >= second_tgin_ptr {
                is_2022_9 = true;
                if !cx.version().is_at_least(2022, 9, 0, 0) {
                    set_gms2_version(cx, (2022, 9, 0, 0), None)?;
                }
            }
        }

        // Check for 2023.1 (:2315-2333).
        if is_2022_9 {
            let mut c = cx.cursor_at(return_position);
            c.skip(4)?; // tginCount
            let first_entry_ptr = c.read_u32()?;
            // The 4th list pointer of the first entry: 16 bytes of name,
            // directory, extension and load type, then three list pointers.
            let mut at = cx.cursor_at(first_entry_ptr as usize + 16 + 4 * 3);
            let fourth_ptr = at.read_u32()?;
            // A "TexturePages" count instead of the 5th list pointer: the count
            // cannot be greater than the pointer.
            if at.read_u32()? <= fourth_ptr {
                set_gms2_version(cx, (2023, 1, 0, 0), Some(false))?;
            }
        }
        note_null_pointers_of_chunk(cx, return_position)
    }
}

/// The null-pointer rule of the entry list, which starts after the version word
/// (UndertaleLists.cs:600-612).
fn note_null_pointers_of_chunk(cx: &ParseCx, list_start: usize) -> Result<()> {
    let mut c = cx.cursor_at(list_start);
    note_null_pointers(cx, &read_pointer_list(cx, &mut c)?)
}

fn read_version(c: &mut Cursor) -> Result<()> {
    let version = c.read_u32()?;
    if version != 1 {
        return Err(parse_error(
            "TGIN",
            format!("expected TGIN version 1, found {version} (UndertaleChunks.cs:2355-2356)"),
        ));
    }
    Ok(())
}

fn require_gms2(is_gms2: bool) -> Result<()> {
    if is_gms2 {
        Ok(())
    } else {
        Err(Error::Unsupported {
            chunk: "TGIN",
            message: "TGIN is GameMaker Studio 2 only; UndertaleModTool refuses it on other \
                      versions (UndertaleChunks.cs:2352-2353)"
                .into(),
        })
    }
}
