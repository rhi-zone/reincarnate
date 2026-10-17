//! VARI chunk: variable definitions.
//!
//! Layout: `UndertaleChunkVARI` (UndertaleChunks.cs:1740-1820) with `UndertaleVariable`
//! (Models/UndertaleVariable.cs:10-78).
//!
//! ```text
//! bytecode >= 15:   u32 var_count1, u32 var_count2, u32 max_local_var_count,
//!                   variable[]    20 bytes each: name, instance_type, var_id, occurrences, first_address
//! bytecode <= 14:   variable[]    12 bytes each: name, occurrences, first_address
//! ```
//!
//! There is no stored entry count: UMT reads variables while one more fits in the chunk
//! (`while (reader.Position + varLength <= startPosition + Length)`,
//! UndertaleChunks.cs:1800-1801), so the count is derived from the chunk length, and the
//! tail shorter than one entry is chunk-alignment padding. This crate requires that tail
//! to be zero. A zero-length chunk is a YYC game (`List = null`, UndertaleChunks.cs:1778-1782;
//! the writer writes nothing for a null list, :1758-1759); [`Vari::body`] is `None` for it.
//!
//! # Reference chains
//!
//! `occurrences` and `first_address` describe the variable's *reference chain*: the
//! instructions in CODE that mention the variable are linked through the low 27 bits of
//! their operand word (the offset to the next one), and the chain's head is stored here.
//! See [`crate::reference_chain`] for the format and for what UMT does with it.
//!
//! UMT does not keep these as fields: on writing, `UndertaleInstruction.SerializeReferenceChain`
//! (UndertaleCode.cs:400-465, called at UndertaleChunks.cs:1764) recomputes `Occurrences` and
//! `FirstAddress` of every variable from the instructions of the root code entries
//! and patches the next-occurrence words into the already written CODE bytes.
//! `UndertaleVariable.Serialize` then writes the recomputed values, `-1` for a
//! variable without occurrences (UndertaleVariable.cs:42-55); on reading, the chain is
//! walked to attach each instruction to its variable (`ParseReferenceChain`,
//! UndertaleCode.cs:366-398, which fails with "Failed to find instruction" if the head
//! or a link does not land on an instruction).
//!
//! This crate keeps the bytecode of CODE entries as opaque bytes, so the instruction to
//! variable relation lives here instead: [`VariableEntry::references`] lists the
//! instructions that mention the variable, as [`CodeRef`]s (the root CODE entry and the
//! byte offset of the instruction in its bytes), in code order. Parsing walks the chain
//! as UMT does, and refuses an address that is not the start of an instruction
//! (UndertaleCode.cs:376-381). Serializing writes the count and the head from the list,
//! and [`crate::writer::FormWriter::finish`] recomputes the next-occurrence words in the
//! CODE bytes as UMT does, so a value needs neither file offsets nor chain words.

use crate::chunk::{ChunkData, ChunkSlice};
use crate::chunks::code::CodeRef;
use crate::context::ParseCx;
use crate::cursor::Cursor;
use crate::error::{Error, Result};
use crate::reference_chain::{chain_end, read_chain};
use crate::string_table::StringRef;
use crate::writer::ChunkWriter;

/// Parsed VARI chunk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Vari {
    /// The content. `None` is the zero-length chunk of a YYC game (see the module
    /// documentation), distinct from `Some` with no variables.
    pub body: Option<VariBody>,
}

/// The content of a compiled game's VARI chunk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VariBody {
    /// The three header words; `None` exactly for bytecode 14 and below, which has no
    /// header (UndertaleChunks.cs:1766-1771).
    pub counts: Option<VariCounts>,
    /// The variables, in table order.
    pub variables: Vec<VariableEntry>,
}

/// The header of a bytecode 15+ VARI chunk (UndertaleChunks.cs:1766-1771, 1788-1795).
///
/// UMT stores the words as `VarCount1`, `VarCount2` and `MaxLocalVarCount`
/// (UndertaleChunks.cs:1744-1754; the older names `InstanceVarCount` and
/// `InstanceVarCountAgain` are obsolete aliases). `DifferentVarCounts` is derived
/// (`VarCount1 != VarCount2`, :1792).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VariCounts {
    /// `VarCount1` (`InstanceVarCount`).
    pub instance_var_count: u32,
    /// `VarCount2` (`InstanceVarCountAgain`).
    pub instance_var_count_max: u32,
    /// `MaxLocalVarCount`.
    pub max_local_var_count: u32,
}

/// One variable (`UndertaleVariable`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VariableEntry {
    /// `Name` (UndertaleVariable.cs:13).
    pub name: StringRef,
    /// `InstanceType` and `VarID`; `None` exactly for bytecode 14 and below
    /// (UndertaleVariable.cs:45-49, 61-65).
    pub scope: Option<VariableScope>,
    /// The instructions that mention the variable, in code order (ascending
    /// [`CodeRef`]); empty for a variable that none mentions, stored as
    /// `occurrences = 0, first_address = -1` (UndertaleVariable.cs:50-54, 66-77). The
    /// on-disk `Occurrences` is the length and `FirstAddress` the first element. Each
    /// is the instruction word (not its operand), a position in a root CODE entry's
    /// bytes; see [`CodeRef`] for what the offset is relative to. An instruction
    /// belongs to one variable or function.
    pub references: Vec<CodeRef>,
    /// `NameStringID` (UndertaleVariable.cs:29-32): the 24 bits that the last
    /// occurrence's operand word holds, which UMT documents as the index of `name` and
    /// reads from the file. `None` is that index; `Some` where the file holds something
    /// else (see [`crate::reference_chain`]). Must be `None` without references.
    pub name_string_id: Option<u32>,
}

/// `InstanceType` and `VarID` of a variable (bytecode 15+).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VariableScope {
    /// `InstanceType` (UndertaleVariable.cs:18), a `short` enum
    /// (`UndertaleInstruction.InstanceType : short`, UndertaleCode.cs:215) that UMT reads
    /// from an `int` field with an unchecked cast and writes back sign-extended
    /// (UndertaleVariable.cs:47, 63). -1 is `self`, -5 `global`, -7 `local`, a positive
    /// value an object index. A stored value outside the `i16` range is refused: UMT would
    /// truncate it and not reproduce the file.
    pub instance_type: i16,
    /// `VarID` (UndertaleVariable.cs:23).
    pub var_id: i32,
}

impl Vari {
    /// The variables; empty for a YYC chunk.
    pub fn variables(&self) -> &[VariableEntry] {
        self.body.as_ref().map_or(&[], |b| &b.variables)
    }
}

fn parse_err(message: String) -> Error {
    Error::Parse {
        context: "VARI",
        message,
    }
}

impl ChunkData for Vari {
    const MAGIC: [u8; 4] = *b"VARI";

    fn parse(cx: &ParseCx, chunk: ChunkSlice) -> Result<Self> {
        let bc = cx.version().bytecode.0;
        if !(14..=17).contains(&bc) {
            return Err(Error::UnsupportedVersion { version: bc });
        }
        // UndertaleChunks.cs:1778-1782.
        if chunk.is_empty() {
            return Ok(Self { body: None });
        }
        let has_header = bc >= 15;
        let entry_len = if has_header { 20 } else { 12 };
        let mut c = cx.cursor_at(chunk.start);
        let counts = if has_header {
            Some(VariCounts {
                instance_var_count: c.read_u32()?,
                instance_var_count_max: c.read_u32()?,
                max_local_var_count: c.read_u32()?,
            })
        } else {
            None
        };
        let mut variables = Vec::new();
        while c.position() + entry_len <= chunk.end {
            variables.push(parse_variable(cx, &mut c, has_header)?);
        }
        let tail = &cx.file()[c.position()..chunk.end];
        if let Some(i) = tail.iter().position(|&b| b != 0) {
            return Err(parse_err(format!(
                "non-zero byte {:#04x} at {:#x} after the last variable, in a tail too short for another one: \
                 no field of UndertaleVariable accounts for it",
                tail[i],
                c.position() + i
            )));
        }
        Ok(Self {
            body: Some(VariBody { counts, variables }),
        })
    }

    fn serialize(&self, w: &mut ChunkWriter) -> Result<()> {
        let bc = w.version().bytecode.0;
        if !(14..=17).contains(&bc) {
            return Err(Error::UnsupportedVersion { version: bc });
        }
        // UndertaleChunks.cs:1758-1759.
        let Some(body) = &self.body else {
            return Ok(());
        };
        let has_header = bc >= 15;
        if has_header != body.counts.is_some() {
            return Err(parse_err(format!(
                "bytecode {bc} {} a header, but the value {}",
                if has_header { "has" } else { "has no" },
                if body.counts.is_some() {
                    "has one"
                } else {
                    "has none"
                }
            )));
        }
        if let Some(counts) = body.counts {
            w.write_u32(counts.instance_var_count);
            w.write_u32(counts.instance_var_count_max);
            w.write_u32(counts.max_local_var_count);
        }
        for (i, v) in body.variables.iter().enumerate() {
            w.write_string(v.name);
            match (has_header, v.scope) {
                (true, Some(s)) => {
                    w.write_i32(i32::from(s.instance_type));
                    w.write_i32(s.var_id);
                }
                (false, None) => {}
                (true, None) => {
                    return Err(parse_err(format!(
                        "variable {i} has no instance type and id, which bytecode {bc} stores"
                    )));
                }
                (false, Some(_)) => {
                    return Err(parse_err(format!(
                        "variable {i} has an instance type and id, which bytecode {bc} does not store"
                    )));
                }
            }
            w.write_reference_chain(
                "variable",
                i,
                chain_end(i, v.name, v.name_string_id, v.references.is_empty())?,
                &v.references,
                0,
            )?;
        }
        Ok(())
    }
}

fn parse_variable(cx: &ParseCx, c: &mut Cursor, has_scope: bool) -> Result<VariableEntry> {
    let at = c.position();
    let name = cx.string(c.read_u32()?)?;
    let scope = if has_scope {
        let raw = c.read_i32()?;
        let instance_type = i16::try_from(raw).map_err(|_| {
            parse_err(format!(
                "variable at {at:#x}: instance type {raw} does not fit the `short` enum UMT stores it in"
            ))
        })?;
        Some(VariableScope {
            instance_type,
            var_id: c.read_i32()?,
        })
    } else {
        None
    };
    let occurrences = c.read_u32()?;
    let first = c.read_u32()?;
    let (references, name_string_id) = if occurrences > 0 {
        read_chain(
            cx,
            "VARI",
            &format!("variable at {at:#x} ({occurrences} occurrences, first address {first:#x})"),
            name,
            occurrences,
            first,
        )?
    } else if first == u32::MAX {
        (Vec::new(), None)
    } else {
        // UndertaleVariable.cs:74-75.
        return Err(parse_err(format!(
            "variable at {at:#x}: no occurrences, but first address is {first:#x} instead of -1"
        )));
    };
    Ok(VariableEntry {
        name,
        scope,
        references,
        name_string_id,
    })
}
