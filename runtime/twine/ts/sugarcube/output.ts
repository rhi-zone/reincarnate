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

import { scheduleTimeout, cancelTimeout, scheduleInterval, cancelInterval } from "../platform";
import type { DocumentFactory } from "../shared/render-root";
import type { SugarCubeRuntime } from "./runtime";
import type { PassageFn } from "./navigation";

// --- Interfaces ---

interface LinkBlockContext {
  variant: "link";
  text: string;
  passage?: string;
}

interface TimedContext {
  delay: number;
}

interface RepeatContext {
  interval: number;
}

// HANDWRITTEN
export class SCOutput {
  nobrActive = false;
  bufferStack: DocumentFragment[] = [];
  elementStack: HTMLElement[] = [];
  private linkBlockStack: LinkBlockContext[] = [];
  private timedStack: TimedContext[] = [];
  private activeTimers: number[] = [];
  private repeatStack: RepeatContext[] = [];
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

  /** Print a value (<<print expr>>). */
  print(v: any): void {
    this.appendNode(this.doc.createTextNode(String(v)));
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

  /** Set a dynamic attribute on the most recently opened/emitted element. */
  set_attribute(name: string, value: any): void {
    let el: Element | null = null;
    if (this.elementStack.length > 0) {
      el = this.elementStack[this.elementStack.length - 1]!;
    } else {
      const buf = this.currentBuffer();
      el = buf.lastElementChild;
    }
    if (!el) throw new Error(`[output] set_attribute "${name}" without an element to apply it to`);
    el.setAttribute(name, String(value));
  }

  /** Emit a line break. Suppressed when nobr tag is active. */
  break(): void {
    if (this.nobrActive) return;
    this.appendNode(this.doc.createElement("br"));
  }

  // --- Links ---

  /** Emit a simple link (no body content). */
  link(text: string, passage?: string, setter?: PassageFn): void {
    const a = this.doc.createElement("a");
    a.textContent = text;
    if (passage || setter) {
      a.addEventListener("click", (e) => {
        e.preventDefault();
        if (setter) setter(this.rt);
        if (passage) {
          this.rt.Navigation.goto(passage);
        }
      });
    }
    this.appendNode(a);
  }

  // --- Images ---

  /** Emit an inline image. */
  image(src: string, link?: string): void {
    if (link !== undefined) {
      throw new Error("[output] linked images are not supported (2.36 distinguishes passage and external links)");
    }
    const img = this.doc.createElement("img") as HTMLImageElement;
    img.src = src;
    this.appendNode(img);
  }

  // --- Link blocks (<<link>> with body) ---

  /** Start a `<<link>>` block — push buffer for body content. Other variants differ from 2.36 and are refused. */
  link_block_start(variant: string, text: string, passage?: string): void {
    if (variant !== "link") {
      throw new Error(`[output] <<${variant}>> is not supported`);
    }
    this.linkBlockStack.push({ variant: "link", text, ...(passage !== undefined ? { passage } : {}) });
    this.pushBuffer();
  }

  /** End a `<<link>>` block. 2.36 evaluates the body on click for its effects only and discards its output. */
  link_block_end(): void {
    this.popBuffer();
    const ctx = this.linkBlockStack.pop();
    if (!ctx) throw new Error("[output] block end without a matching start");

    const a = this.doc.createElement("a");
    a.textContent = ctx.text;
    a.addEventListener("click", (e) => {
      e.preventDefault();
      if (ctx.passage) {
        this.rt.Navigation.goto(ctx.passage);
      }
    });
    this.appendNode(a);
  }

  // --- Timed/Repeat blocks ---

  /** Start a timed block. */
  timed_start(delay: string, transition?: string): void {
    if (transition !== undefined) throw new Error("[output] <<timed>> transition argument is not supported");
    this.timedStack.push({ delay: parseDelay(delay) });
    this.pushBuffer();
  }

  /** End a timed block — schedule content to appear after delay. */
  timed_end(): void {
    const body = this.popBuffer();
    const ctx = this.timedStack.pop();
    if (!ctx) throw new Error("[output] block end without a matching start");

    const container = this.doc.createElement("span");
    container.className = "macro-timed";
    container.style.display = "none";
    container.appendChild(body);
    this.appendNode(container);

    const id = scheduleTimeout(() => {
      container.style.display = "";
    }, ctx.delay);
    this.activeTimers.push(id);
  }

  /** Start a repeat block. */
  repeat_start(interval: string, transition?: string): void {
    if (transition !== undefined) throw new Error("[output] <<repeat>> transition argument is not supported");
    this.repeatStack.push({ interval: parseDelay(interval) });
    this.pushBuffer();
  }

  /** End a repeat block — append content at interval. */
  repeat_end(): void {
    const body = this.popBuffer();
    const ctx = this.repeatStack.pop();
    if (!ctx) throw new Error("[output] block end without a matching start");

    const container = this.doc.createElement("span");
    container.className = "macro-repeat";
    this.appendNode(container);

    const id = scheduleInterval(() => {
      container.appendChild(body.cloneNode(true));
    }, ctx.interval);
    this.activeTimers.push(id);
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

  /** Clear the #passages container and cancel any active timers. */
  clear(): void {
    const container = this.container ?? document.getElementById("passages");
    if (!container) throw new Error("[output] no #passages container");
    while (container.firstChild) {
      container.removeChild(container.firstChild);
    }
    for (const id of this.activeTimers) {
      cancelTimeout(id);
      cancelInterval(id);
    }
    this.activeTimers.length = 0;
    this.bufferStack.length = 0;
    this.elementStack.length = 0;
  }
}

// --- Helpers ---

/** SugarCube 2.36 `Util.fromCssTime`: a CSS time (`<number>s` or `<number>ms`), at least `Engine.minDomActionDelay` (40ms) for `<<timed>>`/`<<repeat>>`. */
const MIN_DOM_ACTION_DELAY_MS = 40;

function parseDelay(value: unknown): number {
  const m = /^([+-]?(?:\d*\.)?\d+)([Mm]?[Ss])$/.exec(String(value));
  if (!m) throw new SyntaxError(`invalid time value syntax: "${String(value)}"`);
  let ms = Number(m[1]);
  if (m[2]!.length === 1) ms *= 1000;
  if (!Number.isFinite(ms)) throw new RangeError(`invalid time value: "${String(value)}"`);
  return Math.max(MIN_DOM_ACTION_DELAY_MS, ms);
}
