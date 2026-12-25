//! The builtin instance variables: the fields of the `GMLObject` struct every
//! object instance has.

use reincarnate_core::ir::ty::Type;

/// What is declared of a builtin instance variable's type (the "Returns" line of
/// its manual page).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Declared {
    Real,
    RealArray,
    /// The manual gives a Boolean, an asset, a color, an instance or a constant.
    /// Games store plain numbers in these (`visible = 1`, an asset index), and a new
    /// instance holds a number in each on every probed runner (`instance.field.*` in
    /// docs/gamemaker-runner-probes/results). What one holds after a Boolean or an
    /// asset reference is stored was not measured (TODO.md).
    Untyped,
}

const OBJECT_FIELDS: &[(&str, Declared)] = &[
    ("x", Declared::Real),
    ("y", Declared::Real),
    ("xprevious", Declared::Real),
    ("yprevious", Declared::Real),
    ("xstart", Declared::Real),
    ("ystart", Declared::Real),
    ("direction", Declared::Real),
    ("speed", Declared::Real),
    ("hspeed", Declared::Real),
    ("vspeed", Declared::Real),
    ("gravity", Declared::Real),
    ("gravity_direction", Declared::Real),
    ("friction", Declared::Real),
    ("visible", Declared::Untyped),
    ("solid", Declared::Untyped),
    ("persistent", Declared::Untyped),
    ("depth", Declared::Real),
    ("sprite_index", Declared::Untyped),
    ("image_index", Declared::Real),
    ("image_number", Declared::Real),
    ("image_speed", Declared::Real),
    ("image_xscale", Declared::Real),
    ("image_yscale", Declared::Real),
    ("image_angle", Declared::Real),
    ("image_alpha", Declared::Real),
    ("image_blend", Declared::Untyped),
    ("mask_index", Declared::Untyped),
    ("object_index", Declared::Untyped),
    ("id", Declared::Untyped),
    ("alarm", Declared::RealArray),
    ("path_index", Declared::Untyped),
    ("path_position", Declared::Real),
    ("path_speed", Declared::Real),
    ("path_scale", Declared::Real),
    ("path_orientation", Declared::Real),
    ("path_endaction", Declared::Untyped),
    ("timeline_index", Declared::Untyped),
    ("timeline_position", Declared::Real),
    ("timeline_speed", Declared::Real),
    ("timeline_running", Declared::Untyped),
    ("timeline_loop", Declared::Untyped),
    ("bbox_left", Declared::Real),
    ("bbox_right", Declared::Real),
    ("bbox_top", Declared::Real),
    ("bbox_bottom", Declared::Real),
];

/// The names of the builtin instance variables.
pub(crate) fn object_field_names() -> impl Iterator<Item = &'static str> {
    OBJECT_FIELDS.iter().map(|&(name, _)| name)
}

/// The declared type of a builtin instance variable, or `None` when `name` is not
/// one or its type is not known.
pub(crate) fn declared_field_type(name: &str) -> Option<Type> {
    match OBJECT_FIELDS.iter().find(|(field, _)| *field == name)?.1 {
        Declared::Real => Some(Type::Float(64)),
        Declared::RealArray => Some(Type::Array(Box::new(Type::Float(64)))),
        Declared::Untyped => None,
    }
}
