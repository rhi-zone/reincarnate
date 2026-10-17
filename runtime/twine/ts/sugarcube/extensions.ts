// HANDWRITTEN: This file is a temporary implementation placeholder. All exports
// will be replaced by code generated from IR bodies once implemented. Do not
// add new functionality here — implement it in the appropriate runtime_bodies.rs
// (or equivalent source-engine registration file) instead.

/**
 * SugarCube Array, Math and String prototype extensions.
 *
 * SugarCube 2.36.1 augments the built-in prototypes with utility methods used
 * extensively in SugarCube games. Only the methods whose 2.36.1 behavior is
 * reproduced exactly are installed; where a method's optional arguments are
 * not implemented, passing them throws. Not installed (absent or divergent in
 * the previous implementation): `Array#delete`, `deleteAt`, `deleteWith`,
 * `first`, `pluckMany`, `randomMany`, `concatUnique`, `unshiftUnique`,
 * `Array.random`, `Function#partial`, `Math.easeInOut`, `Number#clamp`,
 * `RegExp.escape`, `String#contains/count/first/last/splice/splitOrEmpty/
 * toLocaleUpperFirst`, `String.format`, `JSON` revivers. `Array#select`,
 * `Array#toShuffled`, `String#toLowerFirst` and `String#format` are not
 * SugarCube 2.36.1 methods and are gone.
 *
 * Called once from `SCEngine.ensureGlobals()` via `installSugarCubeExtensions()`.
 */

declare global {
  interface Array<T> {
    /** Returns the last element without removing it, or `undefined` if empty. */
    last(): T | undefined;
    /** Removes and returns a random element, or `undefined` if empty. */
    pluck(): T | undefined;
    /** Push items that are not already present; returns new length. */
    pushUnique(...items: T[]): number;
    /** Returns a random element without removing it, or `undefined` if empty. */
    random(): T | undefined;
    /** In-place Fisher–Yates shuffle; returns `this`. */
    shuffle(): this;
    /** Returns the number of elements strictly equal to `item`. */
    count(item: T): number;
    /** Returns the number of elements for which `predicate` returns true. */
    countWith(predicate: (item: T) => boolean): number;
    /** Returns `true` if every item is present in the array. */
    includesAll(...items: T[]): boolean;
    /** Returns `true` if any item is present in the array. */
    includesAny(...items: T[]): boolean;
  }

  interface Math {
    /** Clamp `num` to the range [`min`, `max`]. */
    clamp(num: number, min: number, max: number): number;
  }

  interface String {
    /** Uppercase the first character. */
    toUpperFirst(): string;
  }
}

/** 2.36.1 defines every extension with `Object.defineProperty` as configurable, writable and non-enumerable. */
function define(target: object, name: string, value: unknown): void {
  Object.defineProperty(target, name, { configurable: true, writable: true, value });
}

function rejectArgs(method: string, what: string, args: unknown[]): void {
  if (args.length > 0) {
    throw new Error(`${method}: ${what} is not supported`);
  }
}

// HANDWRITTEN
export function installSugarCubeExtensions(): void {
  // 2.36.1's Array random methods draw from the Math.random captured at load,
  // not from a later replacement (such as a seeded PRNG).
  const nativeMathRandom = Math.random;

  // --- Array ---
  define(Array.prototype, "count", function (this: unknown[], ...args: unknown[]): number {
    if (args.length !== 1) throw new Error("Array.prototype.count: requires exactly one argument (the position argument is not supported)");
    return this.filter(el => el === args[0]).length;
  });

  define(Array.prototype, "countWith", function (this: unknown[], predicate: (item: unknown) => boolean, ...rest: unknown[]): number {
    rejectArgs("Array.prototype.countWith", "thisArg", rest);
    if (typeof predicate !== "function") {
      throw new Error("Array.prototype.countWith predicate parameter must be a function");
    }
    return this.filter(predicate).length;
  });

  define(Array.prototype, "includesAll", function (this: unknown[], ...items: unknown[]): boolean {
    if (items.length === 1 && Array.isArray(items[0])) {
      throw new Error("Array.prototype.includesAll: a single array argument is not supported");
    }
    return items.every(item => this.includes(item));
  });

  define(Array.prototype, "includesAny", function (this: unknown[], ...items: unknown[]): boolean {
    if (items.length === 1 && Array.isArray(items[0])) {
      throw new Error("Array.prototype.includesAny: a single array argument is not supported");
    }
    return items.some(item => this.includes(item));
  });

  define(Array.prototype, "last", function (this: unknown[]): unknown {
    return this.length > 0 ? this[this.length - 1] : undefined;
  });

  define(Array.prototype, "pluck", function (this: unknown[], ...bounds: unknown[]): unknown {
    rejectArgs("Array.prototype.pluck", "index bounds arguments", bounds);
    if (this.length === 0) return undefined;
    const idx = Math.floor(nativeMathRandom() * this.length);
    return this.splice(idx, 1)[0];
  });

  define(Array.prototype, "pushUnique", function (this: unknown[], ...items: unknown[]): number {
    for (const item of items) {
      if (this.indexOf(item) === -1) this.push(item);
    }
    return this.length;
  });

  define(Array.prototype, "random", function (this: unknown[], ...bounds: unknown[]): unknown {
    rejectArgs("Array.prototype.random", "index bounds arguments", bounds);
    return this.length > 0 ? this[Math.floor(nativeMathRandom() * this.length)] : undefined;
  });

  define(Array.prototype, "shuffle", function (this: unknown[]): unknown[] {
    for (let i = this.length - 1; i > 0; i--) {
      const j = Math.floor(nativeMathRandom() * (i + 1));
      if (i !== j) {
        const swap = this[i];
        this[i] = this[j];
        this[j] = swap;
      }
    }
    return this;
  });

  // --- Math ---
  define(Math, "clamp", function (num: number, min: number, max: number): number {
    const lo = Number(min);
    const hi = Number(max);
    if (lo > hi) throw new Error("Math.clamp: min greater than max (swapped bounds) is not supported");
    const value = Number(num);
    return Number.isNaN(value) ? NaN : Math.min(Math.max(value, lo), hi);
  });

  // --- String ---
  define(String.prototype, "toUpperFirst", function (this: string): string {
    return this.length > 0 ? this.charAt(0).toUpperCase() + this.slice(1) : this;
  });
}
