// HANDWRITTEN: This file is a temporary implementation placeholder. All exports
// will be replaced by code generated from IR bodies once implemented. Do not
// add new functionality here — implement it in the appropriate runtime_bodies.rs
// (or equivalent source-engine registration file) instead.

/** Flash.Class — AVM2 class hierarchy operations. */

// HANDWRITTEN
export function constructSuper(_obj: unknown, ..._args: unknown[]): void {
  // In AVM2, ConstructSuper calls the parent class's constructor.
  // With JS prototypes, this is handled by `super()` in constructors.
  // When we're emitting flat functions, this is a no-op — the super
  // constructor ran at allocation time.
}
