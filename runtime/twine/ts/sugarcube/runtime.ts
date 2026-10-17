// HANDWRITTEN: This file is a temporary implementation placeholder. All exports
// will be replaced by code generated from IR bodies once implemented. Do not
// add new functionality here — implement it in the appropriate runtime_bodies.rs
// (or equivalent source-engine registration file) instead.

/** SugarCube runtime — owns all mutable sub-objects.
 *
 * Multiple independent game instances can coexist on the same page,
 * each with its own SugarCubeRuntime. No module-level mutable state.
 */

import type { RenderRoot } from "../shared/render-root";
import type { PassageFn } from "./navigation";
import type { PersistenceOpts } from "../platform";
import { PlatformBundle, diffHistory, snapshotHistory } from "../platform";
import { SCState } from "./state";
import { SCEvents } from "./events";
import { SCOutput } from "./output";
import { SCMacro } from "./macro";
import { SCAudio } from "./audio";
import { SCDOM } from "./dom";
import { SCWidget } from "./widget";
import { SCNavigation } from "./navigation";
import { SCSetup } from "./setup";
import { SCEngine } from "./engine";
import { Wikifier } from "./wikifier";

// HANDWRITTEN
export class SugarCubeRuntime {
  readonly Platform: PlatformBundle;
  readonly Setup: SCSetup;
  readonly State: SCState;
  readonly Events: SCEvents;
  readonly Output: SCOutput;
  readonly Macro: SCMacro;
  readonly Audio: SCAudio;
  readonly DOM: SCDOM;
  readonly Widget: SCWidget;
  readonly Navigation: SCNavigation;
  readonly Engine: SCEngine;

  constructor(persistence?: PersistenceOpts) {
    this.Platform = new PlatformBundle();
    this.Setup = new SCSetup();
    Wikifier.setRuntime(this);
    const history = persistence?.history === "diff"
      ? diffHistory()
      : snapshotHistory();
    this.State = new SCState(history);
    this.Events = new SCEvents();
    this.Output = new SCOutput(this);
    this.Macro = new SCMacro(this);
    this.Audio = new SCAudio();
    this.DOM = new SCDOM(this);
    this.Widget = new SCWidget();
    this.Navigation = new SCNavigation(this);
    this.Engine = new SCEngine();
  }

  /**
   * Register all passage functions and start the story.
   *
   * Follows SugarCube's init order:
   * 1. Register all passages/widgets
   * 2. Run StoryInit passage (if it exists)
   * 3. Navigate to the explicit start passage (throws when none is given)
   */
  start(
    passageMap: Record<string, PassageFn>,
    startPassage?: string,
    tagMap?: Record<string, string[]>,
    opts?: { root?: RenderRoot; persistence?: PersistenceOpts | undefined },
  ): void {
    if (opts?.root) {
      this.Output.doc = opts.root.doc;
      this.Output.container = opts.root.container as Element;
    }

    for (const [name, fn] of Object.entries(passageMap)) {
      this.Navigation.passages.set(name, fn);
    }
    if (tagMap) {
      for (const [name, tags] of Object.entries(tagMap)) {
        this.Navigation.passageTags.set(name, tags);
      }
    }

    const p = opts?.persistence;
    if (p && (p.autosave === true || p.resume !== undefined || p.slot_count !== undefined || p.debounce_ms !== undefined)) {
      throw new Error("[runtime] autosave, resume, save slots and debounce persistence options are not implemented");
    }

    // Run StoryInit if it exists
    const storyInit = this.Navigation.passages.get("StoryInit");
    if (storyInit) {
      storyInit(this);
    }

    if (!startPassage) throw new Error("starting passage not selected");
    this.Navigation.goto(startPassage);

    this.Events.trigger(":storyready");
  }
}

// HANDWRITTEN
export function createSugarCubeRuntime(): SugarCubeRuntime {
  return new SugarCubeRuntime();
}
