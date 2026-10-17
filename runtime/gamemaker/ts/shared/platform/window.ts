// HANDWRITTEN: This file is a temporary implementation placeholder. All exports
// will be replaced by code generated from IR bodies once implemented. Do not
// add new functionality here — implement it in the appropriate runtime_bodies.rs
// (or equivalent source-engine registration file) instead.

/** Window and display platform — size, fullscreen, URL launch. */

/** Visible viewport width in CSS pixels. */
// HANDWRITTEN
export function displayWidth(): number {
  return window.innerWidth;
}

/** Visible viewport height in CSS pixels. */
// HANDWRITTEN
export function displayHeight(): number {
  return window.innerHeight;
}

/** Open a URL in a new browser tab. */
// HANDWRITTEN
export function openUrl(url: string): void {
  window.open(url, "_blank");
}

/** Attempt to close the browser window/tab. */
// HANDWRITTEN
export function closeWindow(): void {
  window.close();
}

/** Request the browser to enter fullscreen mode. */
// HANDWRITTEN
export function requestFullscreen(): void {
  void document.documentElement.requestFullscreen();
}

/** Exit fullscreen mode. */
// HANDWRITTEN
export function exitFullscreen(): void {
  void document.exitFullscreen();
}

/** Set the browser tab/window title. */
// HANDWRITTEN
export function setWindowTitle(title: string): void {
  document.title = title;
}

/** Whether the document currently has keyboard/input focus. */
// HANDWRITTEN
export function windowHasFocus(): boolean {
  return document.hasFocus();
}

/**
 * Trigger a browser file download from a data URL.
 */
// HANDWRITTEN
export function downloadDataUrl(dataUrl: string, filename: string): void {
  const a = document.createElement("a");
  a.href = dataUrl;
  a.download = filename;
  a.click();
}
