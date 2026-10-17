//! Reference chains of VARI variables and FUNC functions: reading them into the list of
//! instructions they link, and recomputing them when writing.
//!
//! # What a chain is
//!
//! Every instruction that mentions a variable or function carries, in its operand word, a
//! link to the next instruction that mentions the same one. The owner stores the number of
//! instructions (`Occurrences`) and the first one (`FirstAddress`). The link is the offset
//! to the next instruction's operand word in the low 27 bits; the top 5 bits are the
//! instruction's own `ReferenceType`. The last instruction's low bits hold the owner's name
//! as a STRG index instead (`NameStringID`, UndertaleCode.cs:393 reads it as
//! `word & 0xFFFFFF`). UMT documents the field as the index of the owner's name
//! (UndertaleFunction.cs:26-29) but reads it from the file, and it is not always that: in
//! `maxmanos2` the last occurrence of a function is a `break` (the reference to a script
//! asset, GameMaker 2024.4+), and its word holds the script's asset id. The entries
//! therefore carry it as `name_string_id`, `None` where it is the name's index.
//!
//! # Reading
//!
//! UMT walks the chain from the head, `Occurrences` times, requires an instruction at
//! every address, attaches the owner to it, and advances by the low 27 bits of the operand
//! word (`ParseReferenceChain`, UndertaleCode.cs:366-398). `read_chain` does the same and
//! returns the instructions as [`CodeRef`]s. The words themselves are not kept: they are
//! derived data.
//!
//! # Writing
//!
//! UMT does not store the words either. `SerializeReferenceChain`
//! (UndertaleCode.cs:400-465, called by VARI at UndertaleChunks.cs:1764 and by FUNC at
//! UndertaleChunks.cs:1890) resets every owner to no occurrences, scans the instructions of
//! every root code entry in order (:418-433, `ParentEntry is not null` is skipped, :424),
//! and for an instruction with an owner either makes it the owner's first (:455-459) or
//! patches the previous occurrence's already written operand word with
//! `(distance & 0x07FFFFFF) | ((previous.ReferenceType & 0xF8) << 24)` (:441-445) and counts
//! it. Before that, each instruction's own serialization has put the owner's
//! `NameStringID` into the low 27 bits of its operand word, which is what stays in the last
//! occurrence (UndertaleCode.cs:543, 569, 575, 587, 614, 632). A `break` that references a
//! function additionally gets the script asset type in the top byte
//! (UndertaleCode.cs:633, ids at :1317-1366).
//!
//! `patch` performs the same on the finished file: the owners hand [`ChainDef`]s to the
//! [`crate::writer::ChunkWriter`], and [`crate::writer::FormWriter::finish`] patches the operand
//! words of the CODE bytes once every position is known. UMT requires CODE to be written
//! before VARI and FUNC (UndertaleCode.cs:403-404); patching at the end has no such order.
//!
//! The scan order makes a chain ascending in (entry, offset); a value whose list is not is
//! refused instead of silently reordered, and so is an instruction claimed by two owners
//! (UMT keeps one owner object per instruction).

use std::collections::{HashMap, HashSet};

use crate::chunks::code::{
    format_of, read_instruction, CodeRef, Format, Instruction, Pass, TYPE_INT16, TYPE_INT32,
    TYPE_VARIABLE,
};
use crate::context::ParseCx;
use crate::cursor::Writer;
use crate::error::{Error, Result};
use crate::string_table::StringRef;
use crate::version::FormatVersion;
use crate::writer::BlobDef;

/// The mask of the next-occurrence offset in an operand word
/// (`ReferenceNextOccurrenceOffset`, UndertaleCode.cs:293-297).
const OFFSET_MASK: u32 = 0x07FF_FFFF;
/// The `ReferenceType` bits of an operand word (UndertaleCode.cs:298-302).
const TYPE_MASK: u32 = 0xF800_0000;
/// `NameStringID` is read from the low 24 bits (UndertaleCode.cs:393).
const NAME_MASK: u32 = 0x00FF_FFFF;

/// One owner's chain, handed from a chunk serializer to the form writer.
#[derive(Debug, Clone)]
pub struct ChainDef {
    /// What owns the chain, for error messages: `"variable"` or `"function"`.
    pub what: &'static str,
    /// The owner's index in its list.
    pub index: usize,
    /// What the last occurrence's operand word holds in its low 24 bits
    /// (`NameStringID`): normally the index of the owner's name.
    pub name_string_id: u32,
    /// The instructions that mention it, ascending.
    pub refs: Vec<CodeRef>,
}

fn err(context: &'static str, message: String) -> Error {
    Error::Parse { context, message }
}

/// Whether this crate lets a chain run through the instruction: `pop` to a variable, `push`
/// of an Int32 or a variable, `call`, `break` with an Int32 argument.
///
/// **This is an unsourced restriction.** UndertaleModTool has no such check: its reader
/// attaches the owner to whatever instruction the chain lands on (`ParseReferenceChain`,
/// UndertaleCode.cs:366-398) and its writer counts and patches any instruction that has an
/// owner (`SerializeReferenceChain`, :400-465), at the address of the opcode word plus 4,
/// whether or not the instruction has an operand there. The set above is only the
/// instructions whose own serialization puts the owner's name into the operand word
/// (UndertaleCode.cs:540-545, 549-590, 595-617, 619-639), and even that depends on the
/// owner's kind (`pop` and `push.v` write `ValueVariable`, `call` and `break` write
/// `ValueFunction`, `push.i` either). Nothing in UndertaleModTool says a chain may not run
/// through another instruction, or through these with the other kind of owner. The refusal
/// stays so that this crate never patches a word it cannot show is an operand; see TODO.md.
fn carries_reference(ins: &Instruction) -> Result<bool> {
    let b2 = ((ins.word >> 16) & 0xFF) as u8;
    Ok(match format_of(ins.kind)? {
        Format::Pop => b2 & 0x0F != TYPE_INT16,
        Format::Push => b2 == TYPE_INT32 || b2 == TYPE_VARIABLE,
        Format::Call => true,
        Format::Break => ins.int_argument.is_some(),
        _ => false,
    })
}

/// The id of the script asset type in a `break` operand's top byte
/// (`AdaptAssetTypeId`, UndertaleCode.cs:1317-1366).
fn script_asset_id(version: FormatVersion) -> u32 {
    if version.is_at_least(2024, 4, 0, 0) {
        5
    } else {
        6
    }
}

/// The operand word of the last occurrence of a chain: the instruction's own type bits,
/// the `NameStringID`, and for a `break` the script asset type (UndertaleCode.cs:543-633).
fn last_word(
    context: &'static str,
    existing: u32,
    name_string_id: u32,
    ins: &Instruction,
    version: FormatVersion,
) -> Result<u32> {
    if name_string_id > NAME_MASK {
        return Err(err(
            context,
            format!(
                "the name string id {name_string_id} does not fit the 24 bits UndertaleModTool reads \
                 back (UndertaleCode.cs:393)"
            ),
        ));
    }
    let mut word = (existing & TYPE_MASK) | name_string_id;
    if format_of(ins.kind)? == Format::Break {
        word |= script_asset_id(version) << 24;
    }
    Ok(word)
}

/// The `NameStringID` to write for an owner: its override, or the index of `name`. An
/// override on an owner without references has no place on disk and is refused.
pub(crate) fn chain_end(
    index: usize,
    name: StringRef,
    name_string_id: Option<u32>,
    no_references: bool,
) -> Result<u32> {
    match (name_string_id, no_references) {
        (Some(id), true) => Err(err(
            "ChunkWriter",
            format!(
                "owner {index}: name_string_id is {id} but there are no references, so nothing \
                 on disk holds it"
            ),
        )),
        (Some(id), false) => Ok(id),
        (None, _) => Ok(name.0),
    }
}

fn word_at(file: &[u8], at: usize) -> Option<u32> {
    at.checked_add(4)
        .and_then(|end| file.get(at..end))
        .map(|b| u32::from_le_bytes(b.try_into().expect("four bytes")))
}

/// Walk the chain of the owner called `name` that starts at the instruction at file offset
/// `first` and has `occurrences` links (`ParseReferenceChain`, UndertaleCode.cs:366-398).
///
/// Returns the instructions, and the `NameStringID` of the last occurrence's word, `None`
/// where it is `name`'s index. Refuses what [`patch`] would not reproduce: a chain that
/// is not ascending, an instruction outside the unsourced set of `carries_reference`, and a last word that is
/// not the one UMT's serialization derives from the `NameStringID`.
pub(crate) fn read_chain(
    cx: &ParseCx,
    context: &'static str,
    owner: &str,
    name: StringRef,
    occurrences: u32,
    first: u32,
) -> Result<(Vec<CodeRef>, Option<u32>)> {
    let file = cx.file();
    let version = cx.version();
    let bc14 = version.bytecode.0 <= 14;
    let mut refs: Vec<CodeRef> = Vec::new();
    let mut name_string_id = None;
    let mut addr = first;
    for hop in 0..occurrences {
        let at = cx.code_ref(addr).map_err(|e| match e {
            Error::Parse { message, .. } => err(
                context,
                format!("{owner}: hop {hop} of {occurrences}: {message}"),
            ),
            other => other,
        })?;
        if let Some(&prev) = refs.last() {
            if at <= prev {
                return Err(Error::Unsupported {
                    chunk: context,
                    message: format!(
                        "{owner}: hop {hop} lands on {at:?}, not after {prev:?}. UndertaleModTool \
                         rewrites a chain in code order when writing \
                         (UndertaleCode.cs:418-459), so this file would not round trip"
                    ),
                });
            }
        }
        let ins = read_instruction(file, addr as usize, bc14, Pass::Real)?;
        if !carries_reference(&ins)? {
            return Err(err(
                context,
                format!(
                    "{owner}: hop {hop} lands on {at:?}, an instruction (opcode {:#04x}) that this \
                     crate does not chain through. This is an unsourced restriction: \
                     UndertaleModTool has no such check (UndertaleCode.cs:366-398, 400-465); \
                     see TODO.md",
                    ins.kind
                ),
            ));
        }
        let word_pos = addr as usize + 4;
        let word = word_at(file, word_pos).ok_or_else(|| {
            err(
                context,
                format!("{owner}: hop {hop}: operand at {word_pos:#x} is outside the file"),
            )
        })?;
        if hop + 1 == occurrences {
            let id = word & NAME_MASK;
            let want = last_word(context, word, id, &ins, version)?;
            if want != word {
                return Err(Error::Unsupported {
                    chunk: context,
                    message: format!(
                        "{owner}: the last occurrence {at:?} holds {word:#010x}, but UndertaleModTool \
                         writes {want:#010x} for the name string id {id} it reads from it \
                         (UndertaleCode.cs:393, 543-633), so this file would not round trip"
                    ),
                });
            }
            name_string_id = (id != name.0).then_some(id);
        } else {
            addr = addr.checked_add(word & OFFSET_MASK).ok_or_else(|| {
                err(
                    context,
                    format!("{owner}: hop {hop}: next address overflows u32"),
                )
            })?;
        }
        refs.push(at);
    }
    Ok((refs, name_string_id))
}

/// Recompute the operand words of every chain in the finished file `buf`
/// (`SerializeReferenceChain`, UndertaleCode.cs:400-465).
///
/// `blobs` are the CODE blobs by entry, with their file offsets.
pub(crate) fn patch(
    buf: &mut Writer,
    version: FormatVersion,
    blobs: &HashMap<([u8; 4], u32), BlobDef>,
    chains: &[ChainDef],
) -> Result<()> {
    const CONTEXT: &str = "FormWriter";
    let bc14 = version.bytecode.0 <= 14;
    // Instruction starts of the blobs that a chain mentions, as offsets into the blob.
    let mut starts: HashMap<u32, HashSet<u32>> = HashMap::new();
    let mut claimed: HashMap<CodeRef, String> = HashMap::new();
    let mut patches: Vec<(usize, u32)> = Vec::new();
    for chain in chains {
        let owner = format!("{} {}", chain.what, chain.index);
        let mut addrs = Vec::with_capacity(chain.refs.len());
        for (i, r) in chain.refs.iter().enumerate() {
            if i > 0 && *r <= chain.refs[i - 1] {
                return Err(err(
                    CONTEXT,
                    format!(
                        "{owner}: reference {i} ({r:?}) is not after reference {} ({:?}); a chain \
                         lists its instructions in code order, as UndertaleModTool's scan \
                         visits them (UndertaleCode.cs:418-433)",
                        i - 1,
                        chain.refs[i - 1]
                    ),
                ));
            }
            if let Some(other) = claimed.insert(*r, owner.clone()) {
                return Err(err(
                    CONTEXT,
                    format!("{owner} and {other} both reference the instruction at {r:?}"),
                ));
            }
            let blob = blobs.get(&(*b"CODE", r.entry)).ok_or_else(|| {
                err(
                    CONTEXT,
                    format!("{owner}: {r:?} is not in a root CODE entry with bytecode"),
                )
            })?;
            let set = match starts.entry(r.entry) {
                std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
                std::collections::hash_map::Entry::Vacant(e) => {
                    let mut set = HashSet::new();
                    let end = blob.address as usize + blob.len as usize;
                    let mut at = blob.address as usize;
                    while at < end {
                        set.insert((at - blob.address as usize) as u32);
                        at = read_instruction(buf.as_slice(), at, bc14, Pass::Real)?.end;
                    }
                    e.insert(set)
                }
            };
            if !set.contains(&r.offset) {
                return Err(err(
                    CONTEXT,
                    format!(
                        "{owner}: {r:?} is not the start of an instruction \
                         (UndertaleModTool can only chain instructions it parsed)"
                    ),
                ));
            }
            addrs.push(blob.address as usize + r.offset as usize);
        }
        for (i, &addr) in addrs.iter().enumerate() {
            let ins = read_instruction(buf.as_slice(), addr, bc14, Pass::Real)?;
            if !carries_reference(&ins)? {
                return Err(err(
                    CONTEXT,
                    format!(
                        "{owner}: {:?} is an instruction (opcode {:#04x}) that this crate does \
                         not chain through. This is an unsourced restriction: UndertaleModTool \
                         has no such check (UndertaleCode.cs:366-398, 400-465); see TODO.md",
                        chain.refs[i], ins.kind
                    ),
                ));
            }
            let word_pos = addr + 4;
            let existing = word_at(buf.as_slice(), word_pos).ok_or_else(|| {
                err(
                    CONTEXT,
                    format!("{owner}: operand at {word_pos:#x} is outside the file"),
                )
            })?;
            let word = match addrs.get(i + 1) {
                Some(&next) => {
                    // Operand to operand, which is the distance between the instructions.
                    let distance = next - addr;
                    if distance as u64 > u64::from(OFFSET_MASK) {
                        return Err(err(
                            CONTEXT,
                            format!(
                                "{owner}: the distance {distance} between two references does not \
                                 fit 27 bits"
                            ),
                        ));
                    }
                    (distance as u32 & OFFSET_MASK) | (existing & TYPE_MASK)
                }
                None => last_word(CONTEXT, existing, chain.name_string_id, &ins, version).map_err(
                    |e| match e {
                        Error::Parse { message, .. } => err(CONTEXT, format!("{owner}: {message}")),
                        other => other,
                    },
                )?,
            };
            patches.push((word_pos, word));
        }
    }
    for (pos, word) in patches {
        buf.patch_u32(pos, word)?;
    }
    Ok(())
}
