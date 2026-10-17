// HANDWRITTEN: This file is a temporary implementation placeholder. All exports
// will be replaced by code generated from IR bodies once implemented. Do not
// add new functionality here — implement it in the appropriate runtime_bodies.rs
// (or equivalent source-engine registration file) instead.

/** GML drawing state. */

import { Colors, HAligns, VAligns } from "./color";

// HANDWRITTEN
export class DrawState {
  alpha = 1;
  config: { color: number; valign: number; halign: number } = {
    color: Colors.c_white as number,
    valign: VAligns.fa_top as number,
    halign: HAligns.fa_left as number,
  };
}
