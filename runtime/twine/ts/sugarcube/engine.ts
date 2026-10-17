// HANDWRITTEN: This file is a temporary implementation placeholder. All exports
// will be replaced by code generated from IR bodies once implemented. Do not
// add new functionality here — implement it in the appropriate runtime_bodies.rs
// (or equivalent source-engine registration file) instead.

/** SugarCube engine operations.
 *
 * Contains runtime helpers for JS constructs that can't be expressed as
 * direct rewrites (ushr, instanceof, clone, etc.) plus iterator
 * protocol and control flow helpers.
 *
 * Methods like `new`, `typeof`, `delete`, `in`, `pow`, `def`, `ndef`,
 * `is_nullish`, and `to_string` are rewritten to native JS constructs by
 * the backend rewrite pass — they never reach this module at runtime.
 *
 * Pure functions (clone, iterate, ushr, etc.) are standalone exports.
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

  /** Throw an error message wrapped in an Error object. */
  error(message: string): never {
    throw new Error(message);
  }

  /** Throw an arbitrary value (JS `throw expr` statement lowering). */
  throw(value: unknown): never {
    throw value;
  }

  /** Break out of a loop (<<break>>). */
  break(): never {
    throw BREAK_SENTINEL;
  }

  /** Continue to next iteration (<<continue>>). */
  continue(): never {
    throw CONTINUE_SENTINEL;
  }

  /** Check if an error is a break sentinel. */
  isBreak(e: unknown): boolean {
    return e === BREAK_SENTINEL;
  }

  /** Check if an error is a continue sentinel. */
  isContinue(e: unknown): boolean {
    return e === CONTINUE_SENTINEL;
  }
}

// --- Pure function exports (no mutable state) ---

/** Sentinel for <<break>>. */
const BREAK_SENTINEL = Symbol("break");

/** Sentinel for <<continue>>. */
const CONTINUE_SENTINEL = Symbol("continue");

/** Deep clone a value (SugarCube's clone() function). */
// HANDWRITTEN
export function clone<T>(value: T): T {
  if (value === null || value === undefined) return value;
  if (typeof value !== "object") return value;

  if (value instanceof String || value instanceof Number || value instanceof Boolean) {
    throw new Error("clone: primitive wrapper objects are not implemented by the runtime");
  }
  if (typeof (value as Record<string, unknown>)["clone"] === "function") {
    return (value as { clone(deep: boolean): unknown }).clone(true) as unknown as T;
  }

  if (value instanceof Array) {
    const copy: unknown[] = new Array(value.length);
    for (const key of Object.keys(value)) {
      (copy as Record<string, unknown>)[key] = clone((value as Record<string, unknown>)[key]);
    }
    return copy as unknown as T;
  }

  if ((value as { nodeType?: unknown }).nodeType) {
    throw new Error("clone: DOM nodes are not implemented by the runtime");
  }

  if (value instanceof Date) return new Date(value.getTime()) as unknown as T;
  if (value instanceof Map) {
    const copy = new Map<unknown, unknown>();
    value.forEach((val, key) => copy.set(key, clone(val)));
    return copy as unknown as T;
  }
  if (value instanceof RegExp) return new RegExp(value) as unknown as T;
  if (value instanceof Set) {
    const copy = new Set<unknown>();
    value.forEach((val) => copy.add(clone(val)));
    return copy as unknown as T;
  }

  const copy = Object.create(Object.getPrototypeOf(value)) as Record<string, unknown>;
  for (const key of Object.keys(value)) {
    copy[key] = clone((value as Record<string, unknown>)[key]);
  }
  return copy as unknown as T;
}

/** Create an iterator over a collection (for <<for _v range collection>>). */
// HANDWRITTEN
export function iterate(collection: unknown): { entries: [unknown, unknown][]; index: number } {
  const entries: [unknown, unknown][] = [];
  if (Array.isArray(collection)) {
    for (let i = 0; i < collection.length; i++) {
      entries.push([i, collection[i]]);
    }
  } else if (Object.prototype.toString.call(collection) === "[object Object]") {
    for (const key of Object.keys(collection as object)) {
      entries.push([key, (collection as Record<string, unknown>)[key]]);
    }
  } else {
    throw new Error(`iterate: unsupported range expression type: ${Object.prototype.toString.call(collection)}`);
  }
  return { entries, index: 0 };
}

/** Check if an iterator has more elements. */
// HANDWRITTEN
export function iterator_has_next(iter: { entries: [unknown, unknown][]; index: number }): boolean {
  return iter.index < iter.entries.length;
}

/** Get the next value from an iterator. */
// HANDWRITTEN
export function iterator_next_value(iter: { entries: [unknown, unknown][]; index: number }): unknown {
  const entry = iter.entries[iter.index];
  if (!entry) throw new Error("iterator_next_value: iterator is exhausted");
  iter.index++;
  return entry[1];
}

/** Get the next key from an iterator. */
// HANDWRITTEN
export function iterator_next_key(iter: { entries: [unknown, unknown][]; index: number }): unknown {
  const entry = iter.entries[iter.index - 1];
  if (!entry) throw new Error("iterator_next_key: no current entry");
  return entry[0];
}

/** Unsigned right shift (>>>). */
// HANDWRITTEN
export function ushr(a: unknown, b: unknown): number {
  return (a as number) >>> (b as number);
}

/** instanceof check. */
// HANDWRITTEN
export function instanceof_(value: unknown, type_: unknown): boolean {
  return value instanceof (type_ as new (...args: unknown[]) => unknown);
}
// HANDWRITTEN
export { instanceof_ as instanceof };
