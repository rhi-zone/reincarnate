use super::*;
use datawin::bytecode::decode::Instruction;
use datawin::bytecode::encode::encode;
use datawin::bytecode::opcode::Opcode;
use datawin::bytecode::types::{DataType, VariableRef};
use datawin::chunks::code::CodeRef;
use reincarnate_core::entity::EntityRef as _;
use reincarnate_core::ir::inst::{CmpKind, Op, Terminator};
use reincarnate_core::ir::module::Module;
use reincarnate_core::ir::value::Constant;

static EMPTY_ASSET_REF_NAMES: std::sync::LazyLock<HashMap<u32, String>> =
    std::sync::LazyLock::new(HashMap::new);

static EMPTY_CLASSREF_TYPES: std::sync::LazyLock<HashMap<String, TypeId>> =
    std::sync::LazyLock::new(HashMap::new);

static EMPTY_INSTANCE_TYPES: std::sync::LazyLock<HashMap<String, TypeId>> =
    std::sync::LazyLock::new(HashMap::new);

static EMPTY_REGISTRY: std::sync::LazyLock<HashMap<String, FuncId>> =
    std::sync::LazyLock::new(HashMap::new);

static EMPTY_USER_FUNC_NAMES: std::sync::LazyLock<HashSet<String>> =
    std::sync::LazyLock::new(HashSet::new);

static EMPTY_GMS23_CONSTRUCTOR_NAMES: std::sync::LazyLock<HashSet<String>> =
    std::sync::LazyLock::new(HashSet::new);

/// A module with core builtins only (from `Module::new()`).
///
/// Provides the `runtime_registry` for tests that use arithmetic builtins
/// but no GML syscall intrinsics.
static CORE_MODULE: std::sync::LazyLock<Module> =
    std::sync::LazyLock::new(|| Module::new("test_core".to_string()));

/// A module with core builtins + GML syscall intrinsics.
///
/// Provides the `runtime_registry` for tests that invoke GML syscall paths
/// (e.g. `getField`, `getOn`, `withInstances`).
static GML_MODULE: std::sync::LazyLock<Module> = std::sync::LazyLock::new(|| {
    use reincarnate_core::ir::module::Module;
    let mut m = Module::new("test_gml".to_string());
    let rt_type_id = m.intern_type("GameRuntime");
    let rt_ty = reincarnate_core::ir::ty::Type::Instance(rt_type_id, vec![]);
    crate::register_gml_syscall_intrinsics(&mut m, rt_ty.clone()).unwrap();
    crate::register_gml_operator_builtins(&mut m, rt_ty).unwrap();
    m
});

/// Resolve a `FuncId` to its name using the GML test module.
///
/// Used in test assertions to compare `Op::Call { func: FuncId }` against
/// expected function names without hard-coding index values.
fn gml_func_name(fid: FuncId) -> &'static str {
    GML_MODULE
        .functions
        .get(fid)
        .map(|f| f.name.as_str())
        .unwrap_or("<unknown>")
}

/// The declared return types of the runtime functions of [`GML_MODULE`].
static DECLARED_RETURNS: std::sync::LazyLock<HashMap<FuncId, Type>> =
    std::sync::LazyLock::new(|| {
        GML_MODULE
            .runtime_registry
            .values()
            .map(|&id| (id, GML_MODULE.functions[id].sig.return_ty.clone()))
            .collect()
    });

/// The CODE position of byte `offset` of entry 0.
fn at(offset: u32) -> CodeRef {
    CodeRef { entry: 0, offset }
}

/// Build a minimal `TranslateCtx` for tests.
///
/// `code_base = at(0)` so ref-map keys are the decoded instruction offsets of entry 0.
#[allow(clippy::too_many_arguments)]
pub(super) fn make_ctx<'a>(
    has_self: bool,
    arg_count: u16,
    variables: &'a [(String, i32)],
    vari_ref_map: &'a HashMap<CodeRef, usize>,
    func_ref_map: &'a HashMap<CodeRef, usize>,
    obj_names: &'a [String],
    function_names: &'a HashMap<u32, String>,
    script_names: &'a HashSet<String>,
    registry: &'a HashMap<String, FuncId>,
) -> TranslateCtx<'a> {
    TranslateCtx {
        function_names,
        asset_ref_names: &EMPTY_ASSET_REF_NAMES,
        variables,
        func_ref_map,
        vari_ref_map,
        code_base: at(0),
        local_names: &[],
        string_table: &[],
        has_self,
        has_other: false,
        self_is_object: false,
        other_is_object: false,
        arg_count,
        obj_names,
        class_name: None,
        self_object_index: None,
        ancestor_indices: HashSet::new(),
        script_names,
        is_event_handler: false,
        is_with_body: false,
        // Tests exercise GMS2.3+ bytecode by default (shared blobs, Break signals, etc.).
        bytecode_version: datawin::BytecodeVersion(17),
        platform: Some(super::runner::Platform::Windows),
        classref_types: &EMPTY_CLASSREF_TYPES,
        instance_types: &EMPTY_INSTANCE_TYPES,
        // Tests do not exercise has_self/has_other paths that use gml_object_type_id;
        // TypeId::new(0) is a harmless sentinel for the struct field requirement.
        gml_object_type_id: TypeId::new(0),
        registry,
        declared_returns: &DECLARED_RETURNS,
        type_vars: &GML_MODULE.type_vars,
        user_func_names: &EMPTY_USER_FUNC_NAMES,
        // Tests use a dummy GameRuntime TypeId (0); the type is only used for
        // signature construction and will not be validated against a real module.
        rt_ty: reincarnate_core::ir::ty::Type::Instance(TypeId::new(0), vec![]),
        stateful_runtime_names: &crate::stateful_funs::STATEFUL_RUNTIME_FUNS,
        gms23_constructor_names: &EMPTY_GMS23_CONSTRUCTOR_NAMES,
    }
}

/// Collect all `Op` values from a translated function.
fn collect_ops(func: &reincarnate_core::ir::func::Function) -> Vec<Op> {
    func.insts.values().map(|i| i.op.clone()).collect()
}

/// Build and encode a Push instruction for an Int16 constant.
pub(super) fn pushi(val: i16) -> Instruction {
    Instruction {
        offset: 0,
        opcode: Opcode::PushI,
        type1: DataType::Int16,
        type2: DataType::Double,
        operand: Operand::Int16(val),
    }
}

/// Build and encode a Push.v (variable read) instruction. A push has no second type: its
/// third byte's high nibble is 0 in every corpus, and `encode` refuses it otherwise.
fn push_var(instance: i16, ref_type: u8) -> Instruction {
    Instruction {
        offset: 0,
        opcode: Opcode::Push,
        type1: DataType::Variable,
        type2: DataType::Double,
        operand: Operand::Variable {
            var_ref: VariableRef {
                variable_id: 0,
                ref_type,
            },
            instance,
        },
    }
}

/// Build and encode a Pop.v.v (variable write) instruction.
fn pop_var(instance: i16, ref_type: u8) -> Instruction {
    Instruction {
        offset: 0,
        opcode: Opcode::Pop,
        type1: DataType::Variable,
        type2: DataType::Variable,
        operand: Operand::Variable {
            var_ref: VariableRef {
                variable_id: 0,
                ref_type,
            },
            instance,
        },
    }
}

/// Build a Pop.i.v instruction, the write of a compound assignment.
fn compound_pop_var(instance: i16, ref_type: u8) -> Instruction {
    Instruction {
        type1: DataType::Int32,
        ..pop_var(instance, ref_type)
    }
}

/// Instructions that push a Variable whose type the bytecode does not give: an element
/// of something that is not a typed array.
fn push_unknown() -> Vec<Instruction> {
    vec![pushi(0), pushi(0), break_inst(0xFFFE)]
}

/// Build an Exit instruction (no-value return).
fn exit_inst() -> Instruction {
    Instruction {
        offset: 0,
        opcode: Opcode::Exit,
        type1: DataType::Double,
        type2: DataType::Double,
        operand: Operand::None,
    }
}

/// Build a Ret instruction (pops value from stack and returns it).
pub(super) fn ret_inst() -> Instruction {
    Instruction {
        offset: 0,
        opcode: Opcode::Ret,
        type1: DataType::Variable,
        type2: DataType::Double,
        operand: Operand::None,
    }
}

// -----------------------------------------------------------------------
// 2D array write — correct stack pop order
// -----------------------------------------------------------------------

/// Non-scalar 2D array write: `myarray[0] = 42`
///
/// GML stack layout before Pop.v.v: `[value=42, dim2=-1, dim1=0]` (dim1 on top).
/// The translator must pop dim1 first (top), then dim2, then value.
/// Expected IR: `SetIndex(GetField(self, "myarray"), dim1_const, 42)`
///
/// This regression guards the fix for the 2D array write stack pop order bug:
/// if dim1 and value are accidentally swapped, a `SetField` (scalar) is emitted
/// instead of a `SetIndex`, or the wrong value is stored.
#[test]
fn test_2d_array_write_nonscalar_emits_set_index() {
    // Instructions (code_base=at(0)):
    // offset 0:  PushI.i 42   (value)           4 bytes
    // offset 4:  PushI.i -1   (dim2, don't care) 4 bytes
    // offset 8:  PushI.i 0    (dim1 = index)     4 bytes
    // offset 12: Pop.v.v var  (2D array write)   8 bytes
    // offset 20: Exit                             4 bytes
    let instructions = vec![
        pushi(42),
        pushi(-1),
        pushi(0),      // dim1 = 0, non-negative → non-scalar
        pop_var(3, 0), // ref_type=0, instance>=0 → 2D array
        exit_inst(),
    ];
    let bytecode = encode(&instructions).expect("encode");

    let vars: Vec<(String, i32)> = vec![("myarray".into(), -1)];
    // Pop.v.v is at decoded offset 12 (4+4+4 bytes before it).
    let vari_ref_map: HashMap<CodeRef, usize> = [(at(12), 0)].into_iter().collect();
    let fn_names: HashMap<u32, String> = HashMap::new();
    let func_ref_map: HashMap<CodeRef, usize> = HashMap::new();
    let obj_names: Vec<String> = vec!["Obj0".into(); 4]; // 4 so index 3 is valid
    let script_names: HashSet<String> = HashSet::new();
    let mut ctx = make_ctx(
        true,
        0,
        &vars,
        &vari_ref_map,
        &func_ref_map,
        &obj_names,
        &fn_names,
        &script_names,
        &EMPTY_REGISTRY,
    );
    // instance=3 in bytecode is the VARI owner (self) — set self_object_index so
    // is_own resolves correctly with the new instance-check logic.
    ctx.self_object_index = Some(3);

    let (func, _) = translate_code_entry(&bytecode, "test_fn", &ctx).expect("translation failed");
    let ops = collect_ops(&func);

    let has_set_index = ops.iter().any(|op| matches!(op, Op::SetIndex { .. }));
    let has_set_field = ops.iter().any(|op| matches!(op, Op::SetField { .. }));
    assert!(
        has_set_index,
        "expected SetIndex for non-scalar 2D array write; ops: {ops:?}"
    );
    assert!(
        !has_set_field,
        "unexpected SetField for non-scalar 2D array write; ops: {ops:?}"
    );
}

// -----------------------------------------------------------------------
// argument[N] variable mapping — 2D array pattern (GMS1)
// -----------------------------------------------------------------------

/// Build a Dup instruction.
fn dup_inst(n: u16, type1: DataType) -> Instruction {
    Instruction {
        offset: 0,
        opcode: Opcode::Dup,
        type1,
        type2: DataType::Double,
        operand: Operand::Dup(n),
    }
}

/// Build an Add instruction (no operand, operates on stack).
fn add_inst(type1: DataType) -> Instruction {
    Instruction {
        offset: 0,
        opcode: Opcode::Add,
        type1,
        type2: DataType::Double,
        operand: Operand::None,
    }
}

// -----------------------------------------------------------------------
// 2D array compound assignment — correct stack layout (value on top)
// -----------------------------------------------------------------------

/// Compound array write: `myarray[5] += 10`, as the compiler emits it: the operands
/// are duplicated for the read, and the write is `pop.i.v`, which has the new value on
/// top of the instance and the index (the reverse of a plain assignment).
#[test]
fn test_2d_array_compound_write_uses_correct_operands() {
    let instructions = vec![
        pushi(-1),                    // offset  0: instance (self)
        pushi(5),                     // offset  4: index
        dup_inst(1, DataType::Int32), // offset  8: two Int32 slots
        push_var(0, 0),               // offset 12: read (array reference)
        pushi(10),                    // offset 20
        add_inst(DataType::Double),   // offset 24
        compound_pop_var(0, 0),       // offset 28: write
        exit_inst(),
    ];
    let bytecode = encode(&instructions).expect("encode");

    let vars: Vec<(String, i32)> = vec![("myarray".into(), -1)];
    // Push.v.v is at offset 12, Pop.v.v is at offset 28.
    let vari_ref_map: HashMap<CodeRef, usize> = [(at(12), 0), (at(28), 0)].into_iter().collect();
    let fn_names: HashMap<u32, String> = HashMap::new();
    let func_ref_map: HashMap<CodeRef, usize> = HashMap::new();
    let obj_names: Vec<String> = vec!["Obj0".into(); 4]; // index 3 valid
    let script_names: HashSet<String> = HashSet::new();
    let ctx = make_ctx(
        true,
        0,
        &vars,
        &vari_ref_map,
        &func_ref_map,
        &obj_names,
        &fn_names,
        &script_names,
        &CORE_MODULE.runtime_registry,
    );

    let (func, _) =
        translate_code_entry(&bytecode, "test_compound_2d", &ctx).expect("translation failed");

    // Collect (op, result_value_id) pairs to trace operand relationships.
    let insts: Vec<_> = func.insts.values().collect();

    // Find the SetIndex instruction.
    let set_index = insts.iter().find(|i| matches!(i.op, Op::SetIndex { .. }));
    assert!(
        set_index.is_some(),
        "expected SetIndex for compound 2D write; ops: {:?}",
        insts.iter().map(|i| &i.op).collect::<Vec<_>>()
    );

    let Op::SetIndex { index, value, .. } = &set_index.unwrap().op else {
        unreachable!()
    };

    // The index must be the constant 5 (original dim1), NOT the Add result.
    // GML integers arrive as Float(64) constants since Int32/Int16 now emit Float(64).
    let is_const_5 = |op: &Op| match op {
        Op::Const(reincarnate_core::ir::Constant::Int(5)) => true,
        Op::Const(reincarnate_core::ir::Constant::Float(f)) => *f == 5.0,
        _ => false,
    };
    let index_is_const_5 = insts
        .iter()
        .any(|i| i.result == Some(*index) && is_const_5(&i.op));
    assert!(index_is_const_5,
        "SetIndex index should be dim1=const(5), not the Add result; index={index:?}, ops={insts:?}");

    // The value must NOT be the constant 10 or 3 — it should be the Add result.
    let value_is_plain_const = insts
        .iter()
        .any(|i| i.result == Some(*value) && matches!(i.op, Op::Const(_)));
    assert!(
        !value_is_plain_const,
        "SetIndex value should be the Add result (sum), not a plain constant; value={value:?}"
    );
}

// -----------------------------------------------------------------------
// PushEnv / PopEnv — with-block post-continuation must be reachable
// -----------------------------------------------------------------------

/// Post-with code (instructions after PopEnv) must appear in the IR.
///
/// Before the fix, PopEnv's loop-back case emitted `br body_block` (an
/// unconditional loop-back), leaving the fall-through block unreachable.
/// After the fix, PopEnv always falls through to the next instruction so
/// that the post-with code is reachable.
///
/// Bytecode layout:
///   offset  0: PushI.i16 5              — target object
///   offset  4: PushEnv Branch(12)       — skip to PopEnv at offset 16
///   offset  8: PushI.i16 0              — body: push a value
///   offset 12: Popz                     — body: pop it
///   offset 16: PopEnv Branch(-8)        — loop-back sentinel (16-8=8 ≥ 0)
///   offset 20: PushI.i16 99             — post-with sentinel
///   offset 24: Popz                     — discard sentinel
///   offset 28: Ret
#[test]
fn test_popenv_fall_through_reaches_post_with_code() {
    fn popz_inst() -> Instruction {
        Instruction {
            offset: 0,
            opcode: Opcode::Popz,
            type1: DataType::Int16,
            type2: DataType::Double,
            operand: Operand::None,
        }
    }
    fn branch_inst(opcode: Opcode, byte_offset: i32) -> Instruction {
        Instruction {
            offset: 0,
            opcode,
            type1: DataType::Double,
            type2: DataType::Double,
            operand: Operand::Branch(byte_offset),
        }
    }

    // PushEnv Branch(12): skip body, target = offset 4+12=16 (PopEnv).
    // PopEnv Branch(-8): loop-back, sentinel = 16+(-8)=8 ≥ 0.
    let instructions = vec![
        pushi(5),                         // offset  0: push target
        branch_inst(Opcode::PushEnv, 12), // offset  4: skip to offset 16
        pushi(0),                         // offset  8: body push
        popz_inst(),                      // offset 12: body pop
        branch_inst(Opcode::PopEnv, -8),  // offset 16: loop-back to offset 8
        pushi(99),                        // offset 20: post-with sentinel
        popz_inst(),                      // offset 24: pop sentinel
        Instruction {
            // offset 28: Exit (void return)
            offset: 0,
            opcode: Opcode::Exit,
            type1: DataType::Double,
            type2: DataType::Double,
            operand: Operand::None,
        },
    ];
    let bytecode = encode(&instructions).expect("encode");

    let vars: Vec<(String, i32)> = vec![];
    let vari_ref_map: HashMap<CodeRef, usize> = HashMap::new();
    let fn_names: HashMap<u32, String> = HashMap::new();
    let func_ref_map: HashMap<CodeRef, usize> = HashMap::new();
    let obj_names: Vec<String> = vec![];
    let script_names: HashSet<String> = HashSet::new();
    let ctx = make_ctx(
        false,
        0,
        &vars,
        &vari_ref_map,
        &func_ref_map,
        &obj_names,
        &fn_names,
        &script_names,
        &GML_MODULE.runtime_registry,
    );

    let (func, extra_funcs) = translate_code_entry(&bytecode, "test_with_continuation", &ctx)
        .expect("translation failed");
    let ops = collect_ops(&func);

    // MakeClosure must appear (PushEnv → closure extraction).
    let has_make_closure = ops.iter().any(|op| matches!(op, Op::MakeClosure { .. }));
    assert!(
        has_make_closure,
        "MakeClosure must appear for with-block; ops: {ops:?}"
    );

    // withInstances intrinsic call must appear.
    let has_with_instances = ops.iter().any(|op| {
        matches!(op, Op::Call { func, .. }
            if gml_func_name(*func) == "GameMaker.Instance.withInstances")
    });
    assert!(
        has_with_instances,
        "withInstances intrinsic call must appear; ops: {ops:?}"
    );

    // An extra closure function must have been extracted.
    assert_eq!(
        extra_funcs.len(),
        1,
        "expected 1 closure function; got {}",
        extra_funcs.len()
    );
    assert_eq!(
        extra_funcs[0].method_kind,
        reincarnate_core::ir::func::MethodKind::Closure,
        "extra function must be MethodKind::Closure"
    );

    // Post-with sentinel (Const 99) must be reachable in the outer function.
    // GML integers arrive as Float(64) since Int32/Int16 now emit Float(64).
    let is_const_99 = |op: &Op| match op {
        Op::Const(reincarnate_core::ir::value::Constant::Int(99)) => true,
        Op::Const(reincarnate_core::ir::value::Constant::Float(f)) => *f == 99.0,
        _ => false,
    };
    let has_post_with_sentinel = ops.iter().any(is_const_99);
    assert!(
        has_post_with_sentinel,
        "post-with code (Const(99) sentinel) must be reachable; ops: {ops:?}"
    );
}

/// `argument[1]` push with 2D array encoding maps to `fb.param(1)`, not a
/// heap allocation or runtime lookup.
///
/// GMS1 encodes `argument[N]` as a 2D array read with `ref_type=0`:
///   PushI -1 (dim2), PushI N (dim1), Push.v.v argument
/// The translator must recognize this and map it to the Nth function parameter,
/// not emit an intrinsic call `Op::Call { func: "GameMaker.Instance.getField", ... }`.
#[test]
fn test_argument_2d_array_push_maps_to_param() {
    // offset 0: PushI.i -1     (dim2, don't care)   4 bytes
    // offset 4: PushI.i 1      (dim1 = argument[1]) 4 bytes
    // offset 8: Push.v.v arg   (2D array read)       8 bytes
    // offset 16: Ret                                  4 bytes
    let instructions = vec![
        pushi(-1),
        pushi(1),       // dim1 = 1 → argument index 1
        push_var(0, 0), // ref_type=0, instance=0 → 2D array
        ret_inst(),
    ];
    let bytecode = encode(&instructions).expect("encode");

    let vars: Vec<(String, i32)> = vec![("argument".into(), -2)]; // -2 = Builtin
                                                                  // Push.v.v is at decoded offset 8.
    let vari_ref_map: HashMap<CodeRef, usize> = [(at(8), 0)].into_iter().collect();
    let fn_names: HashMap<u32, String> = HashMap::new();
    let func_ref_map: HashMap<CodeRef, usize> = HashMap::new();
    let obj_names: Vec<String> = vec!["Obj0".into()];
    let script_names: HashSet<String> = HashSet::new();
    // No has_self; arg_count=0 (scan_implicit_args will detect argument[1]).
    let ctx = make_ctx(
        false,
        0,
        &vars,
        &vari_ref_map,
        &func_ref_map,
        &obj_names,
        &fn_names,
        &script_names,
        &GML_MODULE.runtime_registry,
    );

    let (func, _) = translate_code_entry(&bytecode, "test_fn", &ctx).expect("translation failed");
    let ops = collect_ops(&func);

    // Must NOT fall back to an intrinsic call (getField / getOn).
    let has_syscall = ops.iter().any(|op| {
        matches!(op, Op::Call { func, .. }
            if gml_func_name(*func) == "GameMaker.Instance.getField"
                || gml_func_name(*func) == "GameMaker.Instance.getOn")
    });
    assert!(
        !has_syscall,
        "argument[N] must map to param, not intrinsic call; ops: {ops:?}"
    );

    // The function must have been given 3 params (_rt, argument0, argument1)
    // because _rt is prepended as param 0 and scan_implicit_args detected argument[1].
    assert_eq!(
        func.sig.params.len(),
        3,
        "expected 3 params (_rt + argument0 + argument1) for implicit argument[1]"
    );
}

// -----------------------------------------------------------------------
// Self-field read (Push.v.v with instance=Own)
// -----------------------------------------------------------------------

/// Reading a self-field (instance=-1, Own) produces `GetField(self, "hp")`.
#[test]
fn test_self_field_read_emits_get_field() {
    let instructions = vec![push_var(-1, 0xA0), ret_inst()];
    let bytecode = encode(&instructions).expect("encode");

    let vars: Vec<(String, i32)> = vec![("hp".into(), -1)];
    let vari_ref_map: HashMap<CodeRef, usize> = [(at(0), 0)].into_iter().collect();
    let fn_names: HashMap<u32, String> = HashMap::new();
    let func_ref_map: HashMap<CodeRef, usize> = HashMap::new();
    let obj_names: Vec<String> = vec![];
    let script_names: HashSet<String> = HashSet::new();
    let ctx = make_ctx(
        true,
        0,
        &vars,
        &vari_ref_map,
        &func_ref_map,
        &obj_names,
        &fn_names,
        &script_names,
        &EMPTY_REGISTRY,
    );

    let (func, _) =
        translate_code_entry(&bytecode, "test_self_read", &ctx).expect("translation failed");
    let ops = collect_ops(&func);

    let has_get_field = ops
        .iter()
        .any(|op| matches!(op, Op::GetField { field, .. } if field == "hp"));
    assert!(
        has_get_field,
        "self-field read must produce GetField(\"hp\"); ops: {ops:?}"
    );

    let has_return_with_value = func
        .blocks
        .values()
        .any(|b| matches!(&b.terminator, Terminator::Return(Some(_))));
    assert!(has_return_with_value, "Ret must produce Return(Some(_))");
}

// -----------------------------------------------------------------------
// Self-field write (Pop.v.v with instance=Own)
// -----------------------------------------------------------------------

/// Writing a self-field: `self.hp = 100` emits SetField(self, "hp", 100).
#[test]
fn test_self_field_write_emits_set_field() {
    let instructions = vec![pushi(100), pop_var(-1, 0xA0), exit_inst()];
    let bytecode = encode(&instructions).expect("encode");

    let vars: Vec<(String, i32)> = vec![("hp".into(), -1)];
    let vari_ref_map: HashMap<CodeRef, usize> = [(at(4), 0)].into_iter().collect();
    let fn_names: HashMap<u32, String> = HashMap::new();
    let func_ref_map: HashMap<CodeRef, usize> = HashMap::new();
    let obj_names: Vec<String> = vec![];
    let script_names: HashSet<String> = HashSet::new();
    let ctx = make_ctx(
        true,
        0,
        &vars,
        &vari_ref_map,
        &func_ref_map,
        &obj_names,
        &fn_names,
        &script_names,
        &EMPTY_REGISTRY,
    );

    let (func, _) =
        translate_code_entry(&bytecode, "test_self_write", &ctx).expect("translation failed");
    let ops = collect_ops(&func);

    let has_set_field = ops
        .iter()
        .any(|op| matches!(op, Op::SetField { field, .. } if field == "hp"));
    assert!(
        has_set_field,
        "self-field write must produce SetField(\"hp\"); ops: {ops:?}"
    );
}

// -----------------------------------------------------------------------
// Function call (Call opcode)
// -----------------------------------------------------------------------

/// `Call show_debug_message(42)` emits `Op::Call`.
#[test]
fn test_call_opcode_emits_ir_call() {
    let instructions = vec![
        pushi(42),
        Instruction {
            offset: 0,
            opcode: Opcode::Call,
            type1: DataType::Int32,
            type2: DataType::Double,
            operand: Operand::Call {
                function_id: 0,
                argc: 1,
            },
        },
        Instruction {
            offset: 0,
            opcode: Opcode::Popz,
            type1: DataType::Variable,
            type2: DataType::Double,
            operand: Operand::None,
        },
        exit_inst(),
    ];
    let bytecode = encode(&instructions).expect("encode");

    let vars: Vec<(String, i32)> = vec![];
    let vari_ref_map: HashMap<CodeRef, usize> = HashMap::new();
    let fn_names: HashMap<u32, String> = [(0, "show_debug_message".to_string())]
        .into_iter()
        .collect();
    let func_ref_map: HashMap<CodeRef, usize> = [(at(4), 0)].into_iter().collect();
    let obj_names: Vec<String> = vec![];
    let script_names: HashSet<String> = HashSet::new();
    // Build a per-test module that registers the user function stub so
    // `call_named("show_debug_message", ...)` can resolve it to a FuncId.
    let mut call_module = Module::new("test_call".to_string());
    let rt_type_id_call = call_module.intern_type("GameRuntime");
    let rt_ty_call = reincarnate_core::ir::ty::Type::Instance(rt_type_id_call, vec![]);
    crate::register_gml_syscall_intrinsics(&mut call_module, rt_ty_call).unwrap();
    call_module
        .register_runtime(
            "show_debug_message".to_string(),
            reincarnate_core::ir::ty::FunctionSig::default(),
        )
        .unwrap();
    let call_registry = call_module.runtime_registry.clone();
    let ctx = make_ctx(
        false,
        0,
        &vars,
        &vari_ref_map,
        &func_ref_map,
        &obj_names,
        &fn_names,
        &script_names,
        &call_registry,
    );

    let (func, _) = translate_code_entry(&bytecode, "test_call", &ctx).expect("translation failed");
    let ops = collect_ops(&func);

    // Phase 3: `show_debug_message` is in STATEFUL_RUNTIME_FUNS, so the
    // translator prepends `_rt` as arg 0; the call therefore has 2 args
    // (the runtime handle followed by the original constant).
    let has_call = ops.iter().any(|op| {
        matches!(op, Op::Call { func, args }
            if call_module.functions.get(*func).map(|f| f.name.as_str()) == Some("show_debug_message")
                && args.len() == 2)
    });
    assert!(
        has_call,
        "Call opcode must produce Op::Call with correct name and 2 args (_rt + user arg); ops: {ops:?}"
    );
}

// -----------------------------------------------------------------------
// Arithmetic: Add, Sub, Mul
// -----------------------------------------------------------------------

#[test]
fn test_arithmetic_add_sub_mul() {
    fn sub_inst(type1: DataType) -> Instruction {
        Instruction {
            offset: 0,
            opcode: Opcode::Sub,
            type1,
            type2: DataType::Double,
            operand: Operand::None,
        }
    }
    fn mul_inst(type1: DataType) -> Instruction {
        Instruction {
            offset: 0,
            opcode: Opcode::Mul,
            type1,
            type2: DataType::Double,
            operand: Operand::None,
        }
    }

    let instructions = vec![
        pushi(3),
        pushi(5),
        add_inst(DataType::Double),
        pushi(10),
        pushi(2),
        sub_inst(DataType::Double),
        add_inst(DataType::Double),
        pushi(4),
        pushi(7),
        mul_inst(DataType::Double),
        add_inst(DataType::Double),
        ret_inst(),
    ];
    let bytecode = encode(&instructions).expect("encode");

    let vars: Vec<(String, i32)> = vec![];
    let vari_ref_map: HashMap<CodeRef, usize> = HashMap::new();
    let fn_names: HashMap<u32, String> = HashMap::new();
    let func_ref_map: HashMap<CodeRef, usize> = HashMap::new();
    let obj_names: Vec<String> = vec![];
    let script_names: HashSet<String> = HashSet::new();
    let ctx = make_ctx(
        false,
        0,
        &vars,
        &vari_ref_map,
        &func_ref_map,
        &obj_names,
        &fn_names,
        &script_names,
        &CORE_MODULE.runtime_registry,
    );

    let (func, _) =
        translate_code_entry(&bytecode, "test_arith", &ctx).expect("translation failed");
    let ops = collect_ops(&func);

    let add_count = ops
        .iter()
        .filter(|op| {
            matches!(op, Op::Call { func: f, .. }
                if CORE_MODULE.functions.get(*f).is_some_and(|fn_| fn_.name.starts_with("add_")))
        })
        .count();
    let sub_count = ops
        .iter()
        .filter(|op| {
            matches!(op, Op::Call { func: f, .. }
                if CORE_MODULE.functions.get(*f).is_some_and(|fn_| fn_.name.starts_with("sub_")))
        })
        .count();
    let mul_count = ops
        .iter()
        .filter(|op| {
            matches!(op, Op::Call { func: f, .. }
                if CORE_MODULE.functions.get(*f).is_some_and(|fn_| fn_.name.starts_with("mul_")))
        })
        .count();
    assert_eq!(add_count, 3, "expected 3 add builtin calls; ops: {ops:?}");
    assert_eq!(sub_count, 1, "expected 1 sub builtin call; ops: {ops:?}");
    assert_eq!(mul_count, 1, "expected 1 mul builtin call; ops: {ops:?}");
}

// -----------------------------------------------------------------------
// Comparison (Cmp)
// -----------------------------------------------------------------------

/// Translate `instructions` against the GML test module and return the function.
fn translate_gml(instructions: Vec<Instruction>) -> reincarnate_core::ir::func::Function {
    translate_gml_for(17, instructions)
}

/// Translate `instructions` as the input file of bytecode version `version`.
fn translate_gml_for(
    version: u8,
    instructions: Vec<Instruction>,
) -> reincarnate_core::ir::func::Function {
    translate_gml_on(
        version,
        Some(super::runner::Platform::Windows),
        instructions,
    )
}

/// Translate `instructions` as the input file of bytecode version `version`
/// whose runner is on `platform`.
fn translate_gml_on(
    version: u8,
    platform: Option<super::runner::Platform>,
    instructions: Vec<Instruction>,
) -> reincarnate_core::ir::func::Function {
    let bytecode = encode(&instructions).expect("encode");
    let vars: Vec<(String, i32)> = vec![];
    let vari_ref_map: HashMap<CodeRef, usize> = HashMap::new();
    let fn_names: HashMap<u32, String> = HashMap::new();
    let func_ref_map: HashMap<CodeRef, usize> = HashMap::new();
    let obj_names: Vec<String> = vec![];
    let script_names: HashSet<String> = HashSet::new();
    let mut ctx = make_ctx(
        false,
        0,
        &vars,
        &vari_ref_map,
        &func_ref_map,
        &obj_names,
        &fn_names,
        &script_names,
        &GML_MODULE.runtime_registry,
    );
    ctx.bytecode_version = datawin::BytecodeVersion(version);
    ctx.platform = platform;
    translate_code_entry(&bytecode, "test_gml", &ctx)
        .expect("translation failed")
        .0
}

/// The (callee name, args) of every `Op::Call` in `func`.
fn named_calls(func: &reincarnate_core::ir::func::Function) -> Vec<(&'static str, Vec<ValueId>)> {
    func.insts
        .values()
        .filter_map(|i| match &i.op {
            Op::Call { func: f, args } => Some((gml_func_name(*f), args.clone())),
            _ => None,
        })
        .collect()
}

/// The float constant that produced `v`, if it is one.
fn float_const_of(func: &reincarnate_core::ir::func::Function, v: ValueId) -> Option<f64> {
    func.insts.values().find_map(|i| match (&i.op, i.result) {
        (Op::Const(Constant::Float(f)), Some(r)) if r == v => Some(*f),
        _ => None,
    })
}

fn cmp_inst(
    kind: datawin::bytecode::types::ComparisonKind,
    type1: DataType,
    type2: DataType,
) -> Instruction {
    Instruction {
        offset: 0,
        opcode: Opcode::Cmp,
        type1,
        type2,
        operand: Operand::Comparison(kind),
    }
}

fn all_comparison_kinds() -> [datawin::bytecode::types::ComparisonKind; 6] {
    use datawin::bytecode::types::ComparisonKind;
    [
        ComparisonKind::Less,
        ComparisonKind::LessEqual,
        ComparisonKind::Equal,
        ComparisonKind::NotEqual,
        ComparisonKind::GreaterEqual,
        ComparisonKind::Greater,
    ]
}

/// A comparison of two numbers (Double, Int32 or Int16 in any combination)
/// calls the epsilon comparison of its kind with the runtime handle first and
/// the operands in push order (the left operand is the one pushed first).
/// Source: GameMaker-HTML5 Function_Maths.js `yyCompareVal`.
#[test]
fn test_number_cmp_calls_the_epsilon_comparison() {
    use datawin::bytecode::types::ComparisonKind;
    let name_of = |kind| match kind {
        ComparisonKind::Less => "eps_lt_f64",
        ComparisonKind::LessEqual => "eps_le_f64",
        ComparisonKind::Equal => "eps_eq_f64",
        ComparisonKind::NotEqual => "eps_ne_f64",
        ComparisonKind::GreaterEqual => "eps_ge_f64",
        ComparisonKind::Greater => "eps_gt_f64",
    };
    for kind in all_comparison_kinds() {
        for (t1, t2) in [
            (DataType::Double, DataType::Double),
            (DataType::Int32, DataType::Double),
            (DataType::Double, DataType::Int32),
            (DataType::Int32, DataType::Int32),
            (DataType::Int16, DataType::Int16),
        ] {
            let func = translate_gml(vec![
                pushi(1),
                pushi(2),
                cmp_inst(kind, t1, t2),
                popz_any(),
                exit_inst(),
            ]);
            let calls = named_calls(&func);
            assert_eq!(calls.len(), 1, "{kind:?} {t1:?} {t2:?}: {calls:?}");
            let (name, args) = &calls[0];
            assert_eq!(*name, name_of(kind), "{kind:?} {t1:?} {t2:?}");
            assert_eq!(args.len(), 3, "{kind:?} {t1:?} {t2:?}");
            assert_eq!(args[0], func.blocks[func.entry].params[0].value, "rt first");
            assert_eq!(float_const_of(&func, args[1]), Some(1.0), "left operand");
            assert_eq!(float_const_of(&func, args[2]), Some(2.0), "right operand");
        }
    }
}

/// The epsilon comparison bodies read the epsilon from the runtime instance
/// (`math_get_epsilon(_rt)`), never from a constant.
#[test]
fn test_epsilon_comparison_bodies_read_the_runtime_epsilon() {
    let (module, _) = crate::refuse::tests::gml_module();
    for kind in all_comparison_kinds() {
        let cmp_kind = match kind {
            datawin::bytecode::types::ComparisonKind::Less => CmpKind::Lt,
            datawin::bytecode::types::ComparisonKind::LessEqual => CmpKind::Le,
            datawin::bytecode::types::ComparisonKind::Equal => CmpKind::Eq,
            datawin::bytecode::types::ComparisonKind::NotEqual => CmpKind::Ne,
            datawin::bytecode::types::ComparisonKind::GreaterEqual => CmpKind::Ge,
            datawin::bytecode::types::ComparisonKind::Greater => CmpKind::Gt,
        };
        let name = crate::runtime_bodies::epsilon_comparison_name(cmp_kind);
        let f = &module.functions[module.runtime_registry[name]];
        let epsilon_reads: Vec<_> = f
            .insts
            .values()
            .filter_map(|i| match &i.op {
                Op::Call { func, args } => {
                    (module.functions[*func].name == "math_get_epsilon").then_some(args.clone())
                }
                _ => None,
            })
            .collect();
        assert_eq!(epsilon_reads.len(), 1, "{name}");
        assert_eq!(epsilon_reads[0], vec![f.blocks[f.entry].params[0].value]);
        assert!(
            f.insts
                .values()
                .all(|i| !matches!(&i.op, Op::Const(Constant::Float(v)) if *v == 0.00001)),
            "{name} hard-codes the default epsilon"
        );
        assert_eq!(f.sig.params.len(), 3, "{name}");
        assert_eq!(f.sig.return_ty, reincarnate_core::ir::ty::Type::Bool);
    }
}

/// A comparison of two strings is the target's string comparison, with no
/// epsilon (GameMaker-HTML5 `yyCompareVal`, string branch).
#[test]
fn test_string_cmp_is_a_plain_comparison() {
    let core_name = |kind| match kind {
        datawin::bytecode::types::ComparisonKind::Less => "cmp_lt",
        datawin::bytecode::types::ComparisonKind::LessEqual => "cmp_le",
        datawin::bytecode::types::ComparisonKind::Equal => "cmp_eq",
        datawin::bytecode::types::ComparisonKind::NotEqual => "cmp_ne",
        datawin::bytecode::types::ComparisonKind::GreaterEqual => "cmp_ge",
        datawin::bytecode::types::ComparisonKind::Greater => "cmp_gt",
    };
    for kind in all_comparison_kinds() {
        let func = translate_gml(vec![
            pushi(1),
            pushi(2),
            cmp_inst(kind, DataType::String, DataType::String),
            popz_any(),
            exit_inst(),
        ]);
        let calls = named_calls(&func);
        assert_eq!(calls.len(), 1, "{kind:?}: {calls:?}");
        assert_eq!(calls[0].0, core_name(kind));
        assert_eq!(calls[0].1.len(), 2);
    }
}

/// The result of a comparison is a Boolean stack slot (one unit), so a `Dup`
/// after it duplicates one slot.
#[test]
fn test_cmp_result_is_a_bool_slot() {
    use datawin::bytecode::types::ComparisonKind;
    let func = translate_gml(vec![
        pushi(1),
        pushi(2),
        cmp_inst(ComparisonKind::Less, DataType::Double, DataType::Double),
        Instruction {
            offset: 0,
            opcode: Opcode::Dup,
            type1: DataType::Bool,
            type2: DataType::Double,
            operand: Operand::Dup(0),
        },
        popz_any(),
        popz_any(),
        exit_inst(),
    ]);
    assert_eq!(named_calls(&func).len(), 1);
}

/// Operand pairs no source establishes stay refused, each naming the pair.
#[test]
fn test_unestablished_cmp_operand_pairs_are_errors() {
    for kind in all_comparison_kinds() {
        for (t1, t2) in [
            (DataType::Variable, DataType::Variable),
            (DataType::Variable, DataType::Double),
            (DataType::Int32, DataType::Variable),
            (DataType::String, DataType::Bool),
            (DataType::Bool, DataType::Bool),
            (DataType::Int64, DataType::Int64),
            (DataType::Float, DataType::Float),
        ] {
            let err = translate_expecting_error(binary_operands(t1, t2, cmp_inst(kind, t1, t2)));
            assert!(
                err.contains(&format!(
                    "Cmp {kind:?} on {t1:?} and {t2:?} operands is not translated"
                )),
                "{kind:?} {t1:?} {t2:?}: {err}"
            );
        }
    }
}

// -----------------------------------------------------------------------
// Conditional branch (Bf producing BrIf)
// -----------------------------------------------------------------------

#[test]
fn test_bf_produces_br_if() {
    fn branch_inst(opcode: Opcode, byte_offset: i32) -> Instruction {
        Instruction {
            offset: 0,
            opcode,
            type1: DataType::Double,
            type2: DataType::Double,
            operand: Operand::Branch(byte_offset),
        }
    }

    let instructions = vec![
        pushi(1),                    // offset  0: condition
        branch_inst(Opcode::Bf, 16), // offset  4: Bf → offset 20
        pushi(10),                   // offset  8: then value
        ret_inst(),                  // offset 12: return from then
        branch_inst(Opcode::B, 8),   // offset 16: B → offset 24 (skip else)
        pushi(20),                   // offset 20: else value
        ret_inst(),                  // offset 24: return from else
    ];
    let bytecode = encode(&instructions).expect("encode");

    let vars: Vec<(String, i32)> = vec![];
    let vari_ref_map: HashMap<CodeRef, usize> = HashMap::new();
    let fn_names: HashMap<u32, String> = HashMap::new();
    let func_ref_map: HashMap<CodeRef, usize> = HashMap::new();
    let obj_names: Vec<String> = vec![];
    let script_names: HashSet<String> = HashSet::new();
    let ctx = make_ctx(
        false,
        0,
        &vars,
        &vari_ref_map,
        &func_ref_map,
        &obj_names,
        &fn_names,
        &script_names,
        &EMPTY_REGISTRY,
    );

    let (func, _) = translate_code_entry(&bytecode, "test_bf", &ctx).expect("translation failed");
    let ops = collect_ops(&func);

    let has_br_if = func
        .blocks
        .values()
        .any(|b| matches!(&b.terminator, Terminator::BrIf { .. }));
    assert!(has_br_if, "Bf must produce BrIf; ops: {ops:?}");

    let return_count = func
        .blocks
        .values()
        .filter(|b| matches!(&b.terminator, Terminator::Return(Some(_))))
        .count();
    assert!(
        return_count >= 2,
        "both branches must return; got {return_count} returns; ops: {ops:?}"
    );
}

// -----------------------------------------------------------------------
// String constant push
// -----------------------------------------------------------------------

#[test]
fn test_push_string_constant() {
    use reincarnate_core::ir::value::Constant;

    let instructions = vec![
        Instruction {
            offset: 0,
            opcode: Opcode::Push,
            type1: DataType::String,
            type2: DataType::Double,
            operand: Operand::StringIndex(0),
        },
        ret_inst(),
    ];
    let bytecode = encode(&instructions).expect("encode");

    let vars: Vec<(String, i32)> = vec![];
    let vari_ref_map: HashMap<CodeRef, usize> = HashMap::new();
    let fn_names: HashMap<u32, String> = HashMap::new();
    let func_ref_map: HashMap<CodeRef, usize> = HashMap::new();
    let obj_names: Vec<String> = vec![];
    let script_names: HashSet<String> = HashSet::new();
    let string_table = vec!["hello".to_string()];
    let mut ctx = make_ctx(
        false,
        0,
        &vars,
        &vari_ref_map,
        &func_ref_map,
        &obj_names,
        &fn_names,
        &script_names,
        &EMPTY_REGISTRY,
    );
    ctx.string_table = &string_table;

    let (func, _) =
        translate_code_entry(&bytecode, "test_string", &ctx).expect("translation failed");
    let ops = collect_ops(&func);

    let has_hello = ops
        .iter()
        .any(|op| matches!(op, Op::Const(Constant::String(s)) if s == "hello"));
    assert!(
        has_hello,
        "Push.String must produce Const(String(\"hello\")); ops: {ops:?}"
    );
}

// -----------------------------------------------------------------------
// Float constant push
// -----------------------------------------------------------------------

#[test]
fn test_push_double_constant() {
    use reincarnate_core::ir::value::Constant;

    let instructions = vec![
        Instruction {
            offset: 0,
            opcode: Opcode::Push,
            type1: DataType::Double,
            type2: DataType::Double,
            operand: Operand::Double(2.75),
        },
        ret_inst(),
    ];
    let bytecode = encode(&instructions).expect("encode");

    let vars: Vec<(String, i32)> = vec![];
    let vari_ref_map: HashMap<CodeRef, usize> = HashMap::new();
    let fn_names: HashMap<u32, String> = HashMap::new();
    let func_ref_map: HashMap<CodeRef, usize> = HashMap::new();
    let obj_names: Vec<String> = vec![];
    let script_names: HashSet<String> = HashSet::new();
    let ctx = make_ctx(
        false,
        0,
        &vars,
        &vari_ref_map,
        &func_ref_map,
        &obj_names,
        &fn_names,
        &script_names,
        &EMPTY_REGISTRY,
    );

    let (func, _) =
        translate_code_entry(&bytecode, "test_double", &ctx).expect("translation failed");
    let ops = collect_ops(&func);

    let has_float = ops
        .iter()
        .any(|op| matches!(op, Op::Const(Constant::Float(v)) if (*v - 2.75).abs() < f64::EPSILON));
    assert!(
        has_float,
        "Push.Double must produce Const(Float(2.75)); ops: {ops:?}"
    );
}

// -----------------------------------------------------------------------
// Cases the translation does not handle are errors
// -----------------------------------------------------------------------

/// Translate `instructions` as a self-less script and return the error.
fn translate_expecting_error(instructions: Vec<Instruction>) -> String {
    translate_expecting_error_for(17, instructions)
}

/// Translate `instructions` as the input file of bytecode version `version`
/// and return the error.
fn translate_expecting_error_for(version: u8, instructions: Vec<Instruction>) -> String {
    translate_expecting_error_on(
        version,
        Some(super::runner::Platform::Windows),
        instructions,
    )
}

/// [`translate_expecting_error_for`] for a runner on `platform`.
fn translate_expecting_error_on(
    version: u8,
    platform: Option<super::runner::Platform>,
    instructions: Vec<Instruction>,
) -> String {
    let bytecode = encode(&instructions).expect("encode");
    let vars: Vec<(String, i32)> = vec![];
    let vari_ref_map: HashMap<CodeRef, usize> = HashMap::new();
    let fn_names: HashMap<u32, String> = HashMap::new();
    let func_ref_map: HashMap<CodeRef, usize> = HashMap::new();
    let obj_names: Vec<String> = vec![];
    let script_names: HashSet<String> = HashSet::new();
    let mut ctx = make_ctx(
        false,
        0,
        &vars,
        &vari_ref_map,
        &func_ref_map,
        &obj_names,
        &fn_names,
        &script_names,
        &GML_MODULE.runtime_registry,
    );
    ctx.bytecode_version = datawin::BytecodeVersion(version);
    ctx.platform = platform;
    match translate_code_entry(&bytecode, "test_error", &ctx) {
        Ok(_) => panic!("translation must fail"),
        Err(e) => e,
    }
}

fn break_inst(signal: u16) -> Instruction {
    Instruction {
        offset: 0,
        opcode: Opcode::Break,
        type1: DataType::Int16,
        type2: DataType::Double,
        operand: Operand::Break {
            signal,
            extra: None,
        },
    }
}

/// A PushEnv whose branch target is not a PopEnv of this code entry is not
/// translated as if the with-block were absent.
#[test]
fn test_unmatched_pushenv_is_an_error() {
    let err = translate_expecting_error(vec![
        pushi(5),
        Instruction {
            offset: 0,
            opcode: Opcode::PushEnv,
            type1: DataType::Double,
            type2: DataType::Double,
            operand: Operand::Branch(100),
        },
        exit_inst(),
    ]);
    assert!(err.contains("PushEnv"), "{err}");
}

/// `isstaticok` guards static initialisation; it is not evaluated as a constant.
#[test]
fn test_isstaticok_is_an_error() {
    let err = translate_expecting_error(vec![break_inst(0xFFFA), exit_inst()]);
    assert!(err.contains("isstaticok"), "{err}");
}

/// A Break signal the translator does not know is not emitted as a debug call.
#[test]
fn test_unknown_break_signal_is_an_error() {
    let err = translate_expecting_error(vec![break_inst(0xFF00), exit_inst()]);
    assert!(err.contains("unknown Break signal"), "{err}");
}

/// A call whose FUNC reference does not resolve has no name to call.
#[test]
fn test_unresolved_call_is_an_error() {
    let err = translate_expecting_error(vec![
        Instruction {
            offset: 0,
            opcode: Opcode::Call,
            type1: DataType::Int32,
            type2: DataType::Double,
            operand: Operand::Call {
                function_id: 7,
                argc: 0,
            },
        },
        exit_inst(),
    ]);
    assert!(err.contains("function id 7"), "{err}");
}

// -----------------------------------------------------------------------
// Cases the translator refuses
// -----------------------------------------------------------------------

/// Translate `instructions` with the given variable / function tables and return the error.
fn translate_tables_expecting_error(
    instructions: Vec<Instruction>,
    arg_count: u16,
    vars: &[(String, i32)],
    vari_ref_map: &HashMap<CodeRef, usize>,
    fn_names: &HashMap<u32, String>,
    func_ref_map: &HashMap<CodeRef, usize>,
) -> String {
    let bytecode = encode(&instructions).expect("encode");
    let obj_names: Vec<String> = vec![];
    let script_names: HashSet<String> = HashSet::new();
    let ctx = make_ctx(
        false,
        arg_count,
        vars,
        vari_ref_map,
        func_ref_map,
        &obj_names,
        fn_names,
        &script_names,
        &GML_MODULE.runtime_registry,
    );
    match translate_code_entry(&bytecode, "test_error", &ctx) {
        Ok(_) => panic!("translation must fail"),
        Err(e) => e,
    }
}

pub(super) fn conv_inst(from: DataType, to: DataType) -> Instruction {
    Instruction {
        offset: 0,
        opcode: Opcode::Conv,
        type1: from,
        type2: to,
        operand: Operand::None,
    }
}

fn popz_any() -> Instruction {
    Instruction {
        offset: 0,
        opcode: Opcode::Popz,
        type1: DataType::Variable,
        type2: DataType::Double,
        operand: Operand::None,
    }
}

/// Conv to Int32 of a Real is `real_to_int32_f64` (truncation toward zero in
/// the 32-bit range, `-2147483648` for everything else: results
/// `bc15-1.0.0.1255.tsv` ... `bc17-2024.13.tsv`, cases `toi.conv.d.i`); a Bool
/// is 1 or 0; an Int32 or Int16 is unchanged.
#[test]
fn test_conv_to_int32() {
    // Double -> Int32.
    let func = translate_gml(vec![
        pushi(1),
        conv_inst(DataType::Double, DataType::Int32),
        popz_any(),
        exit_inst(),
    ]);
    let calls = named_calls(&func);
    assert_eq!(calls.len(), 1, "{calls:?}");
    assert_eq!(calls[0].0, "real_to_int32_f64");
    assert_eq!(
        func.value_types[call_result(&func, "real_to_int32_f64")],
        reincarnate_core::ir::ty::Type::Float(64),
        "the result stays in the Real-typed slot of every Int32 value"
    );
    // Bool -> Int32: 1 or 0, selected by the Bool.
    let func = translate_gml(vec![
        pushi(1),
        conv_inst(DataType::Bool, DataType::Int32),
        popz_any(),
        exit_inst(),
    ]);
    let calls = named_calls(&func);
    assert_eq!(calls.len(), 1, "{calls:?}");
    assert_eq!(calls[0].0, "select");
    assert_eq!(float_const_of(&func, calls[0].1[1]), Some(1.0));
    assert_eq!(float_const_of(&func, calls[0].1[2]), Some(0.0));
    // Int32 / Int16 -> Int32: no operation.
    for from in [DataType::Int32, DataType::Int16] {
        let func = translate_gml(vec![
            pushi(1),
            conv_inst(from, DataType::Int32),
            popz_any(),
            exit_inst(),
        ]);
        assert!(named_calls(&func).is_empty());
        assert!(!func.insts.values().any(|i| matches!(i.op, Op::Cast(..))));
    }
}

/// Conv to Bool: a number is true when greater than 0.5 (GameMaker-HTML5
/// yyGetBool; the manual's `bool()`).
#[test]
fn test_conv_number_to_bool_is_greater_than_half() {
    for from in [DataType::Double, DataType::Int32, DataType::Int16] {
        let func = translate_gml(vec![
            pushi(1),
            conv_inst(from, DataType::Bool),
            popz_any(),
            exit_inst(),
        ]);
        let calls = named_calls(&func);
        assert_eq!(calls.len(), 1, "{from:?}: {calls:?}");
        assert_eq!(calls[0].0, "cmp_gt");
        assert_eq!(float_const_of(&func, calls[0].1[1]), Some(0.5));
    }
}

/// Conv of a whole number to String is its decimal digits.
#[test]
fn test_conv_whole_number_to_string() {
    use reincarnate_core::ir::inst::CastKind;
    for from in [DataType::Int32, DataType::Int16] {
        let func = translate_gml(vec![
            pushi(1),
            conv_inst(from, DataType::String),
            popz_any(),
            exit_inst(),
        ]);
        assert!(func.insts.values().any(|i| matches!(
            &i.op,
            Op::Cast(_, reincarnate_core::ir::ty::Type::String, CastKind::Coerce)
        )));
    }
}

/// Conversions no case covers stay refused.
#[test]
fn test_unestablished_conversions_are_errors() {
    for (from, to) in [
        (DataType::Variable, DataType::Int32),
        (DataType::Variable, DataType::Bool),
        (DataType::Variable, DataType::String),
        (DataType::Int64, DataType::Int32),
        (DataType::Int16, DataType::Int16),
        (DataType::Double, DataType::Int16),
        (DataType::Variable, DataType::Int64),
        (DataType::Bool, DataType::Bool),
        (DataType::String, DataType::Int64),
    ] {
        let mut code = match from {
            DataType::Variable => push_unknown(),
            _ => vec![pushi(1)],
        };
        code.extend([conv_inst(from, to), popz_any(), exit_inst()]);
        let err = translate_expecting_error(code);
        assert!(
            err.contains(&format!("Conv {from:?} to {to:?} is not translated")),
            "{from:?}->{to:?}: {err}"
        );
    }
}

/// Arithmetic on a Variable of unknown type has no translation.
#[test]
fn test_variable_arithmetic_is_an_error() {
    let err = translate_expecting_error(binary_arith(
        Opcode::Add,
        DataType::Variable,
        DataType::Variable,
    ));
    assert!(err.contains("Variable-typed operand"), "{err}");
}

/// `opcode` on two operands: the number 1 or 2, or an unknown value for a Variable.
fn binary_arith(opcode: Opcode, type1: DataType, type2: DataType) -> Vec<Instruction> {
    binary_operands(
        type1,
        type2,
        Instruction {
            offset: 0,
            opcode,
            type1,
            type2,
            operand: Operand::None,
        },
    )
}

fn binary_operands(type1: DataType, type2: DataType, operation: Instruction) -> Vec<Instruction> {
    let operand = |ty: DataType, value: i16| match ty {
        DataType::Variable => push_unknown(),
        _ => vec![pushi(value)],
    };
    let mut code = operand(type2, 1);
    code.extend(operand(type1, 2));
    code.extend([operation, popz_any(), exit_inst()]);
    code
}

/// One operand of unknown type is enough to refuse the operation.
#[test]
fn test_mixed_int32_variable_arithmetic_is_an_error() {
    for (t1, t2) in [
        (DataType::Int32, DataType::Variable),
        (DataType::Double, DataType::Variable),
        (DataType::Double, DataType::String),
    ] {
        let err = translate_expecting_error(binary_arith(Opcode::Add, t1, t2));
        assert!(
            err.contains("Variable-typed operand")
                || err.contains("mixed operand types")
                || err.contains("is not translated"),
            "{t1:?}/{t2:?}: {err}"
        );
    }
}

/// Operations on two operands of a type no case covers are refused:
/// `Int16`, `Bool`, and the `Int32` `Div` and `Mod`.
#[test]
fn test_non_double_arithmetic_is_an_error() {
    for t in [DataType::Int16, DataType::Bool] {
        for op in [
            Opcode::Add,
            Opcode::Sub,
            Opcode::Mul,
            Opcode::Div,
            Opcode::Mod,
        ] {
            let err = translate_expecting_error(binary_arith(op, t, t));
            assert!(err.contains("is not translated"), "{op:?}/{t:?}: {err}");
        }
    }
    for op in [Opcode::Div, Opcode::Mod] {
        let err = translate_expecting_error(binary_arith(op, DataType::Int32, DataType::Int32));
        assert!(
            err.contains(&format!("{op:?} on Int32 operands is not translated")),
            "{op:?}: {err}"
        );
    }
    let err = translate_expecting_error(binary_arith(
        Opcode::Sub,
        DataType::String,
        DataType::String,
    ));
    assert!(err.contains("is not translated"), "{err}");
}

/// A Double combined with an Int32 or Int16 operand (either order) is f64
/// arithmetic: the whole number is promoted (Underanalyzer `BinaryResultWith`).
#[test]
fn test_double_with_whole_number_operands_is_f64_arithmetic() {
    for (op, name) in [
        (Opcode::Add, "add_f64"),
        (Opcode::Sub, "sub_f64"),
        (Opcode::Mul, "mul_f64"),
        (Opcode::Div, "div_f64"),
        (Opcode::Mod, "rem_f64"),
    ] {
        for (t1, t2) in [
            (DataType::Double, DataType::Int32),
            (DataType::Int32, DataType::Double),
            (DataType::Double, DataType::Int16),
            (DataType::Int16, DataType::Double),
        ] {
            let func = translate_gml(binary_arith(op, t1, t2));
            let calls = named_calls(&func);
            assert_eq!(calls.len(), 1, "{op:?} {t1:?} {t2:?}");
            assert_eq!(calls[0].0, name, "{op:?} {t1:?} {t2:?}");
        }
    }
}

/// Operand pairs no case covers stay refused with a message naming the reason.
#[test]
fn test_unestablished_arithmetic_operand_pairs_are_errors() {
    for (t1, t2, reason) in [
        (DataType::Int16, DataType::Int32, "mixed operand types"),
        (
            DataType::Variable,
            DataType::Double,
            "Variable-typed operand",
        ),
        (
            DataType::Double,
            DataType::Variable,
            "Variable-typed operand",
        ),
        (DataType::Int64, DataType::Double, "mixed operand types"),
        (DataType::Float, DataType::Double, "mixed operand types"),
        (DataType::Bool, DataType::Double, "with a Bool operand"),
    ] {
        let err = translate_expecting_error(binary_arith(Opcode::Add, t1, t2));
        assert!(err.contains(reason), "{t1:?}/{t2:?}: {err}");
    }
}

/// The emitted code has no single-precision rounding, so Float (f32)
/// operations are not translated.
#[test]
fn test_float_arithmetic_is_an_error() {
    let err =
        translate_expecting_error(binary_arith(Opcode::Add, DataType::Float, DataType::Float));
    assert!(err.contains("Float (single-precision)"), "{err}");
}

/// A branch to something that is not a decoded instruction is an error, not a
/// branch that is dropped.
#[test]
fn test_branch_to_undecoded_target_is_an_error() {
    let err = translate_expecting_error(vec![
        Instruction {
            offset: 0,
            opcode: Opcode::B,
            type1: DataType::Double,
            type2: DataType::Double,
            operand: Operand::Branch(4000),
        },
        exit_inst(),
    ]);
    assert!(err.contains("neither a decoded instruction"), "{err}");
}

fn push_double(v: f64) -> Instruction {
    Instruction {
        offset: 0,
        opcode: Opcode::Push,
        type1: DataType::Double,
        type2: DataType::Double,
        operand: Operand::Double(v),
    }
}

/// Translate a script that pushes `pushes` (each paired with its encoded size
/// in bytes) and calls `@@NewGMLArray@@` with one argument per push, then
/// discards the result. Returns the function and the `ArrayInit` result value.
fn translate_array_literal(
    pushes: Vec<(Instruction, usize)>,
) -> (
    reincarnate_core::ir::func::Function,
    reincarnate_core::ir::value::ValueId,
) {
    let argc = pushes.len() as u16;
    // The Call follows the pushes; its address resolves to FUNC entry 0.
    let call_offset: usize = pushes.iter().map(|(_, size)| size).sum();
    let mut instructions: Vec<Instruction> = pushes.into_iter().map(|(i, _)| i).collect();
    instructions.push(Instruction {
        offset: 0,
        opcode: Opcode::Call,
        type1: DataType::Int32,
        type2: DataType::Double,
        operand: Operand::Call {
            function_id: 0,
            argc,
        },
    });
    instructions.push(popz_any());
    instructions.push(exit_inst());
    let bytecode = encode(&instructions).expect("encode");

    let vars: Vec<(String, i32)> = vec![];
    let vari_ref_map: HashMap<CodeRef, usize> = HashMap::new();
    let fn_names: HashMap<u32, String> = [(0, "@@NewGMLArray@@".to_string())].into_iter().collect();
    let func_ref_map: HashMap<CodeRef, usize> = [(at(call_offset as u32), 0)].into_iter().collect();
    let obj_names: Vec<String> = vec![];
    let script_names: HashSet<String> = HashSet::new();
    let ctx = make_ctx(
        false,
        0,
        &vars,
        &vari_ref_map,
        &func_ref_map,
        &obj_names,
        &fn_names,
        &script_names,
        &EMPTY_REGISTRY,
    );
    let (func, _) =
        translate_code_entry(&bytecode, "test_array", &ctx).expect("translation failed");
    let inits: Vec<_> = func
        .insts
        .values()
        .filter(|i| matches!(i.op, Op::ArrayInit(_)))
        .collect();
    assert_eq!(inits.len(), 1, "exactly one ArrayInit expected");
    let result = inits[0].result.expect("ArrayInit has a result");
    assert!(
        !collect_ops(&func)
            .iter()
            .any(|op| matches!(op, Op::Call { .. })),
        "the literal must not be emitted as a call"
    );
    (func, result)
}

/// The constant defining `v`, as a number.
fn const_number(
    func: &reincarnate_core::ir::func::Function,
    v: reincarnate_core::ir::value::ValueId,
) -> f64 {
    use reincarnate_core::ir::value::Constant;
    let def = func
        .insts
        .values()
        .find(|i| i.result == Some(v))
        .unwrap_or_else(|| panic!("no instruction defines {v:?}"));
    match &def.op {
        Op::Const(Constant::Int(n)) => *n as f64,
        Op::Const(Constant::Float(f)) => *f,
        other => panic!("{v:?} is not a numeric constant: {other:?}"),
    }
}

fn array_elements(
    func: &reincarnate_core::ir::func::Function,
    result: reincarnate_core::ir::value::ValueId,
) -> Vec<reincarnate_core::ir::value::ValueId> {
    func.insts
        .values()
        .find_map(|i| match &i.op {
            Op::ArrayInit(elems) if i.result == Some(result) => Some(elems.clone()),
            _ => None,
        })
        .expect("ArrayInit")
}

/// `[1, 2, 3]`: GML pushes the elements last to first, so the last element is
/// pushed first and the element list must come out in source order.
#[test]
fn test_new_gml_array_preserves_element_order() {
    // Pushed 3, 2, 1 — the literal is `[1, 2, 3]`.
    let (func, result) = translate_array_literal(vec![(pushi(3), 4), (pushi(2), 4), (pushi(1), 4)]);
    let elems = array_elements(&func, result);
    let values: Vec<f64> = elems.iter().map(|&e| const_number(&func, e)).collect();
    assert_eq!(values, vec![1.0, 2.0, 3.0]);
}

/// `[]` lowers to an empty `ArrayInit`.
#[test]
fn test_new_gml_array_empty_literal() {
    let (func, result) = translate_array_literal(vec![]);
    assert!(array_elements(&func, result).is_empty());
}

/// The element type is a solvable variable, not `Value`: the elements' own
/// types are neither discarded nor forced to agree at translation time.
#[test]
fn test_new_gml_array_element_type_is_an_inference_variable() {
    use reincarnate_core::ir::ty::Type;
    // Mixed element kinds: `[1, 2.75]`, pushed last to first.
    let (func, result) = translate_array_literal(vec![(push_double(2.75), 12), (pushi(1), 4)]);
    let elems = array_elements(&func, result);
    assert_eq!(elems.len(), 2);
    assert_eq!(const_number(&func, elems[0]), 1.0);
    assert_eq!(const_number(&func, elems[1]), 2.75);
    match &func.value_types[result] {
        Type::Array(elem) => assert!(
            matches!(**elem, Type::InferVar(_)),
            "element type must be an inference variable, got {elem:?}"
        ),
        other => panic!("array literal must be typed Array(_), got {other:?}"),
    }
}

/// A write to `argumentN` cannot be seen by later reads of the argument.
#[test]
fn test_argument_write_is_an_error() {
    let vars: Vec<(String, i32)> = vec![("argument0".into(), -1)];
    // pushi at offset 0 (4 bytes); the Pop.v.v is at offset 4.
    let vari_ref_map: HashMap<CodeRef, usize> = [(at(4), 0)].into_iter().collect();
    let err = translate_tables_expecting_error(
        vec![pushi(1), pop_var(-1, 0xA0), exit_inst()],
        1,
        &vars,
        &vari_ref_map,
        &HashMap::new(),
        &HashMap::new(),
    );
    assert!(err.contains("assignment to a function argument"), "{err}");
}

/// `argument_count` indexes the whole argument list, which the rest parameter
/// does not hold when the function has formal argument parameters.
#[test]
fn test_argument_count_with_formal_parameters_is_an_error() {
    let vars: Vec<(String, i32)> = vec![("argument_count".into(), -1)];
    let vari_ref_map: HashMap<CodeRef, usize> = [(at(0), 0)].into_iter().collect();
    let err = translate_tables_expecting_error(
        vec![push_var(-1, 0xA0), popz_any(), exit_inst()],
        1,
        &vars,
        &vari_ref_map,
        &HashMap::new(),
        &HashMap::new(),
    );
    assert!(err.contains("variadic argument list"), "{err}");
}

/// A pointer constant has no IR representation.
#[test]
fn test_pointer_constant_is_an_error() {
    let vars: Vec<(String, i32)> = vec![("pointer_null".into(), -1)];
    let vari_ref_map: HashMap<CodeRef, usize> = [(at(0), 0)].into_iter().collect();
    let err = translate_tables_expecting_error(
        vec![push_var(-1, 0xA0), popz_any(), exit_inst()],
        0,
        &vars,
        &vari_ref_map,
        &HashMap::new(),
        &HashMap::new(),
    );
    assert!(err.contains("pointer constant"), "{err}");
}

/// Writes to a builtin the manual states is single precision are refused:
/// the IR cannot round to float32.
#[test]
fn test_single_precision_builtin_write_is_an_error() {
    for name in super::variable_access::SINGLE_PRECISION_BUILTINS {
        for instance in [-1, -5] {
            let vars: Vec<(String, i32)> = vec![((*name).into(), instance as i32)];
            let vari_ref_map: HashMap<CodeRef, usize> = [(at(4), 0)].into_iter().collect();
            let err = translate_tables_expecting_error(
                vec![pushi(1), pop_var(instance, 0xA0), exit_inst()],
                0,
                &vars,
                &vari_ref_map,
                &HashMap::new(),
                &HashMap::new(),
            );
            assert!(
                err.contains(&format!("write to {name} (a single precision")),
                "{name}: {err}"
            );
        }
    }
}

/// The builtins whose precision the manual does not state are not refused.
#[test]
fn test_unstated_precision_builtin_is_not_in_the_refused_set() {
    for name in ["image_angle", "image_alpha", "phy_col_normal_x"] {
        assert!(
            !super::variable_access::SINGLE_PRECISION_BUILTINS.contains(&name),
            "{name}"
        );
    }
}

/// The runtime refuses computed-name writes to the same builtins the translator refuses
/// constant-name writes to, so the runtime's copy of the list must be the translator's.
#[test]
fn test_runtime_single_precision_builtins_match_the_translator_list() {
    use std::collections::BTreeSet;
    let source = include_str!("../../../../../runtime/gamemaker/ts/gamemaker/constants.ts");
    let after_decl = source
        .split_once("SINGLE_PRECISION_BUILTINS: ReadonlySet<string> = new Set([")
        .expect("constants.ts declares SINGLE_PRECISION_BUILTINS")
        .1;
    let list = after_decl
        .split_once("])")
        .expect("the SINGLE_PRECISION_BUILTINS array literal ends")
        .0;
    let runtime: Vec<&str> = list
        .split('"')
        .enumerate()
        .filter(|(i, _)| i % 2 == 1)
        .map(|(_, s)| s)
        .collect();
    let runtime_set: BTreeSet<&str> = runtime.iter().copied().collect();
    assert_eq!(
        runtime.len(),
        runtime_set.len(),
        "constants.ts SINGLE_PRECISION_BUILTINS lists a name twice"
    );
    let translator: BTreeSet<&str> = super::variable_access::SINGLE_PRECISION_BUILTINS
        .iter()
        .copied()
        .collect();
    assert_eq!(
        runtime_set, translator,
        "constants.ts SINGLE_PRECISION_BUILTINS differs from the translator's list"
    );
}

// -----------------------------------------------------------------------
// with-body closure parameter layout
// -----------------------------------------------------------------------

/// Inside a `with` body, a self-field read (`hp`) reads the iteration target,
/// which is the closure's first parameter (`_self`), not the `_rt` capture.
///
/// Bytecode layout:
///   offset  0: PushI 5                  -- with target
///   offset  4: PushEnv -> 20
///   offset  8: Push.v.v hp (self)
///   offset 16: Popz
///   offset 20: PopEnv -> 8
///   offset 24: Exit
/// (the body is instructions 8..20; PopEnv is at 20)
#[test]
fn test_with_body_self_field_read_uses_iteration_target() {
    let branch = |opcode, byte_offset| Instruction {
        offset: 0,
        opcode,
        type1: DataType::Double,
        type2: DataType::Double,
        operand: Operand::Branch(byte_offset),
    };
    let instructions = vec![
        pushi(5),
        branch(Opcode::PushEnv, 16),
        push_var(-1, 0xA0),
        popz_any(),
        branch(Opcode::PopEnv, -12),
        exit_inst(),
    ];
    let bytecode = encode(&instructions).expect("encode");
    let vars: Vec<(String, i32)> = vec![("hp".into(), -1)];
    let vari_ref_map: HashMap<CodeRef, usize> = [(at(8), 0)].into_iter().collect();
    let fn_names: HashMap<u32, String> = HashMap::new();
    let func_ref_map: HashMap<CodeRef, usize> = HashMap::new();
    let obj_names: Vec<String> = vec![];
    let script_names: HashSet<String> = HashSet::new();
    let ctx = make_ctx(
        true,
        0,
        &vars,
        &vari_ref_map,
        &func_ref_map,
        &obj_names,
        &fn_names,
        &script_names,
        &GML_MODULE.runtime_registry,
    );
    let (_, extra) =
        translate_code_entry(&bytecode, "test_with_self", &ctx).expect("translation failed");
    assert_eq!(extra.len(), 1, "expected the with-body closure");
    let body = &extra[0];
    let object = body
        .insts
        .values()
        .find_map(|i| match &i.op {
            Op::GetField { object, field } if field == "hp" => Some(*object),
            _ => None,
        })
        .expect("the with-body must read self.hp");
    let self_param = body.blocks[body.entry].params[0].value;
    assert_eq!(
        body.value_names.get(&self_param).map(String::as_str),
        Some("_self"),
        "param 0 of a with-body closure is _self"
    );
    assert_eq!(
        object,
        self_param,
        "self.hp inside a with-body must read the iteration target (param 0, _self), not {:?}",
        body.value_names.get(&object)
    );
}

// -----------------------------------------------------------------------
// Function references
// -----------------------------------------------------------------------

/// A `Push` whose address is a FUNC-chunk occurrence is a function reference,
/// not the number its operand bits decode to. Used as a value it is refused,
/// never translated as a float constant.
#[test]
fn test_function_reference_push_is_refused_not_a_float() {
    let instructions = vec![
        Instruction {
            offset: 0,
            opcode: Opcode::Push,
            type1: DataType::Int32,
            type2: DataType::Double,
            operand: Operand::Int32(0x0123_4567),
        },
        popz_any(),
        exit_inst(),
    ];
    let bytecode = encode(&instructions).expect("encode");
    let vars: Vec<(String, i32)> = vec![];
    let vari_ref_map: HashMap<CodeRef, usize> = HashMap::new();
    let fn_names: HashMap<u32, String> =
        [(0, "gml_Script_anon_f".to_string())].into_iter().collect();
    let func_ref_map: HashMap<CodeRef, usize> = [(at(0), 0)].into_iter().collect();
    let obj_names: Vec<String> = vec![];
    let script_names: HashSet<String> = HashSet::new();
    let ctx = make_ctx(
        false,
        0,
        &vars,
        &vari_ref_map,
        &func_ref_map,
        &obj_names,
        &fn_names,
        &script_names,
        &EMPTY_REGISTRY,
    );
    let err = translate_code_entry(&bytecode, "test_fn_ref", &ctx)
        .expect_err("a function reference used as a value must be refused");
    assert!(
        err.contains("gml_Script_anon_f") && err.contains("not translated"),
        "unexpected error: {err}"
    );
}

// -----------------------------------------------------------------------
// 64-bit bitwise operations
// -----------------------------------------------------------------------

fn push_i64(v: i64) -> Instruction {
    Instruction {
        offset: 0,
        opcode: Opcode::Push,
        type1: DataType::Int64,
        type2: DataType::Double,
        operand: Operand::Int64(v),
    }
}

/// A bitwise instruction; `type1` is the right operand's type, `type2` the left's.
fn bitwise_inst(opcode: Opcode, type1: DataType, type2: DataType) -> Instruction {
    Instruction {
        offset: 0,
        opcode,
        type1,
        type2,
        operand: Operand::None,
    }
}

/// The result of the one call to the builtin `name` in `func`.
fn call_result(func: &reincarnate_core::ir::func::Function, name: &str) -> ValueId {
    let mut found = func.insts.values().filter_map(|i| match &i.op {
        Op::Call { func: f, .. } if gml_func_name(*f) == name => i.result,
        _ => None,
    });
    let result = found.next().unwrap_or_else(|| panic!("no call to {name}"));
    assert!(found.next().is_none(), "more than one call to {name}");
    result
}

fn int64_const_of(func: &reincarnate_core::ir::func::Function, v: ValueId) -> Option<i64> {
    func.insts.values().find_map(|i| match (&i.op, i.result) {
        (Op::Const(Constant::Int64(n)), Some(r)) if r == v => Some(*n),
        _ => None,
    })
}

fn coerce_targets(
    func: &reincarnate_core::ir::func::Function,
) -> Vec<reincarnate_core::ir::ty::Type> {
    use reincarnate_core::ir::inst::CastKind;
    func.insts
        .values()
        .filter_map(|i| match &i.op {
            Op::Cast(_, ty, CastKind::Coerce) => Some(ty.clone()),
            _ => None,
        })
        .collect()
}

/// `And`, `Or` and `Xor` on two `Int64` operands are the 64-bit builtins: the
/// operands keep all their bits (a value above 2^32 and one above 2^53), and
/// the result is an `Int(64)`, not truncated through a 32-bit builtin.
#[test]
fn test_int64_and_or_xor_are_64_bit() {
    use reincarnate_core::ir::ty::Type;
    for (opcode, builtin) in [
        (Opcode::And, "bitand_i64"),
        (Opcode::Or, "bitor_i64"),
        (Opcode::Xor, "bitxor_i64"),
    ] {
        let func = translate_gml(vec![
            push_i64(0x1234_5678_9ABC_DEF0),
            push_i64(0x00FF_00FF_00FF_00FF),
            bitwise_inst(opcode, DataType::Int64, DataType::Int64),
            popz_any(),
            exit_inst(),
        ]);
        let calls = named_calls(&func);
        assert_eq!(calls.len(), 1, "{opcode:?}: {calls:?}");
        assert_eq!(calls[0].0, builtin);
        assert_eq!(
            int64_const_of(&func, calls[0].1[0]),
            Some(0x1234_5678_9ABC_DEF0)
        );
        assert_eq!(
            int64_const_of(&func, calls[0].1[1]),
            Some(0x00FF_00FF_00FF_00FF)
        );
        assert_eq!(func.value_types[call_result(&func, builtin)], Type::Int(64));
        assert!(coerce_targets(&func).is_empty());
    }
}

/// `And Int32 Int64` (the right operand an Int32, the left an Int64 from a
/// push): the Int64 left operand is not truncated, and the Int32 operand is
/// widened exactly (ToInt32 of its whole value, then to 64 bits).
#[test]
fn test_int32_with_int64_operand_is_computed_at_64_bits() {
    use reincarnate_core::ir::ty::Type;
    let func = translate_gml(vec![
        push_i64(0x1_0000_00FF),
        pushi(0x0F),
        bitwise_inst(Opcode::And, DataType::Int32, DataType::Int64),
        popz_any(),
        exit_inst(),
    ]);
    let calls = named_calls(&func);
    assert_eq!(calls.len(), 1, "{calls:?}");
    assert_eq!(calls[0].0, "bitand_i64");
    assert_eq!(int64_const_of(&func, calls[0].1[0]), Some(0x1_0000_00FF));
    assert_eq!(coerce_targets(&func), vec![Type::Int(32), Type::Int(64)]);
    assert_eq!(
        func.value_types[calls[0].1[1]],
        Type::Int(64),
        "the Int32 operand is widened to Int(64)"
    );
    assert_eq!(
        func.value_types[call_result(&func, "bitand_i64")],
        Type::Int(64)
    );

    // The same with the operands the other way around.
    let func = translate_gml(vec![
        pushi(0x0F),
        push_i64(0x1_0000_00FF),
        bitwise_inst(Opcode::Or, DataType::Int64, DataType::Int32),
        popz_any(),
        exit_inst(),
    ]);
    let calls = named_calls(&func);
    assert_eq!(calls.len(), 1, "{calls:?}");
    assert_eq!(calls[0].0, "bitor_i64");
    assert_eq!(func.value_types[calls[0].1[0]], Type::Int(64));
    assert_eq!(int64_const_of(&func, calls[0].1[1]), Some(0x1_0000_00FF));
}

/// An operand that does not convert to 64 bits exactly is an error.
#[test]
fn test_int64_bitwise_with_a_real_operand_is_an_error() {
    let err = translate_expecting_error(vec![
        push_i64(1),
        push_double(2.5),
        bitwise_inst(Opcode::And, DataType::Double, DataType::Int64),
        popz_any(),
        exit_inst(),
    ]);
    assert!(
        err.contains("only an Int32, Int16 or Int64 operand converts to 64 bits exactly"),
        "{err}"
    );
}

/// `Not` is `!` on a Bool, the 64-bit complement on an Int64 and the
/// complement of a whole number on an Int32; any other type is an error.
#[test]
fn test_not_by_operand_type() {
    use reincarnate_core::ir::ty::Type;
    let not = |dt| Instruction {
        offset: 0,
        opcode: Opcode::Not,
        type1: dt,
        type2: dt,
        operand: Operand::None,
    };
    let func = translate_gml(vec![
        push_i64(5),
        not(DataType::Int64),
        popz_any(),
        exit_inst(),
    ]);
    let calls = named_calls(&func);
    assert_eq!(calls.len(), 1);
    assert_eq!(calls[0].0, "bitnot_i64");
    assert_eq!(
        func.value_types[call_result(&func, "bitnot_i64")],
        Type::Int(64)
    );

    let func = translate_gml(vec![pushi(1), not(DataType::Bool), popz_any(), exit_inst()]);
    assert_eq!(named_calls(&func)[0].0, "not_bool");

    let func = translate_gml(vec![
        pushi(1),
        not(DataType::Int32),
        popz_any(),
        exit_inst(),
    ]);
    assert_eq!(named_calls(&func)[0].0, "bitnot_i32");
    assert_eq!(coerce_targets(&func), vec![Type::Int(32), Type::Float(64)]);

    let err = translate_expecting_error(vec![
        push_double(1.5),
        not(DataType::Double),
        popz_any(),
        exit_inst(),
    ]);
    assert!(err.contains("Not on a Double operand"), "{err}");
}

/// A whole number converts to `Int64` exactly; a Real does not translate.
/// An `Int64` converts to a Real (and to a variable, which holds numbers).
#[test]
fn test_conv_with_int64() {
    use reincarnate_core::ir::ty::Type;
    for from in [DataType::Int32, DataType::Int16] {
        let func = translate_gml(vec![
            pushi(1),
            conv_inst(from, DataType::Int64),
            popz_any(),
            exit_inst(),
        ]);
        assert_eq!(coerce_targets(&func), vec![Type::Int(32), Type::Int(64)]);
    }
    for to in [DataType::Double, DataType::Variable] {
        let func = translate_gml(vec![
            push_i64(5_000_000_000),
            conv_inst(DataType::Int64, to),
            popz_any(),
            exit_inst(),
        ]);
        assert_eq!(
            coerce_targets(&func),
            vec![Type::Float(64)],
            "Int64 to {to:?}"
        );
    }
}

// -----------------------------------------------------------------------
// Operators checked against the runner results
//
// Cases are cited as `<result file>` `<case id>`: the second column of
// `docs/gamemaker-runner-probes/results/<result file>`. `runner_results.rs`
// checks every case of every file end to end; the tests here pin the shape of
// the translation and of each refusal.
// -----------------------------------------------------------------------

/// Instructions that leave a value the translator cannot prove constant on the
/// stack: the Boolean of a comparison, as a Double.
fn non_constant_double() -> Vec<Instruction> {
    use datawin::bytecode::types::ComparisonKind;
    vec![
        pushi(1),
        pushi(2),
        cmp_inst(ComparisonKind::Less, DataType::Double, DataType::Double),
        conv_inst(DataType::Bool, DataType::Double),
    ]
}

/// `pushi 1`, `right...`, then the instruction: the right operand is built by
/// `right`.
fn binary_with_right(
    opcode: Opcode,
    type1: DataType,
    type2: DataType,
    right: Vec<Instruction>,
) -> Vec<Instruction> {
    let mut out = vec![pushi(1)];
    out.extend(right);
    out.push(Instruction {
        offset: 0,
        opcode,
        type1,
        type2,
        operand: Operand::None,
    });
    out.push(popz_any());
    out.push(exit_inst());
    out
}

/// `Add`, `Sub` and `Mul` of two Int32 operands wrap at 32 bits.
///
/// - `bc15-1.0.0.1255.tsv` ... `bc17-2024.13.tsv`, `arith.add.i.i 2147483647i 1i`
///   (`-2147483648`), `arith.sub.i.i -2147483648i 1i` (`2147483647`),
///   `arith.mul.i.i 65536i 65536i` (`0`), `arith.add.i.i 32767i 1i` (`32768`).
#[test]
fn test_int32_add_sub_mul_wrap_at_32_bits() {
    use reincarnate_core::ir::ty::Type;
    for version in [15, 16, 17] {
        for (opcode, builtin) in [
            (Opcode::Add, "add_i32"),
            (Opcode::Sub, "sub_i32"),
            (Opcode::Mul, "mul_i32"),
        ] {
            let func = translate_gml_for(
                version,
                binary_arith(opcode, DataType::Int32, DataType::Int32),
            );
            let calls = named_calls(&func);
            assert_eq!(calls.len(), 1, "{opcode:?} v{version}: {calls:?}");
            assert_eq!(calls[0].0, builtin);
            assert_eq!(
                coerce_targets(&func),
                vec![Type::Int(32), Type::Int(32), Type::Float(64)],
                "operands to Int32, result back to the Real-typed slot"
            );
            assert_eq!(func.value_types[calls[0].1[0]], Type::Int(32));
        }
    }
}

/// `Add`, `Sub` and `Mul` with an Int64 operand wrap at 64 bits; an Int32
/// operand is widened.
///
/// - `arith.add.l.l 9223372036854775807L 1L` (`-9223372036854775808`),
///   `arith.mul.l.l 4294967296L 4294967296L` (`0`), `arith.sub.l.l 5L 7L`
///   (`-2`), `arith.add.l.i 1i 2L` (`3`, int64), all result files.
#[test]
fn test_int64_add_sub_mul_wrap_at_64_bits() {
    use reincarnate_core::ir::ty::Type;
    for version in [15, 16, 17] {
        for (opcode, builtin) in [
            (Opcode::Add, "add_i64"),
            (Opcode::Sub, "sub_i64"),
            (Opcode::Mul, "mul_i64"),
        ] {
            let func = translate_gml_for(
                version,
                vec![
                    push_i64(i64::MAX),
                    push_i64(1),
                    bitwise_inst(opcode, DataType::Int64, DataType::Int64),
                    popz_any(),
                    exit_inst(),
                ],
            );
            let calls = named_calls(&func);
            assert_eq!(calls.len(), 1, "{opcode:?} v{version}: {calls:?}");
            assert_eq!(calls[0].0, builtin);
            assert_eq!(int64_const_of(&func, calls[0].1[0]), Some(i64::MAX));
            assert_eq!(func.value_types[call_result(&func, builtin)], Type::Int(64));
            assert!(coerce_targets(&func).is_empty());
        }
    }
    // `arith.add.l.i 1i 2L`: the left operand an Int32, the right an Int64.
    let func = translate_gml(vec![
        pushi(1),
        push_i64(2),
        bitwise_inst(Opcode::Add, DataType::Int64, DataType::Int32),
        popz_any(),
        exit_inst(),
    ]);
    assert_eq!(named_calls(&func)[0].0, "add_i64");
    assert_eq!(coerce_targets(&func), vec![Type::Int(32), Type::Int(64)]);
    // The Int32 on the right.
    let func = translate_gml(vec![
        push_i64(2),
        pushi(1),
        bitwise_inst(Opcode::Add, DataType::Int32, DataType::Int64),
        popz_any(),
        exit_inst(),
    ]);
    assert_eq!(named_calls(&func)[0].0, "add_i64");
}

/// `Rem` (GML `div`) converts both operands to Int64 and divides: a constant
/// divisor is `real_to_int64_f64` of the dividend divided by the divisor's Int64
/// (`remx` cases of `bc15-1.0.0.1255.tsv`, `bc15-linux-*.tsv`,
/// `bc16-1.0.0.1539.tsv` and the bytecode 17 files; `rem.rem.d.d -7.0 2.0` is
/// `-3`, `rem.rem.d.d 1099511627776.0 3.0` is `366503875925`).
#[test]
fn test_rem_by_a_constant_is_int64_division() {
    use reincarnate_core::ir::ty::Type;
    for version in [15, 16, 17] {
        for (t1, t2) in [
            (DataType::Double, DataType::Double),
            (DataType::Int32, DataType::Double),
            (DataType::Double, DataType::Int32),
            (DataType::Int32, DataType::Int32),
        ] {
            let func = translate_gml_for(
                version,
                binary_with_right(Opcode::Rem, t1, t2, vec![push_double(2.5)]),
            );
            let names: Vec<_> = named_calls(&func).iter().map(|(n, _)| *n).collect();
            assert_eq!(names, vec!["real_to_int64_f64", "div_i64"], "{t1:?} {t2:?}");
            let calls = named_calls(&func);
            // The divisor is the constant's Int64.
            assert_eq!(int64_const_of(&func, calls[1].1[1]), Some(2));
            assert_eq!(coerce_targets(&func), vec![Type::Float(64)]);
        }
        // A divisor that is a NaN, an infinity or beyond the Int64 range is
        // `INT64_MIN` (`remx.rem.d.d 7.0 NaN` style points).
        for divisor in [f64::NAN, f64::INFINITY, 1e300, -1e19] {
            let func = translate_gml_for(
                version,
                binary_with_right(
                    Opcode::Rem,
                    DataType::Double,
                    DataType::Double,
                    vec![push_double(divisor)],
                ),
            );
            let calls = named_calls(&func);
            assert_eq!(
                int64_const_of(&func, calls[1].1[1]),
                Some(i64::MIN),
                "{divisor}"
            );
        }
    }
    // A divisor of -1: `INT64_MIN div -1` is `INT64_MIN` on bytecode 15 and 16
    // and an error on bytecode 17 (`remx.rem.l.l -9223372036854775808L -1L`);
    // an Int32 dividend `div -1` stops the runner (`remx.rem.i.i -2147483648i
    // -1i`).
    for version in [15, 16] {
        let func = translate_gml_for(
            version,
            binary_with_right(
                Opcode::Rem,
                DataType::Double,
                DataType::Double,
                vec![push_double(-1.0)],
            ),
        );
        let calls = named_calls(&func);
        assert_eq!(int64_const_of(&func, calls[1].1[1]), Some(-1));
    }
    for version in [15, 16, 17] {
        let err = translate_expecting_error_for(
            version,
            binary_with_right(
                Opcode::Rem,
                DataType::Double,
                DataType::Int32,
                vec![push_double(-1.0)],
            ),
        );
        assert!(err.contains("Rem by -1 is not translated"), "{err}");
    }
    let err = translate_expecting_error_for(
        17,
        binary_with_right(
            Opcode::Rem,
            DataType::Double,
            DataType::Double,
            vec![push_double(-1.0)],
        ),
    );
    assert!(err.contains("Rem by -1 is not translated"), "{err}");
    let err = translate_expecting_error_for(
        14,
        binary_with_right(
            Opcode::Rem,
            DataType::Double,
            DataType::Double,
            vec![push_double(2.0)],
        ),
    );
    assert!(err.contains("bytecode 14 was not run"), "{err}");
}

/// A `Rem` divisor that is zero as an Int64, or not known, is refused: every
/// runner raises `DoRem :: Divide by zero` (`rem.rem.d.d 7.0 0.5`, `rem.rem.d.d
/// 5.0 0.0`, `rem.rem.i.i 5i 0i`, `rem.rem.d.i 7i 0.5` in every result file) and
/// the IR cannot raise a GML error.
#[test]
fn test_rem_by_zero_or_an_unknown_divisor_is_refused() {
    for version in [15, 16, 17] {
        for divisor in [
            vec![push_double(0.0)],
            vec![push_double(0.5)],
            vec![push_double(-0.99)],
            non_constant_double(),
        ] {
            let err = translate_expecting_error_for(
                version,
                binary_with_right(Opcode::Rem, DataType::Double, DataType::Double, divisor),
            );
            assert!(err.contains("Rem is not translated"), "{err}");
            assert!(err.contains("DoRem :: Divide by zero"), "{err}");
        }
    }
}

/// `Rem` of two Int64 operands by a constant other than 0 and -1 is
/// `div_i64`: `rem.rem.l.l -7L 2L` is `-3`, int64, every result file.
#[test]
fn test_int64_rem_by_a_constant() {
    let func = translate_gml(vec![
        push_i64(-7),
        push_i64(2),
        bitwise_inst(Opcode::Rem, DataType::Int64, DataType::Int64),
        popz_any(),
        exit_inst(),
    ]);
    assert_eq!(named_calls(&func)[0].0, "div_i64");
    for divisor in [0, -1] {
        let err = translate_expecting_error(vec![
            push_i64(-7),
            push_i64(divisor),
            bitwise_inst(Opcode::Rem, DataType::Int64, DataType::Int64),
            popz_any(),
            exit_inst(),
        ]);
        assert!(err.contains("DoRem :: Divide by zero"), "{divisor}: {err}");
    }
}

/// `Mod` is C `fmod` (`mod.mod.d.d -7.0 2.0` is `-1`, `mod.mod.d.d 7.5 2.0` is
/// `1.50`, every result file) by a constant of magnitude at least 1; a zero
/// divisor is `DoMod :: Divide by zero` (`mod.mod.d.d 5.0 0.0`), and the case
/// with Int32 operands stops the runner with a dialog text that could not be
/// read (`mod.mod.i.i 5i 0i`; exit code 136 on the bytecode 16 runner).
#[test]
fn test_mod_by_a_constant_is_fmod() {
    for version in [15, 16, 17] {
        let func = translate_gml_for(
            version,
            binary_with_right(
                Opcode::Mod,
                DataType::Double,
                DataType::Double,
                vec![push_double(2.0)],
            ),
        );
        let calls = named_calls(&func);
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].0, "rem_f64");
        for divisor in [
            vec![push_double(0.0)],
            vec![push_double(0.5)],
            non_constant_double(),
        ] {
            let err = translate_expecting_error_for(
                version,
                binary_with_right(Opcode::Mod, DataType::Double, DataType::Double, divisor),
            );
            assert!(err.contains("Mod is not translated"), "{err}");
            assert!(err.contains("DoMod :: Divide by zero"), "{err}");
        }
        let err = translate_expecting_error_for(
            version,
            binary_with_right(
                Opcode::Mod,
                DataType::Int32,
                DataType::Int32,
                vec![pushi(2)],
            ),
        );
        assert!(
            err.contains("Mod on Int32 operands is not translated"),
            "{err}"
        );
    }
}

/// A Bool operand of `Add` or `Rem` is a runtime error on every runner:
/// `arith.add.i.b trueb 1i`, `arith.add.b.b trueb trueb` (`DoAdd :: Execution
/// Error`), `rem.rem.i.b trueb 1i` (`DoRem :: Execution Error`).
#[test]
fn test_bool_arithmetic_is_refused_with_the_runner_error() {
    for version in [15, 16, 17] {
        for (t1, t2) in [
            (DataType::Int32, DataType::Bool),
            (DataType::Bool, DataType::Bool),
        ] {
            let err = translate_expecting_error_for(version, binary_arith(Opcode::Add, t1, t2));
            assert!(err.contains("DoAdd :: Execution Error"), "{err}");
        }
        let err = translate_expecting_error_for(
            version,
            binary_arith(Opcode::Rem, DataType::Int32, DataType::Bool),
        );
        assert!(err.contains("DoRem :: Execution Error"), "{err}");
        let err = translate_expecting_error_for(
            version,
            binary_arith(Opcode::Sub, DataType::Bool, DataType::Bool),
        );
        assert!(err.contains("was not run on a real runner"), "{err}");
    }
}

/// Arithmetic with a String operand, per bytecode version (`str.*` cases).
///
/// Bytecode 15 and 16 raise `DoSub :: Execution Engine - Cannot operate on
/// string type` for `-` (`str.sub.i.s "5" 2i@d`, `str.sub.s.i 2i "5"@d`,
/// `str.sub.d.s "5" 2.0@d`, `str.sub.s.s "5" "2"@d`) and the same with `DoRem`
/// for `div` (`str.rem.i.s "7" 2i@d`, `str.rem.s.i 7i "2"@d`), `DoAdd ::
/// Execution Error` for `+` with a String and a number (`str.add.i.s "5"
/// 2i@d`, `str.add.s.i 2i "5"@d`, `str.add.s.d 2.0 "5"@d`).
/// Bytecode 17 (all four runtime versions) parses the String as a number
/// (`"5" - 2` is 3) and raises `unable to convert string "abc" to float`
/// (`str.sub.i.s "abc" 2i@d`) for one that is not.
#[test]
fn test_string_arithmetic_per_bytecode_version() {
    use DataType::{Double, Int32, String as Str};
    let sub =
        |version, t1, t2| translate_expecting_error_for(version, binary_arith(Opcode::Sub, t1, t2));
    for version in [15, 16] {
        for (t1, t2) in [(Int32, Str), (Str, Int32), (Double, Str), (Str, Str)] {
            let err = sub(version, t1, t2);
            assert!(
                err.contains("DoSub :: Execution Engine - Cannot operate on string type"),
                "v{version} {t1:?} {t2:?}: {err}"
            );
        }
        for (t1, t2) in [(Int32, Str), (Str, Int32)] {
            let err = translate_expecting_error_for(version, binary_arith(Opcode::Rem, t1, t2));
            assert!(
                err.contains("DoRem :: Execution Engine - Cannot operate on string type"),
                "{err}"
            );
        }
        for (t1, t2) in [(Int32, Str), (Str, Int32), (Str, Double)] {
            let err = translate_expecting_error_for(version, binary_arith(Opcode::Add, t1, t2));
            assert!(err.contains("DoAdd :: Execution Error"), "{err}");
        }
    }
    for (t1, t2) in [(Int32, Str), (Str, Int32), (Double, Str), (Str, Str)] {
        let err = sub(17, t1, t2);
        assert!(
            err.contains("parse the String as a number")
                && err.contains("unable to convert string \"<the string>\" to float"),
            "{t1:?} {t2:?}: {err}"
        );
    }
    // `+`: a String on the left is an error on every runner
    // (`str.add.i.s "5" 2i@d`); a String on the right is a sum on bytecode 17
    // (`str.add.s.i 2i "5"@d` is 7) and refused as a parse.
    let err = translate_expecting_error_for(17, binary_arith(Opcode::Add, Int32, Str));
    assert!(err.contains("DoAdd :: Execution Error"), "{err}");
    let err = translate_expecting_error_for(17, binary_arith(Opcode::Add, Str, Int32));
    assert!(err.contains("`2 + \"5\"` is 7"), "{err}");
    // `*`: a String on the left is `DoMul :: Execution Error` on every runner
    // (`str.mul.i.s "ab" 3i@d`, `str.mul.d.s "4" 3.0@d`); on the right the runner
    // stops with no readable text (`str.mul.s.i 3i "ab"`).
    for version in [15, 16, 17] {
        let err = translate_expecting_error_for(version, binary_arith(Opcode::Mul, Int32, Str));
        assert!(err.contains("DoMul :: Execution Error"), "{err}");
        let err = translate_expecting_error_for(version, binary_arith(Opcode::Mul, Str, Int32));
        assert!(err.contains("no readable error text"), "{err}");
    }
    // Concatenation is defined on every runner (`str.add.s.s "a" "b"@s` is
    // `ab`, `"5" "2"` is `52`).
    for version in [15, 16, 17] {
        let func = translate_gml_for(version, binary_arith(Opcode::Add, Str, Str));
        assert_eq!(named_calls(&func)[0].0, "concat_str");
    }
    // A bytecode version no runner was run for.
    let err = translate_expecting_error_for(14, binary_arith(Opcode::Sub, Int32, Str));
    assert!(err.contains("bytecode 14 was not run"), "{err}");
}

/// The number comparisons are the difference rule of the bytecode 15 and 16
/// runners (all six kinds false for a NaN difference, `<=` and `>=` false for two
/// equal infinities: `cmpx.cmp.*` cases of `bc15-1.0.0.1255.tsv`,
/// `bc15-linux-1.0.0.1757.tsv`, `bc15-linux-1.0.0.1763.tsv`,
/// `bc16-1.0.0.1539.tsv`).
///
/// The bytecode 17 runners follow no rule that was found for a NaN or an
/// infinity (`cmpx.cmp.*` in `bc17-*.tsv`), so a bytecode 17 comparison is
/// translated only for operands that are whole numbers or finite constants.
#[test]
fn test_number_comparison_per_bytecode_version() {
    use datawin::bytecode::types::ComparisonKind;
    let cmp = |kind, t1, t2, left: Instruction, right: Instruction| {
        vec![left, right, cmp_inst(kind, t1, t2), popz_any(), exit_inst()]
    };
    for version in [15, 16, 17] {
        for kind in all_comparison_kinds() {
            // Finite constants and whole numbers: every version.
            let func = translate_gml_for(
                version,
                cmp(kind, DataType::Double, DataType::Double, pushi(1), pushi(2)),
            );
            assert!(named_calls(&func)[0].0.starts_with("eps_"), "v{version}");
        }
    }
    // A bytecode 17 comparison of a value that may be a NaN or an infinity.
    let non_constant = |kind| {
        let mut v = vec![pushi(1)];
        v.extend(non_constant_double());
        v.extend([
            cmp_inst(kind, DataType::Double, DataType::Double),
            popz_any(),
            exit_inst(),
        ]);
        v
    };
    for kind in all_comparison_kinds() {
        let err = translate_expecting_error_for(17, non_constant(kind));
        assert!(
            err.contains("follow no rule that was found"),
            "{kind:?}: {err}"
        );
        // The same on the runners whose rule is established.
        for version in [15, 16] {
            let func = translate_gml_for(version, non_constant(kind));
            assert!(named_calls(&func)
                .iter()
                .any(|(n, _)| n.starts_with("eps_")));
        }
    }
    // A NaN or an infinity as a constant on bytecode 17.
    for special in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let err = translate_expecting_error_for(
            17,
            cmp(
                ComparisonKind::Equal,
                DataType::Double,
                DataType::Double,
                push_double(special),
                pushi(1),
            ),
        );
        assert!(err.contains("follow no rule that was found"), "{err}");
        let func = translate_gml_for(
            15,
            cmp(
                ComparisonKind::Equal,
                DataType::Double,
                DataType::Double,
                push_double(special),
                pushi(1),
            ),
        );
        assert_eq!(named_calls(&func)[0].0, "eps_eq_f64");
    }
    // A bytecode version no runner was run for.
    let err = translate_expecting_error_for(
        14,
        cmp(
            ComparisonKind::Less,
            DataType::Double,
            DataType::Double,
            pushi(1),
            pushi(2),
        ),
    );
    assert!(err.contains("bytecode 14 was not run"), "{err}");
}

/// The comparison bodies are the difference rule: `a - b` and the runtime
/// epsilon, nothing special for equal operands.
#[test]
fn test_epsilon_comparison_bodies_have_no_equal_operand_clause() {
    let (module, _) = crate::refuse::tests::gml_module();
    for kind in all_comparison_kinds() {
        let cmp_kind = match kind {
            datawin::bytecode::types::ComparisonKind::Less => CmpKind::Lt,
            datawin::bytecode::types::ComparisonKind::LessEqual => CmpKind::Le,
            datawin::bytecode::types::ComparisonKind::Equal => CmpKind::Eq,
            datawin::bytecode::types::ComparisonKind::NotEqual => CmpKind::Ne,
            datawin::bytecode::types::ComparisonKind::GreaterEqual => CmpKind::Ge,
            datawin::bytecode::types::ComparisonKind::Greater => CmpKind::Gt,
        };
        let name = crate::runtime_bodies::epsilon_comparison_name(cmp_kind);
        let f = &module.functions[module.runtime_registry[name]];
        let comparisons = f
            .insts
            .values()
            .filter(|i| match &i.op {
                Op::Call { func, .. } => module.functions[*func].name.starts_with("cmp_"),
                _ => false,
            })
            .count();
        assert_eq!(comparisons, 1, "{name}: one comparison of the difference");
        assert!(
            f.insts.values().all(|i| match &i.op {
                Op::Call { func, .. } => module.functions[*func].name != "or_bool",
                _ => true,
            }),
            "{name}"
        );
    }
}

/// A String against a number, `==` and `<`, on the bytecode 15 and 16 runners:
/// false, no error, whichever side is the String.
///
/// - `cmp.cmp.Equal.i.s "5" 5i`, `cmp.cmp.Equal.s.i 5i "5"`,
///   `cmp.cmp.Equal.d.s "5" 5.0`, `cmp.cmp.Equal.i.s "abc" 0i`,
///   `cmp.cmp.Less.s.i 5i "abc"`, `cmp.cmp.Less.i.s "abc" 5i`,
///   `cmp.cmp.Less.i.s "5" 10i`, `cmp.cmp.Less.s.i 10i "5"` (all `0`), in
///   `bc15-1.0.0.1255.tsv` and `bc16-1.0.0.1539.tsv`.
///
/// Bytecode 17 parses the String (`"5" == 5` is `1`) and raises `unable to
/// convert string "abc" to int64` for `5 < "abc"`: refused.
#[test]
fn test_string_against_number_comparison_per_bytecode_version() {
    use datawin::bytecode::types::ComparisonKind;
    use reincarnate_core::ir::value::Constant;
    for version in [15, 16] {
        for kind in [ComparisonKind::Less, ComparisonKind::Equal] {
            for (t1, t2) in [
                (DataType::String, DataType::Int32),
                (DataType::Int32, DataType::String),
                (DataType::Double, DataType::String),
                (DataType::String, DataType::Double),
            ] {
                let func = translate_gml_for(
                    version,
                    vec![
                        pushi(1),
                        pushi(2),
                        cmp_inst(kind, t1, t2),
                        popz_any(),
                        exit_inst(),
                    ],
                );
                assert!(named_calls(&func).is_empty(), "{kind:?} {t1:?} {t2:?}");
                assert!(
                    func.insts
                        .values()
                        .any(|i| matches!(i.op, Op::Const(Constant::Bool(false)))),
                    "{kind:?} {t1:?} {t2:?}: false"
                );
            }
        }
        // The other kinds were not run.
        for kind in [
            ComparisonKind::LessEqual,
            ComparisonKind::NotEqual,
            ComparisonKind::GreaterEqual,
            ComparisonKind::Greater,
        ] {
            let err = translate_expecting_error_for(
                version,
                vec![
                    pushi(1),
                    pushi(2),
                    cmp_inst(kind, DataType::String, DataType::Int32),
                    popz_any(),
                    exit_inst(),
                ],
            );
            assert!(err.contains("only `==` and `<`"), "{kind:?}: {err}");
        }
    }
    for kind in all_comparison_kinds() {
        let err = translate_expecting_error_for(
            17,
            vec![
                pushi(1),
                pushi(2),
                cmp_inst(kind, DataType::String, DataType::Int32),
                popz_any(),
                exit_inst(),
            ],
        );
        assert!(
            err.contains("unable to convert string \"<the string>\" to int64"),
            "{kind:?}: {err}"
        );
    }
    let err = translate_expecting_error_for(
        14,
        vec![
            pushi(1),
            pushi(2),
            cmp_inst(ComparisonKind::Equal, DataType::String, DataType::Int32),
            popz_any(),
            exit_inst(),
        ],
    );
    assert!(err.contains("bytecode 14 was not run"), "{err}");
}

/// Conv of a Real to Int64 is `real_to_int64_f64`: truncation toward zero in
/// range, `-9223372036854775808` for everything else (`tol.conv.d.l` cases,
/// every result file).
#[test]
fn test_conv_real_to_int64() {
    use reincarnate_core::ir::ty::Type;
    let func = translate_gml(vec![
        pushi(1),
        conv_inst(DataType::Double, DataType::Int64),
        popz_any(),
        exit_inst(),
    ]);
    assert_eq!(named_calls(&func)[0].0, "real_to_int64_f64");
    assert_eq!(
        func.value_types[call_result(&func, "real_to_int64_f64")],
        Type::Int(64)
    );
}

/// Conv of a Real to String is C `%g` with six digits, and the C library of the
/// runner decides the rest (`tostr.conv.d.s`, `tostrx.conv.d.s`, `tostrt.conv.d.s`
/// cases): the Windows bytecode 15 runner writes three-digit exponents, rounds
/// the 17-digit expansion half up and spells `1.#QNAN`, `1.#INF` (`3000000000.0`
/// is `3e+009` in `bc15-1.0.0.1255.tsv`, `12345.65` is `12345.7`); the Linux
/// bytecode 15 and 16 runners (`bc15-linux-*.tsv`, `bc16-1.0.0.1539.tsv`) and the
/// Windows bytecode 17 runners write two digits and round the exact value to
/// even (`3e+09`, `12345.6`). No Windows bytecode 16 or Linux bytecode 17 runner
/// was run, and the input may not say the platform.
#[test]
fn test_conv_real_to_string_follows_the_c_library_of_the_runner() {
    use super::runner::Platform::{Linux, Windows};
    let conv = |value: Instruction| {
        vec![
            value,
            conv_inst(DataType::Double, DataType::String),
            popz_any(),
            exit_inst(),
        ]
    };
    for (version, platform, builtin) in [
        (15, Windows, "real_to_string_old_windows_f64"),
        (15, Linux, "real_to_string_c99_f64"),
        (16, Linux, "real_to_string_c99_f64"),
        (17, Windows, "real_to_string_c99_f64"),
    ] {
        let func = translate_gml_on(version, Some(platform), conv(push_double(1.5)));
        assert_eq!(named_calls(&func)[0].0, builtin, "v{version} {platform:?}");
    }
    for (version, platform, why) in [
        (
            16,
            Some(Windows),
            "no Windows runner of bytecode version 16",
        ),
        (17, Some(Linux), "no Linux runner of bytecode version 17"),
        (15, None, "does not say which platform"),
        (17, None, "does not say which platform"),
        (
            14,
            Some(Windows),
            "no Windows runner of bytecode version 14",
        ),
    ] {
        let err = translate_expecting_error_on(version, platform, conv(push_double(1.5)));
        assert!(err.contains(why), "v{version} {platform:?}: {err}");
    }
    // The runners print the sign of a NaN and the IR does not carry it: a value
    // that may be a NaN is refused, one that cannot be is not.
    for version_platform in [(15, Windows), (15, Linux), (16, Linux), (17, Windows)] {
        let (version, platform) = version_platform;
        let err =
            translate_expecting_error_on(version, Some(platform), conv(push_double(f64::NAN)));
        assert!(err.contains("sign of a NaN"), "{err}");
        let mut unknown = non_constant_double();
        unknown.extend([
            conv_inst(DataType::Double, DataType::String),
            popz_any(),
            exit_inst(),
        ]);
        let err = translate_expecting_error_on(version, Some(platform), unknown);
        assert!(err.contains("sign of a NaN"), "{err}");
        // An infinity, a whole number converted to a Real.
        for ok in [push_double(f64::INFINITY), push_double(-0.0)] {
            let func = translate_gml_on(version, Some(platform), conv(ok));
            assert_eq!(named_calls(&func).len(), 1);
        }
    }
}

/// Conv of a Bool or an Int64 to String (`tostr.conv.b.s trueb`/`falseb`:
/// `true`, `false`; `tostr.conv.l.s` 5, the maximum, the minimum), every result
/// file.
#[test]
fn test_conv_bool_and_int64_to_string() {
    use reincarnate_core::ir::value::Constant;
    let func = translate_gml(vec![
        pushi(1),
        conv_inst(DataType::Bool, DataType::String),
        popz_any(),
        exit_inst(),
    ]);
    let calls = named_calls(&func);
    assert_eq!(calls[0].0, "select");
    let string_const = |v: ValueId| {
        func.insts.values().find_map(|i| match (&i.op, i.result) {
            (Op::Const(Constant::String(s)), Some(r)) if r == v => Some(s.clone()),
            _ => None,
        })
    };
    assert_eq!(string_const(calls[0].1[1]).as_deref(), Some("true"));
    assert_eq!(string_const(calls[0].1[2]).as_deref(), Some("false"));
    let func = translate_gml(vec![
        push_i64(i64::MAX),
        conv_inst(DataType::Int64, DataType::String),
        popz_any(),
        exit_inst(),
    ]);
    assert_eq!(
        coerce_targets(&func),
        vec![reincarnate_core::ir::ty::Type::String]
    );
}

/// Conv of a String to a number on the bytecode 15 and 16 runners:
/// - to Double, `strtod` of the runner's C library (`convsx.conv.s.d` cases): the
///   Windows bytecode 15 runner reads `d` exponents (`1d3` is 1000) and nothing
///   hexadecimal, the Linux bytecode 15 and 16 runners read hexadecimal floats and
///   `inf`/`nan`; the platform comes from the input, and a runner that was not
///   run (Windows bytecode 16) or an unknown platform is refused;
/// - to Int32, `atoi`, the same everywhere (`convsx.conv.s.i`);
/// - to Bool, 1 for the string `true` only (`convbx.conv.s.b`, all four runners).
#[test]
fn test_conv_string_on_the_bytecode_15_and_16_runners() {
    use super::runner::Platform::{Linux, Windows};
    let conv = |to| {
        vec![
            pushi(1),
            conv_inst(DataType::String, to),
            popz_any(),
            exit_inst(),
        ]
    };
    for (version, platform, builtin) in [
        (15, Windows, "string_to_real_old_windows_f64"),
        (15, Linux, "string_to_real_c99_f64"),
        (16, Linux, "string_to_real_c99_f64"),
    ] {
        let func = translate_gml_on(version, Some(platform), conv(DataType::Double));
        assert_eq!(named_calls(&func)[0].0, builtin, "v{version} {platform:?}");
    }
    for (version, platform, why) in [
        (
            16,
            Some(Windows),
            "no Windows runner of bytecode version 16",
        ),
        (15, None, "does not say which platform"),
    ] {
        let err = translate_expecting_error_on(version, platform, conv(DataType::Double));
        assert!(err.contains(why), "v{version} {platform:?}: {err}");
    }
    // `atoi` and the `true` test do not depend on the platform.
    for (version, platform) in [
        (15, Some(Windows)),
        (15, Some(Linux)),
        (16, Some(Linux)),
        (15, None),
    ] {
        let func = translate_gml_on(version, platform, conv(DataType::Int32));
        assert_eq!(named_calls(&func)[0].0, "string_to_int_f64");
        let func = translate_gml_on(version, platform, conv(DataType::Bool));
        let calls = named_calls(&func);
        assert_eq!(calls[0].0, "string_to_bool_c");
    }
}

/// Conv of a String to a number on the bytecode 17 runners raises `unable to
/// convert string "abc" to float` (`int64`, `bool`) for `"abc"`, `""`, `"$FF"`
/// on every runtime version (`convs.conv.s.d "abc"` in `bc17-2023.8.tsv`,
/// `bc17-2024.4.tsv`, `bc17-2024.11.tsv`, `bc17-2024.13.tsv`) and, from 2024.11,
/// for `"12abc"` and `"12 "` too (`convs.conv.s.d "12abc"` is 12 up to 2024.4).
/// The input file does not tell the runtime version of the runner, and the
/// error is raised whichever it is: refused for every bytecode 17 file.
#[test]
fn test_conv_string_on_the_bytecode_17_runners_is_refused() {
    for (to, target) in [
        (DataType::Double, "float"),
        (DataType::Int32, "int64"),
        (DataType::Bool, "bool"),
    ] {
        let err = translate_expecting_error_for(
            17,
            vec![
                pushi(1),
                conv_inst(DataType::String, to),
                popz_any(),
                exit_inst(),
            ],
        );
        assert!(
            err.contains(&format!(
                "unable to convert string \"<the string>\" to {target}"
            )),
            "{to:?}: {err}"
        );
        assert!(err.contains("2024.11"), "{err}");
    }
    let err = translate_expecting_error_for(
        14,
        vec![
            pushi(1),
            conv_inst(DataType::String, DataType::Double),
            popz_any(),
            exit_inst(),
        ],
    );
    assert!(err.contains("bytecode 14 was not run"), "{err}");
}

/// `Shl` and `Shr` on Int64 operands per bytecode version (`shift`, `shiftc`,
/// `shiftbig`, `shiftsweep` cases).
///
/// - Bytecode 16 and 17: the count is taken modulo 64, negatives included
///   (`1 << 64` is `1`, `1 << -1` is `1 << 63`, `-8 >> 65` is `-4`): the
///   `shl_i64` / `shr_i64` builtins as they are. `-5 >> 1` is `-3` on every
///   runner (`shift.shr.l.l -5L 1L`).
/// - Bytecode 15: with `b = n & 0xFF`, `b >= 64` gives 0 for `<<`
///   (`shiftc.shl.l.l 1L 64L`, `1L -1L`, `shiftbig.shl.l.l 1L
///   9223372036854775807L`); `>>` is translated for a constant count with `b <
///   64` only.
#[test]
fn test_int64_shifts_per_bytecode_version() {
    use reincarnate_core::ir::ty::Type;
    let shift = |opcode, count: i64| {
        vec![
            push_i64(1),
            push_i64(count),
            bitwise_inst(opcode, DataType::Int64, DataType::Int64),
            popz_any(),
            exit_inst(),
        ]
    };
    for version in [16, 17] {
        for (opcode, builtin) in [(Opcode::Shl, "shl_i64"), (Opcode::Shr, "shr_i64")] {
            let func = translate_gml_for(version, shift(opcode, 70));
            let calls = named_calls(&func);
            assert_eq!(calls.len(), 1, "{opcode:?} v{version}: {calls:?}");
            assert_eq!(calls[0].0, builtin);
            assert_eq!(int64_const_of(&func, calls[0].1[1]), Some(70));
            assert_eq!(func.value_types[call_result(&func, builtin)], Type::Int(64));
        }
    }
    // Bytecode 15 `<<`: the low byte of the count, 0 from 64 on.
    let func = translate_gml_for(15, shift(Opcode::Shl, 70));
    let calls = named_calls(&func);
    let names: Vec<_> = calls.iter().map(|(n, _)| *n).collect();
    assert_eq!(names, vec!["bitand_i64", "cmp_ge", "shl_i64", "select"]);
    assert_eq!(int64_const_of(&func, calls[0].1[1]), Some(0xFF));
    assert_eq!(int64_const_of(&func, calls[1].1[1]), Some(64));
    assert_eq!(int64_const_of(&func, calls[3].1[1]), Some(0));
    // Bytecode 15 `>>`: only a constant count below 64 in its low byte.
    let func = translate_gml_for(15, shift(Opcode::Shr, 1));
    assert_eq!(named_calls(&func)[0].0, "shr_i64");
    for count in [64, 65, -1, 255, (1 << 40) + 64] {
        let err = translate_expecting_error_for(15, shift(Opcode::Shr, count));
        assert!(err.contains("sign fill"), "{count}: {err}");
    }
    // 256 and 2^40 have a low byte of 0.
    for count in [256, 1 << 40] {
        let func = translate_gml_for(15, shift(Opcode::Shr, count));
        assert_eq!(named_calls(&func)[0].0, "shr_i64");
    }
    // A count that is not a constant.
    let mut non_constant = vec![push_i64(1)];
    non_constant.extend(non_constant_double());
    non_constant.extend([
        conv_inst(DataType::Double, DataType::Int64),
        bitwise_inst(Opcode::Shr, DataType::Int64, DataType::Int64),
        popz_any(),
        exit_inst(),
    ]);
    let err = translate_expecting_error_for(15, non_constant.clone());
    assert!(err.contains("sign fill"), "{err}");
    let func = translate_gml_for(16, non_constant);
    assert!(named_calls(&func).iter().any(|(n, _)| *n == "shr_i64"));
    // A bytecode version no runner was run for.
    for opcode in [Opcode::Shl, Opcode::Shr] {
        let err = translate_expecting_error_for(14, shift(opcode, 1));
        assert!(err.contains("bytecode 14 was not run"), "{err}");
    }
}

/// An Int64 shifted by an Int32 count is not the 64-bit shift: `shift.shr.i.l
/// -5L 1i` is `4294967293` on every runner (the 32-bit result zero-extended).
#[test]
fn test_mixed_width_shift_is_refused() {
    for version in [15, 16, 17] {
        for opcode in [Opcode::Shl, Opcode::Shr] {
            for (t1, t2) in [
                (DataType::Int32, DataType::Int64),
                (DataType::Int64, DataType::Int32),
            ] {
                let err = translate_expecting_error_for(
                    version,
                    vec![
                        push_i64(-5),
                        pushi(1),
                        bitwise_inst(opcode, t1, t2),
                        popz_any(),
                        exit_inst(),
                    ],
                );
                assert!(err.contains("4294967293"), "{err}");
            }
        }
    }
}

/// A Variable operand whose value has an unknown type keeps every operation refused
/// (user decision, 2026-10-18), on every bytecode version.
#[test]
fn test_variable_operands_stay_refused_on_every_version() {
    for version in [15, 16, 17] {
        for opcode in [
            Opcode::Add,
            Opcode::Sub,
            Opcode::Mul,
            Opcode::Div,
            Opcode::Rem,
            Opcode::Mod,
        ] {
            let err = translate_expecting_error_for(
                version,
                binary_arith(opcode, DataType::Variable, DataType::Variable),
            );
            assert!(err.contains("Variable-typed operand"), "{opcode:?}: {err}");
        }
        for kind in all_comparison_kinds() {
            let err = translate_expecting_error_for(
                version,
                binary_operands(
                    DataType::Variable,
                    DataType::Variable,
                    cmp_inst(kind, DataType::Variable, DataType::Variable),
                ),
            );
            assert!(err.contains("Variable operand"), "{kind:?}: {err}");
        }
        for to in [
            DataType::Int32,
            DataType::Bool,
            DataType::String,
            DataType::Int64,
        ] {
            let mut code = push_unknown();
            code.extend([conv_inst(DataType::Variable, to), popz_any(), exit_inst()]);
            let err = translate_expecting_error_for(version, code);
            assert!(err.contains("only known at run time"), "{to:?}: {err}");
        }
    }
}

/// The platform of the runner comes from the input: `game.unx` is the Linux
/// runner's data file, a `.exe` or a `data.win` with a `.exe` beside it is
/// Windows (the sibling `.exe` the frontend reads the icon from), and anything
/// else says nothing.
#[test]
fn test_platform_of_the_input() {
    use super::runner::Platform;
    let root = std::env::temp_dir().join(format!("gml-platform-{}", std::process::id()));
    let touch = |dir: &str, name: &str| {
        let dir = root.join(dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join(name);
        std::fs::write(&path, b"").unwrap();
        path
    };
    let linux = touch("linux/assets", "game.unx");
    let windows = touch("windows", "data.win");
    touch("windows", "Game.exe");
    let packed = touch("packed", "Game.exe");
    let bare = touch("bare", "data.win");
    touch("bare", "run.sh");
    let mac = touch("mac", "game.ios");
    assert_eq!(Platform::of_source(&linux), Some(Platform::Linux));
    assert_eq!(Platform::of_source(&windows), Some(Platform::Windows));
    assert_eq!(Platform::of_source(&packed), Some(Platform::Windows));
    assert_eq!(Platform::of_source(&bare), None);
    assert_eq!(Platform::of_source(&mac), None);
    let _ = std::fs::remove_dir_all(&root);
}

/// The bytecode 15 shift rule (the low byte of the count) was measured on the
/// Windows runner only; the Linux bytecode 15 runners were not run for shifts.
#[test]
fn test_bytecode_15_shifts_need_the_windows_platform() {
    use super::runner::Platform::{Linux, Windows};
    let shift = |opcode| {
        vec![
            push_i64(1),
            push_i64(3),
            bitwise_inst(opcode, DataType::Int64, DataType::Int64),
            popz_any(),
            exit_inst(),
        ]
    };
    for opcode in [Opcode::Shl, Opcode::Shr] {
        translate_gml_on(15, Some(Windows), shift(opcode));
        for platform in [Some(Linux), None] {
            let err = translate_expecting_error_on(15, platform, shift(opcode));
            assert!(err.contains("Windows bytecode 15 runner only"), "{err}");
        }
        // Bytecode 16 and 17 take the count modulo 64 whatever the platform.
        translate_gml_on(16, Some(Linux), shift(opcode));
        translate_gml_on(17, None, shift(opcode));
    }
}

/// `Rem` of two Int64 operands: the bytecode 15 runners disagree (the
/// 1.0.0.1757 build differs from the others in `remx.rem.l.l`), bytecode 16
/// divides, and bytecode 17 stops at `INT64_MIN div -1`.
#[test]
fn test_int64_rem_per_bytecode_version() {
    let rem = |divisor: i64| {
        vec![
            push_i64(-7),
            push_i64(divisor),
            bitwise_inst(Opcode::Rem, DataType::Int64, DataType::Int64),
            popz_any(),
            exit_inst(),
        ]
    };
    let err = translate_expecting_error_for(15, rem(2));
    assert!(err.contains("the bytecode 15 runners disagree"), "{err}");
    assert_eq!(named_calls(&translate_gml_for(16, rem(2)))[0].0, "div_i64");
    assert_eq!(named_calls(&translate_gml_for(16, rem(-1)))[0].0, "div_i64");
    assert_eq!(named_calls(&translate_gml_for(17, rem(2)))[0].0, "div_i64");
    let err = translate_expecting_error_for(17, rem(-1));
    assert!(err.contains("DoRem :: Divide by zero"), "{err}");
}

/// The C library conversions are emitted once, as shared runtime functions
/// that are never inlined, not repeated at each use.
#[test]
fn test_c_library_conversions_are_shared_runtime_functions() {
    use reincarnate_core::ir::func::InlineHint;
    let (module, _) = crate::refuse::tests::gml_module();
    for name in [
        "real_to_string_c99_f64",
        "real_to_string_old_windows_f64",
        "string_to_real_c99_f64",
        "string_to_real_old_windows_f64",
        "string_to_int_f64",
    ] {
        let f = &module.functions[module.runtime_registry[name]];
        assert_eq!(f.inline_hint, InlineHint::Never, "{name}");
        assert!(!f.insts.is_empty(), "{name} has a body");
    }
    // The conversions the call sites would repeat are small enough to inline.
    for name in ["real_to_int32_f64", "real_to_int64_f64"] {
        let f = &module.functions[module.runtime_registry[name]];
        assert_eq!(f.inline_hint, InlineHint::Always, "{name}");
    }
}

// -----------------------------------------------------------------------
// Types known from a declaration or an operand
// -----------------------------------------------------------------------

/// What a test translation refers to: `variables[i]` is the variable of the instruction at
/// `variable_uses[i].0`, `functions[i]` the function of the one at `function_uses[i]`.
#[derive(Default)]
struct Names<'a> {
    variables: &'a [(&'a str, u32)],
    functions: &'a [(&'a str, u32)],
}

/// A module with the whole builtin table, as a translated game has.
static BUILTIN_MODULE: std::sync::LazyLock<Module> = std::sync::LazyLock::new(|| {
    use reincarnate_core::ir::builder::ModuleBuilder;
    let mut mb = ModuleBuilder::new("test_builtins");
    let rt_type_id = mb.intern_type("GameRuntime");
    let rt_ty = Type::Instance(rt_type_id, vec![]);
    crate::register_gml_builtins(&mut mb, rt_type_id).unwrap();
    crate::register_gml_syscall_intrinsics(mb.module_mut(), rt_ty.clone()).unwrap();
    crate::register_gml_operator_builtins(mb.module_mut(), rt_ty).unwrap();
    mb.build()
});

/// Translate `instructions` with the builtin table; `adjust` edits the context.
fn translate_named(
    names: Names,
    instructions: Vec<Instruction>,
    adjust: impl FnOnce(&mut TranslateCtx),
) -> Result<
    (
        reincarnate_core::ir::func::Function,
        Vec<reincarnate_core::ir::func::Function>,
    ),
    String,
> {
    let bytecode = encode(&instructions).expect("encode");
    let variables: Vec<(String, i32)> = names
        .variables
        .iter()
        .map(|&(name, _)| (name.to_string(), -1))
        .collect();
    let positions = |uses: &[(&str, u32)]| -> HashMap<CodeRef, usize> {
        uses.iter()
            .enumerate()
            .map(|(i, &(_, offset))| (at(offset), i))
            .collect()
    };
    let vari_ref_map = positions(names.variables);
    let func_ref_map = positions(names.functions);
    let function_names: HashMap<u32, String> = names
        .functions
        .iter()
        .enumerate()
        .map(|(i, &(name, _))| (i as u32, name.to_string()))
        .collect();
    let object_names = vec!["Obj0".to_string(); 4];
    let script_names = HashSet::new();
    let declared: HashMap<FuncId, Type> = BUILTIN_MODULE
        .runtime_registry
        .values()
        .map(|&id| (id, BUILTIN_MODULE.functions[id].sig.return_ty.clone()))
        .collect();
    let mut ctx = make_ctx(
        true,
        0,
        &variables,
        &vari_ref_map,
        &func_ref_map,
        &object_names,
        &function_names,
        &script_names,
        &BUILTIN_MODULE.runtime_registry,
    );
    ctx.declared_returns = &declared;
    ctx.type_vars = &BUILTIN_MODULE.type_vars;
    adjust(&mut ctx);
    translate_code_entry(&bytecode, "test_named", &ctx)
}

fn call_inst(argc: u16) -> Instruction {
    Instruction {
        offset: 0,
        opcode: Opcode::Call,
        type1: DataType::Int32,
        type2: DataType::Double,
        operand: Operand::Call {
            function_id: 0,
            argc,
        },
    }
}

/// The type of the value the function returns.
fn returned_type(func: &reincarnate_core::ir::func::Function) -> Type {
    let value = func
        .blocks
        .values()
        .find_map(|block| match block.terminator {
            Terminator::Return(Some(v)) => Some(v),
            _ => None,
        })
        .expect("a returned value");
    func.value_types[value].clone()
}

/// The names of the builtins `func` calls, with the types of the results.
fn builtin_calls(func: &reincarnate_core::ir::func::Function) -> Vec<(&'static str, Type)> {
    func.insts
        .values()
        .filter_map(|i| match &i.op {
            Op::Call { func: f, .. } => Some((
                BUILTIN_MODULE.functions[*f].name.as_str(),
                i.result.map_or(Type::Void, |r| func.value_types[r].clone()),
            )),
            _ => None,
        })
        .collect()
}

/// A call has the return type its callee declares. Where the declaration says only
/// `Value` nothing is known, so the result is a type variable.
#[test]
fn test_call_result_has_the_declared_type() {
    let result = |name, argc: u16| {
        let mut code: Vec<Instruction> = (0..argc)
            .flat_map(|_| [pushi(1), conv_inst(DataType::Int32, DataType::Variable)])
            .collect();
        let offset = u32::from(argc) * 8;
        code.extend([call_inst(argc), ret_inst()]);
        let names = Names {
            functions: &[(name, offset)],
            ..Names::default()
        };
        returned_type(&translate_named(names, code, |_| {}).expect(name).0)
    };
    assert_eq!(result("sqrt", 1), Type::Float(64));
    assert_eq!(result("string", 1), Type::String);
    assert_eq!(result("is_real", 1), Type::Bool);
    assert_eq!(result("ds_list_create", 0), Type::Int(32));
    assert!(matches!(
        result("instance_create_depth", 4),
        Type::InferVar(_)
    ));
}

/// A call of a function that declares no result has none when the program drops it, and
/// an unknown one when the program uses it (the runner gives a value in that case).
#[test]
fn test_void_call_has_a_result_only_when_it_is_used() {
    let names = || Names {
        functions: &[("game_end", 0)],
        ..Names::default()
    };
    let (dropped, _) =
        translate_named(names(), vec![call_inst(0), popz_any(), exit_inst()], |_| {}).unwrap();
    assert_eq!(builtin_calls(&dropped), [("game_end", Type::Void)]);
    let (used, _) = translate_named(names(), vec![call_inst(0), ret_inst()], |_| {}).unwrap();
    assert!(matches!(returned_type(&used), Type::InferVar(_)));
}

/// A builtin instance variable of an object has its declared type; a variable of a struct
/// with the same name, a variable the game defines and one with an unmeasured type do not.
#[test]
fn test_builtin_instance_variable_has_its_declared_type() {
    let read = |name, self_is_object| {
        let names = Names {
            variables: &[(name, 0)],
            ..Names::default()
        };
        let (func, _) = translate_named(names, vec![push_var(-1, 0xA0), ret_inst()], |ctx| {
            ctx.self_is_object = self_is_object
        })
        .unwrap();
        returned_type(&func)
    };
    assert_eq!(read("x", true), Type::Float(64));
    assert_eq!(read("alarm", true), Type::Array(Box::new(Type::Float(64))));
    assert!(matches!(read("x", false), Type::InferVar(_)));
    assert!(matches!(read("hp", true), Type::InferVar(_)));
    assert!(matches!(read("visible", true), Type::InferVar(_)));
}

/// `alarm[0]` of an object is a Real, so arithmetic on it translates.
#[test]
fn test_alarm_element_is_a_real() {
    let names = Names {
        variables: &[("alarm", 8)],
        ..Names::default()
    };
    let code = vec![pushi(-1), pushi(0), push_var(0, 0), ret_inst()];
    let (func, _) = translate_named(names, code, |ctx| ctx.self_is_object = true).unwrap();
    assert_eq!(returned_type(&func), Type::Float(64));
}

/// The rules of a Variable operand whose kind is known, on every bytecode version
/// (docs/gamemaker-runner-probes.md, "A value of a known kind in a Variable").
#[test]
fn test_variable_operands_of_a_known_kind_are_translated() {
    let variable = |ty, value| vec![pushi(value), conv_inst(ty, DataType::Variable)];
    let binary = |operand: Vec<Instruction>, opcode| {
        let mut code = operand;
        code.extend([
            pushi(2),
            Instruction {
                offset: 0,
                opcode,
                type1: DataType::Int32,
                type2: DataType::Variable,
                operand: Operand::None,
            },
            popz_any(),
            exit_inst(),
        ]);
        code
    };
    for version in [15, 16, 17] {
        for (opcode, name) in [
            (Opcode::Add, "add_f64"),
            (Opcode::Sub, "sub_f64"),
            (Opcode::Mul, "mul_f64"),
            (Opcode::Div, "div_f64"),
        ] {
            // An Int32 in a Variable is computed as a Real: it does not wrap.
            let func = translate_gml_for(version, binary(variable(DataType::Int32, 1), opcode));
            let names: Vec<_> = named_calls(&func).into_iter().map(|c| c.0).collect();
            assert_eq!(names, [name], "{version}");
        }
        // A Boolean in a Variable is the number 1 or 0.
        let mut boolean = vec![pushi(1), conv_inst(DataType::Int32, DataType::Bool)];
        boolean.push(conv_inst(DataType::Bool, DataType::Variable));
        let func = translate_gml_for(version, binary(boolean, Opcode::Add));
        let names: Vec<_> = named_calls(&func).into_iter().map(|c| c.0).collect();
        assert!(names.ends_with(&["select", "add_f64"]), "{names:?}");
    }
}

/// An Int64 in a Variable keeps its 64-bit arithmetic on the runners, which the Real the
/// IR stores does not carry, so it stays refused.
#[test]
fn test_an_int64_in_a_variable_stays_refused() {
    let err = translate_expecting_error(vec![
        Instruction {
            offset: 0,
            opcode: Opcode::Push,
            type1: DataType::Int64,
            type2: DataType::Double,
            operand: Operand::Int64(1 << 60),
        },
        conv_inst(DataType::Int64, DataType::Variable),
        pushi(1),
        Instruction {
            offset: 0,
            opcode: Opcode::Add,
            type1: DataType::Int32,
            type2: DataType::Variable,
            operand: Operand::None,
        },
        popz_any(),
        exit_inst(),
    ]);
    assert!(err.contains("Variable-typed operand"), "{err}");
}

/// `Neg` of an Int32 wraps at 32 bits, `Neg` of a number in a Variable does not (results,
/// `mixed.neg.i -2147483648i` and `mixed.neg.v -2147483648i`).
#[test]
fn test_neg_by_operand_type() {
    let neg = |ty| Instruction {
        offset: 0,
        opcode: Opcode::Neg,
        type1: ty,
        type2: DataType::Double,
        operand: Operand::None,
    };
    let int32 = Instruction {
        opcode: Opcode::Push,
        type1: DataType::Int32,
        operand: Operand::Int32(i32::MIN),
        ..pushi(0)
    };
    let func = translate_gml(vec![
        int32.clone(),
        neg(DataType::Int32),
        popz_any(),
        exit_inst(),
    ]);
    assert_eq!(named_calls(&func)[0].0, "sub_i32");
    let func = translate_gml(vec![
        int32,
        conv_inst(DataType::Int32, DataType::Variable),
        neg(DataType::Variable),
        popz_any(),
        exit_inst(),
    ]);
    assert_eq!(named_calls(&func)[0].0, "neg_f64");
}

/// A shift of a Variable is computed at 64 bits by every runner (results, `shift.shl.v.v 1i
/// 31i`), so it is not the 32-bit shift of an Int32, even when the operand is a known number.
#[test]
fn test_a_shift_of_a_variable_is_refused() {
    for version in [15, 16, 17] {
        for opcode in [Opcode::Shl, Opcode::Shr] {
            for (t1, t2) in [
                (DataType::Int32, DataType::Variable),
                (DataType::Variable, DataType::Int32),
                (DataType::Variable, DataType::Variable),
            ] {
                let err = translate_expecting_error_for(version, binary_arith(opcode, t1, t2));
                assert!(err.contains("at 64 bits"), "{version} {opcode:?}: {err}");
            }
        }
    }
}

/// A handle in a Variable stays refused: adding to one is an error on the bytecode 17
/// runners (results `bc17-*.tsv`, `handle.ds_list_create add.d.v 0.5`).
#[test]
fn test_arithmetic_on_a_handle_stays_refused() {
    let names = Names {
        functions: &[("ds_list_create", 0)],
        ..Names::default()
    };
    let code = vec![
        call_inst(0),
        pushi(1),
        Instruction {
            offset: 0,
            opcode: Opcode::Add,
            type1: DataType::Int32,
            type2: DataType::Variable,
            operand: Operand::None,
        },
        popz_any(),
        exit_inst(),
    ];
    let err = translate_named(names, code, |_| {}).unwrap_err();
    assert!(err.contains("Variable-typed operand"), "{err}");
}

// -----------------------------------------------------------------------
// The stack-top marker (-9) and the order of a compound write
// -----------------------------------------------------------------------

/// `with (<call>)` in bytecode 17 is the target, `-9`, `pushenv`: the block runs for the
/// target (results `bc17-*.tsv`, `instance.with`), not for self.
#[test]
fn test_with_on_a_marked_target_iterates_the_target() {
    let branch = |opcode, byte_offset| Instruction {
        offset: 0,
        opcode,
        type1: DataType::Double,
        type2: DataType::Double,
        operand: Operand::Branch(byte_offset),
    };
    let code = vec![
        call_inst(0),                // 0
        pushi(-9),                   // 8
        branch(Opcode::PushEnv, 16), // 12, to 28
        push_var(-1, 0xA0),          // 16
        popz_any(),                  // 24
        branch(Opcode::PopEnv, -12), // 28, to 16
        exit_inst(),                 // 32
    ];
    let names = Names {
        variables: &[("hp", 16)],
        functions: &[("instance_create_depth", 0)],
    };
    let (func, closures) = translate_named(names, code, |_| {}).unwrap();
    assert_eq!(closures.len(), 1, "the body is a closure, not inlined");
    let target = func
        .insts
        .values()
        .find_map(|i| match &i.op {
            Op::Call { func: f, .. }
                if BUILTIN_MODULE.functions[*f].name == "instance_create_depth" =>
            {
                i.result
            }
            _ => None,
        })
        .unwrap();
    let iterated = func.insts.values().any(|i| match &i.op {
        Op::Call { func: f, args } => {
            BUILTIN_MODULE.functions[*f].name == "GameMaker.Instance.withInstances"
                && args.contains(&target)
        }
        _ => false,
    });
    assert!(iterated, "{:?}", builtin_calls(&func));
}

/// `inst.hp += 5` leaves the new value above the instance and writes with `pop.i.v`
/// (results, `instance.compound`: 37 becomes 42).
#[test]
fn test_compound_member_write_takes_the_value_from_the_top() {
    let code = vec![
        call_inst(0),                 // 0
        pushi(-9),                    // 8
        dup_inst(4, DataType::Int32), // 12
        push_var(0, 0x80),            // 16
        popz_any(),                   // 24
        push_double(5.0),             // 28
        compound_pop_var(0, 0x80),    // 40
        exit_inst(),
    ];
    let names = Names {
        variables: &[("hp", 16), ("hp", 40)],
        functions: &[("instance_create_depth", 0)],
    };
    let (func, _) = translate_named(names, code, |_| {}).unwrap();
    let args = func
        .insts
        .values()
        .find_map(|i| match &i.op {
            Op::Call { func: f, args }
                if BUILTIN_MODULE.functions[*f].name == "GameMaker.Instance.setField" =>
            {
                Some(args.clone())
            }
            _ => None,
        })
        .expect("setField");
    let created = func.insts.values().find_map(|i| match &i.op {
        Op::Call { func: f, .. }
            if BUILTIN_MODULE.functions[*f].name == "instance_create_depth" =>
        {
            i.result
        }
        _ => None,
    });
    assert_eq!(Some(args[1]), created, "the target is the instance");
    assert_eq!(float_const_of(&func, args[3]), Some(5.0), "the value is 5");
}

/// An array reference to a global names the global, not a field of self.
#[test]
fn test_global_array_element_is_read_from_the_global() {
    let names = Names {
        variables: &[("scores", 8)],
        ..Names::default()
    };
    let code = vec![pushi(-5), pushi(0), push_var(0, 0), ret_inst()];
    let (func, _) = translate_named(names, code, |_| {}).unwrap();
    assert!(builtin_calls(&func)
        .iter()
        .any(|(name, _)| *name == "GameMaker.Global.get"));
    assert!(!collect_ops(&func)
        .iter()
        .any(|op| matches!(op, Op::GetField { .. })));
}
