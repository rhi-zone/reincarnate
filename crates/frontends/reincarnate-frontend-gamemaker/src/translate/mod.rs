use std::collections::{HashMap, HashSet};

use datawin::bytecode::decode::{self, Instruction, Operand};
use datawin::bytecode::opcode::Opcode;
use datawin::bytecode::types::{DataType, InstanceType};
use datawin::chunks::code::CodeRef;
use reincarnate_core::entity::EntityRef;
use reincarnate_core::error::CoreError;
use reincarnate_core::ir::block::BlockId;
use reincarnate_core::ir::builder::{FunctionBuilder, ModuleBuilder};
use reincarnate_core::ir::func::{FuncId, Function, Visibility};
use reincarnate_core::ir::inst::{CmpKind, Op};
use reincarnate_core::ir::ty::{FunctionSig, Type, TypeId, TypeVarAllocator};
use reincarnate_core::ir::value::ValueId;

mod cfg;
mod constants;
#[cfg(test)]
mod function_results;
pub(crate) mod object_fields;
mod operand_stack;
mod ops;
pub(crate) mod runner;
#[cfg(test)]
pub(crate) mod runner_results;
#[cfg(test)]
mod tests;
mod variable_access;
pub(crate) mod with_body;

use cfg::{setup_blocks, Blocks};
use operand_stack::{is_array_reference, OperandStack};
use ops::translate_instruction;
use with_body::{
    find_inlined_withs, find_with_ranges, scan_body_argument_indices, scan_body_local_names,
    scan_body_uses_other, translate_with_body, InlinedWith, WithBodyCtx,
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
    /// Whether `self` is always an instance of an object, never a struct: an
    /// event handler, or any code of a version without structs (before 2.3). The
    /// builtin instance variables (`x`, `alarm`) are typed only on an object
    /// instance; on a struct the same name is a field the program defines.
    pub self_is_object: bool,
    /// The same for `other`, when [`Self::has_other`].
    pub other_is_object: bool,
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
    /// The declared return type of the functions that have one: the runtime
    /// functions and the extension functions. A user function's return type is
    /// not declared; the return type of its stub is a placeholder.
    pub declared_returns: &'a HashMap<FuncId, Type>,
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
    /// The id the first closure of the translated function will get. The
    /// closures are numbered from it in the order they are returned, so the
    /// caller adds them to the module in that order before any other function
    /// ([`add_closures`]).
    pub first_closure: FuncId,
}

/// Add the closures of a function translated with
/// [`TranslateCtx::first_closure`] `first`, at the ids the function refers to
/// them by.
pub fn add_closures(
    mb: &mut ModuleBuilder,
    first: FuncId,
    closures: Vec<Function>,
) -> Result<Vec<FuncId>, CoreError> {
    if mb.next_function_id() != first {
        return Err(CoreError::Project(format!(
            "closures numbered from {first:?} are added at {:?}",
            mb.next_function_id()
        )));
    }
    closures
        .into_iter()
        .map(|closure| mb.add_function(closure))
        .collect()
}

impl TranslateCtx<'_> {
    /// The CODE position of the instruction at byte offset `offset` of this entry's
    /// bytecode.
    pub(crate) fn code_ref(&self, offset: usize) -> CodeRef {
        crate::code_refs::code_ref_at(self.code_base, offset)
    }

    /// The function the instruction refers to, when it is an occurrence in the FUNC
    /// chunk's reference chain.
    pub(super) fn function_name_at(&self, inst: &Instruction) -> Option<&str> {
        self.func_ref_map
            .get(&self.code_ref(inst.offset))
            .and_then(|&idx| self.function_names.get(&(idx as u32)))
            .map(String::as_str)
    }

    /// Whether the code belongs to a GameMaker version that has structs (2.3, which
    /// is bytecode 17; 2.2 may be too, and is treated as if it had them).
    pub(super) fn has_structs(&self) -> bool {
        has_structs(self.bytecode_version)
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

/// Whether a GameMaker version may have structs; see [`TranslateCtx::has_structs`].
pub(crate) fn has_structs(version: datawin::BytecodeVersion) -> bool {
    version >= datawin::BytecodeVersion::V17
}

/// The variables a code unit reads and writes by slot.
#[derive(Debug, Clone)]
struct Variables {
    /// Local variable name → alloc slot. `_argumentN` holds a captured argument
    /// and `_args` the rest parameter (a value, not a slot).
    pub locals: HashMap<String, ValueId>,
    /// `self` inside an inlined with-loop: the slot of the iteration target.
    pub with_self: Option<ValueId>,
    /// `other` inside an inlined with-loop: the slot of the enclosing `self`, and
    /// whether that is an object instance ([`TranslateCtx::self_is_object`]).
    pub with_other: Option<(ValueId, bool)>,
}

impl Variables {
    pub fn new(locals: HashMap<String, ValueId>) -> Self {
        Self {
            locals,
            with_self: None,
            with_other: None,
        }
    }

    /// The current `self`, or `None` when the code has none.
    pub fn self_value(&self, fb: &mut FunctionBuilder, ctx: &TranslateCtx) -> Option<ValueId> {
        match self.with_self {
            Some(slot) => Some(load_slot(fb, slot)),
            None => ctx.has_self.then(|| ctx.self_param(fb)),
        }
    }

    /// Whether [`Self::self_value`] is an object instance. An inlined with-loop
    /// iterates over the instances of an object.
    pub fn self_is_object(&self, ctx: &TranslateCtx) -> bool {
        self.with_self.is_some() || ctx.self_is_object
    }

    /// The current `other` and whether it is an object instance, or `None` when
    /// only the runtime knows it.
    pub fn other_value(
        &self,
        fb: &mut FunctionBuilder,
        ctx: &TranslateCtx,
    ) -> Option<(ValueId, bool)> {
        match self.with_other {
            Some((slot, is_object)) => Some((load_slot(fb, slot), is_object)),
            None => ctx
                .has_other
                .then(|| (ctx.other_param(fb), ctx.other_is_object)),
        }
    }
}

/// Load an alloc slot with the type it was allocated with, or untyped when it was
/// allocated without one.
fn load_slot(fb: &mut FunctionBuilder, slot: ValueId) -> ValueId {
    let ty = match fb.defining_op(slot) {
        Some(Op::Alloc(ty)) if !matches!(ty, Type::InferVar(_)) => ty.clone(),
        _ => fb.fresh_var(),
    };
    fb.load(slot, ty)
}

/// The instructions translated into one IR function (a code entry, or the body of
/// a with-block that becomes a closure) and what was computed from them.
struct CodeUnit<'a> {
    pub instructions: &'a [Instruction],
    pub func_name: &'a str,
    pub blocks: &'a Blocks,
    /// PushEnv index → PopEnv index.
    pub with_ranges: &'a HashMap<usize, usize>,
    /// The with-blocks translated in this function's CFG, by PushEnv index.
    pub inlined_withs: &'a HashMap<usize, InlinedWith>,
    /// Number of arguments the code reads as `global.argumentN`.
    pub global_arg_count: u16,
    /// The `_rt` handle.
    pub rt_val: ValueId,
    /// In a with-body, the offset of the with-block's loop-back PopEnv.
    pub with_exit_offset: Option<usize>,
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
    let inlined_withs = find_inlined_withs(&instructions, &with_ranges, ctx);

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

    let blocks = setup_blocks(
        &mut fb,
        &instructions,
        &with_ranges,
        &inlined_withs,
        0,
        ctx.bytecode_version,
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
        &CodeUnit {
            instructions: &instructions,
            func_name,
            blocks: &blocks,
            with_ranges: &with_ranges,
            inlined_withs: &inlined_withs,
            global_arg_count,
            rt_val,
            with_exit_offset: None,
        },
        &mut fb,
        &mut Variables::new(locals),
        ctx,
        &mut extra_funcs,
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
    /// The same as `count` for references with the global instance type. When this
    /// is non-zero, `global.argumentN` accesses are the formal parameters, not
    /// `GameMaker.Global.get/set` calls.
    global_arg_count: u16,
}

/// How an instruction refers to the arguments of the function.
enum ArgumentReference {
    /// `argumentN`, an element of the array it holds (`argumentN[i]`), or
    /// `argument[N]` with a constant index.
    Index {
        index: usize,
        /// The reference has the global instance type.
        global: bool,
    },
    /// `argument[expr]` or `argument_count`: the whole argument list.
    WholeList,
}

/// The argument reference instruction `i` of `instructions` makes, if any.
///
/// Arguments are variables named `argument0` to `argument15` with the instance
/// type self, builtin or argument (-15), and elements of an array named
/// `argument` (Underanalyzer `SimpleVariableNode.CreateArgumentVariable`).
fn argument_reference(
    instructions: &[Instruction],
    i: usize,
    inst: &Instruction,
    ctx: &TranslateCtx,
) -> Result<Option<ArgumentReference>, String> {
    let Operand::Variable { var_ref, instance } = &inst.operand else {
        return Ok(None);
    };
    let is_array = is_array_reference(var_ref);
    let scope = InstanceType::from_i16(*instance);
    let global = !is_array && scope == Some(InstanceType::Global);
    if !is_array
        && !global
        && !matches!(
            scope,
            Some(InstanceType::Own | InstanceType::Builtin | InstanceType::Arg)
        )
    {
        return Ok(None);
    }
    let name = resolve_variable_name(inst, ctx)?;
    if let Some(index) = parse_argument_index(&name) {
        return Ok(Some(ArgumentReference::Index { index, global }));
    }
    if is_array && name == "argument" {
        // The index is the operand pushed last.
        return Ok(Some(match preceding_const_int(instructions, i) {
            Some(index) => ArgumentReference::Index {
                index: usize::try_from(index)
                    .map_err(|_| format!("{:#x}: negative argument index {index}", inst.offset))?,
                global,
            },
            None => ArgumentReference::WholeList,
        }));
    }
    Ok((!is_array && name == "argument_count").then_some(ArgumentReference::WholeList))
}

/// Scan instructions for the arguments the code refers to without declaring them.
fn scan_implicit_args(
    instructions: &[Instruction],
    ctx: &TranslateCtx,
) -> Result<ImplicitArgScan, String> {
    let mut scan = ImplicitArgScan {
        count: 0,
        uses_dynamic_args: false,
        global_arg_count: 0,
    };
    for (i, inst) in instructions.iter().enumerate() {
        match argument_reference(instructions, i, inst, ctx)? {
            Some(ArgumentReference::Index { index, global }) => {
                let needed = u16::try_from(index + 1).map_err(|_| {
                    format!("{:#x}: argument index {index} is out of range", inst.offset)
                })?;
                let count = if global {
                    &mut scan.global_arg_count
                } else {
                    &mut scan.count
                };
                *count = needed.max(*count);
            }
            Some(ArgumentReference::WholeList) => scan.uses_dynamic_args = true,
            None => {}
        }
    }
    Ok(scan)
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

/// An inlined with-block being translated.
struct OpenWith {
    /// Index of its loop-back PopEnv.
    popenv_idx: usize,
    /// The loop, for the kinds that iterate.
    iteration: Option<WithLoop>,
}

/// The counted loop over the instances of an inlined with-block.
struct WithLoop {
    header: BlockId,
    counter_slot: ValueId,
    /// The enclosing `self` and `other`, restored after the loop.
    outer_self: Option<ValueId>,
    outer_other: Option<(ValueId, bool)>,
}

/// The block control reaches after the with-block that ends at `popenv_idx`.
/// Running off the end of the code ends the function.
fn block_after_with(
    unit: &CodeUnit,
    fb: &mut FunctionBuilder,
    popenv_idx: usize,
    stack: &OperandStack<ValueId>,
) -> Result<(BlockId, Vec<ValueId>), String> {
    let Some(next) = unit.instructions.get(popenv_idx + 1) else {
        let current = fb.current_block();
        let end = fb.create_block();
        fb.switch_to_block(end);
        fb.ret(None);
        fb.switch_to_block(current);
        return Ok((end, Vec::new()));
    };
    let block = unit.blocks.map.get(&next.offset).copied().ok_or_else(|| {
        format!(
            "{}: no block at post-with offset {:#x}",
            unit.func_name, next.offset
        )
    })?;
    Ok((block, unit.blocks.branch_args(stack, next.offset)))
}

/// Start the inlined with-block at `pushenv_idx`: branch into its body, through
/// the head of a loop over the target's instances when it iterates.
#[allow(clippy::too_many_arguments)]
fn open_inlined_with(
    unit: &CodeUnit,
    kind: InlinedWith,
    pushenv_idx: usize,
    popenv_idx: usize,
    target: ValueId,
    fb: &mut FunctionBuilder,
    stack: &OperandStack<ValueId>,
    vars: &mut Variables,
    ctx: &TranslateCtx,
) -> Result<OpenWith, String> {
    let body = &unit.instructions[pushenv_idx + 1..popenv_idx];
    let body_offset = unit.instructions[pushenv_idx + 1].offset;
    let body_block = unit.blocks.map.get(&body_offset).copied().ok_or_else(|| {
        format!(
            "{}: no block at with-body entry {body_offset:#x}",
            unit.func_name
        )
    })?;
    let body_args = unit.blocks.branch_args(stack, body_offset);

    let (list_function, args, element_ty) = match kind {
        InlinedWith::SelfOnce => {
            fb.br(body_block, &body_args).map_err(|e| e.to_string())?;
            return Ok(OpenWith {
                popenv_idx,
                iteration: None,
            });
        }
        // `all`: any instance, whose common base is GMLObject.
        InlinedWith::All => (
            "getInstances",
            vec![],
            Type::Instance(ctx.gml_object_type_id, vec![]),
        ),
        InlinedWith::Class => {
            let Type::ClassRef(class) = fb.value_type(target) else {
                return Err(format!(
                    "{}: with-target of the PushEnv at {:#x} is not an object reference",
                    unit.func_name, unit.instructions[pushenv_idx].offset
                ));
            };
            (
                "getInstancesOf",
                vec![target],
                Type::Instance(class, vec![]),
            )
        }
    };

    // The runtime declares both as an array of instances (`runtime.ts`).
    let instances = fb
        .try_call_named(
            list_function,
            &args,
            Type::Array(Box::new(element_ty.clone())),
        )
        .map_err(|e| e.to_string())?;
    let count = fb.get_field(instances, "length", Type::Float(64));
    let counter_slot = fb.alloc(Type::Float(64));
    fb.name_value(counter_slot, "_with_i".to_string());
    let zero = fb.const_float(0.0);
    fb.store(counter_slot, zero);
    let self_slot = fb.alloc(element_ty.clone());
    fb.name_value(self_slot, "_with_self".to_string());

    let (outer_self, outer_other) = (vars.with_self, vars.with_other);
    if scan_body_uses_other(body, ctx) {
        if let Some(value) = vars.self_value(fb, ctx) {
            let ty = fb.value_type(value).clone();
            let slot = fb.alloc(ty);
            fb.name_value(slot, "_with_other".to_string());
            fb.store(slot, value);
            vars.with_other = Some((slot, vars.self_is_object(ctx)));
        }
    }
    vars.with_self = Some(self_slot);

    let (exit_block, exit_args) = block_after_with(unit, fb, popenv_idx, stack)?;
    let header = fb.create_block();
    fb.br(header, &[]).map_err(|e| e.to_string())?;

    fb.switch_to_block(header);
    let i = fb.load(counter_slot, Type::Float(64));
    let more = fb.cmp(CmpKind::Lt, i, count);
    let iterate = fb.create_block();
    fb.br_if(more, iterate, &[], exit_block, &exit_args)
        .map_err(|e| e.to_string())?;

    fb.switch_to_block(iterate);
    let i = fb.load(counter_slot, Type::Float(64));
    let instance = fb.get_index(instances, i, element_ty);
    fb.store(self_slot, instance);
    fb.br(body_block, &body_args).map_err(|e| e.to_string())?;

    Ok(OpenWith {
        popenv_idx,
        iteration: Some(WithLoop {
            header,
            counter_slot,
            outer_self,
            outer_other,
        }),
    })
}

/// End an inlined with-block at its loop-back PopEnv: branch to the next
/// iteration, or past the block when it runs once.
fn close_inlined_with(
    unit: &CodeUnit,
    open: OpenWith,
    fb: &mut FunctionBuilder,
    stack: &OperandStack<ValueId>,
    vars: &mut Variables,
) -> Result<(), String> {
    match open.iteration {
        None => {
            let (block, args) = block_after_with(unit, fb, open.popenv_idx, stack)?;
            fb.br(block, &args).map_err(|e| e.to_string())
        }
        Some(iteration) => {
            let i = fb.load(iteration.counter_slot, Type::Float(64));
            let one = fb.const_float(1.0);
            let next = fb.add(i, one).map_err(|e| e.to_string())?;
            fb.store(iteration.counter_slot, next);
            vars.with_self = iteration.outer_self;
            vars.with_other = iteration.outer_other;
            fb.br(iteration.header, &[]).map_err(|e| e.to_string())
        }
    }
}

/// Translate the with-block at `pushenv_idx` as a closure over its body, called
/// for each instance of `target`: `withInstances(target, closure)`.
#[allow(clippy::too_many_arguments)]
fn translate_with_closure(
    unit: &CodeUnit,
    pushenv_idx: usize,
    popenv_idx: usize,
    target: ValueId,
    fb: &mut FunctionBuilder,
    vars: &Variables,
    ctx: &TranslateCtx,
    extra_funcs: &mut Vec<Function>,
) -> Result<(), String> {
    let func_name = unit.func_name;
    let offset = unit.instructions[pushenv_idx].offset;
    let body_insts = &unit.instructions[pushenv_idx + 1..popenv_idx];

    // Always capture _rt (the runtime handle) as the first capture so the
    // with-body closure can pass it to GameMaker.* intrinsic calls.
    let mut captured_names: Vec<String> = vec!["_rt".to_string()];
    let mut capture_vals: Vec<ValueId> = vec![unit.rt_val];
    // The enclosing self is the body's `other`, the capture after `_rt`.
    let enclosing_self = vars.self_value(fb, ctx);
    let other = enclosing_self.filter(|_| scan_body_uses_other(body_insts, ctx));
    if let Some(value) = other {
        captured_names.push("_other".to_string());
        capture_vals.push(value);
    }
    // Capture any argument[N] variables the with-body reads from the outer
    // function.  The inner closure has no argument params of its own, so
    // each outer argument[N] must be passed in as a named capture.
    for n in scan_body_argument_indices(body_insts, ctx)? {
        let captured_key = format!("_argument{n}");
        // In a nested with-body, the outer argument is already in
        // locals as `_argumentN` (an alloc slot).  Load from there.
        let value = if let Some(&slot) = vars.locals.get(&captured_key) {
            load_slot(fb, slot)
        } else {
            // Top-level: argument is a formal param of the outer function.
            ctx.argument_param(fb, n).ok_or_else(|| {
                format!(
                    "{func_name}: with-body at {offset:#x} reads argument{n}, which the enclosing function does not declare"
                )
            })?
        };
        captured_names.push(captured_key);
        capture_vals.push(value);
    }
    for name in scan_body_local_names(body_insts, ctx, &vars.locals)? {
        let &slot = vars
            .locals
            .get(&name)
            .expect("captured local must have an alloc slot");
        capture_vals.push(load_slot(fb, slot));
        captured_names.push(name);
    }

    // What the target says about the iteration target `_self`.
    let target_const = fb
        .try_resolve_const(target)
        .and_then(|c| variable_access::const_as_i64(&c));
    let (instance_class, self_is_object) = if let Type::ClassRef(class) = fb.value_type(target) {
        let name = ctx
            .classref_types
            .iter()
            .find_map(|(name, id)| (*id == class).then_some(name.as_str()));
        (name, true)
    } else if Some(target) == enclosing_self {
        (ctx.class_name, vars.self_is_object(ctx))
    } else if target_const == Some(-3) {
        // `-3 = all`: any instance, whose common base is GMLObject.
        (Some("GMLObject"), true)
    } else {
        (None, !ctx.has_structs())
    };

    // Build the inner closure function (may recursively extract nested withs).
    let inner_name = format!("{func_name}_with_{offset:04x}");
    let inner_func = translate_with_body(
        &WithBodyCtx {
            body_insts,
            inner_name: &inner_name,
            ctx,
            captured_names: &captured_names,
            other_ty: other.map(|value| fb.value_type(value).clone()),
            other_is_object: vars.self_is_object(ctx),
            instance_class,
            self_is_object,
            exit_offset: unit.instructions[popenv_idx].offset,
        },
        extra_funcs,
    )?;
    let closure = FuncId::new(ctx.first_closure.index() + extra_funcs.len() as u32);
    extra_funcs.push(inner_func);

    let closure_ty = fb.fresh_var();
    let closure_val = fb.make_closure(closure, &capture_vals, closure_ty);
    fb.try_call_named(
        "GameMaker.Instance.withInstances",
        &[unit.rt_val, target, closure_val],
        Type::Void,
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// Core translation loop shared by [`translate_code_entry`] and [`translate_with_body`].
///
/// Skips the bodies of with-blocks that are extracted into closure functions
/// instead of being translated inline.  Returns `true` if the last block was
/// terminated.
fn run_translation_loop(
    unit: &CodeUnit<'_>,
    fb: &mut FunctionBuilder,
    vars: &mut Variables,
    ctx: &TranslateCtx<'_>,
    extra_funcs: &mut Vec<Function>,
) -> Result<bool, String> {
    let instructions = unit.instructions;
    let mut stack: OperandStack<ValueId> = OperandStack::new();
    let mut terminated = false;
    // The inlined with-blocks around the current instruction, innermost last.
    let mut open_withs: Vec<OpenWith> = Vec::new();
    // When Some(n), skip instructions with index < n (with-body instructions
    // that have been extracted into a closure).
    let mut skip_until: Option<usize> = None;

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
            if let Some(&block) = unit.blocks.map.get(&inst.offset) {
                // Emit fall-through branch if previous block wasn't terminated.
                if !terminated {
                    let args = unit.blocks.branch_args(&stack, inst.offset);
                    fb.br(block, &args).map_err(|e| e.to_string())?;
                }
                fb.switch_to_block(block);
                stack = unit.blocks.enter(inst.offset, fb);
                terminated = false;
            }
        }

        // The loop-back PopEnv of the innermost inlined with-block. When the code
        // before it is terminated, the block is left another way.
        if open_withs.last().is_some_and(|w| w.popenv_idx == inst_idx) {
            if let Some(open) = open_withs.pop() {
                close_inlined_with(unit, open, fb, &stack, vars)?;
            }
            terminated = true;
            continue;
        }

        if terminated {
            continue;
        }

        if inst.opcode == Opcode::PushEnv {
            if let Some(&popenv_idx) = unit.with_ranges.get(&inst_idx) {
                let target = stack.pop_instance(inst)?;
                if let Some(&kind) = unit.inlined_withs.get(&inst_idx) {
                    open_withs.push(open_inlined_with(
                        unit, kind, inst_idx, popenv_idx, target, fb, &stack, vars, ctx,
                    )?);
                } else {
                    translate_with_closure(
                        unit,
                        inst_idx,
                        popenv_idx,
                        target,
                        fb,
                        vars,
                        ctx,
                        extra_funcs,
                    )?;
                    let (block, args) = block_after_with(unit, fb, popenv_idx, &stack)?;
                    fb.br(block, &args).map_err(|e| e.to_string())?;
                    // Skip the body instructions and the PopEnv; resume after PopEnv.
                    skip_until = Some(popenv_idx + 1);
                }
                terminated = true;
                continue;
            }
        }

        translate_instruction(unit, inst_idx, fb, &mut stack, vars, ctx, &mut terminated)?;
    }

    Ok(terminated)
}
