// HANDWRITTEN: This file is a temporary implementation placeholder. All exports
// will be replaced by code generated from IR bodies once implemented. Do not
// add new functionality here — implement it in the appropriate runtime_bodies.rs
// (or equivalent source-engine registration file) instead.

/** SugarCube engine operations.
 *
 * Contains runtime helpers for JS constructs that can't be expressed as
 * direct rewrites (ushr, instanceof, clone, etc.) plus iterator
 * protocol and control flow helpers.
 *
 * Methods like `new`, `typeof`, `delete`, `in`, `pow`, `def`, `ndef`,
 * `is_nullish`, and `to_string` are rewritten to native JS constructs by
 * the backend rewrite pass — they never reach this module at runtime.
 *
 * Pure functions (clone, iterate, ushr, etc.) are standalone exports.
 * Stateful operations (ensureGlobals) are on SCEngine.
 */

import jQuery from "jquery";
import { installExtensions } from "./jquery-extensions";
import { installSugarCubeExtensions } from "./extensions";
import { Wikifier } from "./wikifier";
import type { SugarCubeRuntime } from "./runtime";

/** Refuse an API surface the runtime does not faithfully implement. */
function refuse(what: string): never {
  throw new Error(`SugarCube ${what} is not implemented by the runtime`);
}

const RESOLVABLE_GLOBALS: ReadonlySet<string> = new Set([
  "Math", "Number", "String", "Array", "Object", "JSON", "Date", "RegExp",
  "isNaN", "isFinite", "parseInt", "parseFloat",
  "visited",
]);

// HANDWRITTEN
export class SCEngine {
  private globalsInitialized = false;

  private rt: SugarCubeRuntime;

  constructor(rt: SugarCubeRuntime) {
    this.rt = rt;
  }

  /** Set up SugarCube globals on globalThis so eval'd scripts can reference them. */
  ensureGlobals(): void {
    if (this.globalsInitialized) return;
    this.globalsInitialized = true;

    const g = globalThis as typeof globalThis & Record<string, unknown>;
    const rt = this.rt;
    const Platform = rt.Platform;
    const State = rt.State;
    const Navigation = rt.Navigation;
    const Output = rt.Output;
    const Settings = rt.Settings;
    const Macro = rt.Macro;
    const Audio = rt.Audio;

    // --- Array / String prototype extensions ---
    installSugarCubeExtensions();

    // --- jQuery ---
    g.jQuery = jQuery;
    g.$ = jQuery;
    installExtensions();

    // --- version ---
    g.version = Object.freeze({
      title: "SugarCube",
      major: 2,
      minor: 36,
      patch: 1,
      prerelease: null,
      build: 9717,
      date: new Date("2021-12-22T05:37:33.467Z"),
      extensions: {},
      toString() {
        const prerelease = this.prerelease ? `-${this.prerelease}` : "";
        return `${this.major}.${this.minor}.${this.patch}${prerelease}+${this.build}`;
      },
      short() {
        const prerelease = this.prerelease ? `-${this.prerelease}` : "";
        return `${this.title} (v${this.major}.${this.minor}.${this.patch}${prerelease})`;
      },
      long() {
        return `${this.title} v${this.toString()} (${this.date.toUTCString()})`;
      },
    });

    if (!g.setup) g.setup = {};

    // --- Config ---
    // Only keys whose SugarCube 2.36 defaults are verified; every other key is absent
    // (SugarCube's Config is a frozen accessor object with validating setters, which
    // this plain object is not).
    g.Config = {
      passages: { nobr: false, displayTitles: false },
      saves: { id: "untitled-story", slots: 8 },
      history: { controls: true, maxStates: 40 },
      macros: { ifAssignmentError: true, maxLoopIterations: 1000, typeSkipKey: " ", typeVisitedPassages: true },
      debug: false,
      addVisitedLinkClass: false,
      cleanupWikifierOutput: false,
    };

    // --- PRNG ---
    // SugarCube's PRNG is seedrandom (ARC4); the runtime has no equivalent.
    const prng = {
      init(_seed?: string, _useEntropy?: boolean): never { return refuse("State.prng.init"); },
      isEnabled() { return false; },
      get pull(): never { return refuse("State.prng.pull"); },
      get seed(): never { return refuse("State.prng.seed"); },
      get state(): never { return refuse("State.prng.state"); },
    };

    // --- State ---
    g.State = {
      get variables() { return State.storyVars; },
      get temporary() { return State.tempVars; },
      get active() { return { title: Navigation.current(), variables: State.storyVars }; },
      hasPlayed(passage: string) { return State.hasPlayed(passage); },
      get length(): never { return refuse("State.length"); },
      get size(): never { return refuse("State.size"); },
      isEmpty(): never { return refuse("State.isEmpty"); },
      get turns() { return State.historyLength(); },
      get passage() { return Navigation.current(); },
      getVar(name: string) { return State.get(name); },
      setVar(name: string, value: unknown) { State.set(name, value); },
      prng,
    };

    // --- Save ---
    const onLoadCallbacks = new Set<Function>();
    const onSaveCallbacks = new Set<Function>();

    g.Save = {
      slots: {
        length: Platform.totalSlots(),
        count() { return Platform.slotCount(); },
        isEmpty() { return Platform.slotCount() === 0; },
        has(i: number) { return Platform.hasSlot(String(i)); },
        get(_i: number): never { return refuse("Save.slots.get"); },
        load(i: number) {
          const title = Platform.loadSlot(String(i));
          if (title) {
            for (const cb of onLoadCallbacks) cb();
            Navigation.goto(title);
          }
        },
        save(i: number, title?: string, metadata?: unknown) {
          if (title !== undefined || metadata !== undefined) refuse("Save.slots.save title/metadata");
          for (const cb of onSaveCallbacks) cb();
          Platform.saveSlot(String(i));
        },
        delete(i: number) { Platform.deleteSlot(String(i)); },
        ok(): never { return refuse("Save.slots.ok"); },
      },
      autosave: {
        has() { return Platform.hasSlot("auto"); },
        get(): never { return refuse("Save.autosave.get"); },
        load() {
          const title = Platform.loadSlot("auto");
          if (title) {
            for (const cb of onLoadCallbacks) cb();
            Navigation.goto(title);
          }
        },
        save(title?: string, metadata?: unknown) {
          if (title !== undefined || metadata !== undefined) refuse("Save.autosave.save title/metadata");
          Platform.saveSlot("auto");
        },
        delete() { Platform.deleteSlot("auto"); },
        ok(): never { return refuse("Save.autosave.ok"); },
      },
      export(_filename?: string, _metadata?: unknown): never { return refuse("Save.export"); },
      import(_event: unknown): never { return refuse("Save.import"); },
      serialize(_metadata?: unknown): never { return refuse("Save.serialize"); },
      deserialize(_data: string): never { return refuse("Save.deserialize"); },
      onLoad: {
        add(fn: Function) { onLoadCallbacks.add(fn); },
        delete(fn: Function) { onLoadCallbacks.delete(fn); },
        clear() { onLoadCallbacks.clear(); },
        get size() { return onLoadCallbacks.size; },
      },
      onSave: {
        add(fn: Function) { onSaveCallbacks.add(fn); },
        delete(fn: Function) { onSaveCallbacks.delete(fn); },
        clear() { onSaveCallbacks.clear(); },
        get size() { return onSaveCallbacks.size; },
      },
    };

    g.Macro = Macro;

    // --- Template ---
    // Template expansion (`?name`) is not implemented, so templates cannot be registered.
    g.Template = {
      add(_nameOrNames: string | string[], _fn: unknown): never { return refuse("Template.add"); },
    };

    g.Wikifier = Wikifier;

    // --- Passage ---
    // Compiled passages carry no source text, so the text-derived members refuse.
    class PassageShim {
      title: string;
      tags: string[];
      constructor(title: string) {
        this.title = title;
        this.tags = Navigation.getTags(this.title);
      }
      get text(): never { return refuse("Passage.text"); }
      get domId(): never { return refuse("Passage.domId"); }
      description(): never { return refuse("Passage.description"); }
      processText(): never { return refuse("Passage.processText"); }
      render(): DocumentFragment {
        const fn = Navigation.getPassage(this.title);
        if (!fn) throw new Error(`Passage.render: passage not found: "${this.title}"`);
        Output.pushBuffer();
        fn(rt);
        return Output.popBuffer();
      }
    }
    g.Passage = PassageShim;

    g.Scripting = {
      evalJavaScript(_code: string, _output?: unknown, _data?: unknown): never { return refuse("Scripting.evalJavaScript"); },
      evalTwineScript(_code: string, _output?: unknown, _data?: unknown): never { return refuse("Scripting.evalTwineScript"); },
      parse(_code: string): never { return refuse("Scripting.parse"); },
    };

    g.Engine = {
      play(passage: string, noHistory?: boolean) {
        if (noHistory !== undefined) refuse("Engine.play noHistory");
        Navigation.goto(passage);
      },
      show(): never { return refuse("Engine.show"); },
      restart(): never { return refuse("Engine.restart"); },
      backward() { Navigation.back(); },
      forward(): never { return refuse("Engine.forward"); },
      isPlaying(): never { return refuse("Engine.isPlaying"); },
      get state(): never { return refuse("Engine.state"); },
      minDomActionDelay: 40,
    };

    g.Story = {
      get(name: string) { return new PassageShim(name); },
      has(name: string) { return Navigation.has(name); },
      get title(): never { return refuse("Story.title"); },
      get domId(): never { return refuse("Story.domId"); },
    };

    g.UIBar = {
      stow() { Platform.stowSidebar(); },
      unstow() { Platform.unstowSidebar(); },
      destroy() { Platform.destroySidebar(); },
      hide(): never { return refuse("UIBar.hide"); },
      show(): never { return refuse("UIBar.show"); },
      isStowed(): never { return refuse("UIBar.isStowed"); },
    };

    g.L10n = { get(_key: string): never { return refuse("L10n.get"); } };

    g.Setting = {
      addToggle: Settings.addToggle.bind(Settings),
      addList: Settings.addList.bind(Settings),
      addRange: Settings.addRange.bind(Settings),
      load: Settings.load.bind(Settings),
      save: Settings.save.bind(Settings),
      reset: Settings.reset.bind(Settings),
    };

    g.Has = {
      audio: typeof HTMLAudioElement !== "undefined",
      fileAPI: typeof File !== "undefined" && typeof FileReader !== "undefined" && typeof FileList !== "undefined",
      geolocation: "geolocation" in navigator,
      mutationObserver: typeof MutationObserver !== "undefined",
      performance: typeof performance !== "undefined" && typeof performance.now === "function",
      storage: (() => {
        try { const k = "~sc-test"; localStorage.setItem(k, k); localStorage.removeItem(k); return true; }
        catch { return false; }
      })(),
    };

    const ua = navigator.userAgent.toLowerCase();
    g.Browser = Object.freeze({
      userAgent: ua,
      isMobile: Object.freeze({
        Android: /android/.test(ua),
        BlackBerry: /blackberry/.test(ua),
        iOS: /iphone|ipad|ipod/.test(ua),
        Opera: /opera mini/.test(ua),
        Windows: /iemobile/.test(ua),
        any() { return this.Android || this.BlackBerry || this.iOS || this.Opera || this.Windows; },
      }),
      isGecko: /gecko\/\d/.test(ua),
      isIE: false,
      ieVersion: null,
      isOpera: /(?:^opera|\bopr\/)/.test(ua),
      operaVersion: null,
      isVivaldi: /vivaldi/.test(ua),
    });

    let loadScreenLockId = 0;
    const loadScreenLocks = new Set<number>();
    g.LoadScreen = {
      lock(): number {
        const id = ++loadScreenLockId;
        loadScreenLocks.add(id);
        return id;
      },
      unlock(id: number): void {
        loadScreenLocks.delete(id);
      },
      get size() { return loadScreenLocks.size; },
    };

    g.Fullscreen = {
      isEnabled(): boolean { return Boolean(document.fullscreenEnabled); },
      isFullscreen(): boolean { return document.fullscreenElement != null; },
      get element(): Element | null { return document.fullscreenElement; },
      request(options?: FullscreenOptions, el?: Element): Promise<void> {
        if (options !== undefined || el !== undefined) refuse("Fullscreen.request arguments");
        return document.documentElement.requestFullscreen();
      },
      exit(): Promise<void> {
        return document.exitFullscreen();
      },
      toggle(options?: FullscreenOptions, el?: Element): Promise<void> {
        if (options !== undefined || el !== undefined) refuse("Fullscreen.toggle arguments");
        return document.fullscreenElement ? g.Fullscreen.exit() : g.Fullscreen.request();
      },
      onChange(fn: EventListener): void { document.addEventListener("fullscreenchange", fn); },
      offChange(fn: EventListener): void { document.removeEventListener("fullscreenchange", fn); },
      onError(fn: EventListener): void { document.addEventListener("fullscreenerror", fn); },
      offError(fn: EventListener): void { document.removeEventListener("fullscreenerror", fn); },
    };

    // --- SimpleAudio ---
    const audioCache = Audio.audioCache;
    const audioGroups = Audio.audioGroups;
    const playlists = Audio.playlists;
    let saMasterMuted = false;
    let saMasterVolume = 1;

    const rejectArrayArg = (what: string, args: unknown[]) => {
      if (args.some(a => Array.isArray(a))) refuse(`${what} with an array argument`);
    };

    g.SimpleAudio = {
      load(): never { return refuse("SimpleAudio.load"); },
      loadWithScreen(): never { return refuse("SimpleAudio.loadWithScreen"); },
      mute(state?: boolean): boolean {
        if (state !== undefined) {
          saMasterMuted = state;
          for (const handle of audioCache.values()) {
            Platform.setMuted(handle, state);
          }
        }
        return saMasterMuted;
      },
      muteOnHidden(_state?: boolean): never { return refuse("SimpleAudio.muteOnHidden"); },
      volume(level?: number): number {
        if (level !== undefined) {
          saMasterVolume = Math.max(0, Math.min(1, level));
          for (const handle of audioCache.values()) {
            Platform.setVolume(handle, saMasterVolume);
          }
        }
        return saMasterVolume;
      },
      stop(): void {
        for (const handle of audioCache.values()) {
          Platform.stopAudio(handle);
        }
      },
      select(_selector: string): never { return refuse("SimpleAudio.select"); },
      tracks: {
        add(trackId: string, ...sources: string[]) {
          rejectArrayArg("SimpleAudio.tracks.add", sources);
          audioCache.set(trackId, Platform.createAudio(sources));
        },
        get(_trackId: string): never { return refuse("SimpleAudio.tracks.get"); },
        has(trackId: string) { return audioCache.has(trackId); },
        delete(trackId: string) {
          const handle = audioCache.get(trackId);
          if (handle) {
            Platform.stopAudio(handle);
            audioCache.delete(trackId);
          }
        },
      },
      groups: {
        add(groupId: string, ...trackIds: string[]) {
          rejectArrayArg("SimpleAudio.groups.add", trackIds);
          audioGroups.set(groupId, trackIds);
        },
        get(groupId: string) { return audioGroups.get(groupId) ?? null; },
        has(groupId: string) { return audioGroups.has(groupId); },
        delete(groupId: string) { audioGroups.delete(groupId); },
      },
      lists: {
        add(_listId: string, ..._trackIds: string[]): never { return refuse("SimpleAudio.lists.add"); },
        get(_listId: string): never { return refuse("SimpleAudio.lists.get"); },
        has(listId: string) { return playlists.has(listId); },
        delete(listId: string) { playlists.delete(listId); },
      },
    };

    // --- Commands ---
    Settings.initCommands(Platform.registerCommand, Platform.showSettingsUI);
    Navigation.initCommands(Platform.registerCommand);

    Settings.load();

    // --- Dialog ---
    let dialogTitle = "";
    let dialogBody: HTMLDivElement = Output.doc.createElement("div") as HTMLDivElement;

    g.Dialog = {
      setup(title?: string, classNames?: string) {
        if (classNames !== undefined) refuse("Dialog.setup classNames");
        dialogTitle = title ?? "";
        dialogBody = Output.doc.createElement("div") as HTMLDivElement;
        return dialogBody;
      },
      isOpen(classNames?: string) {
        if (classNames !== undefined) refuse("Dialog.isOpen classNames");
        return Platform.isDialogOpen();
      },
      open(options?: unknown, closeFn?: Function) {
        if (options !== undefined || closeFn !== undefined) refuse("Dialog.open arguments");
        Platform.showDialog(dialogTitle, dialogBody);
      },
      close() { Platform.closeDialog(); },
      body() { return dialogBody; },
      append(...content: unknown[]) {
        for (const c of content) {
          if (!(c instanceof Node)) refuse("Dialog.append of a non-Node (SugarCube parses strings as HTML)");
          dialogBody.appendChild(c);
        }
      },
      wiki(content: string) {
        dialogBody.appendChild(Wikifier.wikifyEval(content));
      },
    };

    g.passage = () => Navigation.current();

    g.visited = (...passageNames: string[]) => {
      if (passageNames.some(p => typeof p !== "string")) refuse("visited with a non-string argument");
      if (passageNames.length === 0) {
        return State.visited(Navigation.current());
      }
      return Math.min(...passageNames.map(p => State.visited(p)));
    };
    g.visitedTags = (...tags: string[]) => {
      if (tags.length === 0) throw new Error("visitedTags called with insufficient parameters");
      let count = 0;
      for (const title of State.passages()) {
        const passageTags = Navigation.getTags(title);
        if (tags.every(t => passageTags.includes(t))) count++;
      }
      return count;
    };
    g.turns = () => State.historyLength();
    g.previous = (..._offset: unknown[]): never => refuse("previous");

    g.tags = (...passageNames: string[]) => {
      if (passageNames.some(p => typeof p !== "string")) refuse("tags with a non-string argument");
      if (passageNames.length === 0) {
        return Navigation.getTags(Navigation.current());
      }
      const result: string[] = [];
      for (const name of passageNames) {
        result.push(...Navigation.getTags(name));
      }
      return result;
    };

    g.clone = clone;

    g.importStyles = (...urls: string[]): Promise<void> => {
      if (urls.length !== 1 || typeof urls[0] !== "string") refuse("importStyles with other than a single URL");
      const url = urls[0];
      return new Promise((resolve, reject) => {
        const link = document.createElement("link");
        link.rel = "stylesheet";
        link.href = url;
        link.onload = () => resolve();
        link.onerror = () => reject(new Error(`failed to load stylesheet: ${url}`));
        document.head.appendChild(link);
      });
    };
  }

  /** Resolve a bare name to one of the globals the typed overloads declare. */
  resolve(name: "Math"): Math;
  resolve(name: "Number"): NumberConstructor;
  resolve(name: "String"): StringConstructor;
  resolve(name: "Array"): ArrayConstructor;
  resolve(name: "Object"): ObjectConstructor;
  resolve(name: "JSON"): JSON;
  resolve(name: "Date"): DateConstructor;
  resolve(name: "RegExp"): RegExpConstructor;
  resolve(name: "isNaN"): typeof globalThis.isNaN;
  resolve(name: "isFinite"): typeof globalThis.isFinite;
  resolve(name: "parseInt"): typeof globalThis.parseInt;
  resolve(name: "parseFloat"): typeof globalThis.parseFloat;
  resolve(name: "visited"): (...passages: string[]) => number;
  resolve(name: string): never;
  resolve(name: string): unknown {
    if (!RESOLVABLE_GLOBALS.has(name)) {
      throw new Error(`Engine.resolve: "${name}" is not a global the runtime declares`);
    }
    const value = (globalThis as typeof globalThis & Record<string, unknown>)[name];
    if (value === undefined) {
      throw new Error(`Engine.resolve: global "${name}" is declared but the runtime does not define it`);
    }
    return value;
  }

  /** Throw an error message wrapped in an Error object. */
  error(message: string): never {
    throw new Error(message);
  }

  /** Throw an arbitrary value (JS `throw expr` statement lowering). */
  throw(value: unknown): never {
    throw value;
  }

  /** Break out of a loop (<<break>>). */
  break(): never {
    throw BREAK_SENTINEL;
  }

  /** Continue to next iteration (<<continue>>). */
  continue(): never {
    throw CONTINUE_SENTINEL;
  }

  /** Check if an error is a break sentinel. */
  isBreak(e: unknown): boolean {
    return e === BREAK_SENTINEL;
  }

  /** Check if an error is a continue sentinel. */
  isContinue(e: unknown): boolean {
    return e === CONTINUE_SENTINEL;
  }
}

// --- Pure function exports (no mutable state) ---

/** Sentinel for <<break>>. */
const BREAK_SENTINEL = Symbol("break");

/** Sentinel for <<continue>>. */
const CONTINUE_SENTINEL = Symbol("continue");

/** Deep clone a value (SugarCube's clone() function). */
// HANDWRITTEN
export function clone<T>(value: T): T {
  if (value === null || value === undefined) return value;
  if (typeof value !== "object") return value;

  if (value instanceof String || value instanceof Number || value instanceof Boolean) {
    throw new Error("clone: primitive wrapper objects are not implemented by the runtime");
  }
  if (typeof (value as Record<string, unknown>)["clone"] === "function") {
    return (value as { clone(deep: boolean): unknown }).clone(true) as unknown as T;
  }

  if (value instanceof Array) {
    const copy: unknown[] = new Array(value.length);
    for (const key of Object.keys(value)) {
      (copy as Record<string, unknown>)[key] = clone((value as Record<string, unknown>)[key]);
    }
    return copy as unknown as T;
  }

  if ((value as { nodeType?: unknown }).nodeType) {
    throw new Error("clone: DOM nodes are not implemented by the runtime");
  }

  if (value instanceof Date) return new Date(value.getTime()) as unknown as T;
  if (value instanceof Map) {
    const copy = new Map<unknown, unknown>();
    value.forEach((val, key) => copy.set(key, clone(val)));
    return copy as unknown as T;
  }
  if (value instanceof RegExp) return new RegExp(value) as unknown as T;
  if (value instanceof Set) {
    const copy = new Set<unknown>();
    value.forEach((val) => copy.add(clone(val)));
    return copy as unknown as T;
  }

  const copy = Object.create(Object.getPrototypeOf(value)) as Record<string, unknown>;
  for (const key of Object.keys(value)) {
    copy[key] = clone((value as Record<string, unknown>)[key]);
  }
  return copy as unknown as T;
}

/** Create an iterator over a collection (for <<for _v range collection>>). */
// HANDWRITTEN
export function iterate(collection: unknown): { entries: [unknown, unknown][]; index: number } {
  const entries: [unknown, unknown][] = [];
  if (Array.isArray(collection)) {
    for (let i = 0; i < collection.length; i++) {
      entries.push([i, collection[i]]);
    }
  } else if (Object.prototype.toString.call(collection) === "[object Object]") {
    for (const key of Object.keys(collection as object)) {
      entries.push([key, (collection as Record<string, unknown>)[key]]);
    }
  } else {
    throw new Error(`iterate: unsupported range expression type: ${Object.prototype.toString.call(collection)}`);
  }
  return { entries, index: 0 };
}

/** Check if an iterator has more elements. */
// HANDWRITTEN
export function iterator_has_next(iter: { entries: [unknown, unknown][]; index: number }): boolean {
  return iter.index < iter.entries.length;
}

/** Get the next value from an iterator. */
// HANDWRITTEN
export function iterator_next_value(iter: { entries: [unknown, unknown][]; index: number }): unknown {
  const entry = iter.entries[iter.index];
  if (!entry) throw new Error("iterator_next_value: iterator is exhausted");
  iter.index++;
  return entry[1];
}

/** Get the next key from an iterator. */
// HANDWRITTEN
export function iterator_next_key(iter: { entries: [unknown, unknown][]; index: number }): unknown {
  const entry = iter.entries[iter.index - 1];
  if (!entry) throw new Error("iterator_next_key: no current entry");
  return entry[0];
}

/** Unsigned right shift (>>>). */
// HANDWRITTEN
export function ushr(a: unknown, b: unknown): number {
  return (a as number) >>> (b as number);
}

/** instanceof check. */
// HANDWRITTEN
export function instanceof_(value: unknown, type_: unknown): boolean {
  return value instanceof (type_ as new (...args: unknown[]) => unknown);
}
// HANDWRITTEN
export { instanceof_ as instanceof };
