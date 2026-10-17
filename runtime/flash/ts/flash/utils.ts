// HANDWRITTEN: This file is a temporary implementation placeholder. All exports
// will be replaced by code generated from IR bodies once implemented. Do not
// add new functionality here — implement it in the appropriate runtime_bodies.rs
// (or equivalent source-engine registration file) instead.

// AS3 global casting functions: int() and uint()

/** AS3 `int()` — truncate to signed 32-bit integer. */
// HANDWRITTEN
export function int(x: unknown): number { return (x as number) | 0; }
// HANDWRITTEN
export namespace int {
  export const MAX_VALUE = 2147483647;
  export const MIN_VALUE = -2147483648;
}
/** `value is int` — true when value is a signed 32-bit integer. */
Object.defineProperty(int, Symbol.hasInstance, {
  value: (v: unknown) => typeof v === "number" && v === (v | 0),
});

/** AS3 `uint()` — truncate to unsigned 32-bit integer. */
// HANDWRITTEN
export function uint(x: number): number { return x >>> 0; }
// HANDWRITTEN
export namespace uint {
  export const MAX_VALUE = 4294967295;
  export const MIN_VALUE = 0;
}
/** `value is uint` — true when value is an unsigned 32-bit integer. */
Object.defineProperty(uint, Symbol.hasInstance, {
  value: (v: unknown) => typeof v === "number" && v === (v >>> 0),
});
