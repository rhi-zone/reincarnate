// HANDWRITTEN: This file is a temporary implementation placeholder. All exports
// will be replaced by code generated from IR bodies once implemented. Do not
// add new functionality here — implement it in the appropriate runtime_bodies.rs
// (or equivalent source-engine registration file) instead.

/** HarloweContext — content emission for Harlowe passages.
 *
 * Passage functions receive an `h: HarloweContext` parameter and draw with calls to it:
 * `h.text("Hello")`. What is drawn between a call of a method `open*` and the `close` of it
 * is in the element that the method draws.
 */

import type { HarloweRuntime } from "./runtime";
import { cancelInterval } from "../platform";
import { collapse } from "./collapse";
import type { DocumentFactory } from "../shared/render-root";

// Re-export Changer type so engine.ts and other modules can import from here.
// HANDWRITTEN
export interface Changer {
  name: string;
  args: unknown[];
}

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
    case "opacity": {
      const opacity = requireArg<number>(changer, "number");
      if (opacity < 0 || opacity > 1) {
        throw new Error(`[harlowe] (opacity:) requires a number from 0 to 1, got ${opacity}`);
      }
      el.style.opacity = String(opacity);
      break;
    }
    case "css":
      el.setAttribute("style", requireArg<string>(changer, "string"));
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

interface Container {
  node: Element | DocumentFragment;
  /** The transition its content arrives with. */
  arrive?: string;
}

/** What there is to do when a passage, with those that it displays, is drawn. */
interface Ending {
  /** Whether to collapse whitespace, and if so whether like Harlowe 3.0. */
  collapse?: { isHarlowe30: boolean };
  /** Elements that are only there for that. */
  wrappers: Element[];
}

// HANDWRITTEN
export class HarloweContext {
  private containerStack: Container[];
  private rt: HarloweRuntime;
  private ending: Ending = { wrappers: [] };

  /** Document-like factory for creating DOM nodes. */
  doc: DocumentFactory;

  /** Depart transition set by (transition-depart:) changers during this render. */
  departTransition?: { name: string };

  constructor(container: Element | DocumentFragment, rt: HarloweRuntime, doc?: DocumentFactory) {
    this.containerStack = [{ node: container }];
    this.rt = rt;
    this.doc = doc ?? (container instanceof Element ? container.ownerDocument : document);
  }

  private append(node: Node): void {
    this.containerStack[this.containerStack.length - 1]!.node.appendChild(node);
  }

  private open(el: Element, arrive?: string): void {
    this.append(el);
    this.containerStack.push({ node: el, arrive });
  }

  /** Close the element opened last. */
  close(): void {
    if (this.containerStack.length <= 1) {
      throw new Error("[harlowe] cannot close the root container");
    }
    const { node, arrive } = this.containerStack.pop()!;
    if (arrive !== undefined) wrapInTransitionContainer(node as HTMLElement, arrive, this.doc);
  }

  /** Close what a passage that was left early has open. */
  closeAll(): void {
    while (this.containerStack.length > 1) this.close();
  }

  /** End the drawing of a passage that no other displays. */
  end(): void {
    this.closeAll();
    const { collapse: how, wrappers } = this.ending;
    if (how) collapse(this.containerStack[0]!.node as Element, how.isHarlowe30);
    for (const wrapper of wrappers) wrapper.replaceWith(...wrapper.childNodes);
  }

  // --- Content methods ---

  text(s: string): void {
    this.append(this.doc.createTextNode(s));
  }

  br(): void {
    this.append(this.doc.createElement("br"));
  }

  /** `attrs` are the names of attributes, each followed by its value. */
  private element(tag: string, attrs: string[]): HTMLElement {
    if (attrs.length % 2 !== 0) {
      throw new Error(`[harlowe] <${tag}> attributes must be name/value pairs, got ${attrs.length} value(s)`);
    }
    const el = this.doc.createElement(tag) as HTMLElement;
    for (let i = 0; i < attrs.length; i += 2) {
      el.setAttribute(attrs[i]!, attrs[i + 1]!);
    }
    return el;
  }

  voidElement(tag: string, ...attrs: string[]): void {
    this.append(this.element(tag, attrs));
  }

  openElement(tag: string, ...attrs: string[]): void {
    this.open(this.element(tag, attrs));
  }

  /** Open a `tw-collapsed`. In a passage that has any, an `openWrapper` must be around every
   *  macro, variable and hook that has no element of its own. */
  openCollapsed(isHarlowe30: boolean): void {
    this.ending.collapse = { isHarlowe30 };
    this.openElement("tw-collapsed");
  }

  /** Open an element of Harlowe (`tw-expression`, `tw-hook`) that is only there until the
   *  passage is drawn. */
  openWrapper(tag: string): void {
    const el = this.element(tag, []);
    this.ending.wrappers.push(el);
    this.open(el);
  }

  /** Passage navigation link (or broken link if passage doesn't exist). `includesPresent`: whether
   *  being shown now makes the passage a visited one. */
  openLink(passage: string, includesPresent: boolean): void {
    if (!this.rt.Navigation.has(passage)) {
      return this.openElement("tw-broken-link", "passage-name", passage, "data-raw", "");
    }
    const el = this.element("tw-link", ["tabindex", "0"]);
    if (this.rt.State.visited(passage, includesPresent)) el.className = "visited";
    el.setAttribute("data-raw", "");
    el.addEventListener("click", () => this.rt.Navigation.goto(passage));
    el.addEventListener("keydown", (e) => {
      if (e.key === "Enter") this.rt.Navigation.goto(passage);
    });
    this.open(el);
  }

  /** Print a value as text. Harlowe prints datamaps as tables and other values (changers,
   *  colours) in ways that are not implemented, so anything but strings, numbers, booleans and
   *  arrays/datasets of them throws. */
  printVal(v: unknown): void {
    this.text(printable(v));
  }

  /** Display (embed) another passage inline. */
  displayPassage(name: string): void {
    const include = this.element("tw-include", ["passage", name]);
    this.append(include);
    const subH = new HarloweContext(include, this.rt, this.doc);
    subH.ending = this.ending;
    this.rt.Navigation.display(name, subH);
    subH.closeAll();
  }

  // --- Hooks with a changer ---

  openStyled(changer: unknown): void {
    if (!isChangerValue(changer)) {
      throw new Error("[harlowe] only a single changer can be attached to a hook");
    }
    const hook = this.element("tw-hook", []);
    if (changer.name === "transition") {
      return this.open(hook, requireArg<string>(changer, "string"));
    }
    if (changer.name === "transition-depart") {
      this.departTransition = { name: requireArg<string>(changer, "string") };
    } else {
      applyChanger(hook, changer, this.doc);
    }
    this.open(hook);
  }

  openColor(v: string): void { this.openStyled({ name: "color", args: [v] }); }
  openBackground(v: string): void { this.openStyled({ name: "background", args: [v] }); }
  openTextStyle(v: string): void { this.openStyled({ name: "text-style", args: [v] }); }
  openFont(v: string): void { this.openStyled({ name: "font", args: [v] }); }
  openOpacity(v: number): void { this.openStyled({ name: "opacity", args: [v] }); }
  openCss(v: string): void { this.openStyled({ name: "css", args: [v] }); }
  openTransition(v: string): void { this.openStyled({ name: "transition", args: [v] }); }
  openTransitionDepart(v: string): void { this.openStyled({ name: "transition-depart", args: [v] }); }
  openHoverStyle(v: Changer): void { this.openStyled({ name: "hover-style", args: [v] }); }
}
