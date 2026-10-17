use crate::bytecode::decode::{Instruction, Operand};
use crate::bytecode::opcode::Opcode;
use crate::error::{Error, Result};

/// Encode a list of instructions back into bytecode.
///
/// This is the inverse of `decode::decode`. Each instruction is encoded as
/// a 32-bit primary word (opcode + types + inline data) followed by zero
/// or more 32-bit operand words.
pub fn encode(instructions: &[Instruction]) -> Result<Vec<u8>> {
    let mut out = Vec::new();

    for inst in instructions {
        encode_instruction(inst, &mut out)?;
    }

    Ok(out)
}

fn encode_instruction(inst: &Instruction, out: &mut Vec<u8>) -> Result<()> {
    let opcode = inst.opcode as u8;
    let type1 = inst.type1.as_u8();
    let type2 = inst.type2.as_u8();
    if type1 > 0xF || type2 > 0xF {
        return Err(Error::Parse {
            context: "bytecode encode",
            message: format!(
                "type nibbles {type1:#x}/{type2:#x} do not fit in 4 bits (opcode {:?})",
                inst.opcode
            ),
        });
    }

    crate::bytecode::refuse_push_float_or_bool(inst.opcode, inst.type1, "bytecode encode", None)?;

    // Build the primary 32-bit word.
    // Layout: [bits 31-24: opcode] [bits 23-20: type2] [bits 19-16: type1] [bits 15-0: val16]
    //
    // For branches: [bits 31-24: opcode] [bit 23: type flag] [bits 22-0: 23-bit signed offset / 4]
    // For Cmp: [bits 31-24: opcode] [bits 23-20: type2] [bits 19-16: type1] [bits 15-8: cmp_kind] [bits 7-0: 0]

    match &inst.operand {
        Operand::Branch(byte_offset) => {
            // Branch word: [31-24: opcode] [23: flag] [22-0: signed offset in
            // 4-byte units]. Bits 16-22 belong to the offset, not to type1/type2
            // (the decoder only surfaces them there), so the offset operand is
            // authoritative for bits 0-22. Bit 23 is not part of the offset; it
            // is carried only by the high bit of type2 (e.g. the PopEnv exit
            // flag) and is preserved from there.
            if byte_offset % 4 != 0 {
                return Err(Error::Parse {
                    context: "bytecode encode",
                    message: format!("branch offset {byte_offset} is not a multiple of 4 bytes"),
                });
            }
            let offset_words = byte_offset / 4;
            if !(-0x40_0000..0x40_0000).contains(&offset_words) {
                return Err(Error::Parse {
                    context: "bytecode encode",
                    message: format!("branch offset {byte_offset} does not fit in 23 signed bits of 4-byte words"),
                });
            }
            let flag23 = ((type2 as u32) & 0x8) << 20;
            let word = ((opcode as u32) << 24) | flag23 | ((offset_words as u32) & 0x007F_FFFF);
            out.extend_from_slice(&word.to_le_bytes());
        }

        Operand::Comparison(kind) => {
            let kind_byte = *kind as u8;
            let word = ((opcode as u32) << 24)
                | ((type2 as u32) << 20)
                | ((type1 as u32) << 16)
                | ((kind_byte as u32) << 8);
            out.extend_from_slice(&word.to_le_bytes());
        }

        Operand::Int16(v) => {
            let val16 = *v as u16;
            let word = ((opcode as u32) << 24)
                | ((type2 as u32) << 20)
                | ((type1 as u32) << 16)
                | (val16 as u32);
            out.extend_from_slice(&word.to_le_bytes());
        }

        Operand::Call { function_id, argc } => {
            if inst.opcode == Opcode::CallV {
                // CallV: argc in val16, no extra word
                let word = ((opcode as u32) << 24)
                    | ((type2 as u32) << 20)
                    | ((type1 as u32) << 16)
                    | (*argc as u32);
                out.extend_from_slice(&word.to_le_bytes());
            } else {
                // Call: argc in val16, function_id in next word
                let word = ((opcode as u32) << 24)
                    | ((type2 as u32) << 20)
                    | ((type1 as u32) << 16)
                    | (*argc as u32);
                out.extend_from_slice(&word.to_le_bytes());
                out.extend_from_slice(&function_id.to_le_bytes());
            }
        }

        Operand::Variable { var_ref, instance } => {
            let val16 = *instance as u16;
            let word = ((opcode as u32) << 24)
                | ((type2 as u32) << 20)
                | ((type1 as u32) << 16)
                | (val16 as u32);
            out.extend_from_slice(&word.to_le_bytes());

            out.extend_from_slice(&var_ref.to_raw().to_le_bytes());
        }

        Operand::Dup(val) => {
            let word = ((opcode as u32) << 24)
                | ((type2 as u32) << 20)
                | ((type1 as u32) << 16)
                | (*val as u32);
            out.extend_from_slice(&word.to_le_bytes());
        }

        Operand::Break { signal, extra } => {
            let word = ((opcode as u32) << 24)
                | ((type2 as u32) << 20)
                | ((type1 as u32) << 16)
                | (*signal as u32);
            out.extend_from_slice(&word.to_le_bytes());
            if let Some(val) = extra {
                out.extend_from_slice(&val.to_le_bytes());
            }
        }

        Operand::None => {
            let word = ((opcode as u32) << 24) | ((type2 as u32) << 20) | ((type1 as u32) << 16);
            out.extend_from_slice(&word.to_le_bytes());
        }

        // Extended operands: primary word has val16=0, then extra data words
        Operand::Int32(v) => {
            let word = ((opcode as u32) << 24) | ((type2 as u32) << 20) | ((type1 as u32) << 16);
            out.extend_from_slice(&word.to_le_bytes());
            out.extend_from_slice(&(*v as u32).to_le_bytes());
        }

        Operand::Int64(v) => {
            let word = ((opcode as u32) << 24) | ((type2 as u32) << 20) | ((type1 as u32) << 16);
            out.extend_from_slice(&word.to_le_bytes());
            out.extend_from_slice(&v.to_le_bytes());
        }

        Operand::Double(v) => {
            let word = ((opcode as u32) << 24) | ((type2 as u32) << 20) | ((type1 as u32) << 16);
            out.extend_from_slice(&word.to_le_bytes());
            out.extend_from_slice(&v.to_le_bytes());
        }

        // Their size is unestablished (see `refuse_push_float_or_bool`), and the opcode
        // is not necessarily a push, so refuse here as well.
        Operand::Float(_) | Operand::Bool(_) => {
            return Err(Error::Parse {
                context: "bytecode encode",
                message: format!(
                    "{:?} with a Float or Boolean operand: the operand size is unestablished \
                     (UndertaleModTool f43e12c4 contradicts itself, UndertaleCode.cs:742-770 \
                     against :1165-1185; TODO.md)",
                    inst.opcode
                ),
            });
        }

        Operand::StringIndex(idx) => {
            let word = ((opcode as u32) << 24) | ((type2 as u32) << 20) | ((type1 as u32) << 16);
            out.extend_from_slice(&word.to_le_bytes());
            out.extend_from_slice(&idx.to_le_bytes());
        }
    }
    Ok(())
}

/// Verify that encoding instructions produces the original bytecode.
///
/// Returns `Ok(true)` if the round-trip is byte-identical, or the encode error.
pub fn verify_round_trip(original: &[u8], instructions: &[Instruction]) -> Result<bool> {
    let encoded = encode(instructions)?;
    Ok(original == encoded.as_slice())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bytecode::decode::decode;
    use crate::bytecode::types::DataType;

    fn branch(opcode: Opcode, byte_offset: i32) -> Instruction {
        // Unrelated type nibbles: the offset operand alone must determine the
        // offset bits.
        Instruction {
            offset: 0,
            opcode,
            type1: DataType::Double,
            type2: DataType::Double,
            operand: Operand::Branch(byte_offset),
        }
    }

    #[test]
    fn negative_branch_offsets_round_trip() {
        for opcode in [
            Opcode::B,
            Opcode::Bt,
            Opcode::Bf,
            Opcode::PushEnv,
            Opcode::PopEnv,
        ] {
            for off in [-4, -8, -60, -0x1_0000 * 4, -0x40_0000 * 4, 0x3F_FFFF * 4] {
                let bytes = encode(&[branch(opcode, off)]).unwrap();
                let decoded = decode(&bytes).unwrap();
                assert!(matches!(decoded[0].operand, Operand::Branch(o) if o == off));
            }
        }
    }

    /// Real bytes from a shipped data.win: `b` with offset -0xDE words.
    #[test]
    fn real_negative_branch_word() {
        let real = 0xb67f_ff22u32.to_le_bytes();
        let decoded = decode(&real).unwrap();
        assert!(matches!(decoded[0].operand, Operand::Branch(-888)));
        assert_eq!(encode(&decoded).unwrap(), real);
        assert_eq!(encode(&[branch(Opcode::B, -0xDE * 4)]).unwrap(), real);
    }

    #[test]
    fn unrepresentable_branch_offset_is_refused() {
        let err = encode(&[branch(Opcode::B, 0x40_0000 * 4)]).unwrap_err();
        assert!(err.to_string().contains("does not fit in 23 signed bits"));
    }

    #[test]
    fn oversized_type_nibble_is_refused() {
        let mut inst = branch(Opcode::B, 4);
        inst.type1 = DataType::Raw(0x10);
        let err = encode(&[inst]).unwrap_err();
        assert!(err.to_string().contains("do not fit in 4 bits"));
    }

    #[test]
    fn misaligned_branch_offset_is_refused() {
        let err = encode(&[branch(Opcode::B, 6)]).unwrap_err();
        assert!(err.to_string().contains("not a multiple of 4"));
    }
}
