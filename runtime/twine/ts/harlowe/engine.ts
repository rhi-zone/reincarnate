// HANDWRITTEN: This file is a temporary implementation placeholder. All exports
// will be replaced by code generated from IR bodies once implemented. Do not
// add new functionality here — implement it in the appropriate runtime_bodies.rs
// (or equivalent source-engine registration file) instead.

/** Harlowe engine — changers, data operations, runtime helpers.
 *
 * `runtime.harlowe.json` says which function of the compiled passages each
 * method implements. Anything that differs from Harlowe 3.3.5
 * throws; the frontend refuses the macros that would reach it.
 */

import type { Changer } from "./context";
import type { HarloweRuntime } from "./runtime";

// HANDWRITTEN
export class HarloweEngine {
  private rt: HarloweRuntime;

  constructor(rt: HarloweRuntime) {
    this.rt = rt;
  }

  // --- Changers ---

  /** Create a changer value from a macro name and arguments. */
  create_changer(name: string, ...args: unknown[]): Changer {
    return { name, args };
  }

  // --- Addition ---

  /** Harlowe `+` operator — concatenates arrays/maps/sets, adds numbers and concatenates
   *  strings. Harlowe also composes two changers into one changer; the runtime has no composed
   *  changer value (an array of changers would be indistinguishable from an array), so that is
   *  an error here, as is any other operand pair. */
  plus(a: unknown, b: unknown): unknown {
    if (Array.isArray(a) && Array.isArray(b)) return [...a, ...b];
    if (a instanceof Map && b instanceof Map) return new Map([...a, ...b]);
    if (a instanceof Set && b instanceof Set) {
      for (const v of [...a, ...b]) requirePrimitive("dataset +", v);
      return new Set([...a, ...b]);
    }
    if (typeof a === "number" && typeof b === "number") return a + b;
    if (typeof a === "string" && typeof b === "string") return a + b;
    throw new Error(`[harlowe] cannot add ${describe(a)} and ${describe(b)}`);
  }

  /** Harlowe `-` operator — removes elements from arrays or subtracts numbers;
   *  any other operand pair is an error. */
  minus(a: unknown, b: unknown): unknown {
    if (Array.isArray(a) && Array.isArray(b)) {
      for (const v of b) requirePrimitive("array -", v);
      const remove = new Set(b);
      return (a as unknown[]).filter((x) => !remove.has(x));
    }
    if (typeof a === "number" && typeof b === "number") return a - b;
    throw new Error(`[harlowe] cannot subtract ${describe(b)} from ${describe(a)}`);
  }

  // --- Collection operations ---

  /** `contains` operator: checks if a collection contains a value. */
  contains(collection: unknown, value: unknown): boolean {
    return contains(collection, value);
  }

  /** `is in` operator: checks if a value is in a collection. */
  is_in(value: unknown, collection: unknown): boolean {
    return contains(collection, value);
  }

  // --- Value macros ---

  /** `(random: a, [b])` for integers: between them, or between 0 and `a` if `b` is absent or 0. */
  random(a: number, b: number): number {
    if (!Number.isInteger(a) || !Number.isInteger(b)) {
      throw new Error("[harlowe] (random:) requires integer arguments");
    }
    const [from, to] = b ? [Math.min(a, b), Math.max(a, b)] : [0, a];
    return ~~(Math.random() * (to + 1 - from)) + from;
  }

  /** `(either: ...values)` — pick one at random. */
  either<T>(...args: T[]): T {
    if (args.length === 0) {
      throw new Error("[harlowe] (either:) requires at least one value");
    }
    return args[Math.floor(Math.random() * args.length)]!;
  }

  /** `(str: value)` / `(string: value)` — strings, numbers, booleans and arrays only. */
  str(...args: unknown[]): string {
    return args.map((a) => {
      if (typeof a === "string" || typeof a === "number" || typeof a === "boolean" || Array.isArray(a)) {
        return String(a);
      }
      throw new Error(`[harlowe] (str:) cannot convert ${describe(a)} to a string`);
    }).join("");
  }

  /** `(num: value)` / `(number: value)` — takes a string. */
  num(value: string): number {
    const n = +value;
    if (Number.isNaN(n)) {
      throw new Error(`[harlowe] (num:) cannot convert ${JSON.stringify(value)} to a number`);
    }
    return n;
  }

  /** `(a: ...values)` / `(array: ...values)` */
  array<T>(...args: T[]): T[] {
    return [...args];
  }

  /** `(dm: key, value, ...)` / `(datamap: key, value, ...)` */
  datamap<V>(...args: (string | number | V)[]): Map<string | number, V> {
    if (args.length % 2 !== 0) {
      throw new Error(`[harlowe] (datamap:) requires name/value pairs, got ${args.length} argument(s)`);
    }
    const m = new Map<string | number, V>();
    for (let i = 0; i < args.length; i += 2) {
      const name = args[i];
      if (typeof name !== "string" && typeof name !== "number") {
        throw new Error(`[harlowe] (datamap:) data names must be strings or numbers, not ${describe(name)}`);
      }
      // Harlowe also rejects a number and a string that spell the same name.
      const alt = typeof name === "string" ? +name : String(name);
      if (m.has(name) || (!Number.isNaN(alt) && m.has(alt))) {
        throw new Error(`[harlowe] (datamap:) the data name ${describe(name)} is used twice`);
      }
      m.set(name, args[i + 1] as V);
    }
    return m;
  }

  /** `(ds: ...values)` / `(dataset: ...values)` */
  dataset(...args: unknown[]): Set<unknown> {
    for (const v of args) requirePrimitive("(dataset:)", v);
    return new Set(args);
  }

  // --- Property access ---

  /** `$var's property` or `(nth: n) of $arr` */
  get_property(obj: unknown, prop: unknown): unknown {
    return get_property(obj, prop);
  }

  /** `$var's property to value` */
  set_property(obj: unknown, prop: unknown, value: unknown): void {
    set_property(obj, prop, value);
  }

  // --- Math ---

  // The number macros whose result may not be a number.

  sqrt(n: number): number { return notNaN("sqrt", Math.sqrt(n)); }
  log(n: number): number { return notNaN("log", Math.log(n)); }
  log10(n: number): number { return notNaN("log10", Math.log10(n)); }
  log2(n: number): number { return notNaN("log2", Math.log2(n)); }
  pow(base: number, exponent: number): number { return notNaN("pow", Math.pow(base, exponent)); }

  // --- Navigation macros ---

  /** `(open-url:)` — open a URL in a new window. */
  open_url(url: string): void {
    window.open(url, "");
  }
}

// --- Pure utility functions (no state) ---

function describe(v: unknown): string {
  return typeof v === "object" && v !== null ? v.constructor.name : JSON.stringify(v) ?? String(v);
}

/** Harlowe compares collection elements structurally (`is`); the runtime compares by identity,
 *  which only agrees for primitive values. */
function requirePrimitive(op: string, v: unknown): void {
  if ((typeof v === "object" && v !== null) || typeof v === "function") {
    throw new Error(`[harlowe] ${op} of ${describe(v)} needs Harlowe's structural comparison, which is not implemented`);
  }
}

/** `(sqrt:)`, `(log:)`, `(log10:)`, `(log2:)` and `(pow:)` raise an error for a result that is not a number. */
function notNaN(macro: string, n: number): number {
  if (Number.isNaN(n)) {
    throw new Error(`[harlowe] (${macro}:) this mathematical expression doesn't compute`);
  }
  return n;
}

/** `contains` operator: strings contain strings; arrays, datasets and datamaps (by name) contain primitives. */
function contains(collection: unknown, value: unknown): boolean {
  if (typeof collection === "string") {
    if (typeof value !== "string") {
      throw new Error(`[harlowe] a string can only contain strings, not ${describe(value)}`);
    }
    return collection.includes(value);
  }
  if (Array.isArray(collection)) {
    requirePrimitive("`contains`", value);
    return (collection as unknown[]).includes(value);
  }
  if (collection instanceof Set || collection instanceof Map) {
    requirePrimitive("`contains`", value);
    return collection.has(value);
  }
  throw new Error(`[harlowe] \`contains\` cannot be applied to ${describe(collection)}`);
}

/** Resolve a numeric ordinal (positive = 1-based, negative = from-end) to a 0-based index. */
function resolve_index(n: number, len: number): number {
  const i = n > 0 ? n - 1 : len + n;
  if (!Number.isInteger(n) || n === 0 || i < 0 || i >= len) {
    throw new Error(`[harlowe] position ${n} is outside a sequence of length ${len}`);
  }
  return i;
}

/** `$var's property` or `(nth: n) of $arr` */
function get_property(obj: unknown, prop: unknown): unknown {
  if (obj instanceof Map) {
    if (!obj.has(prop)) throw new Error(`[harlowe] the datamap has no entry named ${describe(prop)}`);
    return obj.get(prop);
  }
  if (Array.isArray(obj) || typeof obj === "string") {
    const chars: unknown[] = Array.isArray(obj) ? obj : Array.from(obj);
    if (typeof prop === "number") {
      // positive = 1-based forward, negative = from end (-1 = last, -2 = 2ndlast)
      return chars[resolve_index(prop, chars.length)];
    }
    if (prop === "length") return chars.length;
    throw new Error(`[harlowe] cannot read property ${describe(prop)} of a sequence`);
  }
  if (typeof obj === "object" && obj !== null) {
    if (!((prop as string) in obj)) throw new Error(`[harlowe] no property ${describe(prop)}`);
    return (obj as Record<string, unknown>)[prop as string];
  }
  throw new Error(`[harlowe] cannot read property ${describe(prop)} of ${describe(obj)}`);
}

/** `$var's property to value` — datamap entries (string names) and array positions. */
function set_property(obj: unknown, prop: unknown, value: unknown): void {
  if (obj instanceof Map) {
    if (typeof prop !== "string") {
      throw new Error(`[harlowe] a datamap can only have string data names, not ${describe(prop)}`);
    }
    obj.set(prop, value);
  } else if (Array.isArray(obj)) {
    if (typeof prop !== "number") {
      throw new Error(`[harlowe] an array can only have position keys, not ${describe(prop)}`);
    }
    (obj as unknown[])[resolve_index(prop, obj.length)] = value;
  } else {
    throw new Error(`[harlowe] cannot set property ${describe(prop)} of ${describe(obj)}`);
  }
}
