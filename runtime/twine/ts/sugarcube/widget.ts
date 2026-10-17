// HANDWRITTEN: This file is a temporary implementation placeholder. All exports
// will be replaced by code generated from IR bodies once implemented. Do not
// add new functionality here — implement it in the appropriate runtime_bodies.rs
// (or equivalent source-engine registration file) instead.

/** SugarCube widget invocation.
 *
 * Widget functions are emitted as `widget_<name>` and registered in the
 * passage registry alongside regular passages. The <<widget>> macro
 * invocation calls Widget.call(name, ...args), which looks up the
 * function and invokes it. Content blocks (`_contents`) are not implemented.
 */

import type { SugarCubeRuntime } from "./runtime";

// HANDWRITTEN
export class SCWidget {
  private rt: SugarCubeRuntime;

  constructor(rt: SugarCubeRuntime) {
    this.rt = rt;
  }

  /** Invoke a widget by name. */
  call(name: string, ...args: any[]): void {
    this.rt.State.set("_args", args);

    const widgetFn = this.rt.Navigation.getPassage(name);
    if (widgetFn) {
      widgetFn(this.rt);
      return;
    }

    const macroDef = this.rt.Macro.get(name);
    if (macroDef) {
      this.rt.Macro.invokeMacro(macroDef, name, args);
      return;
    }

    throw new Error(`[widget] widget not found: "${name}"`);
  }
}
