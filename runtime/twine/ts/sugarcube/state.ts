// HANDWRITTEN: This file is a temporary implementation placeholder. All exports
// will be replaced by code generated from IR bodies once implemented. Do not
// add new functionality here — implement it in the appropriate runtime_bodies.rs
// (or equivalent source-engine registration file) instead.

/** SugarCube story variable state management.
 *
 * Two stores: storyVars ($-prefixed) and tempVars (_-prefixed).
 * History moments are not implemented (passage rendering refuses).
 */

// HANDWRITTEN
export class SCState {
  /** Story ($) variables — exposed for `State.variables` global alias. */
  readonly storyVars: Record<string, unknown> = {};
  /** Temporary (_) variables — exposed for `State.temporary` global alias. */
  readonly tempVars: Record<string, unknown> = {};

  /** Get a story or temp variable. */
  get(name: string): unknown {
    if (name.startsWith("_")) {
      return this.tempVars[name];
    }
    return this.storyVars[name];
  }

  /** Set a story or temp variable. */
  set(name: string, value: unknown): void {
    if (name.startsWith("_")) {
      this.tempVars[name] = value;
    } else {
      this.storyVars[name] = value;
    }
  }

  /** Delete a story or temp variable. */
  unset(name: string): void {
    if (name.startsWith("_")) {
      delete this.tempVars[name];
    } else {
      delete this.storyVars[name];
    }
  }
}
