// HANDWRITTEN: This file is a temporary implementation placeholder. All exports
// will be replaced by code generated from IR bodies once implemented. Do not
// add new functionality here — implement it in the appropriate runtime_bodies.rs
// (or equivalent source-engine registration file) instead.

/** SugarCube output rendering.
 *
 * Passage code calls these methods to produce visible output. Content
 * is accumulated in a DocumentFragment buffer, then flushed to the
 * #passages container. A buffer stack supports nested content blocks
 * (link bodies, widget bodies, DOM macro targets). An element stack
 * tracks open HTML elements for proper nesting of structured HTML nodes.
 */

import type { DocumentFactory } from "../shared/render-root";
import type { SugarCubeRuntime } from "./runtime";
import type { PassageFn } from "./navigation";

// HANDWRITTEN
export class SCOutput {
  nobrActive = false;
  bufferStack: DocumentFragment[] = [];
  elementStack: HTMLElement[] = [];
  /** Document factory — defaults to global document. */
  doc: DocumentFactory = document;
  /** Passages container element — defaults to document.getElementById("passages"). */
  container: Element | null = null;

  private rt: SugarCubeRuntime;

  constructor(rt: SugarCubeRuntime) {
    this.rt = rt;
  }

  // --- nobr ---

  /** Set the nobr (no line break) flag. When active, break() is suppressed. */
  setNobr(active: boolean): void {
    this.nobrActive = active;
  }

  // --- Buffer stack ---

  private currentBuffer(): DocumentFragment {
    if (this.bufferStack.length === 0) {
      this.bufferStack.push(this.doc.createDocumentFragment());
    }
    return this.bufferStack[this.bufferStack.length - 1]!;
  }

  /** Push a new output buffer for nested content. */
  pushBuffer(): DocumentFragment {
    const frag = this.doc.createDocumentFragment();
    this.bufferStack.push(frag);
    return frag;
  }

  /** Pop and return the top buffer. */
  popBuffer(): DocumentFragment {
    const frag = this.bufferStack.pop();
    if (frag === undefined) throw new Error("[output] popBuffer without a matching pushBuffer");
    return frag;
  }

  // --- Element stack ---

  private appendNode(node: Node): void {
    if (this.elementStack.length > 0) {
      this.elementStack[this.elementStack.length - 1]!.appendChild(node);
    } else {
      this.currentBuffer().appendChild(node);
    }
  }

  // --- Core output functions ---

  /** Emit plain text. */
  text(s: string): void {
    this.appendNode(this.doc.createTextNode(s));
  }

  /** `<<print>>` and `$var` interpolation: 2.36 converts with `Util.stringFrom` and wikifies the result; neither is implemented. */
  print(_v: unknown): never {
    throw new Error("[output] <<print>> and variable interpolation are not supported (2.36 wikifies the stringified value)");
  }

  // --- Structured HTML element functions ---

  /** Open an HTML element, push onto element stack. */
  open_element(tag: string, ...attrs: string[]): void {
    const el = this.doc.createElement(tag);
    for (let i = 0; i < attrs.length; i += 2) {
      el.setAttribute(attrs[i]!, attrs[i + 1]!);
    }
    this.appendNode(el);
    this.elementStack.push(el);
  }

  /** Close the current open element (pop from element stack). */
  close_element(): void {
    this.elementStack.pop();
  }

  /** Emit a void/self-closing HTML element (no push). */
  void_element(tag: string, ...attrs: string[]): void {
    const el = this.doc.createElement(tag);
    for (let i = 0; i < attrs.length; i += 2) {
      el.setAttribute(attrs[i]!, attrs[i + 1]!);
    }
    this.appendNode(el);
  }

  /** `@attr` on an HTML tag is not supported: after a void element the element stack no longer holds the element the attribute belongs to. */
  set_attribute(_name: string, _value: unknown): never {
    throw new Error("[output] dynamic @attr attributes are not supported");
  }

  /** Emit a line break. Suppressed when nobr tag is active. */
  break(): void {
    if (this.nobrActive) return;
    this.appendNode(this.doc.createElement("br"));
  }

  // --- Links ---

  /** 2.36 builds internal links with `data-passage`, `link-internal`/`link-broken`/`link-visited` classes and `ariaClick`; none is implemented. */
  link(_text: string, _passage?: string, _setter?: PassageFn): never {
    throw new Error("[output] links are not supported (2.36 internal links carry data-passage, link classes and ariaClick)");
  }

  // --- Images ---

  /** Emit an inline image. */
  image(src: string, link?: string): void {
    if (link !== undefined) {
      throw new Error("[output] linked images are not supported (2.36 distinguishes passage and external links)");
    }
    if (this.rt.Navigation.has(src) && this.rt.Navigation.getTags(src).includes("Twine.image")) {
      throw new Error("[output] images sourced from a Twine.image passage are not supported");
    }
    const img = this.doc.createElement("img") as HTMLImageElement;
    img.src = src;
    this.appendNode(img);
  }

  // --- Link, timed and repeat blocks ---

  /** `<<link>>` with a body: 2.36 runs the body on click and builds an `ariaClick` anchor with link classes; none is implemented. */
  link_block_start(_variant: string, _text: string, _passage?: string): never {
    throw new Error("[output] <<link>> blocks are not supported");
  }

  link_block_end(): never {
    throw new Error("[output] <<link>> blocks are not supported");
  }

  /** `<<timed>>`: 2.36 wikifies and inserts the content when the timer fires, with `<<next>>`, transitions and timer registration; none is implemented. */
  timed_start(_delay: string, _transition?: string): never {
    throw new Error("[output] <<timed>> is not supported");
  }

  timed_end(): never {
    throw new Error("[output] <<timed>> is not supported");
  }

  /** `<<repeat>>`: 2.36 wikifies the content afresh on every tick, with `<<stop>>`; not implemented. */
  repeat_start(_interval: string, _transition?: string): never {
    throw new Error("[output] <<repeat>> is not supported");
  }

  repeat_end(): never {
    throw new Error("[output] <<repeat>> is not supported");
  }

  /** `<<type>>` differs from 2.36 (cursor, skip key, per-character wikification) and is refused. */
  type_start(_speed: string): never {
    throw new Error("[output] <<type>> is not supported");
  }

  // --- Flush/Clear ---

  /** Flush the output buffer to #passages. */
  flush(): void {
    const container = this.container ?? document.getElementById("passages");
    if (!container) throw new Error("[output] no #passages container");
    while (this.bufferStack.length > 0) {
      const buf = this.bufferStack.shift()!;
      container.appendChild(buf);
    }
  }

  /** Clear the #passages container. */
  clear(): void {
    const container = this.container ?? document.getElementById("passages");
    if (!container) throw new Error("[output] no #passages container");
    while (container.firstChild) {
      container.removeChild(container.firstChild);
    }
    this.bufferStack.length = 0;
    this.elementStack.length = 0;
  }
}
