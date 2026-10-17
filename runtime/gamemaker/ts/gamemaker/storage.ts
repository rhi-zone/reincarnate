// HANDWRITTEN: This file is a temporary implementation placeholder. All exports
// will be replaced by code generated from IR bodies once implemented. Do not
// add new functionality here — implement it in the appropriate runtime_bodies.rs
// (or equivalent source-engine registration file) instead.

/** GML ini file state. */

// HANDWRITTEN
export class StorageState {
  iniPath = "";
  iniContents: Record<string, Record<string, string>> = {};
  gameName = "";
}

