// HANDWRITTEN: This file is a temporary implementation placeholder. All exports
// will be replaced by code generated from IR bodies once implemented. Do not
// add new functionality here — implement it in the appropriate runtime_bodies.rs
// (or equivalent source-engine registration file) instead.

/** GML ini file functions — backed by platform persistence. */

import type { GameRuntime } from "./runtime";
import { storePersistence, fetchPersistence } from "../shared/platform/persistence";

// HANDWRITTEN
export class StorageState {
  iniPath = "";
  iniContents: Record<string, Record<string, string>> = {};
  gameName = "";
}

// HANDWRITTEN
export function createStorageAPI(rt: GameRuntime) {
  const storage = rt._storage;

  function setGameName(name: string): void {
    storage.gameName = name;
  }

  function ini_open(path: string): void {
    storage.iniPath = path;
    const _bytes = fetchPersistence(rt._persistence, "__gml_fs_" + storage.gameName + "_" + path);
    ini_open_from_string(_bytes ? new TextDecoder().decode(_bytes) : null);
  }

  function ini_open_from_string(str: string | null): void {
    if (!str) {
      storage.iniContents = {};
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
    storage.iniContents = sections;
  }

  function ini_read_real(section: string, key: string, defaultVal: number): number {
    return +ini_read_string(section, key, String(defaultVal));
  }

  function ini_read_string(section: string, key: string, defaultVal: string): string {
    const val = (storage.iniContents[section] || {})[key];
    return val === undefined ? defaultVal : val;
  }

  function ini_write_real(section: string, key: string, value: number): void {
    ini_write_string(section, key, String(value));
  }

  function ini_write_string(section: string, key: string, value: string): void {
    if (storage.iniContents[section] === undefined) {
      storage.iniContents[section] = {};
    }
    storage.iniContents[section]![key] = String(value);
  }

  function ini_section_exists(section: string): boolean {
    return storage.iniContents[section] !== undefined;
  }

  function ini_key_exists(section: string, key: string): boolean {
    return storage.iniContents[section] !== undefined && storage.iniContents[section][key] !== undefined;
  }

  function ini_section_delete(section: string): void {
    delete storage.iniContents[section];
  }

  function ini_key_delete(section: string, key: string): void {
    if (storage.iniContents[section]) {
      delete storage.iniContents[section]![key];
    }
  }

  function ini_close(): string {
    let result = "";
    for (const section in storage.iniContents) {
      result += `[${section}]\n`;
      for (const key in storage.iniContents[section]) {
        result += `${key}=${storage.iniContents[section]![key]}\n`;
      }
      result += "\n";
    }
    storePersistence(rt._persistence, "__gml_fs_" + storage.gameName + "_" + storage.iniPath, new TextEncoder().encode(result));
    storage.iniPath = "";
    storage.iniContents = {};
    return result;
  }

  return {
    setGameName, ini_open, ini_open_from_string,
    ini_read_real, ini_read_string, ini_write_real, ini_write_string,
    ini_section_exists, ini_key_exists, ini_section_delete, ini_key_delete,
    ini_close,
  };
}
