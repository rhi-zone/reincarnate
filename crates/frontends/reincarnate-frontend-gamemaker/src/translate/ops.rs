use std::collections::HashMap;

use datawin::bytecode::decode::{Instruction, Operand};
use datawin::bytecode::opcode::Opcode;
use datawin::bytecode::types::{ComparisonKind, DataType};
use reincarnate_core::ir::block::BlockId;
use reincarnate_core::ir::builder::FunctionBuilder;
use reincarnate_core::ir::inst::CmpKind;
use reincarnate_core::ir::ty::Type;
use reincarnate_core::ir::value::ValueId;

use super::cfg::{get_branch_args, gml_slot_units, POPENV_EXIT_SENTINEL_BELOW};
use super::variable_access::{translate_pop, translate_push};
use super::{
    datatype_to_ir_type, is_next_stacktop_ref_access, pop, resolve_branch_target,
    resolve_fallthrough, TranslateCtx,
};

/// Translate a single instruction — thin dispatcher to themed helpers.
#[allow(clippy::too_many_arguments)]
pub(super) fn translate_instruction(
    inst: &Instruction,
    instructions: &[Instruction],
    inst_idx: usize,
    fb: &mut FunctionBuilder,
    stack: &mut Vec<ValueId>,
    block_map: &HashMap<usize, BlockId>,
    locals: &mut HashMap<String, ValueId>,
    ctx: &TranslateCtx,
    terminated: &mut bool,
    block_entry_depths: &HashMap<usize, usize>,
    gml_sizes: &mut HashMap<ValueId, u8>,
    compound_2d_pending: &mut bool,
    pushac_array: &mut Option<ValueId>,
    compound_popaf_pending: &mut bool,
    global_arg_count: u16,
    obj_ref_values: &mut HashMap<ValueId, String>,
    global_scope_on_stack: &mut bool,
    rt_val: ValueId,
    with_exit_offset: Option<usize>,
) -> Result<(), String> {
    match inst.opcode {
        // Constants (push)
        Opcode::PushI | Opcode::Push | Opcode::PushLoc | Opcode::PushGlb | Opcode::PushBltn => {
            translate_push_instruction(
                inst,
                instructions,
                inst_idx,
                fb,
                stack,
                locals,
                ctx,
                gml_sizes,
                compound_2d_pending,
                global_arg_count,
                global_scope_on_stack,
                rt_val,
            )?;
        }

        // Arithmetic & unary
        Opcode::Add
        | Opcode::Sub
        | Opcode::Mul
        | Opcode::Div
        | Opcode::Rem
        | Opcode::Mod
        | Opcode::Neg
        | Opcode::Not => {
            translate_arithmetic_op(inst, fb, stack, gml_sizes, ctx)?;
        }

        // Bitwise, boolean, comparison
        Opcode::And | Opcode::Or | Opcode::Xor | Opcode::Shl | Opcode::Shr | Opcode::Cmp => {
            translate_bitwise_cmp_op(inst, fb, stack, gml_sizes, rt_val, ctx)?;
        }

        // Control flow (branches, return, exit)
        Opcode::B | Opcode::Bt | Opcode::Bf | Opcode::Ret | Opcode::Exit => {
            translate_control_flow_op(
                inst,
                instructions,
                inst_idx,
                fb,
                stack,
                block_map,
                terminated,
                block_entry_depths,
                with_exit_offset,
            )?;
        }

        // Stack management
        Opcode::Popz | Opcode::Dup => {
            translate_stack_op(inst, fb, stack, gml_sizes, compound_popaf_pending)?;
        }

        // Pop (variable store)
        Opcode::Pop => {
            translate_pop(inst, fb, stack, locals, ctx, compound_2d_pending, rt_val)?;
        }

        // Function calls
        Opcode::Call | Opcode::CallV => {
            translate_call_op(
                inst,
                instructions,
                inst_idx,
                fb,
                stack,
                locals,
                ctx,
                gml_sizes,
                global_scope_on_stack,
                rt_val,
            )?;
        }

        // Type conversion
        Opcode::Conv => {
            translate_conv_op(inst, fb, stack, gml_sizes, ctx)?;
        }

        // PushEnv / PopEnv (with-blocks)
        Opcode::PushEnv | Opcode::PopEnv => {
            translate_env_op(
                inst,
                instructions,
                inst_idx,
                fb,
                stack,
                block_map,
                ctx,
                terminated,
                block_entry_depths,
            )?;
        }

        // Break (special signals)
        Opcode::Break => {
            translate_break_op(
                inst,
                fb,
                stack,
                ctx,
                gml_sizes,
                pushac_array,
                compound_popaf_pending,
                obj_ref_values,
            )?;
        }
    }

    Ok(())
}

// ============================================================
// Push constants
// ============================================================

/// Handle Push* opcodes — delegates to `translate_push` and annotates GML type size.
#[allow(clippy::too_many_arguments)]
fn translate_push_instruction(
    inst: &Instruction,
    instructions: &[Instruction],
    inst_idx: usize,
    fb: &mut FunctionBuilder,
    stack: &mut Vec<ValueId>,
    locals: &mut HashMap<String, ValueId>,
    ctx: &TranslateCtx,
    gml_sizes: &mut HashMap<ValueId, u8>,
    compound_2d_pending: &mut bool,
    global_arg_count: u16,
    global_scope_on_stack: &mut bool,
    rt_val: ValueId,
) -> Result<(), String> {
    // Skip PushI -9 sentinel for cross-object stacktop field access.
    // Pattern: PushLoc/PushGlb/Push target → PushI -9 → Push.v/Pop.v [ref_type=0x80]
    // The -9 is a redundant sentinel; skipping it lets the stacktop handler
    // pop the actual target instance instead of the useless -9.
    //
    // Also skip unconditionally when @@Global@@ pushed the global scope.
    // GMS2.3+ @@Global@@ emits: Call @@Global@@ → PushI -9 → intermediates → VARI access.
    // The intermediates (PushLoc for array index, Push Int64 for enum ID) push values
    // consumed by the eventual Pop.v/Push.v as array indices in the 2D array handler.
    // If -9 is NOT skipped, the 2D handler pops dim2=-9 (treats as self-scope) and
    // the global scope value becomes orphaned or consumed as the wrong operand.
    // Skipping -9 lets the global scope land in the dim2 slot, routing through
    // the "dynamic dim2" branch → setOn(global_scope, field, index, value).
    if matches!(inst.operand, Operand::Int16(-9))
        && inst_idx > 0
        && matches!(
            instructions[inst_idx - 1].opcode,
            Opcode::PushLoc
                | Opcode::PushGlb
                | Opcode::Push
                | Opcode::PushBltn
                | Opcode::PushI
                | Opcode::Call
                | Opcode::CallV
                | Opcode::Break
        )
        && (is_next_stacktop_ref_access(&instructions[inst_idx + 1..]) || *global_scope_on_stack)
    {
        *global_scope_on_stack = false;
        return Ok(());
    }
    // Clear the flag if PushI -9 was NOT skipped (e.g. different operand).
    if *global_scope_on_stack && matches!(inst.operand, Operand::Int16(-9)) {
        *global_scope_on_stack = false;
    }

    // Check if the preceding instruction was a normal Dup (not swap).
    // This signals a compound 2D assignment pattern (e.g. `arr[i,j] += x`):
    //   push dim2, push dim1, Dup(normal), VARI-read (← here), arith, VARI-write
    // The Dup leaves original indices below the copies; after the VARI-read
    // pops the copies, the originals remain for the VARI-write.
    let preceded_by_dup = inst_idx > 0
        && instructions[inst_idx - 1].opcode == Opcode::Dup
        && match instructions[inst_idx - 1].operand {
            Operand::Dup(n) => (n >> 8) & 0xFF == 0, // dup_extra == 0 → normal dup
            _ => true,                               // non-Dup(n) form is always normal
        };

    let depth_before = stack.len();
    translate_push(
        inst,
        &instructions[inst_idx + 1..],
        fb,
        stack,
        locals,
        ctx,
        compound_2d_pending,
        global_arg_count,
        preceded_by_dup,
        rt_val,
    )?;
    // Annotate newly pushed value with its GML type size.
    if stack.len() > depth_before {
        if let Some(&val) = stack.last() {
            let units = match &inst.operand {
                Operand::Variable { .. } => 4, // Variable reads → RValue (16 bytes)
                _ => gml_slot_units(inst.type1),
            };
            gml_sizes.insert(val, units);
        }
    }
    Ok(())
}

// ============================================================
// Arithmetic & unary
// ============================================================

/// Handle Add, Sub, Mul, Div, Rem/Mod, Neg, Not.
///
/// The result size on the GML VM stack is the MAXIMUM of the two operand type
/// sizes. For same-type ops like `Add.i` (Int32+Int32), the result is Int32-
/// sized (1 unit). For mixed-type ops like `Add.i[v]` (Int32+Variable), the
/// result is Variable-sized (4 units). This matters for subsequent `Dup`
/// instructions which count backwards by byte units — recording a smaller
/// size causes Dup to over-duplicate items from below the intended top.
fn translate_arithmetic_op(
    inst: &Instruction,
    fb: &mut FunctionBuilder,
    stack: &mut Vec<ValueId>,
    gml_sizes: &mut HashMap<ValueId, u8>,
    ctx: &TranslateCtx,
) -> Result<(), String> {
    let result_units = gml_slot_units(inst.type1).max(gml_slot_units(inst.type2));
    match inst.opcode {
        Opcode::Add | Opcode::Sub | Opcode::Mul | Opcode::Div | Opcode::Rem | Opcode::Mod => {
            // The operation is chosen from the operand types alone, before any
            // operand is popped: an operand type pair whose result the runners
            // do not give without an error is refused (see `plan_binary`).
            let plan = plan_binary(inst, ctx.bytecode_version)?;
            let b = pop(stack, inst)?;
            let a = pop(stack, inst)?;
            let r = emit_binary(fb, inst, plan, a, b, ctx.bytecode_version)?;
            gml_sizes.insert(r, result_units);
            stack.push(r);
        }
        Opcode::Neg => {
            let a = pop(stack, inst)?;
            let suffix = neg_suffix(inst)?;
            let r = fb
                .try_call_named(&format!("neg_{suffix}"), &[a], Type::Float(64))
                .map_err(|e| e.to_string())?;
            gml_sizes.insert(r, result_units);
            stack.push(r);
        }
        Opcode::Not => {
            let a = pop(stack, inst)?;
            // `Not` is the boolean `!` on a Bool operand and the bitwise `~`
            // on any other (Underanalyzer `UnaryNode`: `BooleanNot` converts
            // its operand to Boolean and emits `Not` with that type;
            // `BitwiseNegate` emits `Not` with the operand's type).
            let r = match inst.type1 {
                DataType::Bool => fb
                    .try_call_named("not_bool", &[a], Type::Bool)
                    .map_err(|e| e.to_string())?,
                // 64-bit complement (the manual: every bitwise operation
                // returns a 64-bit integer).
                DataType::Int64 => fb
                    .try_call_named("bitnot_i64", &[a], Type::Int(64))
                    .map_err(|e| e.to_string())?,
                // A whole number in the range of a 32-bit integer: its
                // complement is the same number at 32 and at 64 bits.
                DataType::Int32 | DataType::Int16 => {
                    let narrow = fb.coerce(a, Type::Int(32));
                    let complement = fb
                        .try_call_named("bitnot_i32", &[narrow], Type::Int(32))
                        .map_err(|e| e.to_string())?;
                    fb.coerce(complement, Type::Float(64))
                }
                dt => {
                    return Err(format!(
                        "{:#x}: Not on a {dt:?} operand (bitwise complement) is not translated: its conversion to 64 bits is not implemented",
                        inst.offset
                    ));
                }
            };
            gml_sizes.insert(r, result_units);
            stack.push(r);
        }
        _ => unreachable!(),
    }
    Ok(())
}

/// How a binary arithmetic instruction is carried out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum BinaryPlan {
    /// `{name}_f64` on the two operands, promoting a whole number to the
    /// Double it is combined with (Underanalyzer `BinaryResultWith`).
    F64(&'static str),
    /// String concatenation (`Add` of two Strings).
    Concat,
    /// Two Int32 operands: the 32-bit wrapping `{name}_i32`, the result in a
    /// Real-typed slot.
    Wrap32(&'static str),
    /// An Int64 operand with an Int64 or Int32: the 64-bit wrapping
    /// `{name}_i64`.
    Wrap64(&'static str),
    /// `Rem` (GML `div`) on numbers held in Real-typed slots: the quotient
    /// truncated toward zero, by a divisor that is a constant of magnitude at
    /// least 1.
    RemTruncate,
    /// `Rem` on two Int64 operands: `div_i64`, by a constant divisor.
    RemInt64,
    /// `Mod` on numbers held in Real-typed slots: `rem_f64`, by a constant
    /// divisor of magnitude at least 1.
    ModF64,
}

/// Choose how a binary arithmetic instruction is carried out, from its two
/// operand types (`Type1` is the right operand, `Type2` the left; see
/// Underanalyzer `BytecodeContext.Emit`, which emits `rightType, leftType`).
///
/// Every row cited is a case of `docs/gamemaker-runner-probes/results/*.tsv`
/// ([`super::runner`]).
///
/// - `Double` with `Double`, `Int32` or `Int16`: IEEE 754 f64 arithmetic. The
///   whole number is promoted to the Double (Underanalyzer
///   `VMDataTypeExtensions.BinaryResultWith`: the type with the higher bias
///   wins, `Double` 1, `Int32` 0). `arith.add.i.d 0.5 1i` is `1.50` on every
///   runner.
/// - `Int32` with `Int32`: `Add`, `Sub` and `Mul` wrap at 32 bits
///   (`arith.add.i.i 2147483647i 1i` is `-2147483648`, `arith.sub.i.i
///   -2147483648i 1i` is `2147483647`, `arith.mul.i.i 65536i 65536i` is `0`; all
///   six runners).
/// - `Int64` with `Int64` or `Int32`: `Add`, `Sub` and `Mul` wrap at 64 bits
///   (`arith.add.l.l 9223372036854775807L 1L` is `-9223372036854775808`,
///   `arith.mul.l.l 4294967296L 4294967296L` is `0`, `arith.sub.l.l 5L 7L` is
///   `-2`, `arith.add.l.i 1i 2L` is `3` with kind int64; all six runners).
/// - `String` with `String` for `Add`: concatenation (`str.add.s.s "a" "b"@s`
///   is `ab`, `"5" "2"` is `52`; all six runners).
/// - `Rem` and `Mod`: a divisor the runner answers with an error is not
///   translated; see [`emit_binary`].
///
/// Everything else is refused, each for a stated reason.
fn plan_binary(
    inst: &Instruction,
    version: datawin::BytecodeVersion,
) -> Result<BinaryPlan, String> {
    let (left, right) = (inst.type2, inst.type1);
    let op = inst.opcode;
    if left == DataType::Variable || right == DataType::Variable {
        return Err(variable_operand_error(inst));
    }
    if left == DataType::String || right == DataType::String {
        if op == Opcode::Add && left == DataType::String && right == DataType::String {
            return Ok(BinaryPlan::Concat);
        }
        return Err(string_arith_refusal(inst, version));
    }
    if left == DataType::Bool || right == DataType::Bool {
        return Err(bool_arith_refusal(inst));
    }
    let whole = |dt: DataType| matches!(dt, DataType::Int32 | DataType::Int16);
    let f64_name = |op: Opcode| match op {
        Opcode::Add => BinaryPlan::F64("add"),
        Opcode::Sub => BinaryPlan::F64("sub"),
        Opcode::Mul => BinaryPlan::F64("mul"),
        Opcode::Div => BinaryPlan::F64("div"),
        Opcode::Rem => BinaryPlan::RemTruncate,
        _ => BinaryPlan::ModF64,
    };
    let float_pair = (left == DataType::Double && (right == DataType::Double || whole(right)))
        || (right == DataType::Double && whole(left));
    if float_pair {
        return Ok(f64_name(op));
    }
    if left == DataType::Int32 && right == DataType::Int32 {
        return match op {
            Opcode::Add => Ok(BinaryPlan::Wrap32("add")),
            Opcode::Sub => Ok(BinaryPlan::Wrap32("sub")),
            Opcode::Mul => Ok(BinaryPlan::Wrap32("mul")),
            Opcode::Rem => Ok(BinaryPlan::RemTruncate),
            Opcode::Div => Err(format!(
                "{:#x}: Div on Int32 operands is not translated: it was not run on a real runner ({})",
                inst.offset,
                super::runner::RESULTS
            )),
            _ => Err(format!(
                "{:#x}: Mod on Int32 operands is not translated: the runner stops on a zero divisor (`mod.mod.i.i 5i 0i`: a runtime error whose dialog text could not be read, and exit code 136 on the bytecode 16 runner) and the IR cannot raise a GML error ({})",
                inst.offset,
                super::runner::RESULTS
            )),
        };
    }
    let wide = |dt: DataType| matches!(dt, DataType::Int64 | DataType::Int32);
    if (left == DataType::Int64 || right == DataType::Int64) && wide(left) && wide(right) {
        return match op {
            Opcode::Add => Ok(BinaryPlan::Wrap64("add")),
            Opcode::Sub => Ok(BinaryPlan::Wrap64("sub")),
            Opcode::Mul => Ok(BinaryPlan::Wrap64("mul")),
            Opcode::Rem if left == DataType::Int64 && right == DataType::Int64 => {
                Ok(BinaryPlan::RemInt64)
            }
            _ => Err(format!(
                "{:#x}: {op:?} on {left:?} and {right:?} operands is not translated: it was not run on a real runner ({})",
                inst.offset,
                super::runner::RESULTS
            )),
        };
    }
    if left == right {
        return Err(same_type_refusal(left, inst));
    }
    Err(format!(
        "{:#x}: {:?} with operand types {left:?} and {right:?} (mixed operand types) is not translated: it was not run on a real runner ({})",
        inst.offset,
        inst.opcode,
        super::runner::RESULTS
    ))
}

/// The refusal of an operation whose two operands have the same type and
/// which no case above translates.
fn same_type_refusal(dt: DataType, inst: &Instruction) -> String {
    match dt {
        DataType::Int32 | DataType::Int16 => format!(
            "{:#x}: {:?} on {dt:?} operands is not translated: it was not run on a real runner ({})",
            inst.offset,
            inst.opcode,
            super::runner::RESULTS
        ),
        DataType::Float => format!(
            "{:#x}: {:?} on a Float (single-precision) operand is not translated: no source establishes single-precision rounding",
            inst.offset, inst.opcode
        ),
        DataType::Int64 => format!(
            "{:#x}: {:?} on Int64 operands is not translated: it was not run on a real runner ({})",
            inst.offset,
            inst.opcode,
            super::runner::RESULTS
        ),
        DataType::Raw(tag) => format!(
            "{:#x}: {:?} has unknown data type tag {tag:#x}",
            inst.offset, inst.opcode
        ),
        _ => format!(
            "{:#x}: {:?} on {dt:?} operands is not translated",
            inst.offset, inst.opcode
        ),
    }
}

/// Why an operand whose type is only known at run time (`Variable`) is refused.
///
/// The runners raise a GML error for operand types the operation does not
/// accept (a string added to a number, a string that does not parse as a
/// number, an array), and which of those a `Variable` holds is only known at run
/// time; the IR has no primitive that raises one. User decision, 2026-10-18:
/// operations with `Variable` (dynamic) operands stay refused for now.
fn variable_operand_error(inst: &Instruction) -> String {
    format!(
        "{:#x}: {:?} on a Variable-typed operand (type only known at run time) is not translated: the runner raises a GML error for operand types the operation does not accept, which the IR cannot express",
        inst.offset, inst.opcode
    )
}

/// The refusal of a Bool operand of `Add` or `Rem`: the runner raises an error
/// on every runner (`arith.add.i.b trueb 1i` and `arith.add.b.b trueb trueb`:
/// `DoAdd :: Execution Error`; `rem.rem.i.b trueb 1i`: `DoRem :: Execution
/// Error`; through Variable the Bool is the number 1, which is refused as a
/// Variable operand). Other operations on a Bool were not run.
fn bool_arith_refusal(inst: &Instruction) -> String {
    let observed = match inst.opcode {
        Opcode::Add => Some("DoAdd :: Execution Error"),
        Opcode::Rem => Some("DoRem :: Execution Error"),
        _ => None,
    };
    match observed {
        Some(text) => format!(
            "{:#x}: {:?} with a Bool operand is not translated: every runner raises the error `{text}` ({}), and the IR cannot raise a GML error",
            inst.offset,
            inst.opcode,
            super::runner::RESULTS
        ),
        None => format!(
            "{:#x}: {:?} with a Bool operand is not translated: it was not run on a real runner ({})",
            inst.offset,
            inst.opcode,
            super::runner::RESULTS
        ),
    }
}

/// The refusal of an arithmetic instruction with a String operand that is not
/// the concatenation of two Strings, with what the runner of the input file's
/// bytecode version does (cases `str.*`; the operand positions are the
/// instruction's: `Type2` is the left operand, `Type1` the right one).
///
/// Bytecode 15 and 16 (`str.sub.*`, `str.rem.*`, `str.add.*`, `str.mul.*`):
/// - `Sub` and `Rem` raise `DoSub :: Execution Engine - Cannot operate on string
///   type` and `DoRem :: Execution Engine - Cannot operate on string type`.
/// - `Add` raises `DoAdd :: Execution Error`, whichever side is the String.
/// - `Mul` raises `DoMul :: Execution Error` for a String on the left; for a
///   String on the right the runner stops with no readable text (a segfault,
///   exit code 139, on the Linux runner).
///
/// Bytecode 17 (all four runtime versions): `Sub` and `Rem` parse the String as
/// a number (`"5" - 2` is 3, `2 - "5"` is -3, `"7" div 2` is 3) and raise
/// `unable to convert string "abc" to float` for a String that is not a number
/// (`Sub`); `Add` and `Mul` with the String on the left raise
/// `DoAdd :: Execution Error` and `DoMul :: Execution Error`; `2 + "5"` is 7;
/// a `Mul` with the String on the right stops with no readable text. A String
/// that parses is a value, one that does not is an error, and which one it is
/// is only known at run time.
fn string_arith_refusal(inst: &Instruction, version: datawin::BytecodeVersion) -> String {
    use super::runner::{unprobed_version, Runner, RESULTS};
    let (left, right) = (inst.type2, inst.type1);
    let op = inst.opcode;
    let at = inst.offset;
    let Some(runner) = Runner::of(version) else {
        return format!(
            "{at:#x}: {op:?} with a String operand is not translated: {}",
            unprobed_version(version)
        );
    };
    let string_left = left == DataType::String;
    let string_right = right == DataType::String;
    let error = |text: &str| {
        format!(
            "{at:#x}: {op:?} with a String operand ({left:?} and {right:?}) is not translated: the bytecode {} runner raises the error `{text}` ({RESULTS}), and the IR cannot raise a GML error",
            version.0
        )
    };
    let no_text = || {
        format!(
            "{at:#x}: {op:?} with a String operand ({left:?} and {right:?}) is not translated: the bytecode {} runner stops with no readable error text for it ({RESULTS})",
            version.0
        )
    };
    let unprobed = || {
        format!(
            "{at:#x}: {op:?} with a String operand ({left:?} and {right:?}) is not translated: it was not run on a real runner ({RESULTS})"
        )
    };
    let parse = |value: &str| {
        format!(
            "{at:#x}: {op:?} with a String operand ({left:?} and {right:?}) is not translated: the bytecode 17 runners parse the String as a number ({value}) and raise `unable to convert string \"<the string>\" to float` for one that is not a number ({RESULTS}); which it is is only known at run time, and the IR cannot raise a GML error"
        )
    };
    match (runner, op) {
        (Runner::Bc15 | Runner::Bc16, Opcode::Sub) => {
            error("DoSub :: Execution Engine - Cannot operate on string type")
        }
        (Runner::Bc15 | Runner::Bc16, Opcode::Rem) => {
            error("DoRem :: Execution Engine - Cannot operate on string type")
        }
        (Runner::Bc15 | Runner::Bc16, Opcode::Add) => error("DoAdd :: Execution Error"),
        (Runner::Bc15 | Runner::Bc16 | Runner::Bc17, Opcode::Mul) if string_left => {
            error("DoMul :: Execution Error")
        }
        (Runner::Bc15 | Runner::Bc16 | Runner::Bc17, Opcode::Mul) if string_right => no_text(),
        (Runner::Bc17, Opcode::Add) if string_left => error("DoAdd :: Execution Error"),
        (Runner::Bc17, Opcode::Add) => parse("`2 + \"5\"` is 7"),
        (Runner::Bc17, Opcode::Sub) => parse("`\"5\" - 2` is 3, `2 - \"5\"` is -3"),
        (Runner::Bc17, Opcode::Rem) => parse("`\"7\" div 2` is 3"),
        _ => unprobed(),
    }
}

/// The suffix of the `neg_*` builtin for the operand of `Neg`.
///
/// `Double` is IEEE 754 negation; every other operand type is refused (`Neg`
/// was not run on a real runner for them).
fn neg_suffix(inst: &Instruction) -> Result<&'static str, String> {
    match inst.type1 {
        DataType::Double => Ok("f64"),
        DataType::Variable => Err(variable_operand_error(inst)),
        dt => Err(format!(
            "{:#x}: Neg on a {dt:?} operand is not translated: it was not run on a real runner ({})",
            inst.offset,
            super::runner::RESULTS
        )),
    }
}

/// The number a value is defined by, looking through integer conversions
/// (`Conv` to or from an Int32 or Int64 is a `Coerce` to an integer type of the
/// same number), or `None` if it is not a constant.
fn constant_number(fb: &FunctionBuilder, value: ValueId) -> Option<f64> {
    use reincarnate_core::ir::value::Constant;
    let mut value = value;
    loop {
        match fb.try_resolve_const(value) {
            Some(Constant::Float(f)) => return Some(f),
            Some(Constant::Int(i)) => return Some(f64::from(i)),
            Some(Constant::Int64(i)) => return Some(i as f64),
            Some(_) => return None,
            None => {
                let inner = fb.try_peel_int_coerce(value);
                if inner == value {
                    return None;
                }
                value = inner;
            }
        }
    }
}

/// A Real as the runners convert it to an Int64: truncated toward zero, and
/// `INT64_MIN` for a NaN, an infinity or a value outside the Int64 range
/// (`tol.conv.d.l` rows).
fn real_as_int64(value: f64) -> i64 {
    if (-9_223_372_036_854_775_808.0..9_223_372_036_854_775_808.0).contains(&value) {
        value as i64
    } else {
        i64::MIN
    }
}

/// The 64-bit integer a value is defined by, looking through integer
/// conversions, or `None` if it is not a constant (or is a Real).
fn constant_int64(fb: &FunctionBuilder, value: ValueId) -> Option<i64> {
    use reincarnate_core::ir::value::Constant;
    let mut value = value;
    loop {
        match fb.try_resolve_const(value) {
            Some(Constant::Int64(i)) => return Some(i),
            Some(Constant::Int(i)) => return Some(i64::from(i)),
            Some(Constant::Float(f)) if f.fract() == 0.0 && f.abs() < 9.0e15 => {
                return Some(f as i64)
            }
            Some(_) => return None,
            None => {
                let inner = fb.try_peel_int_coerce(value);
                if inner == value {
                    return None;
                }
                value = inner;
            }
        }
    }
}

/// The refusal of a `Rem` or `Mod` whose divisor is not proven to be one the
/// runner accepts without an error.
fn divisor_refusal(inst: &Instruction, divisor: &str) -> String {
    let (error, case) = if inst.opcode == Opcode::Rem {
        (
            "DoRem :: Divide by zero",
            "rem.rem.d.d 5.0 0.0, rem.rem.i.i 5i 0i, rem.rem.d.i 7i 0.5",
        )
    } else {
        ("DoMod :: Divide by zero", "mod.mod.d.d 5.0 0.0")
    };
    format!(
        "{:#x}: {:?} is not translated: every runner raises the error `{error}` for a divisor that is zero after truncation to an integer (cases {case}; {}), the IR cannot raise a GML error, and the divisor is not {divisor}",
        inst.offset,
        inst.opcode,
        super::runner::RESULTS
    )
}

/// Emit the operation a [`BinaryPlan`] names on the popped operands (`a` is the
/// left operand, `b` the right one).
///
/// - `RemTruncate` (GML `div`, Underanalyzer `GMLDivRemainder`): both operands
///   become Int64 (truncation toward zero; a NaN, an infinity and a value outside
///   the Int64 range become `INT64_MIN`), the quotient is the 64-bit truncated
///   division, and the result is read back as a Real. Established on 732 points
///   of the `remx` cases on the Windows bytecode 15, the two Linux bytecode 15
///   and the bytecode 16 runners (`1e19 div 2` is `-4611686018427387904`,
///   `NaN div 3` is `-3074457345618258432`, `9007199254740994 div 3` is
///   `3002399751580331`); `rem.rem.d.d 1099511627776.0 3.0` is `366503875925`,
///   `-7 div 2` is `-3`, in every result file. A divisor that is zero as an Int64
///   is the error `DoRem :: Divide by zero` (`rem.rem.d.d 7.0 0.5`,
///   `rem.rem.d.d 5.0 0.0`, `rem.rem.i.i 5i 0i`, `rem.rem.d.i 7i 0.5`), which
///   the IR cannot raise: the divisor must be a constant that is not. A divisor
///   of -1 is refused on bytecode 17 and for an Int32 dividend (above).
/// - `ModF64`: `rem_f64` (C `fmod`, the sign of the dividend, fractional;
///   `mod.mod.d.d -7.0 2.0` is `-1`, `7.5 mod 2.0` is `1.50`; all six
///   runners). A zero divisor is the error `DoMod :: Divide by zero`
///   (`mod.mod.d.d 5.0 0.0`), so the divisor must be a constant whose magnitude
///   is at least 1 (a divisor between 0 and 1 may be truncated to zero first,
///   which no case tells).
fn emit_binary(
    fb: &mut FunctionBuilder,
    inst: &Instruction,
    plan: BinaryPlan,
    a: ValueId,
    b: ValueId,
    version: datawin::BytecodeVersion,
) -> Result<ValueId, String> {
    let call_err = |e: reincarnate_core::error::CoreError| e.to_string();
    match plan {
        BinaryPlan::F64(name) => fb
            .try_call_named(&format!("{name}_f64"), &[a, b], Type::Float(64))
            .map_err(call_err),
        BinaryPlan::Concat => fb
            .try_call_named("concat_str", &[a, b], Type::String)
            .map_err(call_err),
        BinaryPlan::Wrap32(name) => {
            let left = fb.coerce(a, Type::Int(32));
            let right = fb.coerce(b, Type::Int(32));
            let wrapped = fb
                .try_call_named(&format!("{name}_i32"), &[left, right], Type::Int(32))
                .map_err(call_err)?;
            Ok(fb.coerce(wrapped, Type::Float(64)))
        }
        BinaryPlan::Wrap64(name) => {
            let left = operand_as_int64(fb, a, inst.type2, inst)?;
            let right = operand_as_int64(fb, b, inst.type1, inst)?;
            fb.try_call_named(&format!("{name}_i64"), &[left, right], Type::Int(64))
                .map_err(call_err)
        }
        BinaryPlan::RemTruncate => {
            let runner = super::runner::Runner::of(version).ok_or_else(|| {
                format!(
                    "{:#x}: Rem is not translated: {}",
                    inst.offset,
                    super::runner::unprobed_version(version)
                )
            })?;
            let divisor = constant_number(fb, b)
                .map(real_as_int64)
                .filter(|c| *c != 0)
                .ok_or_else(|| divisor_refusal(inst, "a constant that is not zero as an Int64"))?;
            // `INT64_MIN div -1` is `INT64_MIN` on bytecode 15 and 16 and an
            // error on bytecode 17 (`remx.rem.l.l -9223372036854775808L -1L`);
            // an Int32 dividend `div -1` stops the runner on every runner
            // (`remx.rem.i.i -2147483648i -1i`, a SIGFPE on Linux, an unread
            // dialog on Windows).
            if divisor == -1
                && (runner == super::runner::Runner::Bc17 || inst.type2 == DataType::Int32)
            {
                return Err(format!(
                    "{:#x}: Rem by -1 is not translated: the dividend `INT64_MIN` is the error `DoRem` raises on bytecode 17 and an Int32 minimum stops the runner on every runner (`remx.rem.i.i -2147483648i -1i`, {}), and the IR cannot raise a GML error",
                    inst.offset,
                    super::runner::RESULTS
                ));
            }
            let dividend = fb
                .try_call_named("real_to_int64_f64", &[a], Type::Int(64))
                .map_err(call_err)?;
            let divisor = fb.const_int64(divisor);
            let quotient = fb
                .try_call_named("div_i64", &[dividend, divisor], Type::Int(64))
                .map_err(call_err)?;
            // The result is read back as a Real.
            Ok(fb.coerce(quotient, Type::Float(64)))
        }
        BinaryPlan::RemInt64 => {
            use super::runner::Runner;
            // The bytecode 15 runners disagree with each other for an Int64
            // operand (`remx.rem.l.l 9223372036854775807L -1L` and
            // `-9223372036854775807L 2L` differ between the 1.0.0.1757 build and
            // the others), so the rule is not established for them.
            let Some(runner @ (Runner::Bc16 | Runner::Bc17)) = Runner::of(version) else {
                return Err(format!(
                    "{:#x}: Rem on Int64 operands is not translated: the bytecode 15 runners disagree on it (the 1.0.0.1757 build differs from the others, {}) and other bytecode versions were not run",
                    inst.offset,
                    super::runner::RESULTS
                ));
            };
            let usable = constant_int64(fb, b)
                .is_some_and(|c| c != 0 && (c != -1 || runner == Runner::Bc16));
            if !usable {
                return Err(divisor_refusal(
                    inst,
                    "an Int64 constant other than 0 (and -1 on bytecode 17)",
                ));
            }
            fb.try_call_named("div_i64", &[a, b], Type::Int(64))
                .map_err(call_err)
        }
        BinaryPlan::ModF64 => {
            let usable = constant_number(fb, b).is_some_and(|c| c.is_finite() && c.abs() >= 1.0);
            if !usable {
                return Err(divisor_refusal(
                    inst,
                    "a constant with a magnitude of at least 1",
                ));
            }
            fb.try_call_named("rem_f64", &[a, b], Type::Float(64))
                .map_err(call_err)
        }
    }
}

/// Emit a binary bitwise operation (`bitand`, `bitor`, `bitxor`, `shl`, `shr`).
///
/// An instruction with an `Int64` operand type is a 64-bit operation
/// ([`emit_gml_bitwise_int64`]). Any other is computed at 32 bits, through the
/// `{op}_i32` core builtins (TODO.md: the manual says every bitwise operation
/// returns a 64-bit integer, which this path does not honour).
fn emit_gml_bitwise(
    fb: &mut FunctionBuilder,
    inst: &Instruction,
    op: &str,
    a: ValueId,
    b: ValueId,
    version: datawin::BytecodeVersion,
    platform: Option<super::runner::Platform>,
) -> Result<ValueId, String> {
    if inst.type1 == DataType::Int64 || inst.type2 == DataType::Int64 {
        return emit_gml_bitwise_int64(fb, inst, op, a, b, version, platform);
    }
    let ret_ty = datatype_to_ir_type(inst.type1, inst, fb)?;
    emit_gml_bitwise_i32(fb, op, a, b, ret_ty)
}

/// Emit a binary bitwise builtin using the `_i32` core variant, inserting
/// Float(64) <-> Int(32) coercions when the GML source type is Real (Float64).
///
/// GML performs bitwise operations on Reals via implicit ToInt32 coercion:
/// `a & b` is semantically `float((int(a)) & (int(b)))`.  The core IR only
/// provides `{op}_i32` (integer semantics); the coercions are
/// GML-specific and belong here in the frontend.
fn emit_gml_bitwise_i32(
    fb: &mut FunctionBuilder,
    op: &str,
    a: ValueId,
    b: ValueId,
    ret_ty: Type,
) -> Result<ValueId, String> {
    let needs_coerce = matches!(ret_ty, Type::Float(64));
    let (a_i, b_i) = if needs_coerce {
        (fb.coerce(a, Type::Int(32)), fb.coerce(b, Type::Int(32)))
    } else {
        (a, b)
    };
    let r_i = fb
        .try_call_named(&format!("{op}_i32"), &[a_i, b_i], Type::Int(32))
        .map_err(|e| e.to_string())?;
    Ok(if needs_coerce {
        fb.coerce(r_i, Type::Float(64))
    } else {
        r_i
    })
}

/// An operand of a 64-bit bitwise instruction as an `Int(64)` value.
///
/// An `Int64` operand is one already. An `Int32` or `Int16` operand is a whole
/// number in the range of a 32-bit integer (held in a Real-typed slot), so its
/// conversion is exact. No other conversion is translated: a `Double`'s
/// conversion to 64 bits (GameMaker-HTML5 `yyGetInt64`: `Long.fromValue`) is
/// not implemented (TODO.md), and the rest are only known at run time or are
/// not numbers.
fn operand_as_int64(
    fb: &mut FunctionBuilder,
    val: ValueId,
    dt: DataType,
    inst: &Instruction,
) -> Result<ValueId, String> {
    match dt {
        DataType::Int64 => Ok(val),
        DataType::Int32 | DataType::Int16 => {
            let narrow = fb.coerce(val, Type::Int(32));
            Ok(fb.coerce(narrow, Type::Int(64)))
        }
        _ => Err(format!(
            "{:#x}: {:?} with an Int64 and a {:?} operand is not translated: only an Int32, Int16 or Int64 operand converts to 64 bits exactly",
            inst.offset, inst.opcode, dt
        )),
    }
}

/// Emit a 64-bit bitwise operation on `Int(64)` operands.
///
/// The manual (`Data_Types.htm`) says every bitwise operation returns a 64-bit
/// integer.
///
/// - `bitand`, `bitor`, `bitxor`: the 64-bit builtin of the same name.
/// - `shl` and `shr` follow the runner of the input file's bytecode version
///   (`shiftc`, `shiftbig` and `shiftsweep` rows of
///   `docs/gamemaker-runner-probes/results/*.tsv`; `shr` is arithmetic, `-5 >> 1`
///   is `-3` on every runner, `shift.shr.l.l -5L 1L`):
///   - bytecode 16 and 17: the count is taken modulo 64, negative counts
///     included (`x << (n & 63)`, `x >> (n & 63)`; all 1188 points of the sweep
///     on each of the five runners), which is the `shl_i64` / `shr_i64`
///     builtin.
///   - bytecode 15: with `b` the low 8 bits of the count read as unsigned
///     (`n & 0xFF`), `b >= 64` gives 0 for `<<` and `x << b` otherwise (all
///     1188 sweep points). For `>>` the same `b >= 64` gives the sign fill
///     (`-1`) of a negative operand; the sweep used `-8` only, so a
///     non-negative operand was not measured, and `>>` is translated on
///     bytecode 15 only for a constant count with `b < 64`, where the result
///     is `x >> b`.
///   - any other bytecode version was not measured and is refused.
fn emit_gml_bitwise_int64(
    fb: &mut FunctionBuilder,
    inst: &Instruction,
    op: &str,
    a: ValueId,
    b: ValueId,
    version: datawin::BytecodeVersion,
    ctx_platform: Option<super::runner::Platform>,
) -> Result<ValueId, String> {
    // `Type1` is the right operand, `Type2` the left.
    if matches!(op, "shl" | "shr") && inst.type1 != inst.type2 {
        // `shift.shr.i.l -5L 1i` (an Int64 shifted by an Int32 count) is
        // `4294967293` on every runner: the 32-bit result `-3` zero-extended,
        // not the 64-bit `-3`. No other mixed shift was run.
        return Err(format!(
            "{:#x}: {} with operand types {:?} (count) and {:?} (value) is not translated: the runners do not shift an Int64 by an Int32 count as 64-bit integers (`shift.shr.i.l -5L 1i` is 4294967293 on all six, {}), and the other mixed shifts were not run",
            inst.offset,
            if op == "shl" { "Shl" } else { "Shr" },
            inst.type1,
            inst.type2,
            super::runner::RESULTS
        ));
    }
    let left = operand_as_int64(fb, a, inst.type2, inst)?;
    let right = operand_as_int64(fb, b, inst.type1, inst)?;
    match op {
        "bitand" | "bitor" | "bitxor" => fb
            .try_call_named(&format!("{op}_i64"), &[left, right], Type::Int(64))
            .map_err(|e| e.to_string()),
        "shl" | "shr" => {
            use super::runner::{unprobed_version, Runner, RESULTS};
            let builtin = format!("{op}_i64");
            match Runner::of(version) {
                Some(Runner::Bc16 | Runner::Bc17) => fb
                    .try_call_named(&builtin, &[left, right], Type::Int(64))
                    .map_err(|e| e.to_string()),
                Some(Runner::Bc15) if ctx_platform != Some(super::runner::Platform::Windows) => {
                    Err(format!(
                        "{:#x}: {} on an Int64 operand is not translated on bytecode 15: the low-byte count rule was measured on the Windows bytecode 15 runner only (`shiftsweep` rows of {RESULTS}); the Linux bytecode 15 runners were not run for shifts, and the platform of the input is {}",
                        inst.offset,
                        if op == "shl" { "Shl" } else { "Shr" },
                        match ctx_platform {
                            Some(p) => format!("{p:?}"),
                            None => "not given".to_string(),
                        }
                    ))
                }
                Some(Runner::Bc15) if op == "shl" => {
                    let low_byte = fb.const_int64(0xFF);
                    let count = fb
                        .try_call_named("bitand_i64", &[right, low_byte], Type::Int(64))
                        .map_err(|e| e.to_string())?;
                    let sixty_four = fb.const_int64(64);
                    let too_large = fb.cmp(CmpKind::Ge, count, sixty_four);
                    let shifted = fb
                        .try_call_named("shl_i64", &[left, count], Type::Int(64))
                        .map_err(|e| e.to_string())?;
                    let zero = fb.const_int64(0);
                    Ok(fb.select(too_large, zero, shifted, Type::Int(64)))
                }
                Some(Runner::Bc15) => {
                    let count_in_range = constant_int64(fb, right).is_some_and(|n| n & 0xFF < 64);
                    if !count_in_range {
                        return Err(format!(
                            "{:#x}: Shr on an Int64 operand is not translated on bytecode 15: with the low 8 bits of the count at least 64 the runner gives the sign fill, which was measured for a negative left operand only (`shiftsweep` rows of {RESULTS}), and the count is not a constant below 64",
                            inst.offset
                        ));
                    }
                    fb.try_call_named(&builtin, &[left, right], Type::Int(64))
                        .map_err(|e| e.to_string())
                }
                None => Err(format!(
                    "{:#x}: {} on an Int64 operand is not translated: {}",
                    inst.offset,
                    if op == "shl" { "Shl" } else { "Shr" },
                    unprobed_version(version)
                )),
            }
        }
        _ => Err(format!(
            "{:#x}: {op} is not a 64-bit bitwise operation",
            inst.offset
        )),
    }
}

// ============================================================
// Bitwise, boolean, comparison
// ============================================================

/// Handle And, Or, Xor, Shl, Shr, Cmp.
///
/// Like arithmetic ops, the result size is max(type1, type2) to correctly
/// model the VM stack slot size for subsequent Dup instructions.
fn translate_bitwise_cmp_op(
    inst: &Instruction,
    fb: &mut FunctionBuilder,
    stack: &mut Vec<ValueId>,
    gml_sizes: &mut HashMap<ValueId, u8>,
    rt_val: ValueId,
    ctx: &TranslateCtx,
) -> Result<(), String> {
    let result_units = gml_slot_units(inst.type1).max(gml_slot_units(inst.type2));

    match inst.opcode {
        Opcode::And => {
            let b = pop(stack, inst)?;
            let a = pop(stack, inst)?;
            // GML uses one And opcode for both `&&` (Bool operands) and `&` (Int operands).
            let r = if inst.type1 == DataType::Bool {
                fb.try_call_named("and_bool", &[a, b], Type::Bool)
                    .map_err(|e| e.to_string())?
            } else {
                emit_gml_bitwise(fb, inst, "bitand", a, b, ctx.bytecode_version, ctx.platform)?
            };
            gml_sizes.insert(r, result_units);
            stack.push(r);
        }
        Opcode::Or => {
            let b = pop(stack, inst)?;
            let a = pop(stack, inst)?;
            // GML uses one Or opcode for both `||` (Bool operands) and `|` (Int operands).
            let r = if inst.type1 == DataType::Bool {
                fb.try_call_named("or_bool", &[a, b], Type::Bool)
                    .map_err(|e| e.to_string())?
            } else {
                emit_gml_bitwise(fb, inst, "bitor", a, b, ctx.bytecode_version, ctx.platform)?
            };
            gml_sizes.insert(r, result_units);
            stack.push(r);
        }
        Opcode::Xor => {
            let b = pop(stack, inst)?;
            let a = pop(stack, inst)?;
            let r = emit_gml_bitwise(fb, inst, "bitxor", a, b, ctx.bytecode_version, ctx.platform)?;
            gml_sizes.insert(r, result_units);
            stack.push(r);
        }
        Opcode::Shl => {
            let b = pop(stack, inst)?;
            let a = pop(stack, inst)?;
            let r = emit_gml_bitwise(fb, inst, "shl", a, b, ctx.bytecode_version, ctx.platform)?;
            gml_sizes.insert(r, result_units);
            stack.push(r);
        }
        Opcode::Shr => {
            let b = pop(stack, inst)?;
            let a = pop(stack, inst)?;
            let r = emit_gml_bitwise(fb, inst, "shr", a, b, ctx.bytecode_version, ctx.platform)?;
            gml_sizes.insert(r, result_units);
            stack.push(r);
        }
        Opcode::Cmp => {
            let Operand::Comparison(kind) = inst.operand else {
                return Err(format!(
                    "{:#x}: Cmp without comparison operand",
                    inst.offset
                ));
            };
            let cmp_kind = match kind {
                ComparisonKind::Less => CmpKind::Lt,
                ComparisonKind::LessEqual => CmpKind::Le,
                ComparisonKind::Equal => CmpKind::Eq,
                ComparisonKind::NotEqual => CmpKind::Ne,
                ComparisonKind::GreaterEqual => CmpKind::Ge,
                ComparisonKind::Greater => CmpKind::Gt,
            };
            // `Type1` is the right operand, `Type2` the left (Underanalyzer
            // `BytecodeContext.Emit`: `rightType, leftType`); the left operand
            // was pushed first, so it is popped second.
            let is_real =
                |dt: DataType| matches!(dt, DataType::Double | DataType::Int32 | DataType::Int16);
            let b = pop(stack, inst)?;
            let a = pop(stack, inst)?;
            let r = if is_real(inst.type1) && is_real(inst.type2) {
                // Two numbers, compared with the epsilon of `math_set_epsilon`,
                // read from the runtime instance (`eps_*_f64`, see
                // `runtime_bodies`). An `Int32`/`Int16` operand is a whole number.
                // Bytecode 15 and 16 (all four runners that were run): a NaN
                // difference makes every comparison false (`cmpx.cmp.*` cases).
                // Bytecode 17 follows no rule found for a NaN or an infinity
                // (`NaN != x` is false but `NaN != NaN` true, `NaN >= NaN` true,
                // 64 of 618 points unexplained by the best model), so it is
                // translated for operands that cannot be either: a whole number
                // or a finite constant. Other bytecode versions were not run.
                use super::runner::Runner;
                match Runner::of(ctx.bytecode_version) {
                    Some(Runner::Bc15 | Runner::Bc16) => {}
                    Some(Runner::Bc17) => {
                        let finite = |fb: &FunctionBuilder, dt: DataType, v: ValueId| {
                            matches!(dt, DataType::Int32 | DataType::Int16)
                                || constant_number(fb, v).is_some_and(f64::is_finite)
                        };
                        if !(finite(fb, inst.type1, b) && finite(fb, inst.type2, a)) {
                            return Err(format!(
                                "{:#x}: Cmp {kind:?} on {:?} and {:?} operands is not translated: the bytecode 17 runners follow no rule that was found for a NaN or an infinity (`cmpx.cmp.*` cases: `NaN != NaN` is true but `NaN != 1.0` false, `NaN >= NaN` true, `inf != inf` false; {}), and an operand is neither a whole number nor a finite constant",
                                inst.offset,
                                inst.type1,
                                inst.type2,
                                super::runner::RESULTS
                            ));
                        }
                    }
                    None => {
                        return Err(format!(
                            "{:#x}: Cmp {kind:?} on numbers is not translated: {}",
                            inst.offset,
                            super::runner::unprobed_version(ctx.bytecode_version)
                        ))
                    }
                }
                fb.try_call_named(
                    crate::runtime_bodies::epsilon_comparison_name(cmp_kind),
                    &[rt_val, a, b],
                    Type::Bool,
                )
                .map_err(|e| e.to_string())?
            } else if inst.type1 == DataType::String && inst.type2 == DataType::String {
                // Two strings: equal iff identical, otherwise ordered by the
                // target's string order (GameMaker-HTML5 `yyCompareVal`, string
                // branch: `===`, then `>`; no epsilon). Measured on every runner:
                // `cmp.cmp.Equal.s.s "abc" "abc"`, `cmp.cmp.Less.s.s "abc" "abd"`
                // and `"B" "a"` are all true.
                fb.cmp(cmp_kind, a, b)
            } else if string_against_number(inst) {
                string_number_cmp(fb, inst, kind, ctx.bytecode_version)?
            } else {
                return Err(cmp_refusal(inst, kind));
            };
            // The result of a comparison is a Boolean stack slot (Underanalyzer
            // `BinaryResultWith`, `Opcode.Compare`).
            gml_sizes.insert(r, gml_slot_units(DataType::Bool));
            stack.push(r);
        }
        _ => unreachable!(),
    }
    Ok(())
}

/// Whether a comparison is between a String and a number the probes ran
/// (`Int32` or `Double`, on either side).
fn string_against_number(inst: &Instruction) -> bool {
    let number = |dt: DataType| matches!(dt, DataType::Int32 | DataType::Double);
    (inst.type1 == DataType::String && number(inst.type2))
        || (inst.type2 == DataType::String && number(inst.type1))
}

/// `==` and `<` of a String against a number.
///
/// Bytecode 15 and 16 (`cmp.cmp.Equal.i.s "5" 5i`, `cmp.cmp.Equal.s.i 5i "5"`,
/// `cmp.cmp.Equal.d.s "5" 5.0`, `cmp.cmp.Equal.i.s "abc" 0i`,
/// `cmp.cmp.Less.s.i 5i "abc"`, `cmp.cmp.Less.i.s "abc" 5i`,
/// `cmp.cmp.Less.i.s "5" 10i`, `cmp.cmp.Less.s.i 10i "5"`): always false, no
/// error. The other four kinds were not run. The operands have no side effect.
///
/// Bytecode 17 (all four runtime versions): the String is parsed as a number
/// (`"5" == 5` is true, `"5" < 10` is true, `10 < "5"` is false) and a String
/// that is not a number is an error for `<` (`unable to convert string "abc" to
/// int64` typed, `to float` through Variable) and false for `==`
/// (`"abc" == 0`); which strings count as numbers beyond the ones tried is not
/// established, and the error cannot be raised.
fn string_number_cmp(
    fb: &mut FunctionBuilder,
    inst: &Instruction,
    kind: ComparisonKind,
    version: datawin::BytecodeVersion,
) -> Result<ValueId, String> {
    use super::runner::{unprobed_version, Runner, RESULTS};
    let (left, right) = (inst.type2, inst.type1);
    match Runner::of(version) {
        Some(Runner::Bc15 | Runner::Bc16)
            if matches!(kind, ComparisonKind::Less | ComparisonKind::Equal) =>
        {
            Ok(fb.const_bool(false))
        }
        Some(Runner::Bc15 | Runner::Bc16) => Err(format!(
            "{:#x}: Cmp {kind:?} on {left:?} and {right:?} operands is not translated: only `==` and `<` of a String against a number were run on the bytecode {} runner ({RESULTS})",
            inst.offset, version.0
        )),
        Some(Runner::Bc17) => Err(format!(
            "{:#x}: Cmp {kind:?} on {left:?} and {right:?} operands is not translated: the bytecode 17 runners parse the String as a number (`\"5\" == 5` is true) and raise `unable to convert string \"<the string>\" to int64` for `5 < \"abc\"`, and the IR cannot raise a GML error ({RESULTS})",
            inst.offset
        )),
        None => Err(format!(
            "{:#x}: Cmp {kind:?} on {left:?} and {right:?} operands is not translated: {}",
            inst.offset,
            unprobed_version(version)
        )),
    }
}

/// Why a comparison between these operand types is refused.
fn cmp_refusal(inst: &Instruction, kind: ComparisonKind) -> String {
    let (t1, t2) = (inst.type1, inst.type2);
    let why = if t1 == DataType::Variable || t2 == DataType::Variable {
        // The runners decide a comparison of values of different kinds by
        // rules of their own (a String is parsed as a number on bytecode 17
        // and never equal on 15 and 16) and raise an error for some; a
        // Variable holds a value of a type only known at run time, and the IR
        // cannot raise a GML error.
        "a Variable operand holds a value of a type only known at run time; the rule for operands of different types is runner specific and some are a GML error"
    } else {
        "it was not run on a real runner (Bool, Int64, Float and String against anything but an Int32 or Double are not covered)"
    };
    format!(
        "{:#x}: Cmp {kind:?} on {t1:?} and {t2:?} operands is not translated: {why}",
        inst.offset
    )
}

// ============================================================
// Control flow
// ============================================================

/// Handle B, Bt, Bf, Ret, Exit.
#[allow(clippy::too_many_arguments)]
fn translate_control_flow_op(
    inst: &Instruction,
    instructions: &[Instruction],
    inst_idx: usize,
    fb: &mut FunctionBuilder,
    stack: &mut Vec<ValueId>,
    block_map: &HashMap<usize, BlockId>,
    terminated: &mut bool,
    block_entry_depths: &HashMap<usize, usize>,
    with_exit_offset: Option<usize>,
) -> Result<(), String> {
    match inst.opcode {
        Opcode::B => {
            if let Operand::Branch(offset) = inst.operand {
                check_branch_leaves_unit(inst, offset, instructions, with_exit_offset)?;
                let (target_off, target) = resolve_branch_target(inst, offset, block_map)?;
                let depth = block_entry_depths.get(&target_off).copied().unwrap_or(0);
                let args = get_branch_args(stack, depth);
                fb.br(target, &args).map_err(|e| e.to_string())?;
                *terminated = true;
            }
        }
        Opcode::Bt => {
            translate_conditional_branch(
                inst,
                instructions,
                inst_idx,
                fb,
                stack,
                block_map,
                terminated,
                block_entry_depths,
                true, // branch_on_true
                with_exit_offset,
            )?;
        }
        Opcode::Bf => {
            translate_conditional_branch(
                inst,
                instructions,
                inst_idx,
                fb,
                stack,
                block_map,
                terminated,
                block_entry_depths,
                false, // branch_on_false
                with_exit_offset,
            )?;
        }
        Opcode::Ret => {
            let val = pop(stack, inst)?;
            fb.ret(Some(val));
            *terminated = true;
        }
        Opcode::Exit => {
            fb.ret(None);
            *terminated = true;
        }
        _ => unreachable!(),
    }
    Ok(())
}

/// A branch target outside the code being translated is only meaningful in a
/// with-body closure, and only when it is the with-block's own exit (the
/// closure then returns). Any other target out of the unit is a `break` out of
/// the with-block, which the closure translation cannot express.
fn check_branch_leaves_unit(
    inst: &Instruction,
    offset: i32,
    instructions: &[Instruction],
    with_exit_offset: Option<usize>,
) -> Result<(), String> {
    let target = (inst.offset as i64 + offset as i64) as usize;
    if instructions.iter().any(|i| i.offset == target) {
        return Ok(());
    }
    match with_exit_offset {
        Some(exit) if exit == target => Ok(()),
        Some(exit) => Err(format!(
            "{:#x}: {:?} branches to {target:#x}, outside the with-body and not its exit {exit:#x} (break out of a with-block is not translated)",
            inst.offset, inst.opcode
        )),
        None => Ok(()),
    }
}

/// Shared logic for Bt and Bf conditional branches.
///
/// When `branch_on_true` is true, the branch target is the "then" arm (Bt semantics).
/// When false, the fall-through is the "then" arm (Bf semantics).
///
/// Running off the end of the code (no next instruction) ends the function, as
/// in the GML VM; any other failure to resolve a successor is an error.
#[allow(clippy::too_many_arguments)]
fn translate_conditional_branch(
    inst: &Instruction,
    instructions: &[Instruction],
    inst_idx: usize,
    fb: &mut FunctionBuilder,
    stack: &mut Vec<ValueId>,
    block_map: &HashMap<usize, BlockId>,
    terminated: &mut bool,
    block_entry_depths: &HashMap<usize, usize>,
    branch_on_true: bool,
    with_exit_offset: Option<usize>,
) -> Result<(), String> {
    if let Operand::Branch(offset) = inst.operand {
        let cond = pop(stack, inst)?;
        check_branch_leaves_unit(inst, offset, instructions, with_exit_offset)?;
        let branch_target = resolve_branch_target(inst, offset, block_map)?;
        let fall_target = if inst_idx + 1 < instructions.len() {
            Some(resolve_fallthrough(instructions, inst_idx, block_map)?)
        } else {
            None
        };
        // For Bt: then=branch, else=fall-through.
        // For Bf: then=fall-through, else=branch.
        let (then_target, else_target) = if branch_on_true {
            (Some(branch_target), fall_target)
        } else {
            (fall_target, Some(branch_target))
        };
        match (then_target, else_target) {
            (Some((then_off, then_blk)), Some((else_off, else_blk))) => {
                let then_args = get_branch_args(
                    stack,
                    block_entry_depths.get(&then_off).copied().unwrap_or(0),
                );
                let else_args = get_branch_args(
                    stack,
                    block_entry_depths.get(&else_off).copied().unwrap_or(0),
                );
                fb.br_if(cond, then_blk, &then_args, else_blk, &else_args)
                    .map_err(|e| e.to_string())?;
            }
            (Some((off, blk)), None) => {
                let ret_blk = fb.create_block();
                fb.br_if(
                    cond,
                    blk,
                    &get_branch_args(stack, block_entry_depths.get(&off).copied().unwrap_or(0)),
                    ret_blk,
                    &[],
                )
                .map_err(|e| e.to_string())?;
                fb.switch_to_block(ret_blk);
                fb.ret(None);
            }
            (None, Some((off, blk))) => {
                let ret_blk = fb.create_block();
                fb.br_if(
                    cond,
                    ret_blk,
                    &[],
                    blk,
                    &get_branch_args(stack, block_entry_depths.get(&off).copied().unwrap_or(0)),
                )
                .map_err(|e| e.to_string())?;
                fb.switch_to_block(ret_blk);
                fb.ret(None);
            }
            (None, None) => unreachable!("a conditional branch always has a branch target"),
        }
        *terminated = true;
    }
    Ok(())
}

// ============================================================
// Stack management
// ============================================================

/// Handle Popz, Dup.
fn translate_stack_op(
    inst: &Instruction,
    _fb: &mut FunctionBuilder,
    stack: &mut Vec<ValueId>,
    gml_sizes: &mut HashMap<ValueId, u8>,
    compound_popaf_pending: &mut bool,
) -> Result<(), String> {
    match inst.opcode {
        Opcode::Popz => {
            let _ = pop(stack, inst)?;
        }
        Opcode::Dup => {
            if let Operand::Dup(n) = inst.operand {
                // dup_extra is the high byte of the 16-bit operand. In GMS2.3+ (bc >= 17),
                // a non-zero dup_extra signals swap/no-op modes. On older versions this byte
                // is always zero, so this interpretation is safe unconditionally.
                let dup_extra = (n >> 8) & 0xFF;
                let dup_size = (n & 0xFF) as usize;
                if dup_extra != 0 {
                    // GMS2.3+ extended Dup encoding (DupExtra != 0).  Used in two cases:
                    //
                    // 1. Struct swap marker (type=Variable, dup_size=0): pure no-op in the VM.
                    //
                    // 2. Byte-reorder swap (dup_size > 0): the GML VM uses this before popaf
                    //    in compound array writes (e.g. `arr[i] -= 2`).  The pattern is:
                    //      Dup(normal)  → copies arr+i to top; originals stay below
                    //      pushaf       → pops copies, pushes arr[i]; originals still below
                    //      <arithmetic> → pushes new_value on top
                    //      Dup(swap)    → ← here; stack is [..., arr, i, new_value]
                    //      popaf        → needs (value=top, index=next, array=below)
                    //    At Dup(swap) time the logical stack order is [..., ARRAY, INDEX, VALUE].
                    //    The GML VM reorders bytes because Variable is 16 bytes while the
                    //    computed result may be 4 bytes, so fixed-size popaf needs the bytes
                    //    shuffled.  Our logical ValueId stack has no byte-size issue, BUT the
                    //    compound stack order (ARRAY below INDEX) is the REVERSE of the simple
                    //    write order (INDEX below ARRAY).  Set a flag so popaf knows to swap.
                    if dup_size > 0 {
                        *compound_popaf_pending = true;
                    }
                } else {
                    // Normal dup: duplicate (dup_size + 1) * type_unit units from stack top.
                    let type_unit = gml_slot_units(inst.type1) as usize;
                    let total_units = (dup_size + 1) * type_unit;

                    // Count backwards from stack top to find how many items
                    // correspond to total_units.
                    let mut units_remaining = total_units;
                    let mut item_count = 0;
                    for &v in stack.iter().rev() {
                        if units_remaining == 0 {
                            break;
                        }
                        let item_units = gml_sizes.get(&v).copied().unwrap_or(1) as usize;
                        if item_units > units_remaining {
                            // Item is larger than remaining units — this shouldn't
                            // happen with well-formed bytecode. Include it anyway.
                            item_count += 1;
                            break;
                        }
                        units_remaining -= item_units;
                        item_count += 1;
                    }

                    if stack.len() < item_count {
                        return Err(format!(
                            "{:#x}: Dup({}) on stack of depth {} (need {} items for {} units)",
                            inst.offset,
                            dup_size,
                            stack.len(),
                            item_count,
                            total_units
                        ));
                    }
                    let start = stack.len() - item_count;
                    let to_dup: Vec<ValueId> = stack[start..].to_vec();
                    for &v in &to_dup {
                        stack.push(v);
                    }
                }
            } else {
                if stack.is_empty() {
                    return Err(format!("{:#x}: Dup(0) on stack of depth 0", inst.offset));
                }
                let v = *stack.last().unwrap();
                stack.push(v);
            }
        }
        _ => unreachable!(),
    }
    Ok(())
}

// ============================================================
// Function calls
// ============================================================

/// Handle Call, CallV.
#[allow(clippy::too_many_arguments)]
fn translate_call_op(
    inst: &Instruction,
    instructions: &[Instruction],
    inst_idx: usize,
    fb: &mut FunctionBuilder,
    stack: &mut Vec<ValueId>,
    locals: &HashMap<String, ValueId>,
    ctx: &TranslateCtx,
    gml_sizes: &mut HashMap<ValueId, u8>,
    global_scope_on_stack: &mut bool,
    rt_val: ValueId,
) -> Result<(), String> {
    match inst.opcode {
        Opcode::Call => {
            if let Operand::Call { function_id, argc } = inst.operand {
                let func_name = ctx
                    .func_ref_map
                    .get(&ctx.code_ref(inst.offset))
                    .and_then(|&idx| ctx.function_names.get(&(idx as u32)))
                    .cloned()
                    .ok_or_else(|| {
                        format!(
                            "{:#x}: Call references function id {function_id}, which the FUNC chunk does not resolve",
                            inst.offset
                        )
                    })?;

                // GMS2.3+ internal built-in functions — resolve to IR values directly.
                // @@This@@ returns the calling instance (self). Replacing it with the
                // self parameter avoids emitting a `this` expression in free functions
                // (which have no implicit `this` binding).
                if func_name == "@@This@@" && argc == 0 {
                    let val = if let Some(&slot) = locals.get("__with_self__") {
                        let ty = fb.fresh_var();
                        fb.load(slot, ty)
                    } else if ctx.has_self {
                        ctx.self_param(fb)
                    } else {
                        return Err(format!(
                            "{:#x}: @@This@@ in code that has no self",
                            inst.offset
                        ));
                    };
                    gml_sizes.insert(val, 4);
                    stack.push(val);
                    return Ok(());
                }

                // @@Global@@ returns the global scope. Push the call result
                // (which the backend rewrites to `global`) and set the flag
                // so the PushI -9 skip fires for InstanceType::Stacktop too.
                if func_name == "@@Global@@" && argc == 0 {
                    let ty = fb.fresh_var();
                    let result = fb
                        .try_call_named("@@Global@@", &[], ty)
                        .map_err(|e| e.to_string())?;
                    gml_sizes.insert(result, 4);
                    stack.push(result);
                    *global_scope_on_stack = true;
                    return Ok(());
                }

                // max(a, b, ...) — fold into binary max_f64 calls.
                if func_name == "max" && argc >= 1 {
                    let mut popped: Vec<ValueId> = (0..argc)
                        .map(|_| pop(stack, inst))
                        .collect::<Result<_, _>>()?;
                    popped.reverse(); // restore source order
                    let result = if popped.len() == 1 {
                        popped[0]
                    } else {
                        let mut acc = fb
                            .try_call_named("max_f64", &[popped[0], popped[1]], Type::Float(64))
                            .map_err(|e| e.to_string())?;
                        for &next in &popped[2..] {
                            acc = fb
                                .try_call_named("max_f64", &[acc, next], Type::Float(64))
                                .map_err(|e| e.to_string())?;
                        }
                        acc
                    };
                    gml_sizes.insert(result, 4);
                    stack.push(result);
                    return Ok(());
                }

                // min(a, b, ...) — fold into binary min_f64 calls.
                if func_name == "min" && argc >= 1 {
                    let mut popped: Vec<ValueId> = (0..argc)
                        .map(|_| pop(stack, inst))
                        .collect::<Result<_, _>>()?;
                    popped.reverse(); // restore source order
                    let result = if popped.len() == 1 {
                        popped[0]
                    } else {
                        let mut acc = fb
                            .try_call_named("min_f64", &[popped[0], popped[1]], Type::Float(64))
                            .map_err(|e| e.to_string())?;
                        for &next in &popped[2..] {
                            acc = fb
                                .try_call_named("min_f64", &[acc, next], Type::Float(64))
                                .map_err(|e| e.to_string())?;
                        }
                        acc
                    };
                    gml_sizes.insert(result, 4);
                    stack.push(result);
                    return Ok(());
                }

                // mean(a, b, ...) — sum via add_f64 fold, divide by count.
                if func_name == "mean" && argc >= 1 {
                    let mut popped: Vec<ValueId> = (0..argc)
                        .map(|_| pop(stack, inst))
                        .collect::<Result<_, _>>()?;
                    popped.reverse(); // restore source order
                    let result = if popped.len() == 1 {
                        popped[0]
                    } else {
                        let mut sum = fb
                            .try_call_named("add_f64", &[popped[0], popped[1]], Type::Float(64))
                            .map_err(|e| e.to_string())?;
                        for &next in &popped[2..] {
                            sum = fb
                                .try_call_named("add_f64", &[sum, next], Type::Float(64))
                                .map_err(|e| e.to_string())?;
                        }
                        let count = fb.const_float(argc as f64);
                        fb.try_call_named("div_f64", &[sum, count], Type::Float(64))
                            .map_err(|e| e.to_string())?
                    };
                    gml_sizes.insert(result, 4);
                    stack.push(result);
                    return Ok(());
                }

                // @@NewGMLArray@@(v0, v1, ...) — array literal `[v0, v1, ...]`.
                //
                // Lowered to `Op::ArrayInit` rather than a call: the element type
                // is per-literal, which one shared function signature cannot
                // carry. The element type is a fresh inference variable, so it is
                // solved from the elements rather than fixed here; if nothing
                // resolves it, `ValidateNoEscapedTypeVars` reports it.
                //
                // Like every GML call, the compiler pushes the elements last to
                // first, so popping yields them in source order. Verified against
                // Dead Estate `outline_start`: the fallback literal is pushed
                // `1, 1, 0, 0`, and the code that follows reads `uvs[3]`..`uvs[0]`
                // as `shader_set_uniform_f` arguments 5..2, matching the
                // `sprite_get_uvs` result `[u0, v0, u1, v1]` the other branch
                // assigns to the same variable (so the literal is `[0, 0, 1, 1]`).
                if func_name == "@@NewGMLArray@@" {
                    let elements: Vec<ValueId> = (0..argc)
                        .map(|_| pop(stack, inst))
                        .collect::<Result<_, _>>()?;
                    let elem_ty = fb.fresh_var();
                    let result = fb.array_init(&elements, elem_ty);
                    gml_sizes.insert(result, 4); // Call returns Variable (16 bytes)
                    stack.push(result);
                    return Ok(());
                }

                // @@NewGMLObject@@(ctor_ref, args...) — GMS2.3+ `new Ctor(args)`.
                //
                // The compiler pushes the constructor's function reference as the
                // LAST value before the call (so it is the first value popped
                // here), immediately preceded (modulo an intervening `Conv`) by a
                // literal `Push` instruction whose absolute address is itself an
                // occurrence in the target function's FUNC-chunk occurrence chain
                // — the exact same address-based resolution `func_ref_map` already
                // provides for `Call`/`pushref` targets elsewhere in this file.
                // Verified against Dead Estate disassembly: every `new ColorSwap(...)`
                // call site shows `Push <raw> ; Conv ; Call @@NewGMLObject@@`, where
                // `<raw>` decodes as data-plane garbage (GMS2.3+ overwrites the
                // operand bits with linked-list offsets) but `func_ref_map` resolves
                // the Push instruction's own address to `gml_Script_ColorSwap`.
                //
                // This narrow shape check (`Push; [Conv]; Call`) intentionally does
                // NOT match the GMS2.3 anonymous-struct-literal idiom, where the
                // value feeding `@@NewGMLObject@@` is the result of a `method(...)`
                // call (a bound-closure value), not a bare preceding literal push.
                // That case, and any other site whose constructor does not resolve,
                // is an error.
                if func_name == "@@NewGMLObject@@" {
                    let mut probe = inst_idx;
                    let mut push_inst = None;
                    while probe > 0 {
                        probe -= 1;
                        let candidate = &instructions[probe];
                        if candidate.opcode == Opcode::Conv {
                            continue;
                        }
                        // Require a bare integer-literal push (`Operand::Int16`/
                        // `Int32`) — the exact shape a GMS2.3+ constructor
                        // reference takes (verified against Dead Estate
                        // disassembly). A `Push` of a `Variable` (e.g.
                        // `static.argumentN`, a cached closure re-load) is NOT
                        // this idiom: its address is not itself a FUNC-chunk
                        // occurrence, and even where `func_ref_map` happens to
                        // return a hit for that address it is not the
                        // constructor being invoked here — false positives
                        // observed in Dead Estate (`anon@6405@TextPiece@scrStrings`,
                        // a struct field initialized from `static.argument0`,
                        // wrongly resolved to an unrelated script name before
                        // this check was added).
                        if matches!(
                            candidate.opcode,
                            Opcode::Push
                                | Opcode::PushI
                                | Opcode::PushLoc
                                | Opcode::PushGlb
                                | Opcode::PushBltn
                        ) && matches!(candidate.operand, Operand::Int16(_) | Operand::Int32(_))
                        {
                            push_inst = Some(candidate);
                        }
                        break;
                    }
                    let ctor_name = push_inst.and_then(|push_inst| {
                        ctx.func_ref_map
                            .get(&ctx.code_ref(push_inst.offset))
                            .and_then(|&idx| ctx.function_names.get(&(idx as u32)))
                    });
                    // Only treat the resolved name as a constructor reference
                    // when the compiler's own GMS2.3+ constructor bit is set
                    // on that SCPT entry (`ctx.gms23_constructor_names`).
                    // GameMaker also permits `new` on an ordinary function
                    // lacking the `constructor` keyword — it runs the body
                    // with `self` bound to a fresh struct — but such a
                    // function is emitted as a plain TS function, not a
                    // class, so it cannot be translated as a constructor call.
                    let ctor_name = ctor_name
                        .filter(|name| ctx.gms23_constructor_names.contains(name.as_str()));
                    if let Some(ctor_name) = ctor_name {
                        // Popped in stack order (no reversal), matching the
                        // existing generic-call convention used elsewhere in this
                        // function: the ctor-ref value (pushed last) pops first,
                        // landing at popped[0]; the remaining positions are
                        // identical to what the generic path would have produced
                        // for argc-1 args, preserving today's established
                        // arg-to-param positional mapping for the constructor's
                        // own parameters.
                        let popped: Vec<ValueId> = (0..argc)
                            .map(|_| pop(stack, inst))
                            .collect::<Result<_, _>>()?;
                        // popped[0] is the stale placeholder value the generic
                        // Push translation already created for the ctor-ref
                        // literal — it decoded GMS2.3+ linked-list garbage as a
                        // float constant and carries no usable information.
                        let ctor_args = &popped[1..];
                        let closure_ty = fb.fresh_var();
                        let ctor_ref = fb.make_closure(ctor_name.as_str(), &[], closure_ty);
                        let mut args = Vec::with_capacity(ctor_args.len() + 1);
                        args.push(ctor_ref);
                        args.extend_from_slice(ctor_args);
                        let ret_ty = fb.fresh_var();
                        let result = fb
                            .try_call_named("@@NewGMLObject@@", &args, ret_ty)
                            .map_err(|e| e.to_string())?;
                        gml_sizes.insert(result, 4);
                        stack.push(result);
                        return Ok(());
                    }
                    return Err(format!(
                        "{:#x}: @@NewGMLObject@@ does not resolve to a GMS2.3+ constructor function (struct literal, or `new` on a function that is not declared `constructor`)",
                        inst.offset
                    ));
                }

                let mut args = Vec::with_capacity(argc as usize + 1);
                for _ in 0..argc {
                    args.push(pop(stack, inst)?);
                }
                // Scripts receive the caller's instance as an implicit first arg.
                if ctx.script_names.contains(&func_name) {
                    let self_val = if let Some(&slot) = locals.get("__with_self__") {
                        let ty = fb.fresh_var();
                        fb.load(slot, ty)
                    } else if ctx.has_self {
                        ctx.self_param(fb)
                    } else {
                        return Err(format!(
                            "{:#x}: call to script {func_name} needs the caller's self, but this code has no self",
                            inst.offset
                        ));
                    };
                    args.insert(0, self_val);
                }
                // instance_destroy() with no explicit target destroys the calling instance.
                // Inject self as the first arg so the runtime knows which instance to remove.
                if func_name == "instance_destroy" && argc == 0 {
                    let self_val = if let Some(&slot) = locals.get("__with_self__") {
                        let ty = fb.fresh_var();
                        fb.load(slot, ty)
                    } else if ctx.has_self {
                        ctx.self_param(fb)
                    } else {
                        return Err(format!(
                            "{:#x}: instance_destroy() destroys the calling instance, but this code has no self",
                            inst.offset
                        ));
                    };
                    args.push(self_val);
                }
                // Stateful runtime functions have `_rt: GameRuntime` as param 0
                // in their IR signature — prepend the runtime handle here so
                // the call's arg list matches the callee's params.  The backend
                // lowers such calls to `arg0.fname(rest_args)` method-call form.
                if ctx.stateful_runtime_names.contains(func_name.as_str()) {
                    args.insert(0, rt_val);
                }
                // User-defined functions receive _rt as their first IR param (Phase 1
                // guarantee). Prepend rt_val so the callee gets its runtime handle.
                if ctx.user_func_names.contains(&func_name) {
                    args.insert(0, rt_val);
                }
                let ret_ty = fb.fresh_var();
                let result = fb
                    .try_call_named(&func_name, &args, ret_ty)
                    .map_err(|e| e.to_string())?;
                gml_sizes.insert(result, 4); // Call returns Variable (16 bytes)
                stack.push(result);
            }
        }
        Opcode::CallV => {
            if let Operand::Call { argc, .. } = inst.operand {
                let callee = pop(stack, inst)?;
                // CallV also pops the instance/receiver below the function ref.
                let _instance = pop(stack, inst)?;
                let mut args = Vec::with_capacity(argc as usize);
                for _ in 0..argc {
                    args.push(pop(stack, inst)?);
                }
                let ty = fb.fresh_var();
                let result = fb.call_indirect(callee, &args, ty);
                gml_sizes.insert(result, 4); // CallV returns Variable (16 bytes)
                stack.push(result);
            }
        }
        _ => unreachable!(),
    }
    Ok(())
}

// ============================================================
// Type conversion
// ============================================================

/// Handle Conv (type coercion): `Type1` is the type converted from (the top of
/// the stack), `Type2` the type converted to (UndertaleModTool
/// `UndertaleInstruction.Opcode.Conv`: `Push((Types.Second)Pop)`; Underanalyzer
/// `BytecodeContext.ConvertDataType`).
///
/// Conversions to `Int32`, `Int16`, `Int64`, `Bool` and `String` are translated
/// only for the source types whose rule the sources establish (see
/// [`conv_refusal`] for the rest).
fn translate_conv_op(
    inst: &Instruction,
    fb: &mut FunctionBuilder,
    stack: &mut Vec<ValueId>,
    gml_sizes: &mut HashMap<ValueId, u8>,
    ctx: &TranslateCtx,
) -> Result<(), String> {
    let val = pop(stack, inst)?;
    // Conv → Variable is a boxing-to-generic-slot operation.  In the IR we
    // have no Variable type — values carry their actual types — so this coerce
    // is a no-op.  Push the source value directly.
    if inst.type2 == DataType::Variable {
        // A 64-bit integer is a bigint in the target, which does not mix with
        // the numbers a variable holds, so it is stored as a Real (exact up to
        // 2^53; the rounding of a larger one is not established, TODO.md).
        let val = if inst.type1 == DataType::Int64 {
            fb.coerce(val, Type::Float(64))
        } else {
            val
        };
        let val_size = gml_sizes.get(&val).copied().unwrap_or(4);
        gml_sizes.insert(val, val_size);
        stack.push(val);
        return Ok(());
    }
    let source_is_whole_or_real = matches!(
        inst.type1,
        DataType::Double | DataType::Int32 | DataType::Int16
    );
    let call = |fb: &mut FunctionBuilder, name: &str, args: &[ValueId], ty: Type| {
        fb.try_call_named(name, args, ty).map_err(|e| e.to_string())
    };
    let converted = match inst.type2 {
        // To Int32. A Real truncates toward zero when its truncation is in the
        // 32-bit range; every other Real, a NaN and both infinities give
        // `-2147483648` (`real_to_int32_f64`; `toi.conv.d.i` rows, all six
        // runners). A Bool is 0 or 1 (not run for Int32; GameMaker-HTML5
        // `yyGetInt32`, boolean branch); an Int32 or Int16 is unchanged. A
        // String is parsed (see `string_conversion`).
        // The result stays a Real-typed slot, as every Int32 stack value is
        // (`datatype_to_ir_type`).
        DataType::Int32 => match inst.type1 {
            DataType::Double => call(fb, "real_to_int32_f64", &[val], Type::Float(64))?,
            DataType::Bool => {
                let one = fb.const_float(1.0);
                let zero = fb.const_float(0.0);
                fb.select(val, one, zero, Type::Float(64))
            }
            DataType::Int32 | DataType::Int16 => val,
            DataType::String => string_conversion(fb, inst, val, ctx)?,
            _ => return Err(conv_refusal(inst)),
        },
        // To Double from a String (see `string_conversion`). Every other
        // source keeps the plain numeric conversion.
        DataType::Double if inst.type1 == DataType::String => {
            string_conversion(fb, inst, val, ctx)?
        }
        // To Bool: a Real is true when greater than 0.5 (the manual's `bool()`
        // page; measured: `other.conv.d.b` 0.5, 0.0, -1.0 give 0, and 7
        // through `conv.i.b` gives 1). A whole number is true when it is at
        // least 1. A String is converted per runner (see `string_conversion`).
        DataType::Bool if source_is_whole_or_real => {
            let half = fb.const_float(0.5);
            fb.cmp(CmpKind::Gt, val, half)
        }
        DataType::Bool if inst.type1 == DataType::String => string_conversion(fb, inst, val, ctx)?,
        // To String: a whole number is its decimal digits (`tostr.conv.i.s`
        // rows, all six runners). The number is in a Real-typed slot
        // (`datatype_to_ir_type`); the narrowing to the Int32 it is exact, and
        // only an integer has a defined conversion to a string.
        DataType::String if matches!(inst.type1, DataType::Int32 | DataType::Int16) => {
            let whole = fb.coerce(val, Type::Int(32));
            fb.coerce(whole, Type::String)
        }
        // An Int64 is its decimal digits (`tostr.conv.l.s` rows: 5, the
        // maximum and the minimum, all six runners).
        DataType::String if inst.type1 == DataType::Int64 => fb.coerce(val, Type::String),
        // A Bool is `true` or `false` (`tostr.conv.b.s trueb` and `falseb`, all
        // six runners; through Variable it is the number 1 or 0, which is
        // refused as a Variable operand).
        DataType::String if inst.type1 == DataType::Bool => {
            let yes = fb.const_string("true");
            let no = fb.const_string("false");
            fb.select(val, yes, no, Type::String)
        }
        // A Real is C `%g` with six significant digits (`tostr.conv.d.s`,
        // `tostrx.conv.d.s` and `tostrt.conv.d.s` rows). The exponent width, the
        // rounding of a tie and the spelling of a NaN and an infinity follow the
        // C library of the runner, so the platform of the input decides
        // (`real_to_string_*`, `runtime_bodies`). The runners print the sign of
        // a NaN (`-1.#IND`, `-nan`, `-nan(ind)` for the default NaN of `0/0`),
        // which the IR does not carry: a value that may be a NaN is refused.
        DataType::String if inst.type1 == DataType::Double => {
            use super::runner::{unknown_c_library, CLibrary};
            let name = match CLibrary::of(ctx.bytecode_version, ctx.platform) {
                Some(CLibrary::OldWindows) => "real_to_string_old_windows_f64",
                Some(CLibrary::Glibc | CLibrary::UniversalWindows) => "real_to_string_c99_f64",
                None => {
                    return Err(format!(
                        "{:#x}: {}",
                        inst.offset,
                        unknown_c_library(
                            "Conv Double to String",
                            ctx.bytecode_version,
                            ctx.platform
                        )
                    ))
                }
            };
            if !cannot_be_nan(fb, val) {
                return Err(format!(
                    "{:#x}: Conv Double to String is not translated: the runners print the sign of a NaN (`tostrx.conv.d.s`: the default NaN `0xfff8000000000000` of `0/0` is `-1.#IND` on the Windows bytecode 15 runner, `-nan` on Linux, `-nan(ind)` on Windows bytecode 17; a NaN with the sign clear is `1.#QNAN`, `nan`, `nan`), the IR does not carry the sign of a NaN, and the value is not a constant, a whole number or an Int32 conversion that cannot be one ({})",
                    inst.offset,
                    super::runner::RESULTS
                ));
            }
            call(fb, name, &[val], Type::String)?
        }
        // To Int64 from a whole number of at most 32 bits: exact.
        DataType::Int64 if matches!(inst.type1, DataType::Int32 | DataType::Int16) => {
            let narrow = fb.coerce(val, Type::Int(32));
            fb.coerce(narrow, Type::Int(64))
        }
        // To Int64 from a Real: truncation toward zero when in range, else
        // `-9223372036854775808` (`real_to_int64_f64`; `tol.conv.d.l` rows,
        // all six runners).
        DataType::Int64 if inst.type1 == DataType::Double => {
            call(fb, "real_to_int64_f64", &[val], Type::Int(64))?
        }
        DataType::Int16 | DataType::Int64 | DataType::Bool | DataType::String => {
            return Err(conv_refusal(inst));
        }
        _ => {
            let target_ty = datatype_to_ir_type(inst.type2, inst, fb)?;
            fb.coerce(val, target_ty)
        }
    };
    gml_sizes.insert(converted, gml_slot_units(inst.type2));
    stack.push(converted);
    Ok(())
}

/// `Conv` of a String to a Double, an Int32 or a Bool.
///
/// Bytecode 15 and 16 (`convs.conv.s.*`, `convsx.conv.s.d`, `convsx.conv.s.i`,
/// `convbx.conv.s.b` rows; the `conv.s.v` then `conv.v.<to>` forms agree):
/// - to Double: C `strtod`, the longest numeric prefix after C white space, 0
///   when there is none. The C library decides (`CLibrary`): the Windows
///   bytecode 15 runner reads decimal with a `d` exponent (`"1d3"` is 1000,
///   `"0x10"`, `"inf"`, `"nan"` are 0); the Linux bytecode 15 and 16 runners
///   read hexadecimal floats (`"0x1p3"` is 8, `"0x1.8"` 1.5, `"0x10"` 16) and
///   `inf`, `infinity`, `nan` in any case, but no `d` exponent. Established on
///   all 227 strings of `convsx` per runner. The platform comes from the input
///   (`Platform::of_source`); when it does not say, the conversion is refused.
/// - to Int32: C `atoi`, optional C white space, a sign and decimal digits,
///   clamped to 32 bits; the same on every runner that was run (`"1e3"` 1,
///   `".5"` 0, `"0x10"` 0, a 40-digit string 2147483647).
/// - to Bool, bytecode 15 and 16: 1 for the string `true` exactly (a NUL ends
///   the string: `"true\0"` is 1), 0 for every other string (`convbx.conv.s.b`
///   cases, 55 strings, `nonascii` rows, all four runners).
///
/// Bytecode 17 raises an error for a string that is not a number on every
/// runtime version: `"abc"`, `""` and `"$FF"` raise `unable to convert string
/// "abc" to float` (`int64`, `bool`), and from 2024.11 so do `"12abc"` and
/// `"12 "` (and `"1.5"`, `"1e3"` to Int32, `".5"` to Int32), which up to 2024.4
/// give 12, 12, 1, 1 and an error. Whether the string is a number is only known
/// at run time, so the conversion is refused whatever the runtime version.
fn string_conversion(
    fb: &mut FunctionBuilder,
    inst: &Instruction,
    val: ValueId,
    ctx: &TranslateCtx,
) -> Result<ValueId, String> {
    use super::runner::{unknown_c_library, unprobed_version, CLibrary, Runner, RESULTS};
    let version = ctx.bytecode_version;
    let to = inst.type2;
    let call = |fb: &mut FunctionBuilder, name: &str, args: &[ValueId], ty: Type| {
        fb.try_call_named(name, args, ty).map_err(|e| e.to_string())
    };
    match Runner::of(version) {
        Some(Runner::Bc15 | Runner::Bc16) => match to {
            // `strtod`: decimal with a `d` exponent on the Windows bytecode 15
            // runner; the C99 grammar (hexadecimal floats, `inf`, `nan`) on the
            // Linux bytecode 15 and 16 runners.
            DataType::Double => {
                let name = match CLibrary::of(version, ctx.platform) {
                    Some(CLibrary::OldWindows) => "string_to_real_old_windows_f64",
                    Some(CLibrary::Glibc) => "string_to_real_c99_f64",
                    _ => {
                        return Err(format!(
                            "{:#x}: {}",
                            inst.offset,
                            unknown_c_library("Conv String to Double", version, ctx.platform)
                        ))
                    }
                };
                call(fb, name, &[val], Type::Float(64))
            }
            // `atoi`, the same on every runner that was run.
            DataType::Int32 => call(fb, "string_to_int_f64", &[val], Type::Float(64)),
            // The C string up to the first NUL equals `true`.
            _ => call(fb, "string_to_bool_c", &[val], Type::Bool),
        },
        Some(Runner::Bc17) => {
            let target = match to {
                DataType::Double => "float",
                DataType::Int32 => "int64",
                _ => "bool",
            };
            Err(format!(
                "{:#x}: Conv String to {to:?} is not translated: the bytecode 17 runners raise `unable to convert string \"<the string>\" to {target}` for a string that is not a number (`\"abc\"`, `\"\"`, `\"$FF\"`), and from runtime 2024.11 also for one that is only partly a number (`\"12abc\"`, `\"12 \"`; for Int32 also `\"1.5\"`, `\"1e3\"`, `\".5\"`), where up to 2024.4 they give 12 ({RESULTS}); whether the string is a number is only known at run time, and the IR cannot raise a GML error",
                inst.offset
            ))
        }
        None => Err(format!(
            "{:#x}: Conv String to {to:?} is not translated: {}",
            inst.offset,
            unprobed_version(version)
        )),
    }
}

/// Whether a Real value cannot be a NaN: a constant that is not one, a whole
/// number converted to a Real, or the result of `real_to_int32_f64`. The IR does
/// not carry the sign of a NaN, and the runners print it.
fn cannot_be_nan(fb: &FunctionBuilder, value: ValueId) -> bool {
    use reincarnate_core::ir::inst::{CastKind, Op};
    match fb.defining_op(value) {
        Some(Op::Const(reincarnate_core::ir::value::Constant::Float(f))) => !f.is_nan(),
        Some(Op::Cast(inner, Type::Float(_), CastKind::Coerce)) => {
            matches!(fb.value_type(*inner), Type::Int(_) | Type::UInt(_))
        }
        Some(Op::Call { func, .. }) => fb
            .registry()
            .get("real_to_int32_f64")
            .is_some_and(|f| f == func),
        _ => false,
    }
}

/// Why a conversion to Int32, Int16, Int64, Bool or String from this source
/// type is refused.
fn conv_refusal(inst: &Instruction) -> String {
    let why = match (inst.type1, inst.type2) {
        (DataType::Variable, _) => {
            "the source type is only known at run time, and the runners raise a GML error for values they cannot convert (a string that is not a number on bytecode 17, an array), which the IR cannot express"
        }
        (_, DataType::Int16) => "it was not run on a real runner",
        (_, DataType::Int64) => {
            "only an Int32, Int16 or Double source was run for a conversion to 64 bits"
        }
        _ => "it was not run on a real runner",
    };
    format!(
        "{:#x}: Conv {:?} to {:?} is not translated: {why} ({})",
        inst.offset,
        inst.type1,
        inst.type2,
        super::runner::RESULTS
    )
}

// ============================================================
// PushEnv / PopEnv (with-blocks)
// ============================================================

/// Handle PushEnv, PopEnv.
///
/// A PushEnv that reaches here has no matching PopEnv in this code entry: every
/// matched PushEnv is translated by `run_translation_loop`. A PopEnv reaches
/// here only when it is not the loop-back of a with-block that
/// `run_translation_loop` translates.
#[allow(clippy::too_many_arguments)]
fn translate_env_op(
    inst: &Instruction,
    instructions: &[Instruction],
    inst_idx: usize,
    fb: &mut FunctionBuilder,
    stack: &[ValueId],
    block_map: &HashMap<usize, BlockId>,
    ctx: &TranslateCtx,
    terminated: &mut bool,
    block_entry_depths: &HashMap<usize, usize>,
) -> Result<(), String> {
    match inst.opcode {
        Opcode::PushEnv => Err(format!(
            "{:#x}: PushEnv has no matching PopEnv in this code entry (a with-block that spans code entries is not translated)",
            inst.offset
        )),
        Opcode::PopEnv => {
            let Operand::Branch(off) = inst.operand else {
                return Err(format!("{:#x}: PopEnv without a branch operand", inst.offset));
            };
            // A PopEnv with the exit sentinel branch offset (≈ -4194304) pops the
            // environment stack and leaves the with-block: GML `break`, and
            // `return`/`exit` inside `with`. The compiler emits the continuation
            // (the break target, or the code that loads and returns the value)
            // right after it.
            if off >= POPENV_EXIT_SENTINEL_BELOW {
                return Err(format!(
                    "{:#x}: PopEnv (branch offset {off}) is not the loop-back of a translated with-block",
                    inst.offset
                ));
            }
            if ctx.is_with_body {
                return Err(format!(
                    "{:#x}: exit PopEnv inside a with-body (break/exit/return inside a with-block is not translated)",
                    inst.offset
                ));
            }
            let next_inst = instructions.get(inst_idx + 1).ok_or_else(|| {
                format!("{:#x}: exit PopEnv is the last instruction", inst.offset)
            })?;
            let fall_block = *block_map.get(&next_inst.offset).ok_or_else(|| {
                format!(
                    "{:#x}: no block at the continuation {:#x} of an exit PopEnv",
                    inst.offset, next_inst.offset
                )
            })?;
            let depth = block_entry_depths
                .get(&next_inst.offset)
                .copied()
                .unwrap_or(0);
            let args = get_branch_args(stack, depth);
            fb.br(fall_block, &args).map_err(|e| e.to_string())?;
            *terminated = true;
            Ok(())
        }
        _ => unreachable!(),
    }
}

// ============================================================
// Break (special signals)
// ============================================================

/// Handle Break signal opcodes (pushaf, popaf, pushac, setowner, isstaticok, pushref, etc.).
#[allow(clippy::too_many_arguments)]
fn translate_break_op(
    inst: &Instruction,
    fb: &mut FunctionBuilder,
    stack: &mut Vec<ValueId>,
    ctx: &TranslateCtx,
    gml_sizes: &mut HashMap<ValueId, u8>,
    pushac_array: &mut Option<ValueId>,
    compound_popaf_pending: &mut bool,
    obj_ref_values: &mut HashMap<ValueId, String>,
) -> Result<(), String> {
    if let Operand::Break { signal, .. } = inst.operand {
        match signal {
            0xFFFF => {} // chkindex — nop for decompilation
            0xFFFE => {
                // pushaf — array element get.
                // Stack: [..., ARRAY, INDEX] with INDEX on top.
                let index = pop(stack, inst)?;
                let array = pop(stack, inst)?;
                let ty = fb.fresh_var();
                let val = fb.get_index(array, index, ty);
                gml_sizes.insert(val, 4); // Variable (16 bytes)
                stack.push(val);
            }
            0xFFFD => {
                // popaf — array element set.
                //
                // Three stack layouts depending on context:
                //
                // Simple write [..., INDEX, ARRAY, VALUE] (VALUE on top):
                //   pop VALUE, pop ARRAY (2nd), pop INDEX (3rd)
                //   → ARRAY[INDEX] = VALUE
                //
                // Compound write [..., ARRAY, INDEX, VALUE] (after
                //   Dup(normal)+pushaf+arithmetic+Dup(swap)):
                //   pop VALUE, pop INDEX (2nd), pop ARRAY (3rd)
                //   → ARRAY[INDEX] = VALUE
                //   compound_popaf_pending flag (set by Dup(swap)) signals this.
                //
                // pushac case [..., ARRAY, VALUE] (VALUE on top;
                //   INDEX saved by pushac):
                //   pop VALUE, pop ARRAY (2nd), use saved INDEX
                //   → ARRAY[INDEX] = VALUE
                let value = pop(stack, inst)?;
                let (array, index) = if let Some(idx) = pushac_array.take() {
                    let arr = pop(stack, inst)?;
                    (arr, idx)
                } else if *compound_popaf_pending {
                    *compound_popaf_pending = false;
                    let idx = pop(stack, inst)?;
                    let arr = pop(stack, inst)?;
                    (arr, idx)
                } else {
                    let arr = pop(stack, inst)?;
                    let idx = pop(stack, inst)?;
                    (arr, idx)
                };
                fb.set_index(array, index, value);
            }
            0xFFFC => {
                // pushac — capture the array INDEX for the upcoming popaf.
                // GMS2.3+ uses this to save the index before the array
                // reference and value are pushed onto the stack.  popaf
                // then pops VALUE (top) and ARRAY (second), using the
                // saved index: ARRAY[INDEX] = VALUE.
                let idx = pop(stack, inst)?;
                *pushac_array = Some(idx);
            }
            0xFFFB => {
                // setowner — pops the owner instance ID from the stack.
                let owner = pop(stack, inst)?;
                let _ = owner;
            }
            0xFFFA => {
                // isstaticok — static init guard: pushes true once the function's
                // statics are initialised, and the following Bt skips the
                // initialisation code. The IR has no static-initialisation state,
                // so the guard cannot be translated; evaluating it as a constant
                // would re-run the initialisation on every call.
                return Err(format!(
                    "{:#x}: isstaticok (static variable initialisation guard) is not translated",
                    inst.offset
                ));
            }
            0xFFF9 => {} // setstatic — set static scope, nop for decompilation
            0xFFF8 => {} // savearef — save array ref to temp, nop for decompilation
            0xFFF7 => {} // restorearef — restore array ref from temp, nop for decompilation
            0xFFF6 => {
                // chknullish — GMS2.3+ only. Check if top of stack is nullish.
                // Pushes boolean; original value stays on stack below.
                // Used for ?? (nullish coalescing) and ?. (optional chaining).
                if ctx.bytecode_version < datawin::BytecodeVersion::V17 {
                    return Err(format!(
                        "{:#x}: chknullish (Break -10) in bytecode version {}, below 17",
                        inst.offset, ctx.bytecode_version.0
                    ));
                }
                let val = *stack
                    .last()
                    .ok_or_else(|| format!("{:#x}: stack underflow on chknullish", inst.offset))?;
                let null_val = fb.const_null();
                let is_null = fb.cmp(CmpKind::Eq, val, null_val);
                gml_sizes.insert(is_null, 1); // Boolean (4 bytes)
                stack.push(is_null);
            }
            0xFFF5 => {
                // pushref — GMS2.3+ only. Push asset reference onto stack.
                // The extra Int32 operand encodes (type_tag << 24) | asset_index.
                if ctx.bytecode_version < datawin::BytecodeVersion::V17 {
                    return Err(format!(
                        "{:#x}: pushref (Break -11) in bytecode version {}, below 17",
                        inst.offset, ctx.bytecode_version.0
                    ));
                }
                // Type 0 = OBJT (object), 1 = SPRT, 2 = SOND, 3 = ROOM, etc.
                // All types are resolved via asset_ref_names, or via func_ref_map.
                let is_objt = if let Operand::Break {
                    extra: Some(idx), ..
                } = inst.operand
                {
                    (idx as u32) >> 24 == 0
                } else {
                    false
                };
                let func_name = if let Operand::Break {
                    extra: Some(idx), ..
                } = inst.operand
                {
                    let key = idx as u32;
                    ctx.asset_ref_names.get(&key).cloned()
                } else {
                    None
                }
                .or_else(|| {
                    ctx.func_ref_map
                        .get(&ctx.code_ref(inst.offset))
                        .and_then(|&i| ctx.function_names.get(&(i as u32)))
                        .cloned()
                })
                .ok_or_else(|| {
                    format!(
                        "{:#x}: pushref does not resolve to an asset or function name",
                        inst.offset
                    )
                })?;
                // A reference to a name in OBJT is a class reference; every other
                // reference (a function, or an asset) is untyped.
                let ref_ty = match (is_objt, ctx.classref_types.get(&func_name)) {
                    (true, Some(&type_id)) => Type::ClassRef(type_id),
                    _ => fb.fresh_var(),
                };
                let is_class_ref = matches!(ref_ty, Type::ClassRef(_));
                let val = fb.global_ref(&func_name, ref_ty);
                gml_sizes.insert(val, 4); // Variable (16 bytes)
                stack.push(val);
                // Track OBJT references so with-body closures can be typed.
                if is_class_ref {
                    obj_ref_values.insert(val, func_name);
                }
            }
            _ => {
                return Err(format!(
                    "{:#x}: unknown Break signal {signal:#x}",
                    inst.offset
                ));
            }
        }
    }
    Ok(())
}
