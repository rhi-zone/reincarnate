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
import { PlatformBundle, diffHistory, snapshotHistory, localStorageBackend, debounced } from "../platform";
import type { PersistenceOpts } from "../platform";

// HANDWRITTEN
export class HarloweRuntime {
  readonly Platform: PlatformBundle;
  readonly State: HarloweState;
  readonly Navigation: HarloweNavigation;
  readonly Engine: HarloweEngine;
  readonly Audio: HarloweAudio;

  constructor(persistence?: PersistenceOpts) {
    this.Platform = new PlatformBundle();
    const history = persistence?.history === "diff"
      ? diffHistory()
      : snapshotHistory();
    this.State = new HarloweState(this.Platform, history);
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

    const p = opts?.persistence;

    // Wire persistence
    let backend = localStorageBackend();
    if (p?.debounce_ms) {
      backend = debounced(backend, p.debounce_ms);
    }
    this.Platform.initSave(
      this.State,
      backend,
      "reincarnate-harlowe-save-",
      p?.autosave,
    );

    // Try to resume from autosave (unless autosave is explicitly disabled or resume is "ignore")
    const autosave = p?.autosave !== false;
    const resume = p?.resume ?? "auto";
    if (resume === "prompt") throw new Error('[harlowe] persistence.resume "prompt" is not implemented');
    if (autosave && resume !== "ignore") {
      const resumed = this.Platform.tryResume();
      if (resumed) {
        const fn = this.Navigation.passages.get(resumed);
        if (!fn) throw new Error(`[harlowe] autosave refers to unknown passage: "${resumed}"`);
        this.Navigation.renderPassage(resumed, fn);
        return;
      }
    }

    this.Navigation.goto(startPassage);
  }
}

// HANDWRITTEN
export function createHarloweRuntime(): HarloweRuntime {
  return new HarloweRuntime();
}
