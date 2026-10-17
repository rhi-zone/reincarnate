// HANDWRITTEN: This file is a temporary implementation placeholder. All exports
// will be replaced by code generated from IR bodies once implemented. Do not
// add new functionality here — implement it in the appropriate runtime_bodies.rs
// (or equivalent source-engine registration file) instead.

/** Harlowe navigation — passage registry, goto, display (include). */

import { HarloweContext, cancelTimers, departOldPassage } from "./context";
import type { HarloweRuntime } from "./runtime";
import type { DocumentFactory } from "../shared/render-root";

/** Passage function type — receives runtime and h context, returns void. */
// HANDWRITTEN
export type PassageFn = (rt: HarloweRuntime, h: HarloweContext) => void;

// HANDWRITTEN
export class HarloweNavigation {
  passages: Map<string, PassageFn> = new Map();
  passageTags: Map<string, string[]> = new Map();
  currentPassage = "";
  lastDepart: { name: string; duration?: string } | undefined;
  /** Document factory — defaults to global document. */
  doc: DocumentFactory = document;
  /** Container element for rendering passages (tw-story equivalent). */
  container: Element | ShadowRoot | null = null;
  /** Active (live:) timer IDs — tracked for cleanup on passage transition. */
  activeTimers: number[] = [];
  /** `Date.now()` at the moment the current passage began rendering — used by `(time:)`. */
  passageStartTime: number = 0;

  private rt: HarloweRuntime;

  constructor(rt: HarloweRuntime) {
    this.rt = rt;
  }

  /** Render a passage with full lifecycle. */
  renderPassage(target: string, fn: PassageFn): void {
    this.rt.State.clearTemps();
    this.currentPassage = target;
    this.passageStartTime = Date.now();
    cancelTimers(this.activeTimers);

    const doc = this.doc;
    const story = this.container ?? document.querySelector("tw-story");
    if (!story) throw new Error("[harlowe] no tw-story container");

    // Animate out old passage (or remove immediately if no depart transition).
    departOldPassage(story as Element, this.lastDepart, doc);
    this.lastDepart = undefined;

    // Create <tw-passage> with tags attribute
    const passage = doc.createElement("tw-passage");
    const tags = this.passageTags.get(target);
    if (tags && tags.length > 0) {
      passage.setAttribute("tags", tags.join(" "));
    }

    // Create <tw-sidebar> with undo/redo icons
    const sidebar = doc.createElement("tw-sidebar");
    const undoIcon = doc.createElement("tw-icon");
    undoIcon.setAttribute("tabindex", "0");
    undoIcon.setAttribute("title", "Undo");
    undoIcon.textContent = "\u21A9";
    undoIcon.addEventListener("click", () => this.undo());
    sidebar.appendChild(undoIcon);
    passage.appendChild(sidebar);

    story.appendChild(passage);

    const h = new HarloweContext(passage, this.rt, doc);
    try {
      fn(this.rt, h);
    } finally {
      h.closeAll();
    }
    // Capture depart transition for use when navigating away from this passage.
    this.lastDepart = h.departTransition;
  }

  /** Navigate to a passage by name. */
  goto(target: string): void {
    const fn = this.passages.get(target);
    if (!fn) {
      throw new Error(`[harlowe] passage not found: "${target}"`);
    }
    this.rt.State.pushMoment(target);
    this.renderPassage(target, fn);
  }

  /** Include (embed) another passage inline using the provided context. */
  display(passage: string, h: HarloweContext): void {
    const fn = this.passages.get(passage);
    if (!fn) {
      throw new Error(`[harlowe] passage not found for display: "${passage}"`);
    }
    fn(this.rt, h);
  }

  /** Get the current passage name. */
  current(): string {
    return this.currentPassage;
  }

  /** Check if a passage exists in the registry. */
  has(name: string): boolean {
    return this.passages.has(name);
  }

  /** Get a passage function by name. */
  getPassage(name: string): PassageFn | undefined {
    return this.passages.get(name);
  }

  /** Get the tags for a passage. */
  getTags(name: string): string[] {
    return this.passageTags.get(name) || [];
  }

  /** Get all passage names in the registry. */
  allPassages(): string[] {
    return Array.from(this.passages.keys());
  }

  undo(): void {
    const title = this.rt.State.popMoment();
    if (title === undefined) return;
    const pfn = this.passages.get(title);
    if (!pfn) throw new Error(`[harlowe] passage not found for undo: "${title}"`);
    this.renderPassage(title, pfn);
  }

  /** `(restart:)` — reload the page; Harlowe refuses it in the starting passage (the reload
   *  would restart the story there again). */
  restart(): void {
    if (this.rt.State.turns() <= 1) {
      throw new Error("[harlowe] I mustn't (restart:) the story in the starting passage.");
    }
    location.reload();
  }
}
