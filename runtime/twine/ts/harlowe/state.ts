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

import { type SaveableState, type HistoryStrategy, snapshotHistory, saveSlot, loadSlot, hasSlot } from "../platform";

// HANDWRITTEN
export class HarloweState implements SaveableState {
  storyVars: Record<string, unknown> = {};
  tempVars: Record<string, unknown> = {};
  itValue: unknown = undefined;
  private history: HistoryStrategy;

  constructor(history?: HistoryStrategy) {
    this.history = history ?? snapshotHistory();
  }

  // --- Variable accessors ---

  /** Get a story variable by name (without the $ prefix).
   *  Unset story variables read as 0 (Harlowe 3.3.5 engine: variable lookup on the story store). */
  get(name: string): unknown {
    return name in this.storyVars ? this.storyVars[name] : 0;
  }

  /** Set a story variable by name (without the $ prefix). */
  set(name: string, value: unknown): void {
    this.storyVars[name] = value;
    this.itValue = value;
  }

  /** Get the `it` keyword value (result of most recent expression). */
  get_it(): unknown {
    return this.itValue;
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

  historyLength(): number {
    return this.history.length;
  }

  hasVisited(title: string): boolean {
    return this.history.hasVisited(title);
  }

  visits(title: string): number {
    return this.history.countVisits(title);
  }

  currentPassage(): string | undefined {
    return this.history.peek();
  }

  /** `visits` keyword — visit count for the current passage. */
  current_visits(): number {
    const cur = this.history.peek();
    return cur ? this.history.countVisits(cur) : 0;
  }

  /** `turns` keyword — number of passage transitions so far. */
  turns(): number {
    return this.history.length;
  }

  historyTitles(): string[] {
    return this.history.titles();
  }

  forgetUndos(n: number): void {
    this.history.forgetUndos(n);
  }

  forgetVisits(): void {
    this.history.forgetVisits();
  }

  // --- Save slots (delegate to platform save service) ---

  /** Save current state to a named slot. Returns true on success. */
  saveSlot(name: string): boolean {
    return saveSlot(name);
  }

  /** Load state from a named slot. Returns passage title or undefined. */
  loadSlot(name: string): string | undefined {
    return loadSlot(name);
  }

  /** Check if a save slot exists. */
  hasSlot(name: string): boolean {
    return hasSlot(name);
  }

  // --- SaveableState implementation ---

  serialize(): string {
    return JSON.stringify({
      title: this.history.peek(),
      variables: this.storyVars,
    });
  }

  deserialize(data: string): string | undefined {
    const parsed = JSON.parse(data);
    for (const key of Object.keys(this.storyVars)) {
      delete this.storyVars[key];
    }
    Object.assign(this.storyVars, parsed.variables);
    // Reset history — a loaded save starts a fresh history from the restored passage
    this.history.forgetUndos(-1);
    if (parsed.title) {
      this.pushMoment(parsed.title);
    }
    return parsed.title;
  }
}
