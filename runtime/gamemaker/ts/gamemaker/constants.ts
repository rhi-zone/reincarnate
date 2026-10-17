// HANDWRITTEN: This file is a temporary implementation placeholder. All exports
// will be replaced by code generated from IR bodies once implemented. Do not
// add new functionality here — implement it in the appropriate runtime_bodies.rs
// (or equivalent source-engine registration file) instead.

/** Shared constants used across runtime modules. */

/**
 * Builtin variables the GameMaker manual states are single precision floating point
 * values. A write through a computed name (`variable_instance_set`, `variable_global_set`)
 * would store the double the program computed instead of its float32 rounding, and the
 * runtime has no float32 rounding, so such a write is refused. Mirrors the translator's
 * `SINGLE_PRECISION_BUILTINS` (crates/frontends/reincarnate-frontend-gamemaker/src/translate/variable_access.rs),
 * which refuses the writes whose name is a constant.
 */
// HANDWRITTEN
export const SINGLE_PRECISION_BUILTINS: ReadonlySet<string> = new Set([
  "x", "y", "xprevious", "yprevious", "xstart", "ystart",
  "speed", "hspeed", "vspeed", "direction", "friction", "gravity", "gravity_direction",
  "depth", "image_index", "image_number", "image_speed", "image_xscale", "image_yscale",
  "timeline_position", "timeline_speed", "score", "lives", "health",
  "phy_com_x", "phy_com_y", "phy_linear_velocity_x", "phy_linear_velocity_y",
  "phy_angular_velocity", "phy_mass", "phy_inertia", "phy_position_x", "phy_position_y",
  "phy_position_xprevious", "phy_position_yprevious", "phy_speed", "phy_speed_x", "phy_speed_y",
  "phy_rotation", "phy_linear_damping", "phy_angular_damping", "phy_collision_x", "phy_collision_y",
  "phy_col_normal_y",
]);

/** Sentinel no-op function used for event stubs. */
// HANDWRITTEN
export const noop = function () {};
