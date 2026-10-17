// HANDWRITTEN: This file is a temporary implementation placeholder. All exports
// will be replaced by code generated from IR bodies once implemented. Do not
// add new functionality here — implement it in the appropriate runtime_bodies.rs
// (or equivalent source-engine registration file) instead.

/** HarloweContext — hyperscript-style content emission for Harlowe passages.
 *
 * Passage functions receive an `h: HarloweContext` parameter and produce
 * output via method calls: `h.text("Hello")`, `h.em(h.strong("world"))`,
 * `h.link("Go", "Next")`. No intermediate ContentNode tree — methods
 * create and append DOM elements directly.
 *
 * Nesting convention:
 * - Return-value style: `h.em(h.strong("world"))` — inner appends first,
 *   outer moves it via appendChild (DOM move semantics).
 * - Callback style: `h.em(() => { h.text("a"); h.strong("b"); })` — for
 *   complex nesting with multiple sequential children.
 * - String children: `h.em("hello")` — shorthand for text node.
 */

import type { HarloweRuntime } from "./runtime";
import { scheduleInterval, cancelInterval } from "../platform";
import type { DocumentFactory } from "../shared/render-root";

// Re-export Changer type so engine.ts and other modules can import from here.
// HANDWRITTEN
export interface Changer {
  name: string;
  args: unknown[];
}

/** A child argument to an element method. */
type Child = Node | string | (() => void);

// --- Color resolution ---

const HARLOWE_COLORS: Record<string, [number, number, number]> = {
  red: [0xe6, 0x19, 0x19],
  orange: [0xe6, 0x80, 0x19],
  yellow: [0xe5, 0xe6, 0x19],
  lime: [0x80, 0xe6, 0x19],
  green: [0x19, 0xe6, 0x19],
  aqua: [0x19, 0xe5, 0xe6],
  cyan: [0x19, 0xe5, 0xe6],
  blue: [0x19, 0x7f, 0xe6],
  navy: [0x19, 0x19, 0xe6],
  purple: [0x7f, 0x19, 0xe6],
  magenta: [0xe6, 0x19, 0xe5],
  fuchsia: [0xe6, 0x19, 0xe5],
  white: [0xff, 0xff, 0xff],
  black: [0x00, 0x00, 0x00],
  grey: [0x88, 0x88, 0x88],
  gray: [0x88, 0x88, 0x88],
};

function blendColors(a: [number, number, number], b: [number, number, number]): [number, number, number] {
  return [
    Math.min(Math.round((a[0] + b[0]) * 0.6), 255),
    Math.min(Math.round((a[1] + b[1]) * 0.6), 255),
    Math.min(Math.round((a[2] + b[2]) * 0.6), 255),
  ];
}

/** Text for a printed value: strings, numbers and booleans, and arrays and datasets of them,
 *  as Harlowe prints them. */
function printable(v: unknown): string {
  if (typeof v === "string" || typeof v === "number" || typeof v === "boolean") return String(v);
  if (Array.isArray(v)) return v.map(printable).join(",");
  if (v instanceof Set) return Array.from(v).map(printable).join(",");
  const what = v === null ? "null" : typeof v === "object" ? (v as object).constructor.name : typeof v;
  throw new Error(`[harlowe] printing a value of type ${what} is not implemented`);
}

/** Hex colour strings (`#fff`, `#ffffff`), as Harlowe's `isHexString` accepts them. */
const HEX_COLOUR = /^#(?:[\da-fA-F]{3}|[\da-fA-F]{6})$/;
/** CSS `rgb()`/`hsl()` strings, as Harlowe's `isCSS3Function` accepts them. */
const CSS3_COLOUR_FUNCTION = /^(?:rgb|hsl)a?\(\s*\d+(?:\.\d+)?\s*,\s*\d+(?:\.\d+)?%?\s*,\s*\d+(?:\.\d+)?%?(?:,\s*\d+(?:\.\d+)?\s*)?\)$/;

/** Resolve a colour: a Harlowe colour name (or `+` composition of names), `transparent`, a hex
 *  string or a CSS3 colour function. Harlowe also accepts any other CSS colour name, and turns an
 *  unrecognised string into silver; neither is implemented, so any other string throws. */
function resolveColor(value: string): string {
  const s = value.trim().toLowerCase();
  if (s === "transparent") return "transparent";
  if (HEX_COLOUR.test(value) || CSS3_COLOUR_FUNCTION.test(value)) return value;
  const parts = s.split("+");
  let acc: [number, number, number] | undefined;
  for (const part of parts) {
    const rgb = Object.prototype.hasOwnProperty.call(HARLOWE_COLORS, part.trim()) ? HARLOWE_COLORS[part.trim()] : undefined;
    if (!rgb) throw new Error(`[harlowe] colour "${value}" is not implemented`);
    acc = acc ? blendColors(acc, rgb) : rgb;
  }
  return `rgb(${acc![0]}, ${acc![1]}, ${acc![2]})`;
}

// --- Transition animation support ---

/** The transition names Harlowe's CSS defines and this runtime implements. `instant` (no animation)
 *  and `zoom` (animates from the mouse position) are not implemented. */
const TRANSITION_NAMES = new Set([
  "dissolve", "fade", "rumble", "shudder", "pulse", "flicker", "slideleft", "slideright",
  "slideup", "slidedown", "fadeleft", "faderight", "fadeup", "fadedown", "blur",
]);

/** Normalize a transition name to match Harlowe's CSS selectors (strip hyphens/underscores, lowercase). */
function normalizeT8n(name: string): string {
  const n = name.toLowerCase().replace(/[-_]/g, "");
  if (!TRANSITION_NAMES.has(n)) {
    throw new Error(`[harlowe] transition "${name}" is not implemented`);
  }
  return n;
}

/** Create a <tw-transition-container> wrapping the given element's children. */
function wrapInTransitionContainer(parent: HTMLElement, name: string, doc: DocumentFactory = document): void {
  const container = doc.createElement("tw-transition-container") as HTMLElement;
  container.setAttribute("data-t8n", normalizeT8n(name));
  container.classList.add("transition-in");
  while (parent.firstChild) {
    container.appendChild(parent.firstChild);
  }
  parent.appendChild(container);
  container.addEventListener("animationend", () => {
    while (container.firstChild) {
      parent.insertBefore(container.firstChild, container);
    }
    container.remove();
  }, { once: true });
}

// --- Alignment resolution ---

/** Alignment arrows as Harlowe's `(align:)` accepts them. Harlowe also gives the aligned element
 *  `max-width`, `margin-left` and `display: inline-block` styles, which are not implemented. */
function resolveAlign(value: string): string {
  if (!/^(==+>|<=+|=+><=+|<==+>)$/.test(value)) {
    throw new Error(`[harlowe] (align:) requires an alignment arrow ("==>", "<==", "==><=" etc.), not "${value}"`);
  }
  const centre = value.indexOf("><");
  if (centre !== -1) {
    // Harlowe offsets a centred block by `round(centre / (length - 2) * 50)` percent; only the
    // symmetric arrow (25) is a plain centring.
    if (Math.round(centre / (value.length - 2) * 50) !== 25) {
      throw new Error(`[harlowe] (align:) "${value}" is an off-centre alignment, which is not implemented`);
    }
    return "center";
  }
  if (value.startsWith("<") && value.endsWith(">")) return "justify";
  if (value.includes(">")) return "right";
  return "left";
}

// --- Changer application ---

function requireArg<T>(changer: Changer, type: "string" | "number"): T {
  const v = changer.args[0];
  if (changer.args.length !== 1 || typeof v !== type) {
    throw new Error(`[harlowe] changer "${changer.name}" requires one ${type}`);
  }
  return v as T;
}

function applyChanger(el: HTMLElement, changer: Changer, doc: DocumentFactory = document): void {
  switch (changer.name) {
    case "color":
    case "colour":
      el.style.color = resolveColor(requireArg<string>(changer, "string"));
      break;
    case "background":
      el.style.backgroundColor = resolveColor(requireArg<string>(changer, "string"));
      break;
    case "text-style": {
      // Only the styles whose CSS is identical to Harlowe's are implemented.
      const style = requireArg<string>(changer, "string");
      switch (style) {
        case "bold": el.style.fontWeight = "bold"; break;
        case "italic": el.style.fontStyle = "italic"; break;
        case "underline": el.style.textDecoration = "underline"; break;
        case "strike": el.style.textDecoration = "line-through"; break;
        case "mark": el.style.backgroundColor = "hsla(60, 100%, 50%, 0.6)"; break;
        case "condense": el.style.letterSpacing = "-0.08em"; break;
        case "expand": el.style.letterSpacing = "0.1em"; break;
        case "mirror": el.style.transform = "scaleX(-1)"; el.style.display = "inline-block"; break;
        case "upside-down": el.style.transform = "scaleY(-1)"; el.style.display = "inline-block"; break;
        default: throw new Error(`[harlowe] (text-style:) "${style}" is not implemented`);
      }
      break;
    }
    case "font":
      el.style.fontFamily = requireArg<string>(changer, "string");
      break;
    case "align":
      el.style.textAlign = resolveAlign(requireArg<string>(changer, "string"));
      break;
    case "opacity": {
      const opacity = requireArg<number>(changer, "number");
      if (opacity < 0 || opacity > 1) {
        throw new Error(`[harlowe] (opacity:) requires a number from 0 to 1, got ${opacity}`);
      }
      el.style.opacity = String(opacity);
      break;
    }
    case "css":
      el.setAttribute("style", (el.getAttribute("style") || "") + ";" + requireArg<string>(changer, "string"));
      break;
    case "hover-style": {
      const hoverChanger = changer.args[0];
      if (!isChangerValue(hoverChanger)) {
        throw new Error("[harlowe] (hover-style:) requires a single changer");
      }
      const saved = new Map<string, string>();
      el.addEventListener("mouseenter", () => {
        const probe = doc.createElement("span");
        applyChanger(probe, hoverChanger, doc);
        for (let i = 0; i < probe.style.length; i++) {
          const prop = probe.style[i]!;
          saved.set(prop, el.style.getPropertyValue(prop));
          el.style.setProperty(prop, probe.style.getPropertyValue(prop));
        }
      });
      el.addEventListener("mouseleave", () => {
        for (const [prop, val] of saved) {
          el.style.setProperty(prop, val);
        }
        saved.clear();
      });
      break;
    }
    default:
      throw new Error(`[harlowe] changer "${changer.name}" is not implemented`);
  }
}

function isChangerValue(v: unknown): v is Changer {
  return v != null && typeof v === "object" && !Array.isArray(v) && typeof (v as Changer).name === "string" && Array.isArray((v as Changer).args);
}

interface TransitionInfo { arrive?: string; depart?: string }

function applyChangers(el: HTMLElement, changers: Changer | Changer[], populate?: () => void, doc: DocumentFactory = document): TransitionInfo {
  const t: TransitionInfo = {};
  const list = Array.isArray(changers) ? changers : [changers];
  for (const c of list) {
    if (c.name === "transition") {
      t.arrive = requireArg<string>(c, "string");
    } else if (c.name === "transition-depart") {
      t.depart = requireArg<string>(c, "string");
    } else {
      applyChanger(el, c, doc);
    }
  }
  if (populate) populate();
  if (t.arrive) wrapInTransitionContainer(el, t.arrive, doc);
  return t;
}

// --- Timer management ---

/** Cancel all active (live:) timers in the given timer list. */
// HANDWRITTEN
export function cancelTimers(timers: number[]): void {
  for (const id of timers) {
    cancelInterval(id);
  }
  timers.length = 0;
}

/** Animate out old passages with the given depart transition, or remove immediately. */
// HANDWRITTEN
export function departOldPassage(story: Element, depart?: { name: string }, doc: DocumentFactory = document): void {
  if (!depart) {
    while (story.firstChild) story.removeChild(story.firstChild);
    return;
  }
  const oldPassages = story.querySelectorAll(":scope > tw-passage");
  for (const passage of oldPassages) {
    const container = doc.createElement("tw-transition-container") as HTMLElement;
    container.setAttribute("data-t8n", normalizeT8n(depart.name));
    container.classList.add("transition-out");
    story.insertBefore(container, passage);
    container.appendChild(passage);
    container.addEventListener("animationend", () => container.remove(), { once: true });
  }
}

// --- HarloweContext ---

// HANDWRITTEN
export class HarloweContext {
  private containerStack: (Element | DocumentFragment)[];
  private prevBr = false;
  private rt: HarloweRuntime;

  /** Document-like factory for creating DOM nodes. */
  doc: DocumentFactory;

  /** Depart transition set by (transition-depart:) changers during this render. */
  departTransition?: { name: string };

  /** When true, signals the enclosing (live:) interval to stop. */
  stopLive = false;

  constructor(container: Element | DocumentFragment, rt: HarloweRuntime, doc?: DocumentFactory) {
    this.containerStack = [container];
    this.rt = rt;
    this.doc = doc ?? (container instanceof Element ? container.ownerDocument : document);
  }

  /** Current container (top of stack). */
  private current(): Element | DocumentFragment {
    return this.containerStack[this.containerStack.length - 1]!;
  }

  /** Push a new container onto the stack. */
  private push(el: Element | DocumentFragment): void {
    this.containerStack.push(el);
  }

  /** Pop the current container from the stack. */
  private pop(): void {
    if (this.containerStack.length <= 1) {
      throw new Error("[harlowe] cannot close the root container");
    }
    this.containerStack.pop();
  }

  /** Close all open containers (safety net for early exit). */
  closeAll(): void {
    while (this.containerStack.length > 1) {
      this.containerStack.pop();
    }
  }

  // --- Child processing ---

  /** Append children to an element. */
  private appendChildren(parent: Element, children: Child[]): void {
    for (const child of children) {
      if (typeof child === "string") {
        parent.appendChild(this.doc.createTextNode(child));
      } else if (typeof child === "function") {
        this.push(parent);
        child();
        this.pop();
      } else if (child instanceof Node) {
        parent.appendChild(child);
      } else {
        throw new Error(`[harlowe] cannot use ${typeof child} as hook content`);
      }
    }
  }

  // --- Content methods ---

  /** Create and append a text node. */
  text(s: string): Node {
    const node = this.doc.createTextNode(s);
    this.current().appendChild(node);
    this.prevBr = false;
    return node;
  }

  /** Create and append a <br> or <tw-consecutive-br>. */
  br(): Node {
    if (this.prevBr) {
      const el = this.doc.createElement("tw-consecutive-br");
      this.current().appendChild(el);
      return el;
    }
    const el = this.doc.createElement("br");
    this.current().appendChild(el);
    this.prevBr = true;
    return el;
  }

  /** Create and append an <hr>. */
  hr(): Node {
    const el = this.doc.createElement("hr");
    this.current().appendChild(el);
    return el;
  }

  /** Create and append an <img>. */
  img(src: string): Node {
    const el = this.doc.createElement("img") as HTMLImageElement;
    el.src = src;
    this.current().appendChild(el);
    return el;
  }

  /** Generic void element (no children). */
  voidEl(tag: string, ...attrs: string[]): Node {
    if (attrs.length % 2 !== 0) {
      throw new Error(`[harlowe] <${tag}> attributes must be name/value pairs, got ${attrs.length} value(s)`);
    }
    const el = this.doc.createElement(tag);
    for (let i = 0; i + 1 < attrs.length; i += 2) {
      el.setAttribute(attrs[i]!, attrs[i + 1]!);
    }
    this.current().appendChild(el);
    return el;
  }

  /** Generic element with children. */
  el(tag: string, ...children: Child[]): Node {
    const el = this.doc.createElement(tag);
    this.appendChildren(el, children);
    this.current().appendChild(el);
    this.prevBr = false;
    return el;
  }

  /** <strong> */
  strong(...children: Child[]): Node { return this.el("strong", ...children); }
  /** <em> */
  em(...children: Child[]): Node { return this.el("em", ...children); }
  /** <del> */
  del(...children: Child[]): Node { return this.el("del", ...children); }
  /** <sup> */
  sup(...children: Child[]): Node { return this.el("sup", ...children); }
  /** <sub> */
  sub(...children: Child[]): Node { return this.el("sub", ...children); }

  // --- Interactive elements ---

  /** Passage navigation link (or broken link if passage doesn't exist). */
  link(text: string, passage: string): Node {
    if (!this.rt.Navigation.has(passage)) {
      const el = this.doc.createElement("tw-broken-link") as HTMLElement;
      el.textContent = text;
      el.setAttribute("passage-name", passage);
      this.current().appendChild(el);
      this.prevBr = false;
      return el;
    }
    const el = this.doc.createElement("tw-link") as HTMLElement;
    el.setAttribute("tabindex", "0");
    el.textContent = text;
    el.addEventListener("click", () => this.rt.Navigation.goto(passage));
    el.addEventListener("keydown", (e) => {
      if (e.key === "Enter") this.rt.Navigation.goto(passage);
    });
    this.current().appendChild(el);
    this.prevBr = false;
    return el;
  }

  /** Link with callback (replaces itself with callback output). */
  linkCb(text: string, cb: (h: HarloweContext) => void): Node {
    const el = this.doc.createElement("tw-link") as HTMLElement;
    el.setAttribute("tabindex", "0");
    el.textContent = text;
    const doc = this.doc;
    const rt = this.rt;
    const handler = () => {
      const frag = doc.createDocumentFragment();
      const subH = new HarloweContext(frag, rt, doc);
      try {
        cb(subH);
      } finally {
        subH.closeAll();
      }
      el.replaceWith(frag);
    };
    el.addEventListener("click", handler);
    el.addEventListener("keydown", (e) => {
      if (e.key === "Enter") handler();
    });
    this.current().appendChild(el);
    this.prevBr = false;
    return el;
  }

  /** Timed content — runs callback every `interval` milliseconds, replacing content each time. */
  live(interval: number, cb: (h: HarloweContext) => void): Node {
    if (typeof interval !== "number" || !(interval > 0)) {
      throw new Error(`[harlowe] (live:) requires a positive number of milliseconds, got ${String(interval)}`);
    }
    const expr = this.doc.createElement("tw-expression") as HTMLElement;
    expr.setAttribute("type", "macro");
    expr.setAttribute("name", "live");
    const hook = this.doc.createElement("tw-hook");
    expr.appendChild(hook);
    this.current().appendChild(expr);
    this.prevBr = false;
    const doc = this.doc;
    const rt = this.rt;
    const timers = rt.Navigation.activeTimers;
    const id = scheduleInterval(() => {
      hook.innerHTML = "";
      const subH = new HarloweContext(hook, rt, doc);
      try {
        cb(subH);
      } finally {
        subH.closeAll();
      }
      if (subH.stopLive) {
        cancelInterval(id);
      }
    }, interval);
    timers.push(id);
    return expr;
  }

  /** Print a value as text. Harlowe prints datamaps as tables and other values (changers,
   *  colours) in ways that are not implemented, so anything but strings, numbers, booleans and
   *  arrays/datasets of them throws. */
  printVal(v: unknown): Node {
    const node = this.doc.createTextNode(printable(v));
    this.current().appendChild(node);
    this.prevBr = false;
    return node;
  }

  /** Display (embed) another passage inline. */
  displayPassage(name: string): void {
    const include = this.doc.createElement("tw-include") as HTMLElement;
    include.setAttribute("passage", name);
    this.current().appendChild(include);
    this.prevBr = false;
    const subH = new HarloweContext(include, this.rt, this.doc);
    this.rt.Navigation.display(name, subH);
    subH.closeAll();
  }

  // --- Styled content ---

  /** Apply a changer (or changer array) to a tw-hook wrapping children. */
  styled(changer: Changer | Changer[], ...children: Child[]): Node {
    const hook = this.doc.createElement("tw-hook") as HTMLElement;
    const t = applyChangers(hook, changer, () => this.appendChildren(hook, children), this.doc);
    if (t.depart) this.departTransition = { name: t.depart };
    this.current().appendChild(hook);
    this.prevBr = false;
    return hook;
  }

  /** Create a named hook `<tw-hook name="...">` for DOM targeting via `?name` selectors. */
  namedHook(name: string, ...children: Child[]): Node {
    const hook = this.doc.createElement("tw-hook") as HTMLElement;
    hook.setAttribute("name", name);
    this.appendChildren(hook, children);
    this.current().appendChild(hook);
    this.prevBr = false;
    return hook;
  }

  /** Shorthand changer+content methods. */
  color(v: string, ...children: Child[]): Node {
    return this.styled({ name: "color", args: [v] }, ...children);
  }
  background(v: string, ...children: Child[]): Node {
    return this.styled({ name: "background", args: [v] }, ...children);
  }
  textStyle(v: string, ...children: Child[]): Node {
    return this.styled({ name: "text-style", args: [v] }, ...children);
  }
  font(v: string, ...children: Child[]): Node {
    return this.styled({ name: "font", args: [v] }, ...children);
  }
  align(v: string, ...children: Child[]): Node {
    const el = this.doc.createElement("tw-align") as HTMLElement;
    const a = resolveAlign(v);
    el.style.textAlign = a;
    this.appendChildren(el, children);
    this.current().appendChild(el);
    this.prevBr = false;
    return el;
  }
  opacity(v: number, ...children: Child[]): Node {
    return this.styled({ name: "opacity", args: [v] }, ...children);
  }
  css(v: string, ...children: Child[]): Node {
    return this.styled({ name: "css", args: [v] }, ...children);
  }
  transition(v: string, ...children: Child[]): Node {
    return this.styled({ name: "transition", args: [v] }, ...children);
  }
  transitionDepart(v: string, ...children: Child[]): Node {
    return this.styled({ name: "transition-depart", args: [v] }, ...children);
  }
  hoverStyle(v: Changer, ...children: Child[]): Node {
    return this.styled({ name: "hover-style", args: [v] }, ...children);
  }

  // --- Control flow ---

  /** Signal the enclosing (live:) interval to stop after this tick. */
  requestStop(): void {
    this.stopLive = true;
  }
}
