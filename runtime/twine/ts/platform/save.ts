// HANDWRITTEN: This file is a temporary implementation placeholder. All exports
// will be replaced by code generated from IR bodies once implemented. Do not
// add new functionality here — implement it in the appropriate runtime_bodies.rs
// (or equivalent source-engine registration file) instead.

/** Platform save service — shared persistence logic for all engines.
 *
 * Engines provide a SaveableState implementation that serializes/deserializes
 * their own variable format. The save service handles slots.
 * Deployers can swap the SaveBackend to change where saves are stored.
 */

/** Deployer-configurable persistence options (from reincarnate.json). */
// HANDWRITTEN
export interface PersistenceOpts {
  autosave?: boolean;
  resume?: "auto" | "prompt" | "ignore";
  history?: "snapshot" | "diff";
  slot_count?: number;
  debounce_ms?: number;
}

// --- Backend abstraction ---

/** Storage backend — deployers swap this to change where saves go. */
// HANDWRITTEN
export interface SaveBackend {
  load(key: string): string | null;
  save(key: string, value: string): void;
  remove(key: string): void;
}

/** What the engine provides to the persistence layer. */
// HANDWRITTEN
export interface SaveableState {
  /** Serialize current state for saving. */
  serialize(): string;
  /** Restore state from serialized data. Returns passage title to navigate to. */
  deserialize(data: string): string | undefined;
}

// --- Save service ---

// HANDWRITTEN
export class SaveManager {
  private state: SaveableState;
  private backend: SaveBackend;
  private slotPrefix = "reincarnate-save-";
  private autosaveEnabled = true;
  private static readonly SLOT_COUNT = 8;

  constructor(
    state: SaveableState,
    backend: SaveBackend,
    prefix?: string,
    autosave?: boolean,
  ) {
    this.state = state;
    this.backend = backend;
    if (prefix !== undefined) this.slotPrefix = prefix;
    this.autosaveEnabled = autosave !== false;
  }

  /** Continuous autosave — call after each passage transition. */
  commit(): void {
    if (!this.autosaveEnabled) return;
    this.backend.save(this.slotPrefix + "_autosave", this.state.serialize());
  }

  /** Check for an existing autosave and resume. Returns passage title or undefined. */
  tryResume(): string | undefined {
    const raw = this.backend.load(this.slotPrefix + "_autosave");
    if (raw === null) return undefined;
    return this.state.deserialize(raw);
  }

  /** Clear the autosave. */
  clearAutosave(): void {
    this.backend.remove(this.slotPrefix + "_autosave");
  }

  /** Save current state to a named slot. */
  saveSlot(name: string): boolean {
    this.backend.save(this.slotPrefix + name, this.state.serialize());
    return true;
  }

  /** Load state from a named slot. Returns passage title or undefined. */
  loadSlot(name: string): string | undefined {
    const raw = this.backend.load(this.slotPrefix + name);
    if (raw === null) return undefined;
    return this.state.deserialize(raw);
  }

  /** Delete a save slot. */
  deleteSlot(name: string): void {
    this.backend.remove(this.slotPrefix + name);
  }

  /** Check if a save slot exists. */
  hasSlot(name: string): boolean {
    return this.backend.load(this.slotPrefix + name) !== null;
  }

  /** Get the number of used slots (excluding auto). */
  slotCount(): number {
    let n = 0;
    for (let i = 0; i < SaveManager.SLOT_COUNT; i++) {
      if (this.hasSlot(String(i))) n++;
    }
    return n;
  }

  /** Get the total number of available slots. */
  totalSlots(): number {
    return SaveManager.SLOT_COUNT;
  }
}

// --- Composable backend wrappers (pure, no state) ---

/** Fan-out writes to multiple backends. Reads from the first. */
// HANDWRITTEN
export function tee(...backends: SaveBackend[]): SaveBackend {
  const first = backends[0];
  if (first === undefined) throw new Error("[platform] tee() requires at least one backend");
  return {
    load(key: string) { return first.load(key); },
    save(key: string, value: string) { for (const b of backends) b.save(key, value); },
    remove(key: string) { for (const b of backends) b.remove(key); },
  };
}

/** Debounce writes by key. Reads always go through immediately. */
// HANDWRITTEN
export function debounced(inner: SaveBackend, ms: number): SaveBackend {
  const timers = new Map<string, ReturnType<typeof setTimeout>>();
  return {
    load(key: string) { return inner.load(key); },
    save(key: string, value: string) {
      const existing = timers.get(key);
      if (existing !== undefined) clearTimeout(existing);
      timers.set(key, setTimeout(() => {
        timers.delete(key);
        inner.save(key, value);
      }, ms));
    },
    remove(key: string) {
      const existing = timers.get(key);
      if (existing !== undefined) { clearTimeout(existing); timers.delete(key); }
      inner.remove(key);
    },
  };
}

/** Keep only the last N saves per key prefix, auto-pruning older ones. */
// HANDWRITTEN
export function rolling(inner: SaveBackend, n: number, prefix: string): SaveBackend {
  const indexKey = prefix + "__rolling_index";
  function getIndex(): string[] {
    const raw = inner.load(indexKey);
    return raw === null ? [] : JSON.parse(raw);
  }
  function setIndex(keys: string[]) {
    inner.save(indexKey, JSON.stringify(keys));
  }
  return {
    load(key: string) { return inner.load(key); },
    save(key: string, value: string) {
      inner.save(key, value);
      const idx = getIndex();
      const pos = idx.indexOf(key);
      if (pos !== -1) idx.splice(pos, 1);
      idx.push(key);
      while (idx.length > n) {
        const old = idx.shift()!;
        inner.remove(old);
      }
      setIndex(idx);
    },
    remove(key: string) {
      inner.remove(key);
      const idx = getIndex();
      const pos = idx.indexOf(key);
      if (pos !== -1) { idx.splice(pos, 1); setIndex(idx); }
    },
  };
}
