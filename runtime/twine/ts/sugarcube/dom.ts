// HANDWRITTEN: This file is a temporary implementation placeholder. All exports
// will be replaced by code generated from IR bodies once implemented. Do not
// add new functionality here — implement it in the appropriate runtime_bodies.rs
// (or equivalent source-engine registration file) instead.

/** SugarCube DOM manipulation macros.
 *
 * Block macros like <<replace "#id">>...<<endreplace>> that target
 * existing DOM elements by CSS selector. Each macro uses the output
 * buffer stack to accumulate content, then applies it to matched elements.
 */

import type { SugarCubeRuntime } from "./runtime";

/** 2.36 `<<replace>>`/`<<append>>`/`<<prepend>>` take an optional `transition`/`t8n` keyword, which is not implemented. */
function rejectExtraArgs(op: string, rest: unknown[]): void {
  if (rest.length > 0) {
    throw new Error(`[dom] <<${op}>> transition argument is not supported`);
  }
}

/** 2.36 passes the trimmed class-name string to jQuery, which splits it on whitespace; only a single class name is implemented.
 *  `<<removeclass>>` without class names (removing every class) is not implemented. */
function singleClass(op: string, classes: string[]): string {
  if (classes.length !== 1) {
    throw new Error(`[dom] <<${op}>> requires exactly one class name argument, got ${classes.length}`);
  }
  const cls = classes[0]!.trim();
  if (cls === "" || /\s/.test(cls)) {
    throw new Error(`[dom] <<${op}>> supports a single class name without whitespace, got "${classes[0]}"`);
  }
  return cls;
}

// --- DOM macro context stack ---

interface DomMacroContext {
  selector: string;
  operation: string;
  classes?: string[];
}

// HANDWRITTEN
export class SCDOM {
  private domStack: DomMacroContext[] = [];
  private rt: SugarCubeRuntime;

  constructor(rt: SugarCubeRuntime) {
    this.rt = rt;
  }

  /** 2.36 selects over the whole page; a restricted passage container would search a different scope. */
  private queryRoot(): ParentNode {
    if (this.rt.Output.container !== null) {
      throw new Error("[dom] DOM macro selectors search the whole page, which a custom render root does not provide");
    }
    return document;
  }

  /** Elements matching `selector`; SugarCube errors when none match. */
  private matched(selector: string): NodeListOf<Element> {
    const targets = this.queryRoot().querySelectorAll(selector);
    if (targets.length === 0) {
      throw new Error(`no elements matched the selector "${selector}"`);
    }
    return targets;
  }

  // --- Replace ---

  replace_start(selector: string, ...rest: unknown[]): void {
    rejectExtraArgs("replace", rest);
    this.domStack.push({ selector, operation: "replace" });
    this.rt.Output.pushBuffer();
  }

  replace_end(): void {
    const body = this.rt.Output.popBuffer();
    const ctx = this.domStack.pop();
    if (!ctx) throw new Error("[dom] macro end without a matching start");

    const targets = this.matched(ctx.selector);
    for (const target of targets) {
      while (target.firstChild) target.removeChild(target.firstChild);
      target.appendChild(body.cloneNode(true));
    }
  }

  // --- Append ---

  append_start(selector: string, ...rest: unknown[]): void {
    rejectExtraArgs("append", rest);
    this.domStack.push({ selector, operation: "append" });
    this.rt.Output.pushBuffer();
  }

  append_end(): void {
    const body = this.rt.Output.popBuffer();
    const ctx = this.domStack.pop();
    if (!ctx) throw new Error("[dom] macro end without a matching start");

    const targets = this.matched(ctx.selector);
    for (const target of targets) {
      target.appendChild(body.cloneNode(true));
    }
  }

  // --- Prepend ---

  prepend_start(selector: string, ...rest: unknown[]): void {
    rejectExtraArgs("prepend", rest);
    this.domStack.push({ selector, operation: "prepend" });
    this.rt.Output.pushBuffer();
  }

  prepend_end(): void {
    const body = this.rt.Output.popBuffer();
    const ctx = this.domStack.pop();
    if (!ctx) throw new Error("[dom] macro end without a matching start");

    const targets = this.matched(ctx.selector);
    for (const target of targets) {
      target.insertBefore(body.cloneNode(true), target.firstChild);
    }
  }

  // --- Remove ---

  remove_start(selector: string): void {
    this.domStack.push({ selector, operation: "remove" });
    this.rt.Output.pushBuffer();
  }

  remove_end(): void {
    this.rt.Output.popBuffer();
    const ctx = this.domStack.pop();
    if (!ctx) throw new Error("[dom] macro end without a matching start");

    const targets = this.matched(ctx.selector);
    for (const target of targets) {
      target.remove();
    }
  }

  // --- Toggle/Add/Remove class ---

  toggleclass_start(selector: string, ...classes: string[]): void {
    this.domStack.push({ selector, operation: "toggleclass", classes: [singleClass("toggleclass", classes)] });
    this.rt.Output.pushBuffer();
  }

  toggleclass_end(): void {
    this.rt.Output.popBuffer();
    const ctx = this.domStack.pop();
    if (!ctx) throw new Error("[dom] macro end without a matching start");
    if (!ctx.classes) throw new Error(`[dom] <<${ctx.operation}>> has no classes`);

    const targets = this.matched(ctx.selector);
    for (const target of targets) {
      for (const cls of ctx.classes) {
        target.classList.toggle(cls);
      }
    }
  }

  addclass_start(selector: string, ...classes: string[]): void {
    this.domStack.push({ selector, operation: "addclass", classes: [singleClass("addclass", classes)] });
    this.rt.Output.pushBuffer();
  }

  addclass_end(): void {
    this.rt.Output.popBuffer();
    const ctx = this.domStack.pop();
    if (!ctx) throw new Error("[dom] macro end without a matching start");
    if (!ctx.classes) throw new Error(`[dom] <<${ctx.operation}>> has no classes`);

    const targets = this.matched(ctx.selector);
    for (const target of targets) {
      for (const cls of ctx.classes) {
        target.classList.add(cls);
      }
    }
  }

  removeclass_start(selector: string, ...classes: string[]): void {
    this.domStack.push({ selector, operation: "removeclass", classes: [singleClass("removeclass", classes)] });
    this.rt.Output.pushBuffer();
  }

  removeclass_end(): void {
    this.rt.Output.popBuffer();
    const ctx = this.domStack.pop();
    if (!ctx) throw new Error("[dom] macro end without a matching start");
    if (!ctx.classes) throw new Error(`[dom] <<${ctx.operation}>> has no classes`);

    const targets = this.matched(ctx.selector);
    for (const target of targets) {
      for (const cls of ctx.classes) {
        target.classList.remove(cls);
      }
    }
  }
}
