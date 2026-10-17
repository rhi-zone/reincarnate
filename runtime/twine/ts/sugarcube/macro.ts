// HANDWRITTEN: This file is a temporary implementation placeholder. All exports
// will be replaced by code generated from IR bodies once implemented. Do not
// add new functionality here — implement it in the appropriate runtime_bodies.rs
// (or equivalent source-engine registration file) instead.

/** SugarCube Macro system shim.
 *
 * Supports Macro.add(), Macro.has(), Macro.get(), Macro.delete() and provides
 * a MacroContext (the `this` inside a handler) with args, output, payload,
 * name, error(), addShadow(), createShadowWrapper(), createDebugView().
 *
 * Handlers are invoked via invokeMacro() which is called from widget.ts when
 * a widget lookup fails.
 */

import type { SugarCubeRuntime } from "./runtime";

// HANDWRITTEN
export interface MacroDef {
  tags?: string[] | null;
  skipArgs?: boolean;
  handler: Function;
  [key: string]: any;
}

// HANDWRITTEN
export class SCMacro {
  private macros: Map<string, MacroDef> = new Map();
  private rt: SugarCubeRuntime;

  constructor(rt: SugarCubeRuntime) {
    this.rt = rt;
  }

  /** Register one or more macros. */
  add(nameOrNames: string | string[], definition: MacroDef): void {
    if (typeof definition !== "object" || definition === null) {
      throw new Error("Macro.add: aliasing a macro by name is not implemented by the runtime");
    }
    if (definition.tags !== undefined) {
      throw new Error("Macro.add: container macros (a `tags` property) are not implemented by the runtime");
    }
    const names = Array.isArray(nameOrNames) ? nameOrNames : [nameOrNames];
    for (const name of names) {
      if (this.macros.has(name)) {
        throw new Error(`cannot clobber existing macro <<${name}>>`);
      }
      this.macros.set(name, definition);
    }
  }

  /** Check if a macro is registered. */
  has(name: string): boolean {
    return this.macros.has(name);
  }

  /** Get a macro definition. */
  get(name: string): MacroDef | null {
    return this.macros.get(name) || null;
  }

  /** Delete one or more macros. */
  delete(nameOrNames: string | string[]): void {
    const names = Array.isArray(nameOrNames) ? nameOrNames : [nameOrNames];
    for (const name of names) {
      this.macros.delete(name);
    }
  }

  /** Build a MacroContext and invoke a macro handler.
   *
   * Called from widget when a widget lookup fails and the name exists
   * in the Macro registry.
   */
  invokeMacro(def: MacroDef, name: string, args: any[], output?: DocumentFragment): void {
    if (output === undefined) {
      throw new Error(`Macro <<${name}>>: the current output is not available to the runtime`);
    }
    const argsArray: any[] = [...args];
    Object.defineProperties(argsArray, {
      full: { get(): never { throw new Error("Macro args.full is not implemented by the runtime"); } },
      raw: { get(): never { throw new Error("Macro args.raw is not implemented by the runtime"); } },
    });

    const context = {
      name,
      args: argsArray,
      output,
      payload: [] as { name: string; contents: string }[],
      error(msg: string): never {
        throw new Error(`Error in macro <<${name}>>: ${msg}`);
      },
      addShadow(): never {
        throw new Error("Macro addShadow is not implemented by the runtime");
      },
      createShadowWrapper(): never {
        throw new Error("Macro createShadowWrapper is not implemented by the runtime");
      },
      createDebugView(): void {},
      self: def,
    };

    def.handler.call(context);
  }
}
