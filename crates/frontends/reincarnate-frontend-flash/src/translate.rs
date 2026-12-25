//! Core AVM2 bytecode → IR translation.
//!
//! Three-pass algorithm:
//! 1. Parse bytecode into `LocatedOp`s, find basic block boundaries
//! 2. Create IR blocks (methods with exception handlers are rejected)
//! 3. Walk opcodes, maintaining virtual operand stack, scope stack, and local registers

use std::collections::{BTreeSet, HashMap, HashSet};

use reincarnate_core::ir::{
    BlockId, CmpKind, Constant, FuncId, Function, FunctionBuilder, FunctionSig, Type,
    TypeVarAllocator, ValueId, Visibility,
};
use swf::avm2::types::{AbcFile, MethodBody, MethodFlags, Op};

use crate::abc::{
    offset_to_index_map, parse_bytecode, resolve_branch_target, resolve_switch_target, LocatedOp,
};
use crate::multiname::{pool_string, resolve_class_ref, resolve_named_type, ProgramClasses};
use crate::primitives;
use crate::scope::ScopeStack;

/// Reject method flags whose behaviour the translation does not implement.
///
/// `NEED_ARGUMENTS` makes the VM build an `arguments` object in the register
/// after the declared parameters; nothing here creates it. `NEED_REST` makes
/// the VM pass the extra arguments as an AS3 `Array`, which is sparse and
/// carries dynamic properties, while the IR array has a uniform element type.
pub fn check_method_flags(flags: MethodFlags, func_name: &str) -> Result<(), String> {
    if flags.contains(MethodFlags::NEED_ARGUMENTS) {
        return Err(format!(
            "{func_name}: NEED_ARGUMENTS (the `arguments` object) has no IR representation"
        ));
    }
    if flags.contains(MethodFlags::NEED_REST) {
        return Err(format!(
            "{func_name}: NEED_REST (a rest parameter) is an AS3 Array, which the IR array cannot represent"
        ));
    }
    Ok(())
}

/// What the method is, for the operations whose meaning depends on it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MethodContext {
    /// The constructor of a class whose superclass is `Object`.
    ObjectConstructor,
    /// An instance method (including accessors).
    Instance,
    /// A static method or the static initializer, whose register 0 is the class.
    Static,
}

/// Reject declared types that AVM2 enforces by coercion where the IR has none.
///
/// AVM2 coerces each argument to its parameter's declared type on entry, and
/// the returned value to the declared return type (`returnvalue`, and
/// `returnvoid` for a non-void type, which returns `undefined`). The
/// translation emits neither coercion, so only a method declared entirely with
/// `*` (type index 0) is faithful; `void` is accepted as a return type
/// because `returnvoid` already returns `undefined`.
fn check_declared_types(abc: &AbcFile, body: &MethodBody, func_name: &str) -> Result<(), String> {
    let method = abc.methods.get(body.method.0 as usize).ok_or_else(|| {
        format!(
            "{func_name}: the body names method {}, which does not exist",
            body.method.0
        )
    })?;
    for (i, param) in method.params.iter().enumerate() {
        if param.kind.0 != 0 {
            return Err(format!(
                "{func_name}: parameter {i} is declared with a type; AVM2 coerces the argument to it on entry and the translation does not"
            ));
        }
    }
    if method.return_type.0 != 0 {
        let name = resolve_class_ref(&abc.constant_pool, &method.return_type)
            .map_err(|e| format!("{func_name}: {e}"))?;
        if name != "void" {
            return Err(format!(
                "{func_name}: the return type `{name}` is declared; AVM2 coerces the returned value to it and the translation does not"
            ));
        }
    }
    Ok(())
}

/// Translate a single method body into an IR function.
///
#[allow(clippy::too_many_arguments)]
pub fn translate_method_body(
    abc: &AbcFile,
    body: &MethodBody,
    func_name: &str,
    sig: FunctionSig,
    param_names: &[Option<String>],
    has_self: bool,
    context: MethodContext,
    program_classes: &ProgramClasses,
    type_vars: &TypeVarAllocator,
    registry: &HashMap<String, FuncId>,
) -> Result<Function, String> {
    check_declared_types(abc, body, func_name)?;
    if !body.exceptions.is_empty() {
        return Err(format!(
            "{func_name}: {} exception handler(s) have no IR representation",
            body.exceptions.len()
        ));
    }
    let ops = parse_bytecode(&body.code)?;
    // `returnvalue` in a method declared `void` returns `undefined` after the
    // coercion to `void`; the value on the stack is discarded.
    if matches!(sig.return_ty, Type::Void)
        && ops.iter().any(|loc| matches!(loc.op, Op::ReturnValue))
    {
        return Err(format!(
            "{func_name}: returnvalue in a method declared `void` returns undefined, not the value"
        ));
    }
    let offset_map = offset_to_index_map(&ops);
    // Control must not run off the end of the code: a missing terminator would
    // otherwise become the IR's default `return`.
    match ops.last().map(|loc| &loc.op) {
        Some(Op::Jump { .. } | Op::ReturnValue | Op::ReturnVoid | Op::LookupSwitch(_)) => {}
        Some(other) => {
            return Err(format!(
                "{func_name}: the code ends with {other:?}, not a jump, switch or return"
            ));
        }
        None => return Err(format!("{func_name}: the method body has no code")),
    }

    // Pass 1: Find block boundaries.
    let mut block_starts =
        find_block_starts(&ops, &offset_map).map_err(|e| format!("{func_name}: {e}"))?;

    // Always have index 0 as a block start.
    block_starts.insert(0);

    let block_start_list: Vec<usize> = block_starts.iter().copied().collect();

    // Pass 2: Create IR blocks.
    let mut fb = FunctionBuilder::new(func_name, sig.clone(), Visibility::Public, type_vars);
    fb.set_registry(registry.clone());

    // Map from op index → BlockId.
    let mut block_map: HashMap<usize, BlockId> = HashMap::new();

    // The entry block (block0) corresponds to op index 0.
    block_map.insert(0, fb.entry_block());

    for &start in &block_start_list {
        if start == 0 {
            continue; // Already have entry block.
        }
        let block = fb.create_block();
        block_map.insert(start, block);
    }

    // Pass 3: Translate opcodes.
    let num_locals = body.num_locals as usize;
    let num_params = sig.params.len();
    // The parameters occupy the first registers; a smaller register file
    // would leave parameters without a register.
    if num_locals < num_params {
        return Err(format!(
            "{func_name}: the body declares {num_locals} registers but the method has {num_params} (including `this`)"
        ));
    }

    // Only the parameter registers have a slot. AVM2 starts every other
    // register as `undefined` and does not check reads before writes, so a
    // method that accesses one is refused (see `check_local`).
    // local 0 = this, 1..N = params.
    let mut locals = Registers::new(&sig.params, &ops);
    fb.switch_to_block(fb.entry_block());

    for i in 0..num_params {
        let slot_ty = locals.slot_type(&mut fb, i);
        let slot = fb.alloc(slot_ty);
        let param_val = fb.param(i);
        fb.store(slot, param_val);
        locals.slots.push(slot);
    }

    // Name parameters from debug info (MethodParam.name).
    for (i, name) in param_names.iter().enumerate() {
        if let Some(n) = name {
            if i < num_params {
                let param_val = fb.param(i);
                fb.name_value(param_val, n.clone());
            }
        }
    }

    // Track which registers have already been named by Op::Debug so we only
    // keep the first name.  AVM2 reuses registers for unrelated local
    // variables later in the method body — taking the last name would
    // mis-label earlier variables.
    let mut named_registers: HashSet<u8> = HashSet::new();

    // Op::Debug register numbering skips `this`: register 0 = first actual
    // parameter, not `this`.  Our locals[] includes `this` at index 0 for
    // instance methods, so we need an offset to align the two numbering
    // schemes.
    let debug_reg_offset: usize = if has_self { 1 } else { 0 };

    let mut stack: Vec<ValueId> = Vec::new();
    let mut scope_stack = ScopeStack::new(body.init_scope_depth as usize);
    let mut this_values = ThisValues::new(has_self, &ops);

    // Track block params we've already created for merge points (op_idx → Vec<ValueId>).
    let mut block_param_values: HashMap<usize, Vec<ValueId>> = HashMap::new();

    // A method body trait is a slot of the activation object. An AVM2 slot
    // without an initial value holds its type's default (NaN for Number,
    // null for String and objects, undefined for `*`, 0 / false), which would
    // have to be computed and stored; a slot with an initial value has no IR
    // form either. Neither is represented.
    if let Some(t) = body.traits.first() {
        return Err(format!(
            "{func_name}: the method body declares {} activation slot trait(s) (first: {:?}); their type defaults and initial values are not represented",
            body.traits.len(),
            t.kind
        ));
    }

    let mut current_block_start: usize = 0;

    for op_idx in 0..ops.len() {
        // Check if we're at a new block boundary.
        if block_starts.contains(&op_idx) && op_idx != current_block_start {
            // If we haven't terminated the previous block, insert an implicit fall-through.
            let block = *block_map.get(&op_idx).ok_or_else(|| {
                format!("{func_name}: block start at op {op_idx} has no IR block")
            })?;
            if !is_terminated(&ops, op_idx, current_block_start) {
                let args =
                    prepare_branch_args(&mut fb, &stack, block, op_idx, &mut block_param_values)
                        .map_err(|e| format!("{func_name}: {e}"))?;
                fb.br(block, &args).map_err(|e| e.to_string())?;
            }

            current_block_start = op_idx;
            fb.switch_to_block(block);
            locals.enter_block();
            // Restore stack from block params. A block that no earlier branch
            // reached is entered with an empty stack, and any later branch to
            // it must agree.
            stack.clear();
            stack.extend_from_slice(block_param_values.entry(op_idx).or_default());
            // Note: scope_stack is NOT cleared here. Scope values are set up in
            // the entry block (which dominates all others) and their SSA ValueIds
            // remain valid across block boundaries. Clearing them caused
            // GetScopeObject to return null in non-entry blocks.
        } else if op_idx == 0 {
            // Entry block — stack starts empty, just locals.
            current_block_start = 0;
        }

        translate_op(
            &mut fb,
            &ops,
            op_idx,
            abc,
            &offset_map,
            &block_map,
            &mut stack,
            &mut scope_stack,
            &mut locals,
            &mut block_param_values,
            &mut named_registers,
            debug_reg_offset,
            num_params,
            num_locals,
            context,
            &mut this_values,
            program_classes,
        )
        .map_err(|e| format!("{func_name}: {e}"))?;
    }

    // Name parameters that Op::Debug did not name (methods without Op::Debug info).
    #[allow(clippy::needless_range_loop)]
    for i in 0..num_params {
        let param_val = fb.param(i);
        if fb.has_name(param_val) {
            continue;
        }
        if has_self && i == 0 {
            continue; // skip `this`
        }
        let display_idx = if has_self { i } else { i + 1 };
        let name = format!("param{display_idx}");
        fb.name_value(param_val, name.clone());
        fb.name_value(locals.slots[i], name);
    }

    Ok(fb.build())
}

/// Check if the block ending just before `op_idx` has already been terminated.
fn is_terminated(ops: &[LocatedOp], op_idx: usize, current_block_start: usize) -> bool {
    if op_idx == 0 {
        return false;
    }
    let prev = op_idx - 1;
    if prev < current_block_start {
        return true; // Empty block range, treat as terminated.
    }
    // Check if the previous instruction is a terminator.
    // Conditional branches (IfTrue, IfEq, etc.) are terminators too — they
    // emit a BrIf in the IR, so no fallthrough Br should follow them.
    matches!(
        ops[prev].op,
        Op::Jump { .. }
            | Op::ReturnValue
            | Op::ReturnVoid
            | Op::LookupSwitch(_)
            | Op::IfTrue { .. }
            | Op::IfFalse { .. }
            | Op::IfEq { .. }
            | Op::IfNe { .. }
            | Op::IfLt { .. }
            | Op::IfLe { .. }
            | Op::IfGt { .. }
            | Op::IfGe { .. }
            | Op::IfStrictEq { .. }
            | Op::IfStrictNe { .. }
            | Op::IfNge { .. }
            | Op::IfNgt { .. }
            | Op::IfNle { .. }
            | Op::IfNlt { .. }
    )
}

/// Find all basic block start indices. A branch or switch target that is not
/// an instruction boundary is an error.
fn find_block_starts(
    ops: &[LocatedOp],
    offset_map: &HashMap<usize, usize>,
) -> Result<BTreeSet<usize>, String> {
    let mut starts = BTreeSet::new();
    starts.insert(0);

    for (i, loc) in ops.iter().enumerate() {
        match &loc.op {
            // Unconditional jump and conditional branches
            Op::Jump { offset }
            | Op::IfTrue { offset }
            | Op::IfFalse { offset }
            | Op::IfEq { offset }
            | Op::IfNe { offset }
            | Op::IfLt { offset }
            | Op::IfLe { offset }
            | Op::IfGt { offset }
            | Op::IfGe { offset }
            | Op::IfStrictEq { offset }
            | Op::IfStrictNe { offset }
            | Op::IfNge { offset }
            | Op::IfNgt { offset }
            | Op::IfNle { offset }
            | Op::IfNlt { offset } => {
                let target = resolve_branch_target(ops, offset_map, i, *offset)
                    .ok_or_else(|| unresolved_branch(ops, i, loc))?;
                starts.insert(target);
                if i + 1 < ops.len() {
                    starts.insert(i + 1);
                }
            }
            // Switch
            Op::LookupSwitch(switch) => {
                for &case_offset in
                    std::iter::once(&switch.default_offset).chain(switch.case_offsets.iter())
                {
                    let target = resolve_switch_target(ops, offset_map, i, case_offset)
                        .ok_or_else(|| {
                            unrepresentable(loc, "switch target is not an instruction boundary")
                        })?;
                    starts.insert(target);
                }
                if i + 1 < ops.len() {
                    starts.insert(i + 1);
                }
            }
            // Return terminators
            Op::ReturnValue | Op::ReturnVoid => {
                if i + 1 < ops.len() {
                    starts.insert(i + 1);
                }
            }
            _ => {}
        }
    }

    Ok(starts)
}

/// The error for a branch whose target has no instruction.
fn unresolved_branch(ops: &[LocatedOp], op_idx: usize, loc: &LocatedOp) -> String {
    if op_idx + 1 >= ops.len() {
        unrepresentable(
            loc,
            "branch is the last instruction, so there is no next instruction to base its relative offset on",
        )
    } else {
        unrepresentable(loc, "branch target is not an instruction boundary")
    }
}

/// Prepare arguments for a branch to `target_block`.
///
/// On first visit, creates block params from the current stack types.
/// On subsequent visits, reuses the existing params; the operand stack depth
/// must match, as the AVM2 verifier requires at every merge point.
fn prepare_branch_args(
    fb: &mut FunctionBuilder,
    stack: &[ValueId],
    target_block: BlockId,
    target_op_idx: usize,
    block_param_values: &mut HashMap<usize, Vec<ValueId>>,
) -> Result<Vec<ValueId>, String> {
    let params = block_param_values.entry(target_op_idx).or_insert_with(|| {
        // First time branching to this block — create params from stack types.
        let types: Vec<Type> = stack.iter().map(|v| fb.value_type(*v)).collect();
        fb.add_block_params(target_block, &types)
    });
    if params.len() != stack.len() {
        return Err(format!(
            "operand stack depth {} at a branch to op {target_op_idx} does not match the target's depth {}",
            stack.len(),
            params.len()
        ));
    }
    // Return the current stack values as branch arguments.
    Ok(stack.to_vec())
}

/// Translate a single AVM2 opcode.
#[allow(clippy::too_many_arguments)]
fn translate_op(
    fb: &mut FunctionBuilder,
    ops: &[LocatedOp],
    op_idx: usize,
    abc: &AbcFile,
    offset_map: &HashMap<usize, usize>,
    block_map: &HashMap<usize, BlockId>,
    stack: &mut Vec<ValueId>,
    scope_stack: &mut ScopeStack,
    locals: &mut Registers,
    block_param_values: &mut HashMap<usize, Vec<ValueId>>,
    named_registers: &mut HashSet<u8>,
    debug_reg_offset: usize,
    num_params: usize,
    num_locals: usize,
    context: MethodContext,
    this_values: &mut ThisValues,
    program_classes: &ProgramClasses,
) -> Result<(), String> {
    let pool = &abc.constant_pool;
    let loc = &ops[op_idx];
    match &loc.op {
        // ====================================================================
        // Constants
        // ====================================================================
        Op::PushByte { value } => {
            // AVM2 pushbyte sign-extends: 0xFF is -1, not 255. The pushed
            // value is an AVM2 `int` (Overview, `pushbyte`), 32 bits wide.
            let v = fb.const_int(i32::from(*value as i8));
            stack.push(v);
        }
        Op::PushShort { value } => {
            // An AVM2 `int` (Overview, `pushshort`), 32 bits wide.
            let v = fb.const_int(i32::from(*value));
            stack.push(v);
        }
        Op::PushInt { value } => {
            let val = pool_const(&pool.ints, value.0, "int", loc)?;
            let v = fb.const_int(val);
            stack.push(v);
        }
        Op::PushUint { value } => {
            let val = pool_const(&pool.uints, value.0, "uint", loc)? as u64;
            let v = fb.const_uint(val);
            stack.push(v);
        }
        Op::PushDouble { value } => {
            let val = pool_const(&pool.doubles, value.0, "double", loc)?;
            let v = fb.const_float(val);
            stack.push(v);
        }
        Op::PushString { value } => {
            let s = pool_string(pool, value)?;
            let v = fb.const_string(s);
            stack.push(v);
        }
        Op::PushTrue => {
            let v = fb.const_bool(true);
            stack.push(v);
        }
        Op::PushFalse => {
            let v = fb.const_bool(false);
            stack.push(v);
        }
        Op::PushNull => {
            let v = fb.const_null();
            stack.push(v);
        }
        Op::PushUndefined => {
            return Err(unrepresentable(loc, "the IR has no undefined constant"));
        }
        Op::PushNaN => {
            let v = fb.const_float(f64::NAN);
            stack.push(v);
        }
        Op::PushNamespace { .. } => {
            return Err(unrepresentable(loc, "the IR has no namespace value"));
        }

        // ====================================================================
        // Local variable access
        // ====================================================================
        Op::GetLocal { index } => {
            let idx = *index as usize;
            check_local(locals, idx, loc)?;

            let v = locals.load(fb, idx);
            if idx == 0 {
                this_values.record(v);
            }
            stack.push(v);
        }
        Op::SetLocal { index } => {
            let idx = *index as usize;
            let val = pop1(stack, loc)?;
            check_local(locals, idx, loc)?;
            locals.store(fb, idx, val);
        }
        Op::Kill { .. } => {
            return Err(unrepresentable(
                loc,
                "kill sets the register to undefined and the IR has no undefined constant",
            ));
        }

        Op::Add => {
            // AVM2 `add` (AVM2 Overview, `add`; ES3 11.6.1): numeric addition
            // when both operands are Numbers, concatenation when both are
            // Strings; every other pair needs ToPrimitive, so it is the
            // `add_val` primitive and the result is a Number or a String.
            let (b, a) = (pop1(stack, loc)?, pop1(stack, loc)?);
            let (ta, tb) = (fb.value_type(a), fb.value_type(b));
            let v = if is_number(&ta) && is_number(&tb) {
                let a = to_f64(fb, a);
                let b = to_f64(fb, b);
                fb.add(a, b).map_err(|e| e.to_string())?
            } else if ta == Type::String && tb == Type::String {
                call_named(fb, "concat_str", &[a, b], Type::String)?
            } else {
                call_named(fb, primitives::ADD, &[a, b], Type::Value)?
            };
            stack.push(v);
        }
        Op::AddI => {
            int_binary(fb, stack, loc, "add_i32")?;
        }
        Op::Subtract => {
            // AVM2 `subtract` applies ToNumber to both operands (same
            // `coerce` the translator emits for `convert_d`), so the typed
            // f64 builtin is correct regardless of the incoming types.
            let (b, a) = (pop1(stack, loc)?, pop1(stack, loc)?);
            let a = fb.coerce(a, Type::Float(64));
            let b = fb.coerce(b, Type::Float(64));
            let v = fb.sub(a, b).map_err(|e| e.to_string())?;
            stack.push(v);
        }
        Op::SubtractI => {
            int_binary(fb, stack, loc, "sub_i32")?;
        }
        Op::Multiply => {
            let (b, a) = (pop1(stack, loc)?, pop1(stack, loc)?);
            let a = fb.coerce(a, Type::Float(64));
            let b = fb.coerce(b, Type::Float(64));
            let v = fb.mul(a, b).map_err(|e| e.to_string())?;
            stack.push(v);
        }
        Op::MultiplyI => {
            int_binary(fb, stack, loc, "mul_i32")?;
        }
        Op::Divide => {
            let (b, a) = (pop1(stack, loc)?, pop1(stack, loc)?);
            let a = fb.coerce(a, Type::Float(64));
            let b = fb.coerce(b, Type::Float(64));
            let v = fb.div(a, b).map_err(|e| e.to_string())?;
            stack.push(v);
        }
        Op::Modulo => {
            let (b, a) = (pop1(stack, loc)?, pop1(stack, loc)?);
            let a = fb.coerce(a, Type::Float(64));
            let b = fb.coerce(b, Type::Float(64));
            let v = fb.rem(a, b).map_err(|e| e.to_string())?;
            stack.push(v);
        }
        Op::Negate => {
            let a = pop1(stack, loc)?;
            let a = fb.coerce(a, Type::Float(64));
            let v = fb.neg(a).map_err(|e| e.to_string())?;
            stack.push(v);
        }
        Op::NegateI => {
            // `negate_i`: ToInt32 and then the int negation, which is
            // `0 - value` in wrapping 32-bit arithmetic.
            let a = pop1(stack, loc)?;
            let a = to_int32(fb, a);
            let zero = fb.const_int(0);
            let v = call_named(fb, "sub_i32", &[zero, a], Type::Int(32))?;
            stack.push(v);
        }
        Op::Increment => {
            let a = pop1(stack, loc)?;
            let a = fb.coerce(a, Type::Float(64));
            let one = fb.const_float(1.0);
            let v = fb.add(a, one).map_err(|e| e.to_string())?;
            stack.push(v);
        }
        Op::IncrementI => {
            let a = pop1(stack, loc)?;
            let a = to_int32(fb, a);
            let one = fb.const_int(1);
            let v = call_named(fb, "add_i32", &[a, one], Type::Int(32))?;
            stack.push(v);
        }
        Op::Decrement => {
            let a = pop1(stack, loc)?;
            let a = fb.coerce(a, Type::Float(64));
            let one = fb.const_float(1.0);
            let v = fb.sub(a, one).map_err(|e| e.to_string())?;
            stack.push(v);
        }
        Op::DecrementI => {
            let a = pop1(stack, loc)?;
            let a = to_int32(fb, a);
            let one = fb.const_int(1);
            let v = call_named(fb, "sub_i32", &[a, one], Type::Int(32))?;
            stack.push(v);
        }
        Op::IncLocal { index } => {
            let idx = *index as usize;
            check_local(locals, idx, loc)?;

            let val = locals.load(fb, idx);
            let val = fb.coerce(val, Type::Float(64));
            let one = fb.const_float(1.0);
            let inc = fb.add(val, one).map_err(|e| e.to_string())?;
            locals.store(fb, idx, inc);
        }
        Op::IncLocalI { index } => {
            let idx = *index as usize;
            check_local(locals, idx, loc)?;
            let val = locals.load(fb, idx);
            let val = to_int32(fb, val);
            let one = fb.const_int(1);
            let inc = call_named(fb, "add_i32", &[val, one], Type::Int(32))?;
            locals.store(fb, idx, inc);
        }
        Op::DecLocal { index } => {
            let idx = *index as usize;
            check_local(locals, idx, loc)?;

            let val = locals.load(fb, idx);
            let val = fb.coerce(val, Type::Float(64));
            let one = fb.const_float(1.0);
            let dec = fb.sub(val, one).map_err(|e| e.to_string())?;
            locals.store(fb, idx, dec);
        }
        Op::DecLocalI { index } => {
            let idx = *index as usize;
            check_local(locals, idx, loc)?;
            let val = locals.load(fb, idx);
            let val = to_int32(fb, val);
            let one = fb.const_int(1);
            let dec = call_named(fb, "sub_i32", &[val, one], Type::Int(32))?;
            locals.store(fb, idx, dec);
        }

        // ====================================================================
        // Bitwise
        // ====================================================================
        Op::BitAnd => {
            int_binary(fb, stack, loc, "bitand_i32")?;
        }
        Op::BitOr => {
            int_binary(fb, stack, loc, "bitor_i32")?;
        }
        Op::BitXor => {
            int_binary(fb, stack, loc, "bitxor_i32")?;
        }
        Op::BitNot => {
            let a = pop1(stack, loc)?;
            let a = to_int32(fb, a);
            let v = call_named(fb, "bitnot_i32", &[a], Type::Int(32))?;
            stack.push(v);
        }
        // The shift builtins take the count already reduced to its low five
        // bits by the builtin itself, so converting both operands with
        // ToInt32 is exactly `ToInt32(a) << (ToUint32(b) & 0x1F)`.
        Op::LShift => {
            int_binary(fb, stack, loc, "shl_i32")?;
        }
        Op::RShift => {
            int_binary(fb, stack, loc, "shr_i32")?;
        }
        Op::URShift => {
            // The result is the unsigned 32-bit value (AVM2 Overview, `urshift`).
            let (b, a) = (pop1(stack, loc)?, pop1(stack, loc)?);
            let v = fb.ushr(a, b);
            stack.push(v);
        }

        // ====================================================================
        // Comparison
        // ====================================================================
        Op::Equals => {
            let (b, a) = (pop1(stack, loc)?, pop1(stack, loc)?);
            let v = equality(fb, a, b, false, false)?;
            stack.push(v);
        }
        Op::StrictEquals => {
            let (b, a) = (pop1(stack, loc)?, pop1(stack, loc)?);
            let v = equality(fb, a, b, true, false)?;
            stack.push(v);
        }
        Op::LessThan => {
            let (b, a) = (pop1(stack, loc)?, pop1(stack, loc)?);
            let v = relational(fb, CmpKind::Lt, a, b)?;
            stack.push(v);
        }
        Op::LessEquals => {
            let (b, a) = (pop1(stack, loc)?, pop1(stack, loc)?);
            let v = relational(fb, CmpKind::Le, a, b)?;
            stack.push(v);
        }
        Op::GreaterThan => {
            let (b, a) = (pop1(stack, loc)?, pop1(stack, loc)?);
            let v = relational(fb, CmpKind::Gt, a, b)?;
            stack.push(v);
        }
        Op::GreaterEquals => {
            let (b, a) = (pop1(stack, loc)?, pop1(stack, loc)?);
            let v = relational(fb, CmpKind::Ge, a, b)?;
            stack.push(v);
        }
        Op::Not => {
            // ToBoolean and then negation (AVM2 Overview, `not`; ES3 9.2).
            let a = pop1(stack, loc)?;
            let a = to_bool(fb, a);
            let v = fb.not(a);
            stack.push(v);
        }

        // ====================================================================
        // Type coercion / conversion
        // ====================================================================
        Op::CoerceA => {
            // Coerce to * (any) — leaves the value unchanged.
        }
        Op::CoerceB | Op::ConvertB => {
            let a = pop1(stack, loc)?;
            let v = fb.coerce(a, Type::Bool);
            stack.push(v);
        }
        Op::CoerceD | Op::ConvertD => {
            let a = pop1(stack, loc)?;
            let v = fb.coerce(a, Type::Float(64));
            stack.push(v);
        }
        Op::CoerceI | Op::ConvertI => {
            let a = pop1(stack, loc)?;
            let v = fb.coerce(a, Type::Int(32));
            stack.push(v);
        }
        Op::CoerceU | Op::ConvertU => {
            let a = pop1(stack, loc)?;
            let v = fb.coerce(a, Type::UInt(32));
            stack.push(v);
        }
        Op::ConvertS => {
            let a = pop1(stack, loc)?;
            let v = fb.coerce(a, Type::String);
            stack.push(v);
        }
        Op::CoerceS => {
            return Err(unrepresentable(loc, COERCE_S));
        }
        Op::CoerceO | Op::ConvertO => {
            return Err(unrepresentable(
                loc,
                "the target type `Object` has no IR type, and convert_o's null check has no IR form",
            ));
        }
        Op::Coerce { index } => {
            let a = pop1(stack, loc)?;
            let ty = typed_operand(pool, index, program_classes, loc)?;
            if !matches!(
                ty,
                Type::Int(32) | Type::UInt(32) | Type::Float(64) | Type::Bool
            ) {
                return Err(unrepresentable(loc, COERCE_TARGET));
            }
            let v = fb.coerce(a, ty);
            stack.push(v);
        }

        Op::IsType { index } => {
            let a = pop1(stack, loc)?;
            let ty = typed_operand(pool, index, program_classes, loc)?;
            // The target's check is `typeof x === "number"` for every numeric
            // type, which is `is Number` but not `is int` or `is uint`.
            if !matches!(ty, Type::Float(64) | Type::Bool | Type::String) {
                return Err(unrepresentable(loc, IS_TARGET));
            }
            let v = fb.type_check(a, ty);
            stack.push(v);
        }
        Op::IsTypeLate => {
            return Err(unrepresentable(
                loc,
                "the type operand comes from the stack and has no IR type",
            ));
        }
        Op::AsType { .. } => {
            return Err(unrepresentable(loc, AS_TYPE));
        }
        Op::AsTypeLate => {
            return Err(unrepresentable(
                loc,
                "the type operand comes from the stack and has no IR type",
            ));
        }
        Op::InstanceOf => {
            return Err(unrepresentable(
                loc,
                "the type operand comes from the stack and has no IR type",
            ));
        }
        Op::TypeOf => {
            return Err(unrepresentable(loc, TYPEOF));
        }

        Op::Dup => {
            let a = *stack.last().ok_or_else(|| underflow(loc))?;
            stack.push(a);
        }
        Op::Swap => {
            let (b, a) = (pop1(stack, loc)?, pop1(stack, loc)?);
            stack.push(b);
            stack.push(a);
        }
        Op::Pop => {
            pop1(stack, loc)?;
        }

        // ====================================================================
        // Scope stack
        // ====================================================================
        Op::PushScope => {
            if !in_entry_block(block_map, op_idx) {
                return Err(unrepresentable(loc, SCOPE_OUTSIDE_ENTRY));
            }
            let val = pop1(stack, loc)?;
            scope_stack.push(val);
        }
        Op::PushWith => {
            return Err(unrepresentable(
                loc,
                "a with-scope also searches dynamic properties, which the scope lookups do not model",
            ));
        }
        Op::PopScope => {
            if !in_entry_block(block_map, op_idx) {
                return Err(unrepresentable(loc, SCOPE_OUTSIDE_ENTRY));
            }
            scope_stack.pop().ok_or_else(|| underflow(loc))?;
        }
        Op::GetScopeObject { index } => {
            let v = scope_stack.get(*index as usize).ok_or_else(|| {
                unrepresentable(
                    loc,
                    "scope stack entry is not in the method's own scope stack",
                )
            })?;
            stack.push(v);
        }
        Op::GetGlobalScope => {
            let v = scope_stack.global().ok_or_else(|| {
                unrepresentable(
                    loc,
                    "global scope is not in the method's own scope stack (it is empty or captured outer scopes sit below it)",
                )
            })?;
            stack.push(v);
        }
        Op::GetOuterScope { .. } => {
            return Err(unrepresentable(loc, OUTER_SCOPE));
        }

        // ====================================================================
        // Property access
        // ====================================================================
        Op::GetProperty { .. }
        | Op::SetProperty { .. }
        | Op::InitProperty { .. }
        | Op::CallProperty { .. }
        | Op::CallPropVoid { .. } => {
            return Err(unrepresentable(loc, PROPERTY_ACCESS));
        }
        Op::DeleteProperty { .. } => {
            return Err(unrepresentable(loc, DELETE_PROPERTY));
        }
        Op::GetSlot { .. } | Op::SetSlot { .. } => {
            return Err(unrepresentable(
                loc,
                "slot ids resolve through slot traits, whose type defaults and initial values are not represented",
            ));
        }
        Op::GetGlobalSlot { .. } => {
            return Err(unrepresentable(
                loc,
                "global slots are not resolved to a global",
            ));
        }
        Op::SetGlobalSlot { .. } => {
            return Err(unrepresentable(
                loc,
                "global slots are not resolved to a global",
            ));
        }
        Op::GetSuper { .. }
        | Op::SetSuper { .. }
        | Op::CallSuper { .. }
        | Op::CallSuperVoid { .. } => {
            return Err(unrepresentable(loc, SUPER_ACCESS));
        }
        Op::GetLex { .. } => {
            return Err(unrepresentable(
                loc,
                "the scope-chain lookup is not resolved to a binding, and it may name a class defined outside the program",
            ));
        }

        // ====================================================================
        // Find property (scope chain)
        // ====================================================================
        Op::FindProperty { .. } | Op::FindPropStrict { .. } | Op::FindDef { .. } => {
            return Err(unrepresentable(
                loc,
                "the scope-chain lookup is not resolved to a binding, and it may name a class defined outside the program",
            ));
        }

        // ====================================================================
        // Calls
        // ====================================================================
        Op::CallPropLex { .. } => {
            return Err(unrepresentable(loc, CALL_PROP_LEX));
        }
        Op::CallStatic { .. } => {
            return Err(unrepresentable(
                loc,
                "callstatic's method index is not resolved to a callee",
            ));
        }
        Op::CallMethod { .. } => {
            return Err(unrepresentable(
                loc,
                "callmethod's dispatch id is not resolved to a method",
            ));
        }
        Op::Call { .. } => {
            return Err(unrepresentable(loc, CALL_OP));
        }

        // ====================================================================
        // Construction
        // ====================================================================
        Op::Construct { .. } => {
            return Err(unrepresentable(loc, CONSTRUCT));
        }
        Op::ConstructProp { .. } => {
            return Err(unrepresentable(loc, CONSTRUCT));
        }
        Op::ConstructSuper { num_args } => {
            let n = *num_args as usize;
            let args = pop_n(stack, n, loc)?;
            let obj = pop1(stack, loc)?;
            // The only constructsuper translated is the zero-argument call of
            // an `Object`-derived constructor on `this`: Object's constructor
            // has no effect, and the target omits the call. A call to a
            // program class's constructor is not checked against that
            // constructor's required and optional parameter counts, nor
            // against the target's rule that `super()` precede any use of
            // `this`.
            if context != MethodContext::ObjectConstructor {
                return Err(unrepresentable(loc, SUPER_CONTEXT));
            }
            if !this_values.is_this(obj) {
                return Err(unrepresentable(loc, SUPER_RECEIVER));
            }
            if !args.is_empty() {
                return Err(unrepresentable(loc, SUPER_ARGS));
            }
            fb.system_call("Flash.Class", "constructSuper", &[obj], Type::Void);
        }

        // ====================================================================
        // Object / Array creation
        // ====================================================================
        Op::NewObject { num_args } => {
            // Pops num_args * 2 values (name, value pairs)
            let n = (*num_args as usize) * 2;
            let pairs = pop_n(stack, n, loc)?;
            // A key must be a string constant: the target builds an object
            // literal, and a `__proto__` key in one sets the prototype instead
            // of defining a property.
            for key in pairs.chunks_exact(2).map(|pair| pair[0]) {
                match fb.try_get_const(key) {
                    Some(Constant::String(name)) if name != "__proto__" => {}
                    _ => return Err(unrepresentable(loc, OBJECT_KEY)),
                }
            }
            let ty = fb.fresh_var();
            let v = fb.system_call("Flash.Object", "newObject", &pairs, ty);
            stack.push(v);
        }
        Op::NewArray { .. } => {
            return Err(unrepresentable(loc, ARRAY));
        }
        Op::NewActivation => {
            return Err(unrepresentable(loc, NEW_ACTIVATION));
        }
        Op::NewFunction { .. } => {
            return Err(unrepresentable(loc, NEW_FUNCTION));
        }
        Op::NewClass { .. } => {
            return Err(unrepresentable(loc, "newclass is not translated"));
        }
        Op::NewCatch { .. } => {
            return Err(unrepresentable(loc, NEW_CATCH));
        }
        Op::ApplyType { .. } => {
            return Err(unrepresentable(
                loc,
                "generic type instantiation (`Vector.<T>`) has no IR representation",
            ));
        }

        Op::Jump { offset } => {
            let (target_idx, target_block) =
                branch_target(ops, offset_map, block_map, op_idx, *offset, loc)?;
            let args =
                prepare_branch_args(fb, stack, target_block, target_idx, block_param_values)?;
            fb.br(target_block, &args).map_err(|e| e.to_string())?;
        }
        Op::IfTrue { offset } => {
            let a = pop1(stack, loc)?;
            let cond = to_bool(fb, a);
            conditional_branch(
                fb,
                ops,
                offset_map,
                block_map,
                stack,
                block_param_values,
                op_idx,
                *offset,
                loc,
                cond,
                true,
            )?;
        }
        Op::IfFalse { offset } => {
            let a = pop1(stack, loc)?;
            let cond = to_bool(fb, a);
            conditional_branch(
                fb,
                ops,
                offset_map,
                block_map,
                stack,
                block_param_values,
                op_idx,
                *offset,
                loc,
                cond,
                false,
            )?;
        }
        Op::IfEq { offset } | Op::IfNe { offset } => {
            let negate = matches!(loc.op, Op::IfNe { .. });
            let (b, a) = (pop1(stack, loc)?, pop1(stack, loc)?);
            let cond = equality(fb, a, b, false, negate)?;
            conditional_branch(
                fb,
                ops,
                offset_map,
                block_map,
                stack,
                block_param_values,
                op_idx,
                *offset,
                loc,
                cond,
                true,
            )?;
        }
        Op::IfLt { offset } => {
            let (b, a) = (pop1(stack, loc)?, pop1(stack, loc)?);
            let cond = relational(fb, CmpKind::Lt, a, b)?;
            conditional_branch(
                fb,
                ops,
                offset_map,
                block_map,
                stack,
                block_param_values,
                op_idx,
                *offset,
                loc,
                cond,
                true,
            )?;
        }
        Op::IfLe { offset } => {
            let (b, a) = (pop1(stack, loc)?, pop1(stack, loc)?);
            let cond = relational(fb, CmpKind::Le, a, b)?;
            conditional_branch(
                fb,
                ops,
                offset_map,
                block_map,
                stack,
                block_param_values,
                op_idx,
                *offset,
                loc,
                cond,
                true,
            )?;
        }
        Op::IfGt { offset } => {
            let (b, a) = (pop1(stack, loc)?, pop1(stack, loc)?);
            let cond = relational(fb, CmpKind::Gt, a, b)?;
            conditional_branch(
                fb,
                ops,
                offset_map,
                block_map,
                stack,
                block_param_values,
                op_idx,
                *offset,
                loc,
                cond,
                true,
            )?;
        }
        Op::IfGe { offset } => {
            let (b, a) = (pop1(stack, loc)?, pop1(stack, loc)?);
            let cond = relational(fb, CmpKind::Ge, a, b)?;
            conditional_branch(
                fb,
                ops,
                offset_map,
                block_map,
                stack,
                block_param_values,
                op_idx,
                *offset,
                loc,
                cond,
                true,
            )?;
        }
        Op::IfStrictEq { offset } => {
            let (b, a) = (pop1(stack, loc)?, pop1(stack, loc)?);
            let cond = equality(fb, a, b, true, false)?;
            conditional_branch(
                fb,
                ops,
                offset_map,
                block_map,
                stack,
                block_param_values,
                op_idx,
                *offset,
                loc,
                cond,
                true,
            )?;
        }
        Op::IfStrictNe { offset } => {
            let (b, a) = (pop1(stack, loc)?, pop1(stack, loc)?);
            let cond = equality(fb, a, b, true, true)?;
            conditional_branch(
                fb,
                ops,
                offset_map,
                block_map,
                stack,
                block_param_values,
                op_idx,
                *offset,
                loc,
                cond,
                true,
            )?;
        }
        Op::IfNge { offset } => {
            let (b, a) = (pop1(stack, loc)?, pop1(stack, loc)?);
            let ge = relational(fb, CmpKind::Ge, a, b)?;
            let cond = fb.not(ge);
            conditional_branch(
                fb,
                ops,
                offset_map,
                block_map,
                stack,
                block_param_values,
                op_idx,
                *offset,
                loc,
                cond,
                true,
            )?;
        }
        Op::IfNgt { offset } => {
            let (b, a) = (pop1(stack, loc)?, pop1(stack, loc)?);
            let gt = relational(fb, CmpKind::Gt, a, b)?;
            let cond = fb.not(gt);
            conditional_branch(
                fb,
                ops,
                offset_map,
                block_map,
                stack,
                block_param_values,
                op_idx,
                *offset,
                loc,
                cond,
                true,
            )?;
        }
        Op::IfNle { .. } | Op::IfNlt { .. } => {
            return Err(unrepresentable(loc, NEGATED_RELATIONAL));
        }

        Op::LookupSwitch(switch) => {
            let value = pop1(stack, loc)?;
            let mut cases = Vec::new();
            for (i, &case_offset) in switch.case_offsets.iter().enumerate() {
                let (target_idx, target_block) =
                    switch_target(ops, offset_map, block_map, op_idx, case_offset, loc)?;
                let args =
                    prepare_branch_args(fb, stack, target_block, target_idx, block_param_values)?;
                let case = i32::try_from(i).map_err(|_| {
                    unrepresentable(
                        loc,
                        "a lookupswitch case index outside the range of an AVM2 `int`",
                    )
                })?;
                cases.push((Constant::Int(case), target_block, args));
            }
            let (default_idx, default_block) = switch_target(
                ops,
                offset_map,
                block_map,
                op_idx,
                switch.default_offset,
                loc,
            )?;
            let default_args =
                prepare_branch_args(fb, stack, default_block, default_idx, block_param_values)?;
            fb.switch(value, cases, (default_block, default_args))
                .map_err(|e| e.to_string())?;
        }

        Op::ReturnValue => {
            let val = pop1(stack, loc)?;
            fb.ret(Some(val));
        }
        Op::ReturnVoid => {
            fb.ret(None);
        }
        Op::Throw => {
            return Err(unrepresentable(
                loc,
                "the IR has no throw terminator, so control would fall through",
            ));
        }

        // ====================================================================
        // Iterator / enumeration
        // ====================================================================
        Op::HasNext => {
            return Err(unrepresentable(loc, ITERATOR));
        }
        Op::HasNext2 { .. } => {
            return Err(unrepresentable(loc, ITERATOR));
        }
        Op::NextName => {
            return Err(unrepresentable(loc, ITERATOR));
        }
        Op::NextValue => {
            return Err(unrepresentable(loc, ITERATOR));
        }
        Op::In => {
            return Err(unrepresentable(loc, IN_OP));
        }

        // ====================================================================
        // Domain memory (Alchemy ops)
        // ====================================================================
        Op::Li8 => {
            return Err(unrepresentable(loc, DOMAIN_MEMORY));
        }
        Op::Li16 => {
            return Err(unrepresentable(loc, DOMAIN_MEMORY));
        }
        Op::Li32 => {
            return Err(unrepresentable(loc, DOMAIN_MEMORY));
        }
        Op::Lf32 => {
            return Err(unrepresentable(loc, DOMAIN_MEMORY));
        }
        Op::Lf64 => {
            return Err(unrepresentable(loc, DOMAIN_MEMORY));
        }
        Op::Si8 => {
            return Err(unrepresentable(loc, DOMAIN_MEMORY));
        }
        Op::Si16 => {
            return Err(unrepresentable(loc, DOMAIN_MEMORY));
        }
        Op::Si32 => {
            return Err(unrepresentable(loc, DOMAIN_MEMORY));
        }
        Op::Sf32 => {
            return Err(unrepresentable(loc, DOMAIN_MEMORY));
        }
        Op::Sf64 => {
            return Err(unrepresentable(loc, DOMAIN_MEMORY));
        }
        Op::Sxi1 => {
            return Err(unrepresentable(loc, DOMAIN_MEMORY));
        }
        Op::Sxi8 => {
            return Err(unrepresentable(loc, DOMAIN_MEMORY));
        }
        Op::Sxi16 => {
            return Err(unrepresentable(loc, DOMAIN_MEMORY));
        }

        // ====================================================================
        // XML
        // ====================================================================
        Op::EscXAttr => {
            return Err(unrepresentable(loc, XML_OP));
        }
        Op::EscXElem => {
            return Err(unrepresentable(loc, XML_OP));
        }
        Op::CheckFilter => {
            return Err(unrepresentable(loc, XML_OP));
        }
        Op::GetDescendants { .. } => {
            return Err(unrepresentable(loc, XML_OP));
        }
        Op::Dxns { .. } => {
            return Err(unrepresentable(loc, XML_OP));
        }
        Op::DxnsLate => {
            return Err(unrepresentable(loc, XML_OP));
        }

        // ====================================================================
        // Debug / no-ops
        // ====================================================================
        Op::Debug {
            is_local_register,
            register_name,
            register,
        } => {
            // Only DI_LOCAL debug entries name a register; other kinds carry
            // no register.
            if *is_local_register {
                // Op::Debug registers skip `this`: register 0 = first
                // actual parameter.  Apply offset to align with our
                // locals[] array which includes `this` at index 0.
                let idx = *register as usize + debug_reg_offset;
                if idx >= num_locals {
                    return Err(unrepresentable(
                        loc,
                        &format!("register {idx} is out of range ({num_locals} registers)"),
                    ));
                }
                // Only parameter registers exist in the translation; a name
                // for any other register has no value to attach to.
                if idx < num_params {
                    // AVM2 reuses registers for unrelated local variables
                    // later in the method body; keep only the first name so
                    // earlier variables are not mislabelled.
                    if named_registers.insert(*register) {
                        let name = pool_string(pool, register_name)?;
                        // Name the param value for the function signature,
                        // AND name the alloc slot so Mem2Reg can transfer
                        // the name to phi values when the param is reassigned.
                        fb.name_value(fb.param(idx), name.clone());
                        fb.name_value(locals.slots[idx], name);
                    }
                }
            }
        }
        Op::DebugFile { .. }
        | Op::Bkpt
        | Op::BkptLine { .. }
        | Op::Timestamp
        | Op::Nop
        | Op::Label => {
            // No-op
        }
        Op::DebugLine { .. } => {
            // Could set span info on subsequent instructions, but skip for now.
        }
    }
    Ok(())
}

/// Pop one value from the operand stack; underflow is a translation error.
fn pop1(stack: &mut Vec<ValueId>, loc: &LocatedOp) -> Result<ValueId, String> {
    stack.pop().ok_or_else(|| {
        format!(
            "operand stack underflow at byte offset {} ({:?})",
            loc.offset, loc.op
        )
    })
}

/// Whether a type is a Number in the ES3 sense: `int`, `uint` and `Number` are
/// one type, so their pairs compare and add as numbers.
fn is_number(ty: &Type) -> bool {
    matches!(ty, Type::Int(_) | Type::UInt(_) | Type::Float(_))
}

/// `ToInt32` (ES3 9.5): a no-op for a value that is already an `Int(32)`.
fn to_int32(fb: &mut FunctionBuilder, v: ValueId) -> ValueId {
    if fb.value_type(v) == Type::Int(32) {
        v
    } else {
        fb.coerce(v, Type::Int(32))
    }
}

/// `ToNumber` (ES3 9.3) of a value of a Number type.
fn to_f64(fb: &mut FunctionBuilder, v: ValueId) -> ValueId {
    if fb.value_type(v) == Type::Float(64) {
        v
    } else {
        fb.coerce(v, Type::Float(64))
    }
}

/// `ToBoolean` (ES3 9.2): a no-op for a `Bool`.
fn to_bool(fb: &mut FunctionBuilder, v: ValueId) -> ValueId {
    if fb.value_type(v) == Type::Bool {
        v
    } else {
        fb.coerce(v, Type::Bool)
    }
}

/// Call a registered function by name.
fn call_named(
    fb: &mut FunctionBuilder,
    name: &str,
    args: &[ValueId],
    ty: Type,
) -> Result<ValueId, String> {
    fb.try_call_named(name, args, ty).map_err(|e| e.to_string())
}

/// A binary operation on two `Int(32)` operands: `add_i`, `subtract_i` and
/// `multiply_i` convert both with ToInt32 and use the wrapping 32-bit
/// operation (AVM2 Overview, `add_i`, `subtract_i`, `multiply_i`; ES3 9.5).
/// `bitand`, `bitor`, `bitxor`, `lshift` and `rshift` convert `value1` with
/// ToInt32 and `value2` with ToInt32 (bitwise, ES3 11.10) or ToUint32 (shifts,
/// AVM2 Overview `lshift`, `rshift`; ES3 11.7); ToUint32 and ToInt32 give the
/// same 32 bits and the shift builtins reduce the count to its low five bits,
/// so ToInt32 on both is exact. The result is an `Int(32)`.
fn int_binary(
    fb: &mut FunctionBuilder,
    stack: &mut Vec<ValueId>,
    loc: &LocatedOp,
    builtin: &str,
) -> Result<(), String> {
    let (b, a) = (pop1(stack, loc)?, pop1(stack, loc)?);
    let a = to_int32(fb, a);
    let b = to_int32(fb, b);
    let v = call_named(fb, builtin, &[a, b], Type::Int(32))?;
    stack.push(v);
    Ok(())
}

/// `value1 < value2` and its siblings (AVM2 Overview, `lessthan`, `lessequals`,
/// `greaterthan`, `greaterequals`; ES3 11.8.5). `Lt` is true only when the
/// abstract relational comparison yields true; `Ge` is true when `value1 <
/// value2` yields false; `Gt` is `value2 < value1` yielding true; `Le` is
/// `value2 < value1` yielding false. An undefined result (a NaN operand) is
/// therefore false for all four.
///
/// Two Numbers or two Strings are compared directly (a Number comparison
/// follows IEEE 754 and a String comparison is by UTF-16 code unit, as
/// 11.8.5 steps 4-15 and 16-21 say); every other pair needs ToPrimitive and
/// is the primitive.
fn relational(
    fb: &mut FunctionBuilder,
    kind: CmpKind,
    a: ValueId,
    b: ValueId,
) -> Result<ValueId, String> {
    let (ta, tb) = (fb.value_type(a), fb.value_type(b));
    if (is_number(&ta) && is_number(&tb)) || (ta == Type::String && tb == Type::String) {
        return Ok(fb.cmp(kind, a, b));
    }
    let name = match kind {
        CmpKind::Lt => primitives::LT,
        CmpKind::Le => primitives::LE,
        CmpKind::Gt => primitives::GT,
        CmpKind::Ge => primitives::GE,
        CmpKind::Eq | CmpKind::Ne => unreachable!("relational is only called with ordered kinds"),
    };
    call_named(fb, name, &[a, b], Type::Bool)
}

/// Abstract equality (AVM2 Overview, `equals`, `ifeq`, `ifne`; ES3 11.9.3) or
/// strict equality (`strictequals`, `ifstricteq`, `ifstrictne`; ES3 11.9.6),
/// optionally negated. Two Numbers, two Strings or two Booleans have the same
/// type, where both algorithms are the same value comparison (11.9.3 step 1
/// and 11.9.6 steps 4-12); every other pair is the primitive.
fn equality(
    fb: &mut FunctionBuilder,
    a: ValueId,
    b: ValueId,
    strict: bool,
    negate: bool,
) -> Result<ValueId, String> {
    let (ta, tb) = (fb.value_type(a), fb.value_type(b));
    let same_type = (is_number(&ta) && is_number(&tb))
        || (ta == Type::String && tb == Type::String)
        || (ta == Type::Bool && tb == Type::Bool);
    if same_type {
        return Ok(fb.cmp(if negate { CmpKind::Ne } else { CmpKind::Eq }, a, b));
    }
    let name = match (strict, negate) {
        (false, false) => primitives::LOOSE_EQ,
        (false, true) => primitives::LOOSE_NE,
        (true, false) => primitives::STRICT_EQ,
        (true, true) => primitives::STRICT_NE,
    };
    call_named(fb, name, &[a, b], Type::Bool)
}

/// End the current block with a conditional branch: to the branch target when
/// `cond == jump_if`, otherwise to the next instruction. The operand stack
/// (already popped) is passed along both edges.
#[allow(clippy::too_many_arguments)]
fn conditional_branch(
    fb: &mut FunctionBuilder,
    ops: &[LocatedOp],
    offset_map: &HashMap<usize, usize>,
    block_map: &HashMap<usize, BlockId>,
    stack: &[ValueId],
    block_param_values: &mut HashMap<usize, Vec<ValueId>>,
    op_idx: usize,
    offset: i32,
    loc: &LocatedOp,
    cond: ValueId,
    jump_if: bool,
) -> Result<(), String> {
    let (target_idx, target_block) =
        branch_target(ops, offset_map, block_map, op_idx, offset, loc)?;
    let next_idx = op_idx + 1;
    let next_block = *block_map.get(&next_idx).ok_or_else(|| {
        unrepresentable(
            loc,
            "a conditional branch has no next instruction to fall through to",
        )
    })?;
    let taken = prepare_branch_args(fb, stack, target_block, target_idx, block_param_values)?;
    let fall = prepare_branch_args(fb, stack, next_block, next_idx, block_param_values)?;
    let result = if jump_if {
        fb.br_if(cond, target_block, &taken, next_block, &fall)
    } else {
        fb.br_if(cond, next_block, &fall, target_block, &taken)
    };
    result.map_err(|e| e.to_string())
}

/// Pop N values from the stack (in stack order, so last popped = deepest).
fn pop_n(stack: &mut Vec<ValueId>, n: usize, loc: &LocatedOp) -> Result<Vec<ValueId>, String> {
    if stack.len() < n {
        return Err(format!(
            "operand stack underflow at byte offset {}: {:?} needs {n} values, stack has {}",
            loc.offset,
            loc.op,
            stack.len()
        ));
    }
    let start = stack.len() - n;
    Ok(stack.drain(start..).collect())
}

/// A translation error for an opcode whose semantics the IR cannot express.
fn unrepresentable(loc: &LocatedOp, why: &str) -> String {
    format!(
        "unhandled opcode at byte offset {} ({:?}): {why}",
        loc.offset, loc.op
    )
}

const NEGATED_RELATIONAL: &str = "the AVM2 Overview contradicts itself for this branch: its computation sentence (`ifnlt`: jump when `value1 < value2` is false; `ifnle`: jump when `value2 < value1` is true) makes it the same as `ifge`/`ifgt`, while its own Notes say it jumps when the comparison is undefined, so the jump condition is not established";
const TYPEOF: &str = "AVM2 typeof returns \"xml\" for XML and \"object\" for a Class, and the target's typeof returns \"function\" for a class constructor and has no \"xml\"";
const OUTER_SCOPE: &str = "the captured outer scope has no IR value";
const DELETE_PROPERTY: &str =
    "AVM2 delete returns false for a fixed (trait) property and the target's delete removes it";
const COERCE_S: &str = "AVM2 coerce_s turns null and undefined into null, while the target's string coercion produces \"null\" and \"undefined\"";
const COERCE_TARGET: &str = "the target's coercion to this type is a type assertion without the TypeError AVM2 throws for a value of another type, or it differs from AVM2's coercion";
const IS_TARGET: &str = "the target's check for this type differs from AVM2's `is` (for int and uint it accepts any number)";
const AS_TYPE: &str =
    "AVM2 `as` returns null for a value of another type, which the target's cast does not";
const SCOPE_OUTSIDE_ENTRY: &str = "the scope stack is tracked in instruction order, not per control-flow path, so it can only change in the entry block";
const CALL_PROP_LEX: &str =
    "callproplex calls with a null receiver, which a method call on the object does not";
const CALL_OP: &str = "the receiver of `call` is passed as an ordinary first argument, which is neither a bound method closure (receiver ignored) nor a plain function value";
const SUPER_RECEIVER: &str = "the super operation's object is not provably `this` (the target's `super` always refers to `this`)";
const SUPER_CONTEXT: &str =
    "constructsuper is translated only in the constructor of a class whose superclass is `Object`";
const SUPER_ARGS: &str = "constructsuper with arguments is not translated: the arguments are not checked against the superclass constructor";
const CONSTRUCT: &str = "the constructed class is not resolved to a program class or a runtime class, and construction has no IR operation";
const OBJECT_KEY: &str = "an object literal key must be a string constant other than `__proto__`";
const ARRAY: &str = "the IR array has a uniform element type, while an AS3 Array is sparse and carries dynamic properties";
const NEW_ACTIVATION: &str =
    "the activation object is a scope for closures and traits, neither of which is represented";
const NEW_FUNCTION: &str =
    "a closure captures the scope stack and is called with its own `this`, which the IR cannot express";
const NEW_CATCH: &str =
    "a catch scope belongs to an exception handler, which has no IR representation";
const ITERATOR: &str =
    "AVM2 enumeration (hasnext, nextname, nextvalue) walks the VM's own key table, which the IR cannot express";
const IN_OP: &str =
    "AVM2 `in` converts a primitive operand to an object where the target's `in` throws";
const DOMAIN_MEMORY: &str =
    "domain memory (the program's `domainMemory` byte array and its load and store operations) has no IR representation";
const XML_OP: &str =
    "E4X (XML values, attributes, descendants, filters and namespaces) has no IR representation";
const PROPERTY_ACCESS: &str = "a property access depends on the receiver's class (a typed slot coerces the stored value to its type, a method read is bound to its receiver, a sealed class throws for an undeclared name, a getter or setter runs), and the receiver's class is not known here";
const SUPER_ACCESS: &str = "a super member access resolves through the superclass's traits (a method, accessor or slot), which are not looked up here, and the target's `super.name` only reaches methods and accessors";

/// Whether `op_idx` lies in the entry block (before any other block starts).
fn in_entry_block(block_map: &HashMap<usize, BlockId>, op_idx: usize) -> bool {
    block_map.keys().all(|&start| start == 0 || start > op_idx)
}

/// The parameter registers (register 0 is `this`) and what each holds.
///
/// An AVM2 register has no type of its own. On entry a parameter register holds
/// its argument, whose type is the declared one (avmplus
/// `Verifier::checkParams` seeds the frame from the signature), and a write
/// replaces that with whatever is written.
struct Registers {
    slots: Vec<ValueId>,
    param_types: Vec<Type>,
    written: Vec<bool>,
    /// The type each written register holds at the current instruction, or
    /// `None` where more than one block may have written it last.
    current: Vec<Option<Type>>,
}

impl Registers {
    fn new(params: &[Type], ops: &[LocatedOp]) -> Self {
        Self {
            slots: Vec::with_capacity(params.len()),
            param_types: params.to_vec(),
            written: (0..params.len())
                .map(|register| writes_register(ops, register))
                .collect(),
            current: params.iter().cloned().map(Some).collect(),
        }
    }

    /// The type of everything ever stored in the register's slot, which is
    /// only known for one that keeps its argument.
    fn slot_type(&self, fb: &mut FunctionBuilder, idx: usize) -> Type {
        if self.written[idx] {
            fb.fresh_var()
        } else {
            self.param_types[idx].clone()
        }
    }

    /// Start a block other than the entry block. (No branch reaches the entry
    /// block of a method with registers: it would have to pass the arguments.)
    fn enter_block(&mut self) {
        for (current, written) in self.current.iter_mut().zip(&self.written) {
            if *written {
                *current = None;
            }
        }
    }

    fn load(&self, fb: &mut FunctionBuilder, idx: usize) -> ValueId {
        let ty = self.current[idx].clone().unwrap_or_else(|| fb.fresh_var());
        fb.load(self.slots[idx], ty)
    }

    fn store(&mut self, fb: &mut FunctionBuilder, idx: usize, value: ValueId) {
        self.current[idx] = Some(fb.value_type(value));
        fb.store(self.slots[idx], value);
    }
}

/// Whether any instruction writes the register.
fn writes_register(ops: &[LocatedOp], register: usize) -> bool {
    ops.iter().any(|loc| match &loc.op {
        Op::SetLocal { index }
        | Op::IncLocal { index }
        | Op::IncLocalI { index }
        | Op::DecLocal { index }
        | Op::DecLocalI { index }
        | Op::Kill { index } => *index as usize == register,
        Op::HasNext2 {
            object_register,
            index_register,
        } => *object_register as usize == register || *index_register as usize == register,
        _ => false,
    })
}

/// The values read from register 0 (`this`), when the method never writes it.
struct ThisValues {
    stable: bool,
    values: HashSet<ValueId>,
}

impl ThisValues {
    fn new(has_self: bool, ops: &[LocatedOp]) -> Self {
        Self {
            stable: has_self && !writes_register(ops, 0),
            values: HashSet::new(),
        }
    }

    fn record(&mut self, value: ValueId) {
        if self.stable {
            self.values.insert(value);
        }
    }

    fn is_this(&self, value: ValueId) -> bool {
        self.values.contains(&value)
    }
}

fn underflow(loc: &LocatedOp) -> String {
    format!(
        "operand stack underflow at byte offset {} ({:?})",
        loc.offset, loc.op
    )
}

/// Look up a constant-pool entry (1-based; index 0 and out-of-range are errors).
fn pool_const<T: Copy>(
    entries: &[T],
    index: u32,
    kind: &str,
    loc: &LocatedOp,
) -> Result<T, String> {
    (index as usize)
        .checked_sub(1)
        .and_then(|i| entries.get(i))
        .copied()
        .ok_or_else(|| {
            unrepresentable(
                loc,
                &format!("{kind} constant-pool index {index} is out of range"),
            )
        })
}

/// A register access is only translated for a parameter register (including
/// `this`). AVM2 initialises every other register to `undefined` and does not
/// check that a register is written before it is read, and proving a
/// write-before-read on every path needs per-path tracking the translation
/// does not do.
fn check_local(locals: &Registers, idx: usize, loc: &LocatedOp) -> Result<(), String> {
    if idx < locals.slots.len() {
        Ok(())
    } else {
        Err(unrepresentable(
            loc,
            &format!(
                "register {idx} is not a parameter register ({} including `this`); AVM2 starts it as undefined and reads before writes are not tracked",
                locals.slots.len()
            ),
        ))
    }
}

/// The target type of a coerce / type-check / cast opcode. The target is
/// part of the opcode's behaviour, so a target with no IR type is an error
/// rather than an untyped operand.
fn typed_operand(
    pool: &swf::avm2::types::ConstantPool,
    index: &swf::avm2::types::Index<swf::avm2::types::Multiname>,
    program_classes: &ProgramClasses,
    loc: &LocatedOp,
) -> Result<Type, String> {
    resolve_named_type(pool, index, program_classes)?
        .ok_or_else(|| unrepresentable(loc, "the target type `*` or `Object` has no IR type"))
}

/// Resolve a branch offset to its target op index and IR block.
fn branch_target(
    ops: &[LocatedOp],
    offset_map: &HashMap<usize, usize>,
    block_map: &HashMap<usize, BlockId>,
    op_idx: usize,
    offset: i32,
    loc: &LocatedOp,
) -> Result<(usize, BlockId), String> {
    let target_idx = resolve_branch_target(ops, offset_map, op_idx, offset)
        .ok_or_else(|| unresolved_branch(ops, op_idx, loc))?;
    let block = *block_map
        .get(&target_idx)
        .ok_or_else(|| unrepresentable(loc, "branch target has no block"))?;
    Ok((target_idx, block))
}

/// Resolve a lookupswitch offset to its target op index and IR block.
fn switch_target(
    ops: &[LocatedOp],
    offset_map: &HashMap<usize, usize>,
    block_map: &HashMap<usize, BlockId>,
    op_idx: usize,
    offset: i32,
    loc: &LocatedOp,
) -> Result<(usize, BlockId), String> {
    let target_idx = resolve_switch_target(ops, offset_map, op_idx, offset)
        .ok_or_else(|| unrepresentable(loc, "switch target is not an instruction boundary"))?;
    let block = *block_map
        .get(&target_idx)
        .ok_or_else(|| unrepresentable(loc, "switch target has no block"))?;
    Ok((target_idx, block))
}

#[cfg(test)]
mod tests {
    use super::*;
    use swf::avm2::types::*;

    /// The runtime registry of a module with the Flash primitives registered.
    fn registry() -> HashMap<String, FuncId> {
        let mut mb = reincarnate_core::ir::ModuleBuilder::new("test");
        primitives::register_primitives(&mut mb).unwrap();
        mb.runtime_registry().clone()
    }

    fn empty_pool() -> ConstantPool {
        ConstantPool {
            ints: vec![],
            uints: vec![],
            doubles: vec![],
            strings: vec![],
            namespaces: vec![],
            namespace_sets: vec![],
            multinames: vec![],
        }
    }

    fn make_abc(pool: ConstantPool, bodies: Vec<MethodBody>, methods: Vec<Method>) -> AbcFile {
        AbcFile {
            major_version: 46,
            minor_version: 16,
            constant_pool: pool,
            methods,
            metadata: vec![],
            instances: vec![],
            classes: vec![],
            scripts: vec![],
            method_bodies: bodies,
        }
    }

    #[test]
    fn translate_simple_return_void() {
        let tv = TypeVarAllocator::new();
        let pool = empty_pool();
        // Bytecode: returnvoid (opcode 0x47)
        let code = vec![0x47];
        let body = MethodBody {
            method: Index::new(0),
            max_stack: 1,
            num_locals: 1,
            init_scope_depth: 0,
            max_scope_depth: 1,
            code,
            exceptions: vec![],
            traits: vec![],
        };
        let method = Method {
            name: Index::new(0),
            params: vec![],
            return_type: Index::new(0),
            flags: MethodFlags::empty(),
            body: Some(Index::new(0)),
        };
        let abc = make_abc(pool, vec![body.clone()], vec![method]);
        let sig = FunctionSig {
            params: vec![],
            return_ty: Type::Void,
            ..Default::default()
        };

        let func = translate_method_body(
            &abc,
            &body,
            "test",
            sig,
            &[],
            false,
            MethodContext::Static,
            &ProgramClasses::new(),
            &tv,
            &registry(),
        )
        .unwrap();
        let output = format!("{func}");
        assert!(output.contains("return"), "expected return in:\n{output}");
    }

    #[test]
    fn translate_push_int_and_return() {
        let tv = TypeVarAllocator::new();
        let pool = empty_pool();
        // pushbyte 42 (0x24 0x2A), returnvalue (0x48)
        let code = vec![0x24, 42, 0x48];
        let body = MethodBody {
            method: Index::new(0),
            max_stack: 1,
            num_locals: 1,
            init_scope_depth: 0,
            max_scope_depth: 1,
            code,
            exceptions: vec![],
            traits: vec![],
        };
        let method = Method {
            name: Index::new(0),
            params: vec![],
            return_type: Index::new(0),
            flags: MethodFlags::empty(),
            body: Some(Index::new(0)),
        };
        let abc = make_abc(pool, vec![body.clone()], vec![method]);
        let sig = FunctionSig {
            params: vec![],
            return_ty: Type::Int(32),
            ..Default::default()
        };

        let func = translate_method_body(
            &abc,
            &body,
            "answer",
            sig,
            &[],
            false,
            MethodContext::Static,
            &ProgramClasses::new(),
            &tv,
            &registry(),
        )
        .unwrap();
        let output = format!("{func}");
        assert!(
            output.contains("const 42"),
            "expected const 42 in:\n{output}"
        );
        assert!(output.contains("return"), "expected return in:\n{output}");
    }

    #[test]
    fn translate_stack_underflow_is_rejected() {
        let tv = TypeVarAllocator::new();
        // pop on an empty stack, returnvoid
        let (abc, body) = build_abc(empty_pool(), vec![0x29, 0x47], 1, 1);
        let sig = FunctionSig {
            params: vec![],
            return_ty: Type::Void,
            ..Default::default()
        };
        let err = translate_method_body(
            &abc,
            &body,
            "underflow",
            sig,
            &[],
            false,
            MethodContext::Static,
            &ProgramClasses::new(),
            &tv,
            &registry(),
        )
        .unwrap_err();
        assert!(err.contains("underflow"), "unexpected error: {err}");
    }

    /// A signature with `this` and no other parameter.
    fn this_sig(tv: &TypeVarAllocator, return_ty: Type) -> FunctionSig {
        FunctionSig {
            params: vec![tv.fresh_var()],
            return_ty,
            ..Default::default()
        }
    }

    /// Translate raw code as a method on `this` in the given context.
    fn translate_on_this(
        pool: ConstantPool,
        code: Vec<u8>,
        num_locals: u32,
        context: MethodContext,
    ) -> Result<Function, String> {
        let tv = TypeVarAllocator::new();
        let (abc, body) = build_abc(pool, code, num_locals, 2);
        translate_method_body(
            &abc,
            &body,
            "C::m",
            this_sig(&tv, tv.fresh_var()),
            &[None],
            true,
            context,
            &ProgramClasses::new(),
            &tv,
            &registry(),
        )
    }

    #[test]
    fn parameter_registers_are_read_and_written() {
        // pushbyte 10, setlocal 0, getlocal 0, returnvalue
        let func = translate_on_this(
            empty_pool(),
            vec![0x24, 10, 0x63, 0x00, 0x62, 0x00, 0x48],
            1,
            MethodContext::Instance,
        )
        .unwrap();
        let output = format!("{func}");
        assert!(output.contains("store"), "expected store in:\n{output}");
        assert!(output.contains("load"), "expected load in:\n{output}");
    }

    /// The types the slots are allocated for and the types of the loads, in order.
    fn slot_and_load_types(func: &Function) -> (Vec<Type>, Vec<Type>) {
        use reincarnate_core::ir::Op;
        let (mut slots, mut loads) = (Vec::new(), Vec::new());
        for &id in func.blocks.values().flat_map(|block| &block.insts) {
            let inst = &func.insts[id];
            match &inst.op {
                Op::Alloc(ty) => slots.push(ty.clone()),
                Op::Load(_) => loads.push(func.value_types[inst.result.unwrap()].clone()),
                _ => {}
            }
        }
        (slots, loads)
    }

    #[test]
    fn a_register_that_keeps_its_argument_has_the_declared_type() {
        let nullable = Type::Option(Box::new(Type::String));
        // getlocal 1, pop, getlocal 0, returnvalue
        let func = translate_with(
            vec![0x62, 1, 0x29, 0x62, 0, 0x48],
            vec![Type::Float(64), nullable.clone()],
        )
        .unwrap();
        let (slots, loads) = slot_and_load_types(&func);
        assert_eq!(slots, vec![Type::Float(64), nullable.clone()]);
        assert_eq!(loads, vec![nullable, Type::Float(64)]);
    }

    #[test]
    fn a_reassigned_register_holds_the_last_value_written() {
        // getlocal 0, pop, pushtrue, setlocal 0, getlocal 0, iffalse +0,
        // getlocal 0, returnvalue
        let func = translate_with(
            vec![
                0x62, 0, 0x29, 0x26, 0x63, 0, 0x62, 0, 0x12, 0, 0, 0, 0x62, 0, 0x48,
            ],
            vec![Type::Float(64)],
        )
        .unwrap();
        let (slots, loads) = slot_and_load_types(&func);
        assert!(matches!(slots[..], [Type::InferVar(_)]), "{slots:?}");
        // The argument, then the boolean, then (in a block entered by a
        // branch) whatever the predecessors left.
        assert_eq!(loads[..2], [Type::Float(64), Type::Bool]);
        assert!(matches!(loads[2..], [Type::InferVar(_)]), "{loads:?}");
    }

    #[test]
    fn non_parameter_registers_are_rejected() {
        // pushbyte 10, setlocal 1, getlocal 1, returnvalue
        let err = translate_on_this(
            empty_pool(),
            vec![0x24, 10, 0x63, 0x01, 0x62, 0x01, 0x48],
            2,
            MethodContext::Instance,
        )
        .unwrap_err();
        assert!(err.contains("not a parameter register"), "{err}");
        // inclocal 1
        let err = translate_on_this(
            empty_pool(),
            vec![0x92, 0x01, 0x47],
            2,
            MethodContext::Instance,
        )
        .unwrap_err();
        assert!(err.contains("not a parameter register"), "{err}");
    }

    /// Helper: build a constant pool with a single QName multiname.
    ///
    /// Returns a pool where multiname index 1 is a QName with the given name
    /// and an empty (public) namespace.
    fn pool_with_qname(name: &str) -> ConstantPool {
        let mut pool = empty_pool();
        pool.strings.push(b"".to_vec()); // string index 1: empty namespace
        pool.strings.push(name.as_bytes().to_vec()); // string index 2: the name
        pool.namespaces.push(Namespace::Package(Index::new(1))); // namespace index 1
        pool.multinames.push(Multiname::QName {
            namespace: Index::new(1),
            name: Index::new(2),
        }); // multiname index 1
        pool
    }

    /// Helper: build a MethodBody + Method + AbcFile from raw bytecode.
    fn build_abc(
        pool: ConstantPool,
        code: Vec<u8>,
        num_locals: u32,
        max_stack: u32,
    ) -> (AbcFile, MethodBody) {
        let body = MethodBody {
            method: Index::new(0),
            max_stack,
            num_locals,
            init_scope_depth: 0,
            max_scope_depth: 1,
            code,
            exceptions: vec![],
            traits: vec![],
        };
        let method = Method {
            name: Index::new(0),
            params: vec![],
            return_type: Index::new(0),
            flags: MethodFlags::empty(),
            body: Some(Index::new(0)),
        };
        let abc = make_abc(pool, vec![body.clone()], vec![method]);
        (abc, body)
    }

    #[test]
    fn property_accesses_are_rejected() {
        // (code, expected fragment)
        let cases: Vec<Vec<u8>> = vec![
            // getlocal 0, pushbyte 42, setproperty mn:1, returnvoid
            vec![0x62, 0x00, 0x24, 42, 0x61, 0x01, 0x47],
            // getlocal 0, pushbyte 42, initproperty mn:1, returnvoid
            vec![0x62, 0x00, 0x24, 42, 0x68, 0x01, 0x47],
            // getlocal 0, getproperty mn:1, returnvalue
            vec![0x62, 0x00, 0x66, 0x01, 0x48],
            // getlocal 0, pushbyte 5, callproperty mn:1 argc:1, returnvalue
            vec![0x62, 0x00, 0x24, 5, 0x46, 0x01, 0x01, 0x48],
            // getlocal 0, callpropvoid mn:1 argc:0, returnvoid
            vec![0x62, 0x00, 0x4F, 0x01, 0x00, 0x47],
        ];
        for code in cases {
            let err = translate_on_this(
                pool_with_qname("foo"),
                code.clone(),
                1,
                MethodContext::Instance,
            )
            .unwrap_err();
            assert!(
                err.contains("receiver's class"),
                "{code:?}: unexpected error: {err}"
            );
        }
    }

    #[test]
    fn newarray_is_rejected() {
        // pushbyte 1, newarray 1, returnvalue
        let err = translate_err(vec![0x24, 1, 0x56, 0x01, 0x48], 1);
        assert!(
            err.contains("uniform element type"),
            "unexpected error: {err}"
        );
    }

    #[test]
    fn translate_newobject() {
        let tv = TypeVarAllocator::new();
        let mut pool = empty_pool();
        pool.strings.push(b"x".to_vec()); // string index 1
        let code = vec![
            0x2c, 0x01, // pushstring index:1 ("x")
            0x24, 10, // pushbyte 10
            0x55, 0x01, // newobject 1
            0x48, // returnvalue
        ];
        let (abc, body) = build_abc(pool, code, 1, 2);
        let sig = FunctionSig {
            params: vec![],
            return_ty: tv.fresh_var(),
            ..Default::default()
        };

        let func = translate_method_body(
            &abc,
            &body,
            "obj_test",
            sig,
            &[],
            false,
            MethodContext::Static,
            &ProgramClasses::new(),
            &tv,
            &registry(),
        )
        .unwrap();
        let output = format!("{func}");
        assert!(
            output.contains("syscall \"Flash.Object\".\"newObject\""),
            "expected newObject syscall in:\n{output}"
        );
        assert!(
            output.contains("\"x\""),
            "expected string \"x\" in:\n{output}"
        );
    }

    #[test]
    fn translate_coerce_convert_opcodes() {
        let tv = TypeVarAllocator::new();
        // Test that convert_b and coerce_i opcodes are translated to coerce operations.
        // Two separate functions: one returning the bool result, one returning the i32 result.
        // (Previously this test added them together, but Bool is not a valid arithmetic type.)
        let code_bool = vec![
            0x24, 1,    // pushbyte 1
            0x76, // convert_b (ConvertB → coerce to Bool)
            0x48, // returnvalue
        ];
        let code_i32 = vec![
            0x24, 2,    // pushbyte 2
            0x83, // coerce_i (CoerceI → coerce to Int(32))
            0x48, // returnvalue
        ];
        let sig = FunctionSig {
            params: vec![],
            return_ty: tv.fresh_var(),
            ..Default::default()
        };

        let (abc_bool, body_bool) = build_abc(empty_pool(), code_bool, 1, 1);
        let func_bool = translate_method_body(
            &abc_bool,
            &body_bool,
            "coerce_bool_test",
            sig.clone(),
            &[],
            false,
            MethodContext::Static,
            &ProgramClasses::new(),
            &tv,
            &registry(),
        )
        .unwrap();
        let output_bool = format!("{func_bool}");
        assert!(
            output_bool.contains("coerce") && output_bool.contains("bool"),
            "expected coerce to bool in:\n{output_bool}"
        );

        let (abc_i32, body_i32) = build_abc(empty_pool(), code_i32, 1, 1);
        let func_i32 = translate_method_body(
            &abc_i32,
            &body_i32,
            "coerce_i32_test",
            sig,
            &[],
            false,
            MethodContext::Static,
            &ProgramClasses::new(),
            &tv,
            &registry(),
        )
        .unwrap();
        let output_i32 = format!("{func_i32}");
        assert!(
            output_i32.contains("i32"),
            "expected coerce to i32 in:\n{output_i32}"
        );
    }

    #[test]
    fn translate_pushstring() {
        let tv = TypeVarAllocator::new();
        let mut pool = empty_pool();
        pool.strings.push(b"hello".to_vec()); // string index 1
        let code = vec![
            0x2c, 0x01, // pushstring index:1
            0x48, // returnvalue
        ];
        let (abc, body) = build_abc(pool, code, 1, 1);
        let sig = FunctionSig {
            params: vec![],
            return_ty: Type::String,
            ..Default::default()
        };

        let func = translate_method_body(
            &abc,
            &body,
            "str_test",
            sig,
            &[],
            false,
            MethodContext::Static,
            &ProgramClasses::new(),
            &tv,
            &registry(),
        )
        .unwrap();
        let output = format!("{func}");
        assert!(
            output.contains("\"hello\""),
            "expected string constant \"hello\" in:\n{output}"
        );
        assert!(output.contains("return"), "expected return in:\n{output}");
    }

    #[test]
    fn translate_pushdouble() {
        let tv = TypeVarAllocator::new();
        let mut pool = empty_pool();
        pool.doubles.push(2.75); // double index 1
        let code = vec![
            0x2f, 0x01, // pushdouble index:1
            0x48, // returnvalue
        ];
        let (abc, body) = build_abc(pool, code, 1, 1);
        let sig = FunctionSig {
            params: vec![],
            return_ty: Type::Float(64),
            ..Default::default()
        };

        let func = translate_method_body(
            &abc,
            &body,
            "double_test",
            sig,
            &[],
            false,
            MethodContext::Static,
            &ProgramClasses::new(),
            &tv,
            &registry(),
        )
        .unwrap();
        let output = format!("{func}");
        assert!(output.contains("2.75"), "expected const 2.75 in:\n{output}");
    }

    #[test]
    fn translate_dup_and_swap() {
        let tv = TypeVarAllocator::new();
        let code = vec![
            0x24, 7,    // pushbyte 7
            0x2a, // dup
            0xA2, // multiply
            0x24, 1,    // pushbyte 1
            0x2b, // swap
            0xA1, // subtract
            0x48, // returnvalue
        ];
        let (abc, body) = build_abc(empty_pool(), code, 1, 2);
        let sig = FunctionSig {
            params: vec![],
            return_ty: tv.fresh_var(),
            ..Default::default()
        };

        let func = translate_method_body(
            &abc,
            &body,
            "dup_swap_test",
            sig,
            &[],
            false,
            MethodContext::Static,
            &ProgramClasses::new(),
            &tv,
            &registry(),
        )
        .unwrap();
        let output = format!("{func}");
        assert!(output.contains("mul "), "expected mul in:\n{output}");
        assert!(output.contains("sub "), "expected sub in:\n{output}");
    }

    /// Translate raw code expecting a hard error; returns the message.
    fn translate_err(code: Vec<u8>, num_locals: u32) -> String {
        let tv = TypeVarAllocator::new();
        let (abc, body) = build_abc(empty_pool(), code, num_locals, 2);
        let sig = FunctionSig {
            params: vec![],
            return_ty: tv.fresh_var(),
            ..Default::default()
        };
        translate_method_body(
            &abc,
            &body,
            "err_test",
            sig,
            &[],
            false,
            MethodContext::Static,
            &ProgramClasses::new(),
            &tv,
            &registry(),
        )
        .unwrap_err()
    }

    #[test]
    fn throw_is_rejected() {
        // pushbyte 1, throw, returnvoid
        let err = translate_err(vec![0x24, 1, 0x03, 0x47], 1);
        assert!(err.contains("throw"), "unexpected error: {err}");
    }

    #[test]
    fn pushwith_is_rejected() {
        let err = translate_err(vec![0x24, 1, 0x1C, 0x47], 1);
        assert!(err.contains("with-scope"), "unexpected error: {err}");
    }

    #[test]
    fn code_must_end_in_a_terminator() {
        // pushbyte 1, pop (falls off the end)
        let err = translate_err(vec![0x24, 1, 0x29], 1);
        assert!(err.contains("ends with"), "unexpected error: {err}");
    }

    #[test]
    fn debug_register_out_of_range_is_rejected() {
        let tv = TypeVarAllocator::new();
        let mut pool = empty_pool();
        pool.strings.push(b"x".to_vec());
        // debug 1, name 1, register 5, extra 0; returnvoid
        let code = vec![0xEF, 1, 1, 5, 0, 0x47];
        let (abc, body) = build_abc(pool, code, 1, 1);
        let sig = FunctionSig {
            params: vec![],
            return_ty: Type::Void,
            ..Default::default()
        };
        let err = translate_method_body(
            &abc,
            &body,
            "dbg",
            sig,
            &[],
            false,
            MethodContext::Static,
            &ProgramClasses::new(),
            &tv,
            &registry(),
        )
        .unwrap_err();
        assert!(err.contains("out of range"), "unexpected error: {err}");
    }

    #[test]
    fn untranslatable_system_calls_are_rejected() {
        // (code, expected fragment of the error)
        let cases: Vec<(Vec<u8>, &str)> = vec![
            (vec![0x24, 1, 0x95, 0x48], "typeof"),
            (vec![0x24, 1, 0x85, 0x48], "coerce_s"),
            (vec![0x24, 1, 0x24, 2, 0xB4, 0x48], "`in`"),
            (vec![0x57, 0x48], "activation"),
            (vec![0x40, 0x00, 0x48], "closure"),
            (vec![0x24, 1, 0x35, 0x48], "domain memory"),
            (vec![0x24, 1, 0x72, 0x48], "E4X"),
            (vec![0x24, 1, 0x24, 2, 0x1F, 0x48], "enumeration"),
            (vec![0x24, 1, 0x24, 2, 0x41, 0x00, 0x48], "receiver"),
            (vec![0x24, 1, 0x42, 0x00, 0x48], "construction"),
        ];
        for (code, fragment) in cases {
            let err = translate_err(code.clone(), 1);
            assert!(err.contains(fragment), "{code:?}: unexpected error: {err}");
        }
    }

    #[test]
    fn coerce_s_and_class_coerce_targets_are_rejected() {
        let tv = TypeVarAllocator::new();
        let mut pool = pool_with_qname("String");
        pool.multinames.push(Multiname::QName {
            namespace: Index::new(1),
            name: Index::new(2),
        });
        // pushbyte 1, coerce mn:1 (String), returnvalue
        let (abc, body) = build_abc(pool, vec![0x24, 1, 0x80, 0x01, 0x48], 1, 1);
        let sig = FunctionSig {
            params: vec![],
            return_ty: tv.fresh_var(),
            ..Default::default()
        };
        let err = translate_method_body(
            &abc,
            &body,
            "coerce",
            sig,
            &[],
            false,
            MethodContext::Static,
            &ProgramClasses::new(),
            &tv,
            &registry(),
        )
        .unwrap_err();
        assert!(err.contains("type assertion"), "unexpected error: {err}");
    }

    #[test]
    fn object_literal_key_must_be_a_string_constant() {
        let tv = TypeVarAllocator::new();
        // pushbyte 1, pushbyte 2, newobject 1, returnvalue
        let err = translate_err(vec![0x24, 1, 0x24, 2, 0x55, 0x01, 0x48], 1);
        assert!(err.contains("string constant"), "unexpected error: {err}");

        let mut pool = empty_pool();
        pool.strings.push(b"__proto__".to_vec());
        let (abc, body) = build_abc(pool, vec![0x2c, 0x01, 0x24, 2, 0x55, 0x01, 0x48], 1, 2);
        let sig = FunctionSig {
            params: vec![],
            return_ty: tv.fresh_var(),
            ..Default::default()
        };
        let err = translate_method_body(
            &abc,
            &body,
            "proto",
            sig,
            &[],
            false,
            MethodContext::Static,
            &ProgramClasses::new(),
            &tv,
            &registry(),
        )
        .unwrap_err();
        assert!(err.contains("__proto__"), "unexpected error: {err}");
    }

    #[test]
    fn super_member_accesses_are_rejected() {
        // getlocal 0, callsupervoid mn:1 argc:0, returnvoid
        let err = translate_on_this(
            pool_with_qname("m"),
            vec![0x62, 0x00, 0x4E, 0x01, 0x00, 0x47],
            1,
            MethodContext::Instance,
        )
        .unwrap_err();
        assert!(err.contains("super member access"), "{err}");
    }

    #[test]
    fn construct_super_of_object_is_translated() {
        // getlocal 0, constructsuper argc:0, returnvoid
        let func = translate_on_this(
            empty_pool(),
            vec![0x62, 0x00, 0x49, 0x00, 0x47],
            1,
            MethodContext::ObjectConstructor,
        )
        .unwrap();
        let output = format!("{func}");
        assert!(
            output.contains("constructSuper"),
            "unexpected output:\n{output}"
        );
    }

    #[test]
    fn construct_super_is_rejected_outside_an_object_constructor() {
        for context in [MethodContext::Instance, MethodContext::Static] {
            let err =
                translate_on_this(empty_pool(), vec![0x62, 0x00, 0x49, 0x00, 0x47], 1, context)
                    .unwrap_err();
            assert!(
                err.contains("constructor of a class whose superclass"),
                "{err}"
            );
        }
    }

    #[test]
    fn construct_super_with_arguments_is_rejected() {
        // getlocal 0, pushbyte 1, constructsuper argc:1, returnvoid
        let err = translate_on_this(
            empty_pool(),
            vec![0x62, 0x00, 0x24, 1, 0x49, 0x01, 0x47],
            1,
            MethodContext::ObjectConstructor,
        )
        .unwrap_err();
        assert!(err.contains("arguments"), "{err}");
    }

    #[test]
    fn construct_super_on_other_values_is_rejected() {
        // pushbyte 1, constructsuper argc:0, returnvoid
        let err = translate_on_this(
            empty_pool(),
            vec![0x24, 1, 0x49, 0x00, 0x47],
            1,
            MethodContext::ObjectConstructor,
        )
        .unwrap_err();
        assert!(err.contains("`this`"), "{err}");

        // register 0 overwritten before it is read.
        let err = translate_on_this(
            empty_pool(),
            vec![0x24, 1, 0x63, 0x00, 0x62, 0x00, 0x49, 0x00, 0x47],
            1,
            MethodContext::ObjectConstructor,
        )
        .unwrap_err();
        assert!(err.contains("`this`"), "{err}");
    }

    /// An ABC whose only method has the given parameter and return types.
    fn typed_abc(param_kind: u32, return_type: u32, code: Vec<u8>) -> (AbcFile, MethodBody) {
        let mut pool = pool_with_qname("int");
        pool.strings.push(b"void".to_vec()); // string 3
        pool.multinames.push(Multiname::QName {
            namespace: Index::new(1),
            name: Index::new(3),
        }); // multiname 2: void
        let (mut abc, body) = build_abc(pool, code, 2, 1);
        abc.methods[0].params = vec![MethodParam {
            name: None,
            kind: Index::new(param_kind),
            default_value: None,
        }];
        abc.methods[0].return_type = Index::new(return_type);
        (abc, body)
    }

    fn translate_typed(abc: &AbcFile, body: &MethodBody) -> Result<Function, String> {
        let tv = TypeVarAllocator::new();
        let sig = FunctionSig {
            params: vec![tv.fresh_var(), tv.fresh_var()],
            return_ty: tv.fresh_var(),
            ..Default::default()
        };
        translate_method_body(
            abc,
            body,
            "C::m",
            sig,
            &[None, None],
            true,
            MethodContext::Instance,
            &ProgramClasses::new(),
            &tv,
            &registry(),
        )
    }

    #[test]
    fn declared_types_are_rejected_and_untyped_methods_translate() {
        // getlocal 1, returnvalue
        let code = vec![0x62, 0x01, 0x48];
        let (abc, body) = typed_abc(0, 0, code.clone());
        translate_typed(&abc, &body).unwrap();

        let (abc, body) = typed_abc(1, 0, code.clone());
        let err = translate_typed(&abc, &body).unwrap_err();
        assert!(err.contains("parameter 0 is declared with a type"), "{err}");

        let (abc, body) = typed_abc(0, 1, code);
        let err = translate_typed(&abc, &body).unwrap_err();
        assert!(err.contains("return type `int`"), "{err}");
    }

    #[test]
    fn void_methods_return_nothing() {
        let tv = TypeVarAllocator::new();
        // getlocal 1, returnvalue in a method declared void
        let (abc, body) = typed_abc(0, 2, vec![0x62, 0x01, 0x48]);
        let mut sig = this_sig(&tv, Type::Void);
        sig.params.push(tv.fresh_var());
        let err = translate_method_body(
            &abc,
            &body,
            "C::m",
            sig.clone(),
            &[None, None],
            true,
            MethodContext::Instance,
            &ProgramClasses::new(),
            &tv,
            &registry(),
        )
        .unwrap_err();
        assert!(err.contains("declared `void`"), "{err}");

        // returnvoid is fine.
        let (abc, body) = typed_abc(0, 2, vec![0x47]);
        translate_method_body(
            &abc,
            &body,
            "C::m",
            sig,
            &[None, None],
            true,
            MethodContext::Instance,
            &ProgramClasses::new(),
            &tv,
            &registry(),
        )
        .unwrap();
    }

    #[test]
    fn rest_parameter_is_rejected() {
        let err = check_method_flags(MethodFlags::NEED_REST, "f").unwrap_err();
        assert!(err.contains("Array"), "unexpected error: {err}");
    }

    #[test]
    fn fewer_registers_than_parameters_is_rejected() {
        let tv = TypeVarAllocator::new();
        let (abc, body) = build_abc(empty_pool(), vec![0x47], 1, 1);
        let sig = FunctionSig {
            params: vec![tv.fresh_var(), tv.fresh_var()],
            return_ty: Type::Void,
            ..Default::default()
        };
        let err = translate_method_body(
            &abc,
            &body,
            "f",
            sig,
            &[],
            true,
            MethodContext::Static,
            &ProgramClasses::new(),
            &tv,
            &registry(),
        )
        .unwrap_err();
        assert!(err.contains("registers"), "unexpected error: {err}");
    }

    // ------------------------------------------------------------------
    // Arithmetic, bitwise, comparison and conditional-branch operations.
    // Sources: "Adobe ActionScript Virtual Machine 2 (AVM2) Overview" (the
    // instruction named in each test) and ECMA-262 3rd edition (the section
    // named in each test).
    // ------------------------------------------------------------------

    /// Translate `code` for a method with the given parameter types (no
    /// `this`); a parameter read is an untyped (dynamic) value.
    fn translate_with(code: Vec<u8>, params: Vec<Type>) -> Result<Function, String> {
        let tv = TypeVarAllocator::new();
        let (abc, body) = build_abc(empty_pool(), code, params.len().max(1) as u32, 4);
        let sig = FunctionSig {
            params,
            return_ty: tv.fresh_var(),
            ..Default::default()
        };
        translate_method_body(
            &abc,
            &body,
            "op_test",
            sig,
            &[],
            false,
            MethodContext::Static,
            &ProgramClasses::new(),
            &tv,
            &registry(),
        )
    }

    /// Two dynamic parameters.
    fn dynamic2() -> Vec<Type> {
        vec![Type::Value, Type::Value]
    }

    /// The calls a function makes, in order, with their result types.
    fn calls(func: &Function) -> Vec<(String, Type)> {
        let names: HashMap<FuncId, String> = registry().into_iter().map(|(n, f)| (f, n)).collect();
        let mut out = Vec::new();
        for block in func.blocks.values() {
            for &id in &block.insts {
                let inst = &func.insts[id];
                if let reincarnate_core::ir::Op::Call { func: f, .. } = &inst.op {
                    let ty = inst.result.map(|r| func.value_types[r].clone());
                    out.push((names[f].clone(), ty.unwrap()));
                }
            }
        }
        out
    }

    /// How many `Coerce` casts to `ty` the function contains.
    fn coerces_to(func: &Function, ty: &Type) -> usize {
        func.insts
            .values()
            .filter(|i| {
                matches!(&i.op, reincarnate_core::ir::Op::Cast(_, t, reincarnate_core::ir::CastKind::Coerce) if t == ty)
            })
            .count()
    }

    fn named(name: &str, ty: Type) -> (String, Type) {
        (name.to_string(), ty)
    }

    /// `add_i`, `subtract_i`, `multiply_i` (Overview: ToInt32 of both operands,
    /// then the int operation; ES3 9.5) call the wrapping 32-bit builtin and
    /// yield an `Int(32)`.
    #[test]
    fn int_binary_arithmetic_converts_with_toint32_and_wraps() {
        for (opcode, builtin) in [(0xC5, "add_i32"), (0xC6, "sub_i32"), (0xC7, "mul_i32")] {
            // getlocal 0, getlocal 1, <op>, returnvalue
            let func = translate_with(vec![0x62, 0, 0x62, 1, opcode, 0x48], dynamic2()).unwrap();
            assert_eq!(
                calls(&func),
                vec![named(builtin, Type::Int(32))],
                "{builtin}"
            );
            assert_eq!(coerces_to(&func, &Type::Int(32)), 2, "{builtin}");
        }
    }

    /// An operand that is already an `Int(32)` is not converted again.
    #[test]
    fn int_arithmetic_does_not_reconvert_an_int32() {
        // getlocal 0, convert_i, getlocal 1, convert_i, add_i, returnvalue
        let func =
            translate_with(vec![0x62, 0, 0x73, 0x62, 1, 0x73, 0xC5, 0x48], dynamic2()).unwrap();
        assert_eq!(coerces_to(&func, &Type::Int(32)), 2);
        assert_eq!(calls(&func), vec![named("add_i32", Type::Int(32))]);
    }

    /// `negate_i`, `increment_i`, `decrement_i` convert with ToInt32 and use the
    /// wrapping subtraction/addition.
    #[test]
    fn int_unary_arithmetic_converts_with_toint32_and_wraps() {
        for (opcode, builtin) in [(0xC4, "sub_i32"), (0xC0, "add_i32"), (0xC1, "sub_i32")] {
            // getlocal 0, <op>, returnvalue
            let func = translate_with(vec![0x62, 0, opcode, 0x48], vec![Type::Value]).unwrap();
            assert_eq!(
                calls(&func),
                vec![named(builtin, Type::Int(32))],
                "{opcode:#x}"
            );
            assert_eq!(coerces_to(&func, &Type::Int(32)), 1, "{opcode:#x}");
        }
    }

    /// `inclocal_i` and `declocal_i` convert the register with ToInt32 and store
    /// the wrapped int back.
    #[test]
    fn int_local_arithmetic_stores_the_wrapped_int() {
        for (opcode, builtin) in [(0xC2, "add_i32"), (0xC3, "sub_i32")] {
            // <op> 0, returnvoid
            let func = translate_with(vec![opcode, 0, 0x47], vec![Type::Value]).unwrap();
            assert_eq!(
                calls(&func),
                vec![named(builtin, Type::Int(32))],
                "{opcode:#x}"
            );
            assert_eq!(coerces_to(&func, &Type::Int(32)), 1, "{opcode:#x}");
        }
    }

    /// `bitand`, `bitor`, `bitxor`, `lshift`, `rshift` (Overview; ES3 11.10,
    /// 11.7.1, 11.7.2) apply ToInt32 to both operands and yield an `Int(32)`.
    #[test]
    fn bitwise_and_signed_shift_operations_yield_int32() {
        for (opcode, builtin) in [
            (0xA8, "bitand_i32"),
            (0xA9, "bitor_i32"),
            (0xAA, "bitxor_i32"),
            (0xA5, "shl_i32"),
            (0xA6, "shr_i32"),
        ] {
            let func = translate_with(vec![0x62, 0, 0x62, 1, opcode, 0x48], dynamic2()).unwrap();
            assert_eq!(
                calls(&func),
                vec![named(builtin, Type::Int(32))],
                "{builtin}"
            );
            assert_eq!(coerces_to(&func, &Type::Int(32)), 2, "{builtin}");
        }
    }

    /// `bitnot` (Overview; ES3 11.4.8) applies ToInt32 and yields an `Int(32)`.
    #[test]
    fn bitnot_yields_int32() {
        let func = translate_with(vec![0x62, 0, 0x97, 0x48], vec![Type::Value]).unwrap();
        assert_eq!(calls(&func), vec![named("bitnot_i32", Type::Int(32))]);
        assert_eq!(coerces_to(&func, &Type::Int(32)), 1);
    }

    /// `urshift` (Overview; ES3 11.7.3) yields an unsigned 32-bit integer.
    #[test]
    fn urshift_yields_uint32() {
        let func = translate_with(vec![0x62, 0, 0x62, 1, 0xA7, 0x48], dynamic2()).unwrap();
        assert_eq!(calls(&func), vec![named("lshr_i32", Type::UInt(32))]);
    }

    /// `add` (Overview; ES3 11.6.1): two Numbers add as numbers, two Strings
    /// concatenate, and any other pair is the dynamic primitive.
    #[test]
    fn add_is_typed_by_its_operands() {
        let tv = TypeVarAllocator::new();
        // pushbyte 3, pushbyte 4, add, returnvalue
        let func = translate_with(vec![0x24, 3, 0x24, 4, 0xA0, 0x48], vec![]).unwrap();
        assert_eq!(calls(&func), vec![named("add_f64", Type::Float(64))]);

        let mut pool = empty_pool();
        pool.strings.push(b"a".to_vec());
        pool.strings.push(b"b".to_vec());
        let (abc, body) = build_abc(
            pool,
            vec![0x2C, 1, 0x2C, 2, 0xA0, 0x48], // pushstring 1, pushstring 2, add
            1,
            2,
        );
        let sig = FunctionSig {
            return_ty: tv.fresh_var(),
            ..Default::default()
        };
        let func = translate_method_body(
            &abc,
            &body,
            "t",
            sig,
            &[],
            false,
            MethodContext::Static,
            &ProgramClasses::new(),
            &tv,
            &registry(),
        )
        .unwrap();
        assert_eq!(calls(&func), vec![named("concat_str", Type::String)]);

        // A dynamic operand: the result is a Number or a String.
        let func = translate_with(vec![0x62, 0, 0x62, 1, 0xA0, 0x48], dynamic2()).unwrap();
        assert_eq!(calls(&func), vec![named("add_val", Type::Value)]);
        // A Number with a dynamic operand is still dynamic.
        let func = translate_with(vec![0x62, 0, 0x24, 1, 0xA0, 0x48], vec![Type::Value]).unwrap();
        assert_eq!(calls(&func), vec![named("add_val", Type::Value)]);
    }

    /// `equals`, `strictequals` (Overview; ES3 11.9.3, 11.9.6): operands of one
    /// known type compare directly; anything else is the dynamic primitive.
    #[test]
    fn equality_is_typed_by_its_operands() {
        // pushbyte 1, pushbyte 2, <op>, returnvalue
        for opcode in [0xAB, 0xAC] {
            let func = translate_with(vec![0x24, 1, 0x24, 2, opcode, 0x48], vec![]).unwrap();
            assert_eq!(
                calls(&func),
                vec![named("cmp_eq", Type::Bool)],
                "{opcode:#x}"
            );
        }
        for (opcode, builtin) in [(0xAB, "loose_eq_val"), (0xAC, "strict_eq_val")] {
            let func = translate_with(vec![0x62, 0, 0x62, 1, opcode, 0x48], dynamic2()).unwrap();
            assert_eq!(calls(&func), vec![named(builtin, Type::Bool)]);
        }
        // `x == null` is a dynamic comparison: undefined == null.
        let func = translate_with(vec![0x62, 0, 0x20, 0xAB, 0x48], vec![Type::Value]).unwrap();
        assert_eq!(calls(&func), vec![named("loose_eq_val", Type::Bool)]);
    }

    /// `lessthan`, `lessequals`, `greaterthan`, `greaterequals` (Overview; ES3
    /// 11.8.5): two Numbers compare directly; anything else is the primitive.
    #[test]
    fn relational_comparison_is_typed_by_its_operands() {
        for (opcode, builtin) in [
            (0xAD, "cmp_lt"),
            (0xAE, "cmp_le"),
            (0xAF, "cmp_gt"),
            (0xB0, "cmp_ge"),
        ] {
            let func = translate_with(vec![0x24, 1, 0x24, 2, opcode, 0x48], vec![]).unwrap();
            assert_eq!(calls(&func), vec![named(builtin, Type::Bool)], "{builtin}");
        }
        for (opcode, builtin) in [
            (0xAD, "lt_val"),
            (0xAE, "le_val"),
            (0xAF, "gt_val"),
            (0xB0, "ge_val"),
        ] {
            let func = translate_with(vec![0x62, 0, 0x62, 1, opcode, 0x48], dynamic2()).unwrap();
            assert_eq!(calls(&func), vec![named(builtin, Type::Bool)], "{builtin}");
        }
    }

    /// `not` (Overview; ES3 9.2): ToBoolean then negation.
    #[test]
    fn not_applies_toboolean() {
        let func = translate_with(vec![0x62, 0, 0x96, 0x48], vec![Type::Value]).unwrap();
        assert_eq!(calls(&func), vec![named("not_bool", Type::Bool)]);
        assert_eq!(coerces_to(&func, &Type::Bool), 1);
        // pushtrue, not: already a Boolean.
        let func = translate_with(vec![0x26, 0x96, 0x48], vec![]).unwrap();
        assert_eq!(calls(&func), vec![named("not_bool", Type::Bool)]);
        assert_eq!(coerces_to(&func, &Type::Bool), 0);
    }

    /// The code of a conditional branch followed by `pushbyte 10; returnvalue`
    /// (fall through) and `pushbyte 20; returnvalue` (the branch target).
    fn branch_code(prefix: &[u8], opcode: u8) -> Vec<u8> {
        let mut code = prefix.to_vec();
        code.extend_from_slice(&[opcode, 0x03, 0x00, 0x00, 0x24, 10, 0x48, 0x24, 20, 0x48]);
        code
    }

    /// The integer a block returns (its `Const`), if any.
    fn block_const(func: &Function, block: reincarnate_core::ir::BlockId) -> Option<i32> {
        func.blocks[block]
            .insts
            .iter()
            .find_map(|&id| match &func.insts[id].op {
                reincarnate_core::ir::Op::Const(Constant::Int(n)) => Some(*n),
                _ => None,
            })
    }

    /// The (then, else) constants returned by the entry block's `br_if`.
    fn branch_outcomes(func: &Function) -> (Option<i32>, Option<i32>) {
        match &func.blocks[func.entry].terminator {
            reincarnate_core::ir::Terminator::BrIf {
                then_target,
                else_target,
                ..
            } => (
                block_const(func, *then_target),
                block_const(func, *else_target),
            ),
            other => panic!("expected br_if, got {other:?}"),
        }
    }

    /// `iftrue` and `iffalse` (Overview): ToBoolean, then jump when true / false.
    #[test]
    fn iftrue_and_iffalse_branch_on_toboolean() {
        let prefix = [0x62, 0];
        let func = translate_with(branch_code(&prefix, 0x11), vec![Type::Value]).unwrap();
        assert_eq!(coerces_to(&func, &Type::Bool), 1);
        assert_eq!(branch_outcomes(&func), (Some(20), Some(10)));
        let func = translate_with(branch_code(&prefix, 0x12), vec![Type::Value]).unwrap();
        assert_eq!(branch_outcomes(&func), (Some(10), Some(20)));
    }

    /// `ifeq`/`ifne`/`ifstricteq`/`ifstrictne` (Overview): jump when the
    /// (abstract or strict) equality is true / false.
    #[test]
    fn equality_branches_jump_on_the_comparison() {
        let prefix = [0x62, 0, 0x62, 1];
        for (opcode, builtin) in [
            (0x13, "loose_eq_val"),
            (0x14, "loose_ne_val"),
            (0x19, "strict_eq_val"),
            (0x1A, "strict_ne_val"),
        ] {
            let func = translate_with(branch_code(&prefix, opcode), dynamic2()).unwrap();
            assert_eq!(calls(&func), vec![named(builtin, Type::Bool)], "{builtin}");
            assert_eq!(branch_outcomes(&func), (Some(20), Some(10)), "{builtin}");
        }
    }

    /// `iflt`/`ifle`/`ifgt`/`ifge` (Overview) jump when the comparison is true.
    #[test]
    fn relational_branches_jump_on_the_comparison() {
        let prefix = [0x62, 0, 0x62, 1];
        for (opcode, builtin) in [
            (0x15, "lt_val"),
            (0x16, "le_val"),
            (0x17, "gt_val"),
            (0x18, "ge_val"),
        ] {
            let func = translate_with(branch_code(&prefix, opcode), dynamic2()).unwrap();
            assert_eq!(calls(&func), vec![named(builtin, Type::Bool)], "{builtin}");
            assert_eq!(branch_outcomes(&func), (Some(20), Some(10)), "{builtin}");
        }
    }

    /// `ifnge` and `ifngt` (Overview): jump when `ge` / `gt` is false, which
    /// includes the undefined result of a NaN operand, so it is the negation
    /// of the comparison and not the inverse comparison.
    #[test]
    fn negated_branches_jump_when_the_comparison_is_not_true() {
        let prefix = [0x62, 0, 0x62, 1];
        for (opcode, builtin) in [(0x0F, "ge_val"), (0x0E, "gt_val")] {
            let func = translate_with(branch_code(&prefix, opcode), dynamic2()).unwrap();
            assert_eq!(
                calls(&func),
                vec![named(builtin, Type::Bool), named("not_bool", Type::Bool)],
                "{builtin}"
            );
            assert_eq!(branch_outcomes(&func), (Some(20), Some(10)), "{builtin}");
        }
    }

    /// `ifnlt` and `ifnle` stay refused: the Overview's computation sentence
    /// and its Notes disagree about the undefined case.
    #[test]
    fn ifnlt_and_ifnle_are_rejected() {
        for opcode in [0x0C, 0x0D] {
            let err =
                translate_with(branch_code(&[0x62, 0, 0x62, 1], opcode), dynamic2()).unwrap_err();
            assert!(
                err.contains("contradicts itself"),
                "unexpected error: {err}"
            );
        }
    }
}
