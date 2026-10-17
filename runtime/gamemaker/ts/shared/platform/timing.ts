// HANDWRITTEN: This file is a temporary implementation placeholder. All exports
// will be replaced by code generated from IR bodies once implemented. Do not
// add new functionality here — implement it in the appropriate runtime_bodies.rs
// (or equivalent source-engine registration file) instead.

/** Browser timing — the monotonic clock. */

/** Monotonic clock in milliseconds (performance.now()). Use for game timing and delta computation. */
// HANDWRITTEN
export function currentTimeMs(): number {
  return performance.now();
}
