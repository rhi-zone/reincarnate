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
//! VARI and FUNC store, per variable and function, the number of instructions that
//! reference it and the first of them ([`CodeRef`]). Each referencing instruction's
//! operand word holds in its low 27 bits the byte distance to the next one, so the
//! operand does not name the variable or function; only the chain does. Distances are
//! measured in the file's address space. Root blobs of a bytecode 15+ CODE chunk are
//! consecutive in the file (`datawin` refuses a chunk that is laid out otherwise), so
//! that address space is the concatenation of the non-empty root blobs in entry order,
//! and a distance that runs past the end of one blob continues in the next.

use std::collections::HashMap;

use datawin::bytecode::decode::{decode, Operand};
use datawin::bytecode::opcode::Opcode;
use datawin::chunks::code::{Code, CodeBody, CodeRef};
use datawin::chunks::func::Func;
use datawin::chunks::vari::Vari;

/// The low 27 bits of a variable or call operand word: the distance to the next
/// instruction in the reference chain.
const CHAIN_DISTANCE_MASK: u32 = 0x07FF_FFFF;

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

/// The CODE address space reference chains are walked in.
struct CodeSpace<'a> {
    code: &'a Code,
    /// Per non-empty root blob, ascending: the entry, and the blob's start in the address
    /// space (the sum of the lengths of the blobs before it).
    blobs: Vec<(u32, u64)>,
}

impl<'a> CodeSpace<'a> {
    fn new(code: &'a Code) -> Result<Self, String> {
        let mut blobs = Vec::new();
        let mut next = 0u64;
        for (i, entry) in code.entries().iter().enumerate() {
            if entry.header.is_none() {
                return Err(format!(
                    "CODE entry {i} is a bytecode 14 entry, whose blobs are separated by entry headers \
                     in the file; reference chains are only resolved for bytecode 15 and later"
                ));
            }
            if let CodeBody::Root(bytes) = &entry.body {
                if !bytes.is_empty() {
                    blobs.push((i as u32, next));
                    next += bytes.len() as u64;
                }
            }
        }
        Ok(Self { code, blobs })
    }

    fn linear(&self, r: CodeRef) -> Option<u64> {
        let i = self
            .blobs
            .binary_search_by_key(&r.entry, |&(e, _)| e)
            .ok()?;
        Some(self.blobs[i].1 + u64::from(r.offset))
    }

    fn locate(&self, linear: u64) -> Option<CodeRef> {
        let i = self
            .blobs
            .partition_point(|&(_, start)| start <= linear)
            .checked_sub(1)?;
        let (entry, start) = self.blobs[i];
        let offset = u32::try_from(linear - start).ok()?;
        match &self.code.entries()[entry as usize].body {
            CodeBody::Root(bytes) if (offset as usize) < bytes.len() => {
                Some(CodeRef { entry, offset })
            }
            _ => None,
        }
    }

    /// The `occurrences` instructions of the chain starting at `head`.
    fn chain(&self, head: CodeRef, occurrences: u32) -> Result<Vec<CodeRef>, String> {
        let mut out = Vec::with_capacity(occurrences as usize);
        let mut cur = head;
        for n in 1..=occurrences {
            out.push(cur);
            if n == occurrences {
                break;
            }
            let bytes = self
                .code
                .at(cur)
                .ok_or_else(|| format!("chain instruction {cur:?} is outside the CODE bytes"))?;
            let operand = bytes
                .get(4..8)
                .ok_or_else(|| format!("chain instruction {cur:?} has no operand word"))?;
            let raw = u32::from_le_bytes(operand.try_into().expect("four bytes"));
            let distance = raw & CHAIN_DISTANCE_MASK;
            if distance == 0 {
                return Err(format!(
                    "chain ends at {cur:?} after {n} of {occurrences} occurrences"
                ));
            }
            let at = self
                .linear(cur)
                .ok_or_else(|| format!("chain instruction {cur:?} is not in a root blob"))?
                + u64::from(distance);
            cur = self.locate(at).ok_or_else(|| {
                format!("chain from {cur:?} jumps {distance} bytes to an address outside the CODE bytes")
            })?;
        }
        Ok(out)
    }
}

/// Map every instruction in a chain of the FUNC chunk to the index of its function.
///
/// The head of a chain is the instruction (`Call`, or the `Push` of a function
/// reference), whatever the file stores for it; `datawin` normalises that.
pub fn build_func_ref_map(func: &Func, code: &Code) -> Result<HashMap<CodeRef, usize>, String> {
    let space = CodeSpace::new(code)?;
    let mut map = HashMap::new();
    for (i, entry) in func.functions().iter().enumerate() {
        let Some(refs) = entry.references else {
            continue;
        };
        let chain = space
            .chain(refs.head, refs.occurrences)
            .map_err(|e| format!("FUNC entry {i}: {e}"))?;
        for at in chain {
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
pub fn build_vari_ref_map(vari: &Vari, code: &Code) -> Result<HashMap<CodeRef, usize>, String> {
    let space = CodeSpace::new(code)?;
    let mut map = HashMap::new();
    for (i, entry) in vari.variables().iter().enumerate() {
        let Some(refs) = entry.references else {
            continue;
        };
        let chain = space
            .chain(refs.head, refs.occurrences)
            .map_err(|e| format!("VARI entry {i}: {e}"))?;
        for at in chain {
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
