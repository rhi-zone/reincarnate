pub mod decode;
pub mod encode;
pub mod opcode;
pub mod types;

use crate::error::{Error, Result};
use opcode::Opcode;
use types::DataType;

/// Whether `opcode` is one of the five push opcodes.
pub(crate) fn is_push_opcode(opcode: Opcode) -> bool {
    matches!(
        opcode,
        Opcode::Push | Opcode::PushLoc | Opcode::PushGlb | Opcode::PushBltn | Opcode::PushI
    )
}

/// The refusal for a push whose third byte has bits outside its low nibble (`type2 != 0`)
/// unless the low nibble is Int16, or `None`. This is the single definition of that
/// condition and its message; [`push_without_agreed_size`] calls it, and `decode`, `encode`
/// and the instruction scan in `chunks/code.rs` (which would otherwise follow
/// UndertaleModTool's reader and disagree with `decode` about where instructions start)
/// all call that. See
/// [`push_without_agreed_size`] for the evidence.
pub(crate) fn push_high_nibble_conflict(
    opcode: Opcode,
    type1: DataType,
    type2: DataType,
    context: &'static str,
    offset: Option<usize>,
) -> Option<Error> {
    if is_push_opcode(opcode) && type2.as_u8() != 0 && !matches!(type1, DataType::Int16) {
        let at = offset.map_or(String::new(), |o| format!(" at offset {o:#x}"));
        return Some(Error::Parse {
            context,
            message: format!(
                "{opcode:?}{at} with type nibbles {:#x}/{:#x}: the third byte has bits outside \
                 its low nibble and its operand size is unestablished. UndertaleModTool f43e12c4 \
                 contradicts itself: its reader types a push by the whole byte \
                 (`(DataType)b2`, UndertaleCode.cs:745), which matches no case, so it reads no \
                 operand (cases at :750-766), while its writer switches on `Type1`, the low \
                 nibble (UndertaleCode.cs:267-271, :562-596), and CalculateInstructionSize \
                 counts by `Type1` too (:1165-1185). Only a low nibble of Int16 (0xf) has the \
                 same answer, no operand, on all three sides. Refused until real-runner \
                 evidence settles it (TODO.md)",
                type1.as_u8(),
                type2.as_u8()
            ),
        });
    }
    None
}

/// Refuse a push whose data type is a nibble that is no data type at all.
///
/// UndertaleModTool treats all five push opcodes (`Push`, `PushLoc`, `PushGlb`,
/// `PushBltn`, `PushI`) as one `PushInstruction` (`UndertaleCode.cs:105-107`), so the same
/// table applies to each. For Double, Int32, Int64, Variable, String and Int16 its reader
/// (`:742-770`, cases at :750-766), its writer (`:549-599`, cases at :562-596) and
/// `CalculateInstructionSize` (`:1165-1185`) agree: 8, 4, 8, 4, 4 and 0 operand bytes.
/// For Float and Boolean the reader reads no operand and the writer writes none while
/// `CalculateInstructionSize` counts one operand word (`Type1 != DataType.Int16` at
/// :1177-1180). Real runners settle it for these two: all six local runners (bytecode 15, 16
/// and 17 at 2023.11, 2024.4, 2024.11 and 2024.13) advance by one 4-byte operand word after a
/// Float or Boolean push (`docs/gamemaker-runner-probes.md`), so they are read and written
/// with one word ([`Operand::Word`]), as `CalculateInstructionSize` has it. For any other
/// nibble no source or runner measurement gives a size, so it is refused.
///
/// The same holds for a push whose third byte has bits outside its low nibble (`type2 != 0`)
/// unless the low nibble is Int16. UndertaleModTool's reader types a push by the whole third
/// byte (`(DataType)b2`, :745), which then matches no case, so it reads no operand; its writer
/// switches on `Type1`, the low nibble (:267-271, :562-596), and `CalculateInstructionSize`
/// tests `Type1` too (:1177-1180). For a low nibble of Double, Int32, Int64, Variable or String
/// the reader reads nothing while the writer writes and the size counts an operand. For Int16
/// all three agree on no operand, so that byte is read and written as an Int16 push.
pub(crate) fn push_without_agreed_size(
    opcode: Opcode,
    type1: DataType,
    type2: DataType,
    context: &'static str,
    offset: Option<usize>,
) -> Option<Error> {
    let is_push = is_push_opcode(opcode);
    if let Some(err) = push_high_nibble_conflict(opcode, type1, type2, context, offset) {
        return Some(err);
    }
    let type_name = match type1 {
        DataType::Raw(v) => format!("type nibble {v:#x}"),
        _ => return None,
    };
    if !is_push {
        return None;
    }
    let at = offset.map_or(String::new(), |o| format!(" at offset {o:#x}"));
    Some(Error::Parse {
        context,
        message: format!(
            "{opcode:?} with data type {type_name}{at}: its operand size is unestablished. \
             UndertaleModTool f43e12c4 contradicts itself: its reader reads no operand \
             (UndertaleCode.cs:742-770, no case for the type at :749-766) and its writer writes \
             none (UndertaleCode.cs:549-599, no case at :562-596), while its \
             CalculateInstructionSize counts two words (UndertaleCode.cs:1165-1185, \
             `Type1 != DataType.Int16` at :1177-1180). Refused until real-runner evidence \
             settles it (TODO.md)"
        ),
    })
}

/// [`push_without_agreed_size`] as a `Result`.
pub(crate) fn refuse_push_without_agreed_size(
    opcode: Opcode,
    type1: DataType,
    type2: DataType,
    context: &'static str,
    offset: Option<usize>,
) -> Result<()> {
    push_without_agreed_size(opcode, type1, type2, context, offset).map_or(Ok(()), Err)
}
