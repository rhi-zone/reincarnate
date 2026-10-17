use std::collections::HashMap;

use datawin::bytecode::decode::{Instruction, Operand};
use datawin::bytecode::types::InstanceType;
use reincarnate_core::ir::builder::FunctionBuilder;
use reincarnate_core::ir::ty::Type;
use reincarnate_core::ir::value::{Constant, ValueId};

use super::{
    constants::{gml_builtin_constant, is_pointer_constant},
    is_2d_array_access, is_cross_obj_2d_read, is_stacktop_ref, parse_argument_index, pop,
    resolve_variable_name, TranslateCtx,
};

/// Coerce a compile-time constant to an `i64` integer value.
///
/// GML integers stored as `Operand::Int32` were historically emitted as
/// `Constant::Int`, but since we now emit them as `Constant::Float` (because
/// GML has only one numeric type — `Real` — at the source level), instance
/// sentinels such as `-9` (self) and `-1` (scalar) arrive as
/// `Constant::Float(-9.0)` / `Constant::Float(-1.0)`.  This helper accepts
/// both forms so that downstream pattern-matching is forward-compatible.
fn const_as_i64(c: &Constant) -> Option<i64> {
    match c {
        Constant::Int(n) => Some(i64::from(*n)),
        Constant::Int64(n) => Some(*n),
        Constant::Float(f) => {
            let i = *f as i64;
            if i as f64 == *f {
                Some(i)
            } else {
                None
            }
        }
        _ => None,
    }
}

/// The constant that stands for an instance or object index of a variable
/// access.
///
/// The index is a selector the instruction encodes (the instruction's 16-bit
/// instance field, or an object index of the OBJT chunk), not a GML value, so
/// it is a 32-bit integer; one outside that range does not occur in a
/// well-formed data file and is refused.
fn const_instance_id(
    fb: &mut FunctionBuilder,
    id: i64,
    inst: &Instruction,
) -> Result<ValueId, String> {
    let id = i32::try_from(id).map_err(|_| {
        format!(
            "{:#x}: instance or object index {id} does not fit in 32 bits",
            inst.offset
        )
    })?;
    Ok(fb.const_int(id))
}

/// The name of the function a `Push` refers to, when the instruction's own
/// address is an occurrence in the FUNC chunk's reference chain.
fn function_reference_name<'a>(inst: &Instruction, ctx: &'a TranslateCtx) -> Option<&'a String> {
    ctx.func_ref_map
        .get(&ctx.code_ref(inst.offset))
        .and_then(|&idx| ctx.function_names.get(&(idx as u32)))
}

/// Whether the value pushed before `rest` is the constructor reference of an
/// `@@NewGMLObject@@` call: only `Conv`s lie between the push and the call.
fn feeds_new_gml_object(rest: &[Instruction], ctx: &TranslateCtx) -> bool {
    rest.iter()
        .find(|i| i.opcode != datawin::bytecode::opcode::Opcode::Conv)
        .is_some_and(|next| {
            next.opcode == datawin::bytecode::opcode::Opcode::Call
                && ctx
                    .func_ref_map
                    .get(&ctx.code_ref(next.offset))
                    .and_then(|&idx| ctx.function_names.get(&(idx as u32)))
                    .is_some_and(|n| n == "@@NewGMLObject@@")
        })
}

/// Translate a push instruction.
#[allow(clippy::too_many_arguments)]
pub(super) fn translate_push(
    inst: &Instruction,
    rest: &[Instruction],
    fb: &mut FunctionBuilder,
    stack: &mut Vec<ValueId>,
    locals: &mut HashMap<String, ValueId>,
    ctx: &TranslateCtx,
    compound_2d_pending: &mut bool,
    global_arg_count: u16,
    preceded_by_dup: bool,
    rt_val: ValueId,
) -> Result<(), String> {
    match &inst.operand {
        Operand::Int16(v) => stack.push(fb.const_float(*v as f64)),
        Operand::Int32(v) => {
            if let Some(name) = function_reference_name(inst, ctx) {
                // The operand bits of a function reference are not a number: the
                // compiler overwrites them with the next link of the FUNC
                // chunk's occurrence chain (UndertaleModTool `UndertaleCode.cs`
                // reads a Push Int32 operand as a function reference and
                // disassembles it as `[function]name`). The value is a function
                // value for `name`; the only consumer translated is the
                // constructor reference of `@@NewGMLObject@@`, which reads the
                // function from the instruction's address and discards this value.
                if !feeds_new_gml_object(rest, ctx) {
                    return Err(format!(
                        "{:#x}: reference to function {name} used as a value is not translated (function values are not supported)",
                        inst.offset
                    ));
                }
            }
            stack.push(fb.const_float(*v as f64));
        }
        Operand::Int64(v) => stack.push(fb.const_int64(*v)),
        Operand::Double(v) => stack.push(fb.const_float(*v)),
        Operand::Float(v) => stack.push(fb.const_float(*v as f64)),
        Operand::Bool(v) => stack.push(fb.const_bool(*v)), // Push.Bool: valid per spec, not emitted by real GML compilers
        Operand::StringIndex(idx) => {
            let s = ctx.string_table.get(*idx as usize).ok_or_else(|| {
                format!(
                    "string index {} out of range (table size={})",
                    idx,
                    ctx.string_table.len()
                )
            })?;
            stack.push(fb.const_string(s));
        }
        Operand::Variable { var_ref, instance } => {
            translate_push_variable(
                inst,
                rest,
                fb,
                stack,
                locals,
                ctx,
                var_ref,
                *instance,
                compound_2d_pending,
                global_arg_count,
                preceded_by_dup,
                rt_val,
            )?;
        }
        _ => {
            return Err(format!(
                "{:#x}: unexpected Push operand {:?}",
                inst.offset, inst.operand
            ));
        }
    }
    Ok(())
}

/// Translate a Push with Variable operand (load from variable).
#[allow(clippy::too_many_arguments)]
pub(super) fn translate_push_variable(
    inst: &Instruction,
    rest: &[Instruction],
    fb: &mut FunctionBuilder,
    stack: &mut Vec<ValueId>,
    locals: &mut HashMap<String, ValueId>,
    ctx: &TranslateCtx,
    var_ref: &datawin::bytecode::types::VariableRef,
    instance: i16,
    compound_2d_pending: &mut bool,
    global_arg_count: u16,
    preceded_by_dup: bool,
    rt_val: ValueId,
) -> Result<(), String> {
    let var_name = resolve_variable_name(inst, ctx)?;

    // Handle stacktop-via-ref_type (ref_type == 0x80 with instance >= 0).
    // The target instance is on the stack (pushed before this instruction).
    // In GMS2.3+, Push Int32(-9) followed by a stacktop variable access is
    // the "self" pattern — resolve to the self parameter directly.
    if is_stacktop_ref(var_ref, instance) {
        let raw_target = pop(stack, inst)?;
        // the self parameter, only when has_self.
        let (target, self_param) = resolve_stacktop_target(fb, ctx, raw_target);
        if self_param == Some(target) {
            let ty = fb.fresh_var();
            let val = fb.get_field(target, &var_name, ty);
            stack.push(val);
        } else if let Some(obj_idx) = fb.try_resolve_const(target).and_then(|c| const_as_i64(&c)) {
            // Constant integer target = object index pushed before stacktop access.
            // Resolve to getOn(objName, field) for clean class-based access.
            if obj_idx >= 0 {
                let obj_id = if let Some(name) = ctx.obj_names.get(obj_idx as usize) {
                    fb.const_string(name)
                } else {
                    const_instance_id(fb, obj_idx, inst)?
                };
                let name_val = fb.const_string(&var_name);
                let ty = fb.fresh_var();
                let val = fb
                    .try_call_named("GameMaker.Instance.getOn", &[rt_val, obj_id, name_val], ty)
                    .map_err(|e| e.to_string())?;
                stack.push(val);
            } else {
                let name_val = fb.const_string(&var_name);
                let ty = fb.fresh_var();
                let val = fb
                    .try_call_named(
                        "GameMaker.Instance.getField",
                        &[rt_val, target, name_val],
                        ty,
                    )
                    .map_err(|e| e.to_string())?;
                stack.push(val);
            }
        } else {
            let name_val = fb.const_string(&var_name);
            let ty = fb.fresh_var();
            let val = fb
                .try_call_named(
                    "GameMaker.Instance.getField",
                    &[rt_val, target, name_val],
                    ty,
                )
                .map_err(|e| e.to_string())?;
            stack.push(val);
        }
        return Ok(());
    }

    // Handle cross-object 2D array READ (ref_type != 0, ref_type != 0x80,
    // instance >= 0, and the next array-index signal is `pushaf`).
    // E.g. `AceDoll.charSelect[selected]` where the result is then indexed
    // at `[8]` via `pushaf`.  The GML VM pushes dim2 and dim1 before the
    // VARI Push; we consume them here and include dim1 in the getOn call
    // so the result is `charSelect[selected]` (a 1-D slice) ready for the
    // outer pushaf to pick element [8].
    // In a WRITE context (popaf follows) dim1 must remain on the stack for
    // popaf to use as the array index, so we fall through to the normal
    // cross-object dispatch below.
    if is_cross_obj_2d_read(var_ref, instance, rest) {
        let dim1 = pop(stack, inst)?; // first-dimension index (top of stack)
        let _dim2 = pop(stack, inst)?; // orphan dim2 (not used for 1-D slice)
        let is_scalar = fb.try_get_const(dim1).and_then(const_as_i64) == Some(-1);
        let obj_id = if let Some(name) = ctx.obj_names.get(instance as usize) {
            fb.const_string(name)
        } else {
            const_instance_id(fb, instance as i64, inst)?
        };
        let name_val = fb.const_string(&var_name);
        let args: Vec<ValueId> = if is_scalar {
            vec![rt_val, obj_id, name_val]
        } else {
            vec![rt_val, obj_id, name_val, dim1]
        };
        let ty = fb.fresh_var();
        let val = fb
            .try_call_named("GameMaker.Instance.getOn", &args, ty)
            .map_err(|e| e.to_string())?;
        stack.push(val);
        return Ok(());
    }

    // Handle 2D array access (ref_type == 0 with non-negative instance).
    // The instruction pops 2 indices from the stack (dim1, dim2).
    if is_2d_array_access(var_ref, instance) {
        // Stack layout: [dim2, dim1] with dim1 on top.
        // dim1 is the first-dimension array index.
        // dim2 encodes the scope (GMS1 two-argument array encoding):
        //   dim2 == -1  → 1D access (no second dimension, scalar element)
        //   dim2 >= 0   → cross-object access: dim2 is the OBJT index of the
        //                 target object (e.g., obj_stats.advantages[0] pushes
        //                 dim2=3 for Stats's OBJT index, then dim1=0)
        //   dim2 >= 0 and is_scalar(dim1) → cross-object scalar field access
        //               (analogous to obj.field with no array index)
        //
        // Note: `instance` in the Push.v instruction is always 0 for this
        // ref_type and is NOT the object type — dim2 carries the scope.
        let dim1 = pop(stack, inst)?;
        let dim2 = pop(stack, inst)?;
        // A normal Dup immediately before this VARI-read signals a compound
        // assignment pattern (e.g. `arr[i,j] += x`):
        //   push dim2, push dim1, Dup, VARI-read (← here), arithmetic, VARI-write
        // The Dup left original indices below the copies we just popped.
        // The subsequent Pop must use reversed order: new_value=top, dim1, dim2.
        // Only applies to ref_type==0 (self-context 2D arrays) — GMS2.3+ cross-object
        // accesses (ref_type=0x10, 0x90, etc.) use Dup(swap)+popaf instead and must
        // never set this flag.
        if var_ref.ref_type == 0 && preceded_by_dup {
            *compound_2d_pending = true;
        }
        if var_name == "argument" {
            // argument[N] → function parameter (or captured argument in a with-body).
            if let Some(idx) = fb.try_get_const(dim1).and_then(const_as_i64) {
                let n = idx as usize;
                if let Some(&slot) = locals.get(&format!("_argument{n}")) {
                    // Inside a with-body: argument was captured as a local slot.
                    let ty = fb.fresh_var();
                    stack.push(fb.load(slot, ty));
                } else {
                    let param = ctx.argument_param(fb, n).ok_or_else(|| {
                        format!(
                            "{:#x}: read of argument[{n}], which the function does not declare",
                            inst.offset
                        )
                    })?;
                    stack.push(param);
                }
            } else {
                // Unknown index: the function has a rest param, so index into it:
                // `argument[expr]` → `args[expr]`.
                let &rest_id = locals.get("_args").ok_or_else(|| {
                    format!(
                        "{:#x}: argument[expr] in code that has no rest parameter (e.g. inside a with-body)",
                        inst.offset
                    )
                })?;
                let ty = fb.fresh_var();
                let val = fb.get_index(rest_id, dim1, ty);
                stack.push(val);
            }
        } else if var_ref.ref_type == 0 {
            // In GMS1, dim2 encodes the scope for ref_type==0 array accesses:
            //   dim2 < 0  → self-array access (dim2 == -1 for 1D arrays)
            //   dim2 >= 0 → cross-object access; dim2 is the OBJT index of the
            //               target object
            let dim2_scope = fb.try_get_const(dim2).cloned();
            let is_self_scope = dim2_scope
                .as_ref()
                .and_then(const_as_i64)
                .is_some_and(|n| n < 0);
            let is_scalar = fb.try_get_const(dim1).and_then(const_as_i64) == Some(-1);
            if is_self_scope {
                // Self-array read: check locals first (GML resolves locals
                // before instance fields).
                if let Some(&slot) = locals.get(&var_name) {
                    if is_scalar {
                        let ty = fb.fresh_var();
                        stack.push(fb.load(slot, ty));
                    } else {
                        let ty = fb.fresh_var();
                        let arr = fb.load(slot, ty);
                        let ty = fb.fresh_var();
                        let indexed = fb.get_index(arr, dim1, ty);
                        stack.push(indexed);
                    }
                } else if ctx.has_self {
                    let self_param = ctx.self_param(fb);
                    if is_scalar {
                        let ty = fb.fresh_var();
                        let field_val = fb.get_field(self_param, &var_name, ty);
                        stack.push(field_val);
                    } else {
                        let ty = fb.fresh_var();
                        let field_val = fb.get_field(self_param, &var_name, ty);
                        let ty = fb.fresh_var();
                        let indexed = fb.get_index(field_val, dim1, ty);
                        stack.push(indexed);
                    }
                } else {
                    return Err(format!(
                        "{:#x}: read of self.{var_name} in code that has no self",
                        inst.offset
                    ));
                }
            } else if let Some(obj_idx) = dim2_scope.as_ref().and_then(const_as_i64) {
                // Cross-object: dim2 is the OBJT index of the target object.
                let obj_id = if let Some(name) = ctx.obj_names.get(obj_idx as usize) {
                    fb.const_string(name)
                } else {
                    const_instance_id(fb, obj_idx, inst)?
                };
                let name_val = fb.const_string(&var_name);
                let args: Vec<ValueId> = if is_scalar {
                    vec![rt_val, obj_id, name_val]
                } else {
                    vec![rt_val, obj_id, name_val, dim1]
                };
                let ty = fb.fresh_var();
                let val = fb
                    .try_call_named("GameMaker.Instance.getOn", &args, ty)
                    .map_err(|e| e.to_string())?;
                stack.push(val);
            } else {
                // Unknown dim2: emit a runtime getOn with the dim2 value as the object.
                let name_val = fb.const_string(&var_name);
                let args: Vec<ValueId> = if is_scalar {
                    vec![rt_val, dim2, name_val]
                } else {
                    vec![rt_val, dim2, name_val, dim1]
                };
                let ty = fb.fresh_var();
                let val = fb
                    .try_call_named("GameMaker.Instance.getOn", &args, ty)
                    .map_err(|e| e.to_string())?;
                stack.push(val);
            }
        } else {
            // Cross-object indexed access (ref_type != 0, or script context):
            // the instance field identifies the actual target object.
            // E.g. `AceDoll.charSelect[selected]` uses ref_type=0x10 with
            // instance=AceDoll and dim1=selected pushed on the stack.
            let is_scalar = fb.try_get_const(dim1).and_then(const_as_i64) == Some(-1);
            let obj_id = if let Some(name) = ctx.obj_names.get(instance as usize) {
                fb.const_string(name)
            } else {
                const_instance_id(fb, instance as i64, inst)?
            };
            let name_val = fb.const_string(&var_name);
            let args: Vec<ValueId> = if is_scalar {
                vec![rt_val, obj_id, name_val]
            } else {
                vec![rt_val, obj_id, name_val, dim1]
            };
            let ty = fb.fresh_var();
            let val = fb
                .try_call_named("GameMaker.Instance.getOn", &args, ty)
                .map_err(|e| e.to_string())?;
            stack.push(val);
        }
        return Ok(());
    }

    // The GameMaker compiler sometimes uses the owning object's index (or a
    // parent's index) as the instance type for self-references instead of -1
    // (Own). Normalize here.
    //
    // Exception: inside a with-body closure, the self parameter is the iteration target
    // (_self), NOT the outer object. A cross-object access to the outer object
    // (instance == outer_obj_idx) must NOT be normalized to Own here — it
    // belongs to the outer instance and should go through the setOn/getOn path.
    let instance = if instance >= 0
        && ctx.has_self
        && !ctx.is_with_body
        && (ctx.self_object_index == Some(instance as usize)
            || ctx.ancestor_indices.contains(&(instance as usize)))
    {
        -1 // Treat as Own (self)
    } else {
        instance
    };

    // `argument_count` is the number of arguments passed to the current script
    // call. A script that reads it takes a rest parameter (stored as "_args" in
    // locals), so it is `args.length`.
    if var_name == "argument_count"
        && matches!(
            InstanceType::from_i16(instance),
            Some(
                InstanceType::Own
                    | InstanceType::Builtin
                    | InstanceType::Global
                    | InstanceType::Static
            )
        )
    {
        let &rest_id = locals.get("_args").ok_or_else(|| {
            format!(
                "{:#x}: argument_count is read in code that has no rest parameter (e.g. inside a with-body)",
                inst.offset
            )
        })?;
        let ty = fb.fresh_var();
        let val = fb.get_field(rest_id, "length", ty);
        stack.push(val);
        return Ok(());
    }

    match InstanceType::from_i16(instance) {
        Some(InstanceType::Local) => {
            // Local variable: load from alloc slot.
            if let Some(&slot) = locals.get(&var_name) {
                let ty = fb.fresh_var();
                let val = fb.load(slot, ty);
                stack.push(val);
            } else {
                // Fallback: create an on-the-fly alloc and register it for reuse.
                let ty = fb.fresh_var();
                let slot = fb.alloc(ty);
                fb.name_value(slot, var_name.clone());
                locals.insert(var_name, slot);
                let ty = fb.fresh_var();
                let val = fb.load(slot, ty);
                stack.push(val);
            }
        }
        Some(InstanceType::Own) | Some(InstanceType::Builtin) => {
            if let Some(arg_idx) = parse_argument_index(&var_name) {
                // Implicit argument variable → function parameter (or captured slot).
                if let Some(&slot) = locals.get(&format!("_argument{arg_idx}")) {
                    let ty = fb.fresh_var();
                    stack.push(fb.load(slot, ty));
                } else {
                    let param = ctx.argument_param(fb, arg_idx).ok_or_else(|| {
                        format!(
                            "{:#x}: read of argument{arg_idx}, which the function does not declare",
                            inst.offset
                        )
                    })?;
                    stack.push(param);
                }
            } else if is_pointer_constant(&var_name) {
                return Err(format!(
                    "{:#x}: the pointer constant {var_name} is not translated (the IR has no pointer type)",
                    inst.offset
                ));
            } else if let Some(constant) = gml_builtin_constant(&var_name) {
                let val = match constant {
                    Constant::Null => fb.const_null(),
                    Constant::Bool(b) => fb.const_bool(b),
                    Constant::Int(n) => fb.const_int(n),
                    Constant::Int64(n) => fb.const_int64(n),
                    Constant::UInt(n) => fb.const_uint(n),
                    Constant::Float(f) => fb.const_float(f),
                    Constant::String(s) => fb.const_string(s),
                };
                stack.push(val);
            } else if ctx.has_self {
                let self_val = if let Some(&slot) = locals.get("__with_self__") {
                    let ty = fb.fresh_var();
                    fb.load(slot, ty)
                } else {
                    ctx.self_param(fb)
                };
                let ty = fb.fresh_var();
                let val = fb.get_field(self_val, &var_name, ty);
                stack.push(val);
            } else {
                // Script context without self: variable is a global.
                let name_val = fb.const_string(&var_name);
                let ty = fb.fresh_var();
                let val = fb
                    .try_call_named("GameMaker.Global.get", &[rt_val, name_val], ty)
                    .map_err(|e| e.to_string())?;
                stack.push(val);
            }
        }
        Some(InstanceType::Global) => {
            // GMS2.3+: global.argumentN references are really this function's
            // formal parameters — the VM copies stack args into globals before
            // entry.  Rewrite to use the formal param directly.
            if global_arg_count > 0 {
                if let Some(arg_idx) = parse_argument_index(&var_name) {
                    let param = ctx.argument_param(fb, arg_idx).ok_or_else(|| {
                        format!(
                            "{:#x}: read of argument{arg_idx}, which the function does not declare",
                            inst.offset
                        )
                    })?;
                    stack.push(param);
                    return Ok(());
                }
            }
            let name_val = fb.const_string(&var_name);
            let ty = fb.fresh_var();
            let val = fb
                .try_call_named("GameMaker.Global.get", &[rt_val, name_val], ty)
                .map_err(|e| e.to_string())?;
            stack.push(val);
        }
        Some(InstanceType::Other) => {
            if ctx.has_other {
                let other_param = ctx.other_param(fb);
                let ty = fb.fresh_var();
                let val = fb.get_field(other_param, &var_name, ty);
                stack.push(val);
            } else if let Some(&slot) = locals.get("__with_other__") {
                let obj_ty = fb.fresh_var();
                let other_val = fb.load(slot, obj_ty);
                let ty = fb.fresh_var();
                let val = fb.get_field(other_val, &var_name, ty);
                stack.push(val);
            } else {
                let name_val = fb.const_string(&var_name);
                let ty = fb.fresh_var();
                let val = fb
                    .try_call_named("GameMaker.Instance.getOther", &[rt_val, name_val], ty)
                    .map_err(|e| e.to_string())?;
                stack.push(val);
            }
        }
        Some(InstanceType::All) => {
            let name_val = fb.const_string(&var_name);
            let ty = fb.fresh_var();
            let val = fb
                .try_call_named("GameMaker.Instance.getAll", &[rt_val, name_val], ty)
                .map_err(|e| e.to_string())?;
            stack.push(val);
        }
        Some(InstanceType::Stacktop) => {
            let raw_target = pop(stack, inst)?;
            // In GMS2.3+ struct methods, `Push Int32(-9)` followed by a Stacktop
            // variable access is the "push current struct self" pattern.
            // Resolve to self parameter instead of emitting the literal -9.
            // the self parameter, only when has_self.
            let (target, self_param) = resolve_stacktop_target(fb, ctx, raw_target);
            if var_name == "argument" {
                // argument[N] → function parameter access
                if let Some(idx) = fb.try_get_const(target).and_then(const_as_i64) {
                    let param = ctx.argument_param(fb, idx as usize).ok_or_else(|| {
                        format!(
                            "{:#x}: read of argument[{idx}], which the function does not declare",
                            inst.offset
                        )
                    })?;
                    stack.push(param);
                } else if let Some(&rest_id) = locals.get("_args") {
                    // Unknown index with rest param — `argument[expr]` → `args[expr]`.
                    let ty = fb.fresh_var();
                    let val = fb.get_index(rest_id, target, ty);
                    stack.push(val);
                } else {
                    return Err(format!(
                        "{:#x}: argument[expr] in code that has no rest parameter (e.g. inside a with-body)",
                        inst.offset
                    ));
                }
            } else if self_param == Some(target) {
                // Self-field read in struct method — use get_field for clean output.
                let ty = fb.fresh_var();
                let val = fb.get_field(target, &var_name, ty);
                stack.push(val);
            } else if let Some(obj_idx) =
                fb.try_resolve_const(target).and_then(|c| const_as_i64(&c))
            {
                if obj_idx >= 0 {
                    let obj_id = if let Some(name) = ctx.obj_names.get(obj_idx as usize) {
                        fb.const_string(name)
                    } else {
                        const_instance_id(fb, obj_idx, inst)?
                    };
                    let name_val = fb.const_string(&var_name);
                    let ty = fb.fresh_var();
                    let val = fb
                        .try_call_named("GameMaker.Instance.getOn", &[rt_val, obj_id, name_val], ty)
                        .map_err(|e| e.to_string())?;
                    stack.push(val);
                } else {
                    let name_val = fb.const_string(&var_name);
                    let ty = fb.fresh_var();
                    let val = fb
                        .try_call_named(
                            "GameMaker.Instance.getField",
                            &[rt_val, target, name_val],
                            ty,
                        )
                        .map_err(|e| e.to_string())?;
                    stack.push(val);
                }
            } else {
                let name_val = fb.const_string(&var_name);
                let ty = fb.fresh_var();
                let val = fb
                    .try_call_named(
                        "GameMaker.Instance.getField",
                        &[rt_val, target, name_val],
                        ty,
                    )
                    .map_err(|e| e.to_string())?;
                stack.push(val);
            }
        }
        Some(InstanceType::Arg) => {
            // Argument variable: map to function parameter (or captured slot).
            // variable_id is reference-chain data, not the argument index —
            // resolve the VARI entry through the chain and extract the actual
            // index from its name ("argument3" → 3).
            if let Some(arg_idx) = parse_argument_index(&var_name) {
                if let Some(&slot) = locals.get(&format!("_argument{arg_idx}")) {
                    let ty = fb.fresh_var();
                    stack.push(fb.load(slot, ty));
                } else {
                    let param = ctx.argument_param(fb, arg_idx).ok_or_else(|| {
                        format!(
                            "{:#x}: read of argument{arg_idx}, which the function does not declare",
                            inst.offset
                        )
                    })?;
                    stack.push(param);
                }
            } else if ctx.has_self {
                // Haxe-emitted `argument.field` read on a struct constructor's
                // class descriptor: route to self-field read.
                let self_param = ctx.self_param(fb);
                let ty = fb.fresh_var();
                let val = fb.get_field(self_param, &var_name, ty);
                stack.push(val);
            } else {
                let name_val = fb.const_string(&var_name);
                let ty = fb.fresh_var();
                let val = fb
                    .try_call_named("GameMaker.Global.get", &[rt_val, name_val], ty)
                    .map_err(|e| e.to_string())?;
                stack.push(val);
            }
        }
        _ => {
            // Positive value = specific object ID.
            if instance >= 0 {
                let obj_id = if let Some(name) = ctx.obj_names.get(instance as usize) {
                    fb.const_string(name)
                } else {
                    const_instance_id(fb, instance as i64, inst)?
                };
                let name_val = fb.const_string(&var_name);
                let ty = fb.fresh_var();
                let val = fb
                    .try_call_named("GameMaker.Instance.getOn", &[rt_val, obj_id, name_val], ty)
                    .map_err(|e| e.to_string())?;
                stack.push(val);
            } else {
                // GMS2.3+ Static (-15) or other unknown negative instance type.
                // Check for argumentN → formal param or captured slot rewrite.
                if let Some(arg_idx) = parse_argument_index(&var_name) {
                    // With-body: captured outer argument as _argumentN local.
                    let captured_key = format!("_argument{arg_idx}");
                    if let Some(&slot) = locals.get(&captured_key) {
                        let ty = fb.fresh_var();
                        stack.push(fb.load(slot, ty));
                        return Ok(());
                    }
                    // Direct function: rewrite to formal param.
                    if global_arg_count > 0 {
                        let param = ctx.argument_param(fb, arg_idx).ok_or_else(|| {
                            format!(
                                "{:#x}: read of argument{arg_idx}, which the function does not declare",
                                inst.offset
                            )
                        })?;
                        stack.push(param);
                        return Ok(());
                    }
                }
                return Err(format!(
                    "{:#x}: read of {var_name} with instance type {instance} is not translated",
                    inst.offset
                ));
            }
        }
    }
    Ok(())
}

/// Builtin variables the manual states are single precision floating point
/// values (each variable's page gives its type as "Real (single precision
/// floating point value)", including the physics variables and the builtin
/// globals `score`, `lives` and `health`).
///
/// The IR has no float32 rounding, so a write to one would store the double
/// the program computed instead of its single precision rounding (Law 3). A
/// read is not affected: a single precision value is exactly representable as
/// the f64 the read yields, so `Float(64)` is a true type for it.
pub(super) const SINGLE_PRECISION_BUILTINS: &[&str] = &[
    "x",
    "y",
    "xprevious",
    "yprevious",
    "xstart",
    "ystart",
    "speed",
    "hspeed",
    "vspeed",
    "direction",
    "friction",
    "gravity",
    "gravity_direction",
    "depth",
    "image_index",
    "image_number",
    "image_speed",
    "image_xscale",
    "image_yscale",
    "timeline_position",
    "timeline_speed",
    "score",
    "lives",
    "health",
    "phy_com_x",
    "phy_com_y",
    "phy_linear_velocity_x",
    "phy_linear_velocity_y",
    "phy_angular_velocity",
    "phy_mass",
    "phy_inertia",
    "phy_position_x",
    "phy_position_y",
    "phy_position_xprevious",
    "phy_position_yprevious",
    "phy_speed",
    "phy_speed_x",
    "phy_speed_y",
    "phy_rotation",
    "phy_linear_damping",
    "phy_angular_damping",
    "phy_collision_x",
    "phy_collision_y",
    "phy_col_normal_y",
];

/// Translate a Pop instruction (store to variable).
#[allow(clippy::too_many_arguments)]
pub(super) fn translate_pop(
    inst: &Instruction,
    fb: &mut FunctionBuilder,
    stack: &mut Vec<ValueId>,
    locals: &mut HashMap<String, ValueId>,
    ctx: &TranslateCtx,
    compound_2d_pending: &mut bool,
    rt_val: ValueId,
) -> Result<(), String> {
    if let Operand::Variable { var_ref, instance } = &inst.operand {
        let var_name = resolve_variable_name(inst, ctx)?;

        // A local of the same name is not the builtin.
        let is_local = matches!(InstanceType::from_i16(*instance), Some(InstanceType::Local))
            || locals.contains_key(&var_name);
        if !is_local && SINGLE_PRECISION_BUILTINS.contains(&var_name.as_str()) {
            return Err(format!(
                "{:#x}: write to {var_name} (a single precision floating point builtin variable; the IR cannot express float32 rounding) is not translated",
                inst.offset
            ));
        }

        // Handle stacktop-via-ref_type (ref_type == 0x80 with instance >= 0).
        // The target instance is on the stack (top), value to store is below.
        // In GMS2.3+, Push Int32(-9) is the "self" sentinel — resolve to the
        // self parameter directly.
        if is_stacktop_ref(var_ref, *instance) {
            let raw_target = pop(stack, inst)?; // instance (top of stack)
            let value = pop(stack, inst)?; // value to store (below)
                                           // the self parameter, only when has_self.
            let (target, self_param) = resolve_stacktop_target(fb, ctx, raw_target);
            if self_param == Some(target) {
                fb.set_field(target, &var_name, value);
            } else if let Some(obj_idx) =
                fb.try_resolve_const(target).and_then(|c| const_as_i64(&c))
            {
                // Constant integer target = object index pushed before stacktop access.
                // Resolve to setOn(objName, field, value) for clean class-based access.

                if obj_idx >= 0 {
                    let obj_id = if let Some(name) = ctx.obj_names.get(obj_idx as usize) {
                        fb.const_string(name)
                    } else {
                        const_instance_id(fb, obj_idx, inst)?
                    };
                    let name_val = fb.const_string(&var_name);
                    fb.try_call_named(
                        "GameMaker.Instance.setOn",
                        &[rt_val, obj_id, name_val, value],
                        Type::Void,
                    )
                    .map_err(|e| e.to_string())?;
                } else {
                    let name_val = fb.const_string(&var_name);
                    fb.try_call_named(
                        "GameMaker.Instance.setField",
                        &[rt_val, target, name_val, value],
                        Type::Void,
                    )
                    .map_err(|e| e.to_string())?;
                }
            } else {
                let name_val = fb.const_string(&var_name);
                fb.try_call_named(
                    "GameMaker.Instance.setField",
                    &[rt_val, target, name_val, value],
                    Type::Void,
                )
                .map_err(|e| e.to_string())?;
            }
            return Ok(());
        }

        // Handle 2D array access (ref_type == 0 with non-negative instance).
        //
        // Simple assignment: stack is [value, dim2, dim1] with dim1 on top.
        // The value was pushed first, then the indices.
        //
        // Compound assignment (+=, -=, etc.): the compiler Dups the indices
        // before the VARI read, leaving originals below. After the read and
        // arithmetic, the stack becomes [dim2, dim1, new_value] with new_value
        // on top. The `compound_2d_pending` flag is set by translate_push_variable
        // when it detects the originals remaining after the 2D read.
        if is_2d_array_access(var_ref, *instance) {
            let (dim1, dim2, value) = if var_ref.ref_type == 0 && *compound_2d_pending {
                *compound_2d_pending = false;
                // Compound: new_value=top, dim1=next, dim2=bottom
                let value = pop(stack, inst)?;
                let dim1 = pop(stack, inst)?;
                let dim2 = pop(stack, inst)?;
                (dim1, dim2, value)
            } else {
                // Simple: dim1=top, dim2=next, value=bottom
                let dim1 = pop(stack, inst)?;
                let dim2 = pop(stack, inst)?;
                let value = pop(stack, inst)?;
                (dim1, dim2, value)
            };
            if var_name == "argument" {
                return Err(argument_write_error(inst, "argument[]"));
            } else if var_ref.ref_type == 0 {
                // In GMS1, dim2 encodes the scope for ref_type==0 array writes:
                //   dim2 < 0  → self-array write
                //   dim2 >= 0 → cross-object write; dim2 is the OBJT index of
                //               the target object
                let dim2_scope = fb.try_get_const(dim2).cloned();
                let is_self_scope = dim2_scope
                    .as_ref()
                    .and_then(const_as_i64)
                    .is_some_and(|n| n < 0);
                let is_scalar = fb.try_get_const(dim1).and_then(const_as_i64) == Some(-1);
                if is_self_scope {
                    // Self-array write: check locals first (GML resolves
                    // locals before instance fields).
                    if let Some(&slot) = locals.get(&var_name) {
                        if is_scalar {
                            fb.store(slot, value);
                        } else {
                            // Local array write: load the array from the local slot and
                            // write through it. JS arrays are reference-typed so no store-back needed.
                            let ty = fb.fresh_var();
                            let arr = fb.load(slot, ty);
                            fb.set_index(arr, dim1, value);
                        }
                    } else if ctx.has_self {
                        let self_param = ctx.self_param(fb);
                        if is_scalar {
                            fb.set_field(self_param, &var_name, value);
                        } else {
                            let ty = fb.fresh_var();
                            let field_val = fb.get_field(self_param, &var_name, ty);
                            fb.set_index(field_val, dim1, value);
                        }
                    } else {
                        // No self param (e.g. room creation code): use setField syscall.
                        let self_id = fb.const_int(-1);
                        let name_val = fb.const_string(&var_name);
                        let args: Vec<ValueId> = if is_scalar {
                            vec![rt_val, self_id, name_val, value]
                        } else {
                            vec![rt_val, self_id, name_val, dim1, value]
                        };
                        fb.try_call_named("GameMaker.Instance.setOn", &args, Type::Void)
                            .map_err(|e| e.to_string())?;
                    }
                } else if let Some(obj_idx) = dim2_scope.as_ref().and_then(const_as_i64) {
                    // Cross-object: dim2 is the OBJT index of the target object.
                    let obj_id = if let Some(name) = ctx.obj_names.get(obj_idx as usize) {
                        fb.const_string(name)
                    } else {
                        const_instance_id(fb, obj_idx, inst)?
                    };
                    let name_val = fb.const_string(&var_name);
                    let args: Vec<ValueId> = if is_scalar {
                        vec![rt_val, obj_id, name_val, value]
                    } else {
                        vec![rt_val, obj_id, name_val, dim1, value]
                    };
                    fb.try_call_named("GameMaker.Instance.setOn", &args, Type::Void)
                        .map_err(|e| e.to_string())?;
                } else {
                    // Unknown dim2: emit a runtime setOn with the dim2 value as the object.
                    let name_val = fb.const_string(&var_name);
                    let args: Vec<ValueId> = if is_scalar {
                        vec![rt_val, dim2, name_val, value]
                    } else {
                        vec![rt_val, dim2, name_val, dim1, value]
                    };
                    fb.try_call_named("GameMaker.Instance.setOn", &args, Type::Void)
                        .map_err(|e| e.to_string())?;
                }
            } else {
                // Cross-object indexed write (ref_type != 0, or script context):
                // instance identifies the actual target object.
                let is_scalar = fb.try_get_const(dim1).and_then(const_as_i64) == Some(-1);
                let obj_id = if let Some(name) = ctx.obj_names.get(*instance as usize) {
                    fb.const_string(name)
                } else {
                    const_instance_id(fb, *instance as i64, inst)?
                };
                let name_val = fb.const_string(&var_name);
                let args: Vec<ValueId> = if is_scalar {
                    vec![rt_val, obj_id, name_val, value]
                } else {
                    vec![rt_val, obj_id, name_val, dim1, value]
                };
                fb.try_call_named("GameMaker.Instance.setOn", &args, Type::Void)
                    .map_err(|e| e.to_string())?;
            }
            return Ok(());
        }

        // Non-2D-array Pop: single value on top of stack.
        let value = pop(stack, inst)?;

        // Normalize self-referencing instance types (see translate_push_variable).
        // Not applied inside with-body closures: the self parameter there is the iteration
        // target, not the outer object. Cross-object writes to the outer object
        // must go through setOn, not set_field(self parameter).
        let instance = if *instance >= 0
            && ctx.has_self
            && !ctx.is_with_body
            && (ctx.self_object_index == Some(*instance as usize)
                || ctx.ancestor_indices.contains(&(*instance as usize)))
        {
            -1
        } else {
            *instance
        };

        match InstanceType::from_i16(instance) {
            Some(InstanceType::Local) => {
                if let Some(&slot) = locals.get(&var_name) {
                    fb.store(slot, value);
                } else {
                    // Orphan local — create slot and register for reuse.
                    let ty = fb.fresh_var();
                    let slot = fb.alloc(ty);
                    fb.name_value(slot, var_name.clone());
                    locals.insert(var_name, slot);
                    fb.store(slot, value);
                }
            }
            Some(InstanceType::Own) | Some(InstanceType::Builtin) => {
                if parse_argument_index(&var_name).is_some() {
                    return Err(argument_write_error(inst, &var_name));
                } else if ctx.has_self {
                    let self_val = if let Some(&slot) = locals.get("__with_self__") {
                        let ty = fb.fresh_var();
                        fb.load(slot, ty)
                    } else {
                        ctx.self_param(fb)
                    };
                    fb.set_field(self_val, &var_name, value);
                } else {
                    let name_val = fb.const_string(&var_name);
                    fb.try_call_named(
                        "GameMaker.Global.set",
                        &[rt_val, name_val, value],
                        Type::Void,
                    )
                    .map_err(|e| e.to_string())?;
                }
            }
            Some(InstanceType::Arg) => {
                if parse_argument_index(&var_name).is_some() {
                    return Err(argument_write_error(inst, &var_name));
                } else if ctx.has_self {
                    // Haxe-emitted `argument.field = ...` write on a struct
                    // constructor's class descriptor: self-field write.
                    let self_param = ctx.self_param(fb);
                    fb.set_field(self_param, &var_name, value);
                } else {
                    let name_val = fb.const_string(&var_name);
                    fb.try_call_named(
                        "GameMaker.Global.set",
                        &[rt_val, name_val, value],
                        Type::Void,
                    )
                    .map_err(|e| e.to_string())?;
                }
            }
            Some(InstanceType::Global) => {
                // GMS2.3+: global.argumentN is this function's formal parameter.
                if parse_argument_index(&var_name).is_some() {
                    return Err(argument_write_error(inst, &var_name));
                }
                let name_val = fb.const_string(&var_name);
                fb.try_call_named(
                    "GameMaker.Global.set",
                    &[rt_val, name_val, value],
                    Type::Void,
                )
                .map_err(|e| e.to_string())?;
            }
            Some(InstanceType::Other) => {
                if ctx.has_other {
                    // +1 for _rt at param 0; then +1 if has_self.
                    let other_param = ctx.other_param(fb);
                    fb.set_field(other_param, &var_name, value);
                } else if let Some(&slot) = locals.get("__with_other__") {
                    let obj_ty = fb.fresh_var();
                    let other_val = fb.load(slot, obj_ty);
                    fb.set_field(other_val, &var_name, value);
                } else {
                    let name_val = fb.const_string(&var_name);
                    fb.try_call_named(
                        "GameMaker.Instance.setOther",
                        &[rt_val, name_val, value],
                        Type::Void,
                    )
                    .map_err(|e| e.to_string())?;
                }
            }
            Some(InstanceType::All) => {
                let name_val = fb.const_string(&var_name);
                fb.try_call_named(
                    "GameMaker.Instance.setAll",
                    &[rt_val, name_val, value],
                    Type::Void,
                )
                .map_err(|e| e.to_string())?;
            }
            Some(InstanceType::Stacktop) => {
                let raw_target = pop(stack, inst)?;
                // In GMS2.3+ struct methods, -9 is the self-reference sentinel.
                // the self parameter, only when has_self.
                let (target, self_param) = resolve_stacktop_target(fb, ctx, raw_target);
                if var_name == "argument" {
                    return Err(argument_write_error(inst, "argument[]"));
                } else if self_param == Some(target) {
                    // Self-field write in struct method — use set_field for clean output.
                    fb.set_field(target, &var_name, value);
                } else if let Some(obj_idx) =
                    fb.try_resolve_const(target).and_then(|c| const_as_i64(&c))
                {
                    if obj_idx >= 0 {
                        let obj_id = if let Some(name) = ctx.obj_names.get(obj_idx as usize) {
                            fb.const_string(name)
                        } else {
                            const_instance_id(fb, obj_idx, inst)?
                        };
                        let name_val = fb.const_string(&var_name);
                        fb.try_call_named(
                            "GameMaker.Instance.setOn",
                            &[rt_val, obj_id, name_val, value],
                            Type::Void,
                        )
                        .map_err(|e| e.to_string())?;
                    } else {
                        let name_val = fb.const_string(&var_name);
                        fb.try_call_named(
                            "GameMaker.Instance.setField",
                            &[rt_val, target, name_val, value],
                            Type::Void,
                        )
                        .map_err(|e| e.to_string())?;
                    }
                } else {
                    let name_val = fb.const_string(&var_name);
                    fb.try_call_named(
                        "GameMaker.Instance.setField",
                        &[rt_val, target, name_val, value],
                        Type::Void,
                    )
                    .map_err(|e| e.to_string())?;
                }
            }
            _ => {
                if instance >= 0 {
                    let obj_id = if let Some(name) = ctx.obj_names.get(instance as usize) {
                        fb.const_string(name)
                    } else {
                        const_instance_id(fb, instance as i64, inst)?
                    };
                    let name_val = fb.const_string(&var_name);
                    fb.try_call_named(
                        "GameMaker.Instance.setOn",
                        &[rt_val, obj_id, name_val, value],
                        Type::Void,
                    )
                    .map_err(|e| e.to_string())?;
                } else {
                    // GMS2.3+ Static (-15) or other unknown negative instance.
                    if parse_argument_index(&var_name).is_some() {
                        return Err(argument_write_error(inst, &var_name));
                    }
                    return Err(format!(
                        "{:#x}: write to {var_name} with instance type {instance} is not translated",
                        inst.offset
                    ));
                }
            }
        }
    } else {
        // Pop without variable destination: just discard.
        let _ = pop(stack, inst)?;
    }
    Ok(())
}

/// Error for a write to a function argument (`argumentN`, `argument[N]`).
///
/// An argument write replaces the value later reads of that argument must see,
/// in this function and in the closures of its `with`-blocks. The read paths
/// look an argument up as the formal parameter (or a closure-captured copy), so
/// a write cannot be made visible to them and is not translated.
fn argument_write_error(inst: &Instruction, name: &str) -> String {
    format!(
        "{:#x}: write to {name} (assignment to a function argument) is not translated",
        inst.offset
    )
}

/// Resolve the target instance of a stacktop variable access.
///
/// Returns the target and, when the code has a `self`, the `self` parameter
/// (param 1, after `_rt`). The GMS2.3+ sentinel `-9` as the pushed target means
/// the current struct `self`. Code without a `self` has no such parameter, so
/// none is looked up.
fn resolve_stacktop_target(
    fb: &mut FunctionBuilder,
    ctx: &TranslateCtx,
    raw_target: ValueId,
) -> (ValueId, Option<ValueId>) {
    if !ctx.has_self {
        return (raw_target, None);
    }
    let self_param = ctx.self_param(fb);
    let is_self_sentinel = fb
        .try_resolve_const(raw_target)
        .and_then(|c| const_as_i64(&c))
        == Some(-9);
    let target = if is_self_sentinel {
        self_param
    } else {
        raw_target
    };
    (target, Some(self_param))
}
