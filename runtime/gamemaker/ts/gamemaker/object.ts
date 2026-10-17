// HANDWRITTEN: This file is a temporary implementation placeholder. All exports
// will be replaced by code generated from IR bodies once implemented. Do not
// add new functionality here — implement it in the appropriate runtime_bodies.rs
// (or equivalent source-engine registration file) instead.

/**
 * GMLObject — base class for all GML game objects.
 *
 * Extracted from runtime.ts. All emitted game classes extend this.
 */

import type { GameRuntime } from "./runtime";
import { noop } from "./constants";
import { ASYNC_EVENT_HANDLERS } from "./async";

const __baseproto = Object.getPrototypeOf(class {});

// HANDWRITTEN
export class GMLObject {
  static instances: GMLObject[];
  _rt!: GameRuntime;
  declare x: number;
  declare y: number;
  declare xstart: number;
  declare ystart: number;
  declare xprevious: number;
  declare yprevious: number;
  declare image_xscale: number;
  declare image_yscale: number;
  declare object_index: number;
  declare sprite_index: number;
  declare image_index: number;
  declare image_alpha: number;
  declare mask_index: number;
  declare persistent: number | boolean;
  declare depth: number;
  #alarm: number[] | null = null;
  declare visible: number | boolean;
  declare speed: number;
  declare direction: number;
  declare hspeed: number;
  declare vspeed: number;
  declare friction: number;
  /** The manual: "If you set the gravity to 0, then no gravity will be applied to the instance (this is the default value)." */
  gravity = 0;
  declare gravity_direction: number;
  /** The manual: "1 being the default value." */
  image_speed = 1;
  declare image_angle: number;
  /** The manual: "the default value is -1 (but can also be c_white)". */
  image_blend = -1;

  // ---- GML built-in read-only instance properties that need sprite data ----
  // The sprite, texture and font data they are computed from is not emitted, so reading one is an error.

  /** Number of sub-images in the assigned sprite (`sprite_get_number`). */
  get image_number(): number { throw new Error("gamemaker runtime: image_number requires the sprite data that the frontend no longer emits"); }
  /** Sprite width scaled by `image_xscale`. */
  get sprite_width(): number { throw new Error("gamemaker runtime: sprite_width requires the sprite data that the frontend no longer emits"); }
  /** Sprite height scaled by `image_yscale`. */
  get sprite_height(): number { throw new Error("gamemaker runtime: sprite_height requires the sprite data that the frontend no longer emits"); }
  /** Sprite x-origin scaled by `image_xscale`. */
  get sprite_xoffset(): number { throw new Error("gamemaker runtime: sprite_xoffset requires the sprite data that the frontend no longer emits"); }
  /** Sprite y-origin scaled by `image_yscale`. */
  get sprite_yoffset(): number { throw new Error("gamemaker runtime: sprite_yoffset requires the sprite data that the frontend no longer emits"); }
  /** Left edge of the instance bounding box, in room coordinates. */
  get bbox_left(): number { throw new Error("gamemaker runtime: bbox_left requires the sprite data that the frontend no longer emits"); }
  /** Right edge of the instance bounding box, in room coordinates. */
  get bbox_right(): number { throw new Error("gamemaker runtime: bbox_right requires the sprite data that the frontend no longer emits"); }
  /** Top edge of the instance bounding box, in room coordinates. */
  get bbox_top(): number { throw new Error("gamemaker runtime: bbox_top requires the sprite data that the frontend no longer emits"); }
  /** Bottom edge of the instance bounding box, in room coordinates. */
  get bbox_bottom(): number { throw new Error("gamemaker runtime: bbox_bottom requires the sprite data that the frontend no longer emits"); }

  // ---- GML built-in globals (shared via the runtime; readable from any instance) ----

  /** GML built-in global `room_width` — width of the current room. */
  get room_width(): number { return this._rt.room_width; }
  /** GML built-in global `room_height` — height of the current room. */
  get room_height(): number { return this._rt.room_height; }
  /** GML built-in global `current_time` — milliseconds since the game started. */
  get current_time(): number { return this._rt.current_time; }
  /** GML built-in global `current_year`. */
  get current_year(): number { return this._rt.current_year; }
  /** GML built-in global `current_month` (1-12). */
  get current_month(): number { return this._rt.current_month; }
  /** GML built-in global `current_day` (1-31). */
  get current_day(): number { return this._rt.current_day; }
  /** GML built-in global `current_weekday` (0-6). */
  get current_weekday(): number { return this._rt.current_weekday; }
  /** GML built-in global `current_hour` (0-23). */
  get current_hour(): number { return this._rt.current_hour; }
  /** GML built-in global `current_minute` (0-59). */
  get current_minute(): number { return this._rt.current_minute; }
  /** GML built-in global `current_second` (0-59). */
  get current_second(): number { return this._rt.current_second; }
  /** GML built-in global `async_load` — DS Map handle during async events, else -1 (read-only). */
  get async_load(): number { return this._rt.async_load; }

  // ---- GML built-in globals whose value this runtime cannot provide: reading one is an error ----

  /** GML built-in global `room` — the current room index (no room data is emitted). */
  get room(): number { throw new Error("gamemaker runtime: room requires the room data that the frontend no longer emits"); }
  /** GML built-in global `fps_real` — the measured frame rate (the runtime has no game loop to measure). */
  get fps_real(): number { throw new Error("gamemaker runtime: fps_real requires a game loop that the runtime does not have"); }
  /** GML built-in global `view_camera` — the camera ids of the room's views (no room or camera data is emitted). */
  get view_camera(): number[] { throw new Error("gamemaker runtime: view_camera requires the room data that the frontend no longer emits"); }

  get alarm(): number[] {
    if (this.#alarm === null) {
      // The manual: twelve alarms per instance, each -1 if the alarm isn't running.
      this.#alarm = new Array<number>(12).fill(-1);
    }
    return this.#alarm;
  }
  set alarm(val: number[]) {
    this.#alarm = val;
  }

  get id(): GMLObject { return this; }

  create(): void {}
  destroy(): void {}

  draw(): void {}

  mouseenter(): void {}
  mouseleave(): void {}
  roomstart(): void {}
  roomend(): void {}
  gameend(): void {}

  // Event stubs — overridden by subclasses
  beginstep(): void {}
  step(): void {}
  endstep(): void {}
  drawgui(): void {}
}

// The manual states no initial value for these builtin instance variables, so reading one
// before it is set is an error. The first write defines an ordinary own property.
for (const name of [
  "x", "y", "xstart", "ystart", "xprevious", "yprevious", "image_xscale", "image_yscale",
  "object_index", "sprite_index", "image_index", "image_alpha", "mask_index", "persistent", "depth",
  "visible", "speed", "direction", "hspeed", "vspeed", "friction", "gravity_direction", "image_angle",
]) {
  Object.defineProperty(GMLObject.prototype, name, {
    get(): never { throw new Error(`gamemaker runtime: ${name} has no established initial value`); },
    set(this: GMLObject, value: unknown) {
      Object.defineProperty(this, name, { value, writable: true, enumerable: true, configurable: true });
    },
    configurable: true,
  });
}

const proto = GMLObject.prototype as unknown as Record<string, unknown>;
// Alarm stubs
for (let i = 0; i < 12; i++) {
  proto["alarm" + i] = noop;
}
// Key press / keyboard / key release stubs
for (let i = 0; i <= 0xff; i++) {
  proto["keypress" + i] = noop;
  proto["keyboard" + i] = noop;
  proto["keyrelease" + i] = noop;
}
// View event stubs
for (let i = 0; i < 8; i++) {
  proto["outsideview" + i] = noop;
  proto["boundaryview" + i] = noop;
}
// User event stubs
for (let i = 0; i < 16; i++) {
  proto["user" + i] = noop;
}
// Asynchronous event stubs
for (const handler of ASYNC_EVENT_HANDLERS.values()) {
  proto[handler] = noop;
}
// Draw variant stubs
for (const ev of ["drawbegin", "drawend", "drawguibegin", "drawguiend", "drawpre", "drawpost", "drawresize"]) {
  proto[ev] = noop;
}
// Mouse button stubs
for (const ev of [
  "mouseleftbutton", "mouserightbutton", "mousemiddlebutton", "mousenobutton",
  "mouseleftpressed", "mouserightpressed", "mousemiddlepressed",
  "mouseleftreleased", "mouserightreleased", "mousemiddlereleased",
  "globalleftbutton", "globalrightbutton", "globalmiddlebutton",
  "globalleftpressed", "globalrightpressed", "globalmiddlepressed",
  "globalleftreleased", "globalrightreleased", "globalmiddlereleased",
]) {
  proto[ev] = noop;
}

/** Sentinel prototype for detecting the root of the GMLObject hierarchy. */
// HANDWRITTEN
export { __baseproto };
