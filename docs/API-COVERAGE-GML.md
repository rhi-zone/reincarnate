# GameMaker (GML) API Coverage

Tracks implementation status of GML runtime functions and built-in variables.
Organized by the categories in the [GML Reference](https://manual.gamemaker.io/lts/en/GameMaker_Language/GML_Reference/GML_Reference.htm).

Legend: [x] implemented, [~] partial/stub, [ ] not started

> **What the marks currently measure (open — see TODO.md "GML API coverage: what [x] measures").**
> `[x]` conflates three different things: an IR runtime body in
> `crates/frontends/reincarnate-frontend-gamemaker/src/runtime_bodies.rs` (available to every
> backend), a handwritten TypeScript placeholder in `runtime/gamemaker/ts/gamemaker/*.ts` (TypeScript
> backend only; each file is headed "temporary implementation placeholder"), or a TypeScript-backend
> rewrite. Entries annotated "(IR body)" / "(TS placeholder)" / "(TS backend rewrite)" name the layer.
> Most `[x]` marks mean "a non-throwing body exists"; behaviour against the GML manual has been
> checked only where a note says so. `[~]` marks a body that throws "not yet implemented", returns
> fabricated values, or is known to diverge from the manual.
> Every function in the manual has a type signature via `builtins_generated.rs`, so the older
> "type sig only" annotation no longer distinguishes anything; it has been replaced below.

---

## Variable Functions

### Variable Instance/Global
- [x] variable_global_exists
- [x] variable_global_get
- [x] variable_global_set
- [x] variable_instance_exists (TS placeholder)
- [ ] variable_instance_get_names
- [ ] variable_instance_names_count
- [x] variable_instance_get (TS placeholder)
- [x] variable_instance_set (TS placeholder)

### Variable Struct
- [x] variable_struct_exists (IR body)
- [x] variable_struct_get (IR body)
- [x] variable_struct_set (IR body)
- [x] variable_struct_remove (TS placeholder)
- [x] variable_struct_get_names (IR body)
- [x] variable_struct_names_count (IR body)
- [ ] instanceof

### Arrays
- [x] array_create
- [x] array_copy (IR body)
- [x] array_equals (IR body)
- [x] array_get (IR body)
- [x] array_set (IR body)
- [x] array_push (TS backend rewrite only: `rewrites/gamemaker.rs`; no IR body)
- [x] array_pop (IR body)
- [x] array_insert (IR body)
- [x] array_delete (IR body)
- [x] array_sort (IR body)
- [x] array_length (IR body)
- [x] array_resize (IR body)
- [x] array_length_1d (deprecated; IR body)
- [x] array_length_2d (deprecated; TS placeholder)

### Data Types
- [x] is_string
- [x] is_real
- [x] is_numeric (IR body)
- [x] is_bool (IR body)
- [x] is_array
- [x] is_struct (IR body)
- [x] is_method (IR body)
- [ ] is_ptr
- [ ] is_int32
- [ ] is_int64
- [x] is_undefined (IR body)
- [x] is_nan (IR body)
- [x] is_infinity (IR body)
- [x] typeof (IR body, registered as `_typeof`)
- [ ] bool
- [x] ptr (TS placeholder)
- [~] int64 — truncates to 32 bits (`translate/ops.rs` lowers to `Int(32)`; `math.ts` `n | 0`); manual: signed 64-bit integer. Tracked in TODO.md "`int64` bigint"

### Methods
- [x] method (TS placeholder)
- [x] method_get_self (TS placeholder)
- [ ] method_get_index

---

## Asset Management

### Sprites
- [x] sprite_get_width
- [x] sprite_get_height
- [x] sprite_get_number (image count)
- [x] sprite_get_xoffset
- [x] sprite_get_yoffset
- [x] sprite_get_bbox_left
- [x] sprite_get_bbox_right
- [x] sprite_get_bbox_top
- [x] sprite_get_bbox_bottom
- [~] sprite_get_name — returns fabricated `sprite_N`, not the asset name (runtime.ts)
- [x] sprite_get_speed (TS placeholder)
- [~] sprite_get_speed_type — throws "not yet implemented"
- [x] sprite_exists (TS placeholder)
- [~] sprite_add / sprite_replace / sprite_delete — add/replace throw "not yet implemented"; delete is a TS placeholder
- [~] sprite_duplicate / sprite_merge — duplicate is a TS placeholder; merge absent
- [~] sprite_set_offset / sprite_set_bbox_mode — set_offset is a TS placeholder; set_bbox_mode absent
- [x] sprite_create_from_surface (TS placeholder)
- [x] sprite_collision_mask (TS placeholder)

### Audio
- [x] audio_play_sound (TS placeholder)
- [x] audio_stop_sound (TS placeholder)
- [x] audio_is_playing (TS placeholder)
- [x] audio_sound_gain (TS placeholder)
- [x] audio_pause_sound / audio_resume_sound (TS placeholder)
- [x] audio_stop_all (TS placeholder)
- [x] audio_sound_get_gain / audio_sound_pitch (TS placeholder)
- [x] audio_sound_set_track_position / audio_sound_get_track_position (TS placeholder)
- [x] audio_play_sound_at (3D audio; TS placeholder)
- [~] audio_listener_* (3D audio listener; some TS placeholders exist, family not enumerated)
- [~] audio_emitter_* (3D audio emitter; some TS placeholders exist, family not enumerated)
- [~] audio_group_* (audio groups; some TS placeholders exist, family not enumerated)
- [ ] audio_create_stream / audio_destroy_stream
- [~] audio_system / audio_channel_num — channel_num is a TS placeholder; audio_system absent
- [x] audio_master_gain (TS placeholder)

### Fonts
- [x] font_get_size
- [x] font_get_name (TS placeholder)
- [ ] font_get_first / font_get_last
- [ ] font_get_italic / font_get_bold
- [x] font_exists (TS placeholder)
- [~] font_add / font_replace / font_delete — font_add throws "not yet implemented"; replace/delete absent
- [~] font_add_sprite / font_add_sprite_ext — font_add_sprite throws "not yet implemented"; _ext is a TS placeholder
- [ ] font_set_cache_size

### Objects
- [x] object_exists (TS placeholder)
- [x] object_get_name (TS placeholder)
- [~] object_get_sprite / object_get_depth / object_get_visible — get_sprite is a TS placeholder; others absent
- [ ] object_get_persistent / object_get_solid
- [x] object_get_parent / object_is_ancestor (TS placeholder)
- [ ] object_set_* (sprite, depth, visible, persistent, solid)
- [ ] object_get_mask

### Rooms
- [x] room_exists (TS placeholder)
- [~] room_get_name — returns fabricated `room_N`, not the asset name (runtime.ts)
- [ ] room_get_info
- [~] room_add / room_duplicate / room_assign — duplicate is a TS placeholder; add/assign absent
- [ ] room_set_* (width, height, background, view; only `room_set_persistent` exists, as a no-op)

### Instances
- [x] instance_create (instance_create_layer / instance_create_depth)
- [x] instance_destroy
- [x] instance_exists
- [x] instance_number
- [x] instance_find (TS placeholder)
- [x] instance_nearest (TS placeholder)
- [x] instance_furthest (TS placeholder)
- [x] instance_change (TS placeholder)
- [ ] instance_copy
- [ ] instance_id_get
- [x] instance_place / instance_place_list (TS placeholder)
- [x] instance_position / instance_position_list (TS placeholder)
- [~] instance_activate_* / instance_deactivate_* (TS placeholders exist, family not enumerated)

### Paths
- [~] path_start / path_end — both throw "not yet implemented"
- [~] path_get_* (length, speed, x, y, number, etc.; one TS placeholder exists, family not enumerated)
- [ ] path_set_* (kind, closed, precision, etc.)
- [~] path_add / path_delete / path_duplicate — add is a TS placeholder; delete is a no-op; duplicate absent
- [ ] path_add_point / path_insert_point / path_delete_point

### Timelines
- [ ] timeline_* functions

### Scripts
- [~] script_execute — throws "not yet implemented" (runtime.ts)
- [x] script_exists / script_get_name (TS placeholder)

### Sequences
- [ ] Entire sequences API (GMS2.3+)

### Animation Curves
- [ ] Entire animation curves API (GMS2.3+)

### Tags
- [~] asset_get_tags / asset_add_tags / asset_remove_tags — get_tags throws "not yet implemented"; others absent
- [ ] tag_get_asset_ids

### Tile Sets
- [~] tilemap_* functions (some TS placeholders exist, family not enumerated)
- [ ] tileset_* functions

### Shaders
- [x] shader_set / shader_reset (TS placeholder)
- [~] shader_get_uniform / shader_set_uniform_* (TS placeholders exist, family not enumerated)
- [x] shader_get_sampler_index (TS placeholder)
- [x] shader_is_compiled / shader_current (TS placeholder)

### Extensions
- [~] extension_* functions (some TS placeholders exist, family not enumerated)

---

## General Game Control

### Game Functions
- [x] game_restart
- [x] game_end
- [ ] game_save (signature only; no body)
- [ ] game_load (signature only; no body)

### Built-in Variables
- [x] score (via global)
- [x] health (via global)
- [x] lives (via global)
- [ ] game_id
- [ ] game_save_id
- [ ] game_display_name
- [ ] game_project_name

### Speed
- [~] game_set_speed / game_get_speed — get_speed is a TS placeholder; set_speed absent
- [ ] fps / fps_real

### High Score
- [ ] highscore_add / highscore_name / highscore_value / highscore_clear

---

## Movement And Collisions

### Movement
- [x] Built-in vars: x, y, speed, direction, hspeed, vspeed, friction, gravity, gravity_direction
- [x] motion_set (TS placeholder)
- [x] move_towards_point (TS placeholder)
- [~] move_wrap — throws "not yet implemented" (runtime.ts)
- [~] move_bounce_all / move_bounce_solid — throw "not yet implemented"
- [~] move_contact_all / move_contact_solid — throw "not yet implemented"
- [~] move_outside_all / move_outside_solid — throw "not yet implemented"
- [x] move_snap (TS placeholder)
- [~] move_random — throws "not yet implemented"
- [~] mp_linear_step / mp_potential_step (motion planning) — throw "not yet implemented"
- [ ] mp_grid_* (A* pathfinding)

### Collisions
- [x] place_meeting (TS placeholder)
- [~] place_free — throws "not yet implemented" (runtime.ts)
- [~] place_empty — throws "not yet implemented" (runtime.ts)
- [x] collision_point (TS placeholder)
- [x] collision_rectangle (TS placeholder)
- [x] collision_line (TS placeholder)
- [x] collision_circle (TS placeholder)
- [x] collision_ellipse (TS placeholder)
- [x] place_snapped (TS placeholder)
- [~] position_meeting / position_empty — position_meeting is a TS placeholder; position_empty absent
- [x] distance_to_object (TS placeholder)
- [x] distance_to_point (TS placeholder)

---

## Drawing

### Colour And Alpha
- [x] draw_set_color / draw_get_colour
- [x] draw_set_alpha / draw_get_alpha
- [x] Color constants: c_white, c_black, c_red, c_lime, c_blue, c_yellow, c_aqua, c_fuchsia, c_maroon, c_green, c_navy, c_olive, c_teal, c_purple, c_orange, c_silver, c_ltgray, c_gray, c_dkgray
- [x] make_color_rgb / make_color_hsv
- [x] color_get_red / color_get_green / color_get_blue / color_get_hue
- [x] merge_color
- [x] color_get_saturation / color_get_value (IR body)
- [~] draw_getpixel / draw_getpixel_ext — draw_getpixel throws "not yet implemented"; _ext absent

### Basic Forms
- [x] draw_rectangle
- [~] draw_roundrect / draw_roundrect_ext — roundrect is a TS placeholder; _ext absent
- [x] draw_circle (TS placeholder)
- [x] draw_circle_colour (TS placeholder)
- [x] draw_ellipse / draw_ellipse_colour (TS placeholder)
- [x] draw_line (TS placeholder)
- [~] draw_line_colour / draw_line_width / draw_line_width_colour — first two are TS placeholders; width_colour absent
- [ ] draw_point / draw_point_colour
- [ ] draw_arrow
- [ ] draw_button
- [~] draw_path — throws "not yet implemented"
- [~] draw_healthbar — throws "not yet implemented" (runtime.ts)
- [x] draw_rectangle_colour (TS placeholder)
- [x] draw_triangle / draw_triangle_colour (TS placeholder)

### Text
- [x] draw_text
- [x] draw_text_ext
- [x] draw_text_color / draw_text_colour
- [x] draw_text_ext_color / draw_text_ext_colour
- [x] draw_text_transformed
- [x] draw_text_ext_transformed
- [x] draw_text_transformed_color / draw_text_transformed_colour
- [x] draw_text_ext_transformed_color / draw_text_ext_transformed_colour
- [x] draw_set_font
- [x] draw_set_halign / draw_set_valign
- [x] Alignment constants: fa_left, fa_center, fa_right, fa_top, fa_middle, fa_bottom
- [~] string_width / string_width_ext — string_width approximates 8px per character (no font metrics); _ext is a TS placeholder
- [~] string_height — returns a fixed 16 (no font metrics)
- [x] string_height_ext

### Sprites And Tiles
- [x] draw_sprite
- [x] draw_sprite_ext
- [x] draw_self
- [ ] draw_sprite_general
- [x] draw_sprite_part / draw_sprite_part_ext (TS placeholder)
- [x] draw_sprite_stretched / draw_sprite_stretched_ext (TS placeholder)
- [x] draw_sprite_pos (TS placeholder)
- [x] draw_sprite_tiled / draw_sprite_tiled_ext (TS placeholder)
- [ ] draw_tile / draw_tilemap

### Surfaces
- [x] surface_create (TS placeholder)
- [x] surface_free (TS placeholder)
- [x] surface_exists (TS placeholder)
- [x] surface_set_target (TS placeholder)
- [x] surface_reset_target (TS placeholder)
- [x] surface_get_width / surface_get_height (TS placeholder)
- [x] draw_surface (TS placeholder)
- [x] draw_surface_ext / draw_surface_part / draw_surface_stretched (TS placeholder)
- [x] surface_get_texture (TS placeholder)
- [~] surface_copy / surface_copy_part — surface_copy is a TS placeholder; copy_part absent
- [~] surface_save / surface_save_part — both throw "not yet implemented"
- [~] surface_getpixel / surface_getpixel_ext — surface_getpixel is a TS placeholder; _ext absent
- [x] surface_resize (TS placeholder)
- [ ] application_surface

### GPU Control
- [~] gpu_set_* / gpu_get_* (blendmode, alphatestenable, etc.; TS placeholders exist, family not enumerated)
- [~] draw_enable_alphablend / draw_enable_swf_aa — enable_alphablend is a TS placeholder; swf_aa absent

### Primitives And Vertex Formats
- [x] draw_primitive_begin / draw_vertex / draw_primitive_end (TS placeholder)
- [~] draw_vertex_colour / draw_vertex_texture / draw_vertex_texture_colour — draw_vertex_texture is a TS placeholder; others absent
- [~] vertex_format_* / vertex_buffer_* (some TS placeholders exist, family not enumerated)
- [x] draw_primitive_begin_texture (TS placeholder)

### Lighting
- [ ] draw_light_* functions

### Particles
- [~] part_system_* / part_type_* / part_emitter_* (TS placeholders exist, family not enumerated)

### Textures
- [~] texture_* functions (some TS placeholders exist, family not enumerated)
- [x] sprite_get_uvs / font_get_uvs (TS placeholder)

### Shaders
- [ ] (see Asset Management > Shaders)

### Video Playback
- [~] video_* functions (some TS placeholders exist, family not enumerated)

---

## Cameras And Display

### The Game Window
- [~] window_set_* / window_get_* (size, position, fullscreen, caption, cursor; TS placeholders exist, family not enumerated)
- [x] display_get_width / display_get_height (TS placeholder)
- [x] display_get_gui_width / display_get_gui_height (TS placeholder)

### Cameras And View Ports
- [~] camera_create / camera_destroy — camera_create is a TS placeholder; destroy absent
- [~] camera_set_* / camera_get_* (view_pos, view_size, etc.; TS placeholders exist, family not enumerated)
- [ ] view_enabled / view_visible / view_camera
- [ ] Built-in view vars: view_xport, view_yport, view_wport, view_hport

### Room/View Built-ins
- [x] room (current room index — via room_goto)
- [ ] room_width / room_height
- [ ] room_speed
- [ ] view_current

---

## Game Input

### Mouse Input
- [x] mouse_x / mouse_y
- [x] mouse_check_button
- [x] mouse_check_button_pressed
- [x] mouse_check_button_released
- [ ] mouse_clear
- [x] mouse_wheel_up / mouse_wheel_down (TS placeholder)
- [x] Button constants: mb_left, mb_right, mb_middle (mapped 1/2/3)
- [ ] mb_none, mb_any

### Keyboard Input
- [x] keyboard_check (TS placeholder)
- [x] keyboard_check_pressed (TS placeholder)
- [x] keyboard_check_released (TS placeholder)
- [x] keyboard_check_direct (TS placeholder)
- [x] keyboard_string
- [x] keyboard_clear (TS placeholder)
- [ ] keyboard_key / keyboard_lastkey / keyboard_lastchar
- [~] keyboard_set_map / keyboard_get_map / keyboard_unset_map — set_map is a TS placeholder; others absent
- [ ] Virtual key constants (vk_left, vk_right, vk_up, vk_down, vk_enter, vk_escape, vk_space, vk_shift, vk_control, vk_alt, vk_tab, vk_backspace, vk_delete, vk_insert, vk_home, vk_end, vk_pageup, vk_pagedown, vk_f1-vk_f12, vk_nokey, vk_anykey)

### Gamepad Input
- [x] gamepad_is_connected / gamepad_get_device_count (TS placeholder)
- [x] gamepad_button_check / gamepad_button_check_pressed / gamepad_button_check_released (TS placeholder)
- [~] gamepad_axis_value / gamepad_hat_value — axis_value is a TS placeholder; hat_value absent
- [ ] gamepad_button_count / gamepad_hat_count / gamepad_axis_count
- [x] gamepad_set_vibration / gamepad_set_axis_deadzone / gamepad_set_button_threshold (TS placeholder)
- [ ] gp_* constants

### Device Input
- [ ] device_mouse_* (touch input)
- [ ] device_is_keypad_open

### Gesture Input
- [ ] gesture_* functions

### Virtual Keys
- [ ] virtual_key_add / virtual_key_delete / virtual_key_show / virtual_key_hide

---

## Strings

- [x] string_length
- [x] string_copy
- [x] string_insert
- [x] string_replace_all
- [x] string_lower
- [x] string_upper
- [~] string_char_at — index ≤ 0 returns "" (body subtracts 1 and calls `charAt(-1)`); manual: index ≤ 0 returns the first character
- [x] string_pos
- [x] string_delete
- [x] string_count
- [x] chr
- [x] ord
- [~] string (conversion function) — lowered to a generic String cast (JS `String(x)`); manual: reals with a fractional part convert with two decimal places. Where GML's conversion rule should live is open (TODO.md "GML real-to-string conversion")
- [~] string_byte_at / string_byte_length / string_set_byte_at — byte_at is an IR body; byte_length is a TS placeholder; set_byte_at absent
- [x] string_repeat (IR body)
- [x] string_replace (single occurrence; IR body)
- [ ] string_pos_ext (start position)
- [ ] string_last_pos / string_last_pos_ext
- [~] string_letters / string_lettersdigits / string_digits — letters and digits are IR bodies; lettersdigits absent
- [x] string_format (IR body)
- [x] string_hash_to_newline (IR body)
- [~] string_width / string_width_ext / string_height (drawing measurement) — see Drawing > Text
- [ ] ansi_char / ord_at (GMS2.3+)

---

## Maths And Numbers

### Number Functions
- [x] floor, ceil
- [~] round — body calls `round_f64` (JS `Math.round`, half rounds up: -2.5 → -2); manual specifies banker's rounding (2.5 → 2, 3.5 → 4)
- [x] abs, sign
- [x] min, max, clamp
- [x] sqrt, sqr, power, exp
- [x] ln, log2, log10, logn
- [x] frac
- [x] lerp, mean, median
- [x] dot_product / dot_product_3d (IR body)
- [ ] dot_product_normalised / dot_product_3d_normalised
- [~] math_set_epsilon / math_get_epsilon — get_epsilon is an IR body; set_epsilon absent

### Trigonometry (Degree-based)
- [x] sin, cos, tan (radians)
- [x] dsin, dcos, dtan (degrees)
- [x] darcsin, darccos, darctan, darctan2
- [x] degtorad, radtodeg
- [x] arcsin, arccos, arctan, arctan2 (radian-based; IR body)

### Angles And Distance
- [x] point_distance
- [x] point_direction
- [x] lengthdir_x, lengthdir_y
- [x] point_distance_3d (IR body)
- [x] angle_difference (IR body)

### Random
- [x] random, random_range
- [x] irandom, irandom_range
- [x] choose
- [x] randomize, random_set_seed
- [ ] random_get_seed

### Date And Time
- [~] date_* functions (date_create_datetime, date_current_datetime, etc.; some TS placeholders exist, family not enumerated)
- [ ] current_time / current_year / current_month / current_day / etc.

### Type Conversion
- [x] real
- [~] int64 — see Data Types (truncates to 32 bits)
- [~] string (number → string) — see Strings (no two-decimal formatting)
- [ ] bool
- [x] ptr (TS placeholder)

### Matrix Functions
- [~] matrix_build / matrix_multiply — matrix_build is an IR body; multiply is a TS placeholder
- [x] matrix_set / matrix_get (TS placeholder)
- [ ] matrix_build_identity / matrix_build_lookat / matrix_build_projection_*
- [~] matrix_transform_vertex / matrix_stack_* — transform_vertex is a TS placeholder; matrix_stack_* absent

---

## Data Structures

### Lists (ds_list)
- [x] ds_list_create (TS placeholder)
- [x] ds_list_destroy (TS placeholder)
- [x] ds_list_add (TS placeholder)
- [x] ds_list_size (TS placeholder)
- [x] ds_list_find_value (TS placeholder)
- [x] ds_list_delete / ds_list_insert (TS placeholder)
- [x] ds_list_find_index / ds_list_sort (TS placeholder)
- [x] ds_list_clear / ds_list_copy (TS placeholder)
- [x] ds_list_replace / ds_list_shuffle (TS placeholder)
- [ ] ds_list_mark_as_list / ds_list_mark_as_map
- [x] ds_list_read / ds_list_write (TS placeholder)

### Maps (ds_map)
- [x] ds_map_create (TS placeholder)
- [x] ds_map_destroy (TS placeholder)
- [x] ds_map_add (TS placeholder)
- [x] ds_map_find_value (TS placeholder)
- [x] ds_map_exists (TS placeholder)
- [x] ds_map_delete / ds_map_replace (TS placeholder)
- [x] ds_map_size / ds_map_empty (TS placeholder)
- [x] ds_map_clear / ds_map_copy (TS placeholder)
- [~] ds_map_find_first / ds_map_find_last / ds_map_find_next / ds_map_find_previous — first and next are TS placeholders; last/previous absent
- [x] ds_map_keys_to_array / ds_map_values_to_array (TS placeholder)
- [x] ds_map_read / ds_map_write (TS placeholder)
- [x] ds_map_secure_save / ds_map_secure_load (TS placeholder)
- [x] json_encode / json_decode (maps to/from JSON; TS placeholder)

### Grids (ds_grid)
- [x] ds_grid_create (TS placeholder)
- [x] ds_grid_destroy (TS placeholder)
- [x] ds_grid_set / ds_grid_get (TS placeholder)
- [x] ds_grid_width / ds_grid_height / ds_grid_resize (TS placeholder)
- [x] ds_grid_clear / ds_grid_copy (TS placeholder)
- [~] ds_grid_add / ds_grid_multiply — add is a TS placeholder; multiply absent
- [~] ds_grid_set_region / ds_grid_get_max / ds_grid_get_min / ds_grid_get_sum / ds_grid_get_mean — get_mean absent; others are TS placeholders
- [ ] ds_grid_sort / ds_grid_shuffle
- [x] ds_grid_read / ds_grid_write (TS placeholder)

### Priority Queues (ds_priority)
- [x] ds_priority_create / ds_priority_destroy (TS placeholder)
- [x] ds_priority_add / ds_priority_delete_min / ds_priority_delete_max (TS placeholder)
- [~] ds_priority_find_min / ds_priority_find_max / ds_priority_find_priority — find_max is a TS placeholder; others absent
- [~] ds_priority_change_priority / ds_priority_size / ds_priority_empty / ds_priority_clear — change_priority absent; others are TS placeholders

### Queues (ds_queue)
- [x] ds_queue_create / ds_queue_destroy (TS placeholder)
- [x] ds_queue_enqueue / ds_queue_dequeue (TS placeholder)
- [~] ds_queue_head / ds_queue_tail / ds_queue_size / ds_queue_empty / ds_queue_clear — tail and clear absent; others are TS placeholders

### Stacks (ds_stack)
- [x] ds_stack_create / ds_stack_destroy (TS placeholder)
- [x] ds_stack_push / ds_stack_pop / ds_stack_top (TS placeholder)
- [~] ds_stack_size / ds_stack_empty / ds_stack_clear — clear absent; others are TS placeholders

### Utility
- [ ] ds_set_precision
- [x] ds_exists (TS placeholder)

---

## File Handling

### INI Files
- [x] ini_open
- [x] ini_close
- [x] ini_read_string / ini_read_real
- [x] ini_write_string / ini_write_real
- [x] ini_section_exists / ini_key_exists
- [x] ini_section_delete / ini_key_delete
- [x] ini_open_from_string

### Text Files
- [x] file_text_open_read / file_text_open_write / file_text_open_append (TS placeholder)
- [x] file_text_close (TS placeholder)
- [x] file_text_read_string / file_text_read_real / file_text_readln (TS placeholder)
- [x] file_text_write_string / file_text_write_real / file_text_writeln (TS placeholder)
- [~] file_text_eof / file_text_eoln — eof is a TS placeholder; eoln absent

### Binary Files
- [ ] file_bin_open / file_bin_close
- [ ] file_bin_read_byte / file_bin_write_byte
- [ ] file_bin_position / file_bin_seek / file_bin_size / file_bin_rewrite

### File System
- [~] file_exists / file_delete / file_copy / file_rename — copy and rename throw "not yet implemented"; exists/delete are TS placeholders
- [~] directory_exists / directory_create / directory_destroy — destroy absent; others are TS placeholders
- [~] file_find_first / file_find_next / file_find_close — first and next throw "not yet implemented"; close is a TS placeholder
- [ ] filename_name / filename_path / filename_dir / filename_drive / filename_ext
- [ ] filename_change_ext / temp_directory / working_directory

### Encoding And Hashing
- [ ] base64_encode / base64_decode
- [ ] md5_string_utf8 / md5_string_unicode / md5_file
- [ ] sha1_string_utf8 / sha1_string_unicode / sha1_file
- [x] json_stringify / json_parse (TS placeholder)

---

## Buffers

- [x] buffer_create / buffer_delete (TS placeholder)
- [~] buffer_read / buffer_write / buffer_fill — fill absent; read/write are TS placeholders
- [x] buffer_seek / buffer_tell / buffer_get_size / buffer_resize (TS placeholder)
- [ ] buffer_get_type / buffer_get_alignment / buffer_get_address
- [~] buffer_copy / buffer_copy_from_vertex_buffer — buffer_copy is a TS placeholder; from_vertex_buffer absent
- [x] buffer_load / buffer_save / buffer_load_async / buffer_save_async (TS placeholder)
- [ ] buffer_compress / buffer_decompress
- [x] buffer_base64_encode / buffer_base64_decode (TS placeholder)
- [ ] buffer_md5 / buffer_sha1 / buffer_crc32
- [~] buffer_get_surface / buffer_set_surface — get_surface throws "not yet implemented"; set_surface is a TS placeholder

---

## Physics (Box2D)

- [ ] physics_world_create / physics_world_update_speed / physics_world_gravity
- [ ] physics_fixture_create / physics_fixture_bind / physics_fixture_set_*
- [ ] physics_apply_force / physics_apply_impulse / physics_apply_torque
- [ ] physics_joint_* (distance, revolute, prismatic, pulley, gear, rope, weld, friction, spring)
- [ ] physics_particle_* (soft body simulation)
- [ ] phy_* built-in variables

---

## Networking

- [ ] network_create_server / network_create_socket
- [ ] network_connect / network_send_* / network_destroy
- [ ] network_set_timeout / network_set_config
- [ ] http_get / http_post_string / http_request
- [~] url_open / url_open_ext / url_open_full — open and open_ext are TS placeholders; open_full absent

---

## Cameras And Display (see above)

---

## Time Sources (GMS2.3+)

- [ ] time_source_create / time_source_destroy
- [ ] time_source_start / time_source_stop / time_source_pause / time_source_resume
- [ ] time_source_reconfigure / time_source_get_*
- [ ] call_later / call_cancel

---

## OS And Compiler

- [ ] os_type / os_device / os_version / os_browser
- [x] os_is_paused / os_is_network_connected (TS placeholder)
- [~] os_get_config / os_get_info / os_get_language / os_get_region — os_get_info throws "not yet implemented"; language/region are TS placeholders; get_config absent
- [ ] os_lock_orientation
- [~] parameter_count / parameter_string — both throw "not yet implemented"
- [ ] environment_get_variable

---

## Debugging

- [x] show_debug_message (TS placeholder, `console.log`)
- [x] show_message (TS placeholder, `console.log`)
- [x] show_debug_overlay (TS placeholder)
- [ ] debug_event / debug_get_callstack
- [ ] fps / fps_real
- [ ] code_is_compiled
- [x] get_timer (TS placeholder)

---

## Garbage Collection

- [~] gc_collect / gc_enable / gc_is_enabled — collect and enable are TS placeholders; is_enabled absent
- [ ] gc_get_stats / gc_target_frame_time

---

## Other (Async, Web, Steam, Xbox, IAP)

These categories are mostly irrelevant for offline game lifting but listed for completeness:

### Asynchronous Functions
- [ ] Async HTTP, Dialog, Save/Load, Cloud, Push Notifications, etc.

### Web And HTML5
- [ ] clickable_* functions
- [~] url_open / browser_* — url_open is a TS placeholder
- [x] os_is_paused (web focus; TS placeholder)

### Steam
- [~] steam_* functions (achievements, leaderboards, workshop, etc.; TS placeholders exist, family not enumerated)

### Xbox Live
- [ ] xboxlive_* functions

### In App Purchases
- [ ] iap_* functions

---

## Built-in Instance Variables (GMLObject)

### Position & Movement
- [x] x, y
- [x] xstart, ystart
- [x] xprevious, yprevious
- [x] speed, direction
- [x] hspeed, vspeed
- [x] friction
- [x] gravity, gravity_direction

### Sprite & Drawing
- [x] sprite_index
- [x] image_index, image_speed
- [x] image_xscale, image_yscale
- [x] image_alpha
- [x] image_angle
- [x] image_blend
- [x] image_number
- [x] sprite_width, sprite_height
- [x] depth
- [x] visible
- [x] mask_index

### Bounding Box
- [x] bbox_left, bbox_right, bbox_top, bbox_bottom

### Object Identity
- [x] object_index
- [x] id
- [x] persistent
- [x] solid

### Alarms
- [x] alarm[0] through alarm[11]

### Path
- [x] path_index, path_position, path_speed, path_scale, path_orientation, path_endaction (fields only, no path system)

---

## Built-in Events (GMLObject)

### Lifecycle
- [x] Create
- [x] Destroy
- [x] Room Start / Room End

### Step
- [x] Begin Step / Step / End Step

### Draw
- [x] Draw / Draw GUI
- [x] Draw Begin / Draw End / Draw GUI Begin / Draw GUI End
- [x] Pre Draw / Post Draw / Resize

### Alarms
- [x] Alarm 0-11

### Keyboard
- [x] Key Press / Keyboard / Key Release (per key code 0-255)

### Mouse
- [x] Left/Right/Middle Button (down/pressed/released)
- [x] No Button
- [x] Mouse Enter / Mouse Leave
- [x] Global Left/Right/Middle (down/pressed/released)

### User Events
- [x] User 0-15

### View
- [x] Outside View 0-7 / Boundary View 0-7

### Other
- [x] Collision events (per object type)
- [~] event_perform — TS placeholder dispatches only user (10) and alarm (7) event types
- [x] event_user (TS placeholder)
- [~] event_inherited — throws "not yet implemented" (runtime.ts; comment says it should become a super call at compile time)

---

## Platform Abstraction Layer (TypeScript runtime)

This section describes the browser platform layer used by the TypeScript backend's runtime
(`runtime/gamemaker/ts/shared/platform/`). Other planned backends will have their own platform layers.

### Graphics
- [x] Canvas 2D initialization (GraphicsContext)
- [x] Canvas resize
- [x] OffscreenCanvas support (font tinting)

### Images
- [x] Async image loading (texture sheets)

### Input
- [x] Mouse position tracking (DOM → GML coordinates)
- [x] Mouse button mapping (DOM button → GML mb_left/mb_right/mb_middle)
- [x] Keyboard input routing

### Timing
- [x] Frame scheduling (`requestFrame` → `requestAnimationFrame`, `shared/platform/timing.ts`)
- [x] Frame cancellation

### Audio
- [x] Platform module (`shared/platform/audio.ts`)

### Persistence
- [x] INI storage goes through `shared/platform/persistence.ts` (`storePersistence` / `fetchPersistence`, used by `gamemaker/storage.ts`)

### System
- [x] Clipboard write (`writeClipboard`, `shared/platform/system.ts`)

### Not Yet Abstracted
- [ ] Networking
- [ ] Dialog/Modal
