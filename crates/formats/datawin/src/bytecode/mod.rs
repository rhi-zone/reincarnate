pub mod decode;
pub mod encode;
pub mod opcode;
pub mod types;

use crate::error::{Error, Result};
use opcode::Opcode;
use types::DataType;

/// Refuse a push whose data type is Float or Boolean.
///
/// How many operand words such a push has is unestablished: UndertaleModTool (commit
/// f43e12c445c37d50dc6244caa12ccab232983f3f) contradicts itself. Its reader has no case
/// for either type in the push switch and reads no operand (`UndertaleCode.cs:742-770`,
/// cases at :749-766), while `CalculateInstructionSize` counts two words for every push
/// that is not Int16 (`UndertaleCode.cs:1165-1185`, the `Type1 != DataType.Int16` test at
/// :1177-1180). No local corpus holds one, and no real-runner evidence settles it, so
/// neither size is picked. See TODO.md.
pub(crate) fn push_float_or_bool(
    opcode: Opcode,
    type1: DataType,
    context: &'static str,
    offset: Option<usize>,
) -> Option<Error> {
    let is_push = matches!(
        opcode,
        Opcode::Push | Opcode::PushLoc | Opcode::PushGlb | Opcode::PushBltn | Opcode::PushI
    );
    let type_name = match type1 {
        DataType::Float => "Float",
        DataType::Bool => "Boolean",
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
             (UndertaleCode.cs:742-770, no case for the type at :749-766) while its \
             CalculateInstructionSize counts two words (UndertaleCode.cs:1165-1185, \
             `Type1 != DataType.Int16` at :1177-1180). Refused until real-runner evidence \
             settles it (TODO.md)"
        ),
    })
}

/// [`push_float_or_bool`] as a `Result`.
pub(crate) fn refuse_push_float_or_bool(
    opcode: Opcode,
    type1: DataType,
    context: &'static str,
    offset: Option<usize>,
) -> Result<()> {
    push_float_or_bool(opcode, type1, context, offset).map_or(Ok(()), Err)
}
