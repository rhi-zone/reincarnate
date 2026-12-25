use std::collections::{HashMap, HashSet};

use datawin::bytecode::decode::{Instruction, Operand};
use datawin::bytecode::opcode::Opcode;
use datawin::bytecode::types::InstanceType;
use reincarnate_core::ir::builder::FunctionBuilder;
use reincarnate_core::ir::func::{CaptureMode, Function, MethodKind, Visibility};
use reincarnate_core::ir::ty::{FunctionSig, Type};
use reincarnate_core::ir::value::ValueId;

use super::cfg::{find_block_starts, setup_blocks};
use super::operand_stack::{is_array_reference, is_stack_top_marker};
use super::{
    allocate_locals, argument_reference, resolve_variable_name, run_translation_loop,
    ArgumentReference, CodeUnit, TranslateCtx, Variables,
};

/// Map each PushEnv instruction index to its corresponding PopEnv index.
///
/// A PushEnv's branch operand is the offset of its matching PopEnv (the
/// compiler patches the PushEnv to branch to the PopEnv that loops back).
///
/// Stack-based nesting cannot be used because GML emits "early-exit" PopEnv
/// instructions (e.g. `return` inside a `with` body) that would be incorrectly
/// paired with an inner PushEnv, causing the wrong body slice to be extracted.
///
/// A PushEnv whose branch target is not a PopEnv in `instructions` (for example
/// a with-block whose PopEnv lies in a sibling code entry) cannot be translated
/// and is an error.
pub(super) fn find_with_ranges(
    instructions: &[Instruction],
) -> Result<HashMap<usize, usize>, String> {
    // Build offset → index map for this slice.
    let offset_to_idx: HashMap<usize, usize> = instructions
        .iter()
        .enumerate()
        .map(|(i, inst)| (inst.offset, i))
        .collect();

    let mut result = HashMap::new();

    for (i, inst) in instructions.iter().enumerate() {
        if inst.opcode != Opcode::PushEnv {
            continue;
        }
        let Operand::Branch(branch_offset) = inst.operand else {
            return Err(format!(
                "{:#x}: PushEnv without a branch operand",
                inst.offset
            ));
        };
        let branch_target = (inst.offset as i64 + branch_offset as i64) as usize;
        match offset_to_idx.get(&branch_target) {
            Some(&popenv_idx) if instructions[popenv_idx].opcode == Opcode::PopEnv => {
                result.insert(i, popenv_idx);
            }
            _ => {
                return Err(format!(
                    "{:#x}: PushEnv branches to {branch_target:#x}, which is not a PopEnv in this code entry (a with-block that spans code entries is not translated)",
                    inst.offset
                ));
            }
        }
    }

    Ok(result)
}

/// How a with-block whose target the bytecode determines is translated in the
/// enclosing function's CFG. Any other with-block becomes a closure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum InlinedWith {
    /// `with (self)`: the body runs once.
    SelfOnce,
    /// `with (all)`: a loop over every instance.
    All,
    /// `with (obj_name)` through an object reference: a loop over its instances.
    Class,
}

/// The with-blocks of `with_ranges` that are translated inline, by PushEnv index.
///
/// The target is read from the instruction that pushes it, looking through the
/// stack-top marker (`pushi.e -9`, see [`is_stack_top_marker`]). An instruction
/// after a block start may have been reached with another target on the stack,
/// so the search stops there.
pub(super) fn find_inlined_withs(
    instructions: &[Instruction],
    with_ranges: &HashMap<usize, usize>,
    ctx: &TranslateCtx<'_>,
) -> HashMap<usize, InlinedWith> {
    let entry_offset = instructions.first().map_or(0, |inst| inst.offset);
    let block_starts = find_block_starts(instructions, entry_offset);
    // The instruction before `idx` when only it leads to `idx`.
    let before = |idx: usize| {
        (idx > 0 && !block_starts.contains(&instructions[idx].offset)).then(|| idx - 1)
    };
    let target_of = |pushenv_idx: usize| {
        let idx = before(pushenv_idx)?;
        if is_stack_top_marker(&instructions[idx], ctx.bytecode_version) {
            before(idx)
        } else {
            Some(idx)
        }
    };
    with_ranges
        .iter()
        .filter_map(|(&pushenv_idx, &popenv_idx)| {
            let target = &instructions[target_of(pushenv_idx)?];
            let body = &instructions[pushenv_idx + 1..popenv_idx];
            let callee = ctx.function_name_at(target);
            let kind = match &target.operand {
                Operand::Int16(-3) | Operand::Int32(-3) | Operand::Int64(-3) => InlinedWith::All,
                Operand::Break {
                    signal: 0xFFF5,
                    extra: Some(reference),
                } if callee.is_none()
                    && (*reference as u32) >> 24 == 0
                    && ctx.asset_ref_names.contains_key(&(*reference as u32)) =>
                {
                    InlinedWith::Class
                }
                // In the body `other` is the enclosing `self`, which the inlined body
                // does not express.
                Operand::Call { argc: 0, .. }
                    if callee == Some("@@This@@") && !scan_body_uses_other(body, ctx) =>
                {
                    InlinedWith::SelfOnce
                }
                _ => return None,
            };
            Some((pushenv_idx, kind))
        })
        .collect()
}

/// Find the names of outer local variables accessed in a slice of instructions.
///
/// Used to determine which locals a with-body closure needs to capture.
/// `outer_locals` is the caller's live locals map at the time the `PushEnv`
/// instruction is processed — it contains both CodeLocals allocs and any
/// on-the-fly allocs created during translation up to that point.
pub(super) fn scan_body_local_names(
    body_insts: &[Instruction],
    ctx: &TranslateCtx<'_>,
    outer_locals: &HashMap<String, ValueId>,
) -> Result<Vec<String>, String> {
    let mut seen = HashSet::new();
    let mut names = Vec::new();
    for inst in body_insts {
        if let Operand::Variable { var_ref, instance } = &inst.operand {
            // The scope of an array reference is on the stack, so any one whose name
            // is a local's may be the local.
            if is_array_reference(var_ref)
                || InstanceType::from_i16(*instance) == Some(InstanceType::Local)
            {
                let name = resolve_variable_name(inst, ctx)?;
                // Only capture variables that actually have an alloc slot in the outer
                // function. This covers both CodeLocals-declared variables and on-the-fly
                // allocs created during translation (e.g. variables declared with `var` but
                // absent from CodeLocals in obfuscated games like Dead Estate).
                if outer_locals.contains_key(&name) && seen.insert(name.clone()) {
                    names.push(name);
                }
            }
        }
    }
    Ok(names)
}

/// Whether `body_insts` may use `other`: a variable reference with that instance
/// field, a push of its code (`pushi.e -2`, the instance operand of an array
/// reference) or a call to `@@Other@@`.
/// Used to decide whether to capture the outer self for `other.field` access.
pub(super) fn scan_body_uses_other(body_insts: &[Instruction], ctx: &TranslateCtx<'_>) -> bool {
    body_insts.iter().any(|inst| match &inst.operand {
        Operand::Variable { instance, .. } => {
            InstanceType::from_i16(*instance) == Some(InstanceType::Other)
        }
        Operand::Int16(code) => InstanceType::from_i16(*code) == Some(InstanceType::Other),
        Operand::Call { .. } => ctx.function_name_at(inst) == Some("@@Other@@"),
        _ => false,
    })
}

/// Find all `argument[N]` indices accessed in a with-body.
///
/// A with-body is compiled as a nested function; the outer function's arguments
/// are not visible as params inside it.  The caller uses this list to capture
/// each needed argument as an extra closure parameter (`_argument{N}`).
pub(super) fn scan_body_argument_indices(
    body_insts: &[Instruction],
    ctx: &TranslateCtx<'_>,
) -> Result<Vec<usize>, String> {
    let mut indices: Vec<usize> = Vec::new();
    for (i, inst) in body_insts.iter().enumerate() {
        if let Some(ArgumentReference::Index { index, .. }) =
            argument_reference(body_insts, i, inst, ctx)?
        {
            indices.push(index);
        }
    }
    indices.sort_unstable();
    indices.dedup();
    Ok(indices)
}

/// Context for translating a `with`-body closure.
///
/// Bundles the parameters needed by [`translate_with_body`] so the function
/// stays under Clippy's 7-argument limit.
pub(super) struct WithBodyCtx<'a> {
    pub body_insts: &'a [Instruction],
    pub inner_name: &'a str,
    pub ctx: &'a TranslateCtx<'a>,
    pub captured_names: &'a [String],
    /// The type of the `_other` capture (the enclosing `self`), when there is one.
    pub other_ty: Option<Type>,
    /// Whether the enclosing `self` is an object instance
    /// ([`TranslateCtx::self_is_object`]).
    pub other_is_object: bool,
    /// Class name of the `with`-target when the bytecode determines it.
    /// When set, the `_self` parameter and `inner_ctx.class_name` are typed accordingly.
    pub instance_class: Option<&'a str>,
    /// Whether the with-target is an object instance ([`TranslateCtx::self_is_object`]).
    pub self_is_object: bool,
    /// Bytecode offset of the with-block's loop-back PopEnv, which is where the
    /// body exits. A branch to it returns from the closure.
    pub exit_offset: usize,
}

pub(super) fn translate_with_body(
    wctx: &WithBodyCtx<'_>,
    extra_funcs: &mut Vec<Function>,
) -> Result<Function, String> {
    // When the with-target is a known OBJT or self-sentinel, `_self` is that class.
    // For any other target the source does not type `_self`.
    let instance_types = wctx.ctx.instance_types;
    let self_ty = wctx
        .instance_class
        .and_then(|n| instance_types.get(n).copied())
        .map_or_else(
            || wctx.ctx.type_vars.fresh_var(),
            |id| Type::Instance(id, vec![]),
        );
    let sig = FunctionSig {
        params: vec![self_ty], // _self
        return_ty: Type::Void,
        ..Default::default()
    };
    let mut fb = FunctionBuilder::new(wctx.inner_name, sig, Visibility::Public, wctx.ctx.type_vars);
    fb.set_registry(wctx.ctx.registry.clone());
    fb.name_value(fb.param(0), "_self".to_string());

    // Declare capture parameters (ByValue snapshots of outer locals).
    // ByRef would be more faithful to GML semantics (with-bodies are
    // inline code) but requires outer-scope `let` declarations that
    // Mem2Reg may have eliminated.  ByValue is safe for all cases.
    //
    // `_other` is a special capture: it holds the enclosing `self`.
    // Pre-allocate capture types before calling add_capture_params to avoid
    // double-borrowing fb inside the map closure.
    // captured_names[0] is always "_rt" (the runtime handle).
    // captured_names[1] is "_other" (the enclosing self) when other_ty is set.
    let capture_types: Vec<Type> = wctx
        .captured_names
        .iter()
        .map(|name| {
            if name == "_rt" {
                wctx.ctx.rt_ty.clone()
            } else if let (Some(ty), "_other") = (&wctx.other_ty, name.as_str()) {
                ty.clone()
            } else {
                fb.fresh_var()
            }
        })
        .collect();
    let capture_ids = if wctx.captured_names.is_empty() {
        vec![]
    } else {
        fb.add_capture_params(
            wctx.captured_names
                .iter()
                .zip(capture_types)
                .map(|(n, ty)| (n.clone(), ty, CaptureMode::ByValue))
                .collect(),
        )
    };

    // The first capture param is always _rt (prepended by the caller).
    // Use it as the rt_val for this closure's GameMaker.* intrinsic calls.
    if wctx.captured_names.first().map(String::as_str) != Some("_rt") {
        return Err(format!(
            "{}: with-body closure does not capture _rt",
            wctx.inner_name
        ));
    }
    let inner_rt_val = capture_ids[0];

    let inner_with_ranges = find_with_ranges(wctx.body_insts)?;
    // Nested with-blocks of a closure are closures themselves.
    let inlined_withs = HashMap::new();
    let entry_offset = wctx.body_insts.first().map_or(0, |inst| inst.offset);
    let blocks = setup_blocks(
        &mut fb,
        wctx.body_insts,
        &inner_with_ranges,
        &inlined_withs,
        entry_offset,
        wctx.ctx.bytecode_version,
    )?;

    let ctx = wctx.ctx;

    // Allocate outer local variable slots (reusing the outer ctx's local names).
    let mut locals = allocate_locals(&mut fb, ctx);

    // Allocate alloc slots for captured argument variables (_argument0, _argument1, …).
    // These are not GML locals so they aren't in ctx.local_names / allocate_locals.
    for name in wctx.captured_names {
        if name.starts_with("_argument") && !locals.contains_key(name) {
            let ty = fb.fresh_var();
            let slot = fb.alloc(ty);
            locals.insert(name.clone(), slot);
        }
    }

    // Pre-store captured values into their alloc slots so the body can read them.
    // When a local variable has no pre-allocated slot (e.g. no CodeLocals in
    // obfuscated GMS2.3+ games), create the alloc here. Without this, the body's
    // on-the-fly alloc would be disconnected from the capture parameter, causing
    // the captured value to be lost (reads would return the default 0.0/null).
    for (i, name) in wctx.captured_names.iter().enumerate() {
        let slot = if let Some(&s) = locals.get(name) {
            s
        } else {
            let ty = fb.fresh_var();
            let s = fb.alloc(ty);
            fb.name_value(s, name.clone());
            locals.insert(name.clone(), s);
            s
        };
        fb.store(slot, capture_ids[i]);
    }

    // Inner context: same VARI/FUNC tables but no declared args, class-typed self.
    let inner_ctx = TranslateCtx {
        has_self: true,
        has_other: wctx.other_ty.is_some(),
        self_is_object: wctx.self_is_object,
        other_is_object: wctx.other_is_object,
        arg_count: 0,
        // Use the class name from the with-target so field-type lookups work.
        class_name: wctx.instance_class,
        function_names: ctx.function_names,
        asset_ref_names: ctx.asset_ref_names,
        variables: ctx.variables,
        func_ref_map: ctx.func_ref_map,
        vari_ref_map: ctx.vari_ref_map,
        code_base: ctx.code_base,
        local_names: ctx.local_names,
        string_table: ctx.string_table,
        obj_names: ctx.obj_names,
        self_object_index: ctx.self_object_index,
        ancestor_indices: ctx.ancestor_indices.clone(),
        script_names: ctx.script_names,
        gms23_constructor_names: ctx.gms23_constructor_names,
        first_closure: ctx.first_closure,
        // With-body closures are not event handlers — they have their own return
        // type inferred from the body.
        is_event_handler: false,
        // This IS a with-body closure (the loop is managed by withInstances).
        is_with_body: true,
        bytecode_version: ctx.bytecode_version,
        platform: ctx.platform,
        classref_types: ctx.classref_types,
        instance_types: ctx.instance_types,
        gml_object_type_id: ctx.gml_object_type_id,
        registry: ctx.registry,
        declared_returns: ctx.declared_returns,
        type_vars: ctx.type_vars,
        user_func_names: ctx.user_func_names,
        rt_ty: ctx.rt_ty.clone(),
        stateful_runtime_names: ctx.stateful_runtime_names,
    };

    fb.switch_to_block(fb.entry_block());
    let terminated = run_translation_loop(
        &CodeUnit {
            instructions: wctx.body_insts,
            func_name: wctx.inner_name,
            blocks: &blocks,
            with_ranges: &inner_with_ranges,
            inlined_withs: &inlined_withs,
            global_arg_count: 0, // with-bodies don't have their own argument params
            rt_val: inner_rt_val,
            with_exit_offset: Some(wctx.exit_offset),
        },
        &mut fb,
        &mut Variables::new(locals),
        &inner_ctx,
        extra_funcs,
    )?;

    if !terminated {
        fb.ret(None);
    }

    let mut func = fb.build();
    func.method_kind = MethodKind::Closure;
    Ok(func)
}
