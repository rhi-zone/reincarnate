// HANDWRITTEN: This file is a temporary implementation placeholder. All exports
// will be replaced by code generated from IR bodies once implemented. Do not
// add new functionality here — implement it in the appropriate runtime_bodies.rs
// (or equivalent source-engine registration file) instead.

/** Browser gamepad queries. */

function requireGamepad(fn: string, device: number): Gamepad {
  const gp = navigator.getGamepads()[device];
  if (!gp) throw new Error(`${fn}: no gamepad in slot ${device}`);
  return gp;
}

// HANDWRITTEN
export function deviceConnected(device: number): boolean {
  const gp = navigator.getGamepads()[device];
  return gp != null && gp.connected;
}

// HANDWRITTEN
export function deviceDescription(device: number): string {
  return requireGamepad("deviceDescription", device).id;
}

// HANDWRITTEN
export function deviceCount(): number {
  return navigator.getGamepads().filter(g => g != null).length;
}
