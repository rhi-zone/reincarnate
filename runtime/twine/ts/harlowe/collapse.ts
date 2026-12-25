// HANDWRITTEN: This file is a temporary implementation placeholder. All exports
// will be replaced by code generated from IR bodies once implemented.

/** The whitespace collapsing of Harlowe's `{` `}` markup.
 *
 * Harlowe (`renderInto` and `execute` of `section`, `collapse` of `utils/renderutils`) draws a
 * passage or hook without what its macros and variables show, then runs these in order, each
 * hook to its end, and collapses each hook in `tw-collapsed` when it ends, and each
 * `tw-collapsed` whenever a hook around it or the passage ends. How the ends of these collapse
 * depends on whether text of a `tw-collapsed` comes before and after at that time, so the steps
 * are repeated here in that order, on what was there at the time.
 */

/** Harlowe's `realWhitespace`. */
const WHITESPACE = /[ \n\r\f\t\v\u00a0\u2000-\u200a\u2028\u2029\u202f\u205f\u3000]+/g;

const isElement = (node: Node | null, ...tags: string[]): node is Element =>
  node instanceof Element && (tags.length === 0 || tags.includes(node.localName));

const isBreak = (node: Node): node is Element =>
  isElement(node, "br", "tw-consecutive-br") && !node.hasAttribute("data-raw");

/** `node` and what is in it, in document order. */
function tree(node: Node): Node[] {
  return [node, ...[...node.childNodes].flatMap(tree)];
}

/** The elements that `node` is in, up to `root` at most, from the inside out. */
function ancestors(node: Node, root: Element): Element[] {
  const found: Element[] = [];
  for (let at = node; at !== root; ) {
    at = at.parentNode!;
    found.push(at as Element);
  }
  return found;
}

const isCollapsed = (node: Node, root: Element): boolean =>
  ancestors(node, root).some((el) => isElement(el, "tw-collapsed"));

/** Whether `node`, which is in a `tw-collapsed`, keeps its whitespace: it is verbatim, or what a
 *  macro or variable shows. */
function isExempt(node: Node, root: Element): boolean {
  const around = ancestors(node, root);
  const end = around.findIndex((el) => isElement(el, "tw-collapsed"));
  return around.slice(0, end).some((el) => isElement(el, "tw-verbatim", "tw-expression"));
}

/** What is drawn when it is run: a hook, or what a macro or variable shows. */
const RUN = ["tw-hook", "tw-expression", "tw-include"];

/** Whether `text`, which comes after `ended`, one of `RUN`, was there when that had ended. */
function existed(text: Text, ended: Element | null, root: Element): boolean {
  const drawnBy = ancestors(text, root).find((el) => isElement(el, ...RUN));
  return !ended || !drawnBy || drawnBy.contains(ended) || ended.contains(drawnBy);
}

/** Harlowe's `collapse` of `nodes`, which are siblings, when `ended` has ended (`null` for the
 *  passage). */
function step(nodes: Node[], ended: Element | null, root: Element, isHarlowe30: boolean): void {
  const all = tree(root);
  const first = nodes[0]!;
  // From Harlowe 3.2 on, the text after is what comes after the first node, not the last.
  const pivot = isHarlowe30 ? nodes[nodes.length - 1]! : first;
  const isText = (n: Node): n is Text => n instanceof Text;
  const before = all.slice(0, all.indexOf(first)).filter(isText).pop();
  const after = all
    .slice(all.indexOf(pivot) + tree(pivot).length)
    .filter(isText)
    .find((text) => existed(text, ended, root));

  const collapsed: Text[] = [];
  let start: Node | undefined = first;
  for (const node of nodes) {
    for (const inside of tree(node)) {
      if (inside instanceof Text) collapsed.push(inside);
      if (!isBreak(inside) || isExempt(inside, root)) continue;
      const space = root.ownerDocument.createTextNode(" ");
      inside.replaceWith(space);
      // Harlowe 3.0 loses the line breaks that are not in another element.
      if (!isHarlowe30 || inside !== node) collapsed.push(space);
      if (inside === first) start = isHarlowe30 ? undefined : space;
    }
  }

  let previous = before && isCollapsed(before, root) ? before.data : undefined;
  for (const text of collapsed) {
    if (isExempt(text, root)) {
      previous = "A";
      continue;
    }
    text.data = text.data.replace(isHarlowe30 ? /\s+/g : WHITESPACE, " ");
    if (text.data.startsWith(" ") && (!previous || /\s$/.test(previous))) {
      text.data = text.data.slice(1);
    }
    previous = text.data;
  }
  let removed = 0;
  for (const text of [...collapsed].reverse()) {
    if (isExempt(text, root)) break;
    const trimmed = text.data.replace(/\s+$/, "");
    removed += text.data.length - trimmed.length;
    text.data = trimmed;
    if (trimmed) break;
  }
  if (removed > 0 && after && isCollapsed(after, root)) {
    collapsed[collapsed.length - 1]!.data += " ";
  }
  start?.normalize();
}

/** Collapse the whitespace in the `tw-collapsed` elements of a passage that is drawn in `root`.
 *  Where a passage has these, its hooks must be in a `tw-hook`, and what a macro or variable
 *  shows (even if it is nothing) in a `tw-expression`. */
export function collapse(root: Element, isHarlowe30: boolean): void {
  const end = (ended: Element | null, around: Element) => {
    const inside = tree(around).slice(1).filter((n) => isElement(n, "tw-collapsed"));
    for (const el of inside) step([el], ended, root, isHarlowe30);
  };
  // In the order in which they ended: what is in one of them, then itself.
  const run = (el: Element): void => {
    for (const child of [...el.childNodes]) if (isElement(child)) run(child);
    if (!isElement(el, ...RUN)) return;
    if (isElement(el, "tw-hook") && isCollapsed(el, root)) {
      const only = el.childNodes.length === 1 ? el.firstChild : null;
      const content = isElement(only, "tw-transition-container") ? only : el;
      if (content.firstChild) step([...content.childNodes], el, root, isHarlowe30);
    }
    end(el, el);
  };
  for (const child of [...root.childNodes]) if (isElement(child)) run(child);
  end(null, root);
}
