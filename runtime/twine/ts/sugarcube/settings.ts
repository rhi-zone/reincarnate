// HANDWRITTEN: This file is a temporary implementation placeholder. All exports
// will be replaced by code generated from IR bodies once implemented. Do not
// add new functionality here — implement it in the appropriate runtime_bodies.rs
// (or equivalent source-engine registration file) instead.

/** SugarCube Settings API.
 *
 * Manages user-configurable settings registered by story authors.
 * Settings are persisted to localStorage via the platform layer.
 *
 * `onInit` and `onChange` callbacks are refused: 2.36.1 invokes them with a
 * `this` of `{ name, value, default, list? }` (`onInit` on load, `onChange`
 * only from the settings dialog), which this runtime does not provide.
 */

import { loadLocal, saveLocal, removeLocal, type SettingUIEntry } from "../platform";

const STORAGE_KEY = "reincarnate-settings";

// --- Setting definitions ---

interface ToggleDef {
  type: "toggle";
  label: string;
  default: boolean;
  desc?: string;
}

interface ListDef {
  type: "list";
  label: string;
  default: string;
  list: string[];
  desc?: string;
}

interface RangeDef {
  type: "range";
  label: string;
  default: number;
  min: number;
  max: number;
  step: number;
  desc?: string;
}

type SettingDef = ToggleDef | ListDef | RangeDef;

function rejectCallbacks(name: string, def: object): void {
  if ("onInit" in def || "onChange" in def) {
    throw new Error(`[settings] "${name}": onInit/onChange callbacks are not supported`);
  }
}

function requireFiniteNumber(name: string, what: string, value: unknown): number {
  if (typeof value !== "number" || !Number.isFinite(value)) {
    throw new TypeError(`[settings] "${name}": ${what} must be a finite number`);
  }
  return value;
}

/** `label` and `desc` are trimmed; an empty `desc` is dropped. */
function describe(def: { label: string; desc?: string }): { label: string; desc?: string } {
  const label = def.label.trim();
  const desc = def.desc?.trim();
  return desc ? { label, desc } : { label };
}

// HANDWRITTEN
export class SCSettings {
  private definitions: Map<string, SettingDef> = new Map();
  private values: Record<string, boolean | number | string> = {};

  private define(name: string, setting: SettingDef): void {
    if (this.definitions.has(name)) {
      throw new Error(`[settings] cannot clobber existing setting "${name}"`);
    }
    this.definitions.set(name, setting);
    if (!(name in this.values)) {
      this.values[name] = setting.default;
    }
  }

  // --- Registration ---

  /** Register a toggle (boolean) setting. */
  addToggle(name: string, def: {
    label: string;
    default?: boolean;
    desc?: string;
  }): void {
    rejectCallbacks(name, def);
    this.define(name, { type: "toggle", ...describe(def), default: !!def.default });
  }

  /** Register a list (select) setting. */
  addList(name: string, def: {
    label: string;
    list: string[];
    default?: string;
    desc?: string;
  }): void {
    rejectCallbacks(name, def);
    if (!Array.isArray(def.list)) throw new TypeError(`[settings] "${name}": list must be an array`);
    if (def.list.length === 0) throw new Error(`[settings] "${name}": list must not be empty`);
    let defaultValue = def.list[0]!;
    if (def.default != null) {
      const index = def.list.indexOf(def.default);
      if (index === -1) throw new Error(`[settings] "${name}": list does not contain default`);
      defaultValue = def.list[index]!;
    }
    this.define(name, { type: "list", ...describe(def), default: defaultValue, list: def.list });
  }

  /** Register a range (slider) setting. */
  addRange(name: string, def: {
    label: string;
    min: number;
    max: number;
    step: number;
    default?: number;
    desc?: string;
  }): void {
    rejectCallbacks(name, def);
    const min = requireFiniteNumber(name, "min", def.min);
    const max = requireFiniteNumber(name, "max", def.max);
    const step = requireFiniteNumber(name, "step", def.step);
    if (step <= 0) throw new TypeError(`[settings] "${name}": step must be greater than zero`);
    let defaultValue = max;
    if (def.default != null) {
      defaultValue = requireFiniteNumber(name, "default", def.default);
      if (defaultValue < min) throw new RangeError(`[settings] "${name}": default (${defaultValue}) is less than min (${min})`);
      if (defaultValue > max) throw new RangeError(`[settings] "${name}": default (${defaultValue}) is greater than max (${max})`);
    }
    this.define(name, { type: "range", ...describe(def), default: defaultValue, min, max, step });
  }

  // --- Value access ---

  /** Get the current value of a setting. */
  get(name: string): boolean | number | string | undefined {
    return this.values[name];
  }

  /** Set the value of a registered setting. */
  set(name: string, value: boolean | number | string): void {
    if (!this.definitions.has(name)) {
      throw new Error(`[settings] nonexistent setting "${name}"`);
    }
    this.values[name] = value;
  }

  // --- Persistence ---

  /** Load settings from localStorage, applying saved values over defaults. */
  load(): void {
    const raw = loadLocal(STORAGE_KEY);
    if (raw) {
      const saved = JSON.parse(raw);
      for (const [key, val] of Object.entries(saved)) {
        this.values[key] = val as boolean | number | string;
      }
    }
  }

  /** Save current settings to localStorage. */
  save(): void {
    const toSave: Record<string, boolean | number | string> = {};
    for (const [key] of this.definitions) {
      if (key in this.values) {
        toSave[key] = this.values[key]!;
      }
    }
    saveLocal(STORAGE_KEY, JSON.stringify(toSave));
  }

  /** Reset all settings to their defaults. */
  reset(): void {
    for (const [key, def] of this.definitions) {
      this.values[key] = def.default;
    }
    removeLocal(STORAGE_KEY);
  }

  /** Get all registered setting definitions (for UI rendering). */
  getDefinitions(): Map<string, SettingDef> {
    return this.definitions;
  }

  /** Register the command that opens the settings dialog. */
  initCommands(
    registerCommand: (id: string, binding: string, handler: () => void) => void,
    showSettingsUI: (
      entries: SettingUIEntry[],
      onSet: (name: string, value: boolean | number | string) => void,
      onReset: () => void,
    ) => void,
  ): void {
    registerCommand("open-settings", "", () => {
      const entries: SettingUIEntry[] = [];
      for (const [name, def] of this.definitions) {
        entries.push({
          name,
          type: def.type,
          label: def.label,
          ...(def.desc !== undefined ? { desc: def.desc } : {}),
          value: this.get(name)!,
          ...(def.type === "list" ? { list: (def as ListDef).list } : {}),
          ...(def.type === "range" ? { min: (def as RangeDef).min, max: (def as RangeDef).max, step: (def as RangeDef).step } : {}),
        });
      }
      showSettingsUI(
        entries,
        (n, v) => { this.set(n, v); this.save(); },
        () => this.reset(),
      );
    });
  }
}
