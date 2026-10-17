// HANDWRITTEN: This file is a temporary implementation placeholder. All exports
// will be replaced by code generated from IR bodies once implemented. Do not
// add new functionality here — implement it in the appropriate runtime_bodies.rs
// (or equivalent source-engine registration file) instead.

/** SugarCube 2.36 Wikifier.
 *
 * Only the pieces verified against the SugarCube 2.36 source are present: the
 * parser registry, the core subWikify loop, outputText, and the `emdash`
 * parser. Every other SugarCube built-in parser and every Wikifier helper is
 * unimplemented; any attempt to wikify throws until all built-in parsers are
 * implemented (or removed by the game via Wikifier.Parser.delete).
 */

import type { SugarCubeRuntime } from "./runtime";

// ---------------------------------------------------------------------------
// Parser definition
// ---------------------------------------------------------------------------

// HANDWRITTEN
export interface ParserDef {
  name: string;
  match: string;
  handler: (this: ParserDef, w: Wikifier) => void;
  profiles?: string[];
  [key: string]: unknown;
}

// ---------------------------------------------------------------------------
// Wikifier options
// ---------------------------------------------------------------------------

// HANDWRITTEN
export interface WikifierOptions {
  /** Parser profile: 'all' uses every parser, 'core' skips parsers not in the core profile. */
  profile?: string;
  /** Suppress <br> for newlines. */
  nobr?: boolean;
  /** Case-insensitive terminator matching. */
  ignoreTerminatorCase?: boolean;
}

// ---------------------------------------------------------------------------
// Parser registry
// ---------------------------------------------------------------------------

/** Names of the SugarCube 2.36 built-in parsers this runtime does not implement. */
const UNIMPLEMENTED_BUILTIN_PARSERS = [
  "quoteByBlock", "quoteByLine", "macro", "link", "urlLink", "image",
  "monospacedByBlock", "formatByChar", "customStyle", "verbatimText",
  "horizontalRule", "doubleDollarSign", "nakedVariable", "template",
  "heading", "table", "list", "commentByBlock", "lineContinuation",
  "lineBreak", "htmlCharacterReference", "xmlProlog", "verbatimHtml",
  "verbatimScriptTag", "styleTag", "svgTag", "htmlTag",
];

type Profile = { parsers: ParserDef[]; parserRegExp: RegExp };

// HANDWRITTEN
export class ParserRegistry {
  private parsers: ParserDef[] = [];
  private profiles: { all: Profile; core: Profile } | null = null;
  /** SugarCube built-in parser names that exist in 2.36 but are not implemented here. */
  readonly unimplemented: Set<string> = new Set();

  add(parser: ParserDef): void {
    if (typeof parser !== "object") {
      throw new Error("Wikifier.Parser.add parser parameter must be an object");
    }
    if (!Object.prototype.hasOwnProperty.call(parser, "name")) {
      throw new Error('parser object missing required "name" property');
    }
    if (typeof parser.name !== "string") {
      throw new Error('parser object "name" property must be a string');
    }
    if (!Object.prototype.hasOwnProperty.call(parser, "match")) {
      throw new Error('parser object missing required "match" property');
    }
    if (typeof parser.match !== "string") {
      throw new Error('parser object "match" property must be a string');
    }
    if (!Object.prototype.hasOwnProperty.call(parser, "handler")) {
      throw new Error('parser object missing required "handler" property');
    }
    if (typeof parser.handler !== "function") {
      throw new Error('parser object "handler" property must be a function');
    }
    if (Object.prototype.hasOwnProperty.call(parser, "profiles") && !Array.isArray(parser.profiles)) {
      throw new Error('parser object "profiles" property must be an array');
    }
    if (this.has(parser.name)) {
      throw new Error(`cannot clobber existing parser "${parser.name}"`);
    }
    this.parsers.push(parser);
  }

  delete(name: string): void {
    this.unimplemented.delete(name);
    const idx = this.parsers.findIndex(p => p.name === name);
    if (idx >= 0) {
      this.parsers.splice(idx, 1);
    }
  }

  get(name: string): ParserDef | null {
    return this.parsers.find(p => p.name === name) ?? null;
  }

  has(name: string): boolean {
    return this.unimplemented.has(name) || this.parsers.some(p => p.name === name);
  }

  isEmpty(): boolean {
    return this.parsers.length === 0 && this.unimplemented.size === 0;
  }

  /** Compile the `all` and `core` profiles (SugarCube compiles once, on first Wikifier construction). */
  compile(): void {
    const all = this.parsers;
    const core = all.filter(p => !Array.isArray(p.profiles) || p.profiles.includes("core"));
    this.profiles = {
      all: { parsers: all, parserRegExp: new RegExp(all.map(p => `(${p.match})`).join("|"), "gm") },
      core: { parsers: core, parserRegExp: new RegExp(core.map(p => `(${p.match})`).join("|"), "gm") },
    };
  }

  getProfile(profile: string): Profile {
    if (this.profiles === null || !Object.prototype.hasOwnProperty.call(this.profiles, profile)) {
      throw new Error(`nonexistent parser profile "${profile}"`);
    }
    return this.profiles[profile as "all" | "core"];
  }

  isProfilesEmpty(): boolean {
    return this.profiles === null;
  }
}

// ---------------------------------------------------------------------------
// Wikifier class
// ---------------------------------------------------------------------------

// HANDWRITTEN
export class Wikifier {
  // --- Static API ---

  /** Set by SugarCubeRuntime.setRuntime() — identifies the active runtime. */
  static rt: SugarCubeRuntime;

  /** Per-runtime parser registries. Populated by setRuntime(). */
  private static _parserByRt = new WeakMap<SugarCubeRuntime, ParserRegistry>();

  /** The active runtime's parser registry. */
  static get Parser(): ParserRegistry {
    const parser = Wikifier._parserByRt.get(Wikifier.rt);
    if (parser === undefined) {
      throw new Error("Wikifier.Parser: Wikifier.setRuntime() has not been called for the active runtime");
    }
    return parser;
  }

  /** Initialize a new runtime: create its parser registry and register built-in parsers. */
  static setRuntime(rt: SugarCubeRuntime): void {
    Wikifier.rt = rt;
    if (!Wikifier._parserByRt.has(rt)) {
      const parser = new ParserRegistry();
      registerBuiltinParsers(parser);
      Wikifier._parserByRt.set(rt, parser);
    }
  }

  /** Parse and render SugarCube markup, returning a DocumentFragment. */
  static wikifyEval(markup: string, options?: WikifierOptions): DocumentFragment {
    if (options !== undefined) {
      throw new Error("Wikifier.wikifyEval: SugarCube 2.36 wikifyEval takes no options; not supported");
    }
    const frag = Wikifier.rt.Output.doc.createDocumentFragment();
    new Wikifier(frag, markup);
    return frag;
  }

  static getValue(_name: string): never {
    throw new Error("Wikifier.getValue is not implemented (SugarCube: State.getVar)");
  }

  static setValue(_name: string, _value: unknown): never {
    throw new Error("Wikifier.setValue is not implemented (SugarCube: State.setVar)");
  }

  static isExternalLink(_url: string): never {
    throw new Error("Wikifier.isExternalLink is not implemented");
  }

  static createExternalLink(..._args: unknown[]): never {
    throw new Error("Wikifier.createExternalLink is not implemented");
  }

  static createInternalLink(..._args: unknown[]): never {
    throw new Error("Wikifier.createInternalLink is not implemented");
  }

  static evalExpression(_expr: string): never {
    throw new Error("Wikifier.evalExpression is not implemented (SugarCube: Scripting.evalTwineScript)");
  }

  static evalStatements(_code: string): never {
    throw new Error("Wikifier.evalStatements is not implemented (SugarCube: Scripting.evalTwineScript)");
  }

  static parse(_code: string): never {
    throw new Error("Wikifier.parse is not implemented (SugarCube: Scripting.parse)");
  }

  static helpers = {
    inlineCss(_w: Wikifier): never {
      throw new Error("Wikifier.helpers.inlineCss is not implemented");
    },
    evalText(_text: string): never {
      throw new Error("Wikifier.helpers.evalText is not implemented");
    },
    evalPassageId(_passage: string): never {
      throw new Error("Wikifier.helpers.evalPassageId is not implemented");
    },
    hasBlockContext(_nodes: unknown): never {
      throw new Error("Wikifier.helpers.hasBlockContext is not implemented");
    },
    createShadowSetterCallback(_code: string): never {
      throw new Error("Wikifier.helpers.createShadowSetterCallback is not implemented");
    },
    parseSquareBracketedMarkup(_w: Wikifier): never {
      throw new Error("Wikifier.helpers.parseSquareBracketedMarkup is not implemented");
    },
  };

  // --- Instance ---

  /** The runtime this Wikifier instance is bound to (snapshotted at construction). */
  rt: SugarCubeRuntime;

  private get _parser(): ParserRegistry {
    const parser = Wikifier._parserByRt.get(this.rt);
    if (parser === undefined) {
      throw new Error("Wikifier: no parser registry for this runtime");
    }
    return parser;
  }

  readonly source: string;
  options: WikifierOptions;
  nextMatch = 0;
  output: Node;
  matchStart = 0;
  matchLength = 0;
  matchText = "";

  constructor(destination: Node | null, source: string, options?: WikifierOptions) {
    this.rt = Wikifier.rt;
    const parser = this._parser;
    if (parser.unimplemented.size > 0) {
      throw new Error(
        `Wikifier: SugarCube built-in parsers not implemented: ${[...parser.unimplemented].join(", ")}`,
      );
    }
    if (parser.isProfilesEmpty()) {
      parser.compile();
    }
    this.source = String(source);
    this.options = Object.assign({ profile: "all" }, options);
    this.output = destination == null ? this.rt.Output.doc.createDocumentFragment() : destination;
    this.subWikify(this.output);
  }

  /** Output plain text between two source positions. */
  outputText(destination: Node, startPos: number, endPos: number): void {
    destination.appendChild(this.rt.Output.doc.createTextNode(this.source.substring(startPos, endPos)));
  }

  /** Parse and render from the current position, stopping at the terminator pattern if given. */
  subWikify(output: Node, terminator?: string | null, options?: WikifierOptions | null): void {
    const oldOutput = this.output;
    this.output = output;

    let oldOptions: WikifierOptions | undefined;
    if (options !== null && typeof options === "object") {
      oldOptions = this.options;
      this.options = Object.assign({}, this.options, options);
    }

    const profile = this._parser.getProfile(this.options.profile as string);
    const terminatorRegExp = terminator
      ? new RegExp(`(?:${terminator})`, this.options.ignoreTerminatorCase ? "gim" : "gm")
      : null;
    let terminatorMatch: RegExpExecArray | null;
    let parserMatch: RegExpExecArray | null;

    do {
      profile.parserRegExp.lastIndex = this.nextMatch;
      if (terminatorRegExp) {
        terminatorRegExp.lastIndex = this.nextMatch;
      }
      parserMatch = profile.parserRegExp.exec(this.source);
      terminatorMatch = terminatorRegExp ? terminatorRegExp.exec(this.source) : null;

      if (terminatorMatch && (!parserMatch || terminatorMatch.index <= parserMatch.index)) {
        if (terminatorMatch.index > this.nextMatch) {
          this.outputText(this.output, this.nextMatch, terminatorMatch.index);
        }
        this.matchStart = terminatorMatch.index;
        this.matchLength = terminatorMatch[0].length;
        this.matchText = terminatorMatch[0];
        this.nextMatch = terminatorRegExp!.lastIndex;
        this.output = oldOutput;
        if (oldOptions) {
          this.options = oldOptions;
        }
        return;
      }

      if (parserMatch) {
        if (parserMatch.index > this.nextMatch) {
          this.outputText(this.output, this.nextMatch, parserMatch.index);
        }
        this.matchStart = parserMatch.index;
        this.matchLength = parserMatch[0].length;
        this.matchText = parserMatch[0];
        this.nextMatch = profile.parserRegExp.lastIndex;

        let matchingParser: number | undefined;
        for (let i = 1, iend = parserMatch.length; i < iend; ++i) {
          if (parserMatch[i]) {
            matchingParser = i - 1;
            break;
          }
        }
        if (matchingParser === undefined) {
          throw new Error(`Wikifier: no parser group matched ${JSON.stringify(parserMatch[0])}`);
        }
        const matched = profile.parsers[matchingParser]!;
        matched.handler.call(matched, this);
      }
    } while (terminatorMatch || parserMatch);

    if (this.nextMatch < this.source.length) {
      this.outputText(this.output, this.nextMatch, this.source.length);
      this.nextMatch = this.source.length;
    }
    this.output = oldOutput;
    if (oldOptions) {
      this.options = oldOptions;
    }
  }
}

// ---------------------------------------------------------------------------
// Built-in parsers
// ---------------------------------------------------------------------------

/**
 * Register the verified SugarCube 2.36 built-in parsers into the given registry,
 * and record the 2.36 built-ins that are not implemented.
 * Called once per SugarCubeRuntime by Wikifier.setRuntime().
 */
// HANDWRITTEN
export function registerBuiltinParsers(registry: ParserRegistry): void {
  for (const name of UNIMPLEMENTED_BUILTIN_PARSERS) {
    registry.unimplemented.add(name);
  }

  registry.add({
    name: "emdash",
    profiles: ["core"],
    match: "--",
    handler(w: Wikifier) {
      w.output.appendChild(w.rt.Output.doc.createTextNode("—"));
    },
  });
}
