// HANDWRITTEN: This file is a temporary implementation placeholder. All exports
// will be replaced by code generated from IR bodies once implemented. Do not
// add new functionality here — implement it in the appropriate runtime_bodies.rs
// (or equivalent source-engine registration file) instead.

/** Harlowe story variable state management.
 *
 * Two stores: storyVars ($-prefixed) persist across passages,
 * tempVars (_-prefixed) are cleared each passage transition.
 * Harlowe also tracks `it` — the result of the most recent expression.
 */

import { type HistoryStrategy, snapshotHistory } from "../platform";

// HANDWRITTEN
export class HarloweState {
  storyVars: Record<string, unknown> = {};
  tempVars: Record<string, unknown> = {};
  private history: HistoryStrategy = snapshotHistory();

  // --- Variable accessors ---

  /** Get a story variable by name (without the $ prefix).
   *  Unset story variables read as 0 (Harlowe 3.3.5 engine: variable lookup on the story store). */
  get(name: string): unknown {
    return name in this.storyVars ? this.storyVars[name] : 0;
  }

  /** Set a story variable by name (without the $ prefix). Harlowe stores a copy of an array,
   *  datamap or dataset, so that changing one variable never changes another; this runtime stores
   *  the reference, so collections cannot be stored. */
  set(name: string, value: unknown): void {
    if (Array.isArray(value) || value instanceof Map || value instanceof Set) {
      throw new Error(`[harlowe] storing ${value.constructor.name} in $${name} is not implemented (Harlowe stores a copy; this runtime would share the reference)`);
    }
    this.storyVars[name] = value;
  }

  /** Checked before every `(set: _name to value)`: Harlowe stores a copy of an array, datamap
   *  or dataset in a temp variable too, and the runtime's temp variables hold the reference. */
  check_temp_set(name: string, value: unknown): void {
    if (Array.isArray(value) || value instanceof Map || value instanceof Set) {
      throw new Error(`[harlowe] storing ${value.constructor.name} in _${name} is not implemented (Harlowe stores a copy; this runtime would share the reference)`);
    }
  }

  /**
   * Create a bind-ref descriptor for interactive macros like `(checkbox:)`,
   * `(dropdown:)`, `(cycling-link:)`, etc.
   * `isStory` = true for `$var`, false for `_var`.
   * `twoWay` = true for `2bind` (input pre-populated from current variable value).
   */
  bind_ref(name: string, isStory: boolean, twoWay: boolean): { get: () => unknown; set: (v: unknown) => void; twoWay: boolean } {
    const store = isStory ? this.storyVars : this.tempVars;
    return {
      get: () => {
        if (isStory) return this.get(name);
        if (!(name in store)) {
          throw new Error(`There isn't a temp variable named _${name} in this place.`);
        }
        return store[name];
      },
      set: (v: unknown) => {
        if (isStory) { this.set(name, v); } else { store[name] = v; }
      },
      twoWay,
    };
  }

  /** Clear all temp variables (called at start of each passage). */
  clearTemps(): void {
    for (const key of Object.keys(this.tempVars)) {
      delete this.tempVars[key];
    }
  }

  // --- History (delegated to strategy) ---

  pushMoment(title: string): void {
    this.history.push(title, this.storyVars);
  }

  popMoment(): string | undefined {
    const restored = this.history.pop();
    if (!restored) return undefined;
    for (const key of Object.keys(this.storyVars)) {
      delete this.storyVars[key];
    }
    Object.assign(this.storyVars, restored.vars);
    return restored.title;
  }

  currentPassage(): string | undefined {
    return this.history.peek();
  }

  /** `visits` keyword — visit count for the current passage. */
  current_visits(): number {
    const cur = this.history.peek();
    return cur ? this.history.countVisits(cur) : 0;
  }

  /** Whether the passage has been visited, the current visit included or not. */
  visited(passage: string, includesPresent: boolean): boolean {
    const present = !includesPresent && this.history.peek() === passage ? 1 : 0;
    return this.history.countVisits(passage) > present;
  }

  /** `turns` keyword — number of passage transitions so far. */
  turns(): number {
    return this.history.length;
  }
}
