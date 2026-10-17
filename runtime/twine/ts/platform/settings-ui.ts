// HANDWRITTEN: This file is a temporary implementation placeholder. All exports
// will be replaced by code generated from IR bodies once implemented. Do not
// add new functionality here — implement it in the appropriate runtime_bodies.rs
// (or equivalent source-engine registration file) instead.

/** Settings UI entry description. The settings form itself is not implemented. */

// HANDWRITTEN
export interface SettingUIEntry {
  name: string;
  type: "toggle" | "list" | "range";
  label: string;
  desc?: string;
  value: boolean | number | string;
  // list-specific
  list?: string[];
  // range-specific
  min?: number;
  max?: number;
  step?: number;
}
