// HANDWRITTEN: This file is a temporary implementation placeholder. All exports
// will be replaced by code generated from IR bodies once implemented. Do not
// add new functionality here — implement it in the appropriate runtime_bodies.rs
// (or equivalent source-engine registration file) instead.

/** GML input state — mouse, keyboard. */

interface ButtonState { pressed: boolean; released: boolean; held: boolean; }

/** Look up a GML mouse button (1-based). Throws for buttons that are not tracked. */
// HANDWRITTEN
export function mouseButton(input: InputState, button: number): ButtonState {
  const b = input.mouse.buttons[button - 1];
  if (b === undefined) throw new Error(`mouse button ${button} is not tracked`);
  return b;
}

// HANDWRITTEN
export class InputState {
  mouse = {
    x: 0,
    y: 0,
    buttons: [
      { pressed: false, released: false, held: false }, // mb_left (GML 1)
      { pressed: false, released: false, held: false }, // mb_right (GML 2)
      { pressed: false, released: false, held: false }, // mb_middle (GML 3)
    ] as ButtonState[],
    wheelUp: false,
    wheelDown: false,
  };
  domButtonMap = [0, 2, 1];
  keyboard_string = "";
  keysDown = new Set<number>();
  keysPressed = new Set<number>();
  keysReleased = new Set<number>();
}

