use reincarnate_core::error::CoreError;
use reincarnate_core::ir::func::FuncId;
use reincarnate_core::ir::inst::CmpKind;
use reincarnate_core::ir::module::Module;
use reincarnate_core::ir::ty::{FunctionSig, Type};

use crate::function_bodies;
use crate::translate::runner::Target;

/// The `FuncId` of a registered runtime stub; a missing stub is an error.
fn runtime_fid(module: &Module, name: &str) -> Result<FuncId, CoreError> {
    module.lookup_runtime(name).ok_or_else(|| {
        CoreError::Project(format!("runtime bodies: '{name}' not in runtime registry"))
    })
}

/// Register `alias` as another name for the registered runtime function
/// `target`; a missing target is an error.
fn register_alias(module: &mut Module, alias: &str, target: &str) -> Result<(), CoreError> {
    let fid = runtime_fid(module, target)?;
    module.register_alias(alias, fid)
}

/// Attach the IR bodies of the runtime library to the stubs that `register_runtime` created.
///
/// `target` chooses the bodies that depend on the runner (`function_bodies`).
pub fn register_runtime_bodies(module: &mut Module, target: Target) -> Result<(), CoreError> {
    register_alias(module, "colour_get_red", "color_get_red")?;
    register_alias(module, "colour_get_green", "color_get_green")?;
    register_alias(module, "colour_get_blue", "color_get_blue")?;
    register_alias(module, "make_colour_rgb", "make_color_rgb")?;
    register_alias(module, "merge_colour", "merge_color")?;
    register_alias(module, "colour_get_value", "color_get_value")?;
    register_alias(module, "colour_get_saturation", "color_get_saturation")?;
    register_alias(module, "colour_get_hue", "color_get_hue")?;
    register_alias(module, "make_colour_hsv", "make_color_hsv")?;
    attach_body_array_length(module)?;
    attach_body_array_length_1d(module)?;
    attach_body_array_contains(module)?;
    register_operator_bodies(module)?;
    // These call the shared functions of the operator bodies.
    function_bodies::attach(module, target)?;
    attach_body_is_nan(module)?;
    attach_body_is_infinity(module)?;
    attach_body_is_bool(module)?;
    attach_body_is_real(module)?;
    attach_body_is_string(module)?;
    attach_body_is_undefined(module)?;
    attach_body_is_array(module)?;
    attach_body_is_method(module)?;
    attach_body_array_copy(module)?;
    attach_body_array_equals(module)?;
    attach_body_array_get(module)?;
    attach_body_array_set(module)?;
    attach_body_array_height_2d(module)?;
    attach_body_array_pop(module)?;
    attach_body_array_delete(module)?;
    attach_body_array_insert(module)?;
    attach_body_array_resize(module)?;
    attach_body_array_get_index(module)?;
    attach_body_array_sort(module)?;
    Ok(())
}

/// Attach the IR bodies of the functions the bytecode operators lower to
/// (`register_gml_operator_builtins`).
pub(crate) fn register_operator_bodies(module: &mut Module) -> Result<(), CoreError> {
    attach_epsilon_comparisons(module)?;
    attach_real_conversions(module)?;
    crate::c_library::attach(module)?;
    Ok(())
}

// ---------------------------------------------------------------------------
// array_length(array: Array(Unknown)) -> Float(64)
//   JS: arr.length
// ---------------------------------------------------------------------------

fn attach_body_array_length(module: &mut Module) -> Result<(), CoreError> {
    module.attach_runtime_body(
        "array_length",
        &[Type::Array(Box::new(Type::Value))],
        Type::Float(64),
        |b| {
            let arr = b.param(0);
            let result = b.try_call_named("array_length_arr", &[arr], Type::Float(64))?;
            b.ret(Some(result));
            Ok(())
        },
    )?;
    Ok(())
}

// ---------------------------------------------------------------------------
// array_length_1d(array: Array(Unknown)) -> Float(64)
//   Alias for array_length; identical behaviour.
//   JS: arr.length
// ---------------------------------------------------------------------------

fn attach_body_array_length_1d(module: &mut Module) -> Result<(), CoreError> {
    module.attach_runtime_body(
        "array_length_1d",
        &[Type::Array(Box::new(Type::Value))],
        Type::Float(64),
        |b| {
            let arr = b.param(0);
            let result = b.try_call_named("array_length_arr", &[arr], Type::Float(64))?;
            b.ret(Some(result));
            Ok(())
        },
    )?;
    Ok(())
}

// ---------------------------------------------------------------------------
// array_contains(array: Array(Unknown), value: Unknown) -> Bool
//   GML: checks if value is in array
//   JS: arr.includes(value)
// ---------------------------------------------------------------------------

fn attach_body_array_contains(module: &mut Module) -> Result<(), CoreError> {
    module.attach_runtime_body(
        "array_contains",
        &[Type::Array(Box::new(Type::Value)), Type::Value],
        Type::Bool,
        |b| {
            let arr = b.param(0);
            let val = b.param(1);
            let result = b.try_call_named("array_contains_arr", &[arr, val], Type::Bool)?;
            b.ret(Some(result));
            Ok(())
        },
    )?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Number comparisons with the math_set_epsilon epsilon
//
// `eps_{eq,ne,lt,le,gt,ge}_f64(rt, a, b) -> Bool`, the GML `==`, `!=`, `<`,
// `<=`, `>`, `>=` on two numbers, as the bytecode 15 and 16 runners compute them
// (`cmpx.cmp.*` cases of `docs/gamemaker-runner-probes/results/*.tsv`, all 618
// points on the Windows bytecode 15, the two Linux bytecode 15 and the bytecode
// 16 runners):
//
//   f = a - b          (NaN when an operand is NaN or the two are equal infinities)
//   ==: |f| <= eps     !=: |f| > eps     <: f < -eps     >: f > eps
//   <=: f <= eps       >=: f >= -eps
//
// A comparison with a NaN is false, so when `f` is NaN every one of the six is
// false. `eps` is `math_get_epsilon()` of the runtime instance (1e-5 by default;
// `eq` at a difference of 1e-6 and not at 1e-5: `cmp.cmp.Equal.d.d 1.0
// 1.000001`, `1.00001`). The bytecode 17 runners follow no rule that was
// found for a NaN or an infinity, so the translation uses these bodies there
// for finite operands only.
// ---------------------------------------------------------------------------

fn attach_epsilon_comparisons(module: &mut Module) -> Result<(), CoreError> {
    let rt_ty = module
        .runtime_type_id
        .map(|id| Type::Instance(id, vec![]))
        .ok_or_else(|| CoreError::Project("runtime bodies: no GameRuntime type".to_string()))?;
    for kind in [
        CmpKind::Eq,
        CmpKind::Ne,
        CmpKind::Lt,
        CmpKind::Le,
        CmpKind::Gt,
        CmpKind::Ge,
    ] {
        module.attach_runtime_body(
            epsilon_comparison_name(kind),
            &[rt_ty.clone(), Type::Float(64), Type::Float(64)],
            Type::Bool,
            |b| {
                let rt = b.param(0);
                let a = b.param(1);
                let bv = b.param(2);
                let eps = b.try_call_named("math_get_epsilon", &[rt], Type::Float(64))?;
                let diff = b.sub(a, bv)?;
                let result = match kind {
                    CmpKind::Eq | CmpKind::Ne => {
                        let abs = b.try_call_named("abs_f64", &[diff], Type::Float(64))?;
                        if kind == CmpKind::Eq {
                            b.cmp(CmpKind::Le, abs, eps)
                        } else {
                            b.cmp(CmpKind::Gt, abs, eps)
                        }
                    }
                    CmpKind::Lt => {
                        let neg_eps = b.neg(eps)?;
                        b.cmp(CmpKind::Lt, diff, neg_eps)
                    }
                    CmpKind::Gt => b.cmp(CmpKind::Gt, diff, eps),
                    CmpKind::Le => b.cmp(CmpKind::Le, diff, eps),
                    CmpKind::Ge => {
                        let neg_eps = b.neg(eps)?;
                        b.cmp(CmpKind::Ge, diff, neg_eps)
                    }
                };
                b.ret(Some(result));
                Ok(())
            },
        )?;
    }
    Ok(())
}

/// The runtime function name of the epsilon comparison for `kind`.
pub(crate) fn epsilon_comparison_name(kind: CmpKind) -> &'static str {
    match kind {
        CmpKind::Eq => "eps_eq_f64",
        CmpKind::Ne => "eps_ne_f64",
        CmpKind::Lt => "eps_lt_f64",
        CmpKind::Le => "eps_le_f64",
        CmpKind::Gt => "eps_gt_f64",
        CmpKind::Ge => "eps_ge_f64",
    }
}

// ---------------------------------------------------------------------------
// Real conversions of the VM runners
//
// `real_to_int32_f64(x) -> Float64`: `Conv` Double to Int32. A value whose
// truncation is within the 32-bit signed range truncates toward zero; every
// other value, a NaN and both infinities give `-2147483648`
// (`toi.conv.d.i` and `toi.conv.v.i` rows: 3e9, -3e9, 2147483648, -2147483649,
// 2^32, 1e20, NaN, inf give -2147483648; 2147483647.5, -0.5, 1.9, -1.9 give
// 2147483647, 0, 1, -1; identical on all six runners). The result stays in the
// Real-typed slot every Int32 stack value has.
//
// `real_to_int64_f64(x) -> Int64`: `Conv` Double to Int64, the same rule at 64
// bits (`tol.conv.d.l` and `tol.conv.v.l` rows: 1e19, -1e19, 2^63, -2^63,
// 1e300, NaN, inf, -inf give -9223372036854775808; 1.5, -1.5, 0.99,
// 4294967296.5 give 1, -1, 0, 4294967296).
// ---------------------------------------------------------------------------

fn attach_real_conversions(module: &mut Module) -> Result<(), CoreError> {
    module.attach_runtime_body(
        "real_to_int32_f64",
        &[Type::Float(64)],
        Type::Float(64),
        |b| {
            let x = b.param(0);
            let below = b.const_float(-2147483649.0);
            let above = b.const_float(2147483648.0);
            // A comparison with a NaN is false, so a NaN is out of range.
            let over_low = b.cmp(CmpKind::Gt, x, below);
            let under_high = b.cmp(CmpKind::Lt, x, above);
            let in_range = b.bool_and(over_low, under_high);
            let truncated = b.try_call_named("trunc_f64", &[x], Type::Float(64))?;
            // `-0` has no Int32 counterpart.
            let zero = b.const_float(0.0);
            let whole = b.add(truncated, zero)?;
            let min = b.const_float(-2147483648.0);
            let result = b.select(in_range, whole, min, Type::Float(64));
            b.ret(Some(result));
            Ok(())
        },
    )?;
    module.attach_runtime_body(
        "real_to_int64_f64",
        &[Type::Float(64)],
        Type::Int(64),
        |b| {
            let x = b.param(0);
            let low = b.const_float(-9223372036854775808.0);
            let high = b.const_float(9223372036854775808.0);
            let over_low = b.cmp(CmpKind::Ge, x, low);
            let under_high = b.cmp(CmpKind::Lt, x, high);
            let in_range = b.bool_and(over_low, under_high);
            // The conversion is defined for a finite operand in range only, so
            // its operand is 0 for any other.
            let zero = b.const_float(0.0);
            let safe = b.select(in_range, x, zero, Type::Float(64));
            let converted = b.try_call_named("trunc_f64_i64", &[safe], Type::Int(64))?;
            let min = b.const_int64(i64::MIN);
            let result = b.select(in_range, converted, min, Type::Int(64));
            b.ret(Some(result));
            Ok(())
        },
    )?;
    Ok(())
}

// ---------------------------------------------------------------------------
// is_nan(x: Float64) -> Bool
// GML semantics: true iff x is IEEE 754 NaN.
// JS emit: Number.isNaN(x)
// ---------------------------------------------------------------------------

pub(crate) fn attach_body_is_nan(module: &mut Module) -> Result<(), CoreError> {
    module.attach_runtime_body("is_nan", &[Type::Float(64)], Type::Bool, |b| {
        // NaN is the only value not equal to itself: x !== x
        let x = b.param(0);
        let eq = b.cmp(CmpKind::Eq, x, x);
        let result = b.not(eq);
        b.ret(Some(result));
        Ok(())
    })?;
    Ok(())
}

// ---------------------------------------------------------------------------
// is_infinity(x: Float64) -> Bool
// GML semantics: true iff x is +Infinity or -Infinity.
// JS emit: !Number.isFinite(x) && !Number.isNaN(x)
// ---------------------------------------------------------------------------

pub(crate) fn attach_body_is_infinity(module: &mut Module) -> Result<(), CoreError> {
    module.attach_runtime_body("is_infinity", &[Type::Float(64)], Type::Bool, |b| {
        let x = b.param(0);
        let pos_inf = b.const_float(f64::INFINITY);
        let neg_inf = b.const_float(f64::NEG_INFINITY);
        let is_pos = b.cmp(CmpKind::Eq, x, pos_inf);
        let is_neg = b.cmp(CmpKind::Eq, x, neg_inf);
        let result = b.bool_or(is_pos, is_neg);
        b.ret(Some(result));
        Ok(())
    })?;
    Ok(())
}

// ---------------------------------------------------------------------------
// is_bool(x: Unknown) -> Bool  =  type_check(x, Bool)
// ---------------------------------------------------------------------------

fn attach_body_is_bool(module: &mut Module) -> Result<(), CoreError> {
    module.attach_runtime_body("is_bool", &[Type::Value], Type::Bool, |b| {
        let x = b.param(0);
        let result = b.type_check(x, Type::Bool);
        b.ret(Some(result));
        Ok(())
    })?;
    Ok(())
}

// ---------------------------------------------------------------------------
// is_real(x: Unknown) -> Bool  =  type_check(x, Float(64))
// JS semantics: typeof val === "number"
// ---------------------------------------------------------------------------

fn attach_body_is_real(module: &mut Module) -> Result<(), CoreError> {
    module.attach_runtime_body("is_real", &[Type::Value], Type::Bool, |b| {
        let x = b.param(0);
        let result = b.type_check(x, Type::Float(64));
        b.ret(Some(result));
        Ok(())
    })?;
    Ok(())
}

// ---------------------------------------------------------------------------
// is_string(x: Unknown) -> Bool  =  type_check(x, String)
// JS semantics: typeof val === "string"
// ---------------------------------------------------------------------------

fn attach_body_is_string(module: &mut Module) -> Result<(), CoreError> {
    module.attach_runtime_body("is_string", &[Type::Value], Type::Bool, |b| {
        let x = b.param(0);
        let result = b.type_check(x, Type::String);
        b.ret(Some(result));
        Ok(())
    })?;
    Ok(())
}

// ---------------------------------------------------------------------------
// is_undefined(x: Unknown) -> Bool  =  type_check(x, Void)
// JS semantics: typeof val === "undefined"
// ---------------------------------------------------------------------------

fn attach_body_is_undefined(module: &mut Module) -> Result<(), CoreError> {
    module.attach_runtime_body("is_undefined", &[Type::Value], Type::Bool, |b| {
        let x = b.param(0);
        let result = b.type_check(x, Type::Void);
        b.ret(Some(result));
        Ok(())
    })?;
    Ok(())
}

// ---------------------------------------------------------------------------
// is_array(x: Unknown) -> Bool  =  type_check(x, Array(Unknown))
// JS semantics: Array.isArray(val)
// ---------------------------------------------------------------------------

fn attach_body_is_array(module: &mut Module) -> Result<(), CoreError> {
    module.attach_runtime_body("is_array", &[Type::Value], Type::Bool, |b| {
        let x = b.param(0);
        let result = b.type_check(x, Type::Array(Box::new(Type::Value)));
        b.ret(Some(result));
        Ok(())
    })?;
    Ok(())
}

// ---------------------------------------------------------------------------
// is_method(x: Unknown) -> Bool  =  type_check(x, Function(...))
// JS semantics: typeof val === "function"
// ---------------------------------------------------------------------------

fn attach_body_is_method(module: &mut Module) -> Result<(), CoreError> {
    module.attach_runtime_body("is_method", &[Type::Value], Type::Bool, |b| {
        let x = b.param(0);
        // Use a zero-param function type as the representative function type.
        // The backend dispatches on `Type::Function(_)` and emits `typeof x === "function"`.
        let fn_ty = Type::Function(Box::new(FunctionSig {
            params: vec![],
            return_ty: Type::Value,
            defaults: vec![],
            has_rest_param: false,
        }));
        let result = b.type_check(x, fn_ty);
        b.ret(Some(result));
        Ok(())
    })?;
    Ok(())
}

// ---------------------------------------------------------------------------
// array_copy(dest: Array(Unknown), destIndex: f64,
//            src: Array(Unknown), srcIndex: f64, count: f64) -> void
//   for i in 0..count: dest[destIndex + i] = src[srcIndex + i]
// ---------------------------------------------------------------------------

fn attach_body_array_copy(module: &mut Module) -> Result<(), CoreError> {
    module.attach_runtime_body(
        "array_copy",
        &[
            Type::Array(Box::new(Type::Value)),
            Type::Float(64),
            Type::Array(Box::new(Type::Value)),
            Type::Float(64),
            Type::Float(64),
        ],
        Type::Void,
        |b| {
            let dest = b.param(0);
            let dest_index = b.param(1);
            let src = b.param(2);
            let src_index = b.param(3);
            let count = b.param(4);

            let zero = b.const_float(0.0);
            let one = b.const_float(1.0);

            // header: if i >= count → exit; else → body
            let (header_block, header_params) = b.create_block_with_params(&[Type::Float(64)]);
            let body_block = b.create_block();
            let exit_block = b.create_block();

            b.br(header_block, &[zero])?;

            b.switch_to_block(header_block);
            let i = header_params[0];
            let done = b.cmp(CmpKind::Ge, i, count);
            b.br_if(done, exit_block, &[], body_block, &[])?;

            // body: dest[destIndex + i] = src[srcIndex + i]; i += 1 → header
            b.switch_to_block(body_block);
            let di = b.add(dest_index, i)?;
            let si = b.add(src_index, i)?;
            let val = b.get_index(src, si, Type::Value);
            b.set_index(dest, di, val);
            let next_i = b.add(i, one)?;
            b.br(header_block, &[next_i])?;

            b.switch_to_block(exit_block);
            b.ret(None);
            Ok(())
        },
    )?;
    Ok(())
}

// ---------------------------------------------------------------------------
// array_equals(a: Array(Unknown), b: Array(Unknown)) -> Bool
//   if a.length != b.length: false
//   for i in 0..a.length: if a[i] != b[i]: false
//   true
// ---------------------------------------------------------------------------

fn attach_body_array_equals(module: &mut Module) -> Result<(), CoreError> {
    module.attach_runtime_body(
        "array_equals",
        &[
            Type::Array(Box::new(Type::Value)),
            Type::Array(Box::new(Type::Value)),
        ],
        Type::Bool,
        |b| {
            let a = b.param(0);
            let bv = b.param(1);

            let zero = b.const_float(0.0);
            let one = b.const_float(1.0);

            let len_a = b.try_call_named("array_length_arr", &[a], Type::Float(64))?;
            let len_b = b.try_call_named("array_length_arr", &[bv], Type::Float(64))?;
            let lengths_differ = b.cmp(CmpKind::Ne, len_a, len_b);

            let ret_false_block = b.create_block();
            let (header_block, header_params) = b.create_block_with_params(&[Type::Float(64)]);
            let body_block = b.create_block();
            let ret_true_block = b.create_block();

            // lengths differ → false; else → loop header
            b.br_if(lengths_differ, ret_false_block, &[], header_block, &[zero])?;

            b.switch_to_block(ret_false_block);
            let fv = b.const_bool(false);
            b.ret(Some(fv));

            // loop header: if i >= len_a → true; else → body
            b.switch_to_block(header_block);
            let i = header_params[0];
            let loop_done = b.cmp(CmpKind::Ge, i, len_a);
            b.br_if(loop_done, ret_true_block, &[], body_block, &[])?;

            // body: if a[i] != b[i] → false; else i += 1 → header
            b.switch_to_block(body_block);
            let ai = b.get_index(a, i, Type::Value);
            let bi = b.get_index(bv, i, Type::Value);
            let ne = b.cmp(CmpKind::Ne, ai, bi);
            let next_i = b.add(i, one)?;
            b.br_if(ne, ret_false_block, &[], header_block, &[next_i])?;

            b.switch_to_block(ret_true_block);
            let tv = b.const_bool(true);
            b.ret(Some(tv));
            Ok(())
        },
    )?;
    Ok(())
}

// ---------------------------------------------------------------------------
// array_get(arr: Array(Unknown), index: f64) -> Unknown
//   GML: returns arr[index]
//   JS: arr[index]
// ---------------------------------------------------------------------------

fn attach_body_array_get(module: &mut Module) -> Result<(), CoreError> {
    module.attach_runtime_body(
        "array_get",
        &[Type::Array(Box::new(Type::Value)), Type::Float(64)],
        Type::Value,
        |b| {
            let arr = b.param(0);
            let index = b.param(1);
            let result = b.get_index(arr, index, Type::Value);
            b.ret(Some(result));
            Ok(())
        },
    )?;
    Ok(())
}

// ---------------------------------------------------------------------------
// array_set(arr: Array(Unknown), index: f64, val: Unknown) -> void
//   GML: arr[index] = val
//   JS: arr[index] = val
// ---------------------------------------------------------------------------

fn attach_body_array_set(module: &mut Module) -> Result<(), CoreError> {
    module.attach_runtime_body(
        "array_set",
        &[
            Type::Array(Box::new(Type::Value)),
            Type::Float(64),
            Type::Value,
        ],
        Type::Void,
        |b| {
            let arr = b.param(0);
            let index = b.param(1);
            let val = b.param(2);
            b.set_index(arr, index, val);
            b.ret(None);
            Ok(())
        },
    )?;
    Ok(())
}

// ---------------------------------------------------------------------------
// array_height_2d(arr: Array(Unknown)) -> f64
//   GML: length of the outer dimension (same as array_length)
//   JS: arr.length
// ---------------------------------------------------------------------------

fn attach_body_array_height_2d(module: &mut Module) -> Result<(), CoreError> {
    module.attach_runtime_body(
        "array_height_2d",
        &[Type::Array(Box::new(Type::Value))],
        Type::Float(64),
        |b| {
            let arr = b.param(0);
            let result = b.try_call_named("array_length_arr", &[arr], Type::Float(64))?;
            b.ret(Some(result));
            Ok(())
        },
    )?;
    Ok(())
}

// ---------------------------------------------------------------------------
// array_pop(arr: Array(Unknown)) -> Unknown
//   GML: removes and returns last element
//   JS: arr.pop()
// ---------------------------------------------------------------------------

fn attach_body_array_pop(module: &mut Module) -> Result<(), CoreError> {
    module.attach_runtime_body(
        "array_pop",
        &[Type::Array(Box::new(Type::Value))],
        Type::Value,
        |b| {
            let arr = b.param(0);
            let result = b.try_call_named("array_pop_arr", &[arr], Type::Value)?;
            b.ret(Some(result));
            Ok(())
        },
    )?;
    Ok(())
}

// ---------------------------------------------------------------------------
// array_delete(arr: Array(Unknown), index: Float64, count: Float64) -> Void
//   GML: removes count elements starting at index
//   JS: arr.splice(index, count)
// ---------------------------------------------------------------------------

fn attach_body_array_delete(module: &mut Module) -> Result<(), CoreError> {
    module.attach_runtime_body(
        "array_delete",
        &[
            Type::Array(Box::new(Type::Value)),
            Type::Float(64),
            Type::Float(64),
        ],
        Type::Void,
        |b| {
            let arr = b.param(0);
            let index = b.param(1);
            let count = b.param(2);
            b.try_call_named("array_delete_arr", &[arr, index, count], Type::Void)?;
            b.ret(None);
            Ok(())
        },
    )?;
    Ok(())
}

// ---------------------------------------------------------------------------
// array_insert(arr: Array(Unknown), index: Float64, val: Unknown) -> Void
//   GML: inserts val at index
//   JS: arr.splice(index, 0, val)
// ---------------------------------------------------------------------------

fn attach_body_array_insert(module: &mut Module) -> Result<(), CoreError> {
    module.attach_runtime_body(
        "array_insert",
        &[
            Type::Array(Box::new(Type::Value)),
            Type::Float(64),
            Type::Value,
        ],
        Type::Void,
        |b| {
            let arr = b.param(0);
            let index = b.param(1);
            let val = b.param(2);
            b.try_call_named("array_insert_arr", &[arr, index, val], Type::Void)?;
            b.ret(None);
            Ok(())
        },
    )?;
    Ok(())
}

// ---------------------------------------------------------------------------
// array_resize(arr: Array(Unknown), newSize: Float64) -> Void
//   GML: resizes array to newSize
//   JS: arr.splice(newSize) — removes all elements from newSize onward
// ---------------------------------------------------------------------------

fn attach_body_array_resize(module: &mut Module) -> Result<(), CoreError> {
    module.attach_runtime_body(
        "array_resize",
        &[Type::Array(Box::new(Type::Value)), Type::Float(64)],
        Type::Void,
        |b| {
            let arr = b.param(0);
            let new_size = b.param(1);
            b.try_call_named("array_resize_arr", &[arr, new_size], Type::Void)?;
            b.ret(None);
            Ok(())
        },
    )?;
    Ok(())
}

// ---------------------------------------------------------------------------
// array_get_index(arr: Array(Unknown), value: Unknown) -> Float64
//   GML: returns index of value, or -1 if not found
//   JS: arr.indexOf(value)
// ---------------------------------------------------------------------------

fn attach_body_array_get_index(module: &mut Module) -> Result<(), CoreError> {
    module.attach_runtime_body(
        "array_get_index",
        &[Type::Array(Box::new(Type::Value)), Type::Value],
        Type::Float(64),
        |b| {
            let arr = b.param(0);
            let val = b.param(1);
            let result = b.try_call_named("array_get_index_arr", &[arr, val], Type::Float(64))?;
            b.ret(Some(result));
            Ok(())
        },
    )?;
    Ok(())
}

// ---------------------------------------------------------------------------
// array_sort(arr: Array<Unknown>, ascending: Bool) -> Void
// GML: sorts arr in place
// JS emit: arr.sort((a, b) => ascending ? a - b : b - a)
// ---------------------------------------------------------------------------

fn attach_body_array_sort(module: &mut Module) -> Result<(), CoreError> {
    module.attach_runtime_body(
        "array_sort",
        &[Type::Array(Box::new(Type::Value)), Type::Bool],
        Type::Void,
        |b| {
            let arr = b.param(0);
            let ascending = b.param(1);
            b.try_call_named("array_sort_arr", &[arr, ascending], Type::Void)?;
            b.ret(None);
            Ok(())
        },
    )?;
    Ok(())
}
