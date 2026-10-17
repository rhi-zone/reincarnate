use reincarnate_core::ir::value::Constant;

/// Map a GML builtin variable name to its IR constant value, if it is a constant.
/// Returns None for mutable builtins (x, y, direction, etc.).
pub(super) fn gml_builtin_constant(name: &str) -> Option<Constant> {
    match name {
        "undefined" => Some(Constant::Null),
        "noone" => Some(Constant::Float(-4.0)),
        "pi" => Some(Constant::Float(std::f64::consts::PI)),
        "inf" | "infinity" => Some(Constant::Float(f64::INFINITY)),
        "NaN" => Some(Constant::Float(f64::NAN)),
        _ => None,
    }
}

/// Whether `name` is a GML constant of the `ptr` type (`pointer_null`,
/// `pointer_invalid`). A pointer is a distinct source type, not a number, and
/// the IR has no pointer type, so these constants are not translated.
pub(super) fn is_pointer_constant(name: &str) -> bool {
    matches!(name, "pointer_null" | "pointer_invalid")
}
