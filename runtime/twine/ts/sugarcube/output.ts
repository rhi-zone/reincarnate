// HANDWRITTEN: This file is a temporary implementation placeholder. All exports
// will be replaced by code generated from IR bodies once implemented. Do not
// add new functionality here — implement it in the appropriate runtime_bodies.rs
// (or equivalent source-engine registration file) instead.

/** SugarCube output rendering.
 *
 * Passage code calls these methods to produce visible output. Content
 * is accumulated in a DocumentFragment buffer (flushing it to the page is
 * part of passage rendering, which is not implemented). A buffer stack supports nested content blocks
 * (link bodies, widget bodies, DOM macro targets). An element stack
 * tracks open HTML elements for proper nesting of structured HTML nodes.
 */

import type { DocumentFactory } from "../shared/render-root";
import type { SugarCubeRuntime } from "./runtime";

// HANDWRITTEN
export class SCOutput {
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

  /** `<<print>>` of a number or a boolean, as 2.36 `Util.stringFrom` converts it. 2.36 wikifies the
   *  text, which has no markup in it. */
  print(v: number | boolean): void {
    this.text(Number.isNaN(v) ? "[number NaN]" : String(v));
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

  /** Emit a line break. */
  break(): void {
    this.appendNode(this.doc.createElement("br"));
  }

  // --- Links ---

  /** Link markup without a setter: an external link or one that plays a passage
   *  (2.36 `Wikifier.createExternalLink`, `Wikifier.createInternalLink`). */
  link(text: string, passage: string): void {
    const exists = this.rt.Navigation.has(passage);
    const a = this.doc.createElement("a") as HTMLAnchorElement;
    if (!exists && isExternalLink(passage)) {
      a.setAttribute("target", "_blank");
      a.className = "link-external";
      a.textContent = text;
      a.setAttribute("href", passage);
      a.setAttribute("tabindex", "0");
    } else {
      a.setAttribute("data-passage", passage);
      a.className = exists ? "link-internal" : "link-broken";
      if (text) a.appendChild(this.doc.createTextNode(text));
      onAriaClick(a, () => this.rt.Navigation.goto(passage));
    }
    this.appendNode(a);
  }

  // --- Images ---

  /** Emit an inline image. */
  image(src: string): void {
    if (this.rt.Navigation.has(src) && this.rt.Navigation.getTags(src).includes("Twine.image")) {
      throw new Error("[output] images sourced from a Twine.image passage are not supported");
    }
    const img = this.doc.createElement("img") as HTMLImageElement;
    img.src = src;
    this.appendNode(img);
  }
}

/** 2.36 `Patterns.url` at the start of a line, or a character that passage names in links should
 *  not have; the caller has checked that no passage has the name. */
function isExternalLink(link: string): boolean {
  return /^(?:file|https?|mailto|ftp|javascript|irc|news|data):[^\s'"]+/im.test(link)
    || /[/.?#]/.test(link);
}

/** 2.36 `jQuery.fn.ariaClick` with `one` on an anchor: a click, or Enter or Space, runs `handler`
 *  once and leaves an anchor that is no link any more. */
function onAriaClick(a: HTMLAnchorElement, handler: () => void): void {
  a.setAttribute("role", "link");
  a.setAttribute("tabindex", "0");
  const onKeypress = (event: KeyboardEvent): void => {
    if (event.which === 13 || event.which === 32) {
      event.preventDefault();
      a.click();
    }
  };
  const onClick = (): void => {
    if (a.hasAttribute("disabled")) return;
    a.removeEventListener("keypress", onKeypress);
    a.removeEventListener("click", onClick);
    a.removeAttribute("role");
    a.removeAttribute("tabindex");
    handler();
  };
  a.addEventListener("keypress", onKeypress);
  a.addEventListener("click", onClick);
}
