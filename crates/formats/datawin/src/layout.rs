//! Layout rules shared by the typed chunks: how UndertaleModTool lays out
//! pointer lists and chunk ends, the gates a chunk puts on the format version,
//! and the enumeration macros.
//!
//! Where UndertaleModTool tolerates a file whose pointers or padding disagree
//! with the layout its writer produces (it skips ahead or re-aligns, with a
//! warning, `UndertaleIO.cs:641-660`, `UndertaleLists.cs:527-547`), this crate
//! refuses the file: such a gap has no field in the typed value to live in, so
//! it could not be written back.
//!
//! Primitive reads live on [`Cursor`], writes on [`ChunkWriter`] and version
//! probes on [`ParseCx`]; this module holds the rules built from them.

use crate::chunk::ChunkSlice;
use crate::context::ParseCx;
use crate::cursor::Cursor;
use crate::error::{Error, Result, Site};
use crate::version::FormatVersion;

/// Define an enum over an integer field that UndertaleModTool casts without
/// validating (`(Enum)reader.ReadInt32()`); an undefined value is refused when
/// parsing instead of being invented as a variant.
macro_rules! int_enum {
    (
        $(#[$meta:meta])*
        $vis:vis enum $name:ident : $repr:ty {
            $( $(#[$vmeta:meta])* $variant:ident = $value:expr ),+ $(,)?
        }
    ) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        $vis enum $name {
            $( $(#[$vmeta])* $variant ),+
        }

        impl $name {
            /// The variant for a raw field value; an undefined value is an error.
            pub(crate) fn from_raw(raw: $repr, site: $crate::error::Site) -> $crate::error::Result<Self> {
                match raw {
                    $( $value => Ok(Self::$variant), )+
                    other => Err(site.err(format!(
                        "{other} is not a defined {} value",
                        stringify!($name)
                    ))),
                }
            }

            /// The raw field value.
            pub fn to_raw(self) -> $repr {
                match self {
                    $( Self::$variant => $value ),+
                }
            }
        }
    };
}
pub(crate) use int_enum;

/// Define an enumeration over a stored integer that UndertaleModTool casts to a
/// C# enum without validating it: real files use values outside the declared
/// names. It is a transparent newtype over the stored integer with associated
/// constants for the known names.
macro_rules! open_enum {
    (
        $(#[$meta:meta])*
        $name:ident($ty:ty) {
            $( $(#[$cmeta:meta])* $konst:ident = $value:expr, )*
        }
    ) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub struct $name(pub $ty);

        impl $name {
            $( $(#[$cmeta])* pub const $konst: Self = Self($value); )*
        }
    };
}
pub(crate) use open_enum;

/// A parse error in `context`.
pub(crate) fn parse_err(context: &'static str, message: impl Into<String>) -> Error {
    Error::Parse {
        context,
        message: message.into(),
    }
}

// ---------------------------------------------------------------------------
// Version gates
// ---------------------------------------------------------------------------

/// Refuse a GameMaker Studio 1 file: UndertaleModTool throws
/// `InvalidOperationException` for `chunk` unless the file is GameMaker 2
/// (`cite` names the places).
pub(crate) fn require_gms2(version: FormatVersion, chunk: &'static str, cite: &str) -> Result<()> {
    if version.is_gms2() {
        return Ok(());
    }
    Err(Error::Unsupported {
        chunk,
        message: format!(
            "{chunk} is GameMaker Studio 2 only; UndertaleModTool refuses it in other files \
             ({cite})"
        ),
    })
}

/// Refuse a file older than 2023.2: UndertaleModTool throws
/// `InvalidOperationException` for `chunk` before that version (`cite` names the
/// places).
pub(crate) fn require_2023_2(
    version: FormatVersion,
    chunk: &'static str,
    cite: &str,
) -> Result<()> {
    if version.is_at_least(2023, 2, 0, 0) {
        return Ok(());
    }
    Err(Error::Unsupported {
        chunk,
        message: format!(
            "{chunk} exists only from GameMaker 2023.2; UndertaleModTool throws \
             InvalidOperationException otherwise ({cite})"
        ),
    })
}

/// A field that exists only from some version on, held as `Option`: it must be
/// `Some` exactly when the layout has it (`in_layout`); a value whose presence
/// disagrees with the version it is written under is refused.
pub(crate) fn gated<T>(
    field: &Option<T>,
    in_layout: bool,
    site: impl Into<Site>,
) -> Result<Option<&T>> {
    match (field, in_layout) {
        (Some(v), true) => Ok(Some(v)),
        (None, false) => Ok(None),
        (None, true) => Err(site
            .into()
            .err("the field is part of the layout for this version and must be set")),
        (Some(_), false) => Err(site
            .into()
            .err("the field is not part of the layout for this version and must be unset")),
    }
}

/// Read the `u32` version word that heads many list chunks and refuse any value
/// but 1 (`cite` names the check in UndertaleModTool).
pub(crate) fn expect_version_1(c: &mut Cursor, chunk: &'static str, cite: &str) -> Result<()> {
    let version = c.read_u32()?;
    if version != 1 {
        return Err(parse_err(
            chunk,
            format!(
                "expected {chunk} version 1, got {version}: the version word is {version}, \
                 expected 1 ({cite})"
            ),
        ));
    }
    Ok(())
}

/// The head of the GameMaker 2.3+ list chunks: zero padding to a 4-byte boundary
/// (absolute), then the version word 1 (`cite` names the check in UndertaleModTool).
pub(crate) fn read_padded_version(c: &mut Cursor, chunk: &'static str, cite: &str) -> Result<()> {
    c.skip_zero_padding(4, chunk)?;
    expect_version_1(c, chunk, cite)
}

// ---------------------------------------------------------------------------
// Pointer lists
// ---------------------------------------------------------------------------

/// Read the objects of an `UndertalePointerList` whose pointer array `pointers`
/// has been read (`Cursor::read_nullable_pointer_list`): the objects follow back
/// to back (UndertaleLists.cs:493-585), a null pointer (a removed object,
/// 2024.11+, UndertaleLists.cs:504-523) is `None` and has no object.
pub(crate) fn read_objects<'f, T>(
    c: &mut Cursor<'f>,
    pointers: &[Option<u32>],
    site: Site,
    mut f: impl FnMut(&mut Cursor<'f>) -> Result<T>,
) -> Result<Vec<Option<T>>> {
    let mut out = Vec::with_capacity(pointers.len());
    for &p in pointers {
        match p {
            None => out.push(None),
            Some(p) => {
                c.expect_object_at(p, site)?;
                out.push(Some(f(c)?));
            }
        }
    }
    Ok(out)
}

/// Read an `UndertalePointerList` (UndertaleLists.cs:493-585) that may contain
/// null slots (removed objects, 2024.11+; UndertaleLists.cs:504-523). A null slot
/// is `None` and writes no object.
pub(crate) fn read_nullable_ptr_list<'f, T>(
    c: &mut Cursor<'f>,
    site: Site,
    f: impl FnMut(&mut Cursor<'f>) -> Result<T>,
) -> Result<Vec<Option<T>>> {
    let pointers = c.read_nullable_pointer_list(site)?;
    read_objects(c, &pointers, site, f)
}

/// Read an `UndertalePointerList` whose slots are all present: `u32 count`, the
/// pointers, then the objects back to back.
///
/// A null slot in a nested list is refused: UndertaleModTool reads it as a null
/// object but then dereferences the elements unconditionally (for example
/// UndertaleRoom.cs:405-412, 512-518, UndertaleGameObject.cs:275-285), so such a
/// file is not one it can process; no source establishes what the slot would mean.
pub(crate) fn read_ptr_list<'f, T>(
    c: &mut Cursor<'f>,
    site: Site,
    mut f: impl FnMut(&mut Cursor<'f>) -> Result<T>,
) -> Result<Vec<T>> {
    let pointers = c.read_nullable_pointer_list(site)?;
    let mut out = Vec::with_capacity(pointers.len());
    for (i, &p) in pointers.iter().enumerate() {
        let Some(p) = p else {
            return Err(Error::Unsupported {
                chunk: site.chunk,
                message: format!(
                    "{}: null pointer in slot {i} of a nested pointer list; UndertaleModTool \
                     dereferences list elements without a null check, and no source says what a \
                     removed element would mean here",
                    site.what
                ),
            });
        };
        c.expect_object_at(p, site)?;
        out.push(f(c)?);
    }
    Ok(out)
}

/// Read an `UndertaleSimpleList` (UndertaleLists.cs:127-147): `u32 count`, then
/// the elements inline, each at least `elem_bytes` long.
pub(crate) fn read_simple_list<'f, T>(
    c: &mut Cursor<'f>,
    elem_bytes: usize,
    site: Site,
    mut f: impl FnMut(&mut Cursor<'f>) -> Result<T>,
) -> Result<Vec<T>> {
    let count = c.read_count(elem_bytes, site)?;
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        out.push(f(c)?);
    }
    Ok(out)
}

/// Require `count * each` more bytes before the end of `chunk`.
pub(crate) fn room_in_chunk(
    c: &Cursor,
    chunk: ChunkSlice,
    count: usize,
    each: usize,
    site: impl Into<Site>,
) -> Result<()> {
    let left = chunk.end.saturating_sub(c.position());
    match count.checked_mul(each) {
        Some(n) if n <= left => Ok(()),
        _ => Err(site.into().err(format!(
            "{count} entries of {each} bytes do not fit in the {left} bytes left in the chunk"
        ))),
    }
}

/// Read the pointer table at the cursor: `u32` count, then one `u32` per slot,
/// 0 meaning a removed object (UndertaleLists.cs:493-520), refusing a table that
/// does not fit in the rest of `chunk`.
pub(crate) fn pointer_table(
    c: &mut Cursor,
    chunk: ChunkSlice,
    site: impl Into<Site>,
) -> Result<Vec<Option<u32>>> {
    let site = site.into();
    if chunk.end.saturating_sub(c.position()) < 4 {
        return Err(site.err("the chunk is too short to hold a list count"));
    }
    let count = c.read_u32()? as usize;
    room_in_chunk(c, chunk, count, 4, site)?;
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        out.push(match c.read_u32()? {
            0 => None,
            p => Some(p),
        });
    }
    Ok(out)
}

/// The header of the "GMS2.3+ only" list chunks (ACRV, FEDS): zero padding to a
/// 4-byte boundary, then the `u32` version 1 (ACRV: UndertaleChunks.cs:2438-2455,
/// FEDS: :2605-2619). `cite` names the GameMaker 2 requirement in
/// UndertaleModTool.
pub(crate) fn read_gms2_list_header(
    cx: &ParseCx,
    c: &mut Cursor,
    chunk: ChunkSlice,
    name: &'static str,
    cite: &str,
) -> Result<()> {
    require_gms2(cx.version(), name, cite)?;
    c.skip_zero_padding(4, name)?;
    if chunk.end.saturating_sub(c.position()) < 4 {
        return Err(parse_err(
            name,
            "the chunk is too short to hold its version",
        ));
    }
    expect_version_1(c, name, cite)
}

// ---------------------------------------------------------------------------
// Chunk ends
// ---------------------------------------------------------------------------

/// Everything between the cursor and the end of the chunk must be zero bytes
/// (the chunk-level alignment padding, UndertaleChunkTypes.cs:31-47); anything
/// else is data this parser does not model.
pub(crate) fn expect_zero_tail(
    cx: &ParseCx,
    c: &Cursor,
    chunk: ChunkSlice,
    name: &'static str,
) -> Result<()> {
    let at = c.position();
    if at > chunk.end || chunk.end > cx.file().len() {
        return Err(parse_err(
            name,
            format!(
                "content ends at {at:#x}, past the chunk end {:#x}",
                chunk.end
            ),
        ));
    }
    match cx.file()[at..chunk.end].iter().position(|&b| b != 0) {
        None => Ok(()),
        Some(i) => Err(parse_err(
            name,
            format!(
                "unmodelled non-zero byte {:#04x} at {:#x} after the last object, which ends \
                 at {at:#x}",
                cx.file()[at + i],
                at + i
            ),
        )),
    }
}

/// Require that everything from the cursor to the end of the chunk is the zero
/// padding `UndertaleChunk.Serialize` adds after the chunk body
/// (`UndertaleChunkTypes.cs:31-47`): present only in formats that pad chunks
/// (`FormatVersion::pads_chunks`), all zero, shorter than the 16-byte alignment.
/// The serializer does not write it back; `FormWriter` re-adds it.
pub(crate) fn expect_padding(
    cx: &ParseCx,
    c: &Cursor,
    chunk: ChunkSlice,
    name: &'static str,
) -> Result<()> {
    if c.position() > chunk.end {
        return Err(parse_err(
            name,
            format!(
                "content ends at {:#x}, past the chunk end {:#x}",
                c.position(),
                chunk.end
            ),
        ));
    }
    let rest = &cx.file()[c.position()..chunk.end];
    if rest.is_empty() {
        return Ok(());
    }
    if !cx.version().pads_chunks() {
        return Err(parse_err(
            name,
            format!(
                "{} byte(s) after the end of the chunk body in a format that does not pad chunks",
                rest.len()
            ),
        ));
    }
    if rest.len() >= 16 || rest.iter().any(|&b| b != 0) {
        return Err(parse_err(
            name,
            format!(
                "{} byte(s) after the end of the chunk body are not alignment padding (padding \
                 is fewer than 16 zero bytes, UndertaleChunkTypes.cs:31-47)",
                rest.len()
            ),
        ));
    }
    Ok(())
}
