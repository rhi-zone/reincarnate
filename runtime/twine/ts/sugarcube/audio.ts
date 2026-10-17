// HANDWRITTEN: This file is a temporary implementation placeholder. All exports
// will be replaced by code generated from IR bodies once implemented. Do not
// add new functionality here — implement it in the appropriate runtime_bodies.rs
// (or equivalent source-engine registration file) instead.

/** SugarCube audio playback.
 *
 * All audio operations go through the platform layer so deployers
 * can swap HTMLAudioElement for Web Audio API or custom backends.
 */

import {
  createAudio,
  playAudio,
  pauseAudio,
  stopAudio,
  setVolume,
  setMuted,
  setLoop,
  seekAudio,
  fadeAudio,
  isAudioReady,
  type AudioHandle,
} from "../platform";

// HANDWRITTEN
export interface Playlist {
  tracks: string[];
  currentIndex: number;
  loop: boolean;
}

// HANDWRITTEN
function requireNumber(what: string, value: unknown): number {
  if (typeof value !== "number") throw new Error(`[audio] ${what} must be a number, got ${typeof value}`);
  return value;
}

/** SugarCube v2.36.1's `<<audio>>` fades over 5 seconds unless `fadeoverto` gives another duration
 *  (`fadeOver = 5` in the macro handler). The argument here is in milliseconds. */
const SUGARCUBE_DEFAULT_FADE_MS = 5000;

function fadeDuration(value: unknown): number {
  return value === undefined ? SUGARCUBE_DEFAULT_FADE_MS : requireNumber("fade duration", value);
}

export class SCAudio {
  readonly audioCache: Map<string, AudioHandle> = new Map();
  readonly playlists: Map<string, Playlist> = new Map();
  readonly audioGroups: Map<string, string[]> = new Map();
  masterVolume = 1;
  masterMuted = false;

  /** <<cacheaudio "name" "source1" "source2" ...>> */
  cacheaudio(name: string, ...sources: string[]): void {
    const handle = createAudio(sources);
    this.audioCache.set(name, handle);
  }

  /** <<audio "name" action ...args>> */
  audio(name: string, action: string, ...args: any[]): void {
    const handle = this.audioCache.get(name);
    if (!handle) {
      throw new Error(`[audio] track not found: "${name}"`);
    }

    switch (action) {
      case "play":
        playAudio(handle);
        break;
      case "pause":
        pauseAudio(handle);
        break;
      case "stop":
        stopAudio(handle);
        break;
      case "fadeIn":
      case "fadein": {
        const duration = fadeDuration(args[0]);
        setVolume(handle, 0);
        playAudio(handle);
        fadeAudio(handle, 1, duration);
        break;
      }
      case "fadeOut":
      case "fadeout": {
        const duration = fadeDuration(args[0]);
        fadeAudio(handle, 0, duration).then(() => pauseAudio(handle));
        break;
      }
      case "fadeTo":
      case "fadeto": {
        const vol = requireNumber("volume", args[0]);
        const duration = fadeDuration(args[1]);
        fadeAudio(handle, vol, duration);
        break;
      }
      case "volume": {
        const vol = requireNumber("volume", args[0]);
        setVolume(handle, vol);
        break;
      }
      case "mute":
        setMuted(handle, true);
        break;
      case "unmute":
        setMuted(handle, false);
        break;
      case "time": {
        const time = requireNumber("time", args[0]);
        seekAudio(handle, time);
        break;
      }
      case "loop":
        setLoop(handle, true);
        break;
      case "unloop":
        setLoop(handle, false);
        break;
      default:
        throw new Error(`[audio] unknown action: "${action}"`);
    }
  }

  /** <<masteraudio action ...args>> */
  masteraudio(action: string, ...args: any[]): void {
    switch (action) {
      case "volume": {
        this.masterVolume = requireNumber("masteraudio volume", args[0]);
        this.applyMasterVolume();
        break;
      }
      case "mute":
        this.masterMuted = true;
        this.applyMasterMute();
        break;
      case "unmute":
        this.masterMuted = false;
        this.applyMasterMute();
        break;
      case "stop":
        for (const handle of this.audioCache.values()) {
          stopAudio(handle);
        }
        break;
      default:
        throw new Error(`[masteraudio] unknown action: "${action}"`);
    }
  }

  private applyMasterVolume(): void {
    for (const handle of this.audioCache.values()) {
      setVolume(handle, this.masterVolume);
    }
  }

  private applyMasterMute(): void {
    for (const handle of this.audioCache.values()) {
      setMuted(handle, this.masterMuted);
    }
  }

  /** <<createplaylist "name" "track1" "track2" ...>> */
  createplaylist(name: string, ...tracks: string[]): void {
    this.playlists.set(name, { tracks, currentIndex: 0, loop: false });
  }

  /** <<playlist "name" action>> */
  playlist(name: string, action: string): void {
    const pl = this.playlists.get(name);
    if (!pl) {
      throw new Error(`[playlist] not found: "${name}"`);
    }

    switch (action) {
      case "play":
        this.playPlaylistTrack(pl);
        break;
      case "stop":
        for (const track of pl.tracks) {
          const handle = this.audioCache.get(track);
          if (handle) stopAudio(handle);
        }
        break;
      case "loop":
        pl.loop = true;
        break;
      case "unloop":
        pl.loop = false;
        break;
      default:
        throw new Error(`[playlist] unknown action: "${action}"`);
    }
  }

  private playPlaylistTrack(pl: Playlist): void {
    if (pl.currentIndex >= pl.tracks.length) {
      if (pl.loop) {
        pl.currentIndex = 0;
      } else {
        return;
      }
    }
    const trackName = pl.tracks[pl.currentIndex]!;
    const handle = this.audioCache.get(trackName);
    if (handle) {
      handle.addEventListener(
        "ended",
        () => {
          pl.currentIndex++;
          this.playPlaylistTrack(pl);
        },
        { once: true },
      );
      playAudio(handle);
    }
  }

  /** <<createaudiogroup "name" "track1" "track2" ...>> */
  createaudiogroup(name: string, ...tracks: string[]): void {
    this.audioGroups.set(name, tracks);
  }

  /** <<removeaudio "name">> */
  removeaudio(name: string): void {
    const handle = this.audioCache.get(name);
    if (handle) {
      stopAudio(handle);
      this.audioCache.delete(name);
    }
  }

  /** <<removeplaylist "name">> */
  removeplaylist(name: string): void {
    this.playlists.delete(name);
  }

  /** <<removeaudiogroup "name">> */
  removeaudiogroup(name: string): void {
    this.audioGroups.delete(name);
  }

  /** <<waitforaudio>> — returns a promise that resolves when all audio is ready. */
  waitforaudio(): Promise<void> {
    const promises: Promise<void>[] = [];
    for (const handle of this.audioCache.values()) {
      if (!isAudioReady(handle)) {
        promises.push(
          new Promise((resolve) => {
            handle.addEventListener("canplaythrough", () => resolve(), {
              once: true,
            });
          }),
        );
      }
    }
    return Promise.all(promises).then(() => {});
  }
}
