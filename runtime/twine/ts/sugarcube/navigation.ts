// HANDWRITTEN: This file is a temporary implementation placeholder. All exports
// will be replaced by code generated from IR bodies once implemented. Do not
// add new functionality here — implement it in the appropriate runtime_bodies.rs
// (or equivalent source-engine registration file) instead.

/** SugarCube navigation — passage registry, goto/back/return/include. */

import type { SugarCubeRuntime } from "./runtime";

/** Passage function signature: receives the runtime instance. */
// HANDWRITTEN
export type PassageFn = (rt: SugarCubeRuntime) => void;

// HANDWRITTEN
export class SCNavigation {
  passages: Map<string, PassageFn> = new Map();
  passageTags: Map<string, string[]> = new Map();

  private rt: SugarCubeRuntime;

  constructor(rt: SugarCubeRuntime) {
    this.rt = rt;
  }

  /** 2.36 `Engine.play` is not implemented: it creates the history moment after
   *  `:passageinit`, discards PassageReady/PassageDone output, renders into a
   *  `div.passage` carrying id/`data-passage`/`data-tags` (also set on body and
   *  html), passes `content` and a `Passage` to every event, fires `:passagedisplay`
   *  before `:passageend`, applies `nobr` through passage text processing,
   *  handles transitions, display titles, scrolling, tabindex and autosave. */
  private renderPassage(_target: string, _fn: PassageFn): never {
    throw new Error("SugarCube Engine.play (passage rendering) is not implemented by the runtime");
  }

  /** Navigate to a passage by name. */
  goto(target: string): void {
    const fn = this.passages.get(target);
    if (!fn) {
      throw new Error(`[navigation] passage not found: "${target}"`);
    }
    this.renderPassage(target, fn);
  }

  /** `<<back>>`/`Engine.backward`: 2.36 moves within the retained history (so `forward` can undo it) and commits the save; neither is implemented. */
  back(): never {
    throw new Error("SugarCube Engine.backward is not implemented by the runtime");
  }

  /** `<<include>>` with a passage name. 2.36 also takes a link object and a wrapper
   *  element argument (neither implemented) and wikifies `passage.processText()`,
   *  which rewrites `nobr` and `Twine.image` passages; those are refused. */
  include(passage: string): void {
    if (typeof passage !== "string") {
      throw new Error("[navigation] <<include>> of a non-string (link object) is not supported");
    }
    const fn = this.passages.get(passage);
    if (!fn) {
      throw new Error(`[navigation] passage not found for include: "${passage}"`);
    }
    const tags = this.getTags(passage);
    if (tags.includes("nobr") || tags.includes("Twine.image")) {
      throw new Error(`[navigation] <<include>> of a nobr or Twine.image passage is not supported: "${passage}"`);
    }
    fn(this.rt);
  }

  /** Check if a passage exists in the registry. */
  has(name: string): boolean {
    return this.passages.has(name);
  }

  /** Get the tags for a passage. */
  getTags(name: string): string[] {
    return this.passageTags.get(name) || [];
  }
}
