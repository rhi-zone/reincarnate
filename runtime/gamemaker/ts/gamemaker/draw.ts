// HANDWRITTEN: This file is a temporary implementation placeholder. All exports
// will be replaced by code generated from IR bodies once implemented. Do not
// add new functionality here — implement it in the appropriate runtime_bodies.rs
// (or equivalent source-engine registration file) instead.

/** GML drawing state. */

import { Colors, HAligns, VAligns } from "./color";

/** Shape of a single font glyph, matching the FontGlyph interface emitted by the GML backend. */
interface FontGlyph {
  char: number;
  frame: { x: number; y: number; width: number; height: number };
  shift: number;
  offset: number;
}

// HANDWRITTEN
export class DrawState {
  alpha = 1;
  config: { color: number; font: number; valign: number; halign: number; ext: { sep: number; w: number }; transform: { xscale: number; yscale: number; angle: number } } = {
    color: Colors.c_white as number,
    font: 0,
    valign: VAligns.fa_top as number,
    halign: HAligns.fa_left as number,
    ext: { sep: -1, w: -1 },
    transform: { xscale: 1, yscale: 1, angle: 0 },
  };
  fontLookups: Map<number, FontGlyph>[] = [];
  colorFontCache: Map<number, ImageBitmap>[] = [];
  // Current vertex-buffer color/alpha (updated by vertex_colour)
  _vbufColor = 0xffffff;
  _vbufAlpha = 1;
}

