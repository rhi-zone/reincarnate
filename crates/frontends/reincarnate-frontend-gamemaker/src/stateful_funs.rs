//! Names of GML runtime functions that access GameRuntime state.
//!
//! These get `_rt: Type::Instance(rt_type_id)` as param 0 in their IR signatures.
//!
//! [`STATEFUL_RUNTIME_NAMES`] is exactly the `function_modules` entries with
//! `stateful: true` in runtime/gamemaker/ts/runtime.json, minus the names that
//! have IR bodies in runtime_bodies.rs (a body uses the original signature and
//! would misalign on inlining if `_rt` were prepended). The `tests` module checks
//! both directions against runtime.json, and that every entry is implemented by
//! runtime.ts and spelled the way the call lowers (the function's canonical name).
//! [`STATEFUL_RUNTIME_FUNS`] adds every alias spelling of those functions, because
//! the translator decides `_rt` injection by the spelling the program used.

use std::collections::HashSet;
use std::sync::LazyLock;

/// The stateful runtime functions, spelled as runtime.json spells them.
static STATEFUL_RUNTIME_NAMES: &[&str] = &[
    "__CopyStatic__",
    "__NewGMLArray__",
    "__NewGMLObject__",
    "__NullObject__",
    "__SetStatic__",
    "__This__",
    "__throw__",
    "_instanceof",
    "action_another_room",
    "action_color",
    "action_create_object",
    "action_create_object_motion",
    "action_current_room",
    "action_draw_sprite",
    "action_end_game",
    "action_execute_script",
    "action_if",
    "action_if_collision",
    "action_if_empty",
    "action_if_number",
    "action_if_object",
    "action_if_variable",
    "action_kill_object",
    "action_move_contact",
    "action_move_point",
    "action_move_start",
    "action_move_to",
    "action_previous_room",
    "action_restart_game",
    "action_reverse_xdir",
    "action_reverse_ydir",
    "action_set_alarm",
    "action_set_friction",
    "action_set_gravity",
    "action_set_hspeed",
    "action_set_motion",
    "action_set_speed",
    "action_set_vspeed",
    "action_sound",
    "action_sprite_set",
    "alarm_get",
    "alarm_set",
    "arrayLocalSet",
    "array_concat",
    "array_create",
    "array_length_2d",
    "array_shift",
    "array_shuffle",
    "array_shuffle_ext",
    "array_unique",
    "asset_get_type",
    "audio_emitter_create",
    "audio_emitter_exists",
    "audio_emitter_falloff",
    "audio_emitter_free",
    "audio_emitter_position",
    "audio_emitter_velocity",
    "audio_group_set_gain",
    "audio_group_stop_all",
    "audio_is_paused",
    "audio_is_playing",
    "audio_master_gain",
    "audio_pause_all",
    "audio_pause_sound",
    "audio_play_sound",
    "audio_play_sound_at",
    "audio_play_sound_on",
    "audio_resume_all",
    "audio_resume_sound",
    "audio_sound_gain",
    "audio_sound_get_gain",
    "audio_sound_get_pan",
    "audio_sound_get_pitch",
    "audio_sound_get_track_position",
    "audio_sound_length",
    "audio_sound_pitch",
    "audio_sound_set_track_position",
    "audio_stop_all",
    "audio_stop_sound",
    "buffer_base64_decode",
    "buffer_base64_encode",
    "buffer_copy",
    "buffer_create",
    "buffer_delete",
    "buffer_exists",
    "buffer_get_size",
    "buffer_load",
    "buffer_load_async",
    "buffer_load_ext",
    "buffer_peek",
    "buffer_poke",
    "buffer_read",
    "buffer_resize",
    "buffer_save",
    "buffer_save_async",
    "buffer_save_ext",
    "buffer_seek",
    "buffer_set_surface",
    "buffer_tell",
    "buffer_write",
    "camera_create",
    "camera_create_view",
    "camera_get_view_height",
    "camera_get_view_width",
    "camera_get_view_x",
    "camera_get_view_y",
    "camera_set_view_pos",
    "camera_set_view_size",
    "choose",
    "clipboard_get_text",
    "clipboard_set_text",
    "collision_circle",
    "collision_circle_list",
    "collision_ellipse",
    "collision_ellipse_list",
    "collision_line",
    "collision_line_list",
    "collision_point",
    "collision_rectangle",
    "collision_rectangle_list",
    "date_current_date",
    "date_current_datetime",
    "date_current_time",
    "date_datetime_string",
    "date_second_span",
    "display_get_gui_height",
    "display_get_gui_width",
    "display_get_height",
    "display_get_width",
    "distance_to_object",
    "distance_to_point",
    "draw_circle",
    "draw_circle_colour",
    "draw_clear",
    "draw_clear_alpha",
    "draw_ellipse",
    "draw_ellipse_colour",
    "draw_get_alpha",
    "draw_get_colour",
    "draw_get_font",
    "draw_get_halign",
    "draw_get_valign",
    "draw_line",
    "draw_line_colour",
    "draw_line_width",
    "draw_primitive_begin",
    "draw_primitive_begin_texture",
    "draw_primitive_end",
    "draw_rectangle",
    "draw_rectangle_colour",
    "draw_roundrect",
    "draw_roundrect_colour",
    "draw_self",
    "draw_set_alpha",
    "draw_set_blend_mode",
    "draw_set_blend_mode_ext",
    "draw_set_colour",
    "draw_set_ext",
    "draw_set_font",
    "draw_set_halign",
    "draw_set_valign",
    "draw_sprite",
    "draw_sprite_stretched_ext",
    "draw_sprite_tiled_ext",
    "draw_surface",
    "draw_surface_ext",
    "draw_surface_part",
    "draw_surface_stretched",
    "draw_surface_stretched_ext",
    "draw_text_colour",
    "draw_text_ext",
    "draw_text_ext_colour",
    "draw_text_ext_transformed",
    "draw_text_ext_transformed_colour",
    "draw_text_transformed",
    "draw_text_transformed_colour",
    "draw_triangle",
    "draw_triangle_colour",
    "draw_vertex",
    "draw_vertex_begin",
    "draw_vertex_end",
    "draw_vertex_texture",
    "ds_exists",
    "ds_grid_add",
    "ds_grid_add_grid_region",
    "ds_grid_add_region",
    "ds_grid_clear",
    "ds_grid_copy",
    "ds_grid_create",
    "ds_grid_destroy",
    "ds_grid_get",
    "ds_grid_get_max",
    "ds_grid_get_min",
    "ds_grid_get_sum",
    "ds_grid_height",
    "ds_grid_multiply_region",
    "ds_grid_read",
    "ds_grid_resize",
    "ds_grid_set",
    "ds_grid_set_grid_region",
    "ds_grid_set_region",
    "ds_grid_value_exists",
    "ds_grid_value_x",
    "ds_grid_value_y",
    "ds_grid_width",
    "ds_grid_write",
    "ds_list_add",
    "ds_list_clear",
    "ds_list_copy",
    "ds_list_create",
    "ds_list_delete",
    "ds_list_destroy",
    "ds_list_empty",
    "ds_list_exists",
    "ds_list_find_index",
    "ds_list_find_value",
    "ds_list_insert",
    "ds_list_read",
    "ds_list_replace",
    "ds_list_set",
    "ds_list_shuffle",
    "ds_list_size",
    "ds_list_sort",
    "ds_list_write",
    "ds_map_add",
    "ds_map_clear",
    "ds_map_copy",
    "ds_map_create",
    "ds_map_delete",
    "ds_map_destroy",
    "ds_map_empty",
    "ds_map_exists",
    "ds_map_find_first",
    "ds_map_find_next",
    "ds_map_find_value",
    "ds_map_is_map",
    "ds_map_keys_to_array",
    "ds_map_read",
    "ds_map_replace",
    "ds_map_secure_save",
    "ds_map_set",
    "ds_map_set_post",
    "ds_map_size",
    "ds_map_values_to_array",
    "ds_map_write",
    "ds_priority_add",
    "ds_priority_clear",
    "ds_priority_create",
    "ds_priority_delete_max",
    "ds_priority_delete_min",
    "ds_priority_delete_value",
    "ds_priority_destroy",
    "ds_priority_empty",
    "ds_priority_find_max",
    "ds_priority_size",
    "ds_queue_create",
    "ds_queue_dequeue",
    "ds_queue_destroy",
    "ds_queue_empty",
    "ds_queue_enqueue",
    "ds_queue_head",
    "ds_queue_size",
    "ds_stack_create",
    "ds_stack_destroy",
    "ds_stack_empty",
    "ds_stack_pop",
    "ds_stack_push",
    "ds_stack_size",
    "ds_stack_top",
    "event_perform",
    "event_user",
    "file_delete",
    "file_exists",
    "file_text_close",
    "file_text_eof",
    "file_text_open_append",
    "file_text_open_read",
    "file_text_open_write",
    "file_text_read_real",
    "file_text_read_string",
    "file_text_readln",
    "file_text_write_real",
    "file_text_write_string",
    "file_text_writeln",
    "game_end",
    "game_restart",
    "gamepad_axis_value",
    "gamepad_button_check",
    "gamepad_button_check_pressed",
    "gamepad_button_check_released",
    "gamepad_get_description",
    "gamepad_get_device_count",
    "gamepad_is_connected",
    "gamepad_is_supported",
    "gamepad_set_axis_deadzone",
    "gc_collect",
    "gc_enable",
    "getAllField",
    "getInstanceField",
    "getInstances",
    "getInstancesOf",
    "getObjectName",
    "get_integer",
    "get_string",
    "get_timer",
    "global",
    "gpu_set_blendmode",
    "gpu_set_blendmode_ext",
    "gpu_set_blendmode_ext_sepalpha",
    "gpu_set_texfilter",
    "ini_close",
    "ini_key_delete",
    "ini_key_exists",
    "ini_open",
    "ini_open_from_string",
    "ini_read_real",
    "ini_read_string",
    "ini_section_delete",
    "ini_section_exists",
    "ini_write_real",
    "ini_write_string",
    "instance_activate_all",
    "instance_activate_object",
    "instance_activate_region",
    "instance_change",
    "instance_create",
    "instance_create_depth",
    "instance_create_layer",
    "instance_deactivate_all",
    "instance_deactivate_object",
    "instance_deactivate_region",
    "instance_destroy",
    "instance_exists",
    "instance_find",
    "instance_furthest",
    "instance_nearest",
    "instance_number",
    "instance_place",
    "instance_place_list",
    "instance_position",
    "instance_position_list",
    "irandom",
    "irandom_range",
    "is_instanceof",
    "json_decode",
    "json_encode",
    "json_parse",
    "json_stringify",
    "keyboard_check",
    "keyboard_check_direct",
    "keyboard_check_pressed",
    "keyboard_check_released",
    "keyboard_clear",
    "keyboard_key_press",
    "keyboard_key_release",
    "layer_background_get_id",
    "layer_background_get_index",
    "layer_background_get_sprite",
    "layer_background_set_sprite",
    "layer_background_sprite",
    "layer_get_id",
    "layer_tilemap_get_id",
    "layer_vspeed",
    "layer_x",
    "layer_y",
    "make_colour_hsv",
    "matrix_multiply",
    "matrix_transform_vertex",
    "method",
    "method_get_self",
    "motion_add",
    "motion_set",
    "mouse_check_button",
    "mouse_check_button_pressed",
    "mouse_check_button_released",
    "mouse_wheel_down",
    "mouse_wheel_up",
    "mouse_x",
    "mouse_y",
    "move_snap",
    "move_towards_point",
    "mp_grid_add_cell",
    "mp_grid_add_instances",
    "mp_grid_add_rectangle",
    "mp_grid_clear_all",
    "mp_grid_clear_rectangle",
    "mp_grid_create",
    "mp_grid_destroy",
    "mp_grid_draw",
    "mp_grid_path",
    "object_exists",
    "object_get_name",
    "object_get_parent",
    "object_get_sprite",
    "object_is_ancestor",
    "os_get_region",
    "os_is_network_connected",
    "other",
    "part_emitter_burst",
    "part_emitter_create",
    "part_emitter_destroy",
    "part_emitter_region",
    "part_emitter_stream",
    "part_particles_clear",
    "part_particles_create",
    "part_system_automatic_draw",
    "part_system_automatic_update",
    "part_system_clear",
    "part_system_create",
    "part_system_depth",
    "part_system_destroy",
    "part_system_draw_order",
    "part_system_drawit",
    "part_system_exists",
    "part_system_position",
    "part_type_alpha1",
    "part_type_alpha2",
    "part_type_alpha3",
    "part_type_clear",
    "part_type_colour1",
    "part_type_colour2",
    "part_type_colour3",
    "part_type_colour_hsv",
    "part_type_create",
    "part_type_destroy",
    "part_type_direction",
    "part_type_exists",
    "part_type_gravity",
    "part_type_life",
    "part_type_orientation",
    "part_type_scale",
    "part_type_shape",
    "part_type_size",
    "part_type_size_x",
    "part_type_size_y",
    "part_type_speed",
    "part_type_sprite",
    "path_add",
    "path_get_length",
    "place_meeting",
    "place_snapped",
    "point_in_triangle",
    "position_meeting",
    "psn_get_trophy_unlock_state",
    "psn_init_trophy",
    "psn_tick",
    "psn_unlock_trophy",
    "ptr",
    "random",
    "random_range",
    "random_set_seed",
    "randomize",
    "room_exists",
    "room_goto_next",
    "room_goto_previous",
    "room_previous",
    "room_restart",
    "screen_save",
    "script_exists",
    "script_get_name",
    "setAllField",
    "setInstanceField",
    "setInstanceFieldIndex",
    "setOtherField",
    "show_debug_log",
    "show_debug_message",
    "show_error",
    "sound_isplaying",
    "sound_stop",
    "sprite_get_speed",
    "sprite_prefetch",
    "sprite_set_speed",
    "steam_activate_overlay_browser",
    "steam_available_languages",
    "steam_clear_achievement",
    "steam_current_game_language",
    "steam_file_delete",
    "steam_file_exists",
    "steam_file_get_list",
    "steam_file_persisted",
    "steam_file_read",
    "steam_file_read_buffer",
    "steam_file_size",
    "steam_file_write",
    "steam_file_write_buffer",
    "steam_get_achievement",
    "steam_get_stat_float",
    "steam_get_stat_int",
    "steam_reset_all_stats_achievements",
    "steam_set_achievement",
    "steam_set_stat_float",
    "steam_set_stat_int",
    "steam_store_stats",
    "steam_utils_get_server_real_time",
    "string_byte_length",
    "string_repeat",
    "struct_get_from_hash",
    "surface_copy",
    "surface_create",
    "surface_exists",
    "surface_free",
    "surface_get_height",
    "surface_get_target",
    "surface_get_texture",
    "surface_get_width",
    "surface_getpixel",
    "surface_reset_target",
    "surface_resize",
    "surface_set_target",
    "texture_prefetch",
    "texture_set_interpolation",
    "url_open",
    "url_open_ext",
    "variable_get_hash",
    "variable_global_exists",
    "variable_global_get",
    "variable_global_set",
    "variable_instance_exists",
    "variable_instance_get",
    "variable_instance_set",
    "vertex_begin",
    "vertex_colour",
    "vertex_create_buffer",
    "vertex_delete_buffer",
    "vertex_end",
    "vertex_format_add_colour",
    "vertex_format_add_normal",
    "vertex_format_add_position",
    "vertex_format_add_position_3d",
    "vertex_format_add_texcoord",
    "vertex_format_begin",
    "vertex_format_end",
    "vertex_freeze",
    "vertex_normal",
    "vertex_position",
    "vertex_submit",
    "video_close",
    "video_draw",
    "video_get_duration",
    "video_get_position",
    "video_get_status",
    "video_open",
    "video_seek_to",
    "video_set_volume",
    "view_get_camera",
    "view_get_hport",
    "view_get_visible",
    "view_get_wport",
    "weak_ref_alive",
    "weak_ref_create",
    "window_get_fullscreen",
    "window_get_height",
    "window_get_width",
    "window_get_x",
    "window_get_y",
    "window_has_focus",
    "window_mouse_get_x",
    "window_mouse_get_y",
    "window_set_caption",
    "window_set_cursor",
    "window_set_fullscreen",
    "withInstances",
];

/// [`STATEFUL_RUNTIME_NAMES`] and every alias of a builtin among them.
pub(crate) static STATEFUL_RUNTIME_FUNS: LazyLock<HashSet<&'static str>> = LazyLock::new(|| {
    let mut funs: HashSet<&'static str> = STATEFUL_RUNTIME_NAMES.iter().copied().collect();
    for (name, _, aliases) in crate::builtins_generated::gml_builtins() {
        if funs.contains(name) {
            funs.extend(aliases.iter().copied());
        }
    }
    funs
});

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;
    use std::path::{Path, PathBuf};

    use reincarnate_core::ir::func::InlineHint;

    fn runtime_dir() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../runtime/gamemaker/ts")
    }

    fn runtime_json() -> serde_json::Value {
        let path = runtime_dir().join("runtime.json");
        serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
    }

    /// `function_modules` names, with `stateful` selecting the flagged groups.
    fn module_names(json: &serde_json::Value, stateful: bool) -> BTreeSet<String> {
        json["function_modules"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|g| (g["stateful"].as_bool() == Some(true)) == stateful)
            .flat_map(|g| g["names"].as_array().unwrap())
            .map(|n| n.as_str().unwrap().to_owned())
            .collect()
    }

    fn signature_names(json: &serde_json::Value) -> BTreeSet<String> {
        json["function_signatures"]
            .as_object()
            .unwrap()
            .keys()
            .cloned()
            .collect()
    }

    /// Whether the registered runtime function `name` has an IR body.
    fn has_ir_body(module: &reincarnate_core::ir::module::Module, name: &str) -> bool {
        module
            .runtime_registry
            .get(name)
            .is_some_and(|fid| module.functions[*fid].inline_hint == InlineHint::Always)
    }

    #[test]
    fn stateful_names_are_exactly_the_runtime_json_stateful_entries() {
        let json = runtime_json();
        let stateful = module_names(&json, true);
        let listed: BTreeSet<String> = STATEFUL_RUNTIME_NAMES
            .iter()
            .map(|n| (*n).to_owned())
            .collect();
        let missing_from_list: Vec<_> = stateful.difference(&listed).collect();
        let missing_from_json: Vec<_> = listed.difference(&stateful).collect();
        assert!(
            missing_from_list.is_empty() && missing_from_json.is_empty(),
            "stateful in runtime.json but not in STATEFUL_RUNTIME_NAMES: {missing_from_list:?}; \
             in STATEFUL_RUNTIME_NAMES but not stateful in runtime.json: {missing_from_json:?}"
        );

        let (module, _) = crate::refuse::tests::gml_module();
        let bodied: Vec<_> = listed.iter().filter(|n| has_ir_body(&module, n)).collect();
        assert!(
            bodied.is_empty(),
            "stateful runtime functions that also have IR bodies (an IR body uses the original \
             signature, so `_rt` would misalign on inlining): {bodied:?}"
        );
    }

    #[test]
    fn every_alias_spelling_of_a_stateful_function_is_stateful() {
        for (name, _, aliases) in crate::builtins_generated::gml_builtins() {
            let spellings: Vec<&str> = std::iter::once(name)
                .chain(aliases.iter().copied())
                .collect();
            let stateful: Vec<bool> = spellings
                .iter()
                .map(|s| STATEFUL_RUNTIME_FUNS.contains(s))
                .collect();
            assert!(
                stateful.iter().all(|s| *s) || stateful.iter().all(|s| !*s),
                "{spellings:?} name one function but differ in `_rt` injection: {stateful:?}"
            );
        }
    }

    /// The backend calls `_rt.<canonical name>`, so a runtime.json entry under any other
    /// spelling of a registered builtin names nothing the runtime is called by.
    #[test]
    fn runtime_json_names_of_builtins_are_canonical_spellings() {
        let json = runtime_json();
        let (module, _) = crate::refuse::tests::gml_module();
        let names: BTreeSet<String> = module_names(&json, true)
            .into_iter()
            .chain(module_names(&json, false))
            .chain(signature_names(&json))
            .collect();
        let wrong: Vec<_> = names
            .iter()
            .filter(|n| {
                module
                    .runtime_registry
                    .get(n.as_str())
                    .is_some_and(|fid| module.functions[*fid].name != **n)
            })
            .collect();
        assert!(
            wrong.is_empty(),
            "runtime.json entries under a non-canonical spelling: {wrong:?}"
        );
    }

    /// A runtime.json signature for a registered builtin claims the runtime provides it.
    #[test]
    fn runtime_json_signatures_of_builtins_are_implemented() {
        let json = runtime_json();
        let (module, _) = crate::refuse::tests::gml_module();
        let in_modules: BTreeSet<String> = module_names(&json, true)
            .into_iter()
            .chain(module_names(&json, false))
            .collect();
        let unimplemented: Vec<_> = signature_names(&json)
            .into_iter()
            .filter(|n| module.runtime_registry.contains_key(n.as_str()))
            .filter(|n| {
                !in_modules.contains(n)
                    && !has_ir_body(&module, n)
                    && !crate::is_translator_handled_intrinsic(n)
            })
            .collect();
        assert!(
            unimplemented.is_empty(),
            "runtime.json signatures for builtins nothing implements: {unimplemented:?}"
        );
    }

    /// The text of the `GameRuntime` member `name` in runtime.ts, if it has one.
    fn member_text(lines: &[&str], name: &str) -> Option<String> {
        let indent2 = |l: &str| l.starts_with("  ") && !l.starts_with("   ");
        let start = lines.iter().position(|l| {
            if !indent2(l) {
                return false;
            }
            let mut rest = l.trim_start();
            loop {
                let stripped = [
                    "public ",
                    "private ",
                    "protected ",
                    "static ",
                    "async ",
                    "readonly ",
                    "get ",
                    "set ",
                ]
                .iter()
                .find_map(|m| rest.strip_prefix(m));
                match stripped {
                    Some(r) => rest = r,
                    None => break,
                }
            }
            rest.strip_prefix(name)
                .and_then(|r| r.chars().next())
                .is_some_and(|c| "(<:=;!? ".contains(c))
        })?;
        let mut text = lines[start].to_owned();
        for l in &lines[start + 1..] {
            if indent2(l) && !l.starts_with("  }") && !l.starts_with("  )") {
                break;
            }
            text.push('\n');
            text.push_str(l);
        }
        Some(text)
    }

    /// Runtime methods whose behaviour is to throw.
    const THROWING_BY_DESIGN: &[&str] = &["show_error", "__throw__"];

    /// Whether the member text's body (after its first `{`) begins by throwing.
    fn body_starts_with_throw(member: &str) -> bool {
        let squashed = member.split_whitespace().collect::<Vec<_>>().join(" ");
        squashed
            .split_once('{')
            .is_some_and(|(_, body)| body.trim_start().starts_with("throw "))
    }

    /// A stateful entry is a claim that `GameRuntime` implements the function; a method
    /// whose whole body is a throw (not implemented, or lacking data the frontend no
    /// longer emits) is not an implementation. `show_error` is the one real exception:
    /// throwing is its behaviour.
    #[test]
    fn stateful_runtime_json_entries_are_implemented_by_the_runtime() {
        let json = runtime_json();
        let source = std::fs::read_to_string(runtime_dir().join("gamemaker/runtime.ts")).unwrap();
        let lines: Vec<&str> = source.lines().collect();
        let mut missing = Vec::new();
        let mut stubs = Vec::new();
        for name in module_names(&json, true) {
            match member_text(&lines, &name) {
                None => missing.push(name),
                Some(text) => {
                    if body_starts_with_throw(&text) && !THROWING_BY_DESIGN.contains(&name.as_str())
                    {
                        stubs.push(name);
                    }
                }
            }
        }
        assert!(
            missing.is_empty() && stubs.is_empty(),
            "stateful in runtime.json but no GameRuntime member: {missing:?}; \
             member only throws: {stubs:?}"
        );
    }
}
