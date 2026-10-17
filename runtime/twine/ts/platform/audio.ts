// HANDWRITTEN: This file is a temporary implementation placeholder. All exports
// will be replaced by code generated from IR bodies once implemented. Do not
// add new functionality here — implement it in the appropriate runtime_bodies.rs
// (or equivalent source-engine registration file) instead.

/** Browser audio — HTMLAudioElement wrapper. */

// HANDWRITTEN
export type AudioHandle = HTMLAudioElement;

// HANDWRITTEN
export function createAudio(sources: string[]): AudioHandle {
  const el = document.createElement("audio");
  for (const src of sources) {
    const source = document.createElement("source");
    source.src = src;
    el.appendChild(source);
  }
  el.preload = "auto";
  return el;
}

// HANDWRITTEN
export function pauseAudio(el: AudioHandle): void {
  el.pause();
}

// HANDWRITTEN
export function stopAudio(el: AudioHandle): void {
  el.pause();
  el.currentTime = 0;
}

// HANDWRITTEN
export function setVolume(el: AudioHandle, vol: number): void {
  el.volume = Math.max(0, Math.min(1, vol));
}

// HANDWRITTEN
export function setMuted(el: AudioHandle, muted: boolean): void {
  el.muted = muted;
}

// HANDWRITTEN
export function setLoop(el: AudioHandle, loop: boolean): void {
  el.loop = loop;
}

// HANDWRITTEN
export function seekAudio(el: AudioHandle, time: number): void {
  el.currentTime = time;
}

