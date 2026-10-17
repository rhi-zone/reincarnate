// HANDWRITTEN: This file is a temporary implementation placeholder. All exports
// will be replaced by code generated from IR bodies once implemented. Do not
// add new functionality here — implement it in the appropriate runtime_bodies.rs
// (or equivalent source-engine registration file) instead.

/** Flash.Object — AVM2 object model operations. */

// HANDWRITTEN
export function newObject(...pairs: unknown[]): Record<string, unknown> {
  const obj: Record<string, unknown> = {};
  for (let i = 0; i < pairs.length; i += 2) {
    obj[pairs[i] as string] = pairs[i + 1];
  }
  return obj;
}
