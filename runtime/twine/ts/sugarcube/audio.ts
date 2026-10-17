// HANDWRITTEN: This file is a temporary implementation placeholder. All exports
// will be replaced by code generated from IR bodies once implemented. Do not
// add new functionality here — implement it in the appropriate runtime_bodies.rs
// (or equivalent source-engine registration file) instead.

/** SugarCube audio playback.
 *
 * Only behavior verified against SugarCube 2.36.1's `SimpleAudio` and the
 * `<<audio>>`/`<<cacheaudio>>`/`<<masteraudio>>` macros is implemented. Every
 * other action throws: 2.36 `fadein`/`fadeout` take no duration, `fadeto` takes
 * a level only, `fadeoverto` takes seconds then a level, `play` is
 * `playWhenAllowed` (deferred to a user gesture when autoplay is blocked), and
 * track groups, playlists, master volume/mute, `goto` and `<<waitforaudio>>`
 * depend on `SimpleAudio` state this runtime does not model.
 */

import {
  createAudio,
  pauseAudio,
  stopAudio,
  setVolume,
  setMuted,
  setLoop,
  seekAudio,
  type AudioHandle,
} from "../platform";

// HANDWRITTEN
export interface Playlist {
  tracks: string[];
  currentIndex: number;
  loop: boolean;
}

/** 2.36 `parseFloat`s the argument and rejects NaN and non-finite values. */
function requireFinite(what: string, value: unknown): number {
  if (typeof value !== "number" || !Number.isFinite(value)) {
    throw new Error(`[audio] ${what} must be a finite number, got ${String(value)}`);
  }
  return value;
}

function expectNoArgs(action: string, args: unknown[]): void {
  if (args.length !== 0) {
    throw new Error(`[audio] "${action}" takes no arguments here (combined actions are not supported), got ${args.length}`);
  }
}

function expectOneArg(action: string, args: unknown[]): unknown {
  if (args.length !== 1) {
    throw new Error(`[audio] "${action}" takes exactly one value here (combined actions are not supported), got ${args.length}`);
  }
  return args[0];
}

/** SugarCube 2.36's `format|url` and legacy `format:format;url` source specs. */
const FORMAT_SPEC_RE = /^([\w-]+)\s*\|\s*(\S.*)$/;
const OLD_FORMAT_SPEC_RE = /^format:\s*([\w-]+)\s*;\s*/i;

export class SCAudio {
  readonly audioCache: Map<string, AudioHandle> = new Map();
  readonly playlists: Map<string, Playlist> = new Map();
  readonly audioGroups: Map<string, string[]> = new Map();

  /** <<cacheaudio "name" "source1" "source2" ...>> */
  cacheaudio(name: string, ...sources: string[]): void {
    if (sources.length < 1) {
      throw new Error("[audio] <<cacheaudio>> requires a track ID and at least one source");
    }
    for (const source of sources) {
      if (FORMAT_SPEC_RE.test(source) || OLD_FORMAT_SPEC_RE.test(source)) {
        throw new Error(`[audio] source format specifier is not supported: "${source}"`);
      }
    }
    this.audioCache.set(String(name).trim(), createAudio(sources));
  }

  /** <<audio "name" action [value]>> — a single action only. */
  audio(name: string, action: string, ...args: unknown[]): void {
    const handle = this.audioCache.get(name);
    if (!handle) {
      throw new Error(`[audio] track not found: "${name}"`);
    }

    switch (action) {
      case "pause":
        expectNoArgs(action, args);
        pauseAudio(handle);
        break;
      case "stop":
        expectNoArgs(action, args);
        stopAudio(handle);
        break;
      case "volume":
        setVolume(handle, requireFinite("volume", expectOneArg(action, args)));
        break;
      case "mute":
        expectNoArgs(action, args);
        setMuted(handle, true);
        break;
      case "unmute":
        expectNoArgs(action, args);
        setMuted(handle, false);
        break;
      case "time":
        seekAudio(handle, requireFinite("time", expectOneArg(action, args)));
        break;
      case "loop":
        expectNoArgs(action, args);
        setLoop(handle, true);
        break;
      case "unloop":
        expectNoArgs(action, args);
        setLoop(handle, false);
        break;
      default:
        throw new Error(`[audio] action not supported: "${action}"`);
    }
  }

  /** <<masteraudio stop>> — the only action implemented. */
  masteraudio(action: string, ...args: unknown[]): void {
    if (action !== "stop") {
      throw new Error(`[masteraudio] action not supported: "${action}"`);
    }
    expectNoArgs(action, args);
    for (const handle of this.audioCache.values()) {
      stopAudio(handle);
    }
  }
}
