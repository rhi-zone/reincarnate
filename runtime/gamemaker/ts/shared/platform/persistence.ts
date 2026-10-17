// HANDWRITTEN: This file is a temporary implementation placeholder. All exports
// will be replaced by code generated from IR bodies once implemented. Do not
// add new functionality here — implement it in the appropriate runtime_bodies.rs
// (or equivalent source-engine registration file) instead.

/**
 * Persistence platform — localStorage-backed with an in-memory cache.
 *
 * Design: write-through in-memory cache.
 *   - store: cache + localStorage (sync, base64-encoded). Throws on failure.
 *   - fetch: sync read from the cache, falling back to localStorage (promoting the
 *     entry to the cache); null if not found.
 *   - remove: cache + localStorage (sync). Throws on failure.
 *
 * localStorage is string-based; bytes are stored as base64.
 */

// HANDWRITTEN
export class PersistenceState {
  cache = new Map<string, Uint8Array>();
}

function bytesToBase64(data: Uint8Array): string {
  let binary = "";
  for (const byte of data) binary += String.fromCharCode(byte);
  return btoa(binary);
}

function base64ToBytes(b64: string): Uint8Array {
  const binary = atob(b64);
  const bytes = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i++) bytes[i] = binary.charCodeAt(i);
  return bytes;
}

/**
 * Write bytes under key. Sync to cache + localStorage (base64).
 * Throws if localStorage write fails (quota exceeded, permission denied, etc.).
 */
// HANDWRITTEN
export function storePersistence(state: PersistenceState, key: string, data: Uint8Array): void {
  state.cache.set(key, data);
  localStorage.setItem(key, bytesToBase64(data));
}

/**
 * Read bytes by key. Returns null if not found.
 */
// HANDWRITTEN
export function fetchPersistence(state: PersistenceState, key: string): Uint8Array | null {
  const cached = state.cache.get(key);
  if (cached !== undefined) return cached;
  // Cache miss: fall back to localStorage.
  if (typeof localStorage !== "undefined") {
    const val = localStorage.getItem(key);
    if (val !== null) {
      const bytes = base64ToBytes(val);
      state.cache.set(key, bytes); // promote to cache for future reads
      return bytes;
    }
  }
  return null;
}

/**
 * Remove a key from all storage layers.
 * Throws if localStorage removal fails (permission denied, etc.).
 */
// HANDWRITTEN
export function removePersistence(state: PersistenceState, key: string): void {
  state.cache.delete(key);
  localStorage.removeItem(key);
}
