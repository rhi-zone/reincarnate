// HANDWRITTEN: This file is a temporary implementation placeholder. All exports
// will be replaced by code generated from IR bodies once implemented. Do not
// add new functionality here — implement it in the appropriate runtime_bodies.rs
// (or equivalent source-engine registration file) instead.

/** SugarCube engine operations.
 *
 * Methods like `new`, `typeof`, `delete`, `in`, `pow`, `def`, `ndef`,
 * `is_nullish`, and `to_string` are rewritten to native JS constructs by
 * the backend rewrite pass — they never reach this module at runtime.
 *
 * The SugarCube script-visible globals (`State`, `Config`, `Setting`,
 * `Engine`, `Save`, ...) are not installed: the previous installer was never
 * called and its objects diverged from 2.36.1.
 */

const RESOLVABLE_GLOBALS: ReadonlySet<string> = new Set([
  "Math", "Number", "String", "Array", "Object", "JSON", "Date", "RegExp",
  "isNaN", "isFinite", "parseInt", "parseFloat",
  "visited",
]);

// HANDWRITTEN
export class SCEngine {
  /** Resolve a bare name to one of the globals the typed overloads declare. */
  resolve(name: "Math"): Math;
  resolve(name: "Number"): NumberConstructor;
  resolve(name: "String"): StringConstructor;
  resolve(name: "Array"): ArrayConstructor;
  resolve(name: "Object"): ObjectConstructor;
  resolve(name: "JSON"): JSON;
  resolve(name: "Date"): DateConstructor;
  resolve(name: "RegExp"): RegExpConstructor;
  resolve(name: "isNaN"): typeof globalThis.isNaN;
  resolve(name: "isFinite"): typeof globalThis.isFinite;
  resolve(name: "parseInt"): typeof globalThis.parseInt;
  resolve(name: "parseFloat"): typeof globalThis.parseFloat;
  resolve(name: "visited"): (...passages: string[]) => number;
  resolve(name: string): never;
  resolve(name: string): unknown {
    if (!RESOLVABLE_GLOBALS.has(name)) {
      throw new Error(`Engine.resolve: "${name}" is not a global the runtime declares`);
    }
    const value = (globalThis as typeof globalThis & Record<string, unknown>)[name];
    if (value === undefined) {
      throw new Error(`Engine.resolve: global "${name}" is declared but the runtime does not define it`);
    }
    return value;
  }

  /** Throw an arbitrary value (JS `throw expr` statement lowering). */
  throw(value: unknown): never {
    throw value;
  }
}
