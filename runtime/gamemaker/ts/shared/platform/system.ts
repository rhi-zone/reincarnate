// HANDWRITTEN: This file is a temporary implementation placeholder. All exports
// will be replaced by code generated from IR bodies once implemented. Do not
// add new functionality here — implement it in the appropriate runtime_bodies.rs
// (or equivalent source-engine registration file) instead.

/** System queries — network, clipboard. */

/** Whether the browser believes a network connection is available. */
// HANDWRITTEN
export function isNetworkConnected(): boolean {
  return navigator.onLine;
}

/**
 * Write text to the system clipboard asynchronously.
 */
// HANDWRITTEN
export function writeClipboard(text: string): void {
  void navigator.clipboard.writeText(text);
}
