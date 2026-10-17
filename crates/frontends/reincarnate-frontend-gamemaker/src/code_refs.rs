//! Positions in CODE bytecode: the bytes a code entry executes, and the VARI and FUNC
//! reference chains that name the variables and functions its instructions use.
//!
//! # Entries
//!
//! Since GMS2.3 a code entry can be a *child* that shares the blob of the nearest
//! preceding root entry (lambdas and struct constructors live inside their parent's
//! code). `datawin` gives a child the parent's blob from the child's offset to the end
//! of the blob, which includes whatever follows the child's own code. The extent of the
//! child's own code is derived here from the parent: the child's body is immediately
//! preceded by the `b` instruction (at `offset - 4`) the parent executes to skip it, and
//! that branch's target is the first byte after the body. This is the rule `datawin`
//! applied when it parsed CODE as a flat list of entries with lengths (verified against
//! real GMS2.3+ files); nothing in `datawin`'s typed CODE records the length.
//!
//! # Reference chains
//!
//! VARI and FUNC list, per variable and function, the instructions that reference it
//! ([`CodeRef`]s, in code order; `datawin` walks the chains of operand words when it
//! parses them). The operand of a referencing instruction does not name the variable or
//! function; only the list does.

use std::collections::HashMap;

use datawin::bytecode::decode::{decode, Operand};
use datawin::bytecode::opcode::Opcode;
use datawin::chunks::code::{Code, CodeBody, CodeRef};
use datawin::chunks::func::Func;
use datawin::chunks::vari::Vari;

/// The bytes a code entry executes, with the position of its first byte in the CODE
/// address space of [`CodeRef`].
#[derive(Debug, Clone, Copy)]
pub struct EntryCode<'a> {
    /// The entry's own instruction bytes.
    pub bytes: &'a [u8],
    /// The position of `bytes[0]`: the root entry that owns the blob, and the byte offset
    /// inside it. An instruction at `inst.offset` in `bytes` is at
    /// `CodeRef { entry: base.entry, offset: base.offset + inst.offset }`.
    pub base: CodeRef,
}

/// The position of the instruction at byte offset `offset` of an entry's bytes, given
/// the position `base` of the entry's first byte.
pub fn code_ref_at(base: CodeRef, offset: usize) -> CodeRef {
    CodeRef {
        entry: base.entry,
        offset: base.offset + offset as u32,
    }
}

/// The index of the root entry whose blob entry `index` lives in.
fn root_index(code: &Code, index: usize) -> Option<usize> {
    code.entries().get(index)?;
    (0..=index)
        .rev()
        .find(|&i| matches!(code.entries()[i].body, CodeBody::Root(_)))
}

/// The bytes code entry `index` executes.
pub fn entry_code(code: &Code, index: usize) -> Result<EntryCode<'_>, String> {
    let entries = code.entries();
    let entry = entries.get(index).ok_or_else(|| {
        format!(
            "CODE entry {index} is out of range (CODE has {} entries)",
            entries.len()
        )
    })?;
    match &entry.body {
        CodeBody::Root(bytes) => Ok(EntryCode {
            bytes,
            base: CodeRef {
                entry: index as u32,
                offset: 0,
            },
        }),
        CodeBody::Child => {
            let root = root_index(code, index).ok_or_else(|| {
                format!("CODE entry {index} is a child with no root entry before it")
            })?;
            let blob = code
                .blob(index)
                .ok_or_else(|| format!("CODE entry {index} has no blob"))?;
            let header = entry
                .header
                .ok_or_else(|| format!("CODE entry {index} is a child without a header"))?;
            let offset = header.offset;
            let len =
                nested_body_length(blob, offset).map_err(|e| format!("CODE entry {index}: {e}"))?;
            let start = offset as usize;
            Ok(EntryCode {
                bytes: &blob[start..start + len as usize],
                base: CodeRef {
                    entry: root as u32,
                    offset,
                },
            })
        }
    }
}

/// Byte length of the nested function body starting at `offset` inside `blob`.
///
/// The body is immediately preceded by the `b` instruction (at `offset - 4`) that the
/// parent executes to skip it; that branch's target is the first byte after the body.
fn nested_body_length(blob: &[u8], offset: u32) -> Result<u32, String> {
    let blob_length = blob.len() as u32;
    if offset < 4 || !offset.is_multiple_of(4) || offset >= blob_length {
        return Err(format!(
            "nested body offset {offset} is not a valid position in a blob of length {blob_length}"
        ));
    }
    let skip_at = offset as usize - 4;
    let skip = decode(&blob[skip_at..offset as usize])
        .map_err(|e| format!("the word before the nested body at blob offset {offset}: {e}"))?
        .pop()
        .filter(|i| i.opcode == Opcode::B)
        .ok_or_else(|| {
            format!("nested body at blob offset {offset} is not preceded by a `b` instruction")
        })?;
    let Operand::Branch(delta) = skip.operand else {
        unreachable!("decode yields Operand::Branch for Opcode::B");
    };
    // The branch is at `offset - 4`; its target is relative to itself.
    let target = i64::from(offset) - 4 + i64::from(delta);
    if target <= i64::from(offset) || target > i64::from(blob_length) {
        return Err(format!(
            "branch before nested body at blob offset {offset} targets {target}, \
             outside ({offset}, {blob_length}]"
        ));
    }
    Ok((target - i64::from(offset)) as u32)
}

/// Map every instruction in a chain of the FUNC chunk to the index of its function.
///
/// A chain lists the instruction (`Call`, or the `Push` of a function reference), whatever
/// the file stores for its head; `datawin` normalises that.
pub fn build_func_ref_map(func: &Func) -> Result<HashMap<CodeRef, usize>, String> {
    let mut map = HashMap::new();
    for (i, entry) in func.functions().iter().enumerate() {
        for &at in &entry.references {
            if let Some(other) = map.insert(at, i) {
                return Err(format!(
                    "FUNC entries {other} and {i} both claim the instruction at {at:?}"
                ));
            }
        }
    }
    Ok(map)
}

/// Map every instruction in a chain of the VARI chunk to the index of its variable.
pub fn build_vari_ref_map(vari: &Vari) -> Result<HashMap<CodeRef, usize>, String> {
    let mut map = HashMap::new();
    for (i, entry) in vari.variables().iter().enumerate() {
        for &at in &entry.references {
            if let Some(other) = map.insert(at, i) {
                return Err(format!(
                    "VARI entries {other} and {i} both claim the instruction at {at:?}"
                ));
            }
        }
    }
    Ok(map)
}

#[cfg(test)]
mod tests;
