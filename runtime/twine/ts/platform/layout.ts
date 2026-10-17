// HANDWRITTEN: This file is a temporary implementation placeholder. All exports
// will be replaced by code generated from IR bodies once implemented. Do not
// add new functionality here — implement it in the appropriate runtime_bodies.rs
// (or equivalent source-engine registration file) instead.

/** Browser layout — UIBar is not implemented; every operation refuses. */

// HANDWRITTEN
export class LayoutManager {
  stowSidebar(): void {
    throw new Error("[platform] UIBar stow is not implemented");
  }

  unstowSidebar(): void {
    throw new Error("[platform] UIBar unstow is not implemented");
  }

  destroySidebar(): void {
    throw new Error("[platform] UIBar destroy is not implemented");
  }
}
