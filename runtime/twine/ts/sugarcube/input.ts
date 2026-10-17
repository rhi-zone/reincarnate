// HANDWRITTEN: This file is a temporary implementation placeholder. All exports
// will be replaced by code generated from IR bodies once implemented. Do not
// add new functionality here — implement it in the appropriate runtime_bodies.rs
// (or equivalent source-engine registration file) instead.

/** SugarCube input macros.
 *
 * None are implemented. The previous implementations diverged from 2.36.1:
 * `<<textbox>>`/`<<textarea>>`/`<<numberbox>>` require an explicit default
 * (never reading the variable's current value), bind on `change` and Enter
 * rather than `input`, write through `State.setVar` and carry `id`, `name`,
 * `tabindex` and `macro-*` class attributes; `<<checkbox>>`/`<<radiobutton>>`
 * only check from the variable when `autocheck` is given;
 * `<<cycle>>`/`<<listbox>>` take `<<option>>`/`<<optionsfrom>>` payload tags,
 * not positional items. `<<button>>` is lowered as a link block.
 * The translator refuses all of these macros.
 */

import type { SugarCubeRuntime } from "./runtime";

// HANDWRITTEN
export class SCInput {
  constructor(_rt: SugarCubeRuntime) {}
}
