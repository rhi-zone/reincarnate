// HANDWRITTEN: This file is a temporary implementation placeholder. All exports
// will be replaced by code generated from IR bodies once implemented. Do not
// add new functionality here — implement it in the appropriate runtime_bodies.rs
// (or equivalent source-engine registration file) instead.

/** Harlowe runtime — owns all mutable sub-objects.
 *
 * Multiple independent game instances can coexist on the same page,
 * each with its own HarloweRuntime. No module-level mutable state.
 */

import type { RenderRoot } from "../shared/render-root";
import type { PassageFn } from "./navigation";
import { HarloweState } from "./state";
import { HarloweNavigation } from "./navigation";
import { HarloweEngine } from "./engine";
import { HarloweAudio } from "./audio";

// HANDWRITTEN
export class HarloweRuntime {
  readonly State: HarloweState;
  readonly Navigation: HarloweNavigation;
  readonly Engine: HarloweEngine;
  readonly Audio: HarloweAudio;

  constructor() {
    this.State = new HarloweState();
    this.Navigation = new HarloweNavigation(this);
    this.Engine = new HarloweEngine(this);
    this.Audio = new HarloweAudio();
  }

  /**
   * Harlowe saves the session to sessionStorage after every turn and resumes from it on any
   * later load in the same tab. A plain navigation to the page cannot be told apart from a
   * first load, so a runtime that started would silently begin a fresh session where Harlowe
   * would resume; it does not start.
   */
  start(
    _passageMap: Record<string, PassageFn>,
    _startPassage: string,
    _tagMap?: Record<string, string[]>,
    _opts?: { root?: RenderRoot; sourceMap?: Record<string, string> | undefined },
  ): never {
    throw new Error("[harlowe] starting is not supported: Harlowe resumes its session from sessionStorage on later loads in the same tab, which this runtime does not implement");
  }
}

// HANDWRITTEN
export function createHarloweRuntime(): HarloweRuntime {
  return new HarloweRuntime();
}
