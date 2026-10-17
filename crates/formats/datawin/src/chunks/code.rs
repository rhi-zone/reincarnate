use crate::bytecode::decode::{decode, Operand};
use crate::bytecode::opcode::Opcode;
use crate::cursor::{chunk_relative, Cursor};
use crate::error::{Error, Result};
use crate::string_table::StringRef;
use crate::version::BytecodeVersion;

/// A single code entry in the CODE chunk.
#[derive(Debug)]
pub struct CodeEntry {
    /// Reference to the entry's name string (e.g., "gml_Script_foo").
    pub name: StringRef,
    /// Length of bytecode in bytes. For a GMS2.3+ parent entry this is the
    /// whole blob, including the bodies of nested functions (which the
    /// parent's code branches over).
    pub length: u32,
    /// Number of local variables (BC >= 15).
    pub locals_count: u16,
    /// Number of arguments. Bit 15 is "weird local flag" in some tools.
    pub args_count: u16,
    /// Absolute file offset where this entry's bytecode begins.
    pub bytecode_offset: usize,
}

/// Parsed CODE chunk.
#[derive(Debug)]
pub struct Code {
    pub entries: Vec<CodeEntry>,
}

/// Byte length of the nested function body starting at `offset_in_blob`
/// inside the blob at absolute address `blob_abs`.
///
/// The body is immediately preceded by the `b` instruction (at
/// `offset_in_blob - 4`) that the parent executes to skip it; that branch's
/// target is the first byte after the body.
fn nested_body_length(
    chunk_data: &[u8],
    chunk_data_offset: usize,
    blob_abs: usize,
    blob_length: u32,
    offset_in_blob: u32,
) -> Result<u32> {
    let err = |message: String| Error::Parse {
        context: "CODE",
        message,
    };
    if offset_in_blob < 4 || !offset_in_blob.is_multiple_of(4) || offset_in_blob >= blob_length {
        return Err(err(format!(
            "nested body offset {offset_in_blob} is not a valid position in a blob of length {blob_length}"
        )));
    }
    let skip_abs = blob_abs + offset_in_blob as usize - 4;
    let word = skip_abs
        .checked_sub(chunk_data_offset)
        .and_then(|rel| chunk_data.get(rel..rel.checked_add(4)?))
        .ok_or_else(|| {
            err(format!(
                "branch before nested body at {skip_abs:#x} lies outside the CODE chunk"
            ))
        })?;
    let skip = decode(word)?
        .pop()
        .filter(|i| i.opcode == Opcode::B)
        .ok_or_else(|| {
            err(format!(
                "nested body at blob offset {offset_in_blob} (blob {blob_abs:#x}) is not preceded by a `b` instruction"
            ))
        })?;
    let Operand::Branch(delta) = skip.operand else {
        unreachable!("decode yields Operand::Branch for Opcode::B");
    };
    // The branch is at `offset_in_blob - 4`; its target is relative to itself.
    let target = i64::from(offset_in_blob) - 4 + i64::from(delta);
    if target <= i64::from(offset_in_blob) || target > i64::from(blob_length) {
        return Err(err(format!(
            "branch before nested body at blob offset {offset_in_blob} targets {target}, \
             outside ({offset_in_blob}, {blob_length}]"
        )));
    }
    Ok((target - i64::from(offset_in_blob)) as u32)
}

impl Code {
    /// Parse the CODE chunk.
    ///
    /// `chunk_data` is the raw chunk content (after the 8-byte header).
    /// `chunk_data_offset` is the absolute file offset where `chunk_data` begins.
    /// `version` is needed to select the correct entry format.
    pub fn parse(
        chunk_data: &[u8],
        chunk_data_offset: usize,
        version: BytecodeVersion,
    ) -> Result<Self> {
        // A 0-size CODE chunk means the game was compiled with YYC (no bytecode); return empty.
        if chunk_data.is_empty() {
            return Ok(Self {
                entries: Vec::new(),
            });
        }

        let mut c = Cursor::new(chunk_data);
        let ptrs = c.read_pointer_list()?;

        let mut entries = Vec::with_capacity(ptrs.len());

        if version.has_extended_code_entries() {
            // BC >= 15: extended format with locals, args, bytecode offset.
            //
            // In GMS2.3+, functions nested in a parent code entry (lambdas,
            // struct constructors) live INSIDE the parent's bytecode blob.
            // Every entry carries `blob_length`, the length of the whole
            // blob (identical for the parent and all its children), and
            // `offset_in_blob`, where its own code starts.
            //
            // Layout of a blob, verified against real GMS2.3+ data.win files:
            //   - The parent (`offset_in_blob == 0`) spans the entire blob.
            //     Nested function bodies are part of the parent's byte range;
            //     the parent's code skips over each one with a `b` branch.
            //   - A nested function at offset `o` is immediately preceded by
            //     that skip: a `b` instruction at `o - 4` whose target is the
            //     first byte after the nested body. Its range is `[o, target)`.
            //     Bodies may contain further nested bodies, so ranges nest.
            //
            // So a parent's length is `blob_length` and a child's length is
            // read from the branch that skips it. Anything that does not match
            // this layout is a hard error.
            for &ptr in &ptrs {
                let rel = chunk_relative(ptr as usize, chunk_data_offset)?;
                let mut ec = Cursor::new(chunk_data);
                ec.seek(rel);

                let name = StringRef(ec.read_u32()?);
                let blob_length = ec.read_u32()?;
                let locals_count = ec.read_u16()?;
                let args_count = ec.read_u16()?;
                let bc_rel_addr = ec.read_i32()?;
                let offset_in_blob = ec.read_u32()?;

                // bc_rel_addr is relative to the field that contains it.
                // The field is at ptr + 12 (after name:4 + length:4 + locals:2 + args:2).
                let bc_blob = usize::try_from(ptr as i64 + 12 + bc_rel_addr as i64).map_err(|_| {
                    Error::Parse {
                        context: "CODE",
                        message: format!(
                            "entry at {ptr:#x}: bytecode address (relative {bc_rel_addr}) is negative"
                        ),
                    }
                })?;

                let length = if offset_in_blob == 0 {
                    blob_length
                } else {
                    nested_body_length(
                        chunk_data,
                        chunk_data_offset,
                        bc_blob,
                        blob_length,
                        offset_in_blob,
                    )?
                };

                entries.push(CodeEntry {
                    name,
                    length,
                    locals_count,
                    args_count,
                    bytecode_offset: bc_blob + offset_in_blob as usize,
                });
            }
        } else {
            // BC < 15: bytecode immediately follows the entry header
            for &ptr in &ptrs {
                let rel = chunk_relative(ptr as usize, chunk_data_offset)?;
                let mut ec = Cursor::new(chunk_data);
                ec.seek(rel);

                let name = StringRef(ec.read_u32()?);
                let length = ec.read_u32()?;
                let bc_abs = ptr as usize + 8; // after name(4) + length(4)

                entries.push(CodeEntry {
                    name,
                    length,
                    locals_count: 0,
                    args_count: 0,
                    bytecode_offset: bc_abs,
                });
            }
        }

        Ok(Self { entries })
    }

    /// Extract bytecode bytes for a specific entry from the full file data.
    pub fn entry_bytecode<'a>(&self, index: usize, data: &'a [u8]) -> Option<&'a [u8]> {
        let entry = self.entries.get(index)?;
        let start = entry.bytecode_offset;
        let end = start + entry.length as usize;
        if end <= data.len() {
            Some(&data[start..end])
        } else {
            None
        }
    }
}

// Scaffold: replaced wholesale by the typed implementation of this chunk.
impl crate::chunk::ChunkData for Code {
    const MAGIC: [u8; 4] = *b"CODE";

    fn parse(
        _cx: &crate::context::ParseCx,
        _chunk: crate::chunk::ChunkSlice,
    ) -> crate::error::Result<Self> {
        Err(crate::error::Error::Unsupported {
            chunk: "CODE",
            message: "typed parser not implemented yet".into(),
        })
    }

    fn serialize(&self, _w: &mut crate::writer::ChunkWriter) -> crate::error::Result<()> {
        Err(crate::error::Error::Unsupported {
            chunk: "CODE",
            message: "typed serializer not implemented yet".into(),
        })
    }
}
