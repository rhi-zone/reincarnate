//! FUNC chunk: function definitions and per-code-entry locals.
//!
//! Layout: `UndertaleChunkFUNC` (UndertaleChunks.cs:1822-1959) with `UndertaleFunction`
//! and `UndertaleCodeLocals` (Models/UndertaleFunction.cs).
//!
//! ```text
//! bytecode >= 15:   u32 count, function[count]                      12 bytes each
//!                   u32 count, code_locals[count]                   only before 2024.8
//! bytecode <= 14:   function[]                                      flat, no count
//!
//! function:    u32 name, u32 occurrences, u32 first_address
//! code_locals: u32 count, u32 name, local[count]{ u32 index, u32 name }
//! ```
//!
//! `UndertaleSimpleList` (UndertaleLists.cs:105-147) is a count followed by the objects.
//! The bytecode 14 form has no count: functions are read while one more fits in the chunk
//! (UndertaleChunks.cs:1919-1925), so the tail shorter than one entry is padding, which
//! this crate requires to be zero. The code locals list was removed in 2024.8
//! (UndertaleChunks.cs:1900-1901, 1931-1934, 1951-1952).
//!
//! A zero-length chunk with bytecode above 14 is a YYC game: UMT sets both lists to
//! null (UndertaleChunks.cs:1910-1915) and writes nothing for that (:1887-1888);
//! [`Func::body`] is `None` for it. With bytecode 14 an empty chunk is an empty list.
//!
//! # Reference chains
//!
//! `occurrences` and the head are a reference chain head exactly as for variables; see
//! [`crate::chunks::vari`] for what UMT recomputes
//! (`SerializeReferenceChain`, UndertaleChunks.cs:1890, UndertaleCode.cs:400-465) and
//! how the head is kept symbolic ([`CodeRef`]).
//!
//! One layout difference: from 2.3 on, the word on disk points at the operand word of
//! the instruction, 4 bytes past the instruction (`IsVersionAtLeast(2, 3)`,
//! UndertaleFunction.cs:52-55, 68-71). [`FunctionReference::head`] is always the
//! instruction, as UMT's `FirstAddress` object is; the serializer adds the 4 to the
//! resolved address (the addend of [`crate::writer::Target::Blob`]) and the parser
//! removes it, according to the version.
//!
//! # Version probe
//!
//! `CheckFor2024_8` (UndertaleChunks.cs:1831-1883, count pass) decides whether the code
//! locals list is absent.

use crate::chunk::{ChunkData, ChunkSlice};
use crate::chunks::code::{code_count, CodeRef};
use crate::context::ParseCx;
use crate::cursor::Cursor;
use crate::error::{Error, Result};
use crate::string_table::StringRef;
use crate::version::{FormatVersion, RuntimeVersion};
use crate::writer::ChunkWriter;

/// Parsed FUNC chunk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Func {
    /// The content. `None` is the zero-length chunk of a YYC game (see the module
    /// documentation).
    pub body: Option<FuncBody>,
}

/// The content of a compiled game's FUNC chunk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FuncBody {
    /// `Functions`.
    pub functions: Vec<FunctionEntry>,
    /// `CodeLocals`. Empty for bytecode 14 and below and for 2024.8 and later, which
    /// have no such list (serialization refuses a non-empty list there rather than drop
    /// it); a list that is present but empty is written as a count of 0.
    pub code_locals: Vec<CodeLocals>,
}

/// One function (`UndertaleFunction`, UndertaleFunction.cs:10-98).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FunctionEntry {
    /// `Name`.
    pub name: StringRef,
    /// The reference chain; `None` for a function no instruction calls, stored as
    /// `occurrences = 0, first_address = -1` (UndertaleFunction.cs:57-58, 74-78).
    pub references: Option<FunctionReference>,
}

/// A function's reference chain head.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FunctionReference {
    /// `Occurrences`: the length of the chain, at least 1.
    pub occurrences: u32,
    /// `FirstAddress`: the first instruction of the chain (the instruction, not its
    /// operand, whatever the version stores), as a position in a root CODE entry's bytes.
    /// See [`CodeRef`] for what the offset is relative to.
    pub head: CodeRef,
}

/// The local variables of one code entry (`UndertaleCodeLocals`,
/// UndertaleFunction.cs:104-232).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodeLocals {
    /// `Name`: the name of the code entry this belongs to.
    pub name: StringRef,
    /// `Locals`; the on-disk count is the length.
    pub locals: Vec<LocalVar>,
}

/// A local variable (`UndertaleCodeLocals.LocalVar`, UndertaleFunction.cs:184-212).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocalVar {
    /// `Index`.
    pub index: u32,
    /// `Name`.
    pub name: StringRef,
}

impl Func {
    /// The functions; empty for a YYC chunk.
    pub fn functions(&self) -> &[FunctionEntry] {
        self.body.as_ref().map_or(&[], |b| &b.functions)
    }

    /// The code locals; empty for a YYC chunk and for versions without the list.
    pub fn code_locals(&self) -> &[CodeLocals] {
        self.body.as_ref().map_or(&[], |b| &b.code_locals)
    }
}

fn parse_err(message: String) -> Error {
    Error::Parse {
        context: "FUNC",
        message,
    }
}

fn check_bytecode(version: FormatVersion) -> Result<u8> {
    let bc = version.bytecode.0;
    if (14..=17).contains(&bc) {
        Ok(bc)
    } else {
        Err(Error::UnsupportedVersion { version: bc })
    }
}

/// Whether the file has a code locals list: bytecode 15+ before 2024.8
/// (UndertaleChunks.cs:1900-1901, 1931-1934).
fn has_code_locals(version: FormatVersion) -> bool {
    version.bytecode.0 >= 15 && !version.is_at_least(2024, 8, 0, 0)
}

/// Whether `first_address` is stored as the operand's address (instruction + 4):
/// `IsVersionAtLeast(2, 3)` (UndertaleFunction.cs:52-55, 68-71).
fn points_at_operand(version: FormatVersion) -> bool {
    version.is_at_least(2, 3, 0, 0)
}

impl ChunkData for Func {
    const MAGIC: [u8; 4] = *b"FUNC";

    fn parse(cx: &ParseCx, chunk: ChunkSlice) -> Result<Self> {
        let version = cx.version();
        let bc = check_bytecode(version)?;
        // UndertaleChunks.cs:1910-1915.
        if chunk.is_empty() && bc > 14 {
            return Ok(Self { body: None });
        }
        let mut c = cx.cursor_at(chunk.start);
        let mut functions = Vec::new();
        let mut code_locals = Vec::new();
        if bc <= 14 {
            // UndertaleChunks.cs:1919-1925.
            while c.position() + 12 <= chunk.end {
                functions.push(parse_function(cx, &mut c)?);
            }
        } else {
            let count = c.read_u32()? as usize;
            if count
                .checked_mul(12)
                .and_then(|n| n.checked_add(c.position()))
                .is_none_or(|end| end > chunk.end)
            {
                return Err(parse_err(format!(
                    "function count {count} does not fit the {}-byte chunk",
                    chunk.len()
                )));
            }
            functions.reserve(count);
            for _ in 0..count {
                functions.push(parse_function(cx, &mut c)?);
            }
            if has_code_locals(version) {
                let count = c.read_u32()? as usize;
                for _ in 0..count {
                    let n = c.read_u32()? as usize;
                    let name = cx.string(c.read_u32()?)?;
                    let mut locals = Vec::new();
                    for _ in 0..n {
                        let index = c.read_u32()?;
                        let name = cx.string(c.read_u32()?)?;
                        locals.push(LocalVar { index, name });
                    }
                    code_locals.push(CodeLocals { name, locals });
                }
            }
        }
        if c.position() > chunk.end {
            return Err(parse_err(format!(
                "content ends at {:#x}, past the chunk's end {:#x}",
                c.position(),
                chunk.end
            )));
        }
        let tail = &cx.file()[c.position()..chunk.end];
        if let Some(i) = tail.iter().position(|&b| b != 0) {
            return Err(parse_err(format!(
                "non-zero byte {:#04x} at {:#x} after the last list: no field accounts for it \
                 (is the code locals list present in this version? UndertaleChunks.cs:1831-1883)",
                tail[i],
                c.position() + i
            )));
        }
        Ok(Self {
            body: Some(FuncBody {
                functions,
                code_locals,
            }),
        })
    }

    fn serialize(&self, w: &mut ChunkWriter) -> Result<()> {
        let version = w.version();
        let bc = check_bytecode(version)?;
        // UndertaleChunks.cs:1887-1888.
        let Some(body) = &self.body else {
            if bc <= 14 {
                return Err(parse_err(
                    "bytecode 14 has no YYC form of the chunk: an empty chunk is an empty list"
                        .into(),
                ));
            }
            return Ok(());
        };
        if !has_code_locals(version) && !body.code_locals.is_empty() {
            return Err(parse_err(format!(
                "the file has no code locals list (bytecode {bc}, runtime {}.{}.{}.{}), but the value has {}",
                version.runtime.major,
                version.runtime.minor,
                version.runtime.release,
                version.runtime.build,
                body.code_locals.len()
            )));
        }
        let count_u32 = |n: usize, what: &str| {
            u32::try_from(n).map_err(|_| parse_err(format!("{what} count does not fit in u32")))
        };
        if bc > 14 {
            w.write_u32(count_u32(body.functions.len(), "function")?);
        }
        for (i, f) in body.functions.iter().enumerate() {
            w.write_string(f.name);
            match f.references {
                Some(r) => {
                    if r.occurrences == 0 {
                        return Err(parse_err(format!(
                            "function {i}: a reference chain needs at least one occurrence"
                        )));
                    }
                    w.write_u32(r.occurrences);
                    // UndertaleFunction.cs:52-55.
                    let addend = if points_at_operand(version) { 4 } else { 0 };
                    w.write_blob_ref(*b"CODE", r.head.entry, r.head.offset, addend);
                }
                None => {
                    w.write_u32(0);
                    w.write_i32(-1);
                }
            }
        }
        if has_code_locals(version) {
            w.write_u32(count_u32(body.code_locals.len(), "code locals")?);
            for cl in &body.code_locals {
                w.write_u32(count_u32(cl.locals.len(), "locals")?);
                w.write_string(cl.name);
                for l in &cl.locals {
                    w.write_u32(l.index);
                    w.write_string(l.name);
                }
            }
        }
        Ok(())
    }

    fn detect_version(cx: &ParseCx, chunk: ChunkSlice) -> Result<()> {
        check_for_2024_8(cx, chunk)
    }
}

fn parse_function(cx: &ParseCx, c: &mut Cursor) -> Result<FunctionEntry> {
    let at = c.position();
    let name = cx.string(c.read_u32()?)?;
    let occurrences = c.read_u32()?;
    let word = c.read_u32()?;
    let references = if occurrences > 0 {
        let first_address = if points_at_operand(cx.version()) {
            // UndertaleFunction.cs:68-69: `ReadUInt32() - 4`.
            word.checked_sub(4)
        } else {
            Some(word)
        };
        let head = first_address
            .ok_or_else(|| {
                parse_err(format!(
                    "function at {at:#x}: {occurrences} occurrences but first address word {word:#x} \
                     is too small to point at an operand (UndertaleFunction.cs:68-69)"
                ))
            })
            .and_then(|a| {
                cx.code_ref(a).map_err(|e| match e {
                    Error::Parse { message, .. } => parse_err(format!(
                        "function at {at:#x}: {occurrences} occurrences, first address word {word:#x}: {message}"
                    )),
                    other => other,
                })
            })?;
        Some(FunctionReference { occurrences, head })
    } else if word == u32::MAX {
        None
    } else {
        // UndertaleFunction.cs:74-78.
        return Err(parse_err(format!(
            "function at {at:#x}: no occurrences, but first address is {word:#x} instead of -1"
        )));
    };
    Ok(FunctionEntry { name, references })
}

/// `UndertaleChunkFUNC.CheckFor2024_8` (UndertaleChunks.cs:1831-1883), run in UMT's
/// count pass (:1940-1941). The list of code locals was removed in 2024.8, so a chunk
/// that ends right after the function list, or whose only remainder is zero padding to
/// the 16-byte chunk alignment, is 2024.8 or later.
///
/// `PaddingAlignException` is -1 during the count pass (it is first set while the real
/// pass reads chunk padding, UndertaleChunkTypes.cs:100-112), so the alignment is 16.
fn check_for_2024_8(cx: &ParseCx, chunk: ChunkSlice) -> Result<()> {
    let v = cx.version();
    if v.is_at_least(2024, 8, 0, 0) || v.bytecode.0 <= 14 || chunk.is_empty() {
        return Ok(());
    }
    let set_2024_8 = || {
        let mut v = cx.version();
        v.runtime = RuntimeVersion::new(2024, 8, 0, 0);
        cx.set_version(v);
    };
    let mut c = cx.cursor_at(chunk.start);
    let func_count = u64::from(c.read_u32()?);
    // 3 * 4 is the size of an UndertaleFunction object.
    let mut pos = c.position() as u64 + 12 * func_count;
    let end = chunk.end as u64;
    if pos == end {
        // Directly reached the end of the chunk after the function list.
        set_2024_8();
        return Ok(());
    }
    let mut padding_bytes = 0;
    while pos & 15 != 0 {
        let byte = usize::try_from(pos)
            .ok()
            .filter(|_| pos < end)
            .and_then(|p| cx.file().get(p));
        match byte {
            Some(0) => {
                pos += 1;
                padding_bytes += 1;
            }
            // A non-zero byte, or the end of the chunk, so this can't be padding.
            _ => return Ok(()),
        }
    }
    // At the end of the chunk after aligning: code locals are empty or absent. With at
    // least 4 padding bytes that is only certain if there is a code entry.
    if pos == end
        && (padding_bytes < 4
            || code_count(cx)?.ok_or(Error::ChunkNotFound { magic: *b"CODE" })? > 0)
    {
        set_2024_8();
    }
    Ok(())
}
