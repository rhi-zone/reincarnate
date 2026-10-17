// HANDWRITTEN: This file is a temporary implementation placeholder. All exports
// will be replaced by code generated from IR bodies once implemented. Do not
// add new functionality here — implement it in the appropriate runtime_bodies.rs
// (or equivalent source-engine registration file) instead.

/**
 * Services the embedder supplies to a game runtime instance.
 *
 * Every member is optional: a runtime created without a service behaves like the
 * original game running with that service absent. Each service belongs to one runtime
 * instance (it is passed to `createGameRuntime`, never held globally), so several games
 * on one page can have different hosts.
 */

/**
 * The File Bundle of the manual's "The File System" page: the read-only files packaged
 * with the game (the Included Files). The data these come from is not part of what the
 * frontend emits, so only the embedder can supply it.
 */
// HANDWRITTEN
export interface FileBundle {
  /** The bytes of the bundled file at `path`, or null if the bundle has no such file. */
  read(path: string): Uint8Array | null;
}

// HANDWRITTEN
export interface GameHost {
  /** The read-only file bundle. Without it the bundle is empty. */
  readonly bundle?: FileBundle;
}
