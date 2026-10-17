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

import { type Changer, HarloweContext } from "./context";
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
  /** Map from passage name to its storylet condition function. */
  storyletConditions: Record<string, (rt: HarloweRuntime) => boolean> = {};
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

  /** Register the storylet condition map. Nothing reads it: `(open-storylets:)` is not implemented. */
  registerStoryletsConditions(conditions: Record<string, (rt: HarloweRuntime) => boolean>): void {
    this.storyletConditions = conditions;
  }

  // --- DOM helpers ---

  /** Get the document factory. */
  private doc() { return this.rt.Navigation.doc; }

  /** Get the tw-story container. */
  private story(): Element {
    const s = this.rt.Navigation.container;
    if (!s) throw new Error("[harlowe] no tw-story container");
    return s as Element;
  }

  /** Get the current tw-passage. */
  private passage(): Element {
    const p = this.story().querySelector("tw-passage");
    if (!p) throw new Error("[harlowe] no tw-passage in the story container");
    return p;
  }

  // --- Changers ---

  /** Create a changer value from a macro name and arguments. */
  create_changer(name: string, ...args: unknown[]): Changer {
    return { name, args };
  }

  // --- Changer composition ---

  /** Harlowe `+` operator — composes changers, concatenates arrays/maps/sets,
   *  adds numbers and concatenates strings; any other operand pair is an error. */
  plus(a: unknown, b: unknown): unknown {
    if (isChanger(a) && isChanger(b)) return composeChangers(a, b);
    if (Array.isArray(a) && isChanger(b)) return composeChangers(a as Changer[], b);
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

  // --- Save/load ---

  /** `(save-game: slot)` — save current game state. Returns true on success. */
  save_game(slot: unknown): boolean {
    return this.rt.State.saveSlot(requireString("save-game", slot));
  }

  /** `(load-game: slot)` — load game state and navigate to saved passage. */
  load_game(slot: unknown): void {
    const name = requireString("load-game", slot);
    const title = this.rt.State.loadSlot(name);
    if (!title) {
      throw new Error(`[harlowe] (load-game:) slot "${name}" holds no saved game`);
    }
    this.rt.Navigation.goto(title);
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

  // --- Iteration ---

  /** `(for: each _item, ...array)[hook]` — iterate over items, calling `cb(h, item)` for each.
   *  The context `h` is passed through so the callback can emit content. */
  for_each(iterable: unknown, cb: (h: HarloweContext, item: unknown) => void, h: HarloweContext): void {
    if (!Array.isArray(iterable)) {
      throw new Error(`[harlowe] (for:) cannot iterate over ${describe(iterable)}`);
    }
    for (const item of iterable) {
      cb(h, item);
    }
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

  /** Collection operations dispatched by `Collections` key. */
  collection_op(name: string, ...args: unknown[]): unknown {
    if (!Object.prototype.hasOwnProperty.call(Collections, name)) {
      throw new Error(`[harlowe] unknown collection op: ${name}`);
    }
    const fn = (Collections as unknown as Record<string, (...a: unknown[]) => unknown>)[name]!;
    return fn(...args);
  }

  /** String operations dispatched by name. Delegates to the `StringOps` namespace. */
  str_op(name: string, ...args: unknown[]): unknown {
    const key = name === "replaced" ? "strReplaced" : name;
    if (!Object.prototype.hasOwnProperty.call(StringOps, key)) {
      throw new Error(`[harlowe] unknown str_op: ${name}`);
    }
    const fn = (StringOps as unknown as Record<string, (...a: unknown[]) => unknown>)[key]!;
    return fn(...args);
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
      // String ops — delegate to str_op()
      case "trimmed": case "words": case "replaced":
        return this.str_op(name, ...args);
      // Collection ops — delegate to collection_op()
      case "sorted": case "reversed": case "shuffled": case "range": case "folded":
      case "interlaced": case "repeated": case "joined": case "subarray": case "substring":
      case "lowercase": case "uppercase": case "unique": case "find":
        return this.collection_op(name, ...args);
      // Passage queries
      case "passage":
        if (args.length > 1 || (args.length === 1 && typeof args[0] !== "string")) {
          throw new Error("[harlowe] (passage:) takes an optional passage name");
        }
        return this.current_passage(args[0] as string | undefined);
      // Meta queries
      case "visited":
        return this.rt.State.hasVisited(requireString("visited", args[0]));
      case "history":
        if (args.length > 0) throw new Error("[harlowe] (history:) with a lambda is not implemented");
        return this.meta("history");
      case "monthday":
        if (args.length > 0) throw new Error("[harlowe] (monthday:) takes no values");
        return new Date().getDate();
      case "cond": {
        // `(cond: bool1, val1, bool2, val2, ..., finalVal)` — Harlowe requires pairs plus one final value.
        if (args.length < 3 || args.length % 2 === 0) {
          throw new Error("[harlowe] (cond:) must be given one or more pairs of booleans and values, as well as one final value.");
        }
        for (let i = 0; i + 1 < args.length; i += 2) {
          if (typeof args[i] !== "boolean") {
            throw new Error(`[harlowe] (cond:) conditions must be booleans, got ${describe(args[i])}`);
          }
          if (args[i]) return args[i + 1];
        }
        return args[args.length - 1];
      }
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

  // --- Meta queries ---

  /** `(history:)` */
  meta(name: string): unknown {
    if (name !== "history") {
      throw new Error(`[harlowe] unknown meta query: ${name}`);
    }
    return this.rt.State.historyTitles();
  }

  // --- DOM macros ---

  /** `(replace:)`, `(append:)`, `(prepend:)` — `?hook` target and an attached hook. */
  dom_macro(method: string, ...args: unknown[]): void {
    if (args.length !== 2 || typeof args[1] !== "function") {
      throw new Error(`[harlowe] (${method}:) requires a target and a hook`);
    }
    const selector = requireString(method, args[0]);
    const callback = args[1] as (h: HarloweContext) => void;

    const container = this.story();
    const doc = this.doc();

    switch (method) {
      case "replace": {
        container.querySelectorAll(selector).forEach(el => {
          el.innerHTML = "";
          const h = new HarloweContext(el, this.rt, doc);
          try { callback(h); } finally { h.closeAll(); }
        });
        break;
      }
      case "append": {
        container.querySelectorAll(selector).forEach(el => {
          const h = new HarloweContext(el, this.rt, doc);
          try { callback(h); } finally { h.closeAll(); }
        });
        break;
      }
      case "prepend": {
        container.querySelectorAll(selector).forEach(el => {
          const frag = doc.createDocumentFragment();
          const h = new HarloweContext(frag, this.rt, doc);
          try { callback(h); } finally { h.closeAll(); }
          el.insertBefore(frag, el.firstChild);
        });
        break;
      }
      default:
        throw new Error(`[harlowe] unknown DOM macro: ${method}`);
    }
  }

  // --- Click macros ---

  /** `(click-replace:)`, `(click-append:)`, `(click-prepend:)`, by normalised name. */
  click_macro(method: string, ...args: unknown[]): void {
    if (method !== "clickreplace" && method !== "clickappend" && method !== "clickprepend") {
      throw new Error(`[harlowe] unknown click macro: ${method}`);
    }
    if (args.length !== 2 || typeof args[1] !== "function") {
      throw new Error(`[harlowe] (${method}:) requires a target and a hook`);
    }
    const selector = requireString(method, args[0]);
    const callback = args[1] as (h: HarloweContext) => void;

    const container = this.story();
    const doc = this.doc();

    container.querySelectorAll(selector).forEach(el => {
      (el as HTMLElement).style.cursor = "pointer";
      el.addEventListener("click", () => {
        if (method === "clickreplace") {
          el.innerHTML = "";
          const h = new HarloweContext(el, this.rt, doc);
          try { callback(h); } finally { h.closeAll(); }
        } else if (method === "clickappend") {
          const h = new HarloweContext(el, this.rt, doc);
          try { callback(h); } finally { h.closeAll(); }
        } else {
          const frag = doc.createDocumentFragment();
          const h = new HarloweContext(frag, this.rt, doc);
          try { callback(h); } finally { h.closeAll(); }
          el.insertBefore(frag, el.firstChild);
        }
      }, { once: true });
    });
  }

  // --- State management ---

  /** `(forget-undos: n)` */
  forget_undos(n: unknown): void {
    if (typeof n !== "number" || !Number.isInteger(n)) {
      throw new Error(`[harlowe] (forget-undos:) requires an integer, got ${describe(n)}`);
    }
    this.rt.State.forgetUndos(n);
  }

  /** `(forget-visits:)` — clear visit history. */
  forget_visits(): void {
    this.rt.State.forgetVisits();
  }

  // --- Navigation macros ---

  /** `(open-url:)` — open a URL in a new window. */
  open_url(url: unknown): void {
    window.open(requireString("open-url", url), "");
  }

  // --- Interactive link macros ---

  /** `(link-rerun: text)[hook]` — link that reruns the hook on each click. */
  link_rerun(text: unknown, cb: (h: HarloweContext) => void): void {
    const doc = this.doc();
    const link = doc.createElement("tw-link");
    link.textContent = requireString("link-rerun", text);
    const output = doc.createElement("span");
    const rerun = (): void => {
      output.innerHTML = "";
      const h = new HarloweContext(output, this.rt, doc);
      try { cb(h); } finally { h.closeAll(); }
    };
    link.addEventListener("click", (e: Event) => {
      e.preventDefault();
      rerun();
    });
    const wrapper = doc.createElement("span");
    wrapper.appendChild(link);
    wrapper.appendChild(output);
    this.passage().appendChild(wrapper);
  }

  /** `(link-fullscreen:)` — link that toggles browser fullscreen. */
  link_fullscreen(enterText: string, exitText: string, blockedText?: string): void {
    if (typeof enterText !== "string" || typeof exitText !== "string") {
      throw new Error("[harlowe] (link-fullscreen:) requires two strings");
    }
    if (blockedText !== undefined) {
      throw new Error("[harlowe] (link-fullscreen:) blocked-text is not implemented");
    }
    if (!document.fullscreenEnabled) {
      throw new Error("[harlowe] (link-fullscreen:) fullscreen is not available");
    }
    const doc = this.doc();
    const link = doc.createElement("tw-link");
    link.textContent = document.fullscreenElement ? exitText : enterText;
    link.addEventListener("click", (e: Event) => {
      e.preventDefault();
      if (!document.fullscreenElement) {
        void document.documentElement.requestFullscreen();
        link.textContent = exitText;
      } else {
        void document.exitFullscreen();
        link.textContent = enterText;
      }
    });
    this.passage().appendChild(link);
  }

  // --- Timed macro ---

  /** `(after: ms)[hook]` — render the hook after a delay in milliseconds. */
  after_macro(delay: number, cb: (h: HarloweContext) => void): void {
    const container = this.passage();
    const doc = this.doc();
    if (typeof delay !== "number" || Number.isNaN(delay)) {
      throw new Error(`[harlowe] (after:) requires a number of milliseconds, got ${describe(delay)}`);
    }
    setTimeout(() => {
      const h = new HarloweContext(container, this.rt, doc);
      try { cb(h); } finally { h.closeAll(); }
    }, delay);
  }
}

// --- Pure utility functions (no state) ---

function describe(v: unknown): string {
  return typeof v === "object" && v !== null ? v.constructor.name : JSON.stringify(v) ?? String(v);
}

function requireFn(macro: string, fn: unknown): void {
  if (typeof fn !== "function") {
    throw new Error(`[harlowe] (${macro}:) requires a lambda, got ${describe(fn)}`);
  }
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

/** Check if a value is a Changer object. */
function isChanger(v: unknown): v is Changer {
  return v != null && typeof v === "object" && "name" in v && "args" in v;
}

/** Compose two changers (or changer arrays) into a changer array. */
function composeChangers(a: Changer | Changer[], b: Changer): Changer[] {
  return Array.isArray(a) ? [...a, b] : [a, b];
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

// --- Collection operations (pure) ---

// Harlowe sorts numbers and strings with a natural-sort comparator; only an all-number
// argument list is implemented.
function sorted(...items: unknown[]): number[] {
  if (!items.every((x) => typeof x === "number")) {
    throw new Error("[harlowe] (sorted:) is only implemented for numbers (Harlowe sorts strings with a natural-sort order)");
  }
  return [...(items as number[])].sort((a, b) => a - b);
}
function reversed<T>(...items: T[]): T[] {
  return [...items].reverse();
}
function shuffled<T>(...items: T[]): T[] {
  const arr = [...items];
  for (let i = arr.length - 1; i > 0; i--) {
    const j = Math.floor(Math.random() * (i + 1));
    [arr[i], arr[j]] = [arr[j]!, arr[i]!];
  }
  return arr;
}
// Harlowe swaps reversed bounds; only `start <= end` is implemented.
function range(start: unknown, end: unknown): number[] {
  if (!Number.isInteger(start) || !Number.isInteger(end)) {
    throw new Error("[harlowe] (range:) requires two whole numbers");
  }
  if ((start as number) > (end as number)) {
    throw new Error(`[harlowe] (range:) start ${start} is greater than end ${end}`);
  }
  const result: number[] = [];
  for (let i = start as number; i <= (end as number); i++) result.push(i);
  return result;
}
// Harlowe: (find: where condition, ...items) — returns ALL matching items as an array.
function find<T>(fn: (item: T) => boolean, ...items: T[]): T[] {
  requireFn("find", fn);
  return items.filter((item) => fn(item));
}
// Harlowe: (joined: sep, string1, string2, ...) — every value is a string.
function joined(sep: unknown, ...items: unknown[]): string {
  requireString("joined", sep);
  for (const item of items) requireString("joined", item);
  return items.join(sep as string);
}
// Harlowe also accepts negative positions and reversed bounds; only `1 <= start <= end` is implemented.
function requireSpan(macro: string, start: unknown, end: unknown): [number, number] {
  if (!Number.isInteger(start) || !Number.isInteger(end) || (start as number) < 1 || (end as number) < (start as number)) {
    throw new Error(`[harlowe] (${macro}:) is only implemented for positions 1 <= start <= end, got ${describe(start)} and ${describe(end)}`);
  }
  return [start as number, end as number];
}
function subarray(arr: unknown, start: unknown, end: unknown): unknown[] {
  if (!Array.isArray(arr)) throw new Error(`[harlowe] (subarray:) requires an array, got ${describe(arr)}`);
  const [from, to] = requireSpan("subarray", start, end);
  return arr.slice(from - 1, to);
}
function substring(str: unknown, start: unknown, end: unknown): string {
  const s = requireString("substring", str);
  const [from, to] = requireSpan("substring", start, end);
  return Array.from(s).slice(from - 1, to).join("");
}
function lowercase(s: unknown): string { return requireString("lowercase", s).toLowerCase(); }
function uppercase(s: unknown): string { return requireString("uppercase", s).toUpperCase(); }
function somePass<T>(fn: (item: T) => boolean, ...items: T[]): boolean {
  requireFn("some-pass", fn);
  return items.some((item) => fn(item));
}
function allPass<T>(fn: (item: T) => boolean, ...items: T[]): boolean {
  requireFn("all-pass", fn);
  return items.every((item) => fn(item));
}
function nonePass<T>(fn: (item: T) => boolean, ...items: T[]): boolean {
  requireFn("none-pass", fn);
  return !items.some((item) => fn(item));
}
// Harlowe: (interlaced: array1, array2, ...) — each argument IS an array.
// Returns elements interleaved, stopping at the shortest array.
function interlaced(...arrays: unknown[]): unknown[] {
  if (arrays.length === 0) throw new Error("[harlowe] (interlaced:) requires at least one array");
  for (const a of arrays) {
    if (!Array.isArray(a)) throw new Error(`[harlowe] (interlaced:) requires arrays, got ${describe(a)}`);
  }
  const lists = arrays as unknown[][];
  const minLen = Math.min(...lists.map((a) => a.length));
  const result: unknown[] = [];
  for (let i = 0; i < minLen; i++) {
    for (const arr of lists) {
      result.push(arr[i]);
    }
  }
  return result;
}
function repeated(n: unknown, ...values: unknown[]): unknown[] {
  if (typeof n !== "number" || !Number.isInteger(n) || n < 0) {
    throw new Error(`[harlowe] (repeated:) requires a non-negative whole number, got ${describe(n)}`);
  }
  const result: unknown[] = [];
  for (let i = 0; i < n; i++) result.push(...values);
  return result;
}
// Harlowe: (folded: via lambda, ...items) — the first item is the starting accumulator.
function folded<T>(fn: (item: T, acc: T) => T, ...items: T[]): T {
  requireFn("folded", fn);
  if (items.length === 0) throw new Error("[harlowe] (folded:) requires at least one value");
  return items.slice(1).reduce((acc: T, item: T) => fn(item, acc), items[0]!);
}

function unique(...items: unknown[]): unknown[] {
  for (const item of items) requirePrimitive("(unique:)", item);
  return [...new Set(items)];
}

// HANDWRITTEN
export const Collections = {
  sorted, reversed, shuffled, range,
  find, joined, subarray, substring, lowercase, uppercase,
  somePass, allPass, nonePass,
  interlaced, repeated, folded, unique,
} as const;

// --- String operations (pure) ---

function strReversed(s: unknown): string { return [...requireString("str-reversed", s)].reverse().join(""); }
function trimmed(s: unknown): string;
function trimmed(pattern: unknown, s: unknown): string;
function trimmed(sOrPattern: unknown, s?: unknown): string {
  if (s !== undefined) throw new Error("[harlowe] (trimmed:) with a pattern is not implemented");
  return requireString("trimmed", sOrPattern).trim();
}
// Harlowe's "real whitespace" class, which differs from JavaScript's `\s`.
const REAL_WHITESPACE = /[ \n\r\f\t\v\u00a0\u2000-\u200a\u2028\u2029\u202f\u205f\u3000]+/;
function words(s: unknown): string[] {
  return requireString("words", s).split(REAL_WHITESPACE).filter(Boolean);
}
function strRepeated(n: unknown, s: unknown): string {
  if (typeof n !== "number" || !Number.isInteger(n) || n < 0) {
    throw new Error(`[harlowe] (str-repeated:) requires a non-negative integer count, got ${describe(n)}`);
  }
  const str = requireString("str-repeated", s);
  if (str === "") throw new Error("[harlowe] (str-repeated:) cannot repeat an empty string");
  return str.repeat(n);
}
function strReplaced(searchFor: string, replacement: string, str: string): string;
function strReplaced(count: number, searchFor: string, replacement: string, str: string): string;
function strReplaced(...args: unknown[]): string {
  // (str-replaced: searchFor, replacement, str)
  // (str-replaced: count, searchFor, replacement, str) — count limits replacements
  let count: number | undefined;
  let searchFor: unknown;
  let replacement: unknown;
  let str: unknown;
  if (args.length === 4) {
    [count, searchFor, replacement, str] = args;
    if (typeof count !== "number" || !Number.isInteger(count) || count < 0) {
      throw new Error(`[harlowe] (str-replaced:) requires a non-negative integer count, got ${describe(count)}`);
    }
  } else if (args.length === 3) {
    [searchFor, replacement, str] = args;
  } else {
    throw new Error(`[harlowe] (str-replaced:) got ${args.length} argument(s)`);
  }
  const s = requireString("str-replaced", str);
  if (typeof searchFor !== "string" || typeof replacement !== "string") {
    throw new Error("[harlowe] (str-replaced:) requires string search and replacement values");
  }
  if (searchFor === "") {
    throw new Error("[harlowe] (str-replaced:) with an empty search string is not implemented");
  }
  if (count !== undefined) {
    let result = s;
    let replaced = 0;
    let idx = 0;
    while (replaced < count) {
      const found = result.indexOf(searchFor, idx);
      if (found === -1) break;
      result = result.slice(0, found) + replacement + result.slice(found + searchFor.length);
      idx = found + replacement.length;
      replaced++;
    }
    return result;
  }
  return s.split(searchFor).join(replacement);
}

// HANDWRITTEN
export const StringOps = {
  strReversed, trimmed, words, strRepeated, strReplaced,
} as const;
