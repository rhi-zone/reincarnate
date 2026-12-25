//! The functions translated SugarCube passages call: those of the SugarCube
//! runtime (`runtime/twine/ts/sugarcube`), JavaScript's operators on values of
//! unknown type, and the functions and methods of JavaScript's built-ins.
//!
//! `runtime.json` says where each one is implemented. The signatures of the
//! built-ins are those of ECMA-262 for arguments of the types it converts
//! them to. The translator refuses story JavaScript and `<<script>>`, so
//! nothing replaces a built-in.

use reincarnate_core::ir::Type;

use crate::runtime_fns::Default::{Num as N, Str as S};
use crate::runtime_fns::{RuntimeFn, Ty};
use Ty::{Bool, Num, Str, Unknown, Void};

pub const RUNTIME: Ty = Ty::Class("SugarCubeRuntime", "sugarcube/runtime");

pub const FUNCTIONS: &[RuntimeFn] = &[
    // Variables. What type a story variable or a field of `setup` has is not known.
    RuntimeFn::new("state_get", &[RUNTIME, Str], Unknown),
    RuntimeFn::new("state_set", &[RUNTIME, Str, Unknown], Void),
    RuntimeFn::new("state_unset", &[RUNTIME, Str], Void),
    RuntimeFn::new("setup_get", &[RUNTIME, Str], Unknown),
    RuntimeFn::new("setup_set", &[RUNTIME, Str, Unknown], Void),
    // Output
    RuntimeFn::new("output_text", &[RUNTIME, Str], Void),
    RuntimeFn::new("output_break", &[RUNTIME], Void),
    // 2.36 wikifies a printed value, which the text of a number or a boolean has no
    // markup for.
    RuntimeFn::new("output_print", &[RUNTIME, Ty::OneOf(&[Num, Bool])], Void),
    RuntimeFn::new("output_print_markup", &[RUNTIME, Unknown], Void),
    // Attributes are names, each followed by its value.
    RuntimeFn::new("output_open_element", &[RUNTIME, Str], Void).rest(Str),
    RuntimeFn::new("output_close_element", &[RUNTIME], Void),
    RuntimeFn::new("output_void_element", &[RUNTIME, Str], Void).rest(Str),
    RuntimeFn::new("output_set_attribute", &[RUNTIME, Str, Unknown], Void),
    RuntimeFn::new("output_image", &[RUNTIME, Str], Void),
    RuntimeFn::new("output_link", &[RUNTIME, Str, Str], Void),
    RuntimeFn::new("output_link_block_start", &[RUNTIME, Str], Void),
    RuntimeFn::new(
        "output_passage_link_block_start",
        &[RUNTIME, Str, Str],
        Void,
    ),
    RuntimeFn::new("output_link_block_end", &[RUNTIME], Void),
    RuntimeFn::new("output_timed_start", &[RUNTIME, Str], Void).rest(Str),
    RuntimeFn::new("output_timed_end", &[RUNTIME], Void),
    RuntimeFn::new("output_repeat_start", &[RUNTIME, Str], Void).rest(Str),
    RuntimeFn::new("output_repeat_end", &[RUNTIME], Void),
    // Navigation
    RuntimeFn::new("navigation_goto", &[RUNTIME, Str], Void),
    RuntimeFn::new("navigation_include", &[RUNTIME, Str], Void),
    RuntimeFn::new("navigation_back", &[RUNTIME], Void).rest(Str),
    RuntimeFn::new("navigation_return", &[RUNTIME], Void).rest(Str),
    RuntimeFn::new("visited", &[RUNTIME], Num).rest(Str),
    // DOM macros
    RuntimeFn::new("dom_replace_start", &[RUNTIME, Str], Void),
    RuntimeFn::new("dom_replace_end", &[RUNTIME], Void),
    RuntimeFn::new("dom_append_start", &[RUNTIME, Str], Void),
    RuntimeFn::new("dom_append_end", &[RUNTIME], Void),
    RuntimeFn::new("dom_prepend_start", &[RUNTIME, Str], Void),
    RuntimeFn::new("dom_prepend_end", &[RUNTIME], Void),
    RuntimeFn::new("dom_remove_start", &[RUNTIME, Str], Void),
    RuntimeFn::new("dom_remove_end", &[RUNTIME], Void),
    RuntimeFn::new("dom_addclass_start", &[RUNTIME, Str, Str], Void),
    RuntimeFn::new("dom_addclass_end", &[RUNTIME], Void),
    RuntimeFn::new("dom_removeclass_start", &[RUNTIME, Str, Str], Void),
    RuntimeFn::new("dom_removeclass_end", &[RUNTIME], Void),
    RuntimeFn::new("dom_toggleclass_start", &[RUNTIME, Str, Str], Void),
    RuntimeFn::new("dom_toggleclass_end", &[RUNTIME], Void),
    // Audio. The types of the other arguments depend on the action.
    RuntimeFn::new("audio_cacheaudio", &[RUNTIME, Str], Void).rest(Str),
    RuntimeFn::new("audio_audio", &[RUNTIME, Str, Str], Void).rest(Unknown),
    RuntimeFn::new("audio_masteraudio", &[RUNTIME, Str], Void).rest(Unknown),
    // ECMA-262 `ToNumber` and `ToString`
    RuntimeFn::new("js_string_to_number", &[Str], Num),
    RuntimeFn::new("js_primitive_to_string", &[Ty::OneOf(&[Num, Bool])], Str),
    // JavaScript's operators and conversions on operands of unknown type
    RuntimeFn::new("js_global", &[Str], Unknown),
    RuntimeFn::new("js_new", &[Unknown], Unknown).rest(Unknown),
    RuntimeFn::new("js_regexp", &[Str, Str], Unknown),
    RuntimeFn::new("js_add", &[Unknown, Unknown], Unknown),
    RuntimeFn::new("js_sub", &[Unknown, Unknown], Unknown),
    RuntimeFn::new("js_mul", &[Unknown, Unknown], Unknown),
    RuntimeFn::new("js_div", &[Unknown, Unknown], Unknown),
    RuntimeFn::new("js_rem", &[Unknown, Unknown], Unknown),
    RuntimeFn::new("js_pow", &[Unknown, Unknown], Unknown),
    RuntimeFn::new("js_neg", &[Unknown], Unknown),
    RuntimeFn::new("js_to_numeric", &[Unknown], Unknown),
    RuntimeFn::new("js_to_string", &[Unknown], Str),
    RuntimeFn::new("js_loose_eq", &[Unknown, Unknown], Bool),
    RuntimeFn::new("js_loose_ne", &[Unknown, Unknown], Bool),
    RuntimeFn::new("js_in", &[Unknown, Unknown], Bool),
    RuntimeFn::new("instanceof_val", &[Unknown, Unknown], Bool),
    RuntimeFn::new("js_typeof", &[Unknown], Str),
    RuntimeFn::new("js_is_defined", &[Unknown], Bool),
    RuntimeFn::new("js_is_undefined", &[Unknown], Bool),
    RuntimeFn::new("js_is_nullish", &[Unknown], Bool),
    // Functions of the global object. A radix of 0 is the same as none.
    RuntimeFn::new("global_is_nan", &[Num], Bool),
    RuntimeFn::new("global_is_finite", &[Num], Bool),
    RuntimeFn::new("global_parse_int", &[Str, Num], Num).defaults(&[N(0.0)]),
    RuntimeFn::new("global_parse_float", &[Str], Num),
    RuntimeFn::new("global_number", &[Unknown], Num),
    RuntimeFn::new("global_string", &[Unknown], Str),
    RuntimeFn::new("array_is_array", &[Unknown], Bool),
    RuntimeFn::new("number_is_integer", &[Num], Bool),
    RuntimeFn::new("number_is_safe_integer", &[Num], Bool),
    RuntimeFn::new("date_now", &[], Num),
    RuntimeFn::new("date_parse", &[Str], Num),
    RuntimeFn::new("string_from_char_code", &[], Str).rest(Num),
    RuntimeFn::new("string_from_code_point", &[], Str).rest(Num),
    // `Math`; `clamp` and `easeInOut` are SugarCube's
    RuntimeFn::new("math_acosh", &[Num], Num),
    RuntimeFn::new("math_asinh", &[Num], Num),
    RuntimeFn::new("math_atanh", &[Num], Num),
    RuntimeFn::new("math_cbrt", &[Num], Num),
    RuntimeFn::new("math_clz32", &[Num], Num),
    RuntimeFn::new("math_cosh", &[Num], Num),
    RuntimeFn::new("math_expm1", &[Num], Num),
    RuntimeFn::new("math_fround", &[Num], Num),
    RuntimeFn::new("math_hypot", &[], Num).rest(Num),
    RuntimeFn::new("math_imul", &[Num, Num], Num),
    RuntimeFn::new("math_log1p", &[Num], Num),
    RuntimeFn::new("math_max", &[], Num).rest(Num),
    RuntimeFn::new("math_min", &[], Num).rest(Num),
    RuntimeFn::new("math_random", &[], Num),
    RuntimeFn::new("math_round", &[Num], Num),
    RuntimeFn::new("math_sinh", &[Num], Num),
    RuntimeFn::new("math_tanh", &[Num], Num),
    RuntimeFn::new("math_clamp", &[Num, Num, Num], Num),
    RuntimeFn::new("math_ease_in_out", &[Num], Num),
    // Methods of a string. An end of infinity is the same as none: ECMA-262 clamps it
    // to the length.
    RuntimeFn::new("string_char_at", &[Str, Num], Str),
    RuntimeFn::new("string_char_code_at", &[Str, Num], Num),
    RuntimeFn::new("string_concat", &[Str], Str).rest(Str),
    RuntimeFn::new("string_ends_with", &[Str, Str, Num], Bool).defaults(&[N(f64::INFINITY)]),
    RuntimeFn::new("string_includes", &[Str, Str, Num], Bool).defaults(&[N(0.0)]),
    RuntimeFn::new("string_index_of", &[Str, Str, Num], Num).defaults(&[N(0.0)]),
    RuntimeFn::new("string_last_index_of", &[Str, Str, Num], Num).defaults(&[N(f64::INFINITY)]),
    RuntimeFn::new("string_locale_compare", &[Str, Str], Num),
    RuntimeFn::new("string_normalize", &[Str, Str], Str).defaults(&[S("NFC")]),
    RuntimeFn::new("string_pad_end", &[Str, Num, Str], Str).defaults(&[S(" ")]),
    RuntimeFn::new("string_pad_start", &[Str, Num, Str], Str).defaults(&[S(" ")]),
    RuntimeFn::new("string_repeat", &[Str, Num], Str),
    RuntimeFn::new("string_replace", &[Str, Str, Str], Str),
    RuntimeFn::new("string_replace_all", &[Str, Str, Str], Str),
    RuntimeFn::new("string_slice", &[Str, Num, Num], Str).defaults(&[N(0.0), N(f64::INFINITY)]),
    RuntimeFn::new("string_starts_with", &[Str, Str, Num], Bool).defaults(&[N(0.0)]),
    RuntimeFn::new("string_substr", &[Str, Num, Num], Str).defaults(&[N(0.0), N(f64::INFINITY)]),
    RuntimeFn::new("string_substring", &[Str, Num, Num], Str).defaults(&[N(0.0), N(f64::INFINITY)]),
    RuntimeFn::new("string_to_lower_case", &[Str], Str),
    RuntimeFn::new("string_to_string", &[Str], Str),
    RuntimeFn::new("string_to_upper_case", &[Str], Str),
    RuntimeFn::new("string_trim", &[Str], Str),
    RuntimeFn::new("string_trim_end", &[Str], Str),
    RuntimeFn::new("string_trim_start", &[Str], Str),
    // Methods of a number
    RuntimeFn::new("number_to_exponential", &[Num, Num], Str),
    RuntimeFn::new("number_to_fixed", &[Num, Num], Str).defaults(&[N(0.0)]),
    RuntimeFn::new("number_to_precision", &[Num, Num], Str),
    RuntimeFn::new("number_to_string", &[Num, Num], Str).defaults(&[N(10.0)]),
];

/// The function a global that is a function stands for, but `Number`, `String` (which
/// convert any value) and `visited` (which takes the runtime).
pub fn global_function(name: &str) -> Option<&'static str> {
    Some(match name {
        "isNaN" => "global_is_nan",
        "isFinite" => "global_is_finite",
        "parseInt" => "global_parse_int",
        "parseFloat" => "global_parse_float",
        _ => return None,
    })
}

/// The function that the property `name` of a global object is.
pub fn global_method(global: &str, name: &str) -> Option<&'static str> {
    Some(match (global, name) {
        ("Math", name) => match name {
            "abs" => "abs_f64",
            "acos" => "acos_f64",
            "acosh" => "math_acosh",
            "asin" => "asin_f64",
            "asinh" => "math_asinh",
            "atan" => "atan_f64",
            "atan2" => "atan2_f64",
            "atanh" => "math_atanh",
            "cbrt" => "math_cbrt",
            "ceil" => "ceil_f64",
            "clamp" => "math_clamp",
            "clz32" => "math_clz32",
            "cos" => "cos_f64",
            "cosh" => "math_cosh",
            "easeInOut" => "math_ease_in_out",
            "exp" => "exp_f64",
            "expm1" => "math_expm1",
            "floor" => "floor_f64",
            "fround" => "math_fround",
            "hypot" => "math_hypot",
            "imul" => "math_imul",
            "log" => "ln_f64",
            "log10" => "log10_f64",
            "log1p" => "math_log1p",
            "log2" => "log2_f64",
            "max" => "math_max",
            "min" => "math_min",
            "pow" => "pow_f64",
            "random" => "math_random",
            "round" => "math_round",
            "sign" => "sign_f64",
            "sin" => "sin_f64",
            "sinh" => "math_sinh",
            "sqrt" => "sqrt_f64",
            "tan" => "tan_f64",
            "tanh" => "math_tanh",
            "trunc" => "trunc_f64",
            _ => return None,
        },
        ("Array", "isArray") => "array_is_array",
        // They differ from the globals only for an argument that is not a number.
        ("Number", "isNaN") => "global_is_nan",
        ("Number", "isFinite") => "global_is_finite",
        ("Number", "isInteger") => "number_is_integer",
        ("Number", "isSafeInteger") => "number_is_safe_integer",
        // ECMA-262: the same function objects as the globals.
        ("Number", "parseFloat") => "global_parse_float",
        ("Number", "parseInt") => "global_parse_int",
        ("Date", "now") => "date_now",
        ("Date", "parse") => "date_parse",
        ("String", "fromCharCode") => "string_from_char_code",
        ("String", "fromCodePoint") => "string_from_code_point",
        _ => return None,
    })
}

/// The function that the method `name` of a value of type `receiver` is, which takes the
/// value as its first argument.
pub fn method(receiver: &Type, name: &str) -> Option<&'static str> {
    Some(match receiver {
        Type::String => match name {
            "charAt" => "string_char_at",
            "charCodeAt" => "string_char_code_at",
            "concat" => "string_concat",
            "endsWith" => "string_ends_with",
            "includes" => "string_includes",
            "indexOf" => "string_index_of",
            "lastIndexOf" => "string_last_index_of",
            "localeCompare" => "string_locale_compare",
            "normalize" => "string_normalize",
            "padEnd" => "string_pad_end",
            "padStart" => "string_pad_start",
            "repeat" => "string_repeat",
            "replace" => "string_replace",
            "replaceAll" => "string_replace_all",
            "slice" => "string_slice",
            "startsWith" => "string_starts_with",
            "substr" => "string_substr",
            "substring" => "string_substring",
            "toLowerCase" => "string_to_lower_case",
            "toString" => "string_to_string",
            "toUpperCase" => "string_to_upper_case",
            "trim" => "string_trim",
            "trimEnd" => "string_trim_end",
            "trimStart" => "string_trim_start",
            _ => return None,
        },
        Type::Float(64) => match name {
            "toExponential" => "number_to_exponential",
            "toFixed" => "number_to_fixed",
            "toPrecision" => "number_to_precision",
            "toString" => "number_to_string",
            _ => return None,
        },
        _ => return None,
    })
}
