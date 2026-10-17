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
            translate_arithmetic_op(inst, fb, stack, gml_sizes)?;
        }

        // Bitwise, boolean, comparison
        Opcode::And | Opcode::Or | Opcode::Xor | Opcode::Shl | Opcode::Shr | Opcode::Cmp => {
            translate_bitwise_cmp_op(inst, fb, stack, gml_sizes, rt_val)?;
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
            translate_conv_op(inst, fb, stack, gml_sizes)?;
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
) -> Result<(), String> {
    let result_units = gml_slot_units(inst.type1).max(gml_slot_units(inst.type2));
    // The callee and result type are chosen from the operand types: a binary
    // operation is translated only for operand type pairs whose operation is
    // established (see `binary_arith_suffix`). The result is a Real except for
    // String `+`, which concatenates.
    let binary_suffix = if matches!(
        inst.opcode,
        Opcode::Add | Opcode::Sub | Opcode::Mul | Opcode::Div | Opcode::Rem | Opcode::Mod
    ) {
        Some(binary_arith_suffix(inst)?)
    } else {
        None
    };
    let binary_ret_ty = |suffix: &str| {
        if suffix == "str" {
            Type::String
        } else {
            Type::Float(64)
        }
    };

    match inst.opcode {
        Opcode::Add | Opcode::Sub | Opcode::Mul | Opcode::Div => {
            let suffix = binary_suffix.expect("binary opcode has a suffix");
            let name = match inst.opcode {
                Opcode::Add => "add",
                Opcode::Sub => "sub",
                Opcode::Mul => "mul",
                _ => "div",
            };
            let b = pop(stack, inst)?;
            let a = pop(stack, inst)?;
            let r = fb
                .try_call_named(&arith_callee(name, suffix), &[a, b], binary_ret_ty(suffix))
                .map_err(|e| e.to_string())?;
            gml_sizes.insert(r, result_units);
            stack.push(r);
        }
        Opcode::Rem => {
            // `Rem` is GML `div` (UndertaleModTool `UndertaleInstruction.Opcode`
            // comments; Underanalyzer `Opcode.GMLDivRemainder`, decompiled as
            // ` div `). Its definition in GameMaker-HTML5
            // (scripts/functions/Function_Maths.js, `yyfdiv`) raises a GML error
            // ("divide by zero") for a zero divisor, which the IR cannot express,
            // and truncates both operands to int32 before dividing, which no
            // other source confirms for the native VM.
            return Err(format!(
                "{:#x}: Rem (GML `div`) is not translated: GameMaker-HTML5 yyfdiv raises a GML error for a zero divisor (the IR cannot express one) and truncates both operands to int32, which is not established for the native VM",
                inst.offset
            ));
        }
        Opcode::Mod => {
            let suffix = binary_suffix.expect("binary opcode has a suffix");
            let b = pop(stack, inst)?;
            let a = pop(stack, inst)?;
            let r = fb
                .try_call_named(&arith_callee("rem", suffix), &[a, b], binary_ret_ty(suffix))
                .map_err(|e| e.to_string())?;
            gml_sizes.insert(r, result_units);
            stack.push(r);
        }
        Opcode::Neg => {
            let a = pop(stack, inst)?;
            let suffix = type_suffix_for(inst.type1, inst)?;
            let r = fb
                .try_call_named(&arith_callee("neg", suffix), &[a], Type::Float(64))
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

/// The builtin suffix of a binary arithmetic instruction, from its two operand
/// types (`Type1` is the right operand, `Type2` the left; see Underanalyzer
/// `BytecodeContext.Emit`, which emits `rightType, leftType`).
///
/// Translated operand pairs:
/// - `Double` with `Double`, `Int32` or `Int16` (either order): IEEE 754 f64
///   arithmetic. The `Int32`/`Int16` operand is promoted to the `Double`: the
///   stack type of a binary operation on a `Double` and an `Int32` is `Double`
///   (Underanalyzer `VMDataTypeExtensions.BinaryResultWith`: the type with the
///   higher bias wins, `Double` 1, `Int32` 0), so the operation is carried out
///   on doubles.
/// - `String` with `String` for `Add`: concatenation (GameMaker-HTML5
///   scripts/functions/Function_Maths.js `yyfplus`).
///
/// Everything else is refused, each for a stated reason (see
/// [`type_suffix_for`] and the `Variable` arm below).
fn binary_arith_suffix(inst: &Instruction) -> Result<&'static str, String> {
    let promotable = |dt: DataType| matches!(dt, DataType::Int32 | DataType::Int16);
    match (inst.type1, inst.type2) {
        (DataType::Double, DataType::Double) => Ok("f64"),
        (DataType::Double, other) | (other, DataType::Double) if promotable(other) => Ok("f64"),
        (a, b) if a == b => type_suffix_for(a, inst),
        (a, b) if a == DataType::Variable || b == DataType::Variable => {
            Err(variable_operand_error(inst))
        }
        (a, b) => Err(format!(
            "{:#x}: {:?} with operand types {a:?} and {b:?} (mixed operand types) is not translated: no source establishes the operation for this pair",
            inst.offset, inst.opcode
        )),
    }
}

/// Why an operand whose type is only known at run time (`Variable`) is refused.
///
/// GameMaker-HTML5 (scripts/functions/Function_Maths.js: `yyfplus`, `yyfminus`,
/// `yyftime`, `yyfdivide`, `yyfmod`, via `yyGetReal` in scripts/yyTypes.js)
/// raises a GML error for operand types the operation does not accept (a string
/// added to a number, a string that does not parse as a number, an array). Which
/// of those a `Variable` holds is only known at run time, and the IR has no
/// primitive that raises one.
fn variable_operand_error(inst: &Instruction) -> String {
    format!(
        "{:#x}: {:?} on a Variable-typed operand (type only known at run time) is not translated: the runner raises a GML error for operand types the operation does not accept, which the IR cannot express",
        inst.offset, inst.opcode
    )
}

/// Return the type suffix used in builtin names for one GML operand type, where
/// both operands of the instruction have that type (and for the single operand
/// of `Neg`).
///
/// - `Double`: IEEE 754 f64 arithmetic.
/// - `String`: `+` concatenation, the only string operation that is not an
///   error or a repetition (GameMaker-HTML5 `yyfplus`, `yyftime`).
///
/// Refused:
/// - `Int32`/`Int16`: the sources do not establish 32-bit wraparound or integer
///   division. GameMaker-HTML5 has no integer stack types and evaluates every
///   number as an IEEE double; UndertaleModTool and Underanalyzer document only
///   the stack result type. Emitted code would compute them as f64.
/// - `Float`: GameMaker-HTML5 has no single-precision type, so no source
///   establishes f32 rounding.
/// - `Int64`: 64-bit arithmetic (wraparound, integer division) is established by
///   no source, and the core has no 64-bit arithmetic builtin; only the bitwise
///   operations are translated for it.
fn type_suffix_for(dt: DataType, inst: &Instruction) -> Result<&'static str, String> {
    match dt {
        DataType::Double => Ok("f64"),
        DataType::Int32 | DataType::Int16 => Err(format!(
            "{:#x}: {:?} on {:?} operands (32-bit integer arithmetic: wraparound and integer division) is not translated: no source establishes them (GameMaker-HTML5 evaluates every number as a double)",
            inst.offset, inst.opcode, dt
        )),
        DataType::Float => Err(format!(
            "{:#x}: {:?} on a Float (single-precision) operand is not translated: no source establishes single-precision rounding",
            inst.offset, inst.opcode
        )),
        DataType::Int64 => Err(format!(
            "{:#x}: {:?} on an Int64 operand (64-bit integer arithmetic) is not translated: no source establishes its wraparound or division, and the core has no 64-bit arithmetic builtin",
            inst.offset, inst.opcode
        )),
        DataType::Bool => Err(format!(
            "{:#x}: {:?} on a Bool operand is not translated",
            inst.offset, inst.opcode
        )),
        DataType::String if inst.opcode == Opcode::Add => Ok("str"),
        DataType::String => Err(format!(
            "{:#x}: {:?} on a String operand is not translated (only `+` concatenation is defined)",
            inst.offset, inst.opcode
        )),
        DataType::Variable => Err(variable_operand_error(inst)),
        DataType::Raw(tag) => Err(format!(
            "{:#x}: {:?} has unknown data type tag {tag:#x}",
            inst.offset, inst.opcode
        )),
    }
}

/// Build the full callee name for an arithmetic op and data-type suffix.
///
/// All variants follow the `{op}_{suffix}` naming pattern.
fn arith_callee(op: &str, suffix: &str) -> String {
    match (op, suffix) {
        // String "add" is concatenation, not arithmetic.
        ("add", "str") => "concat_str".to_string(),
        _ => format!("{op}_{suffix}"),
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
) -> Result<ValueId, String> {
    if inst.type1 == DataType::Int64 || inst.type2 == DataType::Int64 {
        return emit_gml_bitwise_int64(fb, inst, op, a, b);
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
/// integer, and GameMaker-HTML5 computes them with its `Long` class
/// (`scripts/functions/Function_Maths.js`: `yyfbitand`, `yyfbitor`,
/// `yyfbitxor`, `yyfbitshiftleft`).
///
/// - `bitand`, `bitor`, `bitxor`: the 64-bit builtin of the same name.
/// - `shl`: a count of 64 or more gives 0 and any other count is masked to 6
///   bits (`yyfbitshiftleft`: `if (shift >= 64) ret = 0 else shiftLeft`, where
///   `Long.shiftLeft` masks the count with 63; Underanalyzer
///   `BinaryChainNode` folds `<<` the same way: `(int)count >= 64 ? 0 : x << (int)count`).
///   The count is first narrowed to 32 bits, as both do (`yyGetInt32`; the
///   `(int)` cast). The `>= 64` test is the GML rule and stays here; the
///   `shl_i64` builtin only masks.
/// - `shr`: not translated. The sources disagree on a negative left operand
///   (TODO.md).
fn emit_gml_bitwise_int64(
    fb: &mut FunctionBuilder,
    inst: &Instruction,
    op: &str,
    a: ValueId,
    b: ValueId,
) -> Result<ValueId, String> {
    // `Type1` is the right operand, `Type2` the left.
    let left = operand_as_int64(fb, a, inst.type2, inst)?;
    let right = operand_as_int64(fb, b, inst.type1, inst)?;
    match op {
        "bitand" | "bitor" | "bitxor" => fb
            .try_call_named(&format!("{op}_i64"), &[left, right], Type::Int(64))
            .map_err(|e| e.to_string()),
        "shl" => {
            // `(int)count`, as the low 32 bits of the count read as signed:
            // it is at least 64 exactly when those bits, read as unsigned, are
            // in [64, 2^31).
            let low_32 = fb.const_int64(0xFFFF_FFFF);
            let count_bits = fb
                .try_call_named("bitand_i64", &[right, low_32], Type::Int(64))
                .map_err(|e| e.to_string())?;
            let sixty_four = fb.const_int64(64);
            let at_least_64 = fb.cmp(CmpKind::Ge, count_bits, sixty_four);
            let sign_bit = fb.const_int64(0x8000_0000);
            let non_negative = fb.cmp(CmpKind::Lt, count_bits, sign_bit);
            let too_large = fb
                .try_call_named("and_bool", &[at_least_64, non_negative], Type::Bool)
                .map_err(|e| e.to_string())?;
            let shifted = fb
                .try_call_named("shl_i64", &[left, right], Type::Int(64))
                .map_err(|e| e.to_string())?;
            let zero = fb.const_int64(0);
            Ok(fb.select(too_large, zero, shifted, Type::Int(64)))
        }
        "shr" => Err(format!(
            "{:#x}: Shr on an Int64 operand is not translated: the sources disagree on the result for a negative left operand (GameMaker-HTML5 gives -5 >> 1 = -2; avmplus-style Long.shiftRight and Underanalyzer's C# give -3)",
            inst.offset
        )),
        _ => Err(format!("{:#x}: {op} is not a 64-bit bitwise operation", inst.offset)),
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
                emit_gml_bitwise(fb, inst, "bitand", a, b)?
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
                emit_gml_bitwise(fb, inst, "bitor", a, b)?
            };
            gml_sizes.insert(r, result_units);
            stack.push(r);
        }
        Opcode::Xor => {
            let b = pop(stack, inst)?;
            let a = pop(stack, inst)?;
            let r = emit_gml_bitwise(fb, inst, "bitxor", a, b)?;
            gml_sizes.insert(r, result_units);
            stack.push(r);
        }
        Opcode::Shl => {
            let b = pop(stack, inst)?;
            let a = pop(stack, inst)?;
            let r = emit_gml_bitwise(fb, inst, "shl", a, b)?;
            gml_sizes.insert(r, result_units);
            stack.push(r);
        }
        Opcode::Shr => {
            let b = pop(stack, inst)?;
            let a = pop(stack, inst)?;
            let r = emit_gml_bitwise(fb, inst, "shr", a, b)?;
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
                // Two numbers. GameMaker-HTML5 (scripts/functions/Function_Maths.js:
                // `yyCompareVal`, `yyfequal` ... `yyfgreaterequal`) compares them
                // with the epsilon of `math_set_epsilon`, read here from the
                // runtime instance. An `Int32`/`Int16` operand is a whole number,
                // for which an epsilon below 1 changes nothing, and is promoted
                // to the other operand's type (see `binary_arith_suffix`).
                fb.try_call_named(
                    crate::runtime_bodies::epsilon_comparison_name(cmp_kind),
                    &[rt_val, a, b],
                    Type::Bool,
                )
                .map_err(|e| e.to_string())?
            } else if inst.type1 == DataType::String && inst.type2 == DataType::String {
                // Two strings: equal iff identical, otherwise ordered by the
                // target's string order (GameMaker-HTML5 `yyCompareVal`, string
                // branch: `===`, then `>`; no epsilon).
                fb.cmp(cmp_kind, a, b)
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

/// Why a comparison between these operand types is refused.
fn cmp_refusal(inst: &Instruction, kind: ComparisonKind) -> String {
    let (t1, t2) = (inst.type1, inst.type2);
    let why = if t1 == DataType::Variable || t2 == DataType::Variable {
        // GameMaker-HTML5 `yyCompareVal` (scripts/functions/Function_Maths.js)
        // decides a comparison of values of different kinds by coercions specific
        // to that runner (a string is parsed as a number by a prefix match, a
        // boolean becomes 0 or 1, ...), and `yyfless` and its siblings raise "illegal
        // array use" when an operand is an array. No other source gives the VM's
        // rule, and the IR cannot raise a GML error.
        "a Variable operand holds a value of a type only known at run time; the rule for operands of different types is runner specific and an array operand is a GML error"
    } else {
        "no source establishes the comparison for this operand pair (Bool, Int64, Float and String against a number are not covered)"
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
                // first_address points to the Call instruction word.
                let abs_addr = ctx.bytecode_offset + inst.offset;
                let func_name = ctx
                    .func_ref_map
                    .get(&abs_addr)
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
                        let abs_addr = ctx.bytecode_offset + push_inst.offset;
                        ctx.func_ref_map
                            .get(&abs_addr)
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
    let converted = match inst.type2 {
        // To Int32: truncation of a Real (GameMaker-HTML5 scripts/yyTypes.js
        // `yyGetInt32`: `~~v`, i.e. ToInt32, which `Coerce` to `Int(32)` emits as
        // `(v) | 0`); a Bool is 0 or 1 (`yyGetInt32`, boolean branch); an Int32 or
        // Int16 is unchanged. The result stays a Real-typed slot, as every
        // Int32 stack value is (`datatype_to_ir_type`). An out-of-range Real
        // follows the HTML5 runner (modular); the native VM's result for one is
        // not established (TODO.md).
        DataType::Int32 => match inst.type1 {
            DataType::Double => {
                let narrow = fb.coerce(val, Type::Int(32));
                fb.coerce(narrow, Type::Float(64))
            }
            DataType::Bool => {
                let one = fb.const_float(1.0);
                let zero = fb.const_float(0.0);
                fb.select(val, one, zero, Type::Float(64))
            }
            DataType::Int32 | DataType::Int16 => val,
            _ => return Err(conv_refusal(inst)),
        },
        // To Bool: a Real is true when greater than 0.5 (GameMaker-HTML5
        // scripts/yyTypes.js `yyGetBool`, number branch; the manual's `bool()`
        // page says the same). A whole number is true when it is at least 1.
        DataType::Bool if source_is_whole_or_real => {
            let half = fb.const_float(0.5);
            fb.cmp(CmpKind::Gt, val, half)
        }
        // To String: a whole number is its decimal digits (GameMaker-HTML5
        // scripts/yyTypes.js `yyGetString`, number branch, integer case). A
        // non-whole Real is not translated: the runners' formatting of one is
        // not established.
        DataType::String if matches!(inst.type1, DataType::Int32 | DataType::Int16) => {
            fb.coerce(val, Type::String)
        }
        // To Int64 from a whole number of at most 32 bits: exact.
        DataType::Int64 if matches!(inst.type1, DataType::Int32 | DataType::Int16) => {
            let narrow = fb.coerce(val, Type::Int(32));
            fb.coerce(narrow, Type::Int(64))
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

/// Why a conversion to Int32, Int16, Int64, Bool or String from this source
/// type is refused.
fn conv_refusal(inst: &Instruction) -> String {
    let why = match (inst.type1, inst.type2) {
        (DataType::Variable, _) => {
            "the source type is only known at run time, and GameMaker-HTML5 (scripts/yyTypes.js yyGetInt32, yyGetBool, yyGetString) raises a GML error for values it cannot convert (a string that is not a number, an array), which the IR cannot express"
        }
        (_, DataType::Int16) => "no source defines a conversion to a 16-bit integer",
        (_, DataType::Int64) => {
            "only an Int32 or Int16 source converts to 64 bits exactly; the conversion of a Real (GameMaker-HTML5 yyGetInt64: Long.fromValue, which saturates and maps NaN to 0) is not implemented"
        }
        (DataType::String, _) => {
            "converting a string needs the runner's string-to-number parsing, which is specific to GameMaker-HTML5 (a prefix match of a regular expression)"
        }
        (DataType::Double, DataType::String) => {
            "the formatting of a non-whole Real is not established (GameMaker-HTML5 yyGetString prints two decimals; no other source)"
        }
        _ => "no source establishes the conversion for this source type",
    };
    format!(
        "{:#x}: Conv {:?} to {:?} is not translated: {why}",
        inst.offset, inst.type1, inst.type2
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
                    let abs_addr = ctx.bytecode_offset + inst.offset;
                    ctx.func_ref_map
                        .get(&abs_addr)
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
