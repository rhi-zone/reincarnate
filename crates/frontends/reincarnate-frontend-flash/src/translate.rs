//! Core AVM2 bytecode → IR translation.
//!
//! Three-pass algorithm:
//! 1. Parse bytecode into `LocatedOp`s, find basic block boundaries
//! 2. Create IR blocks (methods with exception handlers are rejected)
//! 3. Walk opcodes, maintaining virtual operand stack, scope stack, and local registers

use std::collections::{BTreeSet, HashMap, HashSet};

use reincarnate_core::ir::{
    BlockId, CmpKind, Constant, Function, FunctionBuilder, FunctionSig, Type, ValueId, Visibility,
};
use swf::avm2::types::{AbcFile, MethodBody, MethodFlags, Op, TraitKind};

use crate::abc::{
    offset_to_index_map, parse_bytecode, resolve_branch_target, resolve_switch_target, LocatedOp,
};
use crate::class::convert_default_value;
use crate::multiname::{
    classify_multiname, pool_string, resolve_multiname_index, resolve_type, MultinameKind,
};
use crate::scope::ScopeStack;

/// Reject method flags whose behaviour the translation does not implement.
///
/// `NEED_ARGUMENTS` makes the VM build an `arguments` object in the register
/// after the declared parameters; nothing here creates it.
pub fn check_method_flags(flags: MethodFlags, func_name: &str) -> Result<(), String> {
    if flags.contains(MethodFlags::NEED_ARGUMENTS) {
        return Err(format!(
            "{func_name}: NEED_ARGUMENTS (the `arguments` object) has no IR representation"
        ));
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
    inner_functions: &mut Vec<Function>,
) -> Result<Function, String> {
    if !body.exceptions.is_empty() {
        return Err(format!(
            "{func_name}: {} exception handler(s) have no IR representation",
            body.exceptions.len()
        ));
    }
    let ops = parse_bytecode(&body.code)?;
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
    let mut block_starts = find_block_starts(&ops, &offset_map);

    // Always have index 0 as a block start.
    block_starts.insert(0);

    let block_start_list: Vec<usize> = block_starts.iter().copied().collect();

    // Pass 2: Create IR blocks.
    let mut fb = FunctionBuilder::new(func_name, sig.clone(), Visibility::Public);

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

    // Allocate local variable slots.
    // local 0 = this (or first param for static), 1..N = params, rest = locals
    let mut locals: Vec<ValueId> = Vec::with_capacity(num_locals);
    fb.switch_to_block(fb.entry_block());

    for i in 0..num_locals {
        let slot_ty = fb.fresh_var();
        let slot = fb.alloc(slot_ty);
        if i < num_params {
            let param_val = fb.param(i);
            fb.store(slot, param_val);
        }
        locals.push(slot);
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

    // Track block params we've already created for merge points (op_idx → Vec<ValueId>).
    let mut block_param_values: HashMap<usize, Vec<ValueId>> = HashMap::new();

    // Map activation object slot IDs to their real variable names from body traits.
    // AVM2 MethodBody.traits maps slot IDs to variable names for activation objects.
    let mut activation_slot_names: HashMap<u32, String> = HashMap::new();
    for t in &body.traits {
        let slot_id = match &t.kind {
            TraitKind::Slot {
                slot_id,
                value: None,
                ..
            }
            | TraitKind::Const {
                slot_id,
                value: None,
                ..
            } => *slot_id,
            TraitKind::Slot { .. } | TraitKind::Const { .. } => {
                return Err(format!(
                    "{func_name}: an activation slot with an initial value has no IR representation"
                ));
            }
            TraitKind::Method { .. }
            | TraitKind::Getter { .. }
            | TraitKind::Setter { .. }
            | TraitKind::Class { .. }
            | TraitKind::Function { .. } => {
                return Err(format!(
                    "{func_name}: a method body trait that is not a slot or const has no IR representation"
                ));
            }
        };
        let name = resolve_multiname_index(&abc.constant_pool, &t.name)?;
        if activation_slot_names.insert(slot_id, name).is_some() {
            return Err(format!(
                "{func_name}: activation slot id {slot_id} is declared twice"
            ));
        }
    }

    // Only emit Alloc per activation slot for functions WITHOUT closures.
    // Functions with closures (NewFunction opcodes) still need the activation
    // object on the scope chain so that closures can access outer-scope
    // variables via GetScopeObject + GetProperty.  Without MakeClosure
    // captures, there's no way to connect allocs to closure scope access.
    let has_closures = ops
        .iter()
        .any(|loc| matches!(&loc.op, Op::NewFunction { .. }));
    let activation_allocs: HashMap<u32, ValueId> = if !has_closures {
        activation_slot_names
            .iter()
            .map(|(&slot_id, name)| {
                let ty = fb.fresh_var();
                let alloc = fb.alloc(ty);
                fb.name_value(alloc, name.clone());
                (slot_id, alloc)
            })
            .collect()
    } else {
        HashMap::new()
    };
    // Track the ValueId produced by NewActivation so that GetSlot/SetSlot on
    // the activation object can be redirected to Load/Store on individual allocs.
    // Only active when activation_allocs is non-empty (no closures).
    let mut activation_vid: Option<ValueId> = None;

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
                fb.br(block, &args);
            }

            current_block_start = op_idx;
            fb.switch_to_block(block);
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
            func_name,
            inner_functions,
            &activation_slot_names,
            &activation_allocs,
            &mut activation_vid,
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
        fb.name_value(locals[i], name);
    }

    // Synthesize names for unnamed local registers (matching ffdec's `_locN`
    // convention).  Op::Debug only covers a subset of registers; this fills
    // the rest so mem2reg can propagate a name through all SSA values.
    for (i, &slot) in locals.iter().enumerate() {
        if i < num_params {
            continue; // params already named
        }
        if fb.has_name(slot) {
            continue; // already named by Op::Debug
        }
        fb.name_value(slot, format!("_loc{}", i + debug_reg_offset));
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

/// Find all basic block start indices.
fn find_block_starts(ops: &[LocatedOp], offset_map: &HashMap<usize, usize>) -> BTreeSet<usize> {
    let mut starts = BTreeSet::new();
    starts.insert(0);

    for (i, loc) in ops.iter().enumerate() {
        match &loc.op {
            // Unconditional jump
            Op::Jump { offset } => {
                if let Some(target) = resolve_branch_target(ops, offset_map, i, *offset) {
                    starts.insert(target);
                }
                // Fall-through after jump is also a block start (if reachable).
                if i + 1 < ops.len() {
                    starts.insert(i + 1);
                }
            }
            // Conditional branches
            Op::IfTrue { offset }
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
                if let Some(target) = resolve_branch_target(ops, offset_map, i, *offset) {
                    starts.insert(target);
                }
                if i + 1 < ops.len() {
                    starts.insert(i + 1);
                }
            }
            // Switch
            Op::LookupSwitch(switch) => {
                if let Some(target) =
                    resolve_switch_target(ops, offset_map, i, switch.default_offset)
                {
                    starts.insert(target);
                }
                for &case_offset in switch.case_offsets.iter() {
                    if let Some(target) = resolve_switch_target(ops, offset_map, i, case_offset) {
                        starts.insert(target);
                    }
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

    starts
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

/// Resolved property access — either a compile-time name or a runtime index.
enum PropertyAccess {
    Named(String),
    Indexed(ValueId),
}

/// Resolve a multiname into a `PropertyAccess`, popping runtime values from
/// the stack as needed.
fn resolve_property(
    pool: &swf::avm2::types::ConstantPool,
    index: &swf::avm2::types::Index<swf::avm2::types::Multiname>,
    stack: &mut Vec<ValueId>,
    loc: &LocatedOp,
) -> Result<PropertyAccess, String> {
    match classify_multiname(pool, index)? {
        MultinameKind::Named(name) => Ok(PropertyAccess::Named(name)),
        MultinameKind::RuntimeNs | MultinameKind::RuntimeBoth => Err(unrepresentable(
            loc,
            "a runtime namespace operand is discarded by the translation",
        )),
        MultinameKind::RuntimeName => Ok(PropertyAccess::Indexed(pop1(stack, loc)?)),
    }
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
    locals: &mut [ValueId],
    block_param_values: &mut HashMap<usize, Vec<ValueId>>,
    named_registers: &mut HashSet<u8>,
    debug_reg_offset: usize,
    num_params: usize,
    func_name: &str,
    inner_functions: &mut Vec<Function>,
    activation_slot_names: &HashMap<u32, String>,
    activation_allocs: &HashMap<u32, ValueId>,
    activation_vid: &mut Option<ValueId>,
) -> Result<(), String> {
    let pool = &abc.constant_pool;
    let loc = &ops[op_idx];
    match &loc.op {
        // ====================================================================
        // Constants
        // ====================================================================
        Op::PushByte { value } => {
            // AVM2 pushbyte sign-extends: 0xFF is -1, not 255
            let v = fb.const_int(*value as i8 as i64, 64);
            stack.push(v);
        }
        Op::PushShort { value } => {
            let v = fb.const_int(*value as i64, 64);
            stack.push(v);
        }
        Op::PushInt { value } => {
            let val = pool_const(&pool.ints, value.0, "int", loc)? as i64;
            let v = fb.const_int(val, 64);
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

            let ty = fb.fresh_var();
            let v = fb.load(locals[idx], ty);
            stack.push(v);
        }
        Op::SetLocal { index } => {
            let idx = *index as usize;
            let val = pop1(stack, loc)?;
            check_local(locals, idx, loc)?;
            fb.store(locals[idx], val);
        }
        Op::Kill { .. } => {
            return Err(unrepresentable(
                loc,
                "kill sets the register to undefined and the IR has no undefined constant",
            ));
        }

        Op::Add => {
            return Err(unrepresentable(
                loc,
                "AVM2 add is the ECMAScript + operator, whose ToPrimitive dispatch has no IR body",
            ));
        }
        Op::AddI => {
            let (b, a) = (pop1(stack, loc)?, pop1(stack, loc)?);
            let a = to_int32(fb, a);
            let b = to_int32(fb, b);
            let v = fb.add(a, b);
            stack.push(v);
        }
        Op::Subtract => {
            // AVM2 `subtract` applies ToNumber to both operands (same
            // `coerce` the translator emits for `convert_d`), so the typed
            // f64 builtin is correct regardless of the incoming types.
            let (b, a) = (pop1(stack, loc)?, pop1(stack, loc)?);
            let a = fb.coerce(a, Type::Float(64));
            let b = fb.coerce(b, Type::Float(64));
            let v = fb.sub(a, b);
            stack.push(v);
        }
        Op::SubtractI => {
            let (b, a) = (pop1(stack, loc)?, pop1(stack, loc)?);
            let a = to_int32(fb, a);
            let b = to_int32(fb, b);
            let v = fb.sub(a, b);
            stack.push(v);
        }
        Op::Multiply => {
            let (b, a) = (pop1(stack, loc)?, pop1(stack, loc)?);
            let a = fb.coerce(a, Type::Float(64));
            let b = fb.coerce(b, Type::Float(64));
            let v = fb.mul(a, b);
            stack.push(v);
        }
        Op::MultiplyI => {
            let (b, a) = (pop1(stack, loc)?, pop1(stack, loc)?);
            let a = to_int32(fb, a);
            let b = to_int32(fb, b);
            let v = fb.mul(a, b);
            stack.push(v);
        }
        Op::Divide => {
            let (b, a) = (pop1(stack, loc)?, pop1(stack, loc)?);
            let a = fb.coerce(a, Type::Float(64));
            let b = fb.coerce(b, Type::Float(64));
            let v = fb.div(a, b);
            stack.push(v);
        }
        Op::Modulo => {
            let (b, a) = (pop1(stack, loc)?, pop1(stack, loc)?);
            let a = fb.coerce(a, Type::Float(64));
            let b = fb.coerce(b, Type::Float(64));
            let v = fb.rem(a, b);
            stack.push(v);
        }
        Op::Negate => {
            let a = pop1(stack, loc)?;
            let a = fb.coerce(a, Type::Float(64));
            let v = fb.neg(a);
            stack.push(v);
        }
        Op::NegateI => {
            let a = pop1(stack, loc)?;
            let a = to_int32(fb, a);
            let v = fb.neg(a);
            stack.push(v);
        }
        Op::Increment => {
            let a = pop1(stack, loc)?;
            let a = fb.coerce(a, Type::Float(64));
            let one = fb.const_float(1.0);
            let v = fb.add(a, one);
            stack.push(v);
        }
        Op::IncrementI => {
            let a = pop1(stack, loc)?;
            let a = to_int32(fb, a);
            let one = fb.const_int(1, 64);
            let v = fb.add(a, one);
            stack.push(v);
        }
        Op::Decrement => {
            let a = pop1(stack, loc)?;
            let a = fb.coerce(a, Type::Float(64));
            let one = fb.const_float(1.0);
            let v = fb.sub(a, one);
            stack.push(v);
        }
        Op::DecrementI => {
            let a = pop1(stack, loc)?;
            let a = to_int32(fb, a);
            let one = fb.const_int(1, 64);
            let v = fb.sub(a, one);
            stack.push(v);
        }
        Op::IncLocal { index } => {
            let idx = *index as usize;
            check_local(locals, idx, loc)?;

            let ty = fb.fresh_var();
            let val = fb.load(locals[idx], ty);
            let val = fb.coerce(val, Type::Float(64));
            let one = fb.const_float(1.0);
            let inc = fb.add(val, one);
            fb.store(locals[idx], inc);
        }
        Op::IncLocalI { index } => {
            let idx = *index as usize;
            check_local(locals, idx, loc)?;

            let ty = fb.fresh_var();
            let val = fb.load(locals[idx], ty);
            let val = to_int32(fb, val);
            let one = fb.const_int(1, 64);
            let inc = fb.add(val, one);
            fb.store(locals[idx], inc);
        }
        Op::DecLocal { index } => {
            let idx = *index as usize;
            check_local(locals, idx, loc)?;

            let ty = fb.fresh_var();
            let val = fb.load(locals[idx], ty);
            let val = fb.coerce(val, Type::Float(64));
            let one = fb.const_float(1.0);
            let dec = fb.sub(val, one);
            fb.store(locals[idx], dec);
        }
        Op::DecLocalI { index } => {
            let idx = *index as usize;
            check_local(locals, idx, loc)?;

            let ty = fb.fresh_var();
            let val = fb.load(locals[idx], ty);
            let val = to_int32(fb, val);
            let one = fb.const_int(1, 64);
            let dec = fb.sub(val, one);
            fb.store(locals[idx], dec);
        }

        // ====================================================================
        // Bitwise
        // ====================================================================
        Op::BitAnd => {
            let (b, a) = (pop1(stack, loc)?, pop1(stack, loc)?);
            let (a, b) = (to_int32(fb, a), to_int32(fb, b));
            let v = fb.bit_and(a, b);
            stack.push(v);
        }
        Op::BitOr => {
            let (b, a) = (pop1(stack, loc)?, pop1(stack, loc)?);
            let (a, b) = (to_int32(fb, a), to_int32(fb, b));
            let v = fb.bit_or(a, b);
            stack.push(v);
        }
        Op::BitXor => {
            let (b, a) = (pop1(stack, loc)?, pop1(stack, loc)?);
            let (a, b) = (to_int32(fb, a), to_int32(fb, b));
            let v = fb.bit_xor(a, b);
            stack.push(v);
        }
        Op::BitNot => {
            let a = pop1(stack, loc)?;
            let a = to_int32(fb, a);
            let v = fb.bit_not(a);
            stack.push(v);
        }
        // The shift builtins take the count already reduced to its low five
        // bits by the builtin itself, so converting both operands with
        // ToInt32 is exactly `ToInt32(a) << (ToUint32(b) & 0x1F)`.
        Op::LShift => {
            let (b, a) = (pop1(stack, loc)?, pop1(stack, loc)?);
            let (a, b) = (to_int32(fb, a), to_int32(fb, b));
            let v = fb.shl(a, b);
            stack.push(v);
        }
        Op::RShift => {
            let (b, a) = (pop1(stack, loc)?, pop1(stack, loc)?);
            let (a, b) = (to_int32(fb, a), to_int32(fb, b));
            let v = fb.shr(a, b);
            stack.push(v);
        }
        Op::URShift => {
            return Err(unrepresentable(
                loc,
                "the IR has no unsigned right shift with a defined uint result",
            ));
        }

        // ====================================================================
        // Comparison
        // ====================================================================
        Op::Equals => {
            return Err(unrepresentable(
                loc,
                "AVM2 equals is abstract (type-converting) equality and the IR has no such comparison",
            ));
        }
        Op::StrictEquals => {
            return Err(unrepresentable(
                loc,
                "the IR has no strict-equality comparison",
            ));
        }
        Op::LessThan => {
            let (b, a) = (pop1(stack, loc)?, pop1(stack, loc)?);
            let v = fb.cmp(CmpKind::Lt, a, b);
            stack.push(v);
        }
        Op::LessEquals => {
            let (b, a) = (pop1(stack, loc)?, pop1(stack, loc)?);
            let v = fb.cmp(CmpKind::Le, a, b);
            stack.push(v);
        }
        Op::GreaterThan => {
            let (b, a) = (pop1(stack, loc)?, pop1(stack, loc)?);
            let v = fb.cmp(CmpKind::Gt, a, b);
            stack.push(v);
        }
        Op::GreaterEquals => {
            let (b, a) = (pop1(stack, loc)?, pop1(stack, loc)?);
            let v = fb.cmp(CmpKind::Ge, a, b);
            stack.push(v);
        }
        Op::Not => {
            let a = pop1(stack, loc)?;
            let a = fb.coerce(a, Type::Bool);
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
        Op::CoerceS | Op::ConvertS => {
            let a = pop1(stack, loc)?;
            let v = fb.coerce(a, Type::String);
            stack.push(v);
        }
        Op::CoerceO | Op::ConvertO => {
            return Err(unrepresentable(
                loc,
                "the target type `Object` has no IR type, and convert_o's null check has no IR form",
            ));
        }
        Op::Coerce { index } => {
            let a = pop1(stack, loc)?;
            let ty = typed_operand(pool, index, loc)?;
            let v = fb.coerce(a, ty);
            stack.push(v);
        }

        Op::IsType { index } => {
            let a = pop1(stack, loc)?;
            let ty = typed_operand(pool, index, loc)?;
            let v = fb.type_check(a, ty);
            stack.push(v);
        }
        Op::IsTypeLate => {
            return Err(unrepresentable(
                loc,
                "the type operand comes from the stack and has no IR type",
            ));
        }
        Op::AsType { type_name } => {
            let a = pop1(stack, loc)?;
            let ty = typed_operand(pool, type_name, loc)?;
            let v = fb.cast(a, ty);
            stack.push(v);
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
            let a = pop1(stack, loc)?;
            let v = fb.system_call("Flash.Object", "typeOf", &[a], Type::String);
            stack.push(v);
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
        Op::GetOuterScope { index } => {
            let idx = fb.const_int(*index as i64, 64);
            let ty = fb.fresh_var();
            let v = fb.system_call("Flash.Scope", "getOuterScope", &[idx], ty);
            stack.push(v);
        }

        // ====================================================================
        // Property access
        // ====================================================================
        Op::GetProperty { index } => {
            let prop = resolve_property(pool, index, stack, loc)?;
            let obj = pop1(stack, loc)?;
            let ty = fb.fresh_var();
            let v = match prop {
                PropertyAccess::Named(name) => fb.get_field(obj, &name, ty),
                PropertyAccess::Indexed(idx) => fb.get_index(obj, idx, ty),
            };
            stack.push(v);
        }
        Op::SetProperty { index } | Op::InitProperty { index } => {
            // AVM2 stack order: ..., object, [ns], [name], value
            // Pop value first, then resolve multiname (may pop runtime name),
            // then pop object.
            let val = pop1(stack, loc)?;
            let prop = resolve_property(pool, index, stack, loc)?;
            let obj = pop1(stack, loc)?;
            match prop {
                PropertyAccess::Named(name) => fb.set_field(obj, &name, val),
                PropertyAccess::Indexed(idx) => fb.set_index(obj, idx, val),
            }
        }
        Op::DeleteProperty { index } => {
            let prop = resolve_property(pool, index, stack, loc)?;
            let obj = pop1(stack, loc)?;
            let key_val = match prop {
                PropertyAccess::Named(name) => fb.const_string(&name),
                PropertyAccess::Indexed(idx) => idx,
            };
            let v = fb.system_call(
                "Flash.Object",
                "deleteProperty",
                &[obj, key_val],
                Type::Bool,
            );
            stack.push(v);
        }
        Op::GetSlot { index } => {
            let obj = pop1(stack, loc)?;
            let ty = fb.fresh_var();
            if *activation_vid != Some(obj) {
                return Err(unrepresentable(
                    loc,
                    "slot ids are only resolved on the method's activation object",
                ));
            }
            if activation_allocs.is_empty() {
                let slot_name = activation_slot_names.get(index).ok_or_else(|| {
                    unrepresentable(loc, "slot id is not a trait of the activation object")
                })?;
                let v = fb.get_field(obj, slot_name, ty);
                stack.push(v);
            } else {
                let alloc = activation_allocs.get(index).ok_or_else(|| {
                    unrepresentable(loc, "slot id is not a trait of the activation object")
                })?;
                let v = fb.load(*alloc, ty);
                stack.push(v);
            }
        }
        Op::SetSlot { index } => {
            let (val, obj) = (pop1(stack, loc)?, pop1(stack, loc)?);
            if *activation_vid != Some(obj) {
                return Err(unrepresentable(
                    loc,
                    "slot ids are only resolved on the method's activation object",
                ));
            }
            if activation_allocs.is_empty() {
                let slot_name = activation_slot_names.get(index).ok_or_else(|| {
                    unrepresentable(loc, "slot id is not a trait of the activation object")
                })?;
                fb.set_field(obj, slot_name, val);
            } else {
                let alloc = activation_allocs.get(index).ok_or_else(|| {
                    unrepresentable(loc, "slot id is not a trait of the activation object")
                })?;
                fb.store(*alloc, val);
            }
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
        Op::GetSuper { index } => {
            let prop = resolve_property(pool, index, stack, loc)?;
            let obj = pop1(stack, loc)?;
            let name_val = match prop {
                PropertyAccess::Named(name) => fb.const_string(&name),
                PropertyAccess::Indexed(idx) => idx,
            };
            let ty = fb.fresh_var();
            let v = fb.system_call("Flash.Class", "getSuper", &[obj, name_val], ty);
            stack.push(v);
        }
        Op::SetSuper { index } => {
            // AVM2 stack order: ..., object, [ns], [name], value
            let val = pop1(stack, loc)?;
            let prop = resolve_property(pool, index, stack, loc)?;
            let obj = pop1(stack, loc)?;
            let name_val = match prop {
                PropertyAccess::Named(name) => fb.const_string(&name),
                PropertyAccess::Indexed(idx) => idx,
            };
            fb.system_call("Flash.Class", "setSuper", &[obj, name_val, val], Type::Void);
        }
        Op::GetLex { index } => {
            // GetLex is always statically named (AVM2 spec: no runtime multinames).
            let name = resolve_multiname_index(pool, index)?;
            let name_val = fb.const_string(&name);
            let ty = fb.fresh_var();
            let v = fb.system_call("Flash.Scope", "findPropStrict", &[name_val], ty);
            let ty = fb.fresh_var();
            let result = fb.get_field(v, &name, ty);
            stack.push(result);
        }

        // ====================================================================
        // Find property (scope chain)
        // ====================================================================
        Op::FindProperty { index } => {
            let prop = resolve_property(pool, index, stack, loc)?;
            let name_val = match prop {
                PropertyAccess::Named(name) => fb.const_string(&name),
                PropertyAccess::Indexed(idx) => idx,
            };
            let ty = fb.fresh_var();
            let v = fb.system_call("Flash.Scope", "findProperty", &[name_val], ty);
            stack.push(v);
        }
        Op::FindPropStrict { index } => {
            let prop = resolve_property(pool, index, stack, loc)?;
            let name_val = match prop {
                PropertyAccess::Named(ref name) => fb.const_string(name),
                PropertyAccess::Indexed(idx) => idx,
            };
            let ty = fb.fresh_var();
            let v = fb.system_call("Flash.Scope", "findPropStrict", &[name_val], ty);
            stack.push(v);
        }
        Op::FindDef { index } => {
            let name = resolve_multiname_index(pool, index)?;
            let name_val = fb.const_string(&name);
            let ty = fb.fresh_var();
            let v = fb.system_call("Flash.Scope", "findDef", &[name_val], ty);
            stack.push(v);
        }

        // ====================================================================
        // Calls
        // ====================================================================
        Op::CallProperty { index, num_args } => {
            let n = *num_args as usize;
            let args = pop_n(stack, n, loc)?;
            let prop = resolve_property(pool, index, stack, loc)?;
            let obj = pop1(stack, loc)?;
            let ty = fb.fresh_var();
            match prop {
                PropertyAccess::Named(ref name) if name.starts_with("flash.utils::") => {
                    let method = name.rsplit("::").next().unwrap_or(name);
                    let v = fb.system_call("Flash.Utils", method, &args, ty);
                    stack.push(v);
                }
                PropertyAccess::Named(name) => {
                    let v = fb.call_method(obj, &name, &args, ty);
                    stack.push(v);
                }
                PropertyAccess::Indexed(idx) => {
                    let callee_ty = fb.fresh_var();
                    let callee = fb.get_index(obj, idx, callee_ty);
                    let v = fb.call_indirect(callee, &args, ty);
                    stack.push(v);
                }
            }
        }
        Op::CallPropVoid { index, num_args } => {
            let n = *num_args as usize;
            let args = pop_n(stack, n, loc)?;
            let prop = resolve_property(pool, index, stack, loc)?;
            let obj = pop1(stack, loc)?;
            match prop {
                PropertyAccess::Named(ref name) if name.starts_with("flash.utils::") => {
                    let method = name.rsplit("::").next().unwrap_or(name);
                    fb.system_call("Flash.Utils", method, &args, Type::Void);
                }
                PropertyAccess::Named(name) => {
                    fb.call_method(obj, &name, &args, Type::Void);
                }
                PropertyAccess::Indexed(idx) => {
                    let ty = fb.fresh_var();
                    let callee = fb.get_index(obj, idx, ty);
                    fb.call_indirect(callee, &args, Type::Void);
                }
            }
        }
        Op::CallPropLex { index, num_args } => {
            let n = *num_args as usize;
            let args = pop_n(stack, n, loc)?;
            let prop = resolve_property(pool, index, stack, loc)?;
            let obj = pop1(stack, loc)?;
            let ty = fb.fresh_var();
            match prop {
                PropertyAccess::Named(ref name) if name.starts_with("flash.utils::") => {
                    let method = name.rsplit("::").next().unwrap_or(name);
                    let v = fb.system_call("Flash.Utils", method, &args, ty);
                    stack.push(v);
                }
                PropertyAccess::Named(name) => {
                    let v = fb.call_method(obj, &name, &args, ty);
                    stack.push(v);
                }
                PropertyAccess::Indexed(idx) => {
                    let callee_ty = fb.fresh_var();
                    let callee = fb.get_index(obj, idx, callee_ty);
                    let v = fb.call_indirect(callee, &args, ty);
                    stack.push(v);
                }
            }
        }
        Op::CallSuper { index, num_args } => {
            let n = *num_args as usize;
            let args = pop_n(stack, n, loc)?;
            let prop = resolve_property(pool, index, stack, loc)?;
            let obj = pop1(stack, loc)?;
            let name_val = match prop {
                PropertyAccess::Named(name) => fb.const_string(&name),
                PropertyAccess::Indexed(idx) => idx,
            };
            let mut call_args = vec![obj, name_val];
            call_args.extend(args);
            let ty = fb.fresh_var();
            let v = fb.system_call("Flash.Class", "callSuper", &call_args, ty);
            stack.push(v);
        }
        Op::CallSuperVoid { index, num_args } => {
            let n = *num_args as usize;
            let args = pop_n(stack, n, loc)?;
            let prop = resolve_property(pool, index, stack, loc)?;
            let obj = pop1(stack, loc)?;
            let name_val = match prop {
                PropertyAccess::Named(name) => fb.const_string(&name),
                PropertyAccess::Indexed(idx) => idx,
            };
            let mut call_args = vec![obj, name_val];
            call_args.extend(args);
            fb.system_call("Flash.Class", "callSuper", &call_args, Type::Void);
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
        Op::Call { num_args } => {
            let n = *num_args as usize;
            let args = pop_n(stack, n, loc)?;
            let (receiver, callee) = (pop1(stack, loc)?, pop1(stack, loc)?);
            let mut call_args = vec![receiver];
            call_args.extend(args);
            let ty = fb.fresh_var();
            let v = fb.call_indirect(callee, &call_args, ty);
            stack.push(v);
        }

        // ====================================================================
        // Construction
        // ====================================================================
        Op::Construct { num_args } => {
            let n = *num_args as usize;
            let args = pop_n(stack, n, loc)?;
            let obj = pop1(stack, loc)?;
            let mut call_args = vec![obj];
            call_args.extend(args);
            let ty = fb.fresh_var();
            let v = fb.system_call("Flash.Object", "construct", &call_args, ty);
            stack.push(v);
        }
        Op::ConstructProp { index, num_args } => {
            let n = *num_args as usize;
            let args = pop_n(stack, n, loc)?;
            let prop_access = resolve_property(pool, index, stack, loc)?;
            let obj = pop1(stack, loc)?;
            let prop_ty = fb.fresh_var();
            let prop = match prop_access {
                PropertyAccess::Named(name) => fb.get_field(obj, &name, prop_ty),
                PropertyAccess::Indexed(idx) => fb.get_index(obj, idx, prop_ty),
            };
            let mut call_args = vec![prop];
            call_args.extend(args);
            let ty = fb.fresh_var();
            let v = fb.system_call("Flash.Object", "construct", &call_args, ty);
            stack.push(v);
        }
        Op::ConstructSuper { num_args } => {
            let n = *num_args as usize;
            let args = pop_n(stack, n, loc)?;
            let obj = pop1(stack, loc)?;
            let mut call_args = vec![obj];
            call_args.extend(args);
            fb.system_call("Flash.Class", "constructSuper", &call_args, Type::Void);
        }

        // ====================================================================
        // Object / Array creation
        // ====================================================================
        Op::NewObject { num_args } => {
            // Pops num_args * 2 values (name, value pairs)
            let n = (*num_args as usize) * 2;
            let pairs = pop_n(stack, n, loc)?;
            let ty = fb.fresh_var();
            let v = fb.system_call("Flash.Object", "newObject", &pairs, ty);
            stack.push(v);
        }
        Op::NewArray { num_args } => {
            let n = *num_args as usize;
            let elems = pop_n(stack, n, loc)?;
            let ty = fb.fresh_var();
            let v = fb.array_init(&elems, ty);
            stack.push(v);
        }
        Op::NewActivation => {
            // Always emit the activation SystemCall so scope-chain access
            // (PushScope/GetScopeObject/GetProperty) still works.
            let ty = fb.fresh_var();
            let v = fb.system_call("Flash.Scope", "newActivation", &[], ty);
            if activation_vid.replace(v).is_some() {
                return Err(unrepresentable(
                    loc,
                    "a second activation object in one method is not tracked",
                ));
            }
            stack.push(v);
        }
        Op::NewFunction { index } => {
            // Extract class prefix from the enclosing func_name (e.g. "CoC" from "CoC::doStuff").
            let class_prefix = func_name.split("::").next().unwrap_or(func_name);
            let closure_name = format!("{class_prefix}::$closure{}", index.0);

            let method_idx = index.0 as usize;
            let closure_method = abc
                .methods
                .get(method_idx)
                .ok_or_else(|| unrepresentable(loc, "closure method index is out of range"))?;
            check_method_flags(closure_method.flags, &closure_name)?;
            let closure_body = abc
                .method_bodies
                .iter()
                .find(|b| b.method.0 == index.0)
                .ok_or_else(|| unrepresentable(loc, "closure method has no body"))?;
            // register 0 = scope
            let mut closure_params = vec![fb.fresh_var()];
            let mut closure_param_names: Vec<Option<String>> = vec![None];
            let mut closure_defaults: Vec<Option<Constant>> = vec![None];
            for param in &closure_method.params {
                closure_params.push(resolve_type(pool, &param.kind)?);
                closure_param_names.push(None);
                closure_defaults.push(
                    param
                        .default_value
                        .as_ref()
                        .map(|dv| convert_default_value(pool, dv))
                        .transpose()?,
                );
            }
            while closure_defaults.last() == Some(&None) {
                closure_defaults.pop();
            }
            let closure_return = resolve_type(pool, &closure_method.return_type)?;
            let has_rest = closure_method.flags.contains(MethodFlags::NEED_REST);
            if has_rest {
                closure_params.push(Type::Array(Box::new(fb.fresh_var())));
                closure_param_names.push(None);
            }
            let closure_sig = FunctionSig {
                params: closure_params,
                return_ty: closure_return,
                defaults: closure_defaults,
                has_rest_param: has_rest,
            };
            let func = translate_method_body(
                abc,
                closure_body,
                &closure_name,
                closure_sig,
                &closure_param_names,
                true,
                inner_functions,
            )?;
            inner_functions.push(func);

            let name_val = fb.const_string(&closure_name);
            let ty = fb.fresh_var();
            let v = fb.system_call("Flash.Object", "newFunction", &[name_val], ty);
            stack.push(v);
        }
        Op::NewClass { .. } => {
            return Err(unrepresentable(loc, "newclass is not translated"));
        }
        Op::NewCatch { index } => {
            let idx_val = fb.const_int(index.0 as i64, 64);
            let ty = fb.fresh_var();
            let v = fb.system_call("Flash.Exception", "newCatchScope", &[idx_val], ty);
            stack.push(v);
        }
        Op::ApplyType { num_types } => {
            let n = *num_types as usize;
            let type_args = pop_n(stack, n, loc)?;
            let base = pop1(stack, loc)?;
            let mut args = vec![base];
            args.extend(type_args);
            let ty = fb.fresh_var();
            let v = fb.system_call("Flash.Object", "applyType", &args, ty);
            stack.push(v);
        }

        Op::Jump { offset } => {
            let (target_idx, target_block) =
                branch_target(ops, offset_map, block_map, op_idx, *offset, loc)?;
            let args =
                prepare_branch_args(fb, stack, target_block, target_idx, block_param_values)?;
            fb.br(target_block, &args);
        }
        Op::IfTrue { offset } => {
            emit_conditional_branch(
                fb,
                ops,
                op_idx,
                *offset,
                offset_map,
                block_map,
                stack,
                block_param_values,
                |fb, val| fb.coerce(val, Type::Bool),
            )?;
        }
        Op::IfFalse { offset } => {
            emit_conditional_branch(
                fb,
                ops,
                op_idx,
                *offset,
                offset_map,
                block_map,
                stack,
                block_param_values,
                |fb, val| {
                    let b = fb.coerce(val, Type::Bool);
                    fb.not(b)
                },
            )?;
        }
        Op::IfEq { .. } | Op::IfNe { .. } => {
            return Err(unrepresentable(
                loc,
                "AVM2 equality is abstract (type-converting) equality and the IR has no such comparison",
            ));
        }
        Op::IfLt { offset } => {
            emit_comparison_branch(
                fb,
                ops,
                op_idx,
                *offset,
                CmpKind::Lt,
                offset_map,
                block_map,
                stack,
                block_param_values,
            )?;
        }
        Op::IfLe { offset } => {
            emit_comparison_branch(
                fb,
                ops,
                op_idx,
                *offset,
                CmpKind::Le,
                offset_map,
                block_map,
                stack,
                block_param_values,
            )?;
        }
        Op::IfGt { offset } => {
            emit_comparison_branch(
                fb,
                ops,
                op_idx,
                *offset,
                CmpKind::Gt,
                offset_map,
                block_map,
                stack,
                block_param_values,
            )?;
        }
        Op::IfGe { offset } => {
            emit_comparison_branch(
                fb,
                ops,
                op_idx,
                *offset,
                CmpKind::Ge,
                offset_map,
                block_map,
                stack,
                block_param_values,
            )?;
        }
        Op::IfStrictEq { .. } => {
            return Err(unrepresentable(
                loc,
                "the IR has no strict-equality comparison",
            ));
        }
        Op::IfStrictNe { .. } => {
            return Err(unrepresentable(
                loc,
                "the IR has no strict-equality comparison",
            ));
        }
        Op::IfNge { .. } => {
            return Err(unrepresentable(loc, "negated ordered comparisons are not equivalent to the inverse comparison when an operand is NaN"));
        }
        Op::IfNgt { .. } => {
            return Err(unrepresentable(loc, "negated ordered comparisons are not equivalent to the inverse comparison when an operand is NaN"));
        }
        Op::IfNle { .. } => {
            return Err(unrepresentable(loc, "negated ordered comparisons are not equivalent to the inverse comparison when an operand is NaN"));
        }
        Op::IfNlt { .. } => {
            return Err(unrepresentable(loc, "negated ordered comparisons are not equivalent to the inverse comparison when an operand is NaN"));
        }

        Op::LookupSwitch(switch) => {
            let value = pop1(stack, loc)?;
            let mut cases = Vec::new();
            for (i, &case_offset) in switch.case_offsets.iter().enumerate() {
                let (target_idx, target_block) =
                    switch_target(ops, offset_map, block_map, op_idx, case_offset, loc)?;
                let args =
                    prepare_branch_args(fb, stack, target_block, target_idx, block_param_values)?;
                cases.push((Constant::Int(i as i64), target_block, args));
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
            fb.switch(value, cases, (default_block, default_args));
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
            let (idx_val, obj) = (pop1(stack, loc)?, pop1(stack, loc)?);
            let ty = fb.fresh_var();
            let v = fb.system_call("Flash.Iterator", "hasNext", &[obj, idx_val], ty);
            stack.push(v);
        }
        Op::HasNext2 {
            object_register,
            index_register,
        } => {
            let obj_idx = *object_register as usize;
            let idx_idx = *index_register as usize;
            check_local(locals, obj_idx, loc)?;
            check_local(locals, idx_idx, loc)?;
            let ty = fb.fresh_var();
            let obj = fb.load(locals[obj_idx], ty);
            let ty = fb.fresh_var();
            let idx = fb.load(locals[idx_idx], ty);
            // hasNext2 returns [updatedObj, newIndex, hasMore]
            let ty = fb.fresh_var();
            let result = fb.system_call("Flash.Iterator", "hasNext2", &[obj, idx], ty);
            let idx0 = fb.const_int(0, 64);
            let idx1 = fb.const_int(1, 64);
            let idx2 = fb.const_int(2, 64);
            let ty = fb.fresh_var();
            let new_obj = fb.get_index(result, idx0, ty);
            let ty = fb.fresh_var();
            let new_idx = fb.get_index(result, idx1, ty);
            let has_more = fb.get_index(result, idx2, Type::Bool);
            fb.store(locals[obj_idx], new_obj);
            fb.store(locals[idx_idx], new_idx);
            stack.push(has_more);
        }
        Op::NextName => {
            let (idx_val, obj) = (pop1(stack, loc)?, pop1(stack, loc)?);
            let ty = fb.fresh_var();
            let v = fb.system_call("Flash.Iterator", "nextName", &[obj, idx_val], ty);
            stack.push(v);
        }
        Op::NextValue => {
            let (idx_val, obj) = (pop1(stack, loc)?, pop1(stack, loc)?);
            let ty = fb.fresh_var();
            let v = fb.system_call("Flash.Iterator", "nextValue", &[obj, idx_val], ty);
            stack.push(v);
        }
        Op::In => {
            let (obj, name) = (pop1(stack, loc)?, pop1(stack, loc)?);
            let v = fb.system_call("Flash.Object", "hasProperty", &[obj, name], Type::Bool);
            stack.push(v);
        }

        // ====================================================================
        // Domain memory (Alchemy ops)
        // ====================================================================
        Op::Li8 => {
            let addr = pop1(stack, loc)?;
            let v = fb.system_call("Flash.Memory", "load_i8", &[addr], Type::Int(32));
            stack.push(v);
        }
        Op::Li16 => {
            let addr = pop1(stack, loc)?;
            let v = fb.system_call("Flash.Memory", "load_i16", &[addr], Type::Int(32));
            stack.push(v);
        }
        Op::Li32 => {
            let addr = pop1(stack, loc)?;
            let v = fb.system_call("Flash.Memory", "load_i32", &[addr], Type::Int(32));
            stack.push(v);
        }
        Op::Lf32 => {
            let addr = pop1(stack, loc)?;
            let v = fb.system_call("Flash.Memory", "load_f32", &[addr], Type::Float(32));
            stack.push(v);
        }
        Op::Lf64 => {
            let addr = pop1(stack, loc)?;
            let v = fb.system_call("Flash.Memory", "load_f64", &[addr], Type::Float(64));
            stack.push(v);
        }
        Op::Si8 => {
            return Err(unrepresentable(loc, STORE_OPERAND_ORDER));
        }
        Op::Si16 => {
            return Err(unrepresentable(loc, STORE_OPERAND_ORDER));
        }
        Op::Si32 => {
            return Err(unrepresentable(loc, STORE_OPERAND_ORDER));
        }
        Op::Sf32 => {
            return Err(unrepresentable(loc, STORE_OPERAND_ORDER));
        }
        Op::Sf64 => {
            return Err(unrepresentable(loc, STORE_OPERAND_ORDER));
        }
        Op::Sxi1 => {
            let val = pop1(stack, loc)?;
            let v = fb.system_call("Flash.Memory", "sxi1", &[val], Type::Int(32));
            stack.push(v);
        }
        Op::Sxi8 => {
            let val = pop1(stack, loc)?;
            let v = fb.system_call("Flash.Memory", "sxi8", &[val], Type::Int(32));
            stack.push(v);
        }
        Op::Sxi16 => {
            let val = pop1(stack, loc)?;
            let v = fb.system_call("Flash.Memory", "sxi16", &[val], Type::Int(32));
            stack.push(v);
        }

        // ====================================================================
        // XML
        // ====================================================================
        Op::EscXAttr => {
            let val = pop1(stack, loc)?;
            let v = fb.system_call("Flash.XML", "escapeAttribute", &[val], Type::String);
            stack.push(v);
        }
        Op::EscXElem => {
            let val = pop1(stack, loc)?;
            let v = fb.system_call("Flash.XML", "escapeElement", &[val], Type::String);
            stack.push(v);
        }
        Op::CheckFilter => {
            let val = pop1(stack, loc)?;
            let ty = fb.fresh_var();
            let v = fb.system_call("Flash.XML", "checkFilter", &[val], ty);
            stack.push(v);
        }
        Op::GetDescendants { index } => {
            let prop = resolve_property(pool, index, stack, loc)?;
            let obj = pop1(stack, loc)?;
            let name_val = match prop {
                PropertyAccess::Named(name) => fb.const_string(&name),
                PropertyAccess::Indexed(idx) => idx,
            };
            let ty = fb.fresh_var();
            let v = fb.system_call("Flash.XML", "getDescendants", &[obj, name_val], ty);
            stack.push(v);
        }
        Op::Dxns { index } => {
            let ns = pool_string(pool, index)?;
            let ns_val = fb.const_string(&ns);
            fb.system_call("Flash.XML", "setDefaultNamespace", &[ns_val], Type::Void);
        }
        Op::DxnsLate => {
            let val = pop1(stack, loc)?;
            fb.system_call("Flash.XML", "setDefaultNamespace", &[val], Type::Void);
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
                check_local(locals, idx, loc)?;
                // AVM2 reuses registers for unrelated local variables later
                // in the method body; keep only the first name so earlier
                // variables are not mislabelled.
                if named_registers.insert(*register) {
                    let name = pool_string(pool, register_name)?;
                    if idx < num_params {
                        // Name the param value for the function signature,
                        // AND name the alloc slot so Mem2Reg can transfer
                        // the name to phi values when the param is reassigned.
                        fb.name_value(fb.param(idx), name.clone());
                    }
                    fb.name_value(locals[idx], name);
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

const STORE_OPERAND_ORDER: &str =
    "the operand order of the domain-memory store (value and address) is not verified against the AVM2 specification";

/// ToInt32 of an operand, the conversion AVM2 applies to bitwise and `_i`
/// operands: the same explicit coercion `convert_i` performs.
fn to_int32(fb: &mut FunctionBuilder, value: ValueId) -> ValueId {
    fb.coerce(value, Type::Int(32))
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

fn check_local(locals: &[ValueId], idx: usize, loc: &LocatedOp) -> Result<(), String> {
    if idx < locals.len() {
        Ok(())
    } else {
        Err(unrepresentable(
            loc,
            &format!(
                "register {idx} is out of range ({} registers)",
                locals.len()
            ),
        ))
    }
}

/// Whether a type still contains an untyped placeholder.
fn is_untyped(ty: &Type) -> bool {
    match ty {
        Type::InferVar(_) => true,
        Type::Array(t) | Type::Option(t) => is_untyped(t),
        Type::Map(k, v) => is_untyped(k) || is_untyped(v),
        _ => false,
    }
}

/// The target type of a coerce / type-check / cast opcode. The target is
/// part of the opcode's behaviour, so a target with no IR type is an error
/// rather than an untyped operand.
fn typed_operand(
    pool: &swf::avm2::types::ConstantPool,
    index: &swf::avm2::types::Index<swf::avm2::types::Multiname>,
    loc: &LocatedOp,
) -> Result<Type, String> {
    let ty = resolve_type(pool, index)?;
    if is_untyped(&ty) {
        return Err(unrepresentable(
            loc,
            "the target type has no IR type (class types are not resolved to TypeIds)",
        ));
    }
    Ok(ty)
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
        .ok_or_else(|| unrepresentable(loc, "branch target is not an instruction boundary"))?;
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

/// Emit the two-way branch of a conditional jump: taken -> target, not taken
/// -> the next instruction.
#[allow(clippy::too_many_arguments)]
fn emit_branch_on(
    fb: &mut FunctionBuilder,
    ops: &[LocatedOp],
    op_idx: usize,
    offset: i32,
    offset_map: &HashMap<usize, usize>,
    block_map: &HashMap<usize, BlockId>,
    stack: &[ValueId],
    block_param_values: &mut HashMap<usize, Vec<ValueId>>,
    cond: ValueId,
) -> Result<(), String> {
    let loc = &ops[op_idx];
    let (target_idx, then_block) = branch_target(ops, offset_map, block_map, op_idx, offset, loc)?;
    let fallthrough_idx = op_idx + 1;
    let else_block = *block_map.get(&fallthrough_idx).ok_or_else(|| {
        unrepresentable(loc, "conditional branch has no fall-through instruction")
    })?;
    let then_args = prepare_branch_args(fb, stack, then_block, target_idx, block_param_values)?;
    let else_args =
        prepare_branch_args(fb, stack, else_block, fallthrough_idx, block_param_values)?;
    fb.br_if(cond, then_block, &then_args, else_block, &else_args);
    Ok(())
}

/// Emit a conditional branch from a single boolean value on the stack.
#[allow(clippy::too_many_arguments)]
fn emit_conditional_branch(
    fb: &mut FunctionBuilder,
    ops: &[LocatedOp],
    op_idx: usize,
    offset: i32,
    offset_map: &HashMap<usize, usize>,
    block_map: &HashMap<usize, BlockId>,
    stack: &mut Vec<ValueId>,
    block_param_values: &mut HashMap<usize, Vec<ValueId>>,
    transform: impl FnOnce(&mut FunctionBuilder, ValueId) -> ValueId,
) -> Result<(), String> {
    let cond = pop1(stack, &ops[op_idx])?;
    let cond = transform(fb, cond);
    emit_branch_on(
        fb,
        ops,
        op_idx,
        offset,
        offset_map,
        block_map,
        stack,
        block_param_values,
        cond,
    )
}

/// Emit a conditional branch from a comparison of two stack values.
#[allow(clippy::too_many_arguments)]
fn emit_comparison_branch(
    fb: &mut FunctionBuilder,
    ops: &[LocatedOp],
    op_idx: usize,
    offset: i32,
    cmp_kind: CmpKind,
    offset_map: &HashMap<usize, usize>,
    block_map: &HashMap<usize, BlockId>,
    stack: &mut Vec<ValueId>,
    block_param_values: &mut HashMap<usize, Vec<ValueId>>,
) -> Result<(), String> {
    let loc = &ops[op_idx];
    let (b, a) = (pop1(stack, loc)?, pop1(stack, loc)?);
    let cond = fb.cmp(cmp_kind, a, b);
    emit_branch_on(
        fb,
        ops,
        op_idx,
        offset,
        offset_map,
        block_map,
        stack,
        block_param_values,
        cond,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use swf::avm2::types::*;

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

        let func =
            translate_method_body(&abc, &body, "test", sig, &[], false, &mut vec![]).unwrap();
        let output = format!("{func}");
        assert!(output.contains("return"), "expected return in:\n{output}");
    }

    #[test]
    fn translate_push_int_and_return() {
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

        let func =
            translate_method_body(&abc, &body, "answer", sig, &[], false, &mut vec![]).unwrap();
        let output = format!("{func}");
        assert!(
            output.contains("const 42"),
            "expected const 42 in:\n{output}"
        );
        assert!(output.contains("return"), "expected return in:\n{output}");
    }

    #[test]
    fn translate_add_is_rejected() {
        // pushbyte 3, pushbyte 4, add, returnvalue
        let (abc, body) = build_abc(empty_pool(), vec![0x24, 3, 0x24, 4, 0xA0, 0x48], 2, 1);
        let sig = FunctionSig {
            params: vec![],
            return_ty: Type::fresh_var(),
            ..Default::default()
        };
        let err = translate_method_body(&abc, &body, "add_test", sig, &[], false, &mut vec![])
            .unwrap_err();
        assert!(err.contains("add"), "unexpected error: {err}");
    }

    #[test]
    fn translate_stack_underflow_is_rejected() {
        // pop on an empty stack, returnvoid
        let (abc, body) = build_abc(empty_pool(), vec![0x29, 0x47], 1, 1);
        let sig = FunctionSig {
            params: vec![],
            return_ty: Type::Void,
            ..Default::default()
        };
        let err = translate_method_body(&abc, &body, "underflow", sig, &[], false, &mut vec![])
            .unwrap_err();
        assert!(err.contains("underflow"), "unexpected error: {err}");
    }

    #[test]
    fn translate_getlocal_setlocal() {
        let pool = empty_pool();
        // pushbyte 10 (0x24 0x0A), setlocal 1 (0x63 0x01),
        // getlocal 1 (0x62 0x01), returnvalue (0x48)
        let code = vec![0x24, 10, 0x63, 0x01, 0x62, 0x01, 0x48];
        let body = MethodBody {
            method: Index::new(0),
            max_stack: 1,
            num_locals: 2,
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
            return_ty: Type::fresh_var(),
            ..Default::default()
        };

        let func =
            translate_method_body(&abc, &body, "local_test", sig, &[], false, &mut vec![]).unwrap();
        let output = format!("{func}");
        assert!(output.contains("store"), "expected store in:\n{output}");
        assert!(output.contains("load"), "expected load in:\n{output}");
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
    fn translate_iffalse_branch() {
        let code = vec![
            0x24, 1, // pushbyte 1
            0x12, 0x03, 0x00, 0x00, // iffalse +3
            0x24, 10,   // pushbyte 10
            0x48, // returnvalue
            0x24, 20,   // pushbyte 20
            0x48, // returnvalue
        ];
        let (abc, body) = build_abc(empty_pool(), code, 1, 1);
        let sig = FunctionSig {
            params: vec![],
            return_ty: Type::fresh_var(),
            ..Default::default()
        };

        let func = translate_method_body(&abc, &body, "branch_test", sig, &[], false, &mut vec![])
            .unwrap();
        let output = format!("{func}");
        assert!(output.contains("br_if"), "expected br_if in:\n{output}");
        assert!(
            output.contains("not "),
            "expected not (iffalse negates) in:\n{output}"
        );
        assert!(
            output.contains("const 10"),
            "expected const 10 in:\n{output}"
        );
        assert!(
            output.contains("const 20"),
            "expected const 20 in:\n{output}"
        );
    }

    #[test]
    fn translate_iftrue_branch() {
        let code = vec![
            0x24, 1, 0x11, 0x03, 0x00, 0x00, // iftrue +3
            0x24, 10, 0x48, 0x24, 20, 0x48,
        ];
        let (abc, body) = build_abc(empty_pool(), code, 1, 1);
        let sig = FunctionSig {
            params: vec![],
            return_ty: Type::fresh_var(),
            ..Default::default()
        };

        let func = translate_method_body(&abc, &body, "iftrue_test", sig, &[], false, &mut vec![])
            .unwrap();
        let output = format!("{func}");
        assert!(output.contains("br_if"), "expected br_if in:\n{output}");
        assert!(
            !output.contains("not "),
            "iftrue should not negate; found not in:\n{output}"
        );
    }

    #[test]
    fn translate_getproperty_setproperty() {
        let pool = pool_with_qname("foo");
        let code = vec![
            0x62, 0x00, // getlocal 0
            0x24, 42, // pushbyte 42
            0x61, 0x01, // setproperty mn:1
            0x62, 0x00, // getlocal 0
            0x66, 0x01, // getproperty mn:1
            0x48, // returnvalue
        ];
        let (abc, body) = build_abc(pool, code, 1, 2);
        let sig = FunctionSig {
            params: vec![],
            return_ty: Type::fresh_var(),
            ..Default::default()
        };

        let func =
            translate_method_body(&abc, &body, "prop_test", sig, &[], false, &mut vec![]).unwrap();
        let output = format!("{func}");
        assert!(
            output.contains("set_field"),
            "expected set_field in:\n{output}"
        );
        assert!(
            output.contains("\"foo\""),
            "expected field name \"foo\" in:\n{output}"
        );
        assert!(
            output.contains("get_field"),
            "expected get_field in:\n{output}"
        );
    }

    #[test]
    fn translate_callproperty() {
        let pool = pool_with_qname("bar");
        let code = vec![
            0x62, 0x00, // getlocal 0  (receiver)
            0x24, 5, // pushbyte 5  (argument)
            0x46, 0x01, 0x01, // callproperty mn:1, num_args:1
            0x48, // returnvalue
        ];
        let (abc, body) = build_abc(pool, code, 1, 2);
        let sig = FunctionSig {
            params: vec![],
            return_ty: Type::fresh_var(),
            ..Default::default()
        };

        let func =
            translate_method_body(&abc, &body, "call_test", sig, &[], false, &mut vec![]).unwrap();
        let output = format!("{func}");
        assert!(
            output.contains("call_method"),
            "expected call_method in:\n{output}"
        );
        assert!(
            output.contains("\"bar\""),
            "expected method name \"bar\" in:\n{output}"
        );
    }

    #[test]
    fn translate_newarray() {
        let code = vec![
            0x24, 1, // pushbyte 1
            0x24, 2, // pushbyte 2
            0x24, 3, // pushbyte 3
            0x56, 0x03, // newarray 3
            0x48, // returnvalue
        ];
        let (abc, body) = build_abc(empty_pool(), code, 1, 3);
        let sig = FunctionSig {
            params: vec![],
            return_ty: Type::fresh_var(),
            ..Default::default()
        };

        let func =
            translate_method_body(&abc, &body, "array_test", sig, &[], false, &mut vec![]).unwrap();
        let output = format!("{func}");
        assert!(
            output.contains("array_init"),
            "expected array_init in:\n{output}"
        );
        assert!(output.contains("const 1"), "expected const 1 in:\n{output}");
        assert!(output.contains("const 2"), "expected const 2 in:\n{output}");
        assert!(output.contains("const 3"), "expected const 3 in:\n{output}");
    }

    #[test]
    fn translate_newobject() {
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
            return_ty: Type::fresh_var(),
            ..Default::default()
        };

        let func =
            translate_method_body(&abc, &body, "obj_test", sig, &[], false, &mut vec![]).unwrap();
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
            return_ty: Type::fresh_var(),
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
            &mut vec![],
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
            &mut vec![],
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

        let func =
            translate_method_body(&abc, &body, "str_test", sig, &[], false, &mut vec![]).unwrap();
        let output = format!("{func}");
        assert!(
            output.contains("\"hello\""),
            "expected string constant \"hello\" in:\n{output}"
        );
        assert!(output.contains("return"), "expected return in:\n{output}");
    }

    #[test]
    fn translate_pushdouble() {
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

        let func = translate_method_body(&abc, &body, "double_test", sig, &[], false, &mut vec![])
            .unwrap();
        let output = format!("{func}");
        assert!(output.contains("2.75"), "expected const 2.75 in:\n{output}");
    }

    #[test]
    fn translate_dup_and_swap() {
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
            return_ty: Type::fresh_var(),
            ..Default::default()
        };

        let func =
            translate_method_body(&abc, &body, "dup_swap_test", sig, &[], false, &mut vec![])
                .unwrap();
        let output = format!("{func}");
        assert!(output.contains("mul "), "expected mul in:\n{output}");
        assert!(output.contains("sub "), "expected sub in:\n{output}");
    }

    /// Translate raw code expecting a hard error; returns the message.
    fn translate_err(code: Vec<u8>, num_locals: u32) -> String {
        let (abc, body) = build_abc(empty_pool(), code, num_locals, 2);
        let sig = FunctionSig {
            params: vec![],
            return_ty: Type::fresh_var(),
            ..Default::default()
        };
        translate_method_body(&abc, &body, "err_test", sig, &[], false, &mut vec![]).unwrap_err()
    }

    #[test]
    fn equals_is_rejected() {
        // pushbyte 1, pushbyte 2, equals, returnvalue
        let err = translate_err(vec![0x24, 1, 0x24, 2, 0xAB, 0x48], 1);
        assert!(err.contains("abstract"), "unexpected error: {err}");
    }

    #[test]
    fn ifeq_is_rejected() {
        // pushbyte 1, pushbyte 2, ifeq +0, returnvoid
        let err = translate_err(vec![0x24, 1, 0x24, 2, 0x13, 0, 0, 0, 0x47], 1);
        assert!(err.contains("abstract"), "unexpected error: {err}");
    }

    #[test]
    fn throw_is_rejected() {
        // pushbyte 1, throw, returnvoid
        let err = translate_err(vec![0x24, 1, 0x03, 0x47], 1);
        assert!(err.contains("throw"), "unexpected error: {err}");
    }

    #[test]
    fn urshift_is_rejected() {
        let err = translate_err(vec![0x24, 1, 0x24, 2, 0xA7, 0x48], 1);
        assert!(err.contains("unsigned"), "unexpected error: {err}");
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
        let err =
            translate_method_body(&abc, &body, "dbg", sig, &[], false, &mut vec![]).unwrap_err();
        assert!(err.contains("out of range"), "unexpected error: {err}");
    }

    #[test]
    fn bitand_converts_operands_with_toint32() {
        // pushdouble 1.5, pushbyte 3, bitand, returnvalue
        let mut pool = empty_pool();
        pool.doubles.push(1.5);
        let (abc, body) = build_abc(pool, vec![0x2F, 1, 0x24, 3, 0xA8, 0x48], 1, 2);
        let sig = FunctionSig {
            params: vec![],
            return_ty: Type::Int(32),
            ..Default::default()
        };
        let func =
            translate_method_body(&abc, &body, "bitand", sig, &[], false, &mut vec![]).unwrap();
        let output = format!("{func}");
        assert_eq!(output.matches("coerce").count(), 2, "in:\n{output}");
        assert!(output.contains("bitand v3, v4"), "in:\n{output}");
    }
}
