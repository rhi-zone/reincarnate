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
    "array_concat",
    "array_create",
    "array_length_2d",
    "array_shift",
    "array_unique",
    "audio_emitter_create",
    "audio_emitter_exists",
    "audio_emitter_falloff",
    "audio_emitter_free",
    "audio_emitter_position",
    "audio_emitter_velocity",
    "buffer_base64_decode",
    "buffer_base64_encode",
    "buffer_copy",
    "buffer_create",
    "buffer_delete",
    "buffer_exists",
    "buffer_get_size",
    "buffer_load",
    "buffer_load_ext",
    "buffer_resize",
    "buffer_save",
    "buffer_save_ext",
    "buffer_tell",
    "choose",
    "clipboard_set_text",
    "date_second_span",
    "draw_get_alpha",
    "draw_get_colour",
    "draw_get_halign",
    "draw_get_valign",
    "draw_set_alpha",
    "draw_set_colour",
    "draw_set_halign",
    "draw_set_valign",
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
    "ds_grid_resize",
    "ds_grid_set",
    "ds_grid_set_grid_region",
    "ds_grid_set_region",
    "ds_grid_value_exists",
    "ds_grid_value_x",
    "ds_grid_value_y",
    "ds_grid_width",
    "ds_list_add",
    "ds_list_clear",
    "ds_list_copy",
    "ds_list_create",
    "ds_list_delete",
    "ds_list_destroy",
    "ds_list_empty",
    "ds_list_find_index",
    "ds_list_find_value",
    "ds_list_insert",
    "ds_list_replace",
    "ds_list_set",
    "ds_list_shuffle",
    "ds_list_size",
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
    "ds_map_keys_to_array",
    "ds_map_replace",
    "ds_map_set",
    "ds_map_size",
    "ds_map_values_to_array",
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
    "file_delete",
    "file_exists",
    "file_text_close",
    "file_text_eof",
    "file_text_open_append",
    "file_text_open_read",
    "file_text_open_write",
    "file_text_readln",
    "file_text_write_real",
    "file_text_write_string",
    "file_text_writeln",
    "gamepad_get_description",
    "gamepad_get_device_count",
    "gamepad_is_connected",
    "gamepad_is_supported",
    "gc_collect",
    "gc_enable",
    "getAllField",
    "getInstanceField",
    "getInstances",
    "getInstancesOf",
    "get_integer",
    "get_string",
    "get_timer",
    "global",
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
    "instance_destroy",
    "instance_exists",
    "irandom",
    "irandom_range",
    "is_instanceof",
    "json_parse",
    "json_stringify",
    "matrix_multiply",
    "matrix_transform_vertex",
    "method",
    "mp_grid_add_cell",
    "mp_grid_add_rectangle",
    "mp_grid_clear_all",
    "mp_grid_clear_rectangle",
    "mp_grid_create",
    "mp_grid_destroy",
    "mp_grid_path",
    "object_get_name",
    "object_is_ancestor",
    "os_get_region",
    "os_is_network_connected",
    "other",
    "path_add",
    "path_get_length",
    "point_in_triangle",
    "random",
    "random_range",
    "random_set_seed",
    "setAllField",
    "setInstanceField",
    "setInstanceFieldIndex",
    "setOtherField",
    "show_debug_message",
    "show_error",
    "string_byte_length",
    "string_repeat",
    "struct_remove",
    "texture_prefetch",
    "url_open",
    "variable_global_exists",
    "variable_global_get",
    "variable_global_set",
    "variable_instance_exists",
    "variable_instance_get",
    "variable_instance_set",
    "window_get_fullscreen",
    "window_has_focus",
    "window_set_caption",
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
