// HANDWRITTEN: This file is a temporary implementation placeholder. All exports
// will be replaced by code generated from IR bodies once implemented. Do not
// add new functionality here — implement it in the appropriate runtime_bodies.rs
// (or equivalent source-engine registration file) instead.

/** Harlowe engine — changers, data operations, runtime helpers.
 *
 * Implements all Harlowe.Engine system call methods dispatched from
 * the compiled passage code.
 */

import { type Changer, HarloweContext } from "./context";
import type { HarloweRuntime } from "./runtime";
import type { DocumentFactory } from "../shared/render-root";

/** Passage info object returned by `(open-storylets:)`. */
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
  private storyletConditions: Record<string, (rt: HarloweRuntime) => boolean> = {};
  /** Map from passage name to its raw source text, for `(source:)`. */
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

  /** Register the storylet condition map for `(open-storylets:)`. */
  registerStoryletsConditions(conditions: Record<string, (rt: HarloweRuntime) => boolean>): void {
    this.storyletConditions = conditions;
  }

  /** `(open-storylets:)` / `(open-storylets: where lambda)` —
   *  Returns passage info objects for all storylets whose condition is true.
   *  Optional filter lambda `(info) => boolean` further restricts results. */
  open_storylets(filter?: (item: PassageInfo) => boolean): PassageInfo[] {
    const results: PassageInfo[] = [];
    for (const [name, cond] of Object.entries(this.storyletConditions)) {
      if (!cond(this.rt)) continue;
      const tags = this.rt.Navigation.getTags(name);
      const info = this.passageInfo(name, tags);
      if (!filter || filter(info)) {
        results.push(info);
      }
    }
    return results;
  }

  // --- DOM helpers ---

  /** Get the document factory. */
  private doc() { return this.rt.Navigation.doc; }

  /** Get the tw-story container. */
  private story(): Element {
    const s = this.rt.Navigation.container ?? document.querySelector("tw-story");
    if (!s) throw new Error("[harlowe] no tw-story container");
    return s as Element;
  }

  /** Get the current tw-passage or tw-story. */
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
    if (a instanceof Set && b instanceof Set) return new Set([...a, ...b]);
    if (typeof a === "number" && typeof b === "number") return a + b;
    if (typeof a === "string" && typeof b === "string") return a + b;
    throw new Error(`[harlowe] cannot add ${describe(a)} and ${describe(b)}`);
  }

  /** Harlowe `-` operator — removes elements from arrays/sets or subtracts numbers;
   *  any other operand pair is an error. */
  minus(a: unknown, b: unknown): unknown {
    if (Array.isArray(a) && Array.isArray(b)) {
      const remove = new Set(b);
      return (a as unknown[]).filter((x) => !remove.has(x));
    }
    if (a instanceof Set && Array.isArray(b)) return new Set([...a].filter((x) => !(b as unknown[]).includes(x)));
    if (typeof a === "number" && typeof b === "number") return a - b;
    throw new Error(`[harlowe] cannot subtract ${describe(b)} from ${describe(a)}`);
  }

  // --- Boolean/logic ---

  /** Harlowe `not` operator. */
  not(val: unknown): boolean {
    return !val;
  }

  // --- Save/load ---

  /** `(save-game: slot)` — save current game state. Returns true on success. */
  save_game(slot: string | number): boolean {
    return this.rt.State.saveSlot(String(slot));
  }

  /** `(load-game: slot)` — load game state and navigate to saved passage. */
  load_game(slot: string | number): void {
    const title = this.rt.State.loadSlot(String(slot));
    if (!title) {
      throw new Error(`[harlowe] (load-game:) slot "${String(slot)}" holds no saved game`);
    }
    this.rt.Navigation.goto(title);
  }

  // --- Dialogs ---

  /** `(alert: message)` */
  alert(message: unknown): void {
    window.alert(String(message));
  }

  /** `(prompt: message, default?)` */
  prompt(message: unknown, defaultValue?: unknown): string | null {
    return window.prompt(String(message), defaultValue != null ? String(defaultValue) : undefined);
  }

  /** `(confirm: message)` */
  confirm(message: unknown): boolean {
    return window.confirm(String(message));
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

  /** `is a TYPE` / `is an TYPE` type-check operator. */
  is_a(value: unknown, type: string): boolean {
    switch (type) {
      case "boolean": return typeof value === "boolean";
      case "number": return typeof value === "number";
      case "string": return typeof value === "string";
      case "integer": return typeof value === "number" && Number.isInteger(value);
      case "array": return Array.isArray(value);
      case "datamap": return value instanceof Map;
      case "dataset": return value instanceof Set;
      case "changer": return typeof value === "object" && value !== null && "changer" in value;
      case "odd": return typeof value === "number" && Number.isInteger(value) && value % 2 !== 0;
      case "even": return typeof value === "number" && Number.isInteger(value) && value % 2 === 0;
      default: throw new Error(`[harlowe] unknown type for \`is a\`: ${type}`);
    }
  }

  // --- Iteration ---

  /** `(for: each _item, ...iterable)[hook]` — iterate over items, calling `cb(h, item)` for each.
   *  The context `h` is passed through so the callback can emit content. */
  for_each(iterable: unknown, cb: (h: HarloweContext, item: unknown) => void, h: HarloweContext): void {
    if (!Array.isArray(iterable) && !(iterable instanceof Set) && !(iterable instanceof Map)) {
      throw new Error(`[harlowe] (for:) cannot iterate over ${describe(iterable)}`);
    }
    const arr: unknown[] = Array.isArray(iterable) ? iterable
      : iterable instanceof Set ? Array.from(iterable)
      : Array.from((iterable as Map<unknown, unknown>).values());
    for (const item of arr) {
      cb(h, item);
    }
  }

  // --- Value macros ---

  /** `(random: min, max)` — only the two-integer form is implemented. */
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

  /** `(str: value)` / `(string: value)` */
  str(...args: unknown[]): string {
    return args.map(String).join("");
  }

  /** `(num: value)` / `(number: value)` */
  num(value: unknown): number {
    const n = typeof value === "string" && value.trim() === "" ? NaN : Number(value);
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
      m.set(args[i], args[i + 1]);
    }
    return m;
  }

  /** `(ds: ...values)` / `(dataset: ...values)` */
  dataset(...args: unknown[]): Set<unknown> {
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

  /** Build a range descriptor for `1stto4th`, `2ndto2ndlast`, etc. */
  make_range(first: number, last: number): HarloweRange {
    return make_range(first, last);
  }

  // --- Math ---

  /** `(lerp: a, b, t)` */
  lerp(a: unknown, b: unknown, t: unknown): number {
    const [na, nb, nt] = this.numberArgs("lerp", [a, b, t], 3);
    return na! + (nb! - na!) * nt!;
  }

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

  /** Math functions dispatched by name (fallback for unknown ops). */
  math(name: string, ...args: unknown[]): number {
    const arity: Record<string, number> = {
      round: 1, floor: 1, ceil: 1, abs: 1, sqrt: 1, sin: 1, cos: 1, tan: 1, log: 1,
      log10: 1, log2: 1, sign: 1, trunc: 1, exp: 1, pow: 2, clamp: 3, lerp: 3,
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
      case "sqrt": return Math.sqrt(nums[0]!);
      case "sin": return Math.sin(nums[0]!);
      case "cos": return Math.cos(nums[0]!);
      case "tan": return Math.tan(nums[0]!);
      case "log": return Math.log(nums[0]!);
      case "log10": return Math.log10(nums[0]!);
      case "log2": return Math.log2(nums[0]!);
      case "pow": return Math.pow(nums[0]!, nums[1]!);
      case "sign": return Math.sign(nums[0]!);
      case "trunc": return Math.trunc(nums[0]!);
      case "exp": return Math.exp(nums[0]!);
      case "clamp": return Math.min(Math.max(nums[0]!, nums[1]!), nums[2]!);
      case "lerp": return this.lerp(args[0], args[1], args[2]);
      default:
        throw new Error(`[harlowe] unknown math function: ${name}`);
    }
  }

  /** Collection operations (fallback for unknown ops). */
  collection_op(name: string, ...args: unknown[]): unknown {
    const kebabMap: Record<string, string> = {
      "some-pass": "somePass", "all-pass": "allPass", "none-pass": "nonePass",
      "sorted-by": "sortedBy", "rotated-to": "rotatedTo",
    };
    const key = kebabMap[name] ?? name;
    const fn = (Collections as Record<string, ((...a: unknown[]) => unknown) | undefined>)[key];
    if (fn) return fn(...args);
    throw new Error(`[harlowe] unknown collection op: ${name}`);
  }

  /** String operations dispatched by name. Delegates to `StringOps` namespace.
   *  Compile-time call sites are rewritten by the backend to call StringOps directly. */
  str_op(name: string, ...args: unknown[]): unknown {
    // Alias map: Harlowe kebab-case names → StringOps camelCase method names
    const aliases: Record<string, keyof typeof StringOps> = {
      "string-reversed": "strReversed",
      "string-nth": "strNth",
      "string-repeated": "strRepeated",
      "string-find": "strFind",
      "string-replaced": "strReplaced",
      "replaced": "strReplaced",
      "digit-format": "digitFormat",
      "str-reversed": "strReversed",
      "str-nth": "strNth",
      "str-repeated": "strRepeated",
      "str-find": "strFind",
      "str-replaced": "strReplaced",
    };
    const key = (aliases[name] ?? name) as keyof typeof StringOps;
    const fn = StringOps[key] as ((...args: unknown[]) => unknown) | undefined;
    if (fn) return fn(...args);
    throw new Error(`[harlowe] unknown str_op: ${name}`);
  }

  /** Generic value macro dispatcher — covers all Harlowe value macros. */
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
      case "sign": case "clamp": case "lerp":
      case "trunc": case "exp":
        return this.math(name, ...args);
      // String ops — delegate to str_op()
      case "upperfirst": case "lowerfirst":
      case "str-reversed": case "string-reversed": case "trimmed": case "words":
      case "str-nth": case "string-nth": case "str-repeated": case "string-repeated":
      case "str-find": case "string-find":
      case "str-replaced": case "string-replaced": case "replaced":
      case "digit-format": case "plural":
        return this.str_op(name, ...args);
      // Collection ops — delegate to collection_op()
      case "sorted": case "sorted-by": case "reversed": case "rotated": case "rotated-to":
      case "shuffled": case "range": case "folded": case "interlaced":
      case "repeated": case "joined": case "subarray": case "substring":
      case "lowercase": case "uppercase": case "count": case "unique":
      case "some-pass": case "all-pass": case "none-pass": case "find":
      case "altered": case "datanames": case "datavalues": case "dataentries":
      case "permutations": case "pass":
        return this.collection_op(name, ...args);
      // Passage queries
      case "passage": return this.current_passage(args[0] as string | undefined);
      case "passages": {
        // `(passages:)` — returns array of all passage info, optionally filtered by lambda.
        if (args.length > 0 && typeof args[0] !== "function") {
          throw new Error(`[harlowe] (passages:) expects a lambda, got ${describe(args[0])}`);
        }
        const filter = args.length > 0 ? args[0] as (p: PassageInfo) => boolean : null;
        const result: PassageInfo[] = Array.from(this.rt.Navigation.passages.keys()).map(name =>
          this.passageInfo(name, this.rt.Navigation.passageTags.get(name) ?? []));
        return filter ? result.filter(filter) : result;
      }
      // Saved games map
      case "saved-games": return this.saved_games();
      // Source — return the raw source of the current passage if available.
      case "source": return this.sourceOf(this.rt.Navigation.current());
      case "metadata":
        throw new Error("[harlowe] (metadata:) is not implemented");
      // Meta queries
      case "visited": return this.rt.State.hasVisited(args[0]);
      case "visits": return args.length ? this.rt.State.visits(args[0]) : this.rt.State.current_visits();
      case "turns": return this.rt.State.turns();
      case "history": return this.rt.State.historyTitles();
      // Date and time: Harlowe 3.3.5 formats (current-date: toDateString, current-time: "h:mm AM",
      // weekday: English day name) are not implemented here; (monthname:) and (yearday:) are not
      // Harlowe 3.3.5 macros.
      case "current-date": case "current-time": case "weekday": case "monthname": case "yearday":
        throw new Error(`[harlowe] (${name}:) is not implemented`);
      case "monthday": return new Date().getDate();
      // Datamap aliases
      case "dm-names": case "data-names": return Collections.datanames(args[0]);
      case "dm-values": case "data-values": return Collections.datavalues(args[0]);
      case "dm-entries": case "data-entries": return Collections.dataentries(args[0]);
      case "dm-altered": case "datamap-altered": return Collections.dmAltered(args[0], args[1]);
      // String split
      case "split": case "splitted": return Collections.splitStr(String(args[0]), String(args[1]));
      // Misc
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
      case "nth":
        throw new Error("[harlowe] (nth:) is not implemented");
      default:
        throw new Error(`[harlowe] unknown value macro: ${name}`);
    }
  }

  // --- Save game queries ---

  /** `(saved-games:)` — returns a datamap of slot -> boolean. */
  saved_games(): Map<string, boolean> {
    const m = new Map<string, boolean>();
    for (let i = 0; i < 8; i++) {
      m.set(String(i), this.rt.State.hasSlot(String(i)));
    }
    return m;
  }

  /** `(passage:)` — returns the current (or named) passage info. */
  current_passage(name?: string): PassageInfo {
    const title = name ?? this.rt.Navigation.current();
    if (!this.rt.Navigation.passages.has(title)) {
      throw new Error(`[harlowe] (passage:) there is no passage named "${title}"`);
    }
    const tags = this.rt.Navigation.passageTags.get(title) ?? [];
    return this.passageInfo(title, tags);
  }

  // --- Meta queries ---

  /** `(visits:)`, `(turns:)`, `(time:)`, `(history:)` */
  meta(name: string): unknown {
    switch (name) {
      case "visits": return this.rt.State.current_visits();
      case "turns": return this.rt.State.turns();
      case "time": return Date.now() - this.rt.Navigation.passageStartTime;
      case "history": return this.rt.State.historyTitles();
      default:
        throw new Error(`[harlowe] unknown meta query: ${name}`);
    }
  }

  /** Color manipulation functions (fallback for unknown ops). */
  color_op(name: string, ...args: unknown[]): string {
    const fn = (Colors as Record<string, ((...a: unknown[]) => string) | undefined>)[name];
    if (fn) return fn(...args);
    throw new Error(`[harlowe] unknown color op: ${name}`);
  }

  // --- DOM macros ---

  /** `(replace:)`, `(append:)`, `(prepend:)`, `(show:)`, `(hide:)`, `(rerun:)` */
  dom_macro(method: string, ...args: unknown[]): void {
    if (args.length === 0) throw new Error(`[harlowe] (${method}:) requires a target`);
    const selector = String(args[0]);
    const callback = args.length > 1 && typeof args[args.length - 1] === "function"
      ? args[args.length - 1] as (h: HarloweContext) => void
      : undefined;
    if (!callback && method !== "show" && method !== "hide") {
      throw new Error(`[harlowe] (${method}:) requires a hook`);
    }

    const container = this.story();
    const doc = this.doc();

    switch (method) {
      case "replace": {
        const targets = container.querySelectorAll(selector);
        targets.forEach(el => {
          el.innerHTML = "";
          if (callback) {
            const h = new HarloweContext(el, this.rt, doc);
            try { callback(h); } finally { h.closeAll(); }
          }
        });
        break;
      }
      case "append": {
        const targets = container.querySelectorAll(selector);
        targets.forEach(el => {
          if (callback) {
            const h = new HarloweContext(el, this.rt, doc);
            try { callback(h); } finally { h.closeAll(); }
          }
        });
        break;
      }
      case "prepend": {
        const targets = container.querySelectorAll(selector);
        targets.forEach(el => {
          if (callback) {
            const frag = doc.createDocumentFragment();
            const h = new HarloweContext(frag, this.rt, doc);
            try { callback(h); } finally { h.closeAll(); }
            el.insertBefore(frag, el.firstChild);
          }
        });
        break;
      }
      case "show": {
        const targets = container.querySelectorAll(selector);
        targets.forEach(el => (el as HTMLElement).style.display = "");
        break;
      }
      case "hide": {
        const targets = container.querySelectorAll(selector);
        targets.forEach(el => (el as HTMLElement).style.display = "none");
        break;
      }
      case "rerun":
        throw new Error("[harlowe] (rerun:) is not implemented");
      default:
        throw new Error(`[harlowe] unknown DOM macro: ${method}`);
    }
  }

  // --- Click macros ---

  /** `(click:)`, `(click-replace:)`, `(click-append:)`, `(click-prepend:)` */
  click_macro(method: string, ...args: unknown[]): void {
    if (args.length === 0) throw new Error(`[harlowe] (${method}:) requires a target`);
    const selector = String(args[0]);
    const callback = args.length > 1 && typeof args[args.length - 1] === "function"
      ? args[args.length - 1] as (h: HarloweContext) => void
      : undefined;

    const container = this.story();
    const doc = this.doc();
    if (!callback) throw new Error(`[harlowe] (${method}:) requires a hook`);

    const targets = container.querySelectorAll(selector);
    targets.forEach(el => {
      (el as HTMLElement).style.cursor = "pointer";
      el.addEventListener("click", () => {
        if (method === "click-replace") {
          el.innerHTML = "";
          const h = new HarloweContext(el, this.rt, doc);
          try { callback(h); } finally { h.closeAll(); }
        } else if (method === "click-append") {
          const h = new HarloweContext(el, this.rt, doc);
          try { callback(h); } finally { h.closeAll(); }
        } else if (method === "click-prepend") {
          const frag = doc.createDocumentFragment();
          const h = new HarloweContext(frag, this.rt, doc);
          try { callback(h); } finally { h.closeAll(); }
          el.insertBefore(frag, el.firstChild);
        } else if (method === "click-rerun") {
          el.innerHTML = "";
          const h = new HarloweContext(el, this.rt, doc);
          try { callback(h); } finally { h.closeAll(); }
        } else {
          // plain click — render inline
          const h = new HarloweContext(el, this.rt, doc);
          try { callback(h); } finally { h.closeAll(); }
        }
        // click-rerun keeps the listener active for repeated clicks
      }, method === "click-rerun" ? undefined : { once: true });
    });
  }

  // --- State management ---

  /** `(forget-undos: n)` — forget the n most recent undos. -1 forgets all. */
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

  // --- Meter ---

  /** `(meter: $var, max, label, color)` — progress meter element. */
  meter_macro(_value: unknown, _max: unknown, ..._rest: unknown[]): void {
    throw new Error("[harlowe] (meter:) is not implemented");
  }

  // --- Enchant ---

  /** `(enchant: selector, changer)` — wraps matching elements in tw-enchantment. */
  enchant(selector: unknown, changer: unknown): void {
    const storyEl = this.story();
    const css = resolveHookSelector(selector);
    enchantElements(storyEl as Element, css, changer as Changer | Changer[] | ((item: Element, pos: number) => Changer | Changer[]), this.doc());
  }

  /** `(enchant-in: selector, changer)` — like enchant but scoped to current passage. */
  enchant_in(selector: unknown, changer: unknown): void {
    const passageEl = this.passage();
    const css = resolveHookSelector(selector);
    enchantElements(passageEl as Element, css, changer as Changer | Changer[] | ((item: Element, pos: number) => Changer | Changer[]), this.doc());
  }

  // --- Dialog ---

  /** `(dialog: title, closeLabel)[hook]` — modal dialog. */
  dialog_macro(...args: unknown[]): void {
    const callback = args.length > 0 && typeof args[args.length - 1] === "function"
      ? args.pop() as (h: HarloweContext) => void
      : undefined;
    const title = args.length > 0 ? String(args[0]) : "";
    const closeLabel = args.length > 1 ? String(args[1]) : "Close";

    const storyEl = this.story();
    if (!callback) throw new Error("[harlowe] (dialog:) requires a hook");
    const doc = this.doc();

    const backdrop = doc.createElement("tw-backdrop") as HTMLElement;
    backdrop.style.position = "fixed";
    backdrop.style.inset = "0";
    backdrop.style.zIndex = "999996";
    backdrop.style.backgroundColor = "rgba(0, 0, 0, 0.8)";
    backdrop.style.display = "flex";
    backdrop.style.alignItems = "center";
    backdrop.style.justifyContent = "center";

    const dialog = doc.createElement("tw-dialog") as HTMLElement;
    dialog.style.zIndex = "999997";
    dialog.style.border = "#fff solid 2px";
    dialog.style.padding = "2em";
    dialog.style.backgroundColor = "#000";
    dialog.style.color = "#fff";
    dialog.style.maxWidth = "80vw";
    dialog.style.maxHeight = "80vh";
    dialog.style.overflow = "auto";
    backdrop.appendChild(dialog);

    if (title) {
      const heading = doc.createElement("h2");
      heading.textContent = title;
      dialog.appendChild(heading);
    }

    const h = new HarloweContext(dialog, this.rt, doc);
    try {
      callback(h);
    } finally {
      h.closeAll();
    }

    const links = doc.createElement("tw-dialog-links") as HTMLElement;
    links.style.display = "block";
    links.style.marginTop = "1em";
    links.style.textAlign = "right";
    const closeLink = doc.createElement("tw-link") as HTMLElement;
    closeLink.setAttribute("tabindex", "0");
    closeLink.textContent = closeLabel;
    closeLink.addEventListener("click", () => backdrop.remove());
    closeLink.addEventListener("keydown", (e) => {
      if (e.key === "Enter") backdrop.remove();
    });
    links.appendChild(closeLink);
    dialog.appendChild(links);

    storyEl.appendChild(backdrop);
  }

  // --- Columns ---

  /** `(columns: "1fr", "2fr", ...)[hook]` — flex row with column widths. */
  columns_macro(...args: unknown[]): void {
    const callback = args.length > 0 && typeof args[args.length - 1] === "function"
      ? args.pop() as (h: HarloweContext) => void
      : undefined;
    const widths = args.map(String);

    const container = this.passage();
    if (!callback) throw new Error("[harlowe] (columns:) requires a hook");
    const doc = this.doc();

    const columns = doc.createElement("tw-columns") as HTMLElement;
    columns.style.display = "flex";
    columns.style.flexDirection = "row";
    columns.style.justifyContent = "space-between";
    container.appendChild(columns);

    // Create the first column
    const firstCol = doc.createElement("tw-column") as HTMLElement;
    firstCol.style.flex = widths.length > 0 ? widths[0]! : "1";
    columns.appendChild(firstCol);

    const h = new HarloweContext(columns, this.rt, doc);
    // Push the first column as the current container
    h.setContainerStack([columns, firstCol]);
    try {
      callback(h);
    } finally {
      h.closeAll();
    }

    // Apply widths to columns after callback has run (column breaks create new columns)
    const cols = columns.querySelectorAll(":scope > tw-column");
    cols.forEach((col, i) => {
      (col as HTMLElement).style.flex = i < widths.length ? widths[i]! : "1";
    });
  }

  // --- Navigation macros ---

  /** `(goto-url:)` — open a URL in a new tab. */
  goto_url(url: string): void {
    window.open(String(url), "_blank");
  }

  /** `(scroll:)` — scroll to a named hook or the top of the page. */
  scroll_macro(_selector?: string, _durationOrHideTarget?: unknown): void {
    throw new Error("[harlowe] (scroll:) is not implemented");
  }

  // --- Visual macros ---

  /** `(animate:)` — apply a CSS animation to a named hook. */
  animate_macro(_selector: string, _animation: string, _duration?: number): void {
    throw new Error("[harlowe] (animate:) is not implemented");
  }

  // --- Interactive link macros ---

  /** `(link-rerun: text)[hook]` — link that reruns the hook on each click. */
  link_rerun(text: string, cb: (h: HarloweContext) => void): void {
    const doc = this.doc();
    const link = doc.createElement("tw-link");
    link.textContent = String(text);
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

  /** `(link-reveal: text)[hook]` — link that vanishes and renders hook in its place on click. */
  link_reveal(text: string, cb: (h: HarloweContext) => void): void {
    const doc = this.doc();
    const wrapper = doc.createElement("span");
    const link = doc.createElement("tw-link");
    link.textContent = String(text);
    link.addEventListener("click", (e: Event) => {
      e.preventDefault();
      wrapper.removeChild(link);
      const h = new HarloweContext(wrapper, this.rt, doc);
      try { cb(h); } finally { h.closeAll(); }
    });
    wrapper.appendChild(link);
    this.passage().appendChild(wrapper);
  }

  /** `(link-reveal-goto: text, passage)[hook]` — link that reveals hook content then navigates. */
  link_reveal_goto(text: string, passage: string, cb?: (h: HarloweContext) => void): void {
    const doc = this.doc();
    const wrapper = doc.createElement("span");
    const link = doc.createElement("tw-link");
    link.textContent = String(text);
    link.addEventListener("click", (e: Event) => {
      e.preventDefault();
      wrapper.removeChild(link);
      if (cb) {
        const h = new HarloweContext(wrapper, this.rt, doc);
        try { cb(h); } finally { h.closeAll(); }
      }
      this.rt.Navigation.goto(String(passage));
    });
    wrapper.appendChild(link);
    this.passage().appendChild(wrapper);
  }

  /** `(link-undo: text)` — link that undoes the last turn. */
  link_undo(text: string): void {
    const doc = this.doc();
    const link = doc.createElement("tw-link");
    link.textContent = String(text);
    link.addEventListener("click", (e: Event) => {
      e.preventDefault();
      this.rt.Navigation.undo();
    });
    this.passage().appendChild(link);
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

  /** `(after: Ns)[hook]` — render the hook after a delay. */
  after_macro(delay: number, cb: (h: HarloweContext) => void): void {
    const container = this.passage();
    const doc = this.doc();
    if (typeof delay !== "number" || Number.isNaN(delay)) {
      throw new Error(`[harlowe] (after:) requires a number of seconds, got ${describe(delay)}`);
    }
    const ms = delay * 1000;
    setTimeout(() => {
      const h = new HarloweContext(container, this.rt, doc);
      try { cb(h); } finally { h.closeAll(); }
    }, ms);
  }

  // --- Input macros ---

  /** `(checkbox:)`, `(dropdown:)`, `(input-box:)` — interactive form elements. */
  input_macro(name: string, ...args: unknown[]): void {
    const container = this.passage();
    const doc = this.doc();
    const rawRef = args.length > 0 ? args[0] : undefined;
    const hasRef = rawRef != null && typeof rawRef === "object" && typeof (rawRef as { set?: unknown }).set === "function";
    const bindRef = hasRef ? rawRef as { get: () => unknown; set: (v: unknown) => void; twoWay: boolean } : undefined;
    const options = args.slice(1);
    if (name === "checkbox" || name === "input-box") {
      throw new Error(`[harlowe] (${name}:) is not implemented`);
    } else if (name === "dropdown") {
      const select = doc.createElement("select") as HTMLSelectElement;
      for (const opt of options) {
        const option = doc.createElement("option") as HTMLOptionElement;
        option.textContent = String(opt);
        option.value = String(opt);
        select.appendChild(option);
      }
      if (bindRef) {
        if (bindRef.twoWay) {
          select.value = String(bindRef.get());
        }
        select.addEventListener("change", () => bindRef.set(select.value));
      }
      container.appendChild(select);
    } else {
      throw new Error(`[harlowe] unknown input macro: ${name}`);
    }
  }

  /**
   * `(cycling-link:)` / `(seq-link:)` — interactive link cycling through options.
   * Args: `cycling: boolean, [bindRef?,] opt1, opt2, ...`
   * If the first content arg is a bind-ref, clicking also sets the variable.
   */
  cycling_link(cycling: boolean, ...args: unknown[]): void {
    const container = this.passage();
    const doc = this.doc();

    // Detect optional bind-ref as first arg (has .get and .set methods).
    let bindRef: { get: () => unknown; set: (v: unknown) => void } | undefined;
    let opts: string[];
    if (args.length > 0 && args[0] != null && typeof args[0] === "object" && typeof (args[0] as { set?: unknown }).set === "function") {
      bindRef = args[0] as { get: () => unknown; set: (v: unknown) => void };
      opts = args.slice(1).map(String);
    } else {
      opts = args.map(String);
    }
    if (opts.length === 0) throw new Error("[harlowe] (cycling-link:) requires at least one string");

    // Start from current variable value if bind ref is provided, otherwise first option.
    let idx = 0;
    if (bindRef) {
      const cur = String(bindRef.get());
      const found = opts.indexOf(cur);
      if (found >= 0) idx = found;
    }

    const link = doc.createElement("a") as HTMLAnchorElement;
    link.className = "cycling-link";
    link.href = "javascript:void(0)";
    link.textContent = opts[idx]!;

    link.addEventListener("click", (e) => {
      e.preventDefault();
      if (cycling) {
        idx = (idx + 1) % opts.length;
      } else {
        idx = Math.min(idx + 1, opts.length - 1);
      }
      link.textContent = opts[idx]!;
      if (bindRef) bindRef.set(opts[idx]!);
    });

    container.appendChild(link);
  }

  // --- Unknown macro fallback ---

  /** An unknown macro is an error. */
  unknown_macro(name: string, ..._args: unknown[]): unknown {
    throw new Error(`[harlowe] unknown macro: (${name}:)`);
  }

  // --- Generic call fallback ---

  /** An unknown function call is an error. */
  call(name: string, ..._args: unknown[]): unknown {
    throw new Error(`[harlowe] unknown function call: ${name}`);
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

/** Check if a value is a Changer object. */
function isChanger(v: unknown): v is Changer {
  return v != null && typeof v === "object" && "name" in v && "args" in v;
}

/** Compose two changers (or changer arrays) into a changer array. */
function composeChangers(a: Changer | Changer[], b: Changer): Changer[] {
  return Array.isArray(a) ? [...a, b] : [a, b];
}

/** `contains` operator: checks if a collection contains a value. */
function contains(collection: unknown, value: unknown): boolean {
  if (typeof collection === "string") return collection.includes(String(value));
  if (Array.isArray(collection)) return (collection as unknown[]).includes(value);
  if (collection instanceof Set) return collection.has(value);
  if (collection instanceof Map) return collection.has(value);
  if (typeof collection === "object" && collection !== null) return (value as string) in collection;
  throw new Error(`[harlowe] \`contains\` cannot be applied to ${describe(collection)}`);
}

type HarloweRange = { first: number; last: number };

/** Resolve a numeric ordinal (positive = 1-based, negative = from-end) to a 0-based index. */
function resolve_index(n: number, len: number): number {
  const i = n > 0 ? n - 1 : len + n;
  if (!Number.isInteger(n) || n === 0 || i < 0 || i >= len) {
    throw new Error(`[harlowe] position ${n} is outside a sequence of length ${len}`);
  }
  return i;
}

/** Create a range descriptor for slice access. */
function make_range(first: number, last: number): HarloweRange {
  return { first, last };
}

/** Apply a range to a sequential collection. */
function apply_range(obj: unknown[], range: HarloweRange): unknown[] {
  const len = obj.length;
  const from = resolve_index(range.first, len);
  const to = resolve_index(range.last, len);
  return obj.slice(from, to + 1);
}

/** `$var's property` or `(nth: n) of $arr` */
function get_property(obj: unknown, prop: unknown): unknown {
  if (obj instanceof Map) {
    if (!obj.has(prop)) throw new Error(`[harlowe] the datamap has no entry named ${describe(prop)}`);
    return obj.get(prop);
  }
  const arr_like: unknown[] | string | null = obj instanceof Set ? Array.from(obj)
    : Array.isArray(obj) ? obj
    : typeof obj === "string" ? obj
    : null;
  if (arr_like !== null) {
    const len = arr_like.length;
    if (typeof prop === "number") {
      // positive = 1-based forward, negative = from end (-1 = last, -2 = 2ndlast)
      return (arr_like as unknown[])[resolve_index(prop, len)];
    }
    if (prop === "length") return len;
    if (typeof prop === "object" && prop !== null && "first" in prop) {
      // Range slice: return sub-array/string
      if (typeof arr_like === "string") {
        const range = prop as HarloweRange;
        const from = resolve_index(range.first, len);
        const to = resolve_index(range.last, len);
        return arr_like.slice(from, to + 1);
      }
      return apply_range(arr_like as unknown[], prop as HarloweRange);
    }
    throw new Error(`[harlowe] cannot read property ${describe(prop)} of a sequence`);
  }
  if (typeof obj === "object" && obj !== null) {
    if (!((prop as string) in obj)) throw new Error(`[harlowe] no property ${describe(prop)}`);
    return (obj as Record<string, unknown>)[prop as string];
  }
  throw new Error(`[harlowe] cannot read property ${describe(prop)} of ${describe(obj)}`);
}

/** `$var's property to value` */
function set_property(obj: unknown, prop: unknown, value: unknown): void {
  if (obj instanceof Map) {
    obj.set(prop, value);
  } else if (Array.isArray(obj)) {
    if (typeof prop === "number") {
      (obj as unknown[])[resolve_index(prop, obj.length)] = value;
    } else {
      (obj as Record<string, unknown>)[prop as string] = value;
    }
  } else if (typeof obj === "object" && obj !== null) {
    (obj as Record<string, unknown>)[prop as string] = value;
  } else {
    throw new Error(`[harlowe] cannot set property ${describe(prop)} of ${describe(obj)}`);
  }
}

// --- Collection operations (pure) ---

// Harlowe: (sorted: value, ...) — individual values to sort (NOT arrays).
// Passing a single array is an error in Harlowe; use spread ...$arr instead.
// When a `via` lambda is present, the rewrite pass routes to `Collections.sortedBy`.
function sorted<T>(...items: T[]): T[] {
  return [...items].sort((a, b) => {
    if (typeof a === "string") return (a as string).localeCompare(b as string);
    return Number(a) - Number(b);
  });
}
function reversed<T>(...items: T[]): T[] {
  return [...items].reverse();
}
function rotated<T>(n: number, ...items: T[]): T[] {
  const len = items.length;
  if (len === 0) return [];
  const shift = ((n % len) + len) % len;
  return [...items.slice(shift), ...items.slice(0, shift)];
}
function shuffled<T>(...items: T[]): T[] {
  const arr = [...items];
  for (let i = arr.length - 1; i > 0; i--) {
    const j = Math.floor(Math.random() * (i + 1));
    [arr[i], arr[j]] = [arr[j]!, arr[i]!];
  }
  return arr;
}
function count(arr: unknown, value: unknown): number {
  if (!Array.isArray(arr)) throw new Error(`[harlowe] (count:) requires an array, got ${describe(arr)}`);
  return arr.filter(x => x === value).length;
}
function range(start: number, end: number): number[] {
  const result: number[] = [];
  for (let i = start; i <= end; i++) result.push(i);
  return result;
}
// Harlowe: (find: where condition, ...items) — returns ALL matching items as an array.
// Items are individual values (not arrays); Harlowe errors if you pass a single array.
function find<T>(fn: (item: T) => boolean, ...items: T[]): T[] {
  requireFn("find", fn);
  return items.filter(fn);
}
// Harlowe: (joined: sep, item1, item2, ...) — separator is first, items follow.
// Items are individual values; use spread ...$arr to join an existing array.
function joined(sep: unknown, ...items: unknown[]): string {
  if (typeof sep !== "string") {
    throw new Error(`[harlowe] (joined:) requires a string separator, got ${describe(sep)}`);
  }
  return items.join(sep);
}
function subarray(arr: unknown[], start: number, end?: number): unknown[] {
  if (!Array.isArray(arr)) throw new Error(`[harlowe] (subarray:) requires an array, got ${describe(arr)}`);
  return arr.slice(start - 1, end);
}
function substring(str: string, start: number, end?: number): string {
  if (typeof str !== "string") throw new Error(`[harlowe] (substring:) requires a string, got ${describe(str)}`);
  return str.slice(start - 1, end);
}
function lowercase(s: unknown): string { return String(s).toLowerCase(); }
function uppercase(s: unknown): string { return String(s).toUpperCase(); }
function datanames(m: unknown): (string | number)[] {
  if (!(m instanceof Map)) throw new Error(`[harlowe] (dm-names:) requires a datamap, got ${describe(m)}`);
  return Array.from(m.keys());
}
function datavalues(m: unknown): unknown[] {
  if (!(m instanceof Map)) throw new Error(`[harlowe] (dm-values:) requires a datamap, got ${describe(m)}`);
  return Array.from(m.values());
}
function dataentries(m: unknown): { name: unknown; value: unknown }[] {
  if (!(m instanceof Map)) throw new Error(`[harlowe] (dm-entries:) requires a datamap, got ${describe(m)}`);
  return Array.from(m.entries()).map(([k, v]) => ({ name: k, value: v }));
}
function somePass<T>(fn: (item: T) => boolean, ...items: T[]): boolean {
  requireFn("some-pass", fn);
  return items.some(fn);
}
function allPass<T>(fn: (item: T) => boolean, ...items: T[]): boolean {
  requireFn("all-pass", fn);
  return items.every(fn);
}
function nonePass<T>(fn: (item: T) => boolean, ...items: T[]): boolean {
  requireFn("none-pass", fn);
  return !items.some(fn);
}
function altered<T, U>(fn: (item: T, index: number) => U, ...items: T[]): U[] {
  requireFn("altered", fn);
  return items.map(fn);
}
function sortedBy<T>(fn: (item: T) => unknown, ...items: T[]): T[] {
  requireFn("sorted-by", fn);
  const arr = [...items];
  return arr.sort((a, b) => {
    const ka = fn(a), kb = fn(b);
    if (typeof ka === "string") return ka.localeCompare(String(kb));
    return Number(ka) - Number(kb);
  });
}
// Harlowe: (interlaced: array1, array2, ...) — each argument IS an array.
// Returns elements interleaved, stopping at the shortest array.
function interlaced<T>(...arrays: T[][]): T[] {
  if (arrays.length === 0) throw new Error("[harlowe] (interlaced:) requires at least one array");
  // Harlowe stops at the shortest array (Math.min, not Math.max).
  const minLen = Math.min(...arrays.map((a) => a.length));
  const result: T[] = [];
  for (let i = 0; i < minLen; i++) {
    for (const arr of arrays) {
      result.push(arr[i]!);
    }
  }
  return result;
}
function repeated(n: number, ...values: unknown[]): unknown[] {
  const result: unknown[] = [];
  for (let i = 0; i < n; i++) result.push(...values);
  return result;
}
function folded<T, A>(fn: (item: T, acc: A) => A, initial: A, ...items: T[]): A {
  requireFn("folded", fn);
  return items.reduce((acc: A, item: T) => fn(item, acc), initial);
}

function pass<T>(value: T): T { return value; }

function unique<T>(...items: T[]): T[] {
  return [...new Set(items)];
}

function rotatedTo<T>(target: T, ...items: T[]): T[] {
  const idx = items.indexOf(target);
  if (idx < 0) throw new Error("[harlowe] (rotated-to:) the target value is not among the items");
  return [...items.slice(idx), ...items.slice(0, idx)];
}

function splitStr(sep: string, str: string): string[] {
  return sep === "" ? [...str] : str.split(sep);
}

function dmAltered(fn: unknown, map: unknown): Map<unknown, unknown> {
  requireFn("dm-altered", fn);
  if (!(map instanceof Map)) throw new Error(`[harlowe] (dm-altered:) requires a datamap, got ${describe(map)}`);
  const result = new Map<unknown, unknown>();
  for (const [k, v] of map as Map<unknown, unknown>) {
    result.set(k, (fn as (v: unknown) => unknown)(v));
  }
  return result;
}

function permutations<T>(...items: T[]): T[][] {
  if (items.length === 0) return [[]];
  const result: T[][] = [];
  function perm(arr: T[], current: T[]): void {
    if (arr.length === 0) { result.push(current); return; }
    for (let i = 0; i < arr.length; i++) {
      perm([...arr.slice(0, i), ...arr.slice(i + 1)], [...current, arr[i]!]);
    }
  }
  perm([...items], []);
  return result;
}

// HANDWRITTEN
export const Collections = {
  sorted, reversed, rotated, rotatedTo, shuffled, count, range,
  find, joined, subarray, substring, lowercase, uppercase,
  datanames, datavalues, dataentries, dmAltered,
  somePass, allPass, nonePass, altered,
  sortedBy, interlaced, repeated, folded,
  pass, permutations, unique, splitStr,
} as const;

// --- Color operations (pure) ---

function rgb(r: number, g: number, b: number): string { return `rgb(${r}, ${g}, ${b})`; }
function rgba(r: number, g: number, b: number, a: number): string { return `rgba(${r}, ${g}, ${b}, ${a})`; }
function hsl(h: number, s: number, l: number): string { return `hsl(${h}, ${s}%, ${l}%)`; }
function hsla(h: number, s: number, l: number, a: number): string { return `hsla(${h}, ${s}%, ${l}%, ${a})`; }

// HANDWRITTEN
export const Colors = { rgb, rgba, hsl, hsla } as const;

// --- String operations (pure) ---

function requireString(macro: string, v: unknown): string {
  if (typeof v !== "string") {
    throw new Error(`[harlowe] (${macro}:) requires a string, got ${describe(v)}`);
  }
  return v;
}
function upperfirst(s: unknown): string {
  const str = requireString("upperfirst", s);
  return str ? str.charAt(0).toUpperCase() + str.slice(1) : str;
}
function lowerfirst(s: unknown): string {
  const str = requireString("lowerfirst", s);
  return str ? str.charAt(0).toLowerCase() + str.slice(1) : str;
}
function strReversed(s: unknown): string { return [...requireString("str-reversed", s)].reverse().join(""); }
function trimmed(s: unknown): string;
function trimmed(pattern: unknown, s: unknown): string;
function trimmed(sOrPattern: unknown, s?: unknown): string {
  if (s !== undefined) throw new Error("[harlowe] (trimmed:) with a pattern is not implemented");
  return requireString("trimmed", sOrPattern).trim();
}
function words(s: unknown): string[] {
  const str = requireString("words", s).trim();
  return str.length === 0 ? [] : str.split(/\s+/);
}
function strNth(_n: unknown, _s: unknown): string {
  throw new Error("[harlowe] (str-nth:) is not implemented");
}
function strRepeated(n: unknown, s: unknown): string {
  if (typeof n !== "number" || !Number.isInteger(n) || n < 0) {
    throw new Error(`[harlowe] (str-repeated:) requires a non-negative integer count, got ${describe(n)}`);
  }
  return requireString("str-repeated", s).repeat(n);
}
function strFind(pattern: unknown, s: unknown): number[] {
  const str = requireString("str-find", s);
  if (typeof pattern !== "string") {
    throw new Error(`[harlowe] (str-find:) requires a string pattern, got ${describe(pattern)}`);
  }
  const positions: number[] = [];
  let idx = 0;
  while (idx < str.length) {
    const found = str.indexOf(pattern, idx);
    if (found === -1) break;
    positions.push(found + 1); // Harlowe is 1-indexed
    idx = found + 1;
  }
  return positions;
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
function digitFormat(_fmt: unknown, _num: unknown): string {
  throw new Error("[harlowe] (digit-format:) is not implemented");
}
function plural(_n: unknown, _singular: unknown, _pluralForm?: unknown): string {
  throw new Error("[harlowe] (plural:) is not implemented");
}

// HANDWRITTEN
export const StringOps = {
  upperfirst, lowerfirst, strReversed, trimmed, words,
  strNth, strRepeated, strFind, strReplaced, digitFormat, plural,
} as const;

// --- Enchantment helpers (pure) ---

/** Resolve a Harlowe hook selector to a CSS selector string. */
function resolveHookSelector(selector: unknown): string {
  const s = String(selector);
  if (s.startsWith("?")) return `tw-hook[name="${s.slice(1)}"]`;
  return s;
}

/** Apply a changer to matching elements by wrapping them in tw-enchantment. */
function enchantElements(scope: Element, selector: string, changer: Changer | Changer[] | ((item: Element, pos: number) => Changer | Changer[]), doc: DocumentFactory): void {
  const targets = scope.querySelectorAll(selector);
  targets.forEach((el, i) => {
    if (el.parentElement?.tagName.toLowerCase() === "tw-enchantment") return;
    const wrapper = doc.createElement("tw-enchantment") as HTMLElement;
    const resolved = typeof changer === "function" ? changer(el as Element, i + 1) : changer;
    if (Array.isArray(resolved)) {
      for (const c of resolved) applyChangerToElement(wrapper, c);
    } else {
      applyChangerToElement(wrapper, resolved);
    }
    el.parentNode?.insertBefore(wrapper, el);
    wrapper.appendChild(el);
  });
}

function applyChangerToElement(el: HTMLElement, changer: Changer): void {
  switch (changer.name) {
    case "color": case "colour": case "text-colour": case "text-color":
      el.style.color = String(changer.args[0]);
      break;
    case "background":
      el.style.backgroundColor = String(changer.args[0]);
      break;
    case "text-style": {
      const style = String(changer.args[0]);
      if (style === "bold") el.style.fontWeight = "bold";
      else if (style === "italic") el.style.fontStyle = "italic";
      else if (style === "underline") el.style.textDecoration = "underline";
      else throw new Error(`[harlowe] enchant: text-style "${style}" is not implemented`);
      break;
    }
    case "font":
      el.style.fontFamily = String(changer.args[0]);
      break;
    case "css":
      el.setAttribute("style", (el.getAttribute("style") || "") + ";" + String(changer.args[0]));
      break;
    default:
      throw new Error(`[harlowe] enchant: changer "${changer.name}" is not implemented`);
  }
}

