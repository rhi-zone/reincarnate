// HANDWRITTEN: This file is a temporary implementation placeholder. All exports
// will be replaced by code generated from IR bodies once implemented. Do not
// add new functionality here — implement it in the appropriate runtime_bodies.rs
// (or equivalent source-engine registration file) instead.

/** Harlowe engine — changers, data operations, runtime helpers.
 *
 * Implements the Harlowe.Engine system call methods dispatched from
 * the compiled passage code. Anything that differs from Harlowe 3.3.5
 * throws; the frontend refuses the macros that would reach it.
 */

import type { Changer } from "./context";
import type { HarloweRuntime } from "./runtime";

/** Passage info object returned by `(passage:)`. */
// HANDWRITTEN
export interface PassageInfo {
  name: string;
  source: string;
  tags: string[];
}

// HANDWRITTEN
export class HarloweEngine {
  private rt: HarloweRuntime;
  /** Map from passage name to its raw source text, for `(passage:)'s source`. */
  passageSources: Map<string, string> = new Map();

  constructor(rt: HarloweRuntime) {
    this.rt = rt;
  }

  /** Passage info whose `source` throws when read for a passage with no recorded source
   *  (sources are only emitted when the compile mode asks for them). */
  private passageInfo(name: string, tags: string[]): PassageInfo {
    const sourceOf = (n: string) => this.sourceOf(n);
    return {
      name,
      get source() { return sourceOf(name); },
      tags,
    };
  }

  /** Raw source of a passage; a passage with no recorded source is an error. */
  private sourceOf(name: string): string {
    const src = this.passageSources.get(name);
    if (src === undefined) {
      throw new Error(`[harlowe] no source recorded for passage "${name}"`);
    }
    return src;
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

  // --- Boolean/logic ---

  /** Harlowe `not` operator — only defined for booleans. */
  not(val: unknown): boolean {
    if (typeof val !== "boolean") {
      throw new Error(`[harlowe] \`not\` can only be used on booleans, not ${describe(val)}`);
    }
    return !val;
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

  /** `(random: min, max)` — only the two-integer form with `min <= max` is implemented
   *  (Harlowe also accepts one argument, and swapped bounds). */
  random(...args: unknown[]): number {
    if (args.length !== 2) {
      throw new Error(`[harlowe] (random:) is only implemented for two integer arguments, got ${args.length} argument(s)`);
    }
    const [min, max] = args;
    if (!Number.isInteger(min) || !Number.isInteger(max)) {
      throw new Error("[harlowe] (random:) requires two integer arguments");
    }
    const lo = min as number, hi = max as number;
    if (lo > hi) {
      throw new Error(`[harlowe] (random:) minimum ${lo} is greater than maximum ${hi}`);
    }
    return Math.floor(Math.random() * (hi - lo + 1)) + lo;
  }

  /** `(either: ...values)` — pick one at random. */
  either(...args: unknown[]): unknown {
    if (args.length === 0) {
      throw new Error("[harlowe] (either:) requires at least one value");
    }
    return args[Math.floor(Math.random() * args.length)];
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
  num(value: unknown): number {
    const n = +requireString("num", value);
    if (Number.isNaN(n)) {
      throw new Error(`[harlowe] (num:) cannot convert ${JSON.stringify(value)} to a number`);
    }
    return n;
  }

  /** `(a: ...values)` / `(array: ...values)` */
  array(...args: unknown[]): unknown[] {
    return [...args];
  }

  /** `(dm: key, value, ...)` / `(datamap: key, value, ...)` */
  datamap(...args: unknown[]): Map<unknown, unknown> {
    if (args.length % 2 !== 0) {
      throw new Error(`[harlowe] (datamap:) requires name/value pairs, got ${args.length} argument(s)`);
    }
    const m = new Map<unknown, unknown>();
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
      m.set(name, args[i + 1]);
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

  /** Require every argument to be a number (and exactly `count` of them, or at least one if `count` is undefined). */
  private numberArgs(name: string, args: unknown[], count: number | undefined): number[] {
    if (count === undefined ? args.length === 0 : args.length !== count) {
      throw new Error(`[harlowe] (${name}:) got ${args.length} argument(s)`);
    }
    for (const a of args) {
      if (typeof a !== "number" || Number.isNaN(a)) {
        throw new Error(`[harlowe] (${name}:) requires number arguments, got ${JSON.stringify(a)}`);
      }
    }
    return args as number[];
  }

  /** Math functions dispatched by name. */
  math(name: string, ...args: unknown[]): number {
    const arity: Record<string, number> = {
      round: 1, floor: 1, ceil: 1, abs: 1, sqrt: 1, sin: 1, cos: 1, tan: 1, log: 1,
      log10: 1, log2: 1, sign: 1, trunc: 1, exp: 1, pow: 2,
    };
    const nums = name === "min" || name === "max"
      ? this.numberArgs(name, args, undefined)
      : this.numberArgs(name, args, arity[name]);
    switch (name) {
      case "round": return Math.round(nums[0]!);
      case "floor": return Math.floor(nums[0]!);
      case "ceil": return Math.ceil(nums[0]!);
      case "abs": return Math.abs(nums[0]!);
      case "min": return Math.min(...nums);
      case "max": return Math.max(...nums);
      case "sqrt": return notNaN(name, Math.sqrt(nums[0]!));
      case "sin": return Math.sin(nums[0]!);
      case "cos": return Math.cos(nums[0]!);
      case "tan": return Math.tan(nums[0]!);
      case "log": return notNaN(name, Math.log(nums[0]!));
      case "log10": return notNaN(name, Math.log10(nums[0]!));
      case "log2": return notNaN(name, Math.log2(nums[0]!));
      case "pow": return notNaN(name, Math.pow(nums[0]!, nums[1]!));
      case "sign": return Math.sign(nums[0]!);
      case "trunc": return Math.trunc(nums[0]!);
      case "exp": return Math.exp(nums[0]!);
      default:
        throw new Error(`[harlowe] unknown math function: ${name}`);
    }
  }

  /** Generic value macro dispatcher, keyed by the frontend's normalised macro names. */
  value_macro(name: string, ...args: unknown[]): unknown {
    switch (name) {
      // Primitive constructors
      case "str": case "string": return this.str(...args);
      case "num": case "number": return this.num(args[0]);
      case "random": return this.random(...args);
      case "either": return this.either(...args);
      case "a": case "array": return this.array(...args);
      case "dm": case "datamap": return this.datamap(...args);
      case "ds": case "dataset": return this.dataset(...args);
      // Math — delegate to math() dispatcher
      case "round": case "floor": case "ceil": case "abs":
      case "min": case "max": case "sqrt": case "sin": case "cos":
      case "tan": case "log": case "log10": case "log2": case "pow":
      case "sign": case "trunc": case "exp":
        return this.math(name, ...args);
      // Passage queries
      case "passage":
        if (args.length > 1 || (args.length === 1 && typeof args[0] !== "string")) {
          throw new Error("[harlowe] (passage:) takes an optional passage name");
        }
        return this.current_passage(args[0] as string | undefined);
      default:
        throw new Error(`[harlowe] unknown value macro: ${name}`);
    }
  }

  /** `(passage:)` — returns the current (or named) passage info. */
  current_passage(name?: string): PassageInfo {
    const title = name ?? this.rt.Navigation.current();
    if (!this.rt.Navigation.passages.has(title)) {
      throw new Error(`[harlowe] (passage:) there is no passage named "${title}"`);
    }
    const tags = this.rt.Navigation.passageTags.get(title);
    if (tags === undefined) {
      throw new Error(`[harlowe] (passage:) no tags recorded for passage "${title}"`);
    }
    return this.passageInfo(title, tags);
  }

  // --- Navigation macros ---

  /** `(open-url:)` — open a URL in a new window. */
  open_url(url: unknown): void {
    window.open(requireString("open-url", url), "");
  }
}

// --- Pure utility functions (no state) ---

function describe(v: unknown): string {
  return typeof v === "object" && v !== null ? v.constructor.name : JSON.stringify(v) ?? String(v);
}

function requireString(macro: string, v: unknown): string {
  if (typeof v !== "string") {
    throw new Error(`[harlowe] (${macro}:) requires a string, got ${describe(v)}`);
  }
  return v;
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
