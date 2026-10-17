// HANDWRITTEN: This file is a temporary implementation placeholder. All exports
// will be replaced by code generated from IR bodies once implemented. Do not
// add new functionality here — implement it in the appropriate runtime_bodies.rs
// (or equivalent source-engine registration file) instead.

/** Deployer-configurable persistence options (from reincarnate.json). */
// HANDWRITTEN
export interface PersistenceOpts {
  autosave?: boolean;
  resume?: "auto" | "prompt" | "ignore";
  history?: "snapshot" | "diff";
  slot_count?: number;
  debounce_ms?: number;
}
