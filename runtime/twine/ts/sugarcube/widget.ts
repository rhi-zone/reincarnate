// HANDWRITTEN: This file is a temporary implementation placeholder. All exports
// will be replaced by code generated from IR bodies once implemented. Do not
// add new functionality here — implement it in the appropriate runtime_bodies.rs
// (or equivalent source-engine registration file) instead.

/** SugarCube widget invocation.
 *
 * Not implemented: 2.36 runs a widget with `_args` (carrying `raw`/`full`) and
 * `$args` set and shadowed, restores the caller's `_args`/`$args`/`_contents`
 * afterwards, and reports errors from the widget body through the macro.
 * The previous implementation set `_args` and never restored it.
 */

// HANDWRITTEN
export class SCWidget {
  call(name: string, ..._args: unknown[]): never {
    throw new Error(`SugarCube widget invocation <<${name}>> is not implemented by the runtime`);
  }
}
