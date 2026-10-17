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
import type { PersistenceOpts } from "../platform";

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
   * Register all passage functions and start the story.
   *
   * Follows the same init pattern as Harlowe:
   * 1. Register all passages
   * 2. Navigate to the start passage
   */
  start(
    passageMap: Record<string, PassageFn>,
    startPassage: string,
    tagMap?: Record<string, string[]>,
    opts?: { root?: RenderRoot; persistence?: PersistenceOpts | undefined; sourceMap?: Record<string, string> | undefined },
  ): void {
    if (opts?.root) {
      this.Navigation.doc = opts.root.doc;
      this.Navigation.container = opts.root.container;
    }

    for (const [name, fn] of Object.entries(passageMap)) {
      this.Navigation.passages.set(name, fn);
    }
    if (tagMap) {
      for (const [name, tags] of Object.entries(tagMap)) {
        this.Navigation.passageTags.set(name, tags);
      }
    }
    if (opts?.sourceMap) {
      for (const [name, src] of Object.entries(opts.sourceMap)) {
        this.Engine.passageSources.set(name, src);
      }
    }

    // Harlowe saves the session to sessionStorage after every turn and resumes from it on any
    // later load in the same tab; the runtime keeps no session, so a reload or a back/forward
    // return (the detectable such loads) is refused rather than silently starting over.
    const nav = performance.getEntriesByType("navigation")[0] as PerformanceNavigationTiming | undefined;
    if (nav !== undefined && (nav.type === "reload" || nav.type === "back_forward")) {
      throw new Error("[harlowe] resuming the session after a reload or back/forward navigation is not implemented");
    }

    // Harlowe's session autosave and save slots are not implemented, so no persistence
    // configuration has an effect: any is refused.
    if (opts?.persistence !== undefined) {
      throw new Error("[harlowe] persistence configuration is not implemented (autosave, resume, save slots and history strategy have no effect)");
    }

    this.Navigation.goto(startPassage);
  }
}

// HANDWRITTEN
export function createHarloweRuntime(): HarloweRuntime {
  return new HarloweRuntime();
}
