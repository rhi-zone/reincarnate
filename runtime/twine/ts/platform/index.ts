// HANDWRITTEN: This file is a temporary implementation placeholder. All exports
// will be replaced by code generated from IR bodies once implemented. Do not
// add new functionality here — implement it in the appropriate runtime_bodies.rs
// (or equivalent source-engine registration file) instead.

/** Platform interface — re-exports from per-concern implementation modules.
 *
 * PlatformBundle constructs and wires all stateful concern objects. Callers
 * create one PlatformBundle per runtime instance — no module-level singletons.
 *
 * Dialogs, the settings UI, save slots and the sidebar are not implemented:
 * every operation refuses.
 */

import { LayoutManager } from "./layout";
import { type SettingUIEntry } from "./settings-ui";
import {
  createAudio, playAudio, pauseAudio, stopAudio,
  setVolume, setMuted, setLoop,
  seekAudio, getAudioDuration, getAudioTime,
  fadeAudio, isAudioReady,
} from "./audio";

// HANDWRITTEN
export {
  type HistoryStrategy,
  snapshotHistory, diffHistory,
} from "./history";

// HANDWRITTEN
export { type PersistenceOpts } from "./save";

// HANDWRITTEN
export { jsonStringifyStrict } from "./history";

// HANDWRITTEN
export {
  type AudioHandle,
  createAudio, playAudio, pauseAudio, stopAudio,
  setVolume, setMuted, setLoop,
  seekAudio, getAudioDuration, getAudioTime,
  fadeAudio, isAudioReady,
} from "./audio";

// HANDWRITTEN
export {
  scheduleTimeout, cancelTimeout,
  scheduleInterval, cancelInterval,
} from "./timing";

// HANDWRITTEN
export { type SettingUIEntry } from "./settings-ui";

function refuse(what: string): never {
  throw new Error(`[platform] ${what} is not implemented`);
}

/** All stateful platform concerns bundled into a single instance.
 *
 * Create one PlatformBundle per runtime instance.
 */
// HANDWRITTEN
export class PlatformBundle {
  private _layout: LayoutManager;

  // Flat delegates — layout
  readonly stowSidebar: () => void;
  readonly unstowSidebar: () => void;
  readonly destroySidebar: () => void;

  // Audio re-exports (pure functions, stateless)
  readonly createAudio = createAudio;
  readonly playAudio = playAudio;
  readonly pauseAudio = pauseAudio;
  readonly stopAudio = stopAudio;
  readonly setVolume = setVolume;
  readonly setMuted = setMuted;
  readonly setLoop = setLoop;
  readonly seekAudio = seekAudio;
  readonly getAudioDuration = getAudioDuration;
  readonly getAudioTime = getAudioTime;
  readonly fadeAudio = fadeAudio;
  readonly isAudioReady = isAudioReady;

  constructor() {
    this._layout = new LayoutManager();

    this.stowSidebar = this._layout.stowSidebar.bind(this._layout);
    this.unstowSidebar = this._layout.unstowSidebar.bind(this._layout);
    this.destroySidebar = this._layout.destroySidebar.bind(this._layout);
  }

  showDialog(_title: string, _content: DocumentFragment | HTMLElement): void { refuse("dialog"); }
  closeDialog(): void { refuse("dialog"); }
  isDialogOpen(): boolean { return refuse("dialog"); }

  showSettingsUI(
    _entries: SettingUIEntry[],
    _onSet: (name: string, value: boolean | number | string) => void,
    _onReset: () => void,
  ): void { refuse("settings UI"); }

  saveSlot(_name: string): boolean { return refuse("save slots"); }
  loadSlot(_name: string): string | undefined { return refuse("save slots"); }
  deleteSlot(_name: string): void { refuse("save slots"); }
  hasSlot(_name: string): boolean { return refuse("save slots"); }
  slotCount(): number { return refuse("save slots"); }
  totalSlots(): number { return refuse("save slots"); }
}
