//! The functions of the Harlowe runtime (`runtime/twine/ts/harlowe`).
//!
//! `runtime.harlowe.json` says where each one is implemented. The parameter types
//! are the values for which the runtime does what Harlowe does, so a value the
//! runtime refuses at run time is refused by the type checker instead.

use crate::runtime_fns::{RuntimeFn, Ty};

pub const RUNTIME: Ty = Ty::Class("HarloweRuntime", "harlowe/runtime");
/// The renderer a passage receives.
pub const CONTEXT: Ty = Ty::Class("HarloweContext", "harlowe/context");
const CHANGER: Ty = Ty::Class("Changer", "harlowe/context");
/// The DOM's `Node`.
const NODE: Ty = Ty::Class("Node", "harlowe/context");

/// The names of a datamap (`utils/operationutils`, `isValidDatamapName`: "Only strings
/// and numbers can be used as data names").
const DATA_NAME: Ty = Ty::OneOf(&[Ty::Str, Ty::Num]);
/// `(passage:)` gives a datamap of strings and, for the tags, an array of strings.
pub const PASSAGE_DATAMAP: Ty = Ty::MapOf(&DATA_NAME, &Ty::OneOf(&[Ty::Str, Ty::Strs]));

use Ty::{Bool, Num, Str, Strs, Unknown, Void};

pub const FUNCTIONS: &[RuntimeFn] = &[
    // Content (`context.ts`)
    RuntimeFn::new("h_text", &[CONTEXT, Str], NODE),
    RuntimeFn::new("h_br", &[CONTEXT], NODE),
    RuntimeFn::new("h_hr", &[CONTEXT], NODE),
    RuntimeFn::new("h_img", &[CONTEXT, Str], NODE),
    RuntimeFn::new("h_void_element", &[CONTEXT, Str], NODE).rest(Str),
    RuntimeFn::new("h_element", &[CONTEXT, Str], NODE).rest(NODE),
    // The attributes are names, each followed by its value.
    RuntimeFn::new("h_element_with_attributes", &[CONTEXT, Str, Strs], NODE).rest(NODE),
    RuntimeFn::new("h_strong", &[CONTEXT], NODE).rest(NODE),
    RuntimeFn::new("h_em", &[CONTEXT], NODE).rest(NODE),
    RuntimeFn::new("h_del", &[CONTEXT], NODE).rest(NODE),
    RuntimeFn::new("h_sup", &[CONTEXT], NODE).rest(NODE),
    RuntimeFn::new("h_sub", &[CONTEXT], NODE).rest(NODE),
    RuntimeFn::new("h_link", &[CONTEXT, Str, Str], NODE),
    // Harlowe renders the text of a printed value as markup, which the text of a number
    // or a boolean has none of.
    RuntimeFn::new("h_print", &[CONTEXT, Ty::OneOf(&[Num, Bool])], NODE),
    RuntimeFn::new("h_print_markup", &[CONTEXT, Unknown], NODE),
    RuntimeFn::new("h_display_passage", &[CONTEXT, Str], Void),
    RuntimeFn::new("h_named_hook", &[CONTEXT, Str], NODE).rest(NODE),
    // Changers
    RuntimeFn::new("h_styled", &[CONTEXT, CHANGER], NODE).rest(NODE),
    RuntimeFn::new("h_color", &[CONTEXT, Str], NODE).rest(NODE),
    RuntimeFn::new("h_background", &[CONTEXT, Str], NODE).rest(NODE),
    RuntimeFn::new("h_text_style", &[CONTEXT, Str], NODE).rest(NODE),
    RuntimeFn::new("h_font", &[CONTEXT, Str], NODE).rest(NODE),
    RuntimeFn::new("h_css", &[CONTEXT, Str], NODE).rest(NODE),
    RuntimeFn::new("h_transition", &[CONTEXT, Str], NODE).rest(NODE),
    RuntimeFn::new("h_transition_depart", &[CONTEXT, Str], NODE).rest(NODE),
    RuntimeFn::new("h_opacity", &[CONTEXT, Num], NODE).rest(NODE),
    RuntimeFn::new("h_hover_style", &[CONTEXT, CHANGER], NODE).rest(NODE),
    RuntimeFn::new(
        "create_changer",
        &[RUNTIME, Str, Ty::OneOf(&[Str, Num])],
        CHANGER,
    ),
    // Variables (`state.ts`). What type a story variable has is not known.
    RuntimeFn::new("state_get", &[RUNTIME, Str], Unknown),
    RuntimeFn::new("state_set", &[RUNTIME, Str, Unknown], Void),
    RuntimeFn::new("state_check_temp_set", &[RUNTIME, Str, Unknown], Void),
    RuntimeFn::new("state_bind_ref", &[RUNTIME, Str, Bool, Bool], Unknown),
    RuntimeFn::new("state_current_visits", &[RUNTIME], Num),
    RuntimeFn::new("state_turns", &[RUNTIME], Num),
    // Navigation (`navigation.ts`)
    RuntimeFn::new("navigation_goto", &[RUNTIME, Str], Void),
    RuntimeFn::new("navigation_undo", &[RUNTIME], Void),
    RuntimeFn::new("navigation_current", &[RUNTIME], Str),
    RuntimeFn::new("open_url", &[RUNTIME, Str], Void),
    // Operators and value macros (`engine.ts`) whose operands may be of several types
    RuntimeFn::new("plus", &[RUNTIME, Unknown, Unknown], Unknown),
    RuntimeFn::new("minus", &[RUNTIME, Unknown, Unknown], Unknown),
    RuntimeFn::new("contains", &[RUNTIME, Unknown, Unknown], Bool),
    RuntimeFn::new("is_in", &[RUNTIME, Unknown, Unknown], Bool),
    RuntimeFn::new("get_property", &[RUNTIME, Unknown, Unknown], Unknown),
    RuntimeFn::new("set_property", &[RUNTIME, Unknown, Unknown, Unknown], Void),
    RuntimeFn::new("str", &[RUNTIME], Str).rest(Unknown),
    RuntimeFn::new("primitive_to_str", &[Ty::OneOf(&[Num, Bool])], Str),
    RuntimeFn::new("array", &[RUNTIME], Unknown).rest(Unknown),
    RuntimeFn::new("datamap", &[RUNTIME], Unknown).rest(Unknown),
    RuntimeFn::new("dataset", &[RUNTIME], Unknown).rest(Unknown),
    RuntimeFn::new("either", &[RUNTIME], Unknown).rest(Unknown),
    RuntimeFn::new("either_num", &[RUNTIME], Num).rest(Num),
    RuntimeFn::new("either_str", &[RUNTIME], Str).rest(Str),
    RuntimeFn::new("either_bool", &[RUNTIME], Bool).rest(Bool),
    RuntimeFn::new("passage_datamap", &[RUNTIME], PASSAGE_DATAMAP).rest(Ty::OneOf(&[Str, Strs])),
    // Number macros
    RuntimeFn::new("num", &[RUNTIME, Str], Num),
    RuntimeFn::new("random", &[RUNTIME, Num, Num], Num).defaults(ZERO),
    RuntimeFn::new("math_round", &[Num], Num),
    // An error if the result is not a number
    RuntimeFn::new("math_sqrt", &[RUNTIME, Num], Num),
    RuntimeFn::new("math_log", &[RUNTIME, Num], Num),
    RuntimeFn::new("math_log10", &[RUNTIME, Num], Num),
    RuntimeFn::new("math_log2", &[RUNTIME, Num], Num),
    RuntimeFn::new("math_pow", &[RUNTIME, Num, Num], Num),
    // Harlowe Audio Library (`audio.ts`)
    RuntimeFn::new("audio_define_track", &[RUNTIME, Str], Void).rest(Str),
    RuntimeFn::new("audio_define_playlist", &[RUNTIME, Str], Void).rest(Str),
    RuntimeFn::new("audio_define_group", &[RUNTIME, Str], Void).rest(Str),
    // The types of the other arguments depend on the command.
    RuntimeFn::new("audio_track", &[RUNTIME, Str, Str], Void).rest(Unknown),
    RuntimeFn::new("audio_playlist", &[RUNTIME, Str, Str], Void).rest(Unknown),
    RuntimeFn::new("audio_group", &[RUNTIME, Str, Str], Void).rest(Unknown),
    RuntimeFn::new("audio_master_audio", &[RUNTIME, Str], Void).rest(Unknown),
];

/// `(random:)` tests its second argument for truth.
const ZERO: &[crate::runtime_fns::Default] = &[crate::runtime_fns::Default::Num(0.0)];
