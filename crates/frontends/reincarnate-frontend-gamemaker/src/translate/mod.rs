use std::collections::{HashMap, HashSet};

use datawin::bytecode::decode::{self, Instruction, Operand};
use datawin::bytecode::opcode::Opcode;
use datawin::bytecode::types::{DataType, InstanceType, VariableRef};
use datawin::chunks::code::CodeRef;
use reincarnate_core::ir::block::BlockId;
use reincarnate_core::ir::builder::FunctionBuilder;
use reincarnate_core::ir::func::{FuncId, Function, Visibility};
use reincarnate_core::ir::inst::CmpKind;
use reincarnate_core::ir::ty::{FunctionSig, Type, TypeId, TypeVarAllocator};
use reincarnate_core::ir::value::{Constant, ValueId};

mod cfg;
mod constants;
#[cfg(test)]
mod function_results;
mod ops;
pub(crate) mod runner;
#[cfg(test)]
mod runner_results;
#[cfg(test)]
mod tests;
mod variable_access;
pub(crate) mod with_body;

use cfg::{get_branch_args, setup_blocks};
use ops::translate_instruction;
use with_body::{
    find_all_with_indices, find_classref_with_indices, find_self_with_indices, find_with_ranges,
    scan_body_argument_indices, scan_body_local_names, scan_body_uses_other, translate_with_body,
    WithBodyCtx,
};

/// Context for translating a single code entry.
pub struct TranslateCtx<'a> {
    /// FUNC function entries: entry_index → resolved name.
    pub function_names: &'a HashMap<u32, String>,
    /// GMS2.3+ pushref asset name map: (type_tag << 24) | asset_idx → raw GML name.
    /// Built from SPRT (type 1), SOND (type 2), BGND (type 3), SCPT (type 5),
    /// FONT (type 6), SHDR (type 8), ROOM (type 9).
    pub asset_ref_names: &'a HashMap<u32, String>,
    /// VARI variable entries: entry_index → (name, instance_type).
    pub variables: &'a [(String, i32)],
    /// FUNC reference-chain map: CODE position of an instruction → func entry index.
    pub func_ref_map: &'a HashMap<CodeRef, usize>,
    /// VARI reference-chain map: CODE position of an instruction → vari entry index.
    pub vari_ref_map: &'a HashMap<CodeRef, usize>,
    /// The CODE position where this code entry's bytecode begins.
    pub code_base: CodeRef,
    /// Pre-resolved local variable names: `(local_index, name)` pairs.
    /// Derived from `CodeLocals` by the caller before constructing `TranslateCtx`.
    /// Empty when no debug info is available.
    pub local_names: &'a [(u32, String)],
    /// Pre-resolved string table (STRG chunk), indexed by string id.
    /// Used for `Push StringIndex(idx)` instructions.
    pub string_table: &'a [String],
    /// Whether this is an instance method (has self param).
    pub has_self: bool,
    /// Whether this is a collision event (has other param).
    pub has_other: bool,
    /// Number of declared arguments.
    pub arg_count: u16,
    /// Object names indexed by object ID (for resolving numeric instance IDs).
    pub obj_names: &'a [String],
    /// Class name for event handlers (used to type the self parameter).
    pub class_name: Option<&'a str>,
    /// Object index of the owning object (for recognizing self-references).
    /// The GameMaker compiler often uses the object's own index as the instance
    /// type instead of -1 (Own). When `instance >= 0` and matches this index,
    /// the access should be treated as `self.field`, not a cross-object reference.
    pub self_object_index: Option<usize>,
    /// Object indices of all ancestors in the parent chain.
    /// When `instance >= 0` matches any ancestor, the access is also self (inherited field).
    pub ancestor_indices: HashSet<usize>,
    /// Set of clean script names (for injecting self at call sites).
    pub script_names: &'a HashSet<String>,
    /// True when this function is a GML event handler (create, step, draw, destroy,
    /// alarm, collision, etc.).  The GML runtime calls event handlers and discards
    /// the return value entirely, so the return type is `Type::Void`.  Script
    /// functions (free functions, constructors) may have real return values and
    /// must not have this set.
    pub is_event_handler: bool,
    /// True when translating a with-body closure (extracted from a PushEnv/PopEnv pair).
    /// The with-loop is managed by `withInstances`.
    pub is_with_body: bool,
    /// Bytecode version from GEN8. Used to guard version-specific behaviours
    /// (GMS2.3+ Break signals, Dup swap-mode encoding, etc.).
    pub bytecode_version: datawin::BytecodeVersion,
    /// The platform of the runner the input file belongs to, when the input
    /// says (see [`runner::Platform::of_source`]).
    pub platform: Option<runner::Platform>,
    /// Pre-interned ClassRef TypeIds: object name → TypeId.
    ///
    /// Used by the GMS2.3+ `Break -11` (pushref) instruction translator so it
    /// can emit `Type::ClassRef(TypeId)` without needing direct module access.
    /// Callers pre-populate this by calling `mb.intern_type_classref(name)` for
    /// each object name before translation begins.
    pub classref_types: &'a HashMap<String, TypeId>,
    /// Pre-interned Instance TypeIds: object name → TypeId.
    ///
    /// Used to type `self` parameters and `with`-body `_self` parameters as
    /// `Type::Instance(TypeId)` without needing direct module access.
    /// Callers pre-populate this by calling `mb.intern_type(name)` for each
    /// object name before translation begins.
    pub instance_types: &'a HashMap<String, TypeId>,
    /// Pre-resolved TypeId for `GMLObject` — the IR base class for all GML
    /// instances. Stored directly to avoid repeated string lookups and silent
    /// `None` failures when the key is missing.
    pub gml_object_type_id: TypeId,
    /// Name-to-FuncId registry for resolving named calls during translation.
    ///
    /// Installed on each `FunctionBuilder` before translation so that
    /// `call_named` and arithmetic helpers can resolve builtin names to `FuncId`s.
    /// Callers build this from `mb.runtime_registry()` plus any pre-registered
    /// user function stubs.  Tests may pass an empty map if no named calls appear.
    pub registry: &'a HashMap<String, FuncId>,
    /// Source of `InferVar` ids for the module the translated functions will be
    /// added to. Callers pass the module's own allocator, so every placeholder
    /// the translation creates is distinct from every other in that module.
    pub type_vars: &'a TypeVarAllocator,
    /// Set of user-defined function names (pre-registered stubs from FUNC chunk).
    ///
    /// All pre-registered user functions receive `_rt` as IR param 0 (Phase 1
    /// guarantee).  When a call site targets a name in this set, `rt_val` must
    /// be prepended as the first argument so the callee receives its runtime handle.
    pub user_func_names: &'a std::collections::HashSet<String>,
    /// The IR type for the `_rt: GameRuntime` explicit runtime handle parameter.
    /// Used as param 0 in every translated GML function signature.
    pub rt_ty: Type,
    /// Names of stateful runtime functions whose IR signatures begin with
    /// `_rt: GameRuntime`.  The call translator prepends `_rt_val` as the
    /// first argument when a `Call` instruction names one of these.
    pub stateful_runtime_names: &'a std::collections::HashSet<&'static str>,
    /// Clean (stripped) names of GMS2.3+ SCPT entries whose `code_id` has the
    /// constructor bit set (`code_id & 0x8000_0000 != 0`) — the compiler's own
    /// ground-truth signal for "this function was declared with the
    /// `constructor` keyword", independent of how or whether it is ever
    /// invoked with `new`. Built once, up front, from the full SCPT chunk
    /// (see `translate_scripts`'s pre-pass) so it is complete regardless of
    /// SCPT iteration order relative to call sites.
    ///
    /// Used to bound the `@@NewGMLObject@@` constructor-reference resolution
    /// (ops.rs) to genuine GMS2.3+ constructors: GameMaker also allows `new`
    /// on an ordinary, non-`constructor`-flagged script function (it runs the
    /// function body with `self` bound to a fresh struct), which is not
    /// translated. A name not in this set is an error.
    pub gms23_constructor_names: &'a HashSet<String>,
}

impl TranslateCtx<'_> {
    /// The CODE position of the instruction at byte offset `offset` of this entry's
    /// bytecode.
    pub(crate) fn code_ref(&self, offset: usize) -> CodeRef {
        crate::code_refs::code_ref_at(self.code_base, offset)
    }

    /// The entry-block parameter that holds `self`.
    ///
    /// This is the single definition of the translated parameter layout:
    ///
    /// - An ordinary function is `(_rt, self?, other?, argument0.., rest?)`.
    /// - A `with` body closure is `(_self)` followed by the captures
    ///   `(_rt, _other?, _argumentN..)`; `_self` is the iteration target, and
    ///   `_rt` is a capture, not parameter 0.
    ///
    /// Every read of `self`, `other` or an argument goes through this method,
    /// `other_param` or `argument_param`, never a literal index.
    ///
    /// # Panics
    /// Panics if the code has no `self` (`has_self` is false).
    pub(super) fn self_param(&self, fb: &FunctionBuilder) -> ValueId {
        assert!(self.has_self, "self_param: this code has no self");
        fb.param(if self.is_with_body { 0 } else { 1 })
    }

    /// The entry-block parameter that holds `other`. See [`Self::self_param`].
    ///
    /// # Panics
    /// Panics if the code has no `other` (`has_other` is false).
    pub(super) fn other_param(&self, fb: &FunctionBuilder) -> ValueId {
        assert!(self.has_other, "other_param: this code has no other");
        // Ordinary: after `_rt` and `self?`. With body: the capture after `_rt`,
        // which follows the single `_self` parameter.
        let idx = if self.is_with_body {
            2
        } else {
            1 + usize::from(self.has_self)
        };
        fb.param(idx)
    }

    /// The entry-block parameter holding `argumentN`, or `None` when this code
    /// has no such parameter. A `with` body has no argument parameters: the
    /// arguments it reads are captured into `_argumentN` local slots.
    pub(super) fn argument_param(&self, fb: &FunctionBuilder, n: usize) -> Option<ValueId> {
        if self.is_with_body {
            return None;
        }
        let idx = 1 + usize::from(self.has_self) + usize::from(self.has_other) + n;
        (idx < fb.param_count()).then(|| fb.param(idx))
    }
}

/// Translate a single code entry's bytecode into an IR Function.
///
/// Returns `(main_func, extra_funcs)` where `extra_funcs` are closure
/// functions extracted from `with`-block bodies (one per PushEnv/PopEnv pair).
pub fn translate_code_entry(
    bytecode: &[u8],
    func_name: &str,
    ctx: &TranslateCtx,
) -> Result<(Function, Vec<Function>), String> {
    let all_instructions = decode::decode(bytecode).map_err(|e| format!("{func_name}: {e}"))?;
    if all_instructions.is_empty() {
        let func = build_empty_function(func_name, ctx)?;
        return Ok((func, vec![]));
    }

    // Filter to only instructions reachable from the entry point.
    // In GMS2.3+ shared bytecode blobs, the decoded range may include
    // sibling functions' code beyond this function's Ret/Exit. Without
    // filtering, their branches create spurious block starts that cause
    // stack underflows.
    let instructions = cfg::filter_reachable(&all_instructions, bytecode.len())
        .map_err(|e| format!("{func_name}: {e}"))?;

    // Pre-detect with-block ranges so we can exclude their blocks from the outer CFG.
    let with_ranges = find_with_ranges(&instructions)?;
    let self_with_indices = find_self_with_indices(&instructions, &with_ranges);
    let all_with_indices = find_all_with_indices(&instructions, &with_ranges);

    // Pass 1 & 2: Create IR blocks, excluding with-body offsets.
    // Old-style scripts may use argumentN without declaring parameters —
    // scan for implicit argument references to determine true arg count.
    let scan = scan_implicit_args(&instructions, ctx)?;
    let effective_arg_count = ctx.arg_count.max(scan.count).max(scan.global_arg_count);
    // `argument[expr]` and `argument_count` index the whole argument list. The
    // rest parameter holds only the arguments after the formal parameters, so
    // with any formal parameter it is the wrong list.
    if scan.uses_dynamic_args && effective_arg_count > 0 {
        return Err(format!(
            "{func_name}: reads argument_count or argument[expr] in a function with {effective_arg_count} formal argument parameter(s); the variadic argument list does not include them"
        ));
    }
    let global_arg_count = scan.global_arg_count;
    let mut sig = build_signature_with_args(ctx, effective_arg_count);
    // Scripts that read `argument_count` or use `argument[dynamic_idx]` are truly
    // variadic — they accept any number of arguments at the call site, so they
    // take a rest parameter. The source does not type the elements.
    if scan.uses_dynamic_args {
        sig.params
            .push(Type::Array(Box::new(ctx.type_vars.fresh_var())));
        sig.defaults.push(None);
        sig.has_rest_param = true;
    }
    let mut fb = FunctionBuilder::new(func_name, sig, Visibility::Public, ctx.type_vars);
    fb.set_registry(ctx.registry.clone());

    // Param 0 is _rt: GameRuntime (prepended by build_signature_with_args).
    let rt_val = fb.param(0);
    fb.name_value(rt_val, "_rt".to_string());

    // Name remaining parameters (self, other, argument0..N, rest).
    // Start at index 1 because param 0 is _rt.
    let mut param_idx = 1;
    if ctx.has_self {
        fb.name_value(fb.param(param_idx), "self".to_string());
        param_idx += 1;
    }
    if ctx.has_other {
        fb.name_value(fb.param(param_idx), "other".to_string());
        param_idx += 1;
    }
    for i in 0..effective_arg_count {
        // For declared args, use debug names from code_locals.
        // For implicit args (argumentN pattern), always use argumentN —
        // code_locals indices can collide with unrelated locals.
        let name = if i < ctx.arg_count {
            arg_name(ctx, i).unwrap_or_else(|| format!("argument{i}"))
        } else {
            format!("argument{i}")
        };
        fb.name_value(fb.param(param_idx), name);
        param_idx += 1;
    }
    // If this is a variadic script, record the rest param ValueId in a special
    // locals entry so the translation loop can reference it when it encounters
    // `argument_count` reads or dynamic `argument[N]` accesses.
    let rest_param_id = if scan.uses_dynamic_args {
        let id = fb.param(param_idx);
        fb.name_value(id, "args".to_string());
        Some(id)
    } else {
        None
    };

    let classref_with_indices = find_classref_with_indices(&instructions, &with_ranges);

    let (block_map, block_params, block_entry_depths) = setup_blocks(
        &mut fb,
        &instructions,
        &with_ranges,
        &self_with_indices,
        0,
        ctx.function_names,
        ctx.code_base,
        ctx.func_ref_map,
        &all_with_indices,
        &classref_with_indices,
    )?;

    // Allocate locals.
    let mut locals = allocate_locals(&mut fb, ctx);
    // Stash the rest param (if any) in locals under the reserved key "_args" so
    // inner translation helpers can look it up without adding extra parameters.
    if let Some(rest_id) = rest_param_id {
        locals.insert("_args".to_string(), rest_id);
    }

    // Pass 3: Translate instructions.
    fb.switch_to_block(fb.entry_block());
    let mut extra_funcs = Vec::new();
    let terminated = run_translation_loop(
        &instructions,
        func_name,
        &mut fb,
        &block_map,
        &block_params,
        &block_entry_depths,
        &with_ranges,
        &self_with_indices,
        &all_with_indices,
        &classref_with_indices,
        &mut locals,
        ctx,
        &mut extra_funcs,
        global_arg_count,
        rt_val,
        None,
    )?;

    if !terminated {
        fb.ret(None);
    }

    Ok((fb.build(), extra_funcs))
}

// ---------------------------------------------------------------------------
// Signature and helpers
// ---------------------------------------------------------------------------

/// Build function signature from context.
fn build_signature(ctx: &TranslateCtx) -> FunctionSig {
    build_signature_with_args(ctx, ctx.arg_count)
}

fn build_signature_with_args(ctx: &TranslateCtx, arg_count: u16) -> FunctionSig {
    let mut params = Vec::new();
    let mut defaults = Vec::new();

    // Param 0: explicit _rt: GameRuntime handle for all GML-translated functions.
    params.push(ctx.rt_ty.clone());
    defaults.push(None);

    if ctx.has_self {
        // A class script's `self` is the declared class. An ownerless script has
        // no declared `self` type: the source does not type it, so it is untyped.
        let self_ty = ctx
            .class_name
            .and_then(|name| ctx.instance_types.get(name).copied())
            .map_or_else(
                || ctx.type_vars.fresh_var(),
                |id| Type::Instance(id, vec![]),
            );
        params.push(self_ty);
        defaults.push(None);
    }
    if ctx.has_other {
        // `other` is always a GML object instance (e.g. collision partner).
        let other_ty = Type::Instance(ctx.gml_object_type_id, vec![]);
        params.push(other_ty);
        defaults.push(None);
    }
    // GML scripts do not type their arguments or return value.
    for _ in 0..arg_count {
        params.push(ctx.type_vars.fresh_var());
        defaults.push(None);
    }
    // Event handlers are fire-and-forget: the GML runtime discards their return
    // value, so their return type is `Void`.
    let return_ty = if ctx.is_event_handler {
        Type::Void
    } else {
        ctx.type_vars.fresh_var()
    };
    FunctionSig {
        params,
        defaults,
        return_ty,
        ..Default::default()
    }
}

/// Parse `argumentN` variable names and return the index N, if any.
fn parse_argument_index(name: &str) -> Option<usize> {
    name.strip_prefix("argument")
        .and_then(|s| s.parse::<usize>().ok())
}

/// Result of scanning for implicit argument references in a GML script.
struct ImplicitArgScan {
    /// Number of implicit arguments detected via `argumentN` or `argument[K]` with
    /// a constant index (max index + 1), or 0 if none found.
    count: u16,
    /// True when the script uses dynamic argument access: reads `argument_count`
    /// (to determine how many args were passed at runtime) or reads `argument[N]`
    /// with a non-constant index. Such scripts take a rest parameter.
    uses_dynamic_args: bool,
    /// Number of arguments detected via `InstanceType::Global` references to
    /// `argumentN` variables.  In GMS2.3+, the VM copies call-stack arguments
    /// into `global.argument0`..`global.argumentN` before entering the function,
    /// so the bytecode reads/writes them as globals rather than using
    /// `InstanceType::Own`/`Builtin`.  When this is non-zero, the translation
    /// loop must rewrite `global.argumentN` accesses to use formal parameters
    /// instead of emitting `GameMaker.Global.get/set` calls.
    global_arg_count: u16,
}

/// Scan instructions for implicit `argument0`..`argumentN` references
/// (variables with Builtin/Own instance type whose name matches `argumentN`)
/// and `argument[N]` references (Stacktop instance type with name "argument"
/// preceded by a constant integer push).
///
/// Also detects dynamic argument access patterns (`argument_count` reads or
/// `argument[N]` with a non-constant index) which require a rest parameter.
fn scan_implicit_args(
    instructions: &[Instruction],
    ctx: &TranslateCtx,
) -> Result<ImplicitArgScan, String> {
    let mut max_idx: Option<usize> = None;
    let mut global_max_idx: Option<usize> = None;
    let mut uses_dynamic_args = false;
    for (i, inst) in instructions.iter().enumerate() {
        if let Operand::Variable { var_ref, instance } = &inst.operand {
            let it = InstanceType::from_i16(*instance);
            if matches!(it, Some(InstanceType::Own) | Some(InstanceType::Builtin)) {
                let name = resolve_variable_name(inst, ctx)?;
                if let Some(idx) = parse_argument_index(&name) {
                    max_idx = Some(max_idx.map_or(idx, |m: usize| m.max(idx)));
                } else if name == "argument_count" {
                    // Script reads how many arguments were passed — must be variadic.
                    uses_dynamic_args = true;
                }
            } else if matches!(it, Some(InstanceType::Global) | Some(InstanceType::Static)) {
                // GMS2.3+ pattern: arguments are passed via global/static variables.
                // The VM copies call-stack args into global.argument0..N before
                // entering the function.  Static (-15) is used in GMS2.3+ for
                // argument references within struct/constructor functions.
                // Detect these so we can rewrite them to formal parameters in
                // the translation loop.
                let name = resolve_variable_name(inst, ctx)?;
                if let Some(idx) = parse_argument_index(&name) {
                    global_max_idx = Some(global_max_idx.map_or(idx, |m: usize| m.max(idx)));
                } else if name == "argument_count" {
                    uses_dynamic_args = true;
                }
            } else if matches!(it, Some(InstanceType::Stacktop)) {
                let name = resolve_variable_name(inst, ctx)?;
                if name == "argument" {
                    if let Some(idx) = preceding_const_int(instructions, i) {
                        // argument[N] pattern (GMS2): preceding instruction pushes the index.
                        let idx = idx as usize;
                        max_idx = Some(max_idx.map_or(idx, |m: usize| m.max(idx)));
                    } else {
                        // Unknown index — script accesses argument[variable].
                        uses_dynamic_args = true;
                    }
                }
            } else if is_2d_array_access(var_ref, *instance) {
                let name = resolve_variable_name(inst, ctx)?;
                if name == "argument" {
                    // argument[N] pattern (GM:S): 2D array access, dim2 is the index.
                    // Pattern: pushi -1, pushi N, push/pop [obj].argument
                    // dim2 is 1 instruction back from this one.
                    if let Some(idx) = preceding_const_int(instructions, i) {
                        let idx = idx as usize;
                        max_idx = Some(max_idx.map_or(idx, |m: usize| m.max(idx)));
                    } else {
                        // Unknown index — script accesses argument[variable].
                        uses_dynamic_args = true;
                    }
                }
            }
        }
    }
    Ok(ImplicitArgScan {
        count: max_idx.map_or(0, |m| (m + 1) as u16),
        uses_dynamic_args,
        global_arg_count: global_max_idx.map_or(0, |m| (m + 1) as u16),
    })
}

/// Extract a constant integer from the instruction preceding `idx`, if any.
fn preceding_const_int(instructions: &[Instruction], idx: usize) -> Option<i64> {
    if idx == 0 {
        return None;
    }
    let prev = &instructions[idx - 1];
    match prev.operand {
        Operand::Int16(v) => Some(v as i64),
        Operand::Int32(v) => Some(v as i64),
        Operand::Int64(v) => Some(v),
        _ => None,
    }
}

/// Get a name for argument index `i`.
fn arg_name(ctx: &TranslateCtx, i: u16) -> Option<String> {
    ctx.local_names
        .iter()
        .find(|(idx, _)| *idx == i as u32)
        .map(|(_, name)| name.clone())
}

/// Allocate local variable slots in the entry block.
fn allocate_locals(fb: &mut FunctionBuilder, ctx: &TranslateCtx) -> HashMap<String, ValueId> {
    let mut locals = HashMap::new();
    for (_, name) in ctx.local_names {
        let ty = fb.fresh_var();
        let slot = fb.alloc(ty);
        fb.name_value(slot, name.clone());
        locals.insert(name.clone(), slot);
    }
    locals
}

/// Build an empty function with just a void return.
fn build_empty_function(name: &str, ctx: &TranslateCtx) -> Result<Function, String> {
    let sig = build_signature(ctx);
    let mut fb = FunctionBuilder::new(name, sig, Visibility::Public, ctx.type_vars);
    fb.set_registry(ctx.registry.clone());
    fb.ret(None);
    Ok(fb.build())
}

// ---------------------------------------------------------------------------
// Variable access helpers (shared across sub-modules)
// ---------------------------------------------------------------------------

/// Resolve a variable reference to its name using the VARI linked-list reference map.
///
/// The variable operand word is at `inst.offset + 4` within the code entry's bytecode.
/// We compute the absolute file address and look it up in the pre-built reference map.
///
/// A variable operand the VARI chunk does not resolve is a decoding error.
fn resolve_variable_name(inst: &Instruction, ctx: &TranslateCtx) -> Result<String, String> {
    // The chain names the instruction word; look it up by the instruction's position.
    ctx.vari_ref_map
        .get(&ctx.code_ref(inst.offset))
        .and_then(|&vari_idx| ctx.variables.get(vari_idx))
        .map(|(name, _)| name.clone())
        .ok_or_else(|| {
            format!(
                "{:#x}: {:?} variable operand does not resolve through the VARI chunk",
                inst.offset, inst.opcode
            )
        })
}

/// Map GML DataType to IR Type.
///
/// `Int32` maps to `Float(64)` because GML's single numeric type is Real
/// (Float64) at source level. The VM uses Int32 opcodes internally, but at
/// source semantics those values are all Reals.
///
/// A raw type tag that is not a GML data type is a decoding error.
fn datatype_to_ir_type(
    dt: DataType,
    inst: &Instruction,
    fb: &mut FunctionBuilder,
) -> Result<Type, String> {
    match dt {
        DataType::Double | DataType::Int32 | DataType::Int16 => Ok(Type::Float(64)),
        // The emitted code has no single-precision rounding.
        DataType::Float => Err(format!(
            "{:#x}: {:?} on a Float (single-precision) operand is not translated",
            inst.offset, inst.opcode
        )),
        DataType::Int64 => Ok(Type::Int(64)),
        DataType::Bool => Ok(Type::Bool),
        DataType::String => Ok(Type::String),
        DataType::Variable => Ok(fb.fresh_var()),
        DataType::Raw(tag) => Err(format!(
            "{:#x}: {:?} has unknown data type tag {tag:#x}",
            inst.offset, inst.opcode
        )),
    }
}

/// Check if a variable operand represents a 2D array access.
///
/// Two index values (dim1, dim2) are popped from the stack before the
/// variable is accessed. This applies whenever the instance field is a
/// non-negative object ID — which covers:
///
/// - `ref_type == 0x00`: self-context 2D array access (GMS1/GMS2). The
///   `instance` field is the VARI table's scope owner (NOT the actual
///   target); the real target is always `self` in an event handler.
///
/// Cross-object accesses (`ref_type == 0x10`, etc.) with `instance >= 0`
/// are handled separately via `is_cross_obj_2d_read`, which additionally
/// requires that the next array-index signal in the stream is `pushaf` (not
/// `popaf`).  For WRITE context (popaf follows), the VM leaves `dim1` on the
/// stack for `popaf` to consume directly — the VARI Push itself is a plain
/// non-consuming field load.
///
/// `ref_type == 0x80` (stacktop) is excluded because it pops a *target
/// instance* from the stack instead of indices.
/// `ref_type == 0xA0` (singleton/Builtin) always uses `instance < 0`, so
/// it is excluded by the `instance >= 0` check.
fn is_2d_array_access(var_ref: &VariableRef, instance: i16) -> bool {
    instance >= 0 && var_ref.ref_type == 0
}

/// Returns `true` when the next pushaf/popaf signal in the remaining
/// instruction stream is `pushaf` (0xFFFE), indicating a READ context.
/// Returns `false` for `popaf` (WRITE context), block boundaries, Dup
/// instructions, or if no array-index signal is found before the end of the
/// basic block.
///
/// Dup triggers an early return of `false` because the only context in which
/// a Dup appears between a cross-object VARI Push and a pushaf is a compound
/// assignment (e.g. `arr[i] += v`).  In that case the VARI Push should NOT
/// consume dim1/dim2 from the translation stack — the compound write path
/// needs those values for the popaf write-back.
fn lookahead_next_af_is_pushaf(rest: &[Instruction]) -> bool {
    for inst in rest {
        match inst.opcode {
            Opcode::B
            | Opcode::Bt
            | Opcode::Bf
            | Opcode::Ret
            | Opcode::Exit
            | Opcode::PushEnv
            | Opcode::PopEnv
            | Opcode::Dup => return false,
            Opcode::Break => {
                if let Operand::Break { signal, .. } = inst.operand {
                    match signal {
                        0xFFFE => return true,  // pushaf = READ
                        0xFFFD => return false, // popaf = WRITE
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    false
}

/// Returns `true` when a cross-object variable access (`ref_type != 0`,
/// `ref_type != 0x80`, `instance >= 0`) is used in a 2D array READ context,
/// i.e. the GML VM pushed `dim1` and `dim2` onto the stack before this VARI
/// Push and the next array-index signal is `pushaf`.
///
/// Example: `AceDoll.charSelect[selected]` (ref_type=0x10) where the result
/// is then indexed at `[8]` via `pushaf`.
///
/// In a WRITE context (popaf follows), `dim1` must be left on the stack for
/// `popaf` to consume, so this returns `false` and the VARI Push is treated
/// as a plain field load.
fn is_cross_obj_2d_read(var_ref: &VariableRef, instance: i16, rest: &[Instruction]) -> bool {
    instance >= 0
        && var_ref.ref_type != 0
        && var_ref.ref_type != 0x80
        && lookahead_next_af_is_pushaf(rest)
}

/// Check if a variable operand uses stacktop-via-ref_type encoding.
///
/// In older GameMaker bytecode (pre-GMS2), `ref_type == 0x80` with a
/// non-negative instance type indicates that the target instance is on the
/// operand stack, similar to the GMS2 Stacktop instance type (-9). The
/// `instance` field provides a type hint (which object type to expect) but
/// the actual instance ID is popped from the stack at runtime.
fn is_stacktop_ref(var_ref: &VariableRef, instance: i16) -> bool {
    instance >= 0 && var_ref.ref_type == 0x80
}

/// Check if the next instruction is a stacktop variable access via
/// `ref_type=0x80` only (not `InstanceType::Stacktop`).
///
/// Used by the cross-object sentinel skip in `translate_push_instruction`
/// where `InstanceType::Stacktop` needs a separate, more precise check
/// (@@Global@@ only) to avoid false positives on self-access.
pub(super) fn is_next_stacktop_ref_access(rest: &[Instruction]) -> bool {
    if let Some(next) = rest.first() {
        if matches!(next.opcode, Opcode::Push | Opcode::Pop) {
            if let Operand::Variable { var_ref, instance } = &next.operand {
                return is_stacktop_ref(var_ref, *instance);
            }
        }
    }
    false
}

/// Resolve a branch target offset to (target_offset, BlockId).
fn resolve_branch_target(
    inst: &Instruction,
    offset: i32,
    block_map: &HashMap<usize, BlockId>,
) -> Result<(usize, BlockId), String> {
    let target = (inst.offset as i64 + offset as i64) as usize;
    let block = block_map.get(&target).copied().ok_or_else(|| {
        format!(
            "unresolved branch target at offset {:#x} → {:#x}",
            inst.offset, target
        )
    })?;
    Ok((target, block))
}

/// Pop a value from the operand stack.
fn pop(stack: &mut Vec<ValueId>, inst: &Instruction) -> Result<ValueId, String> {
    stack
        .pop()
        .ok_or_else(|| format!("{:#x}: stack underflow on {:?}", inst.offset, inst.opcode))
}

/// Resolve the fall-through target to (target_offset, BlockId).
fn resolve_fallthrough(
    instructions: &[Instruction],
    inst_idx: usize,
    block_map: &HashMap<usize, BlockId>,
) -> Result<(usize, BlockId), String> {
    let next = instructions
        .get(inst_idx + 1)
        .ok_or_else(|| format!("no fall-through instruction after index {}", inst_idx))?;
    let block = block_map.get(&next.offset).copied().ok_or_else(|| {
        format!(
            "fall-through offset {:#x} is not a block start",
            next.offset
        )
    })?;
    Ok((next.offset, block))
}

// ---------------------------------------------------------------------------
// Core translation loop
// ---------------------------------------------------------------------------

/// Metadata for an active Phase C all-with while-loop.
struct WithAllLoopMeta {
    loop_header: BlockId,
    counter_slot: ValueId,
    has_other: bool,
    popenv_idx: usize,
}

/// Metadata for an active Phase B classref-with while-loop.
struct WithClassrefLoopMeta {
    loop_header: BlockId,
    counter_slot: ValueId,
    has_other: bool,
    popenv_idx: usize,
}

/// Core translation loop shared by [`translate_code_entry`] and [`translate_with_body`].
///
/// Handles the `skip_until` mechanism that skips over with-body instruction ranges
/// (they are extracted into separate closure functions instead of being translated
/// inline).  Returns `true` if the last block was terminated.
#[allow(clippy::too_many_arguments)]
fn run_translation_loop(
    instructions: &[Instruction],
    func_name: &str,
    fb: &mut FunctionBuilder,
    block_map: &HashMap<usize, BlockId>,
    block_params: &HashMap<usize, Vec<ValueId>>,
    block_entry_depths: &HashMap<usize, usize>,
    with_ranges: &HashMap<usize, usize>,
    self_with_indices: &HashSet<usize>,
    all_with_indices: &HashSet<usize>,
    classref_with_indices: &HashSet<usize>,
    locals: &mut HashMap<String, ValueId>,
    ctx: &TranslateCtx<'_>,
    extra_funcs: &mut Vec<Function>,
    global_arg_count: u16,
    rt_val: ValueId,
    with_exit_offset: Option<usize>,
) -> Result<bool, String> {
    // Loop-back PopEnv of every inlined self-with (`with (self)`): the body runs
    // once, so the PopEnv falls through to the code after the with-block.
    let self_with_popenvs: HashSet<usize> = with_ranges
        .iter()
        .filter(|(pushenv_idx, _)| self_with_indices.contains(pushenv_idx))
        .map(|(_, &popenv_idx)| popenv_idx)
        .collect();
    let mut stack: Vec<ValueId> = Vec::new();
    // Track GML type sizes (in 4-byte units) for each value on the stack.
    // Used by Dup to compute correct item count when items have different sizes
    // (e.g., Variable = 4 units vs Int16 = 1 unit).
    let mut gml_sizes: HashMap<ValueId, u8> = HashMap::new();
    let mut terminated = false;
    // Phase C: stack of active all-with while-loops (with(-3) inlined as loops).
    let mut with_all_loop_stack: Vec<WithAllLoopMeta> = Vec::new();
    // Phase B: stack of active classref-with while-loops (with(ClassName) inlined as loops).
    let mut with_classref_loop_stack: Vec<WithClassrefLoopMeta> = Vec::new();
    // Set to true when a 2D array VARI read leaves the original dim indices on
    // the stack (compound assignment Dup pattern). The subsequent Pop must use
    // reversed pop order: value on top, dim1 below, _dim2 at bottom.
    let mut compound_2d_pending = false;
    // Array INDEX captured by pushac (0xFFFC) for use by popaf (0xFFFD).
    // pushac saves the index so popaf can pop ARRAY and VALUE from the
    // stack independently, then write ARRAY[INDEX] = VALUE.
    let mut pushac_array: Option<ValueId> = None;
    // Set to true by Dup(swap) (DupExtra != 0 with dup_size > 0) which appears
    // immediately before popaf in compound array element writes (e.g. `arr[i] += x`).
    // In the compound pattern the stack order at popaf time is [..., ARRAY, INDEX, VALUE]
    // (ARRAY below INDEX), which is the REVERSE of the simple-write order
    // [..., INDEX, ARRAY, VALUE].  This flag tells popaf to pop INDEX before ARRAY.
    let mut compound_popaf_pending = false;
    // When Some(n), skip instructions with index < n (with-body instructions
    // that have been extracted into a closure).
    let mut skip_until: Option<usize> = None;
    // Track pushref OBJT values: ValueId → class name. Populated by translate_instruction
    // for signal 0xFFF5 with type_tag==0, consumed at PushEnv to type the with-body _self.
    let mut obj_ref_values: HashMap<ValueId, String> = HashMap::new();
    // Set when Call @@Global@@ pushes the global scope. The PushI -9 skip uses this
    // to also check InstanceType::Stacktop (not just ref_type=0x80).
    let mut global_scope_on_stack = false;

    for (inst_idx, inst) in instructions.iter().enumerate() {
        // Skip instructions that belong to a with-body extracted as a closure.
        if let Some(skip) = skip_until {
            if inst_idx < skip {
                continue;
            }
            skip_until = None;
        }

        // Check if this instruction starts a new block.
        if inst_idx > 0 {
            if let Some(&block) = block_map.get(&inst.offset) {
                // Emit fall-through branch if previous block wasn't terminated.
                if !terminated {
                    let depth = block_entry_depths.get(&inst.offset).copied().unwrap_or(0);
                    let args = get_branch_args(&stack, depth);
                    fb.br(block, &args).unwrap();
                }
                fb.switch_to_block(block);
                stack.clear();
                compound_2d_pending = false;
                pushac_array = None;
                compound_popaf_pending = false;
                if let Some(params) = block_params.get(&inst.offset) {
                    for &p in params {
                        // Block params are Variable-sized (16 bytes = 4 units).
                        gml_sizes.insert(p, 4);
                    }
                    stack.extend(params.iter().copied());
                }
                terminated = false;
            }
        }

        if terminated {
            continue;
        }

        // Special handling for PushEnv: extract the with-body as a closure.
        if inst.opcode == Opcode::PushEnv {
            if let Some(&popenv_idx) = with_ranges.get(&inst_idx) {
                let target_obj = pop(&mut stack, inst)?;

                // Self-with (-9 sentinel): inline body into outer CFG, no closure needed.
                if self_with_indices.contains(&inst_idx) {
                    let body_entry_inst = instructions.get(inst_idx + 1).ok_or_else(|| {
                        format!("{func_name}: PushEnv at {:#x} has empty body", inst.offset)
                    })?;
                    let body_entry_block =
                        *block_map.get(&body_entry_inst.offset).ok_or_else(|| {
                            format!(
                                "{func_name}: no block at self-with body entry {:#x}",
                                body_entry_inst.offset
                            )
                        })?;
                    let depth = block_entry_depths
                        .get(&body_entry_inst.offset)
                        .copied()
                        .unwrap_or(0);
                    let args = get_branch_args(&stack, depth);
                    fb.br(body_entry_block, &args).unwrap();
                    terminated = true;
                    continue;
                }

                // Phase C: all-with (-3 sentinel) — inline body as a while-loop.
                if all_with_indices.contains(&inst_idx) {
                    let body_entry_off = instructions[inst_idx + 1].offset;
                    let body_entry_block = *block_map.get(&body_entry_off).ok_or_else(|| {
                        format!("{func_name}: no block at all-with body entry {body_entry_off:#x}")
                    })?;
                    let loop_exit_off = instructions
                        .get(popenv_idx + 1)
                        .ok_or_else(|| {
                            format!(
                                "{func_name}: with-block loop at {:#x} is the last code of the entry",
                                inst.offset
                            )
                        })?
                        .offset;
                    let loop_exit_block = *block_map.get(&loop_exit_off).ok_or_else(|| {
                        format!("{func_name}: no block at all-with loop exit {loop_exit_off:#x}")
                    })?;

                    // Emit pre-loop setup in the current block.
                    let instances_ty = fb.fresh_var();
                    let instances_val = fb
                        .try_call_named("getInstances", &[], instances_ty)
                        .map_err(|e| e.to_string())?;
                    let n_ty = fb.fresh_var();
                    let n_val = fb.get_field(instances_val, "length", n_ty);
                    let counter_slot = fb.alloc(Type::Float(64));
                    fb.name_value(counter_slot, "_with_i".to_string());
                    let i_init = fb.const_float(0.0);
                    fb.store(counter_slot, i_init);
                    let gml_obj_ty = Type::Instance(ctx.gml_object_type_id, vec![]);
                    let self_slot = fb.alloc(gml_obj_ty.clone());
                    fb.name_value(self_slot, "_with_self".to_string());
                    let body_insts = &instructions[inst_idx + 1..popenv_idx];
                    let has_outer_self = ctx.has_self && scan_body_uses_other(body_insts, ctx);
                    if has_outer_self {
                        let outer_self_ty = ctx
                            .class_name
                            .and_then(|n| ctx.instance_types.get(n).copied())
                            .map(|id| Type::Instance(id, vec![]))
                            .unwrap_or_else(|| fb.fresh_var());
                        let other_slot = fb.alloc(outer_self_ty);
                        fb.name_value(other_slot, "_with_other".to_string());
                        let outer_self = ctx.self_param(fb);
                        fb.store(other_slot, outer_self);
                        locals.insert("__with_other__".to_string(), other_slot);
                    }

                    // Create loop_header block (no params → WhileLoop shape).
                    let loop_header = fb.create_block();
                    fb.br(loop_header, &[]).unwrap();

                    // Emit loop_header: load counter, compare, conditional branch.
                    fb.switch_to_block(loop_header);
                    let i_h = fb.load(counter_slot, Type::Float(64));
                    let cond = fb.cmp(CmpKind::Lt, i_h, n_val);
                    let with_init_block = fb.create_block();
                    fb.br_if(cond, with_init_block, &[], loop_exit_block, &[])
                        .unwrap();

                    // Emit with_init_block: load current instance and store into self_slot.
                    fb.switch_to_block(with_init_block);
                    let i_b = fb.load(counter_slot, Type::Float(64));
                    let self_i = fb.get_index(instances_val, i_b, gml_obj_ty);
                    fb.store(self_slot, self_i);
                    fb.br(body_entry_block, &[]).unwrap();

                    // Make self_slot accessible to body translation.
                    locals.insert("__with_self__".to_string(), self_slot);
                    with_all_loop_stack.push(WithAllLoopMeta {
                        loop_header,
                        counter_slot,
                        has_other: has_outer_self,
                        popenv_idx,
                    });
                    terminated = true;
                    continue;
                }

                // Phase B: class-ref with — inline as a filtered instance loop.
                if classref_with_indices.contains(&inst_idx) {
                    let body_entry_off = instructions[inst_idx + 1].offset;
                    let body_entry_block = *block_map.get(&body_entry_off).ok_or_else(|| {
                        format!(
                            "{func_name}: no block at classref-with body entry {body_entry_off:#x}"
                        )
                    })?;
                    let loop_exit_off = instructions
                        .get(popenv_idx + 1)
                        .ok_or_else(|| {
                            format!(
                                "{func_name}: with-block loop at {:#x} is the last code of the entry",
                                inst.offset
                            )
                        })?
                        .offset;
                    let loop_exit_block = *block_map.get(&loop_exit_off).ok_or_else(|| {
                        format!(
                            "{func_name}: no block at classref-with loop exit {loop_exit_off:#x}"
                        )
                    })?;

                    // The loop variable is an instance of the with-target's class.
                    let class_name = obj_ref_values.get(&target_obj).ok_or_else(|| {
                        format!(
                            "{func_name}: with-target of the PushEnv at {:#x} is not an object reference",
                            inst.offset
                        )
                    })?;
                    let self_ty = ctx
                        .classref_types
                        .get(class_name.as_str())
                        .copied()
                        .map(|id| Type::Instance(id, vec![]))
                        .ok_or_else(|| {
                            format!("{func_name}: with-target class {class_name} is not in OBJT")
                        })?;

                    // Emit pre-loop setup.
                    let instances_ty = fb.fresh_var();
                    let instances_val = fb
                        .try_call_named("getInstancesOf", &[target_obj], instances_ty)
                        .map_err(|e| e.to_string())?;
                    let n_ty = fb.fresh_var();
                    let n_val = fb.get_field(instances_val, "length", n_ty);
                    let counter_slot = fb.alloc(Type::Float(64));
                    fb.name_value(counter_slot, "_with_i".to_string());
                    let i_init = fb.const_float(0.0);
                    fb.store(counter_slot, i_init);
                    let self_slot = fb.alloc(self_ty.clone());
                    fb.name_value(self_slot, "_with_self".to_string());
                    let body_insts_b = &instructions[inst_idx + 1..popenv_idx];
                    let has_outer_self = ctx.has_self && scan_body_uses_other(body_insts_b, ctx);
                    if has_outer_self {
                        let outer_self_ty = ctx
                            .class_name
                            .and_then(|n| ctx.instance_types.get(n).copied())
                            .map(|id| Type::Instance(id, vec![]))
                            .unwrap_or_else(|| fb.fresh_var());
                        let other_slot = fb.alloc(outer_self_ty);
                        fb.name_value(other_slot, "_with_other".to_string());
                        let outer_self = ctx.self_param(fb);
                        fb.store(other_slot, outer_self);
                        locals.insert("__with_other__".to_string(), other_slot);
                    }

                    let loop_header = fb.create_block();
                    fb.br(loop_header, &[]).unwrap();

                    fb.switch_to_block(loop_header);
                    let i_h = fb.load(counter_slot, Type::Float(64));
                    let cond = fb.cmp(CmpKind::Lt, i_h, n_val);
                    let with_init_block = fb.create_block();
                    fb.br_if(cond, with_init_block, &[], loop_exit_block, &[])
                        .unwrap();

                    fb.switch_to_block(with_init_block);
                    let i_b = fb.load(counter_slot, Type::Float(64));
                    let self_i = fb.get_index(instances_val, i_b, self_ty);
                    fb.store(self_slot, self_i);
                    fb.br(body_entry_block, &[]).unwrap();

                    locals.insert("__with_self__".to_string(), self_slot);
                    with_classref_loop_stack.push(WithClassrefLoopMeta {
                        loop_header,
                        counter_slot,
                        has_other: has_outer_self,
                        popenv_idx,
                    });
                    terminated = true;
                    continue;
                }

                let body_insts = &instructions[inst_idx + 1..popenv_idx];

                // Determine which outer locals the body needs to capture.
                let scanned_names = scan_body_local_names(body_insts, ctx, locals)?;
                // If the outer context has a self and the body accesses `other`, capture
                // the outer self as _other (prepended so it becomes the first capture param).
                let has_outer_self = ctx.has_self && scan_body_uses_other(body_insts, ctx);
                // Always capture _rt (the runtime handle) as the first capture so the
                // with-body closure can pass it to GameMaker.* intrinsic calls.
                let mut captured_names: Vec<String> = vec!["_rt".to_string()];
                let mut capture_vals: Vec<ValueId> = vec![rt_val];
                if has_outer_self {
                    captured_names.push("_other".to_string());
                    capture_vals.push(ctx.self_param(fb));
                }
                // Capture any argument[N] variables the with-body reads from the outer
                // function.  The inner closure has no argument params of its own, so
                // each outer argument[N] must be passed in as a named capture.
                for n in scan_body_argument_indices(body_insts, ctx)? {
                    let captured_key = format!("_argument{n}");
                    // In a nested with-body, the outer argument is already in
                    // locals as `_argumentN` (an alloc slot).  Load from there.
                    if let Some(&slot) = locals.get(&captured_key) {
                        captured_names.push(captured_key);
                        let ty = fb.fresh_var();
                        capture_vals.push(fb.load(slot, ty));
                    } else {
                        // Top-level: argument is a formal param of the outer function.
                        let Some(outer_param) = ctx.argument_param(fb, n) else {
                            return Err(format!(
                                "{func_name}: with-body at {:#x} reads argument{n}, which the enclosing function does not declare",
                                inst.offset
                            ));
                        };
                        captured_names.push(captured_key);
                        capture_vals.push(outer_param);
                    }
                }
                for name in &scanned_names {
                    captured_names.push(name.clone());
                    let &slot = locals
                        .get(name)
                        .expect("captured local must have an alloc slot");
                    let ty = fb.fresh_var();
                    capture_vals.push(fb.load(slot, ty));
                }

                // Determine the class of the with-target (if it's a typed OBJT pushref).
                let mut instance_class: Option<&str> =
                    obj_ref_values.get(&target_obj).map(String::as_str);
                // `with (self)` pushes the GML self-sentinel (-9) as the target.
                // In that case, use the outer context's class name so that `_self`
                // is typed as the enclosing object rather than an anonymous type var.
                if instance_class.is_none() {
                    let target_const = fb.try_resolve_const(target_obj);
                    let target_i64 = target_const.as_ref().and_then(|c| match c {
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
                    });
                    match target_i64 {
                        Some(-9) => {
                            // `with (self)` — type `_self` as the enclosing class.
                            instance_class = ctx.class_name;
                        }
                        Some(-3) => {
                            // `-3 = all`: any instance, whose common base is GMLObject.
                            instance_class = Some("GMLObject");
                        }
                        _ => {}
                    }
                }

                // Build the inner closure function (may recursively extract nested withs).
                let inner_name = format!("{func_name}_with_{:04x}", inst.offset);
                let inner_func = translate_with_body(
                    &WithBodyCtx {
                        body_insts,
                        inner_name: &inner_name,
                        ctx,
                        captured_names: &captured_names,
                        has_outer_self,
                        instance_class,
                        exit_offset: instructions[popenv_idx].offset,
                    },
                    extra_funcs,
                )?;
                extra_funcs.push(inner_func);

                // Emit: withInstances(target, closure).
                let closure_ty = fb.fresh_var();
                let closure_val = fb.make_closure(&inner_name, &capture_vals, closure_ty);
                fb.try_call_named(
                    "GameMaker.Instance.withInstances",
                    &[rt_val, target_obj, closure_val],
                    Type::Void,
                )
                .map_err(|e| e.to_string())?;

                // Branch unconditionally to the post-with block; running off the
                // end of the code after the with-block ends the function.
                let post_with_idx = popenv_idx + 1;
                if post_with_idx < instructions.len() {
                    let post_with_off = instructions[post_with_idx].offset;
                    let fall_block = block_map.get(&post_with_off).copied().ok_or_else(|| {
                        format!("{func_name}: no block at post-with offset {post_with_off:#x}")
                    })?;
                    let depth = block_entry_depths.get(&post_with_off).copied().unwrap_or(0);
                    let args = get_branch_args(&stack, depth);
                    fb.br(fall_block, &args).unwrap();
                } else {
                    fb.ret(None);
                }
                terminated = true;
                // Skip the body instructions and the PopEnv; resume after PopEnv.
                skip_until = Some(popenv_idx + 1);
                continue;
            }
        }

        // Loop-back PopEnv of an inlined self-with: fall through.
        if inst.opcode == Opcode::PopEnv && self_with_popenvs.contains(&inst_idx) {
            let (fall_off, fall) = resolve_fallthrough(instructions, inst_idx, block_map)?;
            let args = get_branch_args(
                &stack,
                block_entry_depths.get(&fall_off).copied().unwrap_or(0),
            );
            fb.br(fall, &args).unwrap();
            terminated = true;
            continue;
        }

        // Phase C: intercept the back-edge PopEnv for all-with loops.
        if inst.opcode == Opcode::PopEnv {
            if let Some(meta) = with_all_loop_stack.last() {
                if inst_idx == meta.popenv_idx {
                    let i = fb.load(meta.counter_slot, Type::Float(64));
                    let one = fb.const_float(1.0);
                    let i_next = fb.add(i, one).map_err(|e| e.to_string())?;
                    fb.store(meta.counter_slot, i_next);
                    fb.br(meta.loop_header, &[]).unwrap();
                    terminated = true;
                    locals.remove("__with_self__");
                    if meta.has_other {
                        locals.remove("__with_other__");
                    }
                    with_all_loop_stack.pop();
                    continue;
                }
            }
            // Phase B: intercept the back-edge PopEnv for classref-with loops.
            if let Some(meta) = with_classref_loop_stack.last() {
                if inst_idx == meta.popenv_idx {
                    let i = fb.load(meta.counter_slot, Type::Float(64));
                    let one = fb.const_float(1.0);
                    let i_next = fb.add(i, one).map_err(|e| e.to_string())?;
                    fb.store(meta.counter_slot, i_next);
                    fb.br(meta.loop_header, &[]).unwrap();
                    terminated = true;
                    locals.remove("__with_self__");
                    if meta.has_other {
                        locals.remove("__with_other__");
                    }
                    with_classref_loop_stack.pop();
                    continue;
                }
            }
        }

        translate_instruction(
            inst,
            instructions,
            inst_idx,
            fb,
            &mut stack,
            block_map,
            locals,
            ctx,
            &mut terminated,
            block_entry_depths,
            &mut gml_sizes,
            &mut compound_2d_pending,
            &mut pushac_array,
            &mut compound_popaf_pending,
            global_arg_count,
            &mut obj_ref_values,
            &mut global_scope_on_stack,
            rt_val,
            with_exit_offset,
        )?;
    }

    Ok(terminated)
}
