use datawin::bytecode::decode::{Instruction, Operand};
use datawin::bytecode::opcode::Opcode;
use datawin::bytecode::types::InstanceType;
use reincarnate_core::ir::builder::FunctionBuilder;
use reincarnate_core::ir::inst::Op;
use reincarnate_core::ir::ty::Type;
use reincarnate_core::ir::value::{Constant, ValueId};

use super::{
    constants::{gml_builtin_constant, is_pointer_constant},
    object_fields::declared_field_type,
    operand_stack::{gml_slot_units, is_stack_top_marker, OperandStack, Slot},
    parse_argument_index, resolve_variable_name, CodeUnit, TranslateCtx, Variables,
};

/// Coerce a compile-time constant to an `i64` integer value.
///
/// An integer operand is a `Constant::Float`: GML has one numeric type at the
/// source level. An `Int64` operand is a `Constant::Int64`.
pub(super) fn const_as_i64(c: &Constant) -> Option<i64> {
    match c {
        Constant::Int(n) => Some(i64::from(*n)),
        Constant::Int64(n) => Some(*n),
        Constant::Float(f) => {
            let i = *f as i64;
            (i as f64 == *f).then_some(i)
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

/// Whether the value pushed before `rest` is the constructor reference of an
/// `@@NewGMLObject@@` call: only `Conv`s lie between the push and the call.
fn feeds_new_gml_object(rest: &[Instruction], ctx: &TranslateCtx) -> bool {
    rest.iter()
        .find(|i| i.opcode != Opcode::Conv)
        .is_some_and(|next| {
            next.opcode == Opcode::Call && ctx.function_name_at(next) == Some("@@NewGMLObject@@")
        })
}

/// Translate a push instruction.
pub(super) fn translate_push(
    unit: &CodeUnit,
    inst_idx: usize,
    fb: &mut FunctionBuilder,
    stack: &mut OperandStack<ValueId>,
    vars: &mut Variables,
    ctx: &TranslateCtx,
) -> Result<(), String> {
    let inst = &unit.instructions[inst_idx];
    let value = match &inst.operand {
        Operand::Int16(v) => fb.const_float(*v as f64),
        Operand::Int32(v) => {
            if let Some(name) = ctx.function_name_at(inst) {
                // The operand bits of a function reference are not a number: the
                // compiler overwrites them with the next link of the FUNC
                // chunk's occurrence chain (UndertaleModTool `UndertaleCode.cs`
                // reads a Push Int32 operand as a function reference and
                // disassembles it as `[function]name`). The value is a function
                // value for `name`; the only consumer translated is the
                // constructor reference of `@@NewGMLObject@@`, which reads the
                // function from the instruction's address and discards this value.
                if !feeds_new_gml_object(&unit.instructions[inst_idx + 1..], ctx) {
                    return Err(format!(
                        "{:#x}: reference to function {name} used as a value is not translated (function values are not supported)",
                        inst.offset
                    ));
                }
            }
            fb.const_float(*v as f64)
        }
        Operand::Int64(v) => fb.const_int64(*v),
        Operand::Double(v) => fb.const_float(*v),
        Operand::StringIndex(idx) => {
            let s = ctx.string_table.get(*idx as usize).ok_or_else(|| {
                format!(
                    "string index {} out of range (table size={})",
                    idx,
                    ctx.string_table.len()
                )
            })?;
            fb.const_string(s)
        }
        Operand::Variable { .. } => {
            let value = read_variable(unit, inst, fb, stack, vars, ctx)?;
            stack.push_variable(value);
            return Ok(());
        }
        _ => {
            return Err(format!(
                "{:#x}: unexpected Push operand {:?}",
                inst.offset, inst.operand
            ));
        }
    };
    stack.push_slot(Slot {
        value,
        units: gml_slot_units(inst.type1),
        stack_top_marker: is_stack_top_marker(inst, ctx.bytecode_version),
    });
    Ok(())
}

/// Whose variable an access names.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Scope {
    /// `self`, or a builtin variable (`InstanceType.Builtin`).
    Own,
    Local,
    Global,
    Other,
    All,
    /// The arguments of the function (`InstanceType.Argument`).
    Argument,
    /// The instances of an object, or a room instance, by id.
    Object(i64),
    /// An instance or a struct in a value.
    Value(ValueId),
}

/// The scope an instance code names: the instance field of the instruction, or
/// a constant instance operand on the stack.
fn scope_of_code(
    code: i64,
    inst: &Instruction,
    vars: &Variables,
    ctx: &TranslateCtx,
) -> Result<Scope, String> {
    if code >= 0 {
        // The GameMaker compiler sometimes uses the owning object's index (or a
        // parent's index) as the instance type for self-references instead of -1
        // (Own). Normalize here. (Unverified, TODO.md.)
        //
        // Exception: in a with-block, `self` is the iteration target, not the
        // instance the event belongs to.
        let own = usize::try_from(code).is_ok_and(|index| {
            ctx.self_object_index == Some(index) || ctx.ancestor_indices.contains(&index)
        });
        return Ok(
            if own && ctx.has_self && !ctx.is_with_body && vars.with_self.is_none() {
                Scope::Own
            } else {
                Scope::Object(code)
            },
        );
    }
    let instance_type = i16::try_from(code).ok().and_then(InstanceType::from_i16);
    let refusal = |what: &str| {
        Err(format!(
            "{:#x}: {:?} of a variable of {what} is not translated",
            inst.offset, inst.opcode
        ))
    };
    match instance_type {
        Some(InstanceType::Own | InstanceType::Builtin) => Ok(Scope::Own),
        Some(InstanceType::Other) => Ok(Scope::Other),
        Some(InstanceType::All) => Ok(Scope::All),
        Some(InstanceType::Global) => Ok(Scope::Global),
        Some(InstanceType::Local) => Ok(Scope::Local),
        Some(InstanceType::Arg) => Ok(Scope::Argument),
        // The runner raises an error for an instance that does not exist, which the
        // IR cannot express.
        Some(InstanceType::Noone) => refusal("noone (-4)"),
        // A static belongs to the function, not to `self`; the IR has no storage
        // for it.
        Some(InstanceType::Static) => refusal("a function's statics (instance type -16)"),
        _ => refusal(&format!("instance type {code}")),
    }
}

/// The operands of a variable reference, resolved.
struct Reference {
    name: String,
    scope: Scope,
    index: Option<ValueId>,
}

fn resolve_reference(
    inst: &Instruction,
    operands: super::operand_stack::ReferenceOperands<ValueId>,
    fb: &mut FunctionBuilder,
    vars: &Variables,
    ctx: &TranslateCtx,
) -> Result<Reference, String> {
    let Operand::Variable { instance, .. } = inst.operand else {
        return Err(format!(
            "{:#x}: {:?} has no variable operand",
            inst.offset, inst.opcode
        ));
    };
    let scope = match operands.instance {
        None => scope_of_code(i64::from(instance), inst, vars, ctx)?,
        Some(target) => match fb.try_resolve_const(target).and_then(|c| const_as_i64(&c)) {
            Some(code) => scope_of_code(code, inst, vars, ctx)?,
            None => scope_of_value(target, fb, vars, ctx),
        },
    };
    Ok(Reference {
        name: resolve_variable_name(inst, ctx)?,
        scope,
        index: operands.index,
    })
}

/// The scope of an instance held in a value: `self`, `other` and `global` when
/// the value is one of them (`@@This@@`, `@@Other@@`, `@@Global@@`).
fn scope_of_value(
    target: ValueId,
    fb: &FunctionBuilder,
    vars: &Variables,
    ctx: &TranslateCtx,
) -> Scope {
    let loaded_from = match fb.defining_op(target) {
        Some(Op::Load(slot)) => Some(*slot),
        Some(Op::Call { func, .. }) if ctx.registry.get("@@Global@@") == Some(func) => {
            return Scope::Global;
        }
        _ => None,
    };
    let is_self = match vars.with_self {
        Some(slot) => loaded_from == Some(slot),
        None => ctx.has_self && ctx.self_param(fb) == target,
    };
    let is_other = match vars.with_other {
        Some((slot, _)) => loaded_from == Some(slot),
        None => ctx.has_other && ctx.other_param(fb) == target,
    };
    if is_self {
        Scope::Own
    } else if is_other {
        Scope::Other
    } else {
        Scope::Value(target)
    }
}

/// The type of a variable read: the declared type of a builtin instance variable
/// when the receiver is an object instance, otherwise untyped (the source does
/// not declare the type of a variable).
fn variable_type(fb: &mut FunctionBuilder, name: &str, receiver_is_object: bool) -> Type {
    receiver_is_object
        .then(|| declared_field_type(name))
        .flatten()
        .unwrap_or_else(|| fb.fresh_var())
}

/// The type of an element of an array of type `array`.
pub(super) fn element_type(fb: &mut FunctionBuilder, array: &Type) -> Type {
    match array {
        Type::Array(element) => (**element).clone(),
        _ => fb.fresh_var(),
    }
}

/// `array[index]`.
pub(super) fn read_element(fb: &mut FunctionBuilder, array: ValueId, index: ValueId) -> ValueId {
    let array_ty = fb.value_type(array);
    let ty = element_type(fb, &array_ty);
    fb.get_index(array, index, ty)
}

/// The operand that names an object or a room instance for `getOn` and `setOn`.
fn object_operand(
    fb: &mut FunctionBuilder,
    id: i64,
    inst: &Instruction,
    ctx: &TranslateCtx,
) -> Result<ValueId, String> {
    match usize::try_from(id).ok().and_then(|i| ctx.obj_names.get(i)) {
        Some(name) => Ok(fb.const_string(name)),
        None => const_instance_id(fb, id, inst),
    }
}

/// The value of argument `n`: the copy a with-body closure captured, or the
/// formal parameter.
fn read_argument(
    inst: &Instruction,
    n: usize,
    fb: &mut FunctionBuilder,
    vars: &Variables,
    ctx: &TranslateCtx,
) -> Result<ValueId, String> {
    if let Some(&slot) = vars.locals.get(&format!("_argument{n}")) {
        return Ok(super::load_slot(fb, slot));
    }
    ctx.argument_param(fb, n).ok_or_else(|| {
        format!(
            "{:#x}: read of argument{n}, which the function does not declare",
            inst.offset
        )
    })
}

/// The slot of local `name`, created when the code has no declaration of it.
fn local_slot(fb: &mut FunctionBuilder, vars: &mut Variables, name: &str) -> ValueId {
    if let Some(&slot) = vars.locals.get(name) {
        return slot;
    }
    let ty = fb.fresh_var();
    let slot = fb.alloc(ty);
    fb.name_value(slot, name.to_string());
    vars.locals.insert(name.to_string(), slot);
    slot
}

/// Read a value through one of the runtime's variable getters.
fn call_getter(
    fb: &mut FunctionBuilder,
    getter: &str,
    args: &[ValueId],
    ty: Type,
) -> Result<ValueId, String> {
    fb.try_call_named(getter, args, ty)
        .map_err(|e| e.to_string())
}

/// The function argument a reference in `scope` names, if it names one:
/// `argumentN`.
fn argument_index(name: &str, scope: Scope, unit: &CodeUnit, vars: &Variables) -> Option<usize> {
    let n = parse_argument_index(name)?;
    match scope {
        Scope::Own | Scope::Argument => Some(n),
        // `global.argumentN` is the argument when the scan of the whole function
        // found it to be: see `ImplicitArgScan::global_arg_count`.
        Scope::Global
            if unit.global_arg_count > 0 || vars.locals.contains_key(&format!("_argument{n}")) =>
        {
            Some(n)
        }
        _ => None,
    }
}

/// Translate a Push with Variable operand (load from variable).
fn read_variable(
    unit: &CodeUnit,
    inst: &Instruction,
    fb: &mut FunctionBuilder,
    stack: &mut OperandStack<ValueId>,
    vars: &mut Variables,
    ctx: &TranslateCtx,
) -> Result<ValueId, String> {
    let operands = stack.pop_reference(inst)?;
    let Reference { name, scope, index } = resolve_reference(inst, operands, fb, vars, ctx)?;

    let rest_parameter = |what: &str| {
        vars.locals.get("_args").copied().ok_or_else(|| {
            format!(
                "{:#x}: {what} in code that has no rest parameter (e.g. inside a with-body)",
                inst.offset
            )
        })
    };
    if let (Some(index), "argument") = (index, name.as_str()) {
        // `argument[N]` is the parameter; `argument[expr]` indexes the rest
        // parameter the function has.
        return match fb.try_resolve_const(index).and_then(|c| const_as_i64(&c)) {
            Some(n) => {
                let n = usize::try_from(n)
                    .map_err(|_| format!("{:#x}: negative argument index {n}", inst.offset))?;
                read_argument(inst, n, fb, vars, ctx)
            }
            None => {
                let rest = rest_parameter("argument[expr]")?;
                Ok(read_element(fb, rest, index))
            }
        };
    }
    if name == "argument_count"
        && matches!(scope, Scope::Own | Scope::Global | Scope::Argument)
        && index.is_none()
    {
        // The number of arguments passed to the current script call. A script that
        // reads it takes a rest parameter.
        let rest = rest_parameter("argument_count is read")?;
        return Ok(fb.get_field(rest, "length", Type::Float(64)));
    }

    let base = if let Some(n) = argument_index(&name, scope, unit, vars) {
        read_argument(inst, n, fb, vars, ctx)?
    } else {
        // The runtime's `getOn` takes the index itself.
        let on_object = |fb: &mut FunctionBuilder, target: ValueId, is_object: bool| {
            let name_val = fb.const_string(&name);
            let ty = variable_type(fb, &name, is_object);
            match index {
                Some(index) => {
                    let ty = element_type(fb, &ty);
                    call_getter(
                        fb,
                        "GameMaker.Instance.getOn",
                        &[unit.rt_val, target, name_val, index],
                        ty,
                    )
                }
                None => call_getter(
                    fb,
                    "GameMaker.Instance.getOn",
                    &[unit.rt_val, target, name_val],
                    ty,
                ),
            }
        };
        match scope {
            Scope::Local => {
                let slot = local_slot(fb, vars, &name);
                super::load_slot(fb, slot)
            }
            Scope::Own if is_pointer_constant(&name) => {
                return Err(format!(
                    "{:#x}: the pointer constant {name} is not translated (the IR has no pointer type)",
                    inst.offset
                ));
            }
            Scope::Own => match gml_builtin_constant(&name) {
                Some(constant) => match constant {
                    Constant::Null => fb.const_null(),
                    Constant::Bool(b) => fb.const_bool(b),
                    Constant::Int(n) => fb.const_int(n),
                    Constant::Int64(n) => fb.const_int64(n),
                    Constant::UInt(n) => fb.const_uint(n),
                    Constant::Float(f) => fb.const_float(f),
                    Constant::String(s) => fb.const_string(s),
                },
                None => match vars.self_value(fb, ctx) {
                    Some(self_val) => {
                        let ty = variable_type(fb, &name, vars.self_is_object(ctx));
                        fb.get_field(self_val, &name, ty)
                    }
                    None if index.is_some() => {
                        return Err(format!(
                            "{:#x}: read of self.{name} in code that has no self",
                            inst.offset
                        ));
                    }
                    // Code without self: the variable is a global.
                    None => {
                        let name_val = fb.const_string(&name);
                        let ty = fb.fresh_var();
                        call_getter(fb, "GameMaker.Global.get", &[unit.rt_val, name_val], ty)?
                    }
                },
            },
            Scope::Global => {
                let name_val = fb.const_string(&name);
                let ty = fb.fresh_var();
                call_getter(fb, "GameMaker.Global.get", &[unit.rt_val, name_val], ty)?
            }
            Scope::Other => match vars.other_value(fb, ctx) {
                Some((other, is_object)) => {
                    let ty = variable_type(fb, &name, is_object);
                    fb.get_field(other, &name, ty)
                }
                None => {
                    let name_val = fb.const_string(&name);
                    let ty = variable_type(fb, &name, !ctx.has_structs());
                    call_getter(
                        fb,
                        "GameMaker.Instance.getOther",
                        &[unit.rt_val, name_val],
                        ty,
                    )?
                }
            },
            Scope::All if index.is_some() => return Err(indexed_all_error(inst, &name)),
            Scope::All => {
                let name_val = fb.const_string(&name);
                let ty = variable_type(fb, &name, true);
                call_getter(
                    fb,
                    "GameMaker.Instance.getAll",
                    &[unit.rt_val, name_val],
                    ty,
                )?
            }
            Scope::Argument => return Err(argument_scope_error(inst, &name)),
            Scope::Object(id) => {
                let target = object_operand(fb, id, inst, ctx)?;
                return on_object(fb, target, true);
            }
            Scope::Value(target) => {
                let is_object =
                    !ctx.has_structs() || matches!(fb.value_type(target), Type::ClassRef(_));
                if matches!(fb.value_type(target), Type::Instance(..)) {
                    let ty = variable_type(fb, &name, is_object);
                    fb.get_field(target, &name, ty)
                } else if index.is_some() {
                    return on_object(fb, target, is_object);
                } else {
                    let name_val = fb.const_string(&name);
                    let ty = variable_type(fb, &name, is_object);
                    call_getter(
                        fb,
                        "GameMaker.Instance.getField",
                        &[unit.rt_val, target, name_val],
                        ty,
                    )?
                }
            }
        }
    };
    Ok(match index {
        Some(index) => read_element(fb, base, index),
        None => base,
    })
}

fn indexed_all_error(inst: &Instruction, name: &str) -> String {
    format!(
        "{:#x}: {:?} of an element of all.{name} is not translated (the runtime has no indexed access to every instance)",
        inst.offset, inst.opcode
    )
}

fn argument_scope_error(inst: &Instruction, name: &str) -> String {
    format!(
        "{:#x}: {:?} of {name} with the argument instance type (-15) is not translated: it names no argument",
        inst.offset, inst.opcode
    )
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
pub(super) fn translate_pop(
    unit: &CodeUnit,
    inst: &Instruction,
    fb: &mut FunctionBuilder,
    stack: &mut OperandStack<ValueId>,
    vars: &mut Variables,
    ctx: &TranslateCtx,
) -> Result<(), String> {
    let (operands, value) = stack.pop_store(inst)?;
    let Reference { name, scope, index } = resolve_reference(inst, operands, fb, vars, ctx)?;

    // A local of the same name is not the builtin.
    if scope != Scope::Local && SINGLE_PRECISION_BUILTINS.contains(&name.as_str()) {
        return Err(format!(
            "{:#x}: write to {name} (a single precision floating point builtin variable; the IR cannot express float32 rounding) is not translated",
            inst.offset
        ));
    }
    if index.is_some() && name == "argument" {
        return Err(argument_write_error(inst, "argument[]"));
    }
    if parse_argument_index(&name).is_some()
        && matches!(scope, Scope::Own | Scope::Argument | Scope::Global)
    {
        return Err(argument_write_error(inst, &name));
    }

    let set = |fb: &mut FunctionBuilder, setter: &str, args: &[ValueId]| {
        fb.try_call_named(setter, args, Type::Void)
            .map(|_| ())
            .map_err(|e| e.to_string())
    };
    // The runtime's `setOn` takes the index itself.
    let on_object = |fb: &mut FunctionBuilder, target: ValueId| {
        let name_val = fb.const_string(&name);
        let mut args = vec![unit.rt_val, target, name_val];
        args.extend(index);
        args.push(value);
        set(fb, "GameMaker.Instance.setOn", &args)
    };
    let on_field = |fb: &mut FunctionBuilder, receiver: ValueId, is_object: bool| match index {
        Some(index) => {
            let ty = variable_type(fb, &name, is_object);
            let array = fb.get_field(receiver, &name, ty);
            fb.set_index(array, index, value);
        }
        None => fb.set_field(receiver, &name, value),
    };

    match scope {
        Scope::Local => {
            let slot = local_slot(fb, vars, &name);
            match index {
                Some(index) => {
                    let array = super::load_slot(fb, slot);
                    fb.set_index(array, index, value);
                }
                None => fb.store(slot, value),
            }
            Ok(())
        }
        Scope::Own => match vars.self_value(fb, ctx) {
            Some(self_val) => {
                on_field(fb, self_val, vars.self_is_object(ctx));
                Ok(())
            }
            // Code without self (room creation code).
            None if index.is_some() => {
                let self_id = fb.const_int(-1);
                on_object(fb, self_id)
            }
            None => {
                let name_val = fb.const_string(&name);
                set(fb, "GameMaker.Global.set", &[unit.rt_val, name_val, value])
            }
        },
        Scope::Global => {
            let name_val = fb.const_string(&name);
            match index {
                Some(index) => {
                    let ty = fb.fresh_var();
                    let array =
                        call_getter(fb, "GameMaker.Global.get", &[unit.rt_val, name_val], ty)?;
                    fb.set_index(array, index, value);
                    Ok(())
                }
                None => set(fb, "GameMaker.Global.set", &[unit.rt_val, name_val, value]),
            }
        }
        Scope::Other => match vars.other_value(fb, ctx) {
            Some((other, is_object)) => {
                on_field(fb, other, is_object);
                Ok(())
            }
            None => {
                let name_val = fb.const_string(&name);
                match index {
                    Some(index) => {
                        let ty = variable_type(fb, &name, !ctx.has_structs());
                        let array = call_getter(
                            fb,
                            "GameMaker.Instance.getOther",
                            &[unit.rt_val, name_val],
                            ty,
                        )?;
                        fb.set_index(array, index, value);
                        Ok(())
                    }
                    None => set(
                        fb,
                        "GameMaker.Instance.setOther",
                        &[unit.rt_val, name_val, value],
                    ),
                }
            }
        },
        Scope::All if index.is_some() => Err(indexed_all_error(inst, &name)),
        Scope::All => {
            let name_val = fb.const_string(&name);
            set(
                fb,
                "GameMaker.Instance.setAll",
                &[unit.rt_val, name_val, value],
            )
        }
        Scope::Argument => Err(argument_scope_error(inst, &name)),
        Scope::Object(id) => {
            let target = object_operand(fb, id, inst, ctx)?;
            on_object(fb, target)
        }
        Scope::Value(target) if matches!(fb.value_type(target), Type::Instance(..)) => {
            on_field(fb, target, !ctx.has_structs());
            Ok(())
        }
        Scope::Value(target) if index.is_some() => on_object(fb, target),
        Scope::Value(target) => {
            let name_val = fb.const_string(&name);
            set(
                fb,
                "GameMaker.Instance.setField",
                &[unit.rt_val, target, name_val, value],
            )
        }
    }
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
