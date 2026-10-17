// HANDWRITTEN: This file is a temporary implementation placeholder. All exports
// will be replaced by code generated from IR bodies once implemented. Do not
// add new functionality here — implement it in the appropriate runtime_bodies.rs
// (or equivalent source-engine registration file) instead.

/** Platform interface — re-exports from per-concern implementation modules. */

// HANDWRITTEN
export {
  type HistoryStrategy,
  snapshotHistory, diffHistory,
} from "./history";

// HANDWRITTEN
export { type PersistenceOpts } from "./save";

// HANDWRITTEN
export {
  type AudioHandle,
  createAudio, pauseAudio, stopAudio,
  setVolume, setMuted, setLoop,
  seekAudio,
} from "./audio";

// HANDWRITTEN
export { scheduleInterval, cancelInterval } from "./timing";

/** Per-runtime platform instance. It carries no state or operations. */
// HANDWRITTEN
export class PlatformBundle {}
