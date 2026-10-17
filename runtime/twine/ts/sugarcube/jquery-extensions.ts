// HANDWRITTEN: This file is a temporary implementation placeholder. All exports
// will be replaced by code generated from IR bodies once implemented. Do not
// add new functionality here — implement it in the appropriate runtime_bodies.rs
// (or equivalent source-engine registration file) instead.

/** SugarCube-specific jQuery prototype extensions.
 *
 * Patches $.fn with methods that SugarCube adds to jQuery:
 * - .wiki(...markup) — wikify each source into a fragment and append it
 * - .wikiWithOptions(opts, ...markup) — same with Wikifier options
 *
 * `.ariaClick()`, `.ariaDisabled()`, `.ariaIsDisabled()` and the static
 * `$.wiki()`/`$.wikiWithOptions()` are not installed: the previous
 * `.ariaClick()` diverged from 2.36.1 (option set, namespaced delegated
 * jQuery handlers, `one`, disabled handling, `aria-pressed` toggling).
 *
 * Call installExtensions() after jQuery is on globalThis.
 */

import { Wikifier, type WikifierOptions } from "./wikifier";

// HANDWRITTEN
export function installExtensions(): void {
  const $ = (globalThis as any).jQuery;
  if (!$ || !$.fn) {
    throw new Error("[jquery-extensions] jQuery is not available on globalThis");
  }

  $.fn.wikiWithOptions = function (this: any, options: WikifierOptions | undefined, ...sources: string[]) {
    if (this.length === 0 || sources.length === 0) return this;
    const frag = Wikifier.rt.Output.doc.createDocumentFragment();
    for (const content of sources) {
      new Wikifier(frag, content, options);
    }
    this.append(frag);
    return this;
  };

  $.fn.wiki = function (this: any, ...sources: string[]) {
    return this.wikiWithOptions(undefined, ...sources);
  };
}
