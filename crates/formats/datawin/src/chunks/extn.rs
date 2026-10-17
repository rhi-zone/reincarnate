//! EXTN chunk: extensions.
//!
//! Layout: `UndertaleChunkEXTN : UndertaleListChunk<UndertaleExtension>`
//! (`UndertaleChunks.cs:237-400`): a pointer list (`UndertaleLists.cs:422-490`)
//! of `UndertaleExtension` (`Models/UndertaleExtension.cs:344-486`), followed by
//! one 16-byte "product id" block per list slot when the format has them
//! (`UndertaleChunks.cs:364-372`, `:374-389`).
//!
//! An extension's layout depends on the format version
//! (`UndertaleExtension.Serialize`, `UndertaleExtension.cs:402-425`):
//!
//! * before 2022.6: folder, name, class name, then the file list inline;
//! * 2022.6: folder, name, class name, pointer to the file list, pointer to the
//!   option list, then both lists in that order;
//! * 2023.4 and later: as 2022.6 with the version string between name and
//!   class name.
//!
//! The version probes [`ChunkData::detect_version`] runs are
//! `CheckFor2022_6` and `CheckFor2023_4` (`UndertaleChunks.cs:244-351`).

use crate::chunk::{ChunkData, ChunkSlice};
use crate::chunks::dafl::{chunk_cursor, expect_object_at, expect_padding};
use crate::chunks::gen8::{note_removed_object, set_gms2_version};
use crate::context::ParseCx;
use crate::cursor::Cursor;
use crate::error::{Error, Result};
use crate::string_table::StringRef;
use crate::writer::{ChunkWriter, Slots};

/// Type of an extension function's argument or return value
/// (`UndertaleExtensionVarType`, `UndertaleExtension.cs:35-45`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExtArgType {
    /// A string (tag 1).
    String,
    /// A real (`double`, tag 2).
    Real,
}

impl ExtArgType {
    fn from_u32(v: u32) -> Result<Self> {
        match v {
            1 => Ok(Self::String),
            2 => Ok(Self::Real),
            v => Err(Error::Parse {
                context: "EXTN",
                message: format!(
                    "extension variable type {v}: UndertaleExtensionVarType defines only \
                     1 (String) and 2 (Double) (UndertaleExtension.cs:35-45)"
                ),
            }),
        }
    }

    fn to_u32(self) -> u32 {
        match self {
            Self::String => 1,
            Self::Real => 2,
        }
    }
}

/// Kind of an extension include file (`UndertaleExtensionKind`,
/// `UndertaleExtension.cs:8-30`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExtKind {
    /// A DLL (1).
    Dll,
    /// GML (2).
    Gml,
    /// ActionLib (3); UndertaleModTool does not know more.
    ActionLib,
    /// Generic (4); UndertaleModTool does not know more.
    Generic,
    /// JavaScript (5).
    Js,
}

impl ExtKind {
    fn from_u32(v: u32) -> Result<Self> {
        match v {
            1 => Ok(Self::Dll),
            2 => Ok(Self::Gml),
            3 => Ok(Self::ActionLib),
            4 => Ok(Self::Generic),
            5 => Ok(Self::Js),
            v => Err(Error::Parse {
                context: "EXTN",
                message: format!(
                    "extension kind {v}: UndertaleExtensionKind defines only 1 through 5 \
                     (UndertaleExtension.cs:8-30)"
                ),
            }),
        }
    }

    fn to_u32(self) -> u32 {
        match self {
            Self::Dll => 1,
            Self::Gml => 2,
            Self::ActionLib => 3,
            Self::Generic => 4,
            Self::Js => 5,
        }
    }
}

/// How an extension option's value is to be read
/// (`UndertaleExtensionOption.OptionKind`, `UndertaleExtension.cs:279-293`). The
/// value itself is always a string.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExtOptionKind {
    /// Boolean (0).
    Boolean,
    /// Number (1).
    Number,
    /// String (2).
    String,
}

impl ExtOptionKind {
    fn from_u32(v: u32) -> Result<Self> {
        match v {
            0 => Ok(Self::Boolean),
            1 => Ok(Self::Number),
            2 => Ok(Self::String),
            v => Err(Error::Parse {
                context: "EXTN",
                message: format!(
                    "extension option kind {v}: OptionKind defines only 0 through 2 \
                     (UndertaleExtension.cs:279-293)"
                ),
            }),
        }
    }

    fn to_u32(self) -> u32 {
        match self {
            Self::Boolean => 0,
            Self::Number => 1,
            Self::String => 2,
        }
    }
}

/// An extension option (`UndertaleExtensionOption`, `UndertaleExtension.cs:271-342`):
/// name, value and kind, 12 bytes. For example the Steamworks `appID` and `debug`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ExtOption {
    /// `Name` (`UndertaleExtension.cs:296`).
    pub name: StringRef,
    /// `Value` (`UndertaleExtension.cs:301`), as the string the file stores; not decoded.
    pub value: StringRef,
    /// `Kind` (`UndertaleExtension.cs:306`).
    pub kind: ExtOptionKind,
}

/// An exported function of an include file (`UndertaleExtensionFunction`,
/// `UndertaleExtension.cs:95-176`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtFunction {
    /// `Name` (`UndertaleExtension.cs:100`): the GML-side name.
    pub name: StringRef,
    /// `ID` (`UndertaleExtension.cs:105`).
    pub id: u32,
    /// `Kind` (`UndertaleExtension.cs:110`); UndertaleModTool does not know what
    /// it means ("is this kind the same as extension kind?").
    pub kind: u32,
    /// `RetType` (`UndertaleExtension.cs:115`).
    pub return_type: ExtArgType,
    /// `ExtName` (`UndertaleExtension.cs:120`): the external (native) symbol name.
    pub external_name: StringRef,
    /// `Arguments` (`UndertaleExtension.cs:125`): a simple list of argument
    /// types; its length is the arity.
    pub args: Vec<ExtArgType>,
}

/// An include file of an extension (`UndertaleExtensionFile`,
/// `UndertaleExtension.cs:178-269`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtInclude {
    /// `Filename` (`UndertaleExtension.cs:183`).
    pub filename: StringRef,
    /// `CleanupScript` (`UndertaleExtension.cs:188`): called when the game ends.
    pub final_fn: StringRef,
    /// `InitScript` (`UndertaleExtension.cs:193`): called when the game starts.
    pub init_fn: StringRef,
    /// `Kind` (`UndertaleExtension.cs:198`).
    pub kind: ExtKind,
    /// `Functions` (`UndertaleExtension.cs:203`): a pointer list; `None` is a
    /// removed (null) slot.
    pub functions: Vec<Option<ExtFunction>>,
}

/// An extension (`UndertaleExtension`, `UndertaleExtension.cs:344-486`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtEntry {
    /// `FolderName` (`UndertaleExtension.cs:351`); UndertaleModTool refuses to
    /// write a null one (`:404-407`).
    pub folder_name: StringRef,
    /// `Name` (`UndertaleExtension.cs:356`).
    pub name: StringRef,
    /// `Version` (`UndertaleExtension.cs:366`): present, and possibly null, only
    /// from GameMaker 2023.4 (`:410-411`, `:431-432`); `None` before.
    pub version: Option<StringRef>,
    /// `ClassName` (`UndertaleExtension.cs:361`).
    pub class_name: StringRef,
    /// `Files` (`UndertaleExtension.cs:371`): a pointer list; `None` is a
    /// removed (null) slot.
    pub includes: Vec<Option<ExtInclude>>,
    /// `Options` (`UndertaleExtension.cs:376`): a pointer list that exists from
    /// GameMaker 2022.6 (`:413-423`, `:434-441`); it must be empty before.
    pub options: Vec<Option<ExtOption>>,
}

/// Parsed EXTN chunk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Extn {
    /// The pointer list of extensions; `None` is a removed (null) slot
    /// (GameMaker 2024.11+, `UndertaleLists.cs:508-520`).
    pub extensions: Vec<Option<ExtEntry>>,
    /// `productIdData` (`UndertaleChunks.cs:240`): 16 bytes per list slot, null
    /// slots included. Present (one per slot) whenever
    /// [`product_data_eligible`] holds for the format version; in a
    /// GameMaker Studio 1 file below those builds it is either empty or one per
    /// slot, as the file has it (see [`ChunkData::parse`] on this type).
    pub product_id_data: Vec<[u8; 16]>,
}

impl Extn {
    /// Every function of every include file of every extension.
    pub fn all_functions(&self) -> impl Iterator<Item = &ExtFunction> {
        self.extensions
            .iter()
            .flatten()
            .flat_map(|e| e.includes.iter().flatten())
            .flat_map(|i| i.functions.iter().flatten())
    }
}

/// `UndertaleExtension.ProductDataEligible` (`UndertaleExtension.cs:473-486`):
/// whether the chunk ends with the product id blocks. GameMaker 2, or a
/// GameMaker Studio 1 build from 1773 (and 1559).
pub fn product_data_eligible(v: &crate::version::FormatVersion) -> bool {
    v.runtime.major >= 2 || v.runtime.build >= 1773 || v.runtime.build == 1559
}

/// Parse a pointer list of objects whose layout the caller reads, checking
/// each pointer against the position it is laid out at.
fn read_list<T>(
    c: &mut Cursor,
    what: &str,
    mut object: impl FnMut(&mut Cursor) -> Result<T>,
) -> Result<Vec<Option<T>>> {
    let pointers = c.read_nullable_pointer_list()?;
    let mut out = Vec::new();
    for ptr in pointers {
        match ptr {
            None => out.push(None),
            Some(ptr) => {
                expect_object_at(c, ptr, "EXTN", what)?;
                out.push(Some(object(c)?));
            }
        }
    }
    Ok(out)
}

/// A pointer list nested inside an object: like
/// [`ChunkWriter::write_pointer_list`], but its objects are not registered as
/// objects of the chunk's top-level list (nothing points at them).
fn write_list<T>(
    w: &mut ChunkWriter,
    items: &[Option<T>],
    mut object: impl FnMut(&mut ChunkWriter, &T) -> Result<()>,
) -> Result<()> {
    let count = u32::try_from(items.len()).map_err(|_| Error::Parse {
        context: "EXTN",
        message: "list length does not fit in u32".into(),
    })?;
    w.write_u32(count);
    let slots: Slots = w.reserve_slots(items.len());
    for (i, item) in items.iter().enumerate() {
        if let Some(item) = item {
            w.patch_slot_here(slots, i)?;
            object(w, item)?;
        }
    }
    Ok(())
}

fn parse_function(cx: &ParseCx, c: &mut Cursor) -> Result<ExtFunction> {
    let name = cx.string(c.read_u32()?)?;
    let id = c.read_u32()?;
    let kind = c.read_u32()?;
    let return_type = ExtArgType::from_u32(c.read_u32()?)?;
    let external_name = cx.string(c.read_u32()?)?;
    let arg_count = c.read_u32()?;
    let mut args = Vec::new();
    for _ in 0..arg_count {
        args.push(ExtArgType::from_u32(c.read_u32()?)?);
    }
    Ok(ExtFunction {
        name,
        id,
        kind,
        return_type,
        external_name,
        args,
    })
}

fn write_function(w: &mut ChunkWriter, f: &ExtFunction) -> Result<()> {
    w.write_string(f.name);
    w.write_u32(f.id);
    w.write_u32(f.kind);
    w.write_u32(f.return_type.to_u32());
    w.write_string(f.external_name);
    let count = u32::try_from(f.args.len()).map_err(|_| Error::Parse {
        context: "EXTN",
        message: "argument count does not fit in u32".into(),
    })?;
    w.write_u32(count);
    for a in &f.args {
        w.write_u32(a.to_u32());
    }
    Ok(())
}

fn parse_include(cx: &ParseCx, c: &mut Cursor) -> Result<ExtInclude> {
    let filename = cx.string(c.read_u32()?)?;
    let final_fn = cx.string(c.read_u32()?)?;
    let init_fn = cx.string(c.read_u32()?)?;
    let kind = ExtKind::from_u32(c.read_u32()?)?;
    let functions = read_list(c, "function", |c| parse_function(cx, c))?;
    Ok(ExtInclude {
        filename,
        final_fn,
        init_fn,
        kind,
        functions,
    })
}

fn write_include(w: &mut ChunkWriter, i: &ExtInclude) -> Result<()> {
    w.write_string(i.filename);
    w.write_string(i.final_fn);
    w.write_string(i.init_fn);
    w.write_u32(i.kind.to_u32());
    write_list(w, &i.functions, write_function)
}

fn parse_option(cx: &ParseCx, c: &mut Cursor) -> Result<ExtOption> {
    Ok(ExtOption {
        name: cx.string(c.read_u32()?)?,
        value: cx.string(c.read_u32()?)?,
        kind: ExtOptionKind::from_u32(c.read_u32()?)?,
    })
}

fn write_option(w: &mut ChunkWriter, o: &ExtOption) -> Result<()> {
    w.write_string(o.name);
    w.write_string(o.value);
    w.write_u32(o.kind.to_u32());
    Ok(())
}

fn parse_extension(cx: &ParseCx, c: &mut Cursor) -> Result<ExtEntry> {
    let v = cx.version();
    let folder_name = cx.string(c.read_u32()?)?;
    let name = cx.string(c.read_u32()?)?;
    let version = if v.is_at_least(2023, 4, 0, 0) {
        cx.opt_string(c.read_u32()?)?
    } else {
        None
    };
    let class_name = cx.string(c.read_u32()?)?;
    let (includes, options);
    if v.is_at_least(2022, 6, 0, 0) {
        let files_ptr = c.read_u32()?;
        let options_ptr = c.read_u32()?;
        expect_object_at(c, files_ptr, "EXTN", "file list")?;
        includes = read_list(c, "include file", |c| parse_include(cx, c))?;
        expect_object_at(c, options_ptr, "EXTN", "option list")?;
        options = read_list(c, "option", |c| parse_option(cx, c))?;
    } else {
        includes = read_list(c, "include file", |c| parse_include(cx, c))?;
        options = Vec::new();
    }
    Ok(ExtEntry {
        folder_name,
        name,
        version,
        class_name,
        includes,
        options,
    })
}

fn write_extension(w: &mut ChunkWriter, e: &ExtEntry) -> Result<()> {
    let v = w.version();
    w.write_string(e.folder_name);
    w.write_string(e.name);
    if v.is_at_least(2023, 4, 0, 0) {
        w.write_opt_string(e.version);
    } else if e.version.is_some() {
        return Err(Error::Parse {
            context: "EXTN",
            message: "extension has a version string, which exists only from GameMaker 2023.4 \
                      (UndertaleExtension.cs:410-411)"
                .into(),
        });
    }
    w.write_string(e.class_name);
    if v.is_at_least(2022, 6, 0, 0) {
        let lists = w.reserve_slots(2);
        w.patch_slot_here(lists, 0)?;
        write_list(w, &e.includes, write_include)?;
        w.patch_slot_here(lists, 1)?;
        write_list(w, &e.options, write_option)?;
    } else {
        if !e.options.is_empty() {
            return Err(Error::Parse {
                context: "EXTN",
                message: "extension has options, which exist only from GameMaker 2022.6 \
                          (UndertaleExtension.cs:413-423)"
                    .into(),
            });
        }
        write_list(w, &e.includes, write_include)?;
    }
    Ok(())
}

impl ChunkData for Extn {
    const MAGIC: [u8; 4] = *b"EXTN";

    fn parse(cx: &ParseCx, chunk: ChunkSlice) -> Result<Self> {
        let mut c = chunk_cursor(cx, chunk)?;
        let extensions = read_list(&mut c, "extension", |c| parse_extension(cx, c))?;
        let mut product_id_data = Vec::new();
        // UndertaleModTool reads the blocks only when `ProductDataEligible`
        // says so. That rule is wrong for GameMaker Studio 1 builds between 1559
        // and 1773: the Risk of Rain and VA-11 Hall-A data files (both build
        // 1757, one extension each) end with the block, which UndertaleModTool
        // would warn about and drop ("File specified length ...",
        // UndertaleIO.cs:736-741). In a format without chunk padding the bytes
        // after the extensions are either nothing or exactly one block per slot,
        // so there the file decides.
        let slots = extensions.len();
        let rest = chunk.end - c.position();
        let present = product_data_eligible(&cx.version())
            || (!cx.version().pads_chunks() && slots > 0 && rest == 16 * slots);
        if present {
            for _ in 0..slots {
                let mut block = [0u8; 16];
                block.copy_from_slice(c.read_bytes(16)?);
                product_id_data.push(block);
            }
        }
        expect_padding(cx, &c, chunk, "EXTN")?;
        Ok(Self {
            extensions,
            product_id_data,
        })
    }

    fn serialize(&self, w: &mut ChunkWriter) -> Result<()> {
        w.write_pointer_list(self.extensions.len(), |w, i| {
            let Some(e) = &self.extensions[i] else {
                return Ok(false);
            };
            write_extension(w, e)?;
            Ok(true)
        })?;
        let slots = self.extensions.len();
        let blocks = self.product_id_data.len();
        let allowed = if product_data_eligible(&w.version()) {
            blocks == slots
        } else {
            // See `parse`: below the eligible builds a file may still carry them.
            blocks == 0 || (blocks == slots && !w.version().pads_chunks())
        };
        if !allowed {
            return Err(Error::Parse {
                context: "EXTN",
                message: format!(
                    "{blocks} product id block(s) for {slots} extension slot(s) is not a layout \
                     of this format version (UndertaleChunks.cs:359-369, \
                     UndertaleExtension.cs:456-469)"
                ),
            });
        }
        for block in &self.product_id_data {
            w.write_bytes(block);
        }
        Ok(())
    }

    /// `UndertaleChunkEXTN.UnserializeObjectCount` (`UndertaleChunks.cs:391-400`),
    /// object-counting pass: `CheckFor2022_6`, `CheckFor2023_4`, then the
    /// null-slot probe of every pointer list in the chunk
    /// (`UndertaleLists.cs:601-619`) under the version they leave.
    fn detect_version(cx: &ParseCx, chunk: ChunkSlice) -> Result<()> {
        check_for_2022_6(cx, chunk)?;
        check_for_2023_4(cx, chunk)?;
        let parsed = Self::parse(cx, chunk)?;
        let any_null = parsed.extensions.iter().any(Option::is_none)
            || parsed.extensions.iter().flatten().any(|e| {
                e.includes.iter().any(Option::is_none)
                    || e.options.iter().any(Option::is_none)
                    || e.includes
                        .iter()
                        .flatten()
                        .any(|i| i.functions.iter().any(Option::is_none))
            });
        if any_null {
            note_removed_object(cx);
        }
        Ok(())
    }
}

/// `CheckFor2022_6` (`UndertaleChunks.cs:244-318`): GameMaker 2.3 files whose
/// first extension has the 2022.6 shape (a pointer to the file list that is
/// the next word, a pointer to an option list inside the chunk whose last option
/// ends where the next extension, or the product id block, begins) are 2022.6.
fn check_for_2022_6(cx: &ParseCx, chunk: ChunkSlice) -> Result<()> {
    let v = cx.version();
    if !v.is_at_least(2, 3, 0, 0) || v.is_at_least(2022, 6, 0, 0) {
        return Ok(());
    }
    let end = chunk.end as u64;
    let mut c = chunk_cursor(cx, chunk)?;
    let mut definitely = true;
    let ext_count = c.read_i32()?;
    if ext_count > 0 {
        let first_ext_ptr = c.read_u32()?;
        let first_ext_end_ptr = if ext_count >= 2 {
            c.read_u32()?
        } else {
            end as u32
        };
        c.seek(first_ext_ptr as usize + 12);
        let new_pointer1 = c.read_u32()?;
        let new_pointer2 = c.read_u32()?;
        let at = c.position() as u64;
        if u64::from(new_pointer1) != at {
            definitely = false; // first pointer mismatch
        } else if u64::from(new_pointer2) <= at || u64::from(new_pointer2) >= end {
            definitely = false; // second pointer out of bounds
        } else {
            c.seek(new_pointer2 as usize);
            let option_count = c.read_u32()?;
            if option_count > 0 {
                // `4 * (optionCount - 1)` is uint arithmetic.
                let skip = 4u32.wrapping_mul(option_count - 1);
                let check = c.position() as u64 + u64::from(skip);
                if check >= end {
                    definitely = false; // option count would place us out of bounds
                } else {
                    c.skip(skip as usize)?;
                    let check = u64::from(c.read_u32()?) + 12; // jump past last option
                    if check >= end {
                        definitely = false; // pointer would place us out of bounds
                    } else {
                        c.seek(check as usize);
                    }
                }
            }
            if definitely {
                if ext_count == 1 {
                    c.skip(16)?; // the GUID data (only one of them)
                    let pos = c.position() as u64;
                    if !pos.is_multiple_of(16) {
                        c.skip((16 - pos % 16) as usize)?; // align to chunk end
                    }
                }
                if c.position() as u64 != u64::from(first_ext_end_ptr) {
                    definitely = false;
                }
            }
        }
    } else {
        definitely = false;
    }
    if definitely {
        set_gms2_version(cx, 2022, 6, 0, 0);
    }
    Ok(())
}

/// `CheckFor2023_4` (`UndertaleChunks.cs:320-351`): from 2023.4 the word where
/// 2022.6 has the file list pointer is the extension's version string pointer,
/// which lies after the option list pointer that follows it.
fn check_for_2023_4(cx: &ParseCx, chunk: ChunkSlice) -> Result<()> {
    let v = cx.version();
    if !v.is_at_least(2022, 6, 0, 0) || v.is_at_least(2023, 4, 0, 0) {
        return Ok(());
    }
    let mut c = chunk_cursor(cx, chunk)?;
    let ext_count = c.read_i32()?;
    if ext_count > 0 {
        let first = c.read_u32()?;
        c.seek(first as usize + 12);
        let files_ptr = c.read_u32()?;
        let options_ptr = c.read_u32()?;
        if files_ptr > options_ptr {
            set_gms2_version(cx, 2023, 4, 0, 0);
        }
    }
    Ok(())
}
