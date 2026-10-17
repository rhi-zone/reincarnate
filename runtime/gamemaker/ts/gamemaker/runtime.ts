// HANDWRITTEN: This file is a temporary implementation placeholder. All exports
// will be replaced by code generated from IR bodies once implemented. Do not
// add new functionality here — implement it in the appropriate runtime_bodies.rs
// (or equivalent source-engine registration file) instead.

/**
 * GML Runtime — GameRuntime class and game configuration.
 *
 * GMLObject lives in its own module.
 */

import { currentTimeMs } from "../shared/platform/timing";
import { isNetworkConnected, writeClipboard } from "../shared/platform/system";
import { openUrl, requestFullscreen, exitFullscreen, setWindowTitle, windowHasFocus } from "../shared/platform/window";
import { PersistenceState, storePersistence, fetchPersistence, removePersistence } from "../shared/platform/persistence";
import { deviceConnected, deviceDescription, deviceCount } from "../shared/platform/input";
import { DrawState } from "./draw";
import { Colors, HAligns, VAligns } from "./color";
import { StorageState } from "./storage";
import { AsyncState, ASYNC_EVENT_HANDLERS } from "./async";
import type { GameHost } from "./host";
import { SINGLE_PRECISION_BUILTINS } from "./constants";
import { GMLObject, __baseproto } from "./object";

// Re-exports for class_preamble
// HANDWRITTEN
export { GMLObject } from "./object";
// HANDWRITTEN
export { Colors, HAligns, VAligns };

// ---- GameRuntime ----

// HANDWRITTEN
export class GameRuntime {
  /** Services the embedder supplied to this instance. */
  readonly host: GameHost;

  // Sub-state containers
  _async = new AsyncState();
  _draw = new DrawState();
  _storage = new StorageState();
  _persistence = new PersistenceState();

  // Buffer state: each entry is { data, pos, kind, align }
  _buffers = new Map<number, { data: Uint8Array; pos: number; kind: number; align: number }>();
  _nextBufferId = 1;

  // Audio emitter state
  private _audioEmitters = new Map<number, { x: number; y: number; z: number; vx: number; vy: number; vz: number; falloff_ref: number; falloff_max: number; falloff_factor: number }>();
  private _nextEmitterId = 1;

  // MP grid (pathfinding) state
  private _mpGrids = new Map<number, { left: number; top: number; hcells: number; vcells: number; cellw: number; cellh: number; blocked: Uint8Array }>();
  private _nextMpGridId = 1;
  private _paths = new Map<number, { points: { x: number; y: number }[] }>();
  private _nextPathId = 1;

  // File text handles: id → { path, content, pos, mode: 'r'|'w' }
  _textFiles = new Map<number, { path: string; content: string; pos: number; mode: 'r' | 'w' }>();
  _nextTextFileId = 1;

  /** GML built-in global `room_width` — width in pixels of the current room. */
  get room_width(): number { throw new Error("gamemaker runtime: room_width requires the sprite/texture/font/room data that the frontend no longer emits"); }
  get room_height(): number { throw new Error("gamemaker runtime: room_height requires the sprite/texture/font/room data that the frontend no longer emits"); }
  private _startTimeMs = currentTimeMs();
  get current_time(): number { return Math.floor(currentTimeMs() - this._startTimeMs); }

  // GML built-in globals for the current wall-clock date/time (read-only).
  /** Current year (e.g. 2024). */
  get current_year(): number { return new Date().getFullYear(); }
  /** Current month, 1-12. */
  get current_month(): number { return new Date().getMonth() + 1; }
  /** Current day of the month, 1-31. */
  get current_day(): number { return new Date().getDate(); }
  /** Current weekday, 0 (Sunday) - 6 (Saturday). */
  get current_weekday(): number { return new Date().getDay(); }
  /** Current hour, 0-23. */
  get current_hour(): number { return new Date().getHours(); }
  /** Current minute, 0-59. */
  get current_minute(): number { return new Date().getMinutes(); }
  /** Current second, 0-59. */
  get current_second(): number { return new Date().getSeconds(); }

  /**
   * GML built-in global `async_load` — holds a DS Map handle during asynchronous
   * events and an invalid handle (-1) at all other times
   * (manual: Builtin Global Variables / async_load).
   */
  async_load = -1;
  roomVariables: GMLObject[] = [];
  /** Object table for resolving numeric object indices. Nothing populates it (no object data is emitted), so a numeric index never resolves. */
  classes: (typeof GMLObject)[] = [];
  _instancesByClass = new Map<Function, GMLObject[]>();

  // Global variable object — GML's `global` is an object instance (id=-5) that holds
  // global variables. Typed as GMLObject so it can be used in instance contexts
  // (with(global), instance_destroy(global), etc.).
  global: GMLObject = Object.assign(new GMLObject(), { _rt: this });

  constructor(host: GameHost = {}) {
    this.host = host;
    // The manual states no initial value for the builtin globals `score`, `lives` and
    // `health`, so reading one is an error.
    for (const name of ["score", "lives", "health"]) {
      Object.defineProperty(this.global, name, {
        get(): never { throw new Error(`gamemaker runtime: ${name} has no established initial value`); },
      });
    }
  }

  /**
   * Epsilon of the number comparisons (`math_get_epsilon` / `math_set_epsilon`).
   * Default 0.00001, as in GameMaker-HTML5 `g_GMLMathEpsilon`
   * (scripts/functions/Function_Maths.js) and the manual's `math_set_epsilon` page.
   */
  private _mathEpsilon = 0.00001;

  /** GML `math_get_epsilon()`: the epsilon the number comparisons use. */
  math_get_epsilon(): number { return this._mathEpsilon; }

  // ---- Draw config setters ----

  draw_set_halign(halign: number): void { this._draw.config.halign = halign; }
  draw_set_valign(valign: number): void { this._draw.config.valign = valign; }
  draw_set_alpha(alpha: number): void { this._draw.alpha = alpha; }
  draw_get_alpha(): number { return this._draw.alpha; }
  draw_get_colour(): number { return this._draw.config.color; }

  // ---- Storage API ----

  ini_open(path: string): void {
    if (this._storage.iniPath !== "") throw new Error(`ini_open: "${this._storage.iniPath}" is still open and closing it implicitly is not implemented`);
    this._storage.iniPath = path;
    const _iniBytes = this._readFile(path);
    this.ini_open_from_string(_iniBytes ? new TextDecoder().decode(_iniBytes) : null);
  }

  ini_open_from_string(str: string | null): void {
    if (!str) {
      this._storage.iniContents = {};
      return;
    }
    const sections: Record<string, Record<string, string>> = {};
    const sectionList = str.split(/\s+(?=\[[^\]]+\])/g);
    for (const sectionStr of sectionList) {
      const m = sectionStr.match(/^(?:\[([^\]]+)\])([\s\S]+)/);
      if (!m) throw new Error(`ini_open_from_string: malformed section "${sectionStr}"`);
      const [, name, contents] = m;
      const section: Record<string, string> = {};
      const keyList = contents!.trim().split(/\s+(?=.+=.+)/g);
      for (const kv of keyList) {
        const km = kv.match(/(.+?)=(.+)/);
        if (km) section[km[1]!] = km[2]!;
      }
      sections[name!] = section;
    }
    this._storage.iniContents = sections;
  }

  ini_read_real(section: string, key: string, defaultVal: number): number {
    return +this.ini_read_string(section, key, String(defaultVal));
  }

  ini_read_string(section: string, key: string, defaultVal: string): string {
    const val = (this._storage.iniContents[section] || {})[key];
    return val === undefined ? defaultVal : val;
  }

  ini_write_real(section: string, key: string, value: number): void {
    this.ini_write_string(section, key, String(value));
  }

  ini_write_string(section: string, key: string, value: string): void {
    if (this._storage.iniContents[section] === undefined) {
      this._storage.iniContents[section] = {};
    }
    this._storage.iniContents[section]![key] = String(value);
  }

  ini_section_exists(section: string): boolean {
    return this._storage.iniContents[section] !== undefined;
  }

  ini_key_exists(section: string, key: string): boolean {
    return this._storage.iniContents[section] !== undefined && this._storage.iniContents[section][key] !== undefined;
  }

  ini_section_delete(section: string): void {
    delete this._storage.iniContents[section];
  }

  ini_key_delete(section: string, key: string): void {
    if (this._storage.iniContents[section]) {
      delete this._storage.iniContents[section]![key];
    }
  }

  ini_close(): string {
    let result = "";
    for (const section in this._storage.iniContents) {
      result += `[${section}]\n`;
      for (const key in this._storage.iniContents[section]) {
        result += `${key}=${this._storage.iniContents[section]![key]}\n`;
      }
      result += "\n";
    }
    this._writeFile(this._storage.iniPath, new TextEncoder().encode(result));
    this._storage.iniPath = "";
    this._storage.iniContents = {};
    return result;
  }

  // ---- Asynchronous events and game end ----

  /**
   * Raise the asynchronous event `eventType` (one of the numeric event ids of the manual's
   * "Async Event Constants" table) with the DS map `map` as its `async_load`: the runtime
   * side of the extension API call `CreateAsyncEventWithDSMap(map, event)`. The event waits
   * in this instance's queue until `processAsyncEvents`; the queue owns `map` from here on
   * and destroys it after the event ran.
   */
  createAsyncEventWithDSMap(map: number, eventType: number): void {
    if (!ASYNC_EVENT_HANDLERS.has(eventType)) {
      throw new Error(`createAsyncEventWithDSMap: ${eventType} is not an asynchronous event type with an event handler`);
    }
    this._map(map);
    this._async.pending.push({ map, eventType });
  }

  /**
   * Dispatch the queued asynchronous events, oldest first. Events raised while this runs wait
   * for the next call.
   *
   * UNVERIFIED (TODO.md, "Asynchronous events"): the manual does not say where in the step
   * the queue is processed or whether events raised during processing run in the same pass.
   * The step loop that calls this does not exist yet.
   */
  processAsyncEvents(): void {
    const count = this._async.pending.length;
    for (let i = 0; i < count; i++) {
      const event = this._async.pending.shift()!;
      this._performAsyncEvent(event.eventType, event.map);
    }
  }

  /**
   * Run the asynchronous event `eventType` now, for every instance. Manual (Async Events):
   * the events "are fired for all instances that have them", and `async_load` points to
   * the DS map only during the event, the map being "created at the start of the event, then
   * deleted again at the end". `async_load` is restored to its previous value afterwards,
   * which is -1 unless this runs inside another asynchronous event (UNVERIFIED for nesting).
   */
  private _performAsyncEvent(eventType: number, map: number): void {
    const handler = ASYNC_EVENT_HANDLERS.get(eventType);
    if (handler === undefined) throw new Error(`asynchronous event type ${eventType} has no event handler`);
    const previous = this.async_load;
    this.async_load = map;
    try {
      for (const instance of this.getInstances()) {
        (instance as unknown as Record<string, () => void>)[handler]!();
      }
    } finally {
      this._dsMaps.delete(map);
      this.async_load = previous;
    }
  }

  /**
   * GML `game_end(return_code)`. Manual: "This will not happen instantaneously, but rather at
   * the end of the current step", where the Game End event is triggered. This records the
   * request; `processGameEnd` is what runs at the end of the step. A second call keeps the
   * first call's return code (UNVERIFIED: the manual is silent on repeated calls).
   */
  game_end(returnCode: number = 0): void {
    if (this._async.gameEndCode === null) this._async.gameEndCode = returnCode;
  }

  /**
   * To be called at the end of each step by the step loop (which does not exist yet). If
   * `game_end` was called, runs the Game End event of every instance once and returns the
   * return code the embedder should end the application with; otherwise returns null.
   */
  processGameEnd(): number | null {
    const code = this._async.gameEndCode;
    if (code === null || this._async.gameEndPerformed) return null;
    this._async.gameEndPerformed = true;
    for (const instance of this.getInstances()) instance.gameend();
    return code;
  }

  // ---- Global variable API ----

  variable_global_exists(key: string): boolean {
    return key in this.global;
  }

  variable_global_get(key: string): any {
    return Reflect.get(this.global, key);
  }

  variable_global_set(key: string, value: any): void {
    if (SINGLE_PRECISION_BUILTINS.has(key)) throw new Error(`variable_global_set: "${key}" is a single precision builtin variable and no float32 rounding is implemented`);
    if (!Reflect.set(this.global, key, value)) throw new Error(`variable_global_set: cannot set "${key}"`);
  }

  // ---- Instance field helpers ----

  /** Get a field value from a specific instance or the first instance of a given class.
   * Returns `unknown`; the emitter injects `as <type>` casts at call sites where
   * type inference resolved the field type via ResolveInstanceField constraints. */
  getInstanceField(cls: GMLObject | typeof GMLObject | number | null, field: string): unknown {
    if (cls instanceof GMLObject) return (cls as unknown as Record<string, unknown>)[field];
    const clazz = typeof cls === 'number' ? this.classes[cls] : cls;
    if (!clazz) throw new Error(`getInstanceField: unknown object ${String(cls)}`);
    const inst = this.roomVariables.find((o) => o instanceof clazz);
    if (!inst) throw new Error(`getInstanceField: no instance of ${clazz.name} exists`);
    return (inst as unknown as Record<string, unknown>)[field];
  }

  /** Set a field value on a specific instance or the first instance of a given class. */
  setInstanceField(cls: GMLObject | typeof GMLObject | number | null, field: string, value: unknown): void {
    if (cls instanceof GMLObject) { (cls as unknown as Record<string, unknown>)[field] = value; return; }
    const clazz = typeof cls === 'number' ? this.classes[cls] : cls;
    if (!clazz) throw new Error(`setInstanceField: unknown object ${String(cls)}`);
    const inst = this.roomVariables.find((o) => o instanceof clazz);
    if (!inst) throw new Error(`setInstanceField: no instance of ${clazz.name} exists`);
    (inst as unknown as Record<string, unknown>)[field] = value;
  }

  /** Set an indexed element of a field on a specific instance or the first instance of a given class. */
  setInstanceFieldIndex(cls: GMLObject | typeof GMLObject | number | null, field: string, index: number, value: unknown): void {
    if (cls instanceof GMLObject) { (cls as unknown as Record<string, unknown[]>)[field]![index] = value; return; }
    const clazz = typeof cls === 'number' ? this.classes[cls] : cls;
    if (!clazz) throw new Error(`setInstanceFieldIndex: unknown object ${String(cls)}`);
    const inst = this.roomVariables.find((o) => o instanceof clazz);
    if (!inst) throw new Error(`setInstanceFieldIndex: no instance of ${clazz.name} exists`);
    (inst as unknown as Record<string, unknown[]>)[field]![index] = value;
  }

  /** Get a field value from ALL instances.
   * Returns `unknown`; the emitter injects `as <type>` casts at call sites where
   * type inference resolved the field type via ResolveInstanceField constraints. */
  getAllField(field: string): unknown {
    for (const inst of this.roomVariables) {
      return (inst as unknown as Record<string, unknown>)[field];
    }
    return undefined;
  }

  /** Set a field value on ALL instances. */
  setAllField(field: string, value: unknown): void {
    for (const inst of this.roomVariables) {
      (inst as unknown as Record<string, unknown>)[field] = value;
    }
  }

  /** Execute a block for each instance of a given type (or all). */
  withInstances<T extends GMLObject>(
    target: (new(...args: any[]) => T) | T | number,
    callback: (inst: T) => void,
  ): void {
    if (typeof target === 'function') {
      // class constructor — iterate all instances of this class
      for (const inst of this.roomVariables.slice()) {
        if (inst instanceof (target as Function)) callback(inst as T);
      }
    } else if (target === -1) {
      for (const inst of this.roomVariables.slice()) callback(inst as T);
    } else if (target === -2) {
      // other — handled by caller
    } else if (target instanceof GMLObject) {
      // specific instance
      callback(target as T);
    }
  }

  /** Return a snapshot of all active instances in the room. Used by inlined `with (all)` loops. */
  getInstances(): GMLObject[] {
    return this.roomVariables.slice();
  }

  /** Return a typed snapshot of all active instances of a given class. Used by inlined `with (ClassName)` loops. */
  getInstancesOf<T extends GMLObject>(clazz: new(...args: unknown[]) => T): T[] {
    return (this._getInstances(clazz) as T[]).slice();
  }

  // ---- Per-runtime instance tracking ----

  _getInstances(clazz: Function): GMLObject[] {
    let arr = this._instancesByClass.get(clazz);
    if (!arr) {
      arr = [];
      this._instancesByClass.set(clazz, arr);
    }
    return arr;
  }

  // ---- Instance management (internal) ----

  _instanceDestroy(instance: GMLObject): void {
    instance.destroy();
    let c: Function = instance.constructor as Function;
    while (c !== __baseproto) {
      const arr = this._getInstances(c);
      const idx = arr.indexOf(instance);
      if (idx > -1) arr.splice(idx, 1);
      c = Object.getPrototypeOf(c) as Function;
    }
    const idx = this.roomVariables.indexOf(instance);
    if (idx > -1) this.roomVariables.splice(idx, 1);
  }

  // ---- Public instance API (called from emitted code) ----

  /** GML `other` — the "other" instance in collision/with events. */
  other: any = null;

  object_is_ancestor(cls: typeof GMLObject, parent: typeof GMLObject): boolean {
    let proto = Object.getPrototypeOf(cls);
    while (proto && proto !== __baseproto) {
      if (proto === parent) return true;
      proto = Object.getPrototypeOf(proto);
    }
    return false;
  }

  // ---- Array API (GMS2 style) ----

  array_create(size: number = 0, defaultVal: any = 0): any[] { return new Array(size).fill(defaultVal); }
  array_concat(...arrs: any[]): any[] { return ([] as any[]).concat(...arrs); }
  // ---- Audio Emitter API ----

  audio_emitter_create(): number {
    const id = this._nextEmitterId++;
    this._audioEmitters.set(id, { x: 0, y: 0, z: 0, vx: 0, vy: 0, vz: 0, falloff_ref: 100, falloff_max: 300, falloff_factor: 1 });
    return id;
  }
  audio_emitter_free(id: number): void { this._audioEmitters.delete(id); }
  audio_emitter_exists(id: number): boolean { return this._audioEmitters.has(id); }
  audio_emitter_position(id: number, x: number, y: number, z: number): void {
    const e = this._need(this._audioEmitters, "audioEmitters", id);
    e.x = x; e.y = y; e.z = z;
  }
  audio_emitter_velocity(id: number, vx: number, vy: number, vz: number): void {
    const e = this._need(this._audioEmitters, "audioEmitters", id);
    e.vx = vx; e.vy = vy; e.vz = vz;
  }
  audio_emitter_falloff(id: number, falloff_ref: number, falloff_max: number, falloff_factor: number): void {
    const e = this._need(this._audioEmitters, "audioEmitters", id);
    e.falloff_ref = falloff_ref; e.falloff_max = falloff_max; e.falloff_factor = falloff_factor;
  }

  // ---- DS (Data Structure) API — backed by JS Map / Array ----

  private _dsLists = new Map<number, any[]>();
  private _dsMaps = new Map<number, Map<any, any>>();
  private _dsGrids = new Map<number, { w: number; h: number; data: any[] }>();
  private _dsStacks = new Map<number, any[]>();
  private _dsQueues = new Map<number, any[]>();
  private _dsNextId = 1;

  ds_list_create(): number { const id = this._dsNextId++; this._dsLists.set(id, []); return id; }
  ds_list_destroy(list: number): void { this._dsLists.delete(list); }
  ds_list_add(list: number, ...vals: any[]): void { this._list(list).push(...vals); }
  ds_list_size(list: number): number { return this._list(list).length; }
  ds_list_find_value(list: number, pos: number): any { return this._list(list)[pos]; }
  ds_list_set(list: number, pos: number, val: any): void { this._list(list)[pos] = val; }
  ds_list_delete(list: number, pos: number): void { this._list(list).splice(pos, 1); }
  ds_list_clear(list: number): void { this._list(list).length = 0; }
  ds_list_find_index(list: number, val: any): number { return this._list(list).indexOf(val); }
  ds_list_insert(list: number, pos: number, val: any): void { this._list(list).splice(pos, 0, val); }
  ds_list_shuffle(list: number): void {
    const l = this._list(list);
    for (let i = l.length - 1; i > 0; i--) {
      const j = Math.floor(Math.random() * (i + 1));
      [l[i], l[j]] = [l[j], l[i]];
    }
  }

  ds_map_create(): number { const id = this._dsNextId++; this._dsMaps.set(id, new Map()); return id; }
  ds_map_destroy(map: number): void { this._dsMaps.delete(map); }
  ds_map_add(map: number, key: any, val: any): boolean {
    const m = this._map(map);
    if (m.has(key)) return false;
    m.set(key, val);
    return true;
  }
  ds_map_set(map: number, key: any, val: any): void { this._map(map).set(key, val); }
  ds_map_find_value(map: number, key: any): any { return this._map(map).get(key); }
  ds_map_exists(map: number, key: any): boolean { return this._map(map).has(key); }
  ds_map_delete(map: number, key: any): void { this._map(map).delete(key); }
  ds_map_size(map: number): number { return this._map(map).size; }
  ds_map_clear(map: number): void { this._map(map).clear(); }

  ds_grid_create(w: number, h: number): number {
    const id = this._dsNextId++;
    this._dsGrids.set(id, { w, h, data: new Array(w * h).fill(0) });
    return id;
  }
  ds_grid_destroy(grid: number): void { this._dsGrids.delete(grid); }
  ds_grid_get(grid: number, x: number, y: number): any {
    const g = this._grid(grid);
    if (x < 0 || x >= g.w || y < 0 || y >= g.h) throw new Error(`ds_grid_get: (${x}, ${y}) is outside ${g.w}x${g.h} grid ${grid}`);
    return g.data[y * g.w + x];
  }
  ds_grid_set(grid: number, x: number, y: number, val: any): void {
    const g = this._grid(grid);
    if (x < 0 || x >= g.w || y < 0 || y >= g.h) throw new Error(`ds_grid_set: (${x}, ${y}) is outside ${g.w}x${g.h} grid ${grid}`);
    g.data[y * g.w + x] = val;
  }
  ds_grid_width(grid: number): number { return this._grid(grid).w; }
  ds_grid_height(grid: number): number { return this._grid(grid).h; }
  ds_grid_clear(grid: number, val: any): void { this._grid(grid).data.fill(val); }
  ds_grid_add(grid: number, x: number, y: number, val: any): void {
    const g = this._grid(grid);
    if (x < 0 || x >= g.w || y < 0 || y >= g.h) throw new Error(`ds_grid_add: (${x}, ${y}) is outside ${g.w}x${g.h} grid ${grid}`);
    g.data[y * g.w + x] = g.data[y * g.w + x] + val;
  }

  ds_stack_create(): number { const id = this._dsNextId++; this._dsStacks.set(id, []); return id; }
  ds_stack_destroy(stack: number): void { this._dsStacks.delete(stack); }
  ds_stack_push(stack: number, val: any): void { this._stack(stack).push(val); }
  ds_stack_pop(stack: number): any { return this._stack(stack).pop(); }
  ds_stack_top(stack: number): any { const s = this._stack(stack); return s[s.length - 1]; }
  ds_stack_size(stack: number): number { return this._stack(stack).length; }
  ds_stack_empty(stack: number): boolean { return this._stack(stack).length === 0; }

  ds_queue_create(): number { const id = this._dsNextId++; this._dsQueues.set(id, []); return id; }
  ds_queue_destroy(queue: number): void { this._dsQueues.delete(queue); }
  ds_queue_enqueue(queue: number, val: any): void { this._queue(queue).push(val); }
  ds_queue_dequeue(queue: number): any { return this._queue(queue).shift(); }
  ds_queue_head(queue: number): any { return this._queue(queue)[0]; }
  ds_queue_size(queue: number): number { return this._queue(queue).length; }
  private _dsGet<T>(table: Map<number, T>, kind: string, id: number): T {
    const v = table.get(id);
    if (v === undefined) throw new Error(`${kind}: unknown data structure id ${id}`);
    return v;
  }
  private _list(id: number): any[] { return this._dsGet(this._dsLists, "ds_list", id); }
  private _map(id: number): Map<any, any> { return this._dsGet(this._dsMaps, "ds_map", id); }
  private _grid(id: number): { w: number; h: number; data: any[] } { return this._dsGet(this._dsGrids, "ds_grid", id); }
  private _stack(id: number): any[] { return this._dsGet(this._dsStacks, "ds_stack", id); }
  private _queue(id: number): any[] { return this._dsGet(this._dsQueues, "ds_queue", id); }
  private _checkGridRegion(fn: string, grid: number, g: { w: number; h: number }, x1: number, y1: number, x2: number, y2: number): void {
    if (x1 < 0 || y1 < 0 || x2 < x1 || y2 < y1 || x2 >= g.w || y2 >= g.h) {
      throw new Error(`${fn}: region (${x1}, ${y1})-(${x2}, ${y2}) is outside ${g.w}x${g.h} grid ${grid}`);
    }
  }
  private _buffer(id: number): { data: Uint8Array; pos: number; kind: number; align: number } {
    const b = this._buffers.get(id);
    if (b === undefined) throw new Error(`unknown buffer id ${id}`);
    return b;
  }
  private _need<T>(table: Map<number, T>, kind: string, id: number): T {
    const v = table.get(id);
    if (v === undefined) throw new Error(`unknown ${kind} id ${id}`);
    return v;
  }
  private _textFile(fn: string, id: number, mode: 'r' | 'w'): { path: string; content: string; pos: number; mode: 'r' | 'w' } {
    const f = this._need(this._textFiles, "textFiles", id);
    if (f.mode !== mode) throw new Error(`${fn}: text file ${id} is not open for ${mode === 'r' ? "reading" : "writing"}`);
    return f;
  }
  ds_queue_empty(queue: number): boolean { return this._queue(queue).length === 0; }

  // ---- Method binding ----
  // GML method(instance, func) binds `instance` as the self context for func.
  // Our functions take (_rt, self, ...args), so we partially-apply both.
  // eslint-disable-next-line @typescript-eslint/no-unsafe-function-type
  method(_instance: any, func: ((...args: any[]) => any) | Function): (...args: any[]) => any {
    const rt = this;
    return (...args: any[]) => (func as (...args: any[]) => any)(rt, _instance, ...args);
  }

  // ---- Variable struct helpers ----
  struct_remove(struct: any, name: string): void {
    if (struct == null) throw new Error(`struct_remove: cannot remove "${name}" from ${struct}`);
    delete struct[name];
  }
  is_instanceof(value: any, constructor: any): boolean {
    if (value == null || constructor == null) return false;
    const proto = Object.getPrototypeOf(value);
    return proto !== null && (proto.constructor === constructor || value instanceof constructor);
  }

  // ---- Point / geometry helpers ----
  point_in_triangle(px: number, py: number, x1: number, y1: number, x2: number, y2: number, x3: number, y3: number): boolean {
    // Barycentric coordinate method
    const d = (y2 - y3) * (x1 - x3) + (x3 - x2) * (y1 - y3);
    const a = ((y2 - y3) * (px - x3) + (x3 - x2) * (py - y3)) / d;
    const b = ((y3 - y1) * (px - x3) + (x1 - x3) * (py - y3)) / d;
    const c = 1 - a - b;
    return a >= 0 && b >= 0 && c >= 0;
  }
  // ---- Object metadata ----
  object_get_name(cls: typeof GMLObject): string {
    return cls.name;
  }
  // ---- Window ----
  window_get_fullscreen(): boolean { return !!document.fullscreenElement; }

  // ---- Draw extras ----
  draw_get_halign(): number { return this._draw.config.halign; }
  draw_get_valign(): number { return this._draw.config.valign; }

  // ---- Other-instance field setter (used by setOther rewrite) ----
  setOtherField(other: any, field: string, value: any): void {
    if (other != null) other[field] = value;
  }

  // ---- Variable instance helpers ----
  variable_instance_get(inst: any, name: string): any {
    if (inst == null) throw new Error(`variable_instance_get: cannot read "${name}" from ${inst}`);
    return inst[name];
  }

  // ---- Misc ----
  show_error(str: string, _abort: boolean): void { throw new Error(`GML show_error: ${str}`); }
  show_debug_message(msg: any): void { console.log(msg); }
  // ---- Buffer API ----
  // GML buffer kind constants: 0=fixed, 1=grow, 2=wrap, 3=fast(grow), 4=vbuffer

  buffer_create(size: number, kind: number, alignment: number): number {
    const id = this._nextBufferId++;
    this._buffers.set(id, {
      data: new Uint8Array(size),
      pos: 0,
      kind,
      align: alignment,
    });
    return id;
  }

  _bufferGrow(buf: { data: Uint8Array; pos: number; kind: number }, needed: number): void {
    if (buf.kind === 0 || buf.kind === 4) return;  // fixed/vbuffer: no grow
    if (buf.data.length >= needed) return;
    let newSize = Math.max(buf.data.length * 2, needed);
    const newData = new Uint8Array(newSize);
    newData.set(buf.data);
    buf.data = newData;
  }

  buffer_delete(bufId: number): void {
    this._buffers.delete(bufId);
  }

  // ---- File API (persistence-backed text file simulation) ----
  // The manual's "The File System" page: there are two file areas, the file bundle (read-only)
  // and the save area (read/write; here the persistence layer). A read checks the save area
  // first and then the bundle; a write only ever goes to the save area.
  private _fileKey(path: string): string { return `gml_file:${path}`; }
  /** The bytes of `path` as a read sees it (save area, then bundle), or null if neither has it. */
  private _readFile(path: string): Uint8Array | null {
    return fetchPersistence(this._persistence, this._fileKey(path)) ?? this.host.bundle?.read(path) ?? null;
  }
  /** Write `data` to `path` in the save area. */
  private _writeFile(path: string, data: Uint8Array): void {
    storePersistence(this._persistence, this._fileKey(path), data);
  }
  file_text_write_string(file: number, str: string): void {
    this._textFile("file_text_write_string", file, 'w').content += str;
  }
  file_text_writeln(file: number): void {
    this._textFile("file_text_writeln", file, 'w').content += "\n";
  }
  file_text_close(file: number): void {
    const f = this._need(this._textFiles, "textFiles", file);
    if (f.mode === 'w') {
      this._writeFile(f.path, new TextEncoder().encode(f.content));
    }
    this._textFiles.delete(file);
  }
  file_exists(path: string): boolean {
    return this._readFile(path) !== null;
  }

  // ---- DS extras ----
  ds_grid_value_exists(grid: number, x1: number, y1: number, x2: number, y2: number, val: any): boolean {
    const g = this._grid(grid);
    this._checkGridRegion("ds_grid_value_exists", grid, g, x1, y1, x2, y2);
    for (let y = y1; y <= y2; y++) for (let x = x1; x <= x2; x++) if (g.data[y * g.w + x] === val) return true;
    return false;
  }
  ds_grid_value_x(grid: number, x1: number, y1: number, x2: number, y2: number, val: any): number {
    const g = this._grid(grid);
    this._checkGridRegion("ds_grid_value_x", grid, g, x1, y1, x2, y2);
    for (let y = y1; y <= y2; y++) for (let x = x1; x <= x2; x++) if (g.data[y * g.w + x] === val) return x;
    return -1;
  }
  ds_grid_value_y(grid: number, x1: number, y1: number, x2: number, y2: number, val: any): number {
    const g = this._grid(grid);
    this._checkGridRegion("ds_grid_value_y", grid, g, x1, y1, x2, y2);
    for (let y = y1; y <= y2; y++) for (let x = x1; x <= x2; x++) if (g.data[y * g.w + x] === val) return y;
    return -1;
  }
  ds_list_copy(dst: number, src: number): void {
    const s = this._list(src);
    this._list(dst);
    this._dsLists.set(dst, [...s]);
  }
  ds_list_empty(list: number): boolean { return this._list(list).length === 0; }
  ds_list_replace(list: number, index: number, val: any): void {
    this._list(list)[index] = val;
  }
  // ---- File extras ----
  file_text_open_read(path: string): number {
    const _fileBytes = this._readFile(path);
    if (!_fileBytes) return -1;
    const id = this._nextTextFileId++;
    this._textFiles.set(id, { path, content: new TextDecoder().decode(_fileBytes), pos: 0, mode: 'r' });
    return id;
  }
  file_text_eof(file: number): boolean {
    const f = this._need(this._textFiles, "textFiles", file); return f.pos >= f.content.length;
  }
  file_delete(path: string): boolean {
    // Only the save area is writable: a file that exists only in the bundle cannot be deleted.
    const key = this._fileKey(path);
    const existed = fetchPersistence(this._persistence, key) !== null;
    removePersistence(this._persistence, key);
    return existed;
  }

  // ---- Buffer extras ----
  buffer_base64_decode(str: string): number {
    const binary = atob(str);
    const data = new Uint8Array(binary.length);
    for (let i = 0; i < binary.length; i++) data[i] = binary.charCodeAt(i);
    const id = this._nextBufferId++;
    this._buffers.set(id, { data, pos: 0, kind: 0, align: 1 });
    return id;
  }
  buffer_base64_encode(bufId: number, offset: number, size: number): string {
    const buf = this._buffer(bufId);
    const slice = buf.data.subarray(offset, offset + size);
    let binary = "";
    for (const byte of slice) binary += String.fromCharCode(byte);
    return btoa(binary);
  }
  buffer_load(filename: string): number {
    const data = this._readFile(filename);
    if (!data) return -1;
    const id = this._nextBufferId++;
    this._buffers.set(id, { data: data.slice(), pos: 0, kind: 1, align: 1 });
    return id;
  }
  buffer_save(buf: number, filename: string): void {
    const b = this._buffer(buf);
    this._writeFile(filename, b.data.slice());
  }
  // ---- String extras ----
  string_byte_length(str: string): number { return new TextEncoder().encode(str).length; }

  // ---- Window extras ----
  window_set_caption(_caption: string): void { setWindowTitle(_caption); }
  window_set_fullscreen(enable: boolean): void {
    if (enable) { requestFullscreen(); }
    else { exitFullscreen(); }
  }

  // ---- More file/buffer API ----
  file_text_open_write(path: string): number {
    const id = this._nextTextFileId++;
    this._textFiles.set(id, { path, content: "", pos: 0, mode: 'w' });
    return id;
  }
  file_text_open_append(path: string): number {
    const _existingBytes = this._readFile(path);
    const existing = _existingBytes ? new TextDecoder().decode(_existingBytes) : "";
    const id = this._nextTextFileId++;
    this._textFiles.set(id, { path, content: existing, pos: existing.length, mode: 'w' });
    return id;
  }
  // ---- Array helpers ----
  array_length_2d(arr: any, n: number): number {
    if (!Array.isArray(arr)) return 0;
    const row = arr[n];
    return Array.isArray(row) ? row.length : 0;
  }

  // ---- Misc missing built-ins ----
  variable_instance_set(instance: any, name: string, value: any): void {
    if (instance instanceof GMLObject && SINGLE_PRECISION_BUILTINS.has(name)) throw new Error(`variable_instance_set: "${name}" is a single precision builtin variable and no float32 rounding is implemented`);
    if (instance != null) instance[name] = value;
  }
  string_repeat(str: string, count: number): string { return str.repeat(count); }

  // ---- Gamepad API ----
  gamepad_get_device_count(): number { return deviceCount(); }
  gamepad_is_connected(device: number): boolean { return deviceConnected(device); }

  // ---- More buffer functions ----
  buffer_get_size(bufId: number): number {
    return this._buffer(bufId).data.length;
  }
  buffer_exists(bufId: number): boolean { return this._buffers.has(bufId); }

  // ---- Clipboard ----
  clipboard_set_text(str: string): void { writeClipboard(str); }

  // ---- DS extras ----
  ds_map_keys_to_array(map: number): any[] { return [...this._map(map).keys()]; }
  ds_map_replace(map: number, key: any, val: any): boolean {
    const m = this._map(map);
    const existed = m.has(key);
    m.set(key, val);
    return existed;
  }
  ds_map_values_to_array(map: number): any[] { return [...this._map(map).values()]; }
  // ---- Texture extras ----
  texture_prefetch(_tex: number | string): void { /* no-op: textures preloaded */ }

  // ---- GC ----
  gc_collect(): void { /* no-op: browser handles GC */ }

  // ---- Dialogs ----
  get_integer(message: string, defaultVal: number): number { const r = prompt(message, String(defaultVal));
    if (r == null) return defaultVal;
    const v = parseInt(r, 10);
    if (Number.isNaN(v)) throw new Error(`get_integer: "${r}" is not an integer`);
    return v;
  }

  // ---- More buffer ----
  buffer_tell(bufId: number): number {
    return this._buffer(bufId).pos;
  }
  buffer_copy(src: number, srcOff: number, size: number, dest: number, destOff: number): void {
    const srcBuf = this._buffer(src);
    const destBuf = this._buffer(dest);
    const slice = srcBuf.data.subarray(srcOff, srcOff + size);
    this._bufferGrow(destBuf, destOff + size);
    if (destOff + size > destBuf.data.length) throw new Error(`buffer_copy: ${size} bytes at ${destOff} do not fit in fixed buffer ${dest}`);
    destBuf.data.set(slice, destOff);
  }

  // ---- Gamepad extras ----
  gamepad_get_description(device: number): string { return deviceDescription(device); }
  gamepad_is_supported(): boolean { return "getGamepads" in navigator; }
  // ---- GC extras ----
  gc_enable(_enable: boolean): void { /* no-op */ }

  // ---- MP grid (A* pathfinding) ----
  mp_grid_create(left: number, top: number, hcells: number, vcells: number, cellw: number, cellh: number): number {
    const id = this._nextMpGridId++;
    this._mpGrids.set(id, { left, top, hcells, vcells, cellw, cellh, blocked: new Uint8Array(hcells * vcells) });
    return id;
  }
  mp_grid_destroy(id: number): void { this._mpGrids.delete(id); }
  mp_grid_add_rectangle(id: number, x1: number, y1: number, x2: number, y2: number): void {
    const g = this._need(this._mpGrids, "mpGrids", id);
    const cx1 = Math.max(0, Math.floor((x1 - g.left) / g.cellw));
    const cy1 = Math.max(0, Math.floor((y1 - g.top) / g.cellh));
    const cx2 = Math.min(g.hcells - 1, Math.floor((x2 - g.left) / g.cellw));
    const cy2 = Math.min(g.vcells - 1, Math.floor((y2 - g.top) / g.cellh));
    for (let cy = cy1; cy <= cy2; cy++) for (let cx = cx1; cx <= cx2; cx++) g.blocked[cy * g.hcells + cx] = 1;
  }
  mp_grid_clear_all(id: number): void { const g = this._need(this._mpGrids, "mpGrids", id); g.blocked.fill(0); }
  mp_grid_clear_rectangle(id: number, x1: number, y1: number, x2: number, y2: number): void {
    const g = this._need(this._mpGrids, "mpGrids", id);
    const cx1 = Math.max(0, Math.floor((x1 - g.left) / g.cellw));
    const cy1 = Math.max(0, Math.floor((y1 - g.top) / g.cellh));
    const cx2 = Math.min(g.hcells - 1, Math.floor((x2 - g.left) / g.cellw));
    const cy2 = Math.min(g.vcells - 1, Math.floor((y2 - g.top) / g.cellh));
    for (let cy = cy1; cy <= cy2; cy++) for (let cx = cx1; cx <= cx2; cx++) g.blocked[cy * g.hcells + cx] = 0;
  }
  mp_grid_path(gridId: number, pathId: number, xstart: number, ystart: number, xgoal: number, ygoal: number, allowDiag: boolean): boolean {
    return this._mpGridAstar(gridId, pathId, xstart, ystart, xgoal, ygoal, allowDiag);
  }
  private _mpGridAstar(gridId: number, pathId: number, xstart: number, ystart: number, xgoal: number, ygoal: number, allowDiag: boolean): boolean {
    const g = this._need(this._mpGrids, "mpGrids", gridId);
    const toCell = (wx: number, wy: number): [number, number] => [
      Math.max(0, Math.min(g.hcells - 1, Math.floor((wx - g.left) / g.cellw))),
      Math.max(0, Math.min(g.vcells - 1, Math.floor((wy - g.top) / g.cellh))),
    ];
    const toWorld = (cx: number, cy: number): [number, number] => [
      g.left + (cx + 0.5) * g.cellw, g.top + (cy + 0.5) * g.cellh,
    ];
    const [sx, sy] = toCell(xstart, ystart);
    const [ex, ey] = toCell(xgoal, ygoal);
    const key = (cx: number, cy: number) => cy * g.hcells + cx;
    const h = (cx: number, cy: number) => allowDiag ? Math.max(Math.abs(cx - ex), Math.abs(cy - ey)) : Math.abs(cx - ex) + Math.abs(cy - ey);
    const gScore = new Map<number, number>();
    const cameFrom = new Map<number, number>();
    const open = new Map<number, number>(); // key → f
    const startKey = key(sx, sy);
    gScore.set(startKey, 0);
    open.set(startKey, h(sx, sy));
    const dirs: [number, number][] = allowDiag
      ? [[-1,-1],[0,-1],[1,-1],[-1,0],[1,0],[-1,1],[0,1],[1,1]]
      : [[0,-1],[-1,0],[1,0],[0,1]];
    const closed = new Set<number>();
    let found = false;
    while (open.size > 0) {
      let bestKey = -1, bestF = Infinity;
      for (const [k, f] of open) { if (f < bestF) { bestF = f; bestKey = k; } }
      open.delete(bestKey);
      closed.add(bestKey);
      const cx = bestKey % g.hcells, cy = Math.floor(bestKey / g.hcells);
      if (cx === ex && cy === ey) { found = true; break; }
      const curG = gScore.get(bestKey)!;
      for (const [dx, dy] of dirs) {
        const nx = cx + dx, ny = cy + dy;
        if (nx < 0 || nx >= g.hcells || ny < 0 || ny >= g.vcells) continue;
        if (g.blocked[ny * g.hcells + nx]) continue;
        const nk = key(nx, ny);
        if (closed.has(nk)) continue;
        const ng = curG + (dx !== 0 && dy !== 0 ? 1.414 : 1);
        if (!gScore.has(nk) || ng < gScore.get(nk)!) {
          gScore.set(nk, ng); cameFrom.set(nk, bestKey);
          open.set(nk, ng + h(nx, ny));
        }
      }
    }
    if (!found) return false;
    // Reconstruct
    const cells: [number, number][] = [];
    let cur = key(ex, ey);
    while (cur !== startKey) {
      cells.push([cur % g.hcells, Math.floor(cur / g.hcells)]);
      cur = cameFrom.get(cur)!;
    }
    cells.push([sx, sy]);
    cells.reverse();
    const points = cells.map(([cx, cy]) => { const [wx, wy] = toWorld(cx, cy); return { x: wx, y: wy }; });
    points[0] = { x: xstart, y: ystart };
    points[points.length - 1] = { x: xgoal, y: ygoal };
    let p = this._paths.get(pathId);
    if (!p) { p = { points: [] }; this._paths.set(pathId, p); }
    p.points = points;
    return true;
  }

  // ---- Path extras ----
  path_add(): number { const id = this._nextPathId++; this._paths.set(id, { points: [] }); return id; }
  path_get_length(pathId: number): number {
    const p = this._need(this._paths, "paths", pathId);
    if (p.points.length < 2) return 0;
    let len = 0;
    for (let i = 1; i < p.points.length; i++) len += Math.hypot(p.points[i]!.x - p.points[i-1]!.x, p.points[i]!.y - p.points[i-1]!.y);
    return len;
  }

  // ---- More async ----
  get_string(message: string, defaultVal: string): string { const r = prompt(message, defaultVal); return r ?? defaultVal; }

  // ---- Instance destruction and queries ----

  instance_destroy(instance: typeof GMLObject | GMLObject | null): void {
    if (instance === null) return;
    if (typeof instance === 'function') {
      for (const obj of this._getInstances(instance as typeof GMLObject).slice()) {
        this._instanceDestroy(obj);
      }
    } else {
      this._instanceDestroy(instance);
    }
  }

  instance_exists(target: typeof GMLObject | GMLObject | number | null): boolean {
    if (target === null || target === -4) return false;
    if (typeof target === 'number') {
      const cls = this.classes[target];
      if (!cls) throw new Error(`instance_exists: unknown object index ${target}`);
      return this._getInstances(cls).length > 0;
    }
    if (typeof target === 'function') {
      return this._getInstances(target as typeof GMLObject).length > 0;
    }
    return this.roomVariables.includes(target as GMLObject);
  }

  // ---- File extras (batch 2) ----
  file_text_readln(file: number): string {
    const f = this._textFile("file_text_readln", file, 'r');
    const nl = f.content.indexOf('\n', f.pos);
    const line = nl === -1 ? f.content.slice(f.pos) : f.content.slice(f.pos, nl);
    f.pos = nl === -1 ? f.content.length : nl + 1;
    return line;
  }

  // ---- Draw extras (batch 3) ----
  draw_set_colour(col: number): void {
    this._draw.config.color = col;
  }

  // ---- OS extras ----
  os_get_region(): string {
    const region = navigator.language.split("-")[1];
    if (region === undefined) throw new Error(`os_get_region: navigator.language "${navigator.language}" has no region subtag`);
    return region.toUpperCase();
  }

  // ---- DS grid extras ----
  ds_grid_resize(grid: number, w: number, h: number): void {
    const g = this._grid(grid);
    if (!Number.isInteger(w) || !Number.isInteger(h) || w < 0 || h < 0) throw new Error(`ds_grid_resize: invalid size ${w}x${h}`);
    const newData = new Array(w * h).fill(0);
    for (let y = 0; y < Math.min(g.h, h); y++)
      for (let x = 0; x < Math.min(g.w, w); x++)
        newData[y * w + x] = g.data[y * g.w + x];
    g.w = w; g.h = h; g.data = newData;
  }
  ds_grid_set_region(grid: number, x1: number, y1: number, x2: number, y2: number, val: any): void {
    const g = this._grid(grid);
    this._checkGridRegion("ds_grid_set_region", grid, g, x1, y1, x2, y2);
    for (let y = y1; y <= y2; y++) for (let x = x1; x <= x2; x++) g.data[y * g.w + x] = val;
  }
  ds_grid_set_grid_region(grid: number, src: number, x1: number, y1: number, x2: number, y2: number, xpos: number, ypos: number): void {
    const g = this._grid(grid);
    const s = this._grid(src);
    this._checkGridRegion("ds_grid_set_grid_region", src, s, x1, y1, x2, y2);
    this._checkGridRegion("ds_grid_set_grid_region", grid, g, xpos, ypos, xpos + (x2 - x1), ypos + (y2 - y1));
    for (let dy = 0; dy <= y2 - y1; dy++)
      for (let dx = 0; dx <= x2 - x1; dx++)
        g.data[(ypos + dy) * g.w + (xpos + dx)] = s.data[(y1 + dy) * s.w + (x1 + dx)];
  }
  ds_grid_add_region(grid: number, x1: number, y1: number, x2: number, y2: number, val: any): void {
    const g = this._grid(grid);
    this._checkGridRegion("ds_grid_add_region", grid, g, x1, y1, x2, y2);
    for (let y = y1; y <= y2; y++) for (let x = x1; x <= x2; x++) g.data[y * g.w + x] = g.data[y * g.w + x] + val;
  }
  ds_grid_multiply_region(grid: number, x1: number, y1: number, x2: number, y2: number, val: any): void {
    const g = this._grid(grid);
    this._checkGridRegion("ds_grid_multiply_region", grid, g, x1, y1, x2, y2);
    for (let y = y1; y <= y2; y++) for (let x = x1; x <= x2; x++) g.data[y * g.w + x] = g.data[y * g.w + x] * val;
  }
  ds_grid_get_max(grid: number, x1: number, y1: number, x2: number, y2: number): number {
    const g = this._grid(grid);
    this._checkGridRegion("ds_grid_get_max", grid, g, x1, y1, x2, y2);
    let max = -Infinity;
    for (let y = y1; y <= y2; y++) for (let x = x1; x <= x2; x++) { const v = g.data[y * g.w + x]; if (v > max) max = v; }
    if (max === -Infinity) throw new Error("ds_grid_get_max: empty region");
    return max;
  }
  ds_grid_get_min(grid: number, x1: number, y1: number, x2: number, y2: number): number {
    const g = this._grid(grid);
    this._checkGridRegion("ds_grid_get_min", grid, g, x1, y1, x2, y2);
    let min = Infinity;
    for (let y = y1; y <= y2; y++) for (let x = x1; x <= x2; x++) { const v = g.data[y * g.w + x]; if (v < min) min = v; }
    if (min === Infinity) throw new Error("ds_grid_get_min: empty region");
    return min;
  }
  ds_grid_get_sum(grid: number, x1: number, y1: number, x2: number, y2: number): number {
    const g = this._grid(grid);
    this._checkGridRegion("ds_grid_get_sum", grid, g, x1, y1, x2, y2);
    let sum = 0;
    for (let y = y1; y <= y2; y++) for (let x = x1; x <= x2; x++) sum += g.data[y * g.w + x];
    return sum;
  }
  ds_grid_copy(grid: number, src: number): void {
    const s = this._grid(src);
    this._dsGrids.set(grid, { w: s.w, h: s.h, data: [...s.data] });
  }

  // ---- Matrix extras ----
  matrix_multiply(m1: any[], m2: any[]): any[] {
    const r: number[] = new Array(16);
    for (let i = 0; i < 4; i++)
      for (let j = 0; j < 4; j++)
        r[i * 4 + j] = m1[i * 4] * m2[j] + m1[i * 4 + 1] * m2[4 + j] + m1[i * 4 + 2] * m2[8 + j] + m1[i * 4 + 3] * m2[12 + j];
    return r;
  }

  matrix_transform_vertex(m: any[], x: number, y: number, z: number): any[] {
    return [
      m[0] * x + m[4] * y + m[8] * z + m[12],
      m[1] * x + m[5] * y + m[9] * z + m[13],
      m[2] * x + m[6] * y + m[10] * z + m[14],
    ];
  }

  // ---- Buffer save/load ext ----
  buffer_save_ext(buf: number, fname: string, offset: number, size: number): void {
    const b = this._buffer(buf);
    const slice = size > 0 ? b.data.slice(offset, offset + size) : b.data.slice(offset);
    this._writeFile(fname, slice);
  }
  buffer_load_ext(buf: number, fname: string, offset: number): void {
    const b = this._buffer(buf);
    const src = this._readFile(fname);
    if (!src) throw new Error(`buffer_load_ext: no saved file "${fname}"`);
    if (offset + src.length > b.data.length) this._bufferGrow(b, offset + src.length);
    b.data.set(src, offset);
  }

  // ---- Display/OS ----
  os_is_network_connected(): boolean { return isNetworkConnected(); }

  // ---- Data structures ----
  ds_map_empty(map: number): boolean { return this._map(map).size === 0; }
  ds_map_copy(dest: number, src: number): void {
    const s = this._map(src);
    const d = this._map(dest);
    d.clear();
    for (const [k, v] of s) d.set(k, v);
  }
  ds_grid_add_grid_region(id: number, src: number, x1: number, y1: number, x2: number, y2: number, xpos: number, ypos: number): void {
    const g = this._grid(id);
    const s = this._grid(src);
    this._checkGridRegion("ds_grid_add_grid_region", src, s, x1, y1, x2, y2);
    this._checkGridRegion("ds_grid_add_grid_region", id, g, xpos, ypos, xpos + (x2 - x1), ypos + (y2 - y1));
    for (let yy = y1; yy <= y2; yy++) for (let xx = x1; xx <= x2; xx++) {
      const dx = xpos + (xx - x1), dy = ypos + (yy - y1);
      g.data[dy * g.w + dx] = g.data[dy * g.w + dx] + s.data[yy * s.w + xx];
    }
  }
  mp_grid_add_cell(id: number, x: number, y: number): void {
    const g = this._need(this._mpGrids, "mpGrids", id);
    if (x >= 0 && x < g.hcells && y >= 0 && y < g.vcells) g.blocked[y * g.hcells + x] = 1;
  }

  // ---- Date/Time ----
  date_second_span(date1: number, date2: number): number { return (date2 - date1) * 86400; }
  get_timer(): number { return Math.floor(currentTimeMs() * 1000); }

  // ---- Array (GMS2) ----
  array_shift(arr: any[]): any { return arr.shift(); }
  array_unique(arr: any[]): any[] { return [...new Set(arr)]; }

  // ---- Buffer ----
  buffer_resize(buf: number, newSize: number): void {
    const b = this._buffer(buf);
    const nb = new Uint8Array(newSize);
    nb.set(b.data.subarray(0, Math.min(b.data.length, newSize)));
    b.data = nb;
  }

  // ---- Misc ----
  url_open(url: string): void { openUrl(url); }
  window_has_focus(): boolean { return windowHasFocus(); }

}

// ---- Factory function ----

// HANDWRITTEN
export function createGameRuntime(host: GameHost = {}): GameRuntime {
  return new GameRuntime(host);
}
