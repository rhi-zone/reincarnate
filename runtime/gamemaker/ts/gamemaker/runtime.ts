// HANDWRITTEN: This file is a temporary implementation placeholder. All exports
// will be replaced by code generated from IR bodies once implemented. Do not
// add new functionality here — implement it in the appropriate runtime_bodies.rs
// (or equivalent source-engine registration file) instead.

/**
 * GML Runtime — GameRuntime class and game configuration.
 *
 * GMLObject, GMLRoom, and particle types live in their own modules.
 */

import { GraphicsContext } from "../shared/platform";
import type { FrameHandle } from "../shared/platform";
import { currentTimeMs } from "../shared/platform/timing";
import { isNetworkConnected, writeClipboard } from "../shared/platform/system";
import { displayWidth, displayHeight, openUrl, closeWindow, requestFullscreen, exitFullscreen, downloadDataUrl, setWindowTitle, windowHasFocus } from "../shared/platform/window";
import { PersistenceState, storePersistence, fetchPersistence, removePersistence } from "../shared/platform/persistence";
import type { RenderRoot } from "../shared/render-root";
import { DrawState } from "./draw";
import { InputState, mouseButton } from "./input";
import { InputState as PlatformInputState, deviceAxis, deviceButtonPressed, deviceConnected, deviceDescription, deviceCount } from "../shared/platform";
import { Colors, HAligns, VAligns, gmlColorToCss } from "./color";
import { StorageState } from "./storage";
import {
  AudioState,
  play as audioPlay, stop as audioStop, stopAll as audioStopAll,
  pause as audioPause, pauseAll as audioPauseAll,
  resume as audioResume, resumeAll as audioResumeAll,
  isPlaying as audioIsPlaying, isPaused as audioIsPaused,
  setVoiceGain as audioSetGain, getVoiceGain as audioGetGain,
  setVoicePitch as audioSetPitch, getVoicePitch as audioGetPitch,
  setMasterGain as audioSetMasterGain,
  getPosition as audioGetPosition, setPosition as audioSetPosition,
  bufferDuration as audioBufferDuration,
  setNodeParam as audioSetNodeParam,
} from "../shared/platform/audio";
import { MathState, XorGen } from "./math";
import { noop } from "./constants";
import { GMLObject, __baseproto } from "./object";
import { createInstanceAPI } from "./instance";
import { GMLRoom } from "./room";
import {
  type PartTypeConfig, type PartSystem,
  defaultPartType, randf, hsv2rgb, bufferTypeSize,
  _UINT32_MAX, _UINT32_OFFSET,
} from "./particles";

// Re-exports for class_preamble
// HANDWRITTEN
export { GMLObject } from "./object";
// HANDWRITTEN
export { Colors, HAligns, VAligns };
// HANDWRITTEN
export { ACTIVE } from "./constants";

// ---- GameRuntime ----

// HANDWRITTEN
export class GameRuntime {
  // Sub-state containers
  _draw = new DrawState();
  _input = new InputState();
  _platformInput = new PlatformInputState();
  _storage = new StorageState();
  _audio = new AudioState();
  _math = new MathState();
  _persistence = new PersistenceState();
  _gfx = new GraphicsContext();
  _root?: RenderRoot;

  // Surface state
  _surfaces = new Map<number, OffscreenCanvas>();
  _surfaceCtxStack: (CanvasRenderingContext2D | OffscreenCanvasRenderingContext2D)[] = [];
  _surfaceIdStack: number[] = [];
  _nextSurfaceId = 1;

  // Buffer state: each entry is { data, pos, kind, align }
  _buffers = new Map<number, { data: Uint8Array; pos: number; kind: number; align: number }>();
  _nextBufferId = 1;

  // Current "self" instance for alarm_set / event_user dispatch
  _self: GMLObject | null = null;

  // Deactivated instances (skipped in game loop until reactivated)
  _deactivatedInstances = new Set<GMLObject>();

  // Draw primitive accumulator
  _primKind = 0;
  _primVerts: { x: number; y: number }[] = [];

  // Per-sprite speed overrides (sprite_set_speed); default is room_speed
  _spriteSpeedOverrides = new Map<number, number>();

  // Video element for video_open/draw
  private _video: HTMLVideoElement | null = null;

  // Shader state (WebGL2 post-process)
  // Uniform handle: encode (shaderIndex << 16 | uniformSlot) → uniform name

  // Vertex format state (WebGL2)
  private _vfmtBuilding: Array<{ kind: string; size: number }> = [];
  private _vertexFmts = new Map<number, { attrs: Array<{ kind: string; size: number }>; stride: number }>();
  private _nextVFmtId = 1;

  // Vertex buffer state
  private _vbufs = new Map<number, { floats: number[]; count: number; fmt: number; recording: boolean }>();
  private _nextVbufId = 1;
  private _vbufCurrent = -1;

  // Layer background sprite assignments (layer_background_set_sprite)
  _layerBackgroundSprites = new Map<number, number>();

  // Particle system state
  _partSystems = new Map<number, PartSystem>();
  private _partTypes = new Map<number, PartTypeConfig>();
  private _nextPartId = 1;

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

  // Runtime state
  _drawHandle: FrameHandle | number = 0;
  _isStepping = false;
  _pendingStep: GMLObject[] = [];
  _drawguiUsed = false;
  room = 0;
  fps_real = 1;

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
   * GML built-in global `view_camera` — array of camera IDs per viewport (0..7).
   * The runtime uses identity camera handles (`view_get_camera(v) === v`), so the
   * array is `[0, 1, ..., 7]`.
   */
  view_camera: number[] = [0, 1, 2, 3, 4, 5, 6, 7];

  /**
   * GML built-in global `async_load` — holds a DS Map handle during asynchronous
   * events and an invalid handle (-1) at all other times.
   */
  async_load = -1;
  roomVariables: GMLObject[] = [];
  classes: (typeof GMLObject)[] = [];
  _roomInstances: GMLRoom[] = [];
  _instancesByClass = new Map<Function, GMLObject[]>();

  // Global variable object — GML's `global` is an object instance (id=-5) that holds
  // global variables. Typed as GMLObject so it can be used in instance contexts
  // (with(global), instance_destroy(global), place_meeting(..., global), etc.).
  global: GMLObject = Object.assign(new GMLObject(), { _rt: this, score: 0, health: 0, lives: 0 });

  private _instanceAPI: ReturnType<typeof createInstanceAPI>;

  constructor() {
    this._instanceAPI = createInstanceAPI(this);
  }

  // ---- Draw config setters ----

  draw_set_font(font: number): void { this._draw.config.font = font; }
  draw_set_halign(halign: number): void { this._draw.config.halign = halign; }
  draw_set_valign(valign: number): void { this._draw.config.valign = valign; }
  draw_set_alpha(alpha: number): void { this._draw.alpha = alpha; }
  draw_get_alpha(): number { return this._draw.alpha; }
  draw_get_colour(): number { return this._draw.config.color; }

  // ---- Sprite drawing ----

  drawSprite(
    spriteIndex: number, imageIndex: number, x: number, y: number,
    opts?: { image_alpha?: number; image_xscale?: number; image_yscale?: number },
  ): void { throw new Error("gamemaker runtime: drawSprite requires the sprite/texture/font/room data that the frontend no longer emits"); }

  draw_sprite(spriteIndex: number, imageIndex: number, x: number, y: number): void {
    this.drawSprite(spriteIndex, imageIndex, x, y);
  }

  draw_self(): void {
    const self = this._self;
    if (!self) throw new Error("draw_self: no current instance");
    if (self.sprite_index < 0 || !self.visible) return;
    this.drawSprite(self.sprite_index, Math.floor(self.image_index), self.x, self.y, self);
  }

  sprite_get_width(spriteIndex: number): number { throw new Error("gamemaker runtime: sprite_get_width requires the sprite/texture/font/room data that the frontend no longer emits"); }

  sprite_get_height(spriteIndex: number): number { throw new Error("gamemaker runtime: sprite_get_height requires the sprite/texture/font/room data that the frontend no longer emits"); }

  // ---- Text drawing ----

  draw_text(x: number, y: number, text: string): void { throw new Error("gamemaker runtime: draw_text requires the sprite/texture/font/room data that the frontend no longer emits"); }

  draw_text_ext(x: number, y: number, text: string, sep: number, w: number): void {
    const old = this._draw.config.ext;
    this._draw.config.ext = { sep, w };
    this.draw_text(x, y, text);
    this._draw.config.ext = old;
  }

  draw_text_transformed(
    x: number, y: number, text: string,
    xscale: number, yscale: number, angle: number,
  ): void {
    const ctx = this._gfx.ctx;
    ctx.save();
    ctx.translate(x, y);
    ctx.scale(xscale, yscale);
    if (angle !== 0) ctx.rotate(-angle * Math.PI / 180);
    this.draw_text(0, 0, text);
    ctx.restore();
  }

  draw_text_ext_transformed(
    x: number, y: number, text: string, sep: number, w: number,
    xscale: number, yscale: number, angle: number,
  ): void {
    const ctx = this._gfx.ctx;
    const oldExt = this._draw.config.ext;
    this._draw.config.ext = { sep, w };
    ctx.save();
    ctx.translate(x, y);
    ctx.scale(xscale, yscale);
    if (angle !== 0) ctx.rotate(-angle * Math.PI / 180);
    this.draw_text(0, 0, text);
    ctx.restore();
    this._draw.config.ext = oldExt;
  }

  // ---- Rectangle drawing ----

  draw_rectangle(x1: number, y1: number, x2: number, y2: number, outline: boolean): void {
    const ctx = this._gfx.ctx;
    const css = gmlColorToCss(this._draw.config.color);
    if (outline) {
      ctx.strokeStyle = css;
      ctx.strokeRect(x1, y1, x2 - x1 + 1, y2 - y1 + 1);
    } else {
      ctx.fillStyle = css;
      ctx.fillRect(x1, y1, x2 - x1 + 1, y2 - y1 + 1);
    }
  }

  // ---- Input API ----

  mouse_x(): number { return this._input.mouse.x; }
  mouse_y(): number { return this._input.mouse.y; }
  mouse_wheel_up(): boolean { return this._input.mouse.wheelUp; }
  mouse_wheel_down(): boolean { return this._input.mouse.wheelDown; }

  mouse_check_button(button: number): boolean {
    return mouseButton(this._input, button).held;
  }

  mouse_check_button_pressed(button: number): boolean {
    return mouseButton(this._input, button).pressed;
  }

  mouse_check_button_released(button: number): boolean {
    return mouseButton(this._input, button).released;
  }

  keyboard_check(key: number): boolean {
    return this._input.keysDown.has(key);
  }

  keyboard_check_pressed(key: number): boolean {
    return this._input.keysPressed.has(key);
  }

  keyboard_check_released(key: number): boolean {
    return this._input.keysReleased.has(key);
  }

  resetFrameInput(): void {
    for (const b of this._input.mouse.buttons) {
      b.pressed = false;
      b.released = false;
    }
    this._input.mouse.wheelUp = false;
    this._input.mouse.wheelDown = false;
    this._input.keysPressed.clear();
    this._input.keysReleased.clear();
  }

  // ---- Storage API ----

  ini_open(path: string): void {
    this._storage.iniPath = path;
    const _iniBytes = fetchPersistence(this._persistence, "__gml_fs_" + this._storage.gameName + "_" + path);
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
    storePersistence(this._persistence, "__gml_fs_" + this._storage.gameName + "_" + this._storage.iniPath, new TextEncoder().encode(result));
    this._storage.iniPath = "";
    this._storage.iniContents = {};
    return result;
  }

  // ---- Math API ----

  random_set_seed(seed: number): void {
    this._math.prng = new XorGen(seed);
  }

  random(max: number): number {
    return (this._math.prng.next() + _UINT32_OFFSET) * max / _UINT32_MAX;
  }

  random_range(min: number, max: number): number {
    return min + (this._math.prng.next() + _UINT32_OFFSET) * (max - min) / _UINT32_MAX;
  }

  irandom(max: number): number {
    if (max < 0 || !isFinite(max)) return 0;
    const maxp1 = max + 1;
    let res: number;
    do {
      res = Math.floor((this._math.prng.next() + _UINT32_OFFSET) * maxp1 / _UINT32_MAX);
    } while (res > max);
    return res;
  }

  irandom_range(min: number, max: number): number {
    if (max < min || !isFinite(min) || !isFinite(max)) return 0;
    const deltap1 = max - min + 1;
    let res: number;
    do {
      res = min + Math.floor((this._math.prng.next() + _UINT32_OFFSET) * deltap1 / _UINT32_MAX);
    } while (res > max);
    return res;
  }

  choose(...args: any[]): any {
    return args[this.irandom(args.length - 1)];
  }

  // ---- Global variable API ----

  variable_global_exists(key: string): boolean {
    return key in this.global;
  }

  variable_global_get(key: string): any {
    return Reflect.get(this.global, key);
  }

  variable_global_set(key: string, value: any): void {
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

  /** Execute a block for each instance of a given type (or all).
   * Sets _self to the current with-target so alarm_set/event_user work correctly. */
  withInstances<T extends GMLObject>(
    target: (new(...args: any[]) => T) | T | number,
    callback: (inst: T) => void,
  ): void {
    const prevSelf = this._self;
    if (typeof target === 'function') {
      // class constructor — iterate all instances of this class
      for (const inst of this.roomVariables.slice()) {
        if (inst instanceof (target as Function)) {
          this._self = inst; callback(inst as T);
        }
      }
    } else if (target === -1) {
      for (const inst of this.roomVariables.slice()) {
        this._self = inst; callback(inst as T);
      }
    } else if (target === -2) {
      // other — handled by caller
    } else if (target instanceof GMLObject) {
      // specific instance
      this._self = target; callback(target as T);
    }
    this._self = prevSelf;
  }

  /** Return a snapshot of all active instances in the room. Used by inlined `with (all)` loops. */
  getInstances(): GMLObject[] {
    return this._instanceAPI.getInstances();
  }

  /** Return a typed snapshot of all active instances of a given class. Used by inlined `with (ClassName)` loops. */
  getInstancesOf<T extends GMLObject>(clazz: new(...args: unknown[]) => T): T[] {
    return this._instanceAPI.getInstancesOf<T>(clazz);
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

  _instanceCreate<T extends GMLObject>(x: number, y: number, cls: new(...args: any[]) => T, roomStart = false): T {
    const instance = new cls();
    instance._rt = this;
    // Walk prototype chain and push to per-runtime instance tracking
    let c: Function = instance.constructor as Function;
    while (c !== __baseproto) {
      this._getInstances(c).push(instance);
      c = Object.getPrototypeOf(c) as Function;
    }
    instance.xstart = instance.x = x;
    instance.ystart = instance.y = y;
    this.roomVariables.push(instance);
    if (!roomStart) {
      this._self = instance; instance.create(); this._self = null;
    }
    if (!this._drawguiUsed && (instance as unknown as Record<string, unknown>).drawgui !== noop) {
      this._drawguiUsed = true;
    }
    if (this._isStepping) {
      this._pendingStep.push(instance);
    }
    return instance;
  }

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

  _instanceNumber(clazz: typeof GMLObject): number {
    return this._getInstances(clazz).reduce(
      (p: number, c: GMLObject) => p + (c.constructor === clazz ? 1 : 0), 0,
    );
  }

  // ---- Public instance API (called from emitted code) ----

  /** GML `other` — the "other" instance in collision/with events. Set by withInstances. */
  other: any = null;

  instance_create_depth<T extends GMLObject>(x: number, y: number, depth: number, cls: (new() => T) | number): T;
  instance_create_depth(x: number, y: number, depth: number, cls: any): any;
  instance_create_depth(x: number, y: number, depth: number, cls: any): any {
    const resolved = (typeof cls === 'number' ? this.classes[cls] : cls) as new() => GMLObject;
    const inst = this._instanceCreate(x, y, resolved);
    inst.depth = depth;
    return inst;
  }

  instance_create_layer<T extends GMLObject>(x: number, y: number, _layer: any, cls: (new() => T) | number): T;
  instance_create_layer(x: number, y: number, _layer: any, cls: any): any;
  instance_create_layer(x: number, y: number, _layer: any, cls: any): any {
    const resolved = (typeof cls === 'number' ? this.classes[cls] : cls) as new() => GMLObject;
    return this._instanceCreate(x, y, resolved);
  }

  instance_nearest<T extends GMLObject>(x: number, y: number, cls: new() => T): T | null {
    const instances = this._getInstances(cls);
    if (instances.length === 0) return null;
    let nearest = instances[0]!;
    let minDist = Math.hypot(nearest.x - x, nearest.y - y);
    for (let i = 1; i < instances.length; i++) {
      const inst = instances[i]!;
      const d = Math.hypot(inst.x - x, inst.y - y);
      if (d < minDist) { minDist = d; nearest = inst; }
    }
    return nearest as T;
  }

  object_is_ancestor(cls: typeof GMLObject, parent: typeof GMLObject): boolean {
    let proto = Object.getPrototypeOf(cls);
    while (proto && proto !== __baseproto) {
      if (proto === parent) return true;
      proto = Object.getPrototypeOf(proto);
    }
    return false;
  }

  layer_get_id(name: string): number {
    // Layers are not parsed from the data file; return a stable integer handle derived from the name.
    // Games that only use the returned value as an opaque handle (e.g. layer_background_get_id) will work correctly.
    let h = 0x811c9dc5;
    for (let i = 0; i < name.length; i++) {
      h ^= name.charCodeAt(i);
      h = (h * 0x01000193) >>> 0;
    }
    // Keep in positive range (GML uses positive layer IDs)
    return (h & 0x7fffffff) || 1;
  }

  // ---- Sprite API extensions ----

  sprite_get_xoffset(spr: number): number { throw new Error("gamemaker runtime: sprite_get_xoffset requires the sprite/texture/font/room data that the frontend no longer emits"); }
  sprite_get_yoffset(spr: number): number { throw new Error("gamemaker runtime: sprite_get_yoffset requires the sprite/texture/font/room data that the frontend no longer emits"); }
  sprite_get_number(spr: number): number { throw new Error("gamemaker runtime: sprite_get_number requires the sprite/texture/font/room data that the frontend no longer emits"); }
  sprite_get_speed(spr: number): number {
    const speed = this._spriteSpeedOverrides.get(spr);
    if (speed === undefined) throw new Error(`sprite_get_speed: sprite ${spr} has no known speed (sprite data is not emitted)`);
    return speed;
  }
  sprite_get_bbox_left(spr: number): number { throw new Error("gamemaker runtime: sprite_get_bbox_left requires the sprite/texture/font/room data that the frontend no longer emits"); }
  sprite_get_bbox_right(spr: number): number { throw new Error("gamemaker runtime: sprite_get_bbox_right requires the sprite/texture/font/room data that the frontend no longer emits"); }
  sprite_get_bbox_top(spr: number): number { throw new Error("gamemaker runtime: sprite_get_bbox_top requires the sprite/texture/font/room data that the frontend no longer emits"); }
  sprite_get_bbox_bottom(spr: number): number { throw new Error("gamemaker runtime: sprite_get_bbox_bottom requires the sprite/texture/font/room data that the frontend no longer emits"); }

  // ---- Alarm API ----

  alarm_set(alarm: number, steps: number): void {
    if (!this._self) throw new Error("alarm_set: no current instance");
    this._self.alarm[alarm] = steps;
  }
  alarm_get(inst: any, alarm: number): number {
    if (inst == null) throw new Error("alarm_get: no instance");
    // -1 is the GML value of an alarm that is not running.
    return inst.alarm[alarm] ?? -1;
  }

  // ---- Misc pure utility ----

  asset_get_index(name: string): number { throw new Error("gamemaker runtime: asset_get_index requires the sprite/texture/font/room data that the frontend no longer emits"); }

  // ---- Array API (GMS2 style) ----

  array_create(size: number = 0, defaultVal: any = 0): any[] { return new Array(size).fill(defaultVal); }
  array_concat(...arrs: any[]): any[] { return ([] as any[]).concat(...arrs); }
  array_shuffle(arr: any[], _start?: number, _count?: number): any[] {
    for (let i = arr.length - 1; i > 0; i--) {
      const j = Math.floor(Math.random() * (i + 1));
      [arr[i], arr[j]] = [arr[j], arr[i]];
    }
    return arr;
  }
  array_shuffle_ext(arr: any[], _start?: number, _count?: number): any[] { return this.array_shuffle(arr, _start, _count); }

  // ---- Surface API (Canvas 2D offscreen rendering) ----
  // Surfaces are OffscreenCanvas objects. surface_set_target redirects all
  // draw calls by swapping _gfx.ctx; surface_reset_target restores it.

  surface_create(w: number, h: number, _format: number = 0): number {
    const id = this._nextSurfaceId++;
    this._surfaces.set(id, new OffscreenCanvas(Math.max(1, Math.round(w)), Math.max(1, Math.round(h))));
    return id;
  }
  surface_exists(surf: number): boolean { return this._surfaces.has(surf); }
  surface_free(surf: number): void { this._surfaces.delete(surf); }
  surface_set_target(surf: number): void {
    const canvas = this._surface(surf);
    this._surfaceCtxStack.push(this._gfx.ctx);
    this._surfaceIdStack.push(surf);
    this._gfx.ctx = canvas.getContext("2d")!;
  }
  surface_reset_target(): void {
    const prev = this._surfaceCtxStack.pop();
    this._surfaceIdStack.pop();
    if (prev !== undefined) this._gfx.ctx = prev;
  }
  surface_get_width(surf: number): number { return this._surface(surf).width; }
  surface_get_height(surf: number): number { return this._surface(surf).height; }
  surface_getpixel(surf: number, x: number, y: number): number {
    const canvas = this._surface(surf);
    const ctx = canvas.getContext("2d")!;
    const px = ctx.getImageData(Math.round(x), Math.round(y), 1, 1).data;
    return px[0]! | (px[1]! << 8) | (px[2]! << 16);  // GML BGR color
  }
  draw_surface(surf: number, x: number, y: number): void {
    this._gfx.ctx.drawImage(this._surface(surf), x, y);
  }
  draw_surface_ext(surf: number, x: number, y: number, xs: number, ys: number, rot: number, _col: number, alpha: number): void {
    const canvas = this._surface(surf);
    const ctx = this._gfx.ctx;
    ctx.save();
    ctx.translate(x, y);
    if (xs !== 1 || ys !== 1) ctx.scale(xs, ys);
    if (rot !== 0) ctx.rotate(-rot * Math.PI / 180);
    if (alpha !== 1) ctx.globalAlpha = alpha;
    ctx.drawImage(canvas, 0, 0);
    ctx.restore();
  }
  draw_surface_part(surf: number, left: number, top: number, w: number, h: number, x: number, y: number): void {
    this._gfx.ctx.drawImage(this._surface(surf), left, top, w, h, x, y, w, h);
  }

  // ---- Shader API ----
  // Shader programs come from asset data the frontend does not emit, so none of these can work.

  // ---- GPU state API — partial Canvas 2D support ----

  gpu_set_blendmode(mode: number): void {
    // GML bm_normal=0, bm_add=1, bm_subtract=2, bm_max=3, bm_subtract_ext=4
    const ctx = this._gfx.ctx;
    switch (mode) {
      case 1: ctx.globalCompositeOperation = "lighter"; break; // bm_add
      case 0: ctx.globalCompositeOperation = "source-over"; break; // bm_normal
      default: throw new Error(`gpu_set_blendmode: blend mode ${mode} is not implemented`);
    }
  }
  gpu_set_blendmode_ext(src: number, dst: number): void {
    // Canvas 2D globalCompositeOperation covers common cases
    const ctx = this._gfx.ctx;
    if (src === 2 && dst === 1) ctx.globalCompositeOperation = "lighter"; // bm_src_alpha + bm_inv_src_alpha = additive
    else if (src === 5 && dst === 6) ctx.globalCompositeOperation = "source-over"; // normal
    else throw new Error(`gpu_set_blendmode_ext: blend factors ${src}/${dst} are not implemented`);
  }

  // ---- Audio API ----

  audio_play_sound(sound: number, _priority: number, loop: boolean, gain = 1, offset = 0, pitch = 1): number {
    return audioPlay(this._audio, sound, 0, loop, gain, pitch, 0, offset);
  }
  audio_play_sound_at(sound: number, _x: number, _y: number, _z: number, _falloff: number, _min: number, _max: number, _priority: number, loop: boolean): number {
    return audioPlay(this._audio, sound, 0, loop, 1, 1, 0, 0);
  }
  audio_stop_sound(handle: number): void { audioStop(this._audio, handle); }
  audio_stop_all(): void { audioStopAll(this._audio); }
  audio_pause_sound(handle: number): void { audioPause(this._audio, handle); }
  audio_resume_sound(handle: number): void { audioResume(this._audio, handle); }
  audio_pause_all(): void { audioPauseAll(this._audio); }
  audio_resume_all(): void { audioResumeAll(this._audio); }
  audio_is_playing(handle: number): boolean { return audioIsPlaying(this._audio, handle); }
  audio_is_paused(handle: number): boolean { return audioIsPaused(this._audio, handle); }
  audio_sound_gain(handle: number, gain: number, timeMs: number): void { audioSetGain(this._audio, handle, gain, timeMs); }
  audio_sound_get_gain(handle: number): number { return audioGetGain(this._audio, handle); }
  audio_sound_pitch(handle: number, pitch: number): void { audioSetPitch(this._audio, handle, pitch); }
  audio_sound_get_pitch(handle: number): number { return audioGetPitch(this._audio, handle); }
  audio_master_gain(gain: number): void { audioSetMasterGain(this._audio, gain); }
  audio_sound_length(sound: number): number { return audioBufferDuration(this._audio, sound); }
  audio_sound_set_track_position(handle: number, pos: number): void { audioSetPosition(this._audio, handle, pos); }
  audio_sound_get_track_position(handle: number): number { return audioGetPosition(this._audio, handle); }
  audio_group_stop_all(_group: number): void { audioStopAll(this._audio); }
  audio_group_set_gain(_group: number, gain: number, timeMs: number): void { audioSetNodeParam(this._audio, 0, "gain", gain, timeMs); }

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
  audio_play_sound_on(emitter: number, sound: number, loop: boolean, priority: number): number {
    // Emitter-based spatial audio — play without spatial positioning until WebAudio panner is wired up
    void emitter;
    return this.audio_play_sound(sound, priority, loop);
  }

  // ---- Particle API ----

  part_system_create(): number {
    const id = this._nextPartId++;
    this._partSystems.set(id, { particles: [], autoDraw: true, autoUpdate: true, depth: 0, pos: [0, 0], emitters: new Map(), nextEmitId: 1 });
    return id;
  }
  part_system_destroy(sys: number): void { this._partSystems.delete(sys); }
  part_system_exists(sys: number): boolean { return this._partSystems.has(sys); }
  part_system_position(sys: number, x: number, y: number): void { const s = this._need(this._partSystems, "partSystems", sys); s.pos = [x, y]; }
  part_system_draw_order(sys: number, order: boolean): void { const s = this._need(this._partSystems, "partSystems", sys); s.drawOrder = order; }
  part_system_automatic_draw(sys: number, on: boolean): void { const s = this._need(this._partSystems, "partSystems", sys); s.autoDraw = on; }
  part_system_automatic_update(sys: number, on: boolean): void { const s = this._need(this._partSystems, "partSystems", sys); s.autoUpdate = on; }
  part_system_depth(sys: number, depth: number): void { const s = this._need(this._partSystems, "partSystems", sys); s.depth = depth; }
  part_system_drawit(sys: number): void { const s = this._need(this._partSystems, "partSystems", sys); this._partDraw(s); }
  part_system_clear(sys: number): void { const s = this._need(this._partSystems, "partSystems", sys); s.particles = []; }
  part_type_create(): number {
    const id = this._nextPartId++;
    this._partTypes.set(id, defaultPartType());
    return id;
  }
  part_type_destroy(type: number): void { this._partTypes.delete(type); }
  part_type_exists(type: number): boolean { return this._partTypes.has(type); }
  part_type_clear(type: number): void { const t = this._need(this._partTypes, "partTypes", type); Object.assign(t, defaultPartType()); }
  part_type_life(type: number, min: number, max: number): void { const t = this._need(this._partTypes, "partTypes", type); t.life = [min, max]; }
  part_type_direction(type: number, min: number, max: number, inc: number, wiggle: number): void { const t = this._need(this._partTypes, "partTypes", type); t.direction = [min, max, inc, wiggle]; }
  part_type_speed(type: number, min: number, max: number, inc: number, wiggle: number): void { const t = this._need(this._partTypes, "partTypes", type); t.speed = [min, max, inc, wiggle]; }
  part_type_sprite(type: number, spr: number, anim: boolean, stretch: boolean, random: boolean): void { const t = this._need(this._partTypes, "partTypes", type); t.sprite = { spr, anim, stretch, random }; }
  part_type_colour2(type: number, col1: number, col2: number): void { const t = this._need(this._partTypes, "partTypes", type); t.colors = [col1, col2]; }
  part_type_colour3(type: number, col1: number, col2: number, col3: number): void { const t = this._need(this._partTypes, "partTypes", type); t.colors = [col1, col2, col3]; }
  part_type_colour_hsv(type: number, hmin: number, hmax: number, smin: number, smax: number, vmin: number, vmax: number): void {
    const t = this._need(this._partTypes, "partTypes", type);
    // Store ranges; randomized per-particle at spawn time in _spawnParticle.
    t.hsvRange = { h1: hmin, h2: hmax, s1: smin, s2: smax, v1: vmin, v2: vmax };
    t.colors = [];
  }
  part_type_alpha1(type: number, a: number): void { const t = this._need(this._partTypes, "partTypes", type); t.alphas = [a]; }
  part_type_alpha2(type: number, a1: number, a2: number): void { const t = this._need(this._partTypes, "partTypes", type); t.alphas = [a1, a2]; }
  part_type_alpha3(type: number, a1: number, a2: number, a3: number): void { const t = this._need(this._partTypes, "partTypes", type); t.alphas = [a1, a2, a3]; }
  part_type_scale(type: number, xs: number, ys: number): void { const t = this._need(this._partTypes, "partTypes", type); t.scale = [xs, ys]; }
  part_type_size(type: number, min: number, max: number, inc: number, wiggle: number): void { const t = this._need(this._partTypes, "partTypes", type); t.size = [min, max, inc, wiggle]; }
  part_type_size_x(type: number, xmin: number, xmax: number, xinc: number, xwiggle: number): void { const t = this._need(this._partTypes, "partTypes", type); t.sizeX = [xmin, xmax, xinc, xwiggle]; }
  part_type_size_y(type: number, ymin: number, ymax: number, yinc: number, ywiggle: number): void { const t = this._need(this._partTypes, "partTypes", type); t.sizeY = [ymin, ymax, yinc, ywiggle]; }
  part_type_orientation(type: number, min: number, max: number, inc: number, wiggle: number, relative: boolean): void { const t = this._need(this._partTypes, "partTypes", type); t.orientation = [min, max, inc, wiggle, relative]; }
  part_type_shape(type: number, shape: number): void { const t = this._need(this._partTypes, "partTypes", type); t.shape = shape; }
  part_type_gravity(type: number, gx: number, gy: number): void { const t = this._need(this._partTypes, "partTypes", type); t.gravity = [gx, gy]; }
  part_particles_create(sys: number, x: number, y: number, typeId: number, count: number): void {
    const s = this._need(this._partSystems, "partSystems", sys);
    for (let i = 0; i < count; i++) this._spawnParticle(s, x, y, typeId, null);
  }
  part_particles_create_colour(sys: number, x: number, y: number, typeId: number, color: number, count: number): void {
    const s = this._need(this._partSystems, "partSystems", sys);
    for (let i = 0; i < count; i++) this._spawnParticle(s, x, y, typeId, color);
  }
  part_particles_clear(sys: number): void { const s = this._need(this._partSystems, "partSystems", sys); s.particles = []; }
  part_emitter_create(sys: number): number {
    const s = this._need(this._partSystems, "partSystems", sys);
    const id = s.nextEmitId++;
    s.emitters.set(id, { x1: 0, y1: 0, x2: 64, y2: 64, shape: 0, dist: 0 });
    return id;
  }
  part_emitter_destroy(sys: number, emit: number): void { this._need(this._partSystems, "partSystems", sys).emitters.delete(emit); }
  part_emitter_region(sys: number, emit: number, x1: number, y1: number, x2: number, y2: number, shape: number, dist: number): void {
    const e = this._need(this._need(this._partSystems, "partSystems", sys).emitters, "emitters", emit);
    Object.assign(e, { x1, y1, x2, y2, shape, dist });
  }
  part_emitter_burst(sys: number, emit: number, typeId: number, count: number): void {
    const s = this._need(this._partSystems, "partSystems", sys);
    const e = this._need(s.emitters, "emitters", emit);
    for (let i = 0; i < count; i++) {
      const [px, py] = this._emitterPoint(e);
      this._spawnParticle(s, px, py, typeId, null);
    }
  }
  part_emitter_stream(sys: number, emit: number, typeId: number, num: number): void {
    // Called each step (auto-update); we handle it inside _partUpdate instead.
    // Store stream config on the emitter.
    const e = this._need(this._need(this._partSystems, "partSystems", sys).emitters, "emitters", emit);
    e.stream = { typeId, num };
  }

  // ---- Particle internals ----
  private _spawnParticle(s: PartSystem, x: number, y: number, typeId: number, colorOverride: number | null): void {
    const t = this._need(this._partTypes, "partTypes", typeId);
    const life = Math.round(randf(t.life[0], t.life[1])); if (life <= 0) return;
    const spd = randf(t.speed[0], t.speed[1]);
    const dir = randf(t.direction[0], t.direction[1]) * Math.PI / 180;
    const size = randf(t.size[0], t.size[1]);
    const angle = randf(t.orientation[0], t.orientation[1]);
    // Per-spawn HSV randomization: pick a random color within the stored ranges.
    let resolvedColor = colorOverride;
    if (resolvedColor === null && t.hsvRange !== null) {
      const { h1, h2, s1, s2, v1, v2 } = t.hsvRange;
      resolvedColor = hsv2rgb(randf(h1, h2), randf(s1, s2) / 255, randf(v1, v2) / 255);
    }
    s.particles.push({
      x, y, vx: Math.cos(dir) * spd, vy: -Math.sin(dir) * spd,
      life, maxLife: life, typeId, colorOverride: resolvedColor,
      size, angle, sizeInc: t.size[2], angleInc: t.orientation[2],
      speedInc: t.speed[2],
      sizeWiggle: t.size[3], angleWiggle: t.orientation[3], speedWiggle: t.speed[3],
    });
  }
  private _emitterPoint(e: { x1: number; y1: number; x2: number; y2: number; shape: number; dist: number }): [number, number] {
    // shape: 0=rectangle, 1=ellipse, 2=diamond, 3=line
    const cx = (e.x1 + e.x2) / 2, cy = (e.y1 + e.y2) / 2;
    const rw = Math.abs(e.x2 - e.x1) / 2, rh = Math.abs(e.y2 - e.y1) / 2;
    if (e.shape === 1 || e.shape === 2) {
      const angle = Math.random() * Math.PI * 2;
      return [cx + Math.cos(angle) * rw * Math.random(), cy + Math.sin(angle) * rh * Math.random()];
    } else if (e.shape === 3) {
      const t = Math.random();
      return [e.x1 + (e.x2 - e.x1) * t, e.y1 + (e.y2 - e.y1) * t];
    }
    return [randf(e.x1, e.x2), randf(e.y1, e.y2)];
  }
  _partUpdate(s: PartSystem): void {
    // Stream emitters
    for (const [, e] of s.emitters) {
      const st = e.stream;
      if (st && st.num > 0) {
        for (let i = 0; i < st.num; i++) {
          const [px, py] = this._emitterPoint(e);
          this._spawnParticle(s, px, py, st.typeId, null);
        }
      }
    }
    // Update particles
    for (let i = s.particles.length - 1; i >= 0; i--) {
      const p = s.particles[i]!;
      const t = this._need(this._partTypes, "partTypes", p.typeId);
      const [gx, gy] = t.gravity;
      p.vx += gx + randf(-p.speedWiggle, p.speedWiggle);
      p.vy += gy + randf(-p.speedWiggle, p.speedWiggle);
      if (p.speedInc !== 0) { const spd = Math.hypot(p.vx, p.vy); if (spd > 0) { const ns = spd + p.speedInc; p.vx = p.vx / spd * ns; p.vy = p.vy / spd * ns; } }
      p.x += p.vx; p.y += p.vy;
      p.size = Math.max(0, p.size + p.sizeInc + randf(-p.sizeWiggle, p.sizeWiggle));
      p.angle += p.angleInc + randf(-p.angleWiggle, p.angleWiggle);
      p.life--;
      if (p.life <= 0) s.particles.splice(i, 1);
    }
  }
  _partDraw(s: PartSystem): void { throw new Error("gamemaker runtime: _partDraw requires the sprite/texture/font/room data that the frontend no longer emits"); }

  // ---- DS (Data Structure) API — backed by JS Map / Array ----

  private _dsLists = new Map<number, any[]>();
  private _dsMaps = new Map<number, Map<any, any>>();
  private _dsGrids = new Map<number, { w: number; h: number; data: any[] }>();
  private _dsStacks = new Map<number, any[]>();
  private _dsQueues = new Map<number, any[]>();
  private _dsNextId = 1;
  private _cameras = new Map<number, { x: number; y: number; w: number; h: number }>();
  private _nextCamId = 0;
  private _varHashMap = new Map<string, number>();
  private _hashVarMap = new Map<number, string>();
  private _nextVarHash = 1;
  private _gamepadDeadzones = new Map<number, number>();
  // Previous-frame gamepad button state for pressed/released detection
  private _gamepadPrev = new Map<number, boolean[]>();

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
  ds_list_sort(list: number, ascending: boolean): void { this._list(list).sort((a, b) => ascending ? a - b : b - a); }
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
  ds_map_is_map(map: number): boolean { return this._dsMaps.has(map); }
  ds_map_find_first(map: number): any { return this._map(map).keys().next().value; }
  ds_map_find_next(map: number, key: any): any {
    const m = this._map(map);
    let found = false;
    for (const k of m.keys()) { if (found) return k; if (k === key) found = true; }
    return undefined;
  }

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
  private _surface(id: number): OffscreenCanvas {
    const c = this._surfaces.get(id);
    if (c === undefined) throw new Error(`unknown surface id ${id}`);
    return c;
  }
  private _camera(id: number): { x: number; y: number; w: number; h: number } {
    const c = this._cameras.get(id);
    if (c === undefined) throw new Error(`unknown camera id ${id}`);
    return c;
  }
  private _layerBackground(id: number): number {
    const v = this._layerBackgroundSprites.get(id);
    if (v === undefined) throw new Error(`unknown layer background id ${id}`);
    return v;
  }
  private _gamepadPrevButton(fn: string, device: number, button: number): boolean {
    const prev = this._gamepadPrev.get(device)?.[button];
    if (prev === undefined) throw new Error(`${fn}: no previous-frame state for gamepad ${device} button ${button}`);
    return prev;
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
  private _recordingVbuf(fn: string, id: number): { floats: number[]; count: number; fmt: number; recording: boolean } {
    const b = this._need(this._vbufs, "vbufs", id);
    if (!b.recording) throw new Error(`${fn}: vertex buffer ${id} is not recording`);
    return b;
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
  distance_to_object(cls: typeof GMLObject | GMLObject | null): number {
    if (cls === null) return 0;
    if (!this._self) throw new Error("distance_to_object: no current instance");
    const sx = this._self.x, sy = this._self.y;
    if (cls instanceof GMLObject) {
      return Math.hypot(cls.x - sx, cls.y - sy);
    }
    let best = Infinity;
    for (const inst of this.roomVariables) {
      if (inst === this._self) continue;
      if (!(inst instanceof cls)) continue;
      const d = Math.hypot(inst.x - sx, inst.y - sy);
      if (d < best) best = d;
    }
    return best === Infinity ? 0 : best;
  }

  // ---- Collision helpers (AABB) ----
  private _getBBox(obj: GMLObject, ox?: number, oy?: number): { x1: number; y1: number; x2: number; y2: number } { throw new Error("gamemaker runtime: _getBBox requires the sprite/texture/font/room data that the frontend no longer emits"); }
  private _bboxOverlap(a: { x1: number; y1: number; x2: number; y2: number }, b: { x1: number; y1: number; x2: number; y2: number }): boolean {
    return a.x1 <= b.x2 && a.x2 >= b.x1 && a.y1 <= b.y2 && a.y2 >= b.y1;
  }
  private _bboxContainsPoint(b: { x1: number; y1: number; x2: number; y2: number }, x: number, y: number): boolean {
    return x >= b.x1 && x <= b.x2 && y >= b.y1 && y <= b.y2;
  }
  private _bboxOverlapsRect(b: { x1: number; y1: number; x2: number; y2: number }, rx1: number, ry1: number, rx2: number, ry2: number): boolean {
    return b.x1 <= rx2 && b.x2 >= rx1 && b.y1 <= ry2 && b.y2 >= ry1;
  }
  private _bboxOverlapsCircle(b: { x1: number; y1: number; x2: number; y2: number }, cx: number, cy: number, r: number): boolean {
    const nearX = Math.max(b.x1, Math.min(cx, b.x2));
    const nearY = Math.max(b.y1, Math.min(cy, b.y2));
    return Math.hypot(nearX - cx, nearY - cy) <= r;
  }
  private _getCandidates(cls: typeof GMLObject | GMLObject | -3, notme: boolean): GMLObject[] {
    let candidates: GMLObject[];
    if (cls === -3) { // all
      candidates = this.roomVariables;
    } else if (cls instanceof GMLObject) {
      // specific instance passed directly
      candidates = [cls];
    } else if (typeof cls === 'function') {
      candidates = this._getInstances(cls);
    } else {
      throw new Error(`_getCandidates: unsupported instance selector ${String(cls)}`);
    }
    const deact = this._deactivatedInstances;
    return notme && this._self
      ? candidates.filter((o) => o !== this._self && !deact.has(o))
      : candidates.filter((o) => !deact.has(o));
  }

  collision_line(x1: number, y1: number, x2: number, y2: number, cls: typeof GMLObject | GMLObject | -3, prec: boolean, notme: boolean): any {
    if (prec) throw new Error("collision_line: precise (pixel mask) collision is not implemented");
    for (const inst of this._getCandidates(cls, notme)) {
      const bb = this._getBBox(inst);
      // Line-rect intersection: check all 4 edges + point containment
      if (this._bboxContainsPoint(bb, x1, y1) || this._bboxContainsPoint(bb, x2, y2)) return inst;
      // Check if line segment crosses any edge of bbox
      const edges: [number, number, number, number][] = [
        [bb.x1, bb.y1, bb.x2, bb.y1], [bb.x2, bb.y1, bb.x2, bb.y2],
        [bb.x2, bb.y2, bb.x1, bb.y2], [bb.x1, bb.y2, bb.x1, bb.y1],
      ];
      for (const [ex1, ey1, ex2, ey2] of edges) {
        const d1x = x2 - x1, d1y = y2 - y1, d2x = ex2 - ex1, d2y = ey2 - ey1;
        const denom = d1x * d2y - d1y * d2x;
        if (denom === 0) continue;
        const t = ((ex1 - x1) * d2y - (ey1 - y1) * d2x) / denom;
        const u = ((ex1 - x1) * d1y - (ey1 - y1) * d1x) / denom;
        if (t >= 0 && t <= 1 && u >= 0 && u <= 1) return inst;
      }
    }
    return -4;
  }
  collision_rectangle(x1: number, y1: number, x2: number, y2: number, cls: typeof GMLObject | GMLObject | -3, prec: boolean, notme: boolean): any {
    if (prec) throw new Error("collision_rectangle: precise (pixel mask) collision is not implemented");
    for (const inst of this._getCandidates(cls, notme)) {
      const bb = this._getBBox(inst);
      if (this._bboxOverlapsRect(bb, x1, y1, x2, y2)) return inst;
    }
    return -4;
  }
  place_meeting(x: number, y: number, cls: typeof GMLObject | GMLObject | -3): boolean {
    if (!this._self) throw new Error("place_meeting: no current instance");
    const selfBB = this._getBBox(this._self, x, y);
    for (const inst of this._getCandidates(cls, true)) {
      const bb = this._getBBox(inst);
      if (this._bboxOverlap(selfBB, bb)) return true;
    }
    return false;
  }
  instance_place(x: number, y: number, cls: typeof GMLObject | GMLObject | -3): any {
    if (!this._self) throw new Error("instance_place: no current instance");
    const selfBB = this._getBBox(this._self, x, y);
    for (const inst of this._getCandidates(cls, true)) {
      const bb = this._getBBox(inst);
      if (this._bboxOverlap(selfBB, bb)) return inst;
    }
    return -4;
  }
  instance_find<T extends GMLObject>(cls: new() => T, n: number): T | null {
    const instances = this._getInstances(cls);
    return (instances[n] as T) ?? null;
  }

  // ---- Object metadata ----
  object_get_name(cls: typeof GMLObject): string {
    return cls.name;
  }
  object_exists(cls: typeof GMLObject | number): boolean {
    return cls != null && cls !== -1;
  }

  // ---- Camera API ----
  camera_get_view_x(cam: number): number { return this._camera(cam).x; }
  camera_get_view_y(cam: number): number { return this._camera(cam).y; }
  camera_set_view_pos(cam: number, x: number, y: number): void { const c = this._camera(cam); c.x = x; c.y = y; }
  camera_set_view_size(cam: number, w: number, h: number): void { const c = this._camera(cam); c.w = w; c.h = h; }
  camera_get_view_width(cam: number): number { return this._camera(cam).w; }
  camera_get_view_height(cam: number): number { return this._camera(cam).h; }

  // ---- Layer API ----
  // Layers are not parsed from the data file — layer_get_id returns a stable hash-based handle.
  // Background element IDs use a derived handle (layerId | 0x80000000 pattern).
  layer_background_get_id(layer: any): number { return (typeof layer === "number" ? layer : this.layer_get_id(String(layer))) | 0x80000000; }
  layer_background_get_sprite(id: number): number { return this._layerBackground(id); }

  // ---- Window ----
  window_get_width(): number { return window.innerWidth; }
  window_get_height(): number { return window.innerHeight; }
  window_get_fullscreen(): boolean { return !!document.fullscreenElement; }

  // ---- Draw extras ----
  draw_clear_alpha(colour: number, alpha: number): void {
    const r = colour & 0xff;
    const g = (colour >> 8) & 0xff;
    const b = (colour >> 16) & 0xff;
    const ctx = this._gfx.ctx;
    ctx.clearRect(0, 0, ctx.canvas.width, ctx.canvas.height);
    ctx.fillStyle = `rgba(${r},${g},${b},${alpha})`;
    ctx.fillRect(0, 0, ctx.canvas.width, ctx.canvas.height);
  }
  draw_sprite_stretched_ext(spr: number, sub: number, x: number, y: number, w: number, h: number, _col: number, alpha: number): void {
    const ctx = this._gfx.ctx;
    const prev = this._draw.alpha;
    if (alpha !== prev) ctx.globalAlpha = this._draw.alpha = alpha;
    this.draw_sprite_stretched(spr, sub, x, y, w, h);
    if (alpha !== prev) ctx.globalAlpha = this._draw.alpha = prev;
  }
  draw_circle(x: number, y: number, r: number, outline: boolean): void {
    const ctx = this._gfx.ctx;
    const css = gmlColorToCss(this._draw.config.color);
    ctx.beginPath();
    ctx.arc(x, y, r, 0, Math.PI * 2);
    if (outline) { ctx.strokeStyle = css; ctx.stroke(); }
    else { ctx.fillStyle = css; ctx.fill(); }
  }
  draw_primitive_begin(kind: number): void { this._primKind = kind; this._primVerts = []; }
  draw_primitive_begin_texture(kind: number, _tex: number): void { this._primKind = kind; this._primVerts = []; }
  draw_vertex(x: number, y: number): void { this._primVerts.push({ x, y }); }
  draw_primitive_end(): void {
    const verts = this._primVerts;
    if (verts.length === 0) return;
    const ctx = this._gfx.ctx;
    const css = gmlColorToCss(this._draw.config.color);
    // GML primitive kinds: 1=pr_pointlist, 2=pr_linelist, 3=pr_linestrip, 4=pr_trianglelist, 5=pr_trianglestrip, 6=pr_trianglefan
    if (this._primKind === 1) {
      // Point list: draw 1×1 rect at each vertex
      ctx.fillStyle = css;
      for (const v of verts) ctx.fillRect(v.x, v.y, 1, 1);
    } else if (this._primKind === 2) {
      // Line list: pairs of vertices
      ctx.strokeStyle = css;
      ctx.beginPath();
      for (let i = 0; i + 1 < verts.length; i += 2) {
        ctx.moveTo(verts[i]!.x, verts[i]!.y); ctx.lineTo(verts[i + 1]!.x, verts[i + 1]!.y);
      }
      ctx.stroke();
    } else if (this._primKind === 3) {
      // Line strip
      ctx.strokeStyle = css;
      ctx.beginPath();
      ctx.moveTo(verts[0]!.x, verts[0]!.y);
      for (let i = 1; i < verts.length; i++) ctx.lineTo(verts[i]!.x, verts[i]!.y);
      ctx.stroke();
    } else if (this._primKind === 4) {
      // Triangle list
      ctx.fillStyle = css;
      for (let i = 0; i + 2 < verts.length; i += 3) {
        ctx.beginPath();
        ctx.moveTo(verts[i]!.x, verts[i]!.y);
        ctx.lineTo(verts[i + 1]!.x, verts[i + 1]!.y);
        ctx.lineTo(verts[i + 2]!.x, verts[i + 2]!.y);
        ctx.closePath(); ctx.fill();
      }
    } else if (this._primKind === 5) {
      // Triangle strip
      ctx.fillStyle = css;
      for (let i = 0; i + 2 < verts.length; i++) {
        ctx.beginPath();
        const [a, b, c] = i % 2 === 0
          ? [verts[i]!, verts[i + 1]!, verts[i + 2]!]
          : [verts[i + 1]!, verts[i]!, verts[i + 2]!];
        ctx.moveTo(a.x, a.y); ctx.lineTo(b.x, b.y); ctx.lineTo(c.x, c.y);
        ctx.closePath(); ctx.fill();
      }
    } else if (this._primKind === 6) {
      // Triangle fan
      ctx.fillStyle = css;
      const origin = verts[0]!;
      for (let i = 1; i + 1 < verts.length; i++) {
        ctx.beginPath();
        ctx.moveTo(origin.x, origin.y);
        ctx.lineTo(verts[i]!.x, verts[i]!.y);
        ctx.lineTo(verts[i + 1]!.x, verts[i + 1]!.y);
        ctx.closePath(); ctx.fill();
      }
    }
    this._primVerts = [];
  }
  draw_rectangle_colour(x1: number, y1: number, x2: number, y2: number, c1: number, c2: number, c3: number, c4: number, outline: boolean): void {
    const ctx = this._gfx.ctx;
    if (c1 !== c2 || c1 !== c3 || c1 !== c4) throw new Error("draw_rectangle_colour: per-corner colour gradients are not implemented");
    if (outline) {
      ctx.strokeStyle = gmlColorToCss(c1);
      ctx.strokeRect(x1, y1, x2 - x1 + 1, y2 - y1 + 1);
    } else {
      ctx.fillStyle = gmlColorToCss(c1);
      ctx.fillRect(x1, y1, x2 - x1 + 1, y2 - y1 + 1);
    }
  }
  draw_sprite_tiled_ext(spr: number, sub: number, x: number, y: number, xscale: number, yscale: number, _col: number, alpha: number): void {
    const ctx = this._gfx.ctx;
    ctx.save();
    if (alpha !== this._draw.alpha) ctx.globalAlpha = alpha;
    ctx.scale(xscale, yscale);
    this.draw_sprite_tiled(spr, sub, x / xscale, y / yscale);
    ctx.restore();
  }
  draw_ellipse_colour(x1: number, y1: number, x2: number, y2: number, col1: number, col2: number, outline: boolean): void {
    const ctx = this._gfx.ctx;
    const cx = (x1 + x2) / 2, cy = (y1 + y2) / 2;
    const rx = Math.abs(x2 - x1) / 2, ry = Math.abs(y2 - y1) / 2;
    ctx.beginPath();
    ctx.ellipse(cx, cy, rx, ry, 0, 0, Math.PI * 2);
    if (outline) { ctx.strokeStyle = gmlColorToCss(col1); ctx.stroke(); }
    else {
      const g = ctx.createRadialGradient(cx, cy, 0, cx, cy, Math.max(rx, ry));
      g.addColorStop(0, gmlColorToCss(col1)); g.addColorStop(1, gmlColorToCss(col2));
      ctx.fillStyle = g; ctx.fill();
    }
  }
  draw_get_halign(): number { return this._draw.config.halign; }
  draw_get_valign(): number { return this._draw.config.valign; }

  // ---- Other-instance field setter (used by setOther rewrite) ----
  setOtherField(other: any, field: string, value: any): void {
    if (other != null) other[field] = value;
  }

  // ---- Instance activation/deactivation ----
  instance_activate_object(cls: typeof GMLObject): void {
    for (const inst of this._deactivatedInstances) {
      if (inst instanceof cls) this._deactivatedInstances.delete(inst);
    }
  }
  instance_deactivate_object(cls: typeof GMLObject, notme: boolean = false): void {
    for (const inst of this.roomVariables) {
      if (notme && inst === this._self) continue;
      if (inst instanceof cls) this._deactivatedInstances.add(inst);
    }
  }
  instance_deactivate_region(x1: number, y1: number, x2: number, y2: number, inside: boolean, notme: boolean = false): void {
    for (const inst of this.roomVariables) {
      if (notme && inst === this._self) continue;
      const inRegion = inst.x >= x1 && inst.x <= x2 && inst.y >= y1 && inst.y <= y2;
      if (inRegion === inside) this._deactivatedInstances.add(inst);
    }
  }

  // ---- Variable instance helpers ----
  variable_instance_get(inst: any, name: string): any {
    if (inst == null) throw new Error(`variable_instance_get: cannot read "${name}" from ${inst}`);
    return inst[name];
  }
  variable_instance_exists(inst: any, name: string): boolean { return inst != null && name in Object(inst); }

  // ---- Surface API (stubs — requires WebGL offscreen rendering) ----
  surface_resize(surf: number, w: number, h: number): void {
    const canvas = this._surface(surf);
    const newCanvas = new OffscreenCanvas(Math.max(1, Math.round(w)), Math.max(1, Math.round(h)));
    newCanvas.getContext("2d")!.drawImage(canvas, 0, 0);
    this._surfaces.set(surf, newCanvas);
    // Update active ctx if this surface is on top of the stack
    if (this._surfaceIdStack[this._surfaceIdStack.length - 1] === surf) {
      this._gfx.ctx = newCanvas.getContext("2d")!;
    }
  }
  surface_get_target(): number {
    return this._surfaceIdStack[this._surfaceIdStack.length - 1] ?? -1;
  }

  // ---- Misc ----
  show_error(str: string, _abort: boolean): void { throw new Error(`GML show_error: ${str}`); }
  show_debug_message(msg: any): void { console.log(msg); }
  event_user(n: number): void {
    if (!this._self) throw new Error("event_user: no current instance");
    const method = (this._self as unknown as Record<string, unknown>)["user" + n];
    if (method && method !== noop) { const prev = this._self; (method as () => void).call(prev); this._self = prev; }
  }

  // ---- ds_exists ----
  ds_exists(id: number, type: number): boolean {
    switch (type) {
      case 1: return this._dsLists.has(id);
      case 2: return this._dsMaps.has(id);
      case 3: return this._dsGrids.has(id);
      case 5: return this._dsStacks.has(id);
      case 6: return this._dsQueues.has(id);
      default: return false;
    }
  }

  // ---- Buffer API ----
  // GML buffer kind constants: 0=fixed, 1=grow, 2=wrap, 3=fast(grow), 4=vbuffer
  // GML buffer type constants: 1=u8,2=s8,3=u16,4=s16,5=u32,6=s32,7=f32,8=f64,13=bool,14=string,15=text,16=u64

  buffer_create(size: number, kind: number, alignment: number): number {
    const id = this._nextBufferId++;
    this._buffers.set(id, {
      data: new Uint8Array(Math.max(size, 1)),
      pos: 0,
      kind,
      align: Math.max(1, alignment),
    });
    return id;
  }

  _bufferAlignPos(buf: { pos: number; align: number }, typeSize: number): void {
    const align = Math.min(buf.align, typeSize);
    if (align > 1) {
      const rem = buf.pos % align;
      if (rem !== 0) buf.pos += align - rem;
    }
  }

  _bufferGrow(buf: { data: Uint8Array; pos: number; kind: number }, needed: number): void {
    if (buf.kind === 0 || buf.kind === 4) return;  // fixed/vbuffer: no grow
    if (buf.data.length >= needed) return;
    let newSize = Math.max(buf.data.length * 2, needed);
    const newData = new Uint8Array(newSize);
    newData.set(buf.data);
    buf.data = newData;
  }

  buffer_write(bufId: number, type: number, value: any): void {
    const buf = this._buffer(bufId);
    if (type === 14 || type === 15) {  // string types
      if (value == null) throw new Error(`buffer_write: cannot write ${value} as a string`);
      const encoded = new TextEncoder().encode(String(value));
      const needed = buf.pos + encoded.length + (type === 14 ? 1 : 0);
      this._bufferGrow(buf, needed);
      if (needed > buf.data.length) throw new Error(`buffer_write: string of ${encoded.length} bytes does not fit in fixed buffer ${bufId}`);
      buf.data.set(encoded, buf.pos);
      buf.pos += encoded.length;
      if (type === 14) buf.data[buf.pos++] = 0;
      return;
    }
    const sz = bufferTypeSize(type);
    if (sz === 0) throw new Error(`buffer_write: unknown buffer type ${type}`);
    this._bufferAlignPos(buf, sz);
    this._bufferGrow(buf, buf.pos + sz);
    if (buf.pos + sz > buf.data.length) throw new Error(`buffer_write: fixed buffer ${bufId} is full`);
    const view = new DataView(buf.data.buffer, buf.data.byteOffset, buf.data.byteLength);
    switch (type) {
      case 1:  view.setUint8(buf.pos, (value as number) & 0xFF); break;
      case 2:  view.setInt8(buf.pos, value as number); break;
      case 3:  view.setUint16(buf.pos, (value as number) & 0xFFFF, true); break;
      case 4:  view.setInt16(buf.pos, value as number, true); break;
      case 5:  view.setUint32(buf.pos, (value as number) >>> 0, true); break;
      case 6:  view.setInt32(buf.pos, (value as number) | 0, true); break;
      case 7:  view.setFloat32(buf.pos, value as number, true); break;
      case 8:  view.setFloat64(buf.pos, value as number, true); break;
      case 13: view.setUint8(buf.pos, value ? 1 : 0); break;
      case 16: view.setBigUint64(buf.pos, BigInt(Math.trunc(value as number)), true); break;
    }
    buf.pos += sz;
    // buffer_wrap (kind=2): wrap position circularly so the buffer acts as a ring.
    if (buf.kind === 2 && buf.data.length > 0) buf.pos = buf.pos % buf.data.length;
  }

  buffer_read(bufId: number, type: number): any {
    const buf = this._buffer(bufId);
    if (typeof type !== 'number') throw new Error(`buffer_read: type must be a number, got ${typeof type}`);
    if (type === 14) {  // buffer_string: read until null terminator
      let end = buf.pos;
      while (end < buf.data.length && buf.data[end] !== 0) end++;
      const str = new TextDecoder().decode(buf.data.subarray(buf.pos, end));
      buf.pos = Math.min(end + 1, buf.data.length);
      return str;
    }
    if (type === 15) {  // buffer_text: read remaining bytes
      const str = new TextDecoder().decode(buf.data.subarray(buf.pos));
      buf.pos = buf.data.length;
      return str;
    }
    const sz = bufferTypeSize(type);
    if (sz === 0) throw new Error(`buffer_read: unknown buffer type ${type}`);
    this._bufferAlignPos(buf, sz);
    if (buf.pos + sz > buf.data.length) throw new Error(`buffer_read: read past end of buffer ${bufId}`);
    const view = new DataView(buf.data.buffer, buf.data.byteOffset, buf.data.byteLength);
    let result: any;
    switch (type) {
      case 1:  result = view.getUint8(buf.pos); break;
      case 2:  result = view.getInt8(buf.pos); break;
      case 3:  result = view.getUint16(buf.pos, true); break;
      case 4:  result = view.getInt16(buf.pos, true); break;
      case 5:  result = view.getUint32(buf.pos, true); break;
      case 6:  result = view.getInt32(buf.pos, true); break;
      case 7:  result = view.getFloat32(buf.pos, true); break;
      case 8:  result = view.getFloat64(buf.pos, true); break;
      case 13: result = view.getUint8(buf.pos) !== 0; break;
      case 16: result = Number(view.getBigUint64(buf.pos, true)); break;
      default: throw new Error(`buffer_read: unknown buffer type ${type}`);
    }
    buf.pos += sz;
    // buffer_wrap (kind=2): wrap position circularly.
    if (buf.kind === 2 && buf.data.length > 0) buf.pos = buf.pos % buf.data.length;
    return result;
  }

  buffer_delete(bufId: number): void {
    this._buffers.delete(bufId);
  }

  // ---- File API (persistence-backed text file simulation) ----
  private _fileKey(path: string): string { return `gml_file:${path}`; }
  file_text_write_string(file: number, str: string): void {
    this._textFile("file_text_write_string", file, 'w').content += str;
  }
  file_text_writeln(file: number): void {
    this._textFile("file_text_writeln", file, 'w').content += "\n";
  }
  file_text_close(file: number): void {
    const f = this._need(this._textFiles, "textFiles", file);
    if (f.mode === 'w') {
      storePersistence(this._persistence, this._fileKey(f.path), new TextEncoder().encode(f.content));
    }
    this._textFiles.delete(file);
  }
  file_exists(path: string): boolean {
    return fetchPersistence(this._persistence, this._fileKey(path)) !== null;
  }

  // ---- More collision ----
  collision_point(x: number, y: number, cls: typeof GMLObject | GMLObject | -3, prec: boolean, notme: boolean): any {
    if (prec) throw new Error("collision_point: precise (pixel mask) collision is not implemented");
    for (const inst of this._getCandidates(cls, notme)) {
      const bb = this._getBBox(inst);
      if (this._bboxContainsPoint(bb, x, y)) return inst;
    }
    return -4;
  }
  collision_circle(x: number, y: number, r: number, cls: typeof GMLObject | GMLObject | -3,
    prec: boolean, notme: boolean): any {
    if (prec) throw new Error("collision_circle: precise (pixel mask) collision is not implemented");
    for (const inst of this._getCandidates(cls, notme)) {
      const bb = this._getBBox(inst);
      if (this._bboxOverlapsCircle(bb, x, y, r)) return inst;
    }
    return -4;
  }
  collision_ellipse(x1: number, y1: number, x2: number, y2: number, cls: typeof GMLObject | GMLObject | -3, prec: boolean, notme: boolean): any {
    if (prec) throw new Error("collision_ellipse: precise (pixel mask) collision is not implemented");
    const cx = (x1 + x2) / 2, cy = (y1 + y2) / 2;
    const rx = Math.abs(x2 - x1) / 2, ry = Math.abs(y2 - y1) / 2;
    for (const inst of this._getCandidates(cls, notme)) {
      const bb = this._getBBox(inst);
      const nx = Math.max(bb.x1, Math.min(cx, bb.x2));
      const ny = Math.max(bb.y1, Math.min(cy, bb.y2));
      const dx = (nx - cx) / rx, dy = (ny - cy) / ry;
      if (dx * dx + dy * dy <= 1) return inst;
    }
    return -4;
  }
  collision_line_list(x1: number, y1: number, x2: number, y2: number, cls: typeof GMLObject | GMLObject | -3, prec: boolean, notme: boolean, list: number, ordered: number | boolean = 0): number {
    if (prec) throw new Error("collision_line_list: precise (pixel mask) collision is not implemented");
    if (ordered) throw new Error("collision_line_list: ordered results are not implemented");
    let count = 0;
    for (const inst of this._getCandidates(cls, notme)) {
      const bb = this._getBBox(inst);
      let hit = this._bboxContainsPoint(bb, x1, y1) || this._bboxContainsPoint(bb, x2, y2);
      if (!hit) {
        const edges: [number, number, number, number][] = [
          [bb.x1, bb.y1, bb.x2, bb.y1], [bb.x2, bb.y1, bb.x2, bb.y2],
          [bb.x2, bb.y2, bb.x1, bb.y2], [bb.x1, bb.y2, bb.x1, bb.y1],
        ];
        const d1x = x2 - x1, d1y = y2 - y1;
        for (const [ex1, ey1, ex2, ey2] of edges) {
          const d2x = ex2 - ex1, d2y = ey2 - ey1;
          const denom = d1x * d2y - d1y * d2x;
          if (denom === 0) continue;
          const t = ((ex1 - x1) * d2y - (ey1 - y1) * d2x) / denom;
          const u = ((ex1 - x1) * d1y - (ey1 - y1) * d1x) / denom;
          if (t >= 0 && t <= 1 && u >= 0 && u <= 1) { hit = true; break; }
        }
      }
      if (hit) { this.ds_list_add(list, inst); count++; }
    }
    return count;
  }
  collision_rectangle_list(x1: number, y1: number, x2: number, y2: number, cls: typeof GMLObject | GMLObject | -3, prec: boolean, notme: boolean, list: number, ordered: boolean = false): number {
    if (prec) throw new Error("collision_rectangle_list: precise (pixel mask) collision is not implemented");
    if (ordered) throw new Error("collision_rectangle_list: ordered results are not implemented");
    let count = 0;
    for (const inst of this._getCandidates(cls, notme)) {
      const bb = this._getBBox(inst);
      if (this._bboxOverlapsRect(bb, x1, y1, x2, y2)) {
        this.ds_list_add(list, inst); count++;
      }
    }
    return count;
  }
  distance_to_point(x: number, y: number): number {
    if (!this._self) throw new Error("distance_to_point: no current instance");
    return Math.hypot(x - this._self.x, y - this._self.y);
  }

  // ---- More draw ----
  draw_line(x1: number, y1: number, x2: number, y2: number): void {
    const ctx = this._gfx.ctx;
    ctx.strokeStyle = gmlColorToCss(this._draw.config.color);
    ctx.beginPath(); ctx.moveTo(x1, y1); ctx.lineTo(x2, y2); ctx.stroke();
  }
  draw_line_colour(x1: number, y1: number, x2: number, y2: number, col1: number, col2: number): void {
    const ctx = this._gfx.ctx;
    const g = ctx.createLinearGradient(x1, y1, x2, y2);
    g.addColorStop(0, gmlColorToCss(col1)); g.addColorStop(1, gmlColorToCss(col2));
    ctx.strokeStyle = g;
    ctx.beginPath(); ctx.moveTo(x1, y1); ctx.lineTo(x2, y2); ctx.stroke();
  }
  draw_point_colour(x: number, y: number, col: number): void {
    const ctx = this._gfx.ctx;
    ctx.fillStyle = gmlColorToCss(col);
    ctx.fillRect(x, y, 1, 1);
  }
  draw_triangle(x1: number, y1: number, x2: number, y2: number, x3: number, y3: number, outline: boolean): void {
    const ctx = this._gfx.ctx;
    const css = gmlColorToCss(this._draw.config.color);
    ctx.beginPath(); ctx.moveTo(x1, y1); ctx.lineTo(x2, y2); ctx.lineTo(x3, y3); ctx.closePath();
    if (outline) { ctx.strokeStyle = css; ctx.stroke(); }
    else { ctx.fillStyle = css; ctx.fill(); }
  }
  draw_triangle_colour(x1: number, y1: number, x2: number, y2: number, x3: number, y3: number, c1: number, c2: number, c3: number, outline: boolean): void {
    if (c1 !== c2 || c1 !== c3) throw new Error("draw_triangle_colour: per-vertex colour gradients are not implemented");
    const ctx = this._gfx.ctx;
    ctx.beginPath(); ctx.moveTo(x1, y1); ctx.lineTo(x2, y2); ctx.lineTo(x3, y3); ctx.closePath();
    if (outline) {
      ctx.strokeStyle = gmlColorToCss(c1);
      ctx.stroke();
    } else {
      ctx.fillStyle = gmlColorToCss(c1);
      ctx.fill();
    }
  }
  draw_sprite_tiled(spr: number, sub: number, x: number, y: number): void { throw new Error("gamemaker runtime: draw_sprite_tiled requires the sprite/texture/font/room data that the frontend no longer emits"); }
  draw_surface_stretched_ext(surf: number, x: number, y: number, w: number, h: number, _col: number, alpha: number): void {
    const canvas = this._surface(surf);
    const ctx = this._gfx.ctx;
    if (alpha !== 1) { ctx.save(); ctx.globalAlpha = alpha; }
    ctx.drawImage(canvas, x, y, w, h);
    if (alpha !== 1) ctx.restore();
  }
  draw_get_font(): number { return this._draw.config.font; }

  // ---- DS extras ----
  ds_grid_read(grid: number, str: string): void {
    const g = this._grid(grid);
    const obj = JSON.parse(str) as { w: number; h: number; data: any[] };
    if (obj.w !== g.w || obj.h !== g.h) throw new Error(`ds_grid_read: serialized grid is ${obj.w}x${obj.h}, grid ${grid} is ${g.w}x${g.h}`);
    for (let i = 0; i < g.data.length; i++) g.data[i] = obj.data[i];
  }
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
  ds_map_read(map: number, str: string): void {
    const m = this._map(map);
    const obj = JSON.parse(str);
    m.clear();
    for (const [k, v] of Object.entries(obj)) m.set(k, v);
  }
  ds_priority_clear(id: number): void { this._map(id).clear(); }
  ds_priority_delete_max(id: number): void {
    const m = this._map(id);
    if (m.size === 0) return;
    let bestKey: any, bestPri = -Infinity;
    for (const [k, v] of m) { if (v > bestPri) { bestPri = v; bestKey = k; } }
    if (bestKey !== undefined) m.delete(bestKey);
  }

  // ---- File extras ----
  file_text_open_read(path: string): number {
    const _fileBytes = fetchPersistence(this._persistence, this._fileKey(path));
    const content = _fileBytes ? new TextDecoder().decode(_fileBytes) : "";
    const id = this._nextTextFileId++;
    this._textFiles.set(id, { path, content, pos: 0, mode: 'r' });
    return id;
  }
  file_text_read_real(file: number): number {
    const f = this._textFile("file_text_read_real", file, 'r');
    const nl = f.content.indexOf('\n', f.pos);
    const line = nl === -1 ? f.content.slice(f.pos) : f.content.slice(f.pos, nl);
    f.pos = nl === -1 ? f.content.length : nl + 1;
    const v = parseFloat(line);
    if (Number.isNaN(v)) throw new Error(`file_text_read_real: "${line}" is not a number`);
    return v;
  }
  file_text_write_real(file: number, val: number): void {
    this._textFile("file_text_write_real", file, 'w').content += String(val);
  }
  file_text_read_string(file: number): string {
    const f = this._textFile("file_text_read_string", file, 'r');
    const nl = f.content.indexOf('\n', f.pos);
    const line = nl === -1 ? f.content.slice(f.pos) : f.content.slice(f.pos, nl);
    f.pos = nl === -1 ? f.content.length : nl + 1;
    return line;
  }
  file_text_eof(file: number): boolean {
    const f = this._need(this._textFiles, "textFiles", file); return f.pos >= f.content.length;
  }
  file_delete(path: string): boolean {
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
  buffer_load(filename: string, buf: number = -1, offset: number = 0, _size: number = 0): number {
    const data = fetchPersistence(this._persistence, this._fileKey(filename));
    if (!data) return -1;
    if (buf !== -1) {
      const b = this._buffer(buf);
      const end = offset + data.length;
      if (end > b.data.length) this._bufferGrow(b, end);
      b.data.set(data, offset);
      return buf;
    }
    const id = this._nextBufferId++;
    this._buffers.set(id, { data, pos: offset, kind: 1, align: 1 });
    return id;
  }
  buffer_save(buf: number, filename: string): void {
    const b = this._buffer(buf);
    storePersistence(this._persistence, this._fileKey(filename), b.data);
  }
  buffer_load_async(buf: number, path: string, offset: number, size: number): number {
    // Kick off async fetch; fire ds_map async_load event when done.
    // Returns a request handle (reuse nextBufferId counter as a request ID).
    const reqId = this._nextBufferId++;
    fetch(path).then(async (r) => {
      if (!r.ok) throw new Error(`buffer_load_async: fetch of "${path}" failed with status ${r.status}`);
      const data = new Uint8Array(await r.arrayBuffer());
      const slice = size > 0 ? data.slice(offset, offset + size) : data.slice(offset);
      if (buf !== -1) {
        const b = this._buffer(buf);
        if (offset + slice.length > b.data.length) this._bufferGrow(b, offset + slice.length);
        b.data.set(slice, offset);
      }
      // GML fires an Async - Load event; we approximate by setting global.async_load.
      this.global.async_load = reqId;
    });
    return reqId;
  }
  buffer_save_async(bufId: number, path: string, offset: number, size: number): number {
    const b = this._buffer(bufId);
    const reqId = this._nextBufferId++;
    const slice = size > 0 ? b.data.slice(offset, offset + size) : b.data.slice(offset);
    storePersistence(this._persistence, this._fileKey(path), slice);
    // Fire async_load on next tick to match GML semantics.
    setTimeout(() => { this.global.async_load = reqId; }, 0);
    return reqId;
  }
  buffer_set_surface(bufId: number, surf: number, offset: number): void {
    // Copy surface RGBA pixels into buffer at given offset (BGRA → RGBA conversion).
    const canvas = this._surface(surf);
    const buf = this._buffer(bufId);
    const ctx = canvas.getContext("2d")!;
    const px = ctx.getImageData(0, 0, canvas.width, canvas.height).data;
    const needed = offset + px.length;
    this._bufferGrow(buf, needed);
    if (needed <= buf.data.length) {
      for (let i = 0; i < px.length; i += 4) {
        buf.data[offset + i]     = px[i]!;      // R
        buf.data[offset + i + 1] = px[i + 1]!;  // G
        buf.data[offset + i + 2] = px[i + 2]!;  // B
        buf.data[offset + i + 3] = px[i + 3]!;  // A
      }
    }
  }

  // ---- Display extras ----
  display_get_gui_width(): number { return displayWidth(); }
  display_get_gui_height(): number { return displayHeight(); }

  // ---- String extras ----
  string_byte_length(str: string): number { return new TextEncoder().encode(str).length; }

  // ---- Struct extras ----
  variable_get_hash(name: string): number {
    let h = this._varHashMap.get(name);
    if (h === undefined) {
      h = this._nextVarHash++;
      this._varHashMap.set(name, h);
      this._hashVarMap.set(h, name);
    }
    return h;
  }
  struct_get_from_hash(struct: any, hash: number): any {
    const name = this._hashVarMap.get(hash);
    if (name == null) throw new Error(`struct_get_from_hash: unknown variable hash ${hash}`);
    if (struct == null) throw new Error(`struct_get_from_hash: cannot read "${name}" from ${struct}`);
    return struct[name];
  }

  // ---- Surface extras ----
  surface_copy(dest: number, x: number, y: number, src: number): void {
    const srcCanvas = this._surface(src);
    const destCanvas = this._surface(dest);
    destCanvas.getContext("2d")!.drawImage(srcCanvas, x, y);
  }

  // ---- Tags / misc ----
  url_open_ext(url: string, _target: string): void { openUrl(url); }

  // ---- Window extras ----
  window_set_caption(_caption: string): void { setWindowTitle(_caption); }
  window_set_cursor(cursor: number): void {
    const map: Record<number, string> = {
      [-1]: "none", 0: "default", 1: "default", 2: "crosshair", 3: "text",
      4: "nesw-resize", 5: "ns-resize", 6: "nwse-resize", 7: "ew-resize",
      8: "n-resize", 9: "wait", 10: "grab", 11: "no-drop", 12: "col-resize", 13: "row-resize",
    };
    const css = map[cursor];
    if (css === undefined) throw new Error(`window_set_cursor: unknown cursor ${cursor}`);
    this._gfx.canvas.style.cursor = css;
  }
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
    const _existingBytes = fetchPersistence(this._persistence, this._fileKey(path));
    const existing = _existingBytes ? new TextDecoder().decode(_existingBytes) : "";
    const id = this._nextTextFileId++;
    this._textFiles.set(id, { path, content: existing, pos: existing.length, mode: 'w' });
    return id;
  }
  buffer_seek(bufId: number, base: number, offset: number): void {
    const buf = this._buffer(bufId);
    // base: 0=buffer_seek_start, 1=buffer_seek_relative, 2=buffer_seek_end
    switch (base) {
      case 0: buf.pos = offset; break;
      case 1: buf.pos += offset; break;
      case 2: buf.pos = buf.data.length - offset; break;
    }
    buf.pos = Math.max(0, Math.min(buf.pos, buf.data.length));
  }

  // ---- Array helpers ----
  array_length_2d(arr: any, n: number): number {
    if (!Array.isArray(arr)) return 0;
    const row = arr[n];
    return Array.isArray(row) ? row.length : 0;
  }

  // ---- Misc missing built-ins ----
  draw_clear(colour: number): void {
    const r = colour & 0xff;
    const g = (colour >> 8) & 0xff;
    const b = (colour >> 16) & 0xff;
    const ctx = this._gfx.ctx;
    ctx.fillStyle = `rgb(${r},${g},${b})`;
    ctx.fillRect(0, 0, ctx.canvas.width, ctx.canvas.height);
  }
  position_meeting(x: number, y: number, cls: typeof GMLObject | GMLObject | -3): boolean {
    // Checks if the point (x, y) is inside any instance of cls
    for (const inst of this._getCandidates(cls, true)) {
      const bb = this._getBBox(inst);
      if (this._bboxContainsPoint(bb, x, y)) return true;
    }
    return false;
  }
  variable_instance_set(instance: any, name: string, value: any): void {
    if (instance != null) instance[name] = value;
  }
  surface_get_texture(_surf: number): number {
    // Returns a texture handle for use with draw_primitive_begin_texture.
    // In our 2D canvas model, texture primitives are not supported.
    return -1;
  }
  object_get_sprite(cls: typeof GMLObject): number {
    const inst = this._getInstances(cls)[0];
    if (inst === undefined) throw new Error("object_get_sprite: no instance of the object exists to read the sprite from");
    return inst.sprite_index;
  }
  event_perform(type: number, n: number): void {
    // type 10 = user event; type 7 = alarm — dispatch on _self if available
    if (!this._self) throw new Error("event_perform: no current instance");
    if (type === 10) { const m = (this._self as unknown as Record<string, unknown>)["user" + n]; if (m && m !== noop) (m as () => void).call(this._self); }
    else if (type === 7) { const m = (this._self as unknown as Record<string, unknown>)["alarm" + n]; if (m && m !== noop) (m as () => void).call(this._self); }
  }
  string_repeat(str: string, count: number): string { return str.repeat(count); }

  // ---- Gamepad API ----
  gamepad_get_device_count(): number { return deviceCount(this._platformInput); }
  gamepad_axis_value(device: number, axis: number): number {
    const raw = deviceAxis(this._platformInput, device, axis);
    const dz = this._gamepadDeadzones.get(device);
    if (dz === undefined) throw new Error(`gamepad_axis_value: no axis deadzone set for device ${device}`);
    return Math.abs(raw) < dz ? 0 : raw;
  }
  gamepad_button_check_pressed(device: number, button: number): boolean {
    const curr = deviceButtonPressed(this._platformInput, device, button);
    const prev = this._gamepadPrevButton("gamepad_button_check_pressed", device, button);
    return curr && !prev;
  }
  gamepad_button_check_released(device: number, button: number): boolean {
    const curr = deviceButtonPressed(this._platformInput, device, button);
    const prev = this._gamepadPrevButton("gamepad_button_check_released", device, button);
    return !curr && prev;
  }
  gamepad_button_check(device: number, button: number): boolean { return deviceButtonPressed(this._platformInput, device, button); }
  gamepad_is_connected(device: number): boolean { return deviceConnected(this._platformInput, device); }

  // ---- Display ----
  display_get_width(): number { return displayWidth(); }
  display_get_height(): number { return displayHeight(); }

  // ---- JSON ----
  json_stringify(val: any): string {
    const out = JSON.stringify(val);
    if (out === undefined) throw new Error("json_stringify: value is not serializable");
    return out;
  }
  json_parse(str: string): any { return JSON.parse(str); }

  // ---- More draw functions ----
  draw_surface_stretched(surf: number, x: number, y: number, w: number, h: number): void {
    this._gfx.ctx.drawImage(this._surface(surf), x, y, w, h);
  }
  draw_circle_colour(x: number, y: number, r: number, col1: number, col2: number, outline: boolean): void {
    const ctx = this._gfx.ctx;
    ctx.beginPath();
    ctx.arc(x, y, r, 0, Math.PI * 2);
    if (outline) { ctx.strokeStyle = gmlColorToCss(col1); ctx.stroke(); }
    else {
      const g = ctx.createRadialGradient(x, y, 0, x, y, r);
      g.addColorStop(0, gmlColorToCss(col1)); g.addColorStop(1, gmlColorToCss(col2));
      ctx.fillStyle = g; ctx.fill();
    }
  }

  // ---- More buffer functions ----
  buffer_get_size(bufId: number): number {
    return this._buffer(bufId).data.length;
  }
  buffer_exists(bufId: number): boolean { return this._buffers.has(bufId); }

  // ---- More collision ----
  collision_ellipse_list(x1: number, y1: number, x2: number, y2: number, cls: typeof GMLObject | GMLObject | -3, prec: boolean, notme: boolean, list: number, ordered: boolean = false): number {
    if (prec) throw new Error("collision_ellipse_list: precise (pixel mask) collision is not implemented");
    if (ordered) throw new Error("collision_ellipse_list: ordered results are not implemented");
    const cx = (x1 + x2) / 2, cy = (y1 + y2) / 2;
    const rx = Math.abs(x2 - x1) / 2, ry = Math.abs(y2 - y1) / 2;
    let count = 0;
    for (const inst of this._getCandidates(cls, notme)) {
      const bb = this._getBBox(inst);
      const nx = Math.max(bb.x1, Math.min(cx, bb.x2));
      const ny = Math.max(bb.y1, Math.min(cy, bb.y2));
      const dx = (nx - cx) / rx, dy = (ny - cy) / ry;
      if (dx * dx + dy * dy <= 1) { this.ds_list_add(list, inst); count++; }
    }
    return count;
  }

  // ---- Instance change ----
  instance_change(cls: typeof GMLObject, performEvents: boolean): void {
    if (!this._self) throw new Error("instance_change: no current instance");
    const NewClass = cls;
    const old = this._self;
    // Remove old instance and create new one at same position
    const idx = this.roomVariables.indexOf(old);
    const newInst = new NewClass();
    newInst._rt = this;
    newInst.x = old.x; newInst.y = old.y;
    newInst.image_xscale = old.image_xscale; newInst.image_yscale = old.image_yscale;
    // Remove old class tracking
    for (let proto = Object.getPrototypeOf(old).constructor; proto !== Object; proto = Object.getPrototypeOf(proto)) {
      const arr = this._getInstances(proto);
      const i = arr.indexOf(old); if (i !== -1) arr.splice(i, 1);
    }
    if (performEvents) old.destroy?.();
    if (idx !== -1) this.roomVariables[idx] = newInst;
    this._getInstances(NewClass).push(newInst);
    this._self = newInst;
    if (performEvents) newInst.create?.();
  }

  // ---- Misc ----
  room_exists(_room: number): boolean { return _room >= 0 && _room < this._roomInstances.length; }

  // ---- More geometry / collision ----
  collision_circle_list(x: number, y: number, r: number, cls: typeof GMLObject | GMLObject | -3, prec: boolean, notme: boolean, list: number, ordered: boolean = false): number {
    if (prec) throw new Error("collision_circle_list: precise (pixel mask) collision is not implemented");
    if (ordered) throw new Error("collision_circle_list: ordered results are not implemented");
    let count = 0;
    for (const inst of this._getCandidates(cls, notme)) {
      const bb = this._getBBox(inst);
      if (this._bboxOverlapsCircle(bb, x, y, r)) {
        this.ds_list_add(list, inst); count++;
      }
    }
    return count;
  }

  // ---- More draw ----
  draw_roundrect(x1: number, y1: number, x2: number, y2: number, outline: number | boolean = 0): void {
    const ctx = this._gfx.ctx;
    const css = gmlColorToCss(this._draw.config.color);
    const r = Math.round(Math.min(Math.abs(x2 - x1), Math.abs(y2 - y1)) / 6);
    ctx.beginPath();
    ctx.roundRect(Math.min(x1, x2), Math.min(y1, y2), Math.abs(x2 - x1), Math.abs(y2 - y1), r);
    if (outline) { ctx.strokeStyle = css; ctx.stroke(); }
    else { ctx.fillStyle = css; ctx.fill(); }
  }
  draw_roundrect_colour(x1: number, y1: number, x2: number, y2: number, col1: number, _col2: number, outline: number | boolean): void {
    const ctx = this._gfx.ctx;
    const r = Math.round(Math.min(Math.abs(x2 - x1), Math.abs(y2 - y1)) / 6);
    ctx.beginPath();
    ctx.roundRect(Math.min(x1, x2), Math.min(y1, y2), Math.abs(x2 - x1), Math.abs(y2 - y1), r);
    if (outline) { ctx.strokeStyle = gmlColorToCss(col1); ctx.stroke(); }
    else { ctx.fillStyle = gmlColorToCss(col1); ctx.fill(); }
  }
  draw_sprite_stretched(spr: number, sub: number, x: number, y: number, w: number, h: number): void { throw new Error("gamemaker runtime: draw_sprite_stretched requires the sprite/texture/font/room data that the frontend no longer emits"); }
  draw_line_width(x1: number, y1: number, x2: number, y2: number, w: number): void {
    const ctx = this._gfx.ctx;
    ctx.strokeStyle = gmlColorToCss(this._draw.config.color);
    ctx.lineWidth = w;
    ctx.beginPath(); ctx.moveTo(x1, y1); ctx.lineTo(x2, y2); ctx.stroke();
    ctx.lineWidth = 1;
  }
  draw_ellipse(x1: number, y1: number, x2: number, y2: number, outline: boolean): void {
    const ctx = this._gfx.ctx;
    const css = gmlColorToCss(this._draw.config.color);
    const cx = (x1 + x2) / 2, cy = (y1 + y2) / 2;
    const rx = Math.abs(x2 - x1) / 2, ry = Math.abs(y2 - y1) / 2;
    ctx.beginPath(); ctx.ellipse(cx, cy, rx, ry, 0, 0, Math.PI * 2);
    if (outline) { ctx.strokeStyle = css; ctx.stroke(); }
    else { ctx.fillStyle = css; ctx.fill(); }
  }

  // ---- Clipboard ----
  clipboard_set_text(str: string): void { this._clipboardCache = str; writeClipboard(str); }
  clipboard_get_text(): string {
    // Clipboard API is async; return last known value cached by clipboard_set_text.
    // Games that call get_text after set_text in the same frame will get the correct value.
    return this._clipboardCache;
  }
  private _clipboardCache = "";

  // ---- Window extras ----
  window_mouse_get_x(): number { return this.mouse_x(); }
  window_mouse_get_y(): number { return this.mouse_y(); }
  window_get_x(): number { return window.screenX; }
  window_get_y(): number { return window.screenY; }

  // ---- View helpers ----
  view_get_camera(view: number): number { return view; }

  // ---- JSON legacy names ----
  json_encode(val: any): string {
    const out = JSON.stringify(val);
    if (out === undefined) throw new Error("json_encode: value is not serializable");
    return out;
  }
  json_decode(str: string): any { return JSON.parse(str); }

  // ---- Game lifecycle ----

  game_end(): void {
    // Stop the game loop and close the window (if allowed).
    clearTimeout(this._drawHandle);
    this._drawHandle = 0;
    closeWindow();
    // Halt execution: throw a special marker that won't be caught as a game error.
    throw Object.assign(new Error("game_end"), { isGameEnd: true });
  }

  // ---- DS extras ----
  ds_priority_create(): number { const id = this._dsNextId++; this._dsMaps.set(id, new Map()); return id; }
  ds_priority_find_max(id: number): any {
    const m = this._map(id);
    if (m.size === 0) return undefined;
    let best: any, bestPri = -Infinity;
    for (const [k, v] of m) { if (v > bestPri) { bestPri = v; best = k; } }
    return best;
  }
  ds_priority_add(id: number, val: any, pri: number): void { this._map(id).set(val, pri); }
  ds_priority_delete_value(id: number, val: any): void { this._map(id).delete(val); }
  ds_priority_size(id: number): number { return this._map(id).size; }
  ds_priority_empty(id: number): boolean { return this._map(id).size === 0; }
  ds_priority_destroy(id: number): void { this._dsMaps.delete(id); }
  ds_map_write(map: number): string { return JSON.stringify(Object.fromEntries(this._map(map))); }
  ds_map_keys_to_array(map: number): any[] { return [...this._map(map).keys()]; }
  ds_map_replace(map: number, key: any, val: any): boolean {
    const m = this._map(map);
    const existed = m.has(key);
    m.set(key, val);
    return existed;
  }
  ds_map_secure_save(map: number, filename: string): void {
    // "Secure" save in GML just writes an encoded file — use same persistence approach as ds_map_write.
    const m = this._map(map);
    const json = JSON.stringify(Object.fromEntries(m));
    storePersistence(this._persistence, this._fileKey(filename), new TextEncoder().encode(json));
  }
  ds_map_values_to_array(map: number): any[] { return [...this._map(map).values()]; }
  ds_list_read(list: number, str: string): void {
    const l = this._list(list);
    const arr = JSON.parse(str);
    if (!Array.isArray(arr)) throw new Error("ds_list_read: serialized value is not an array");
    l.length = 0;
    l.push(...arr);
  }
  ds_list_write(list: number): string { return JSON.stringify(this._list(list)); }
  ds_grid_write(grid: number): string { const g = this._grid(grid); return JSON.stringify({ w: g.w, h: g.h, data: g.data }); }

  // ---- Instance extras ----
  method_get_self(func: any): any { return func?._self ?? null; }

  // ---- Layer extras ----
  layer_vspeed(_layer: any, _speed?: number): any { if (_speed !== undefined) return; throw new Error("layer_vspeed: not yet implemented"); }
  layer_background_sprite(_bg: number, _spr?: number): any { if (_spr !== undefined) return; throw new Error("layer_background_sprite: not yet implemented"); }
  layer_background_get_index(bg: number): number { return this._layerBackground(bg); }

  // ---- GPU extras ----
  gpu_set_texfilter(enable: boolean): void { this._gfx.ctx.imageSmoothingEnabled = enable; }

  // ---- Texture extras ----
  texture_prefetch(_tex: number | string): void { /* no-op: textures preloaded */ }

  // ---- Vertex format API ----
  vertex_format_begin(): void { this._vfmtBuilding = []; }
  vertex_format_end(): number {
    const id = this._nextVFmtId++;
    const attrs = this._vfmtBuilding.slice();
    const stride = attrs.reduce((s, a) => s + a.size, 0);
    this._vertexFmts.set(id, { attrs, stride });
    this._vfmtBuilding = [];
    return id;
  }
  vertex_format_add_position(): void    { this._vfmtBuilding.push({ kind: 'pos2',     size: 2 }); }
  vertex_format_add_position_3d(): void { this._vfmtBuilding.push({ kind: 'pos3',     size: 3 }); }
  vertex_format_add_normal(): void      { this._vfmtBuilding.push({ kind: 'normal',   size: 3 }); }
  vertex_format_add_texcoord(): void    { this._vfmtBuilding.push({ kind: 'texcoord', size: 2 }); }
  vertex_format_add_colour(): void      { this._vfmtBuilding.push({ kind: 'colour',   size: 4 }); }
  vertex_format_delete(fmt: number): void { this._vertexFmts.delete(fmt); }

  // ---- Vertex buffer API ----
  vertex_create_buffer(): number {
    const id = this._nextVbufId++;
    this._vbufs.set(id, { floats: [], count: 0, fmt: 0, recording: false });
    return id;
  }
  vertex_delete_buffer(buf: number): void {
    const b = this._need(this._vbufs, "vbufs", buf);
    this._vbufs.delete(buf);
  }
  vertex_begin(buf: number, format: number): void {
    const b = this._need(this._vbufs, "vbufs", buf);
    b.floats = []; b.count = 0; b.fmt = format; b.recording = true;
    this._vbufCurrent = buf;
    this._draw._vbufColor = this._draw.config.color;
    this._draw._vbufAlpha = this._draw.alpha;
  }
  vertex_end(buf: number): void {
    const b = this._need(this._vbufs, "vbufs", buf);
    b.recording = false; if (this._vbufCurrent === buf) this._vbufCurrent = -1;
  }
  vertex_freeze(_buf: number): void { /* no-op: WebGL buffers don't need explicit freeze */ }
  vertex_submit(buf: number, prim: number, _tex: number): void {
    const b = this._need(this._vbufs, "vbufs", buf);
    if (b.count === 0) return;
    if (_tex !== -1) throw new Error("vertex_submit: textured vertex buffers are not implemented");
    const fmt = this._vertexFmts.get(b.fmt);
    if (fmt === undefined) throw new Error(`vertex_submit: unknown vertex format ${b.fmt}`);
    for (const attr of fmt.attrs) {
      if (attr.kind !== 'pos2' && attr.kind !== 'pos3') throw new Error(`vertex_submit: vertex attribute "${attr.kind}" is not implemented`);
    }
    this.draw_primitive_begin(prim);
    let fi = 0;
    for (let vi = 0; vi < b.count; vi++) {
      const x = b.floats[fi]!, y = b.floats[fi + 1]!;
      for (const attr of fmt.attrs) fi += attr.size;
      this._primVerts.push({ x, y });
    }
    this.draw_primitive_end();
  }
  vertex_position(buf: number, x: number, y: number, _z: number = 0): void {
    const b = this._recordingVbuf("vertex", buf);
    const fmt = this._vertexFmts.get(b.fmt);
    if (fmt === undefined) throw new Error(`vertex_position: unknown vertex format ${b.fmt}`);
    const posAttr = fmt.attrs.find(a => a.kind === 'pos2' || a.kind === 'pos3');
    if (posAttr?.kind === 'pos3') { b.floats.push(x, y, _z); }
    else { b.floats.push(x, y); }
    b.count++;
  }
  vertex_colour(buf: number, col: number, alpha: number): void {
    const b = this._recordingVbuf("vertex", buf);
    this._draw._vbufColor = col; this._draw._vbufAlpha = alpha;
    // Push RGBA floats for colour attribute.
    const r = ((col >> 16) & 0xFF) / 255;
    const g = ((col >> 8) & 0xFF) / 255;
    const bl = (col & 0xFF) / 255;
    b.floats.push(r, g, bl, alpha);
  }
  vertex_normal(buf: number, nx: number, ny: number, nz: number): void {
    const b = this._recordingVbuf("vertex", buf);
    b.floats.push(nx, ny, nz);
  }
  vertex_texcoord(buf: number, u: number, v: number): void {
    const b = this._recordingVbuf("vertex", buf);
    b.floats.push(u, v);
  }

  // ---- Video API (HTML <video> element) ----
  video_open(path: string, ..._args: any[]): void {
    this.video_close();
    const v = document.createElement("video");
    v.src = path; v.style.display = "none";
    v.autoplay = true; v.preload = "auto";
    document.body.appendChild(v);
    this._video = v;
  }
  video_close(): void {
    if (!this._video) return;
    this._video.pause(); this._video.remove(); this._video = null;
  }
  video_draw(): any[] {
    const v = this._requireVideo("video_draw");
    if (v.readyState < 2) return [0, -1, -1];
    const ctx = this._gfx.ctx;
    ctx.drawImage(v, 0, 0, ctx.canvas.width, ctx.canvas.height);
    return [1, -1, -1]; // [status, surface, chroma_surface]
  }
  video_get_status(): number {
    if (!this._video) return 0; // video_status_none
    if (this._video.ended) return 3; // video_status_finished
    if (this._video.paused) return 2; // video_status_paused
    return 1; // video_status_playing
  }
  private _requireVideo(fn: string): HTMLVideoElement {
    if (!this._video) throw new Error(`${fn}: no video is open`);
    return this._video;
  }
  video_get_duration(): number { return this._requireVideo("video_get_duration").duration; }
  video_seek_to(time: number): void { this._requireVideo("video_seek_to").currentTime = time; }
  video_get_position(): number { return this._requireVideo("video_get_position").currentTime; }
  video_set_volume(vol: number): void { this._requireVideo("video_set_volume").volume = Math.max(0, Math.min(1, vol)); }

  // ---- Camera extras ----
  camera_create_view(x: number, y: number, w: number, h: number, ..._args: any[]): number {
    const id = this._nextCamId++;
    this._cameras.set(id, { x, y, w, h });
    return id;
  }

  // ---- GC ----
  gc_collect(): void { /* no-op: browser handles GC */ }

  // ---- Screen save ----
  screen_save(filename: string): void {
    const fname = filename.replace(/\\/g, "/").split("/").pop() ?? filename;
    downloadDataUrl(this._gfx.canvas.toDataURL("image/png"), fname);
  }

  // ---- Dialogs ----
  get_integer(message: string, defaultVal: number): number { const r = prompt(message, String(defaultVal));
    if (r == null) return defaultVal;
    const v = parseInt(r, 10);
    if (Number.isNaN(v)) throw new Error(`get_integer: "${r}" is not an integer`);
    return v;
  }

  // ---- More buffer ----
  buffer_peek(bufId: number, offset: number, type: number): any {
    const buf = this._buffer(bufId);
    // Read at absolute offset without moving pos
    const savedPos = buf.pos;
    buf.pos = offset;
    const result = this.buffer_read(bufId, type);
    buf.pos = savedPos;
    return result;
  }
  buffer_poke(bufId: number, offset: number, type: number, value: any): void {
    const buf = this._buffer(bufId);
    const savedPos = buf.pos;
    buf.pos = offset;
    this.buffer_write(bufId, type, value);
    buf.pos = savedPos;
  }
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

  // ---- More sprite/font ----
  sprite_prefetch(_spr: number): void { /* no-op */ }
  sprite_set_speed(spr: number, speed: number, _type: number): void {
    this._spriteSpeedOverrides.set(spr, speed);
  }

  // ---- Layer extras ----
  layer_x(_layer: any, _x?: number): any { if (_x !== undefined) return; throw new Error("layer_x: not yet implemented"); }
  layer_y(_layer: any, _y?: number): any { if (_y !== undefined) return; throw new Error("layer_y: not yet implemented"); }

  // ---- More instance ----
  instance_deactivate_all(notme: boolean): void {
    for (const inst of this.roomVariables) {
      if (notme && inst === this._self) continue;
      this._deactivatedInstances.add(inst);
    }
  }
  instance_activate_all(): void {
    this._deactivatedInstances.clear();
  }
  instance_activate_region(x1: number, y1: number, x2: number, y2: number, inside: boolean): void {
    for (const inst of this._deactivatedInstances) {
      const inRegion = inst.x >= x1 && inst.x <= x2 && inst.y >= y1 && inst.y <= y2;
      if (inRegion === inside) this._deactivatedInstances.delete(inst);
    }
  }
  instance_furthest<T extends GMLObject>(x: number, y: number, cls: new() => T): T | null {
    let best: T | null = null, bestDist = -1;
    for (const inst of this.roomVariables) {
      if (!(inst instanceof cls)) continue;
      const d = Math.hypot(inst.x - x, inst.y - y);
      if (d > bestDist) { bestDist = d; best = inst as T; }
    }
    return best;
  }
  instance_position(x: number, y: number, cls: typeof GMLObject | GMLObject | -3): any {
    for (const inst of this._getCandidates(cls, false)) {
      const bb = this._getBBox(inst);
      if (this._bboxContainsPoint(bb, x, y)) return inst;
    }
    return -4;
  }

  // ---- Object extras ----
  object_get_parent(cls: typeof GMLObject): typeof GMLObject | null {
    const parent = Object.getPrototypeOf(cls.prototype)?.constructor;
    if (!parent || parent === GMLObject || parent === Object) return null;
    return parent as typeof GMLObject;
  }

  // ---- GPU extras ----
  gpu_set_blendmode_ext_sepalpha(src: number, dest: number, srcA: number, destA: number): void {
    if (srcA !== src || destA !== dest) throw new Error("gpu_set_blendmode_ext_sepalpha: separate alpha blend factors are not implemented");
    this.gpu_set_blendmode_ext(src, dest);
  }

  // ---- Gamepad extras ----
  gamepad_get_description(device: number): string { return deviceDescription(this._platformInput, device); }
  gamepad_is_supported(): boolean { return "getGamepads" in navigator; }
  gamepad_set_axis_deadzone(device: number, deadzone: number): void { this._gamepadDeadzones.set(device, deadzone); }

  // ---- GC extras ----
  gc_enable(_enable: boolean): void { /* no-op */ }

  // ---- Weak references ----
  weak_ref_create(target: any): any { return target; }
  weak_ref_alive(ref: any): boolean { return ref != null; }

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
  mp_grid_add_instances(id: number, cls: typeof GMLObject | GMLObject | -3, prec: boolean): void {
    if (prec) throw new Error("mp_grid_add_instances: precise (pixel mask) collision is not implemented");
    const g = this._need(this._mpGrids, "mpGrids", id);
    for (const inst of this._getCandidates(cls, false)) {
      const bb = this._getBBox(inst);
      this.mp_grid_add_rectangle(id, bb.x1, bb.y1, bb.x2, bb.y2);
    }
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
  mp_grid_draw(id: number): void {
    const g = this._need(this._mpGrids, "mpGrids", id);
    const ctx = this._gfx.ctx;
    ctx.strokeStyle = "rgba(255,0,0,0.4)";
    for (let cy = 0; cy < g.vcells; cy++) for (let cx = 0; cx < g.hcells; cx++) {
      if (g.blocked[cy * g.hcells + cx]) {
        ctx.fillStyle = "rgba(255,0,0,0.2)";
        ctx.fillRect(g.left + cx * g.cellw, g.top + cy * g.cellh, g.cellw, g.cellh);
      }
    }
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

  // ---- Debug ----
  show_debug_log(_str: string): void { console.debug("GML debug:", _str); }

  // ---- More async ----
  get_string(message: string, defaultVal: string): string { const r = prompt(message, defaultVal); return r ?? defaultVal; }

  // ---- PSN — mapped to browser equivalents ----
  // Trophy state is stored under __psn_trophy_<gameName> (distinct from __gml_fs_ ini saves).
  // Save data backup is a no-op: localStorage is already persistent; no cloud sync needed.
  // Communication restrictions and commerce dialogs have no browser equivalent.

  // ---- Instance position/collision with DS list ----

  instance_place_list(x: number, y: number, cls: typeof GMLObject | GMLObject | -3, list: number, notme: boolean): number {
    if (!this._self) throw new Error("instance_place_list: no current instance");
    const selfBB = this._getBBox(this._self, x, y);
    let count = 0;
    for (const inst of this._getCandidates(cls, notme)) {
      const bb = this._getBBox(inst);
      if (this._bboxOverlap(selfBB, bb)) { this.ds_list_add(list, inst); count++; }
    }
    return count;
  }
  instance_position_list(x: number, y: number, cls: typeof GMLObject | GMLObject | -3, list: number, notme: boolean): number {
    let count = 0;
    for (const inst of this._getCandidates(cls, notme)) {
      const bb = this._getBBox(inst);
      if (this._bboxContainsPoint(bb, x, y)) { this.ds_list_add(list, inst); count++; }
    }
    return count;
  }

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
      // Numeric object index — resolve to class and check for instances.
      const cls = this.classes[target];
      return cls ? this._getInstances(cls).length > 0 : false;
    }
    if (typeof target === 'function') {
      return this._getInstances(target as typeof GMLObject).length > 0;
    }
    return this.roomVariables.includes(target as GMLObject);
  }

  instance_number(cls: typeof GMLObject): number {
    return this._instanceNumber(cls);
  }

  // ---- Room navigation ----

  room_goto(id: number, restart = false): void { throw new Error("gamemaker runtime: room_goto requires the sprite/texture/font/room data that the frontend no longer emits"); }

  room_goto_next(): void { this.room_goto(this.room + 1); }
  room_goto_previous(): void { this.room_goto(this.room - 1); }
  room_restart(): void { this.room_goto(this.room); }
  game_restart(): void { this.room_goto(0, true); }

  // ---- Game startup ----

  async start(): Promise<void> { throw new Error("gamemaker runtime: start requires the sprite/texture/font/room data that the frontend no longer emits"); }

  // ---- Motion built-ins ----
  move_towards_point(x: number, y: number, sp: number): void {
    if (!this._self) throw new Error("move_towards_point: no current instance");
    const self = this._self;
    const dx = x - self.x, dy = y - self.y;
    const dist = Math.sqrt(dx * dx + dy * dy);
    if (dist > 0) {
      self.direction = ((Math.atan2(-dy, dx) * 180) / Math.PI + 360) % 360;
      self.speed = Math.min(sp, dist);
    }
  }
  motion_set(dir: number, speed: number): void {
    if (!this._self) throw new Error("motion_set: no current instance");
    this._self.direction = dir;
    this._self.speed = speed;
  }
  move_snap(_hsnap: number, _vsnap: number): void {
    if (!this._self) throw new Error("move_snap: no current instance");
    this._self.x = Math.round(this._self.x / _hsnap) * _hsnap;
    this._self.y = Math.round(this._self.y / _vsnap) * _vsnap;
  }

  // ---- Date/time ----
  date_current_datetime(): number {
    // GML serial date: days since 1899-12-30
    const now = new Date();
    const epoch = new Date(1899, 11, 30).getTime();
    return (now.getTime() - epoch) / 86400000;
  }

  // ---- Place helpers ----
  place_snapped(_hsnap: number, _vsnap: number): boolean {
    if (!this._self) throw new Error("place_snapped: no current instance");
    return this._self.x % _hsnap === 0 && this._self.y % _vsnap === 0;
  }

  // ---- Keyboard extras ----
  keyboard_check_direct(key: number): boolean {
    return this._input.keysDown.has(key);
  }
  keyboard_clear(key: number): void {
    this._input.keysDown.delete(key);
    this._input.keysPressed.delete(key);
    this._input.keysReleased.delete(key);
  }
  keyboard_key_press(key: number): void {
    this._input.keysDown.add(key);
    this._input.keysPressed.add(key);
  }
  keyboard_key_release(key: number): void {
    this._input.keysDown.delete(key);
    this._input.keysReleased.add(key);
  }

  // ---- File extras (batch 2) ----
  file_text_readln(file: number): string {
    const f = this._textFile("file_text_readln", file, 'r');
    const nl = f.content.indexOf('\n', f.pos);
    const line = nl === -1 ? f.content.slice(f.pos) : f.content.slice(f.pos, nl);
    f.pos = nl === -1 ? f.content.length : nl + 1;
    return line;
  }

  // ---- Room navigation extras ----
  room_previous(room: number): number {
    return room > 0 ? room - 1 : -1;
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

  // ---- Motion extras ----
  motion_add(dir: number, speed: number): void {
    if (!this._self) throw new Error("motion_add: no current instance");
    const rad = (dir * Math.PI) / 180;
    this._self.hspeed += Math.cos(rad) * speed;
    this._self.vspeed -= Math.sin(rad) * speed;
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

  // ---- Asset type query ----
  asset_get_type(name: string): number { return this.asset_get_index(name) >= 0 ? 0 : -1; }

  // ---- Matrix extras ----
  matrix_multiply(m1: any[], m2: any[]): any[] {
    const r: number[] = new Array(16);
    for (let i = 0; i < 4; i++)
      for (let j = 0; j < 4; j++)
        r[i * 4 + j] = m1[i * 4] * m2[j] + m1[i * 4 + 1] * m2[4 + j] + m1[i * 4 + 2] * m2[8 + j] + m1[i * 4 + 3] * m2[12 + j];
    return r;
  }

  // ---- Script / shader / draw misc ----
  script_exists(name: string): boolean { return typeof (this as unknown as Record<string, unknown>)[name] === "function"; }

  // ---- Vertex color and primitive (no-ops / extensions of existing prim support) ----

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
    storePersistence(this._persistence, this._fileKey(fname), slice);
  }
  buffer_load_ext(buf: number, fname: string, offset: number): void {
    const b = this._buffer(buf);
    const src = fetchPersistence(this._persistence, this._fileKey(fname));
    if (!src) throw new Error(`buffer_load_ext: no saved file "${fname}"`);
    if (offset + src.length > b.data.length) this._bufferGrow(b, offset + src.length);
    b.data.set(src, offset);
  }

  // ---- Platform stubs ----
  ptr(val: number): number { return val; }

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
  ds_priority_delete_min(id: number): any {
    const m = this._map(id);
    if (m.size === 0) return undefined;
    let worst: any, worstPri = Infinity;
    for (const [k, v] of m) { if (v < worstPri) { worstPri = v; worst = k; } }
    m.delete(worst);
    return worst;
  }
  mp_grid_add_cell(id: number, x: number, y: number): void {
    const g = this._need(this._mpGrids, "mpGrids", id);
    if (x >= 0 && x < g.hcells && y >= 0 && y < g.vcells) g.blocked[y * g.hcells + x] = 1;
  }

  // ---- Date/Time ----
  date_second_span(date1: number, date2: number): number { return (date2 - date1) * 86400; }
  date_datetime_string(date: number): string { return new Date(Math.round((date - 25569) * 86400000)).toLocaleString(); }
  get_timer(): number { return Math.floor(currentTimeMs() * 1000); }

  // ---- Particles ----
  part_type_colour1(type: number, col: number): void { const t = this._need(this._partTypes, "partTypes", type); t.colors = [col]; }

  // ---- Layer system (GMS2) ----
  layer_tilemap_get_id(layerId: number): number { return layerId; }

  // ---- Camera (GMS2) ----
  camera_create(): number {
    const id = this._nextCamId++;
    this._cameras.set(id, { x: 0, y: 0, w: 1024, h: 768 });
    return id;
  }

  // ---- View (GMS1 legacy) ----
  view_get_wport(_view: number): number { return this._gfx.canvas.width; }
  view_get_hport(_view: number): number { return this._gfx.canvas.height; }
  view_get_visible(view: number): boolean { return view === 0; }

  // ---- Script/Reflection ----
  script_get_name(script: any): string {
    if (typeof script !== "function" || !script.name) throw new Error("script_get_name: argument is not a named function");
    return script.name;
  }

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
export function createGameRuntime(opts?: { root?: RenderRoot }): GameRuntime {
  const rt = new GameRuntime();
  if (opts?.root) rt._root = opts.root;
  return rt;
}

