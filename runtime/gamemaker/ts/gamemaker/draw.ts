// HANDWRITTEN: This file is a temporary implementation placeholder. All exports
// will be replaced by code generated from IR bodies once implemented. Do not
// add new functionality here — implement it in the appropriate runtime_bodies.rs
// (or equivalent source-engine registration file) instead.

/** GML drawing functions — sprites, text, primitives. */

import type { GameRuntime } from "./runtime";
import { Colors, HAligns, VAligns, gmlColorToCss } from "./color";

/** Shape of a single font glyph, matching the FontGlyph interface emitted by the GML backend. */
interface FontGlyph {
  char: number;
  frame: { x: number; y: number; width: number; height: number };
  shift: number;
  offset: number;
}

/** Texture region descriptor, matching the Texture interface emitted by the GML backend. */
interface TextureInfo {
  src: { x: number; y: number; w: number; h: number };
  dest: { w: number; h: number };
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

// HANDWRITTEN
export function createDrawAPI(rt: GameRuntime) {
  const draw = rt._draw;

  // ---- Helpers ----

  function getFontLookup(fontIdx: number): Map<number, FontGlyph> {
    throw new Error("gamemaker runtime: getFontLookup requires the sprite/texture/font/room data that the frontend no longer emits");
  }

  function wrapLines(lines: string[], lookup: Map<number, FontGlyph>, maxWidth: number): void {
    for (let i = 0; i < lines.length; i++) {
      const line = lines[i]!;
      let j = 0;
      let width = 0;
      for (; j < line.length; j++) {
        const g = lookup.get(line.charCodeAt(j));
        if (!g) throw new Error(`wrapLines: font has no glyph for character code ${line.charCodeAt(j)}`);
        width += g.shift;
        if (width > maxWidth) {
          let breakAt = j;
          while (breakAt > 0 && line[breakAt] !== " ") breakAt--;
          if (breakAt === 0) break;
          lines[i] = line.slice(0, breakAt);
          lines.splice(i + 1, 0, line.slice(breakAt + 1));
          break;
        }
      }
    }
  }

  function getCachedColorFont(
    fontIdx: number, color: number,
    sheet: CanvasImageSource, tex: TextureInfo,
  ): ImageBitmap | null {
    if (!draw.colorFontCache[fontIdx]) draw.colorFontCache[fontIdx] = new Map();
    const cached = draw.colorFontCache[fontIdx]!.get(color);
    if (cached) return cached;

    const tc = rt._gfx.tcanvas;
    const tcx = rt._gfx.tctx;
    const w = "width" in sheet ? (sheet as { width: number }).width : tex.src.w;
    const h = "height" in sheet ? (sheet as { height: number }).height : tex.src.h;
    tc.width = w;
    tc.height = h;
    tcx.clearRect(0, 0, w, h);
    tcx.drawImage(
      sheet, tex.src.x, tex.src.y, tex.src.w, tex.src.h,
      0, 0, tex.dest.w, tex.dest.h,
    );
    const imageData = tcx.getImageData(0, 0, tex.src.w, tex.src.h);
    const data = imageData.data;
    const r = color & 0xff;
    const g = (color >> 8) & 0xff;
    const b = color >> 16;
    // Separate loops per channel — empirically ~3x faster than one interleaved loop
    // (observed ca. 2020; likely JIT vectorization; probably still holds, probably doesn't hurt)
    for (let i = 0; i < data.length; i += 4) data[i] = data[i]! * r / 255;
    for (let i = 1; i < data.length; i += 4) data[i] = data[i]! * g / 255;
    for (let i = 2; i < data.length; i += 4) data[i] = data[i]! * b / 255;
    tcx.clearRect(0, 0, w, h);
    tcx.putImageData(imageData, 0, 0);
    if ("transferToImageBitmap" in tc) {
      const bm = (tc as OffscreenCanvas).transferToImageBitmap();
      draw.colorFontCache[fontIdx]!.set(color, bm);
      return bm;
    }
    return null;
  }

  // ---- Draw config setters ----

  function draw_set_color(color: number): void { draw.config.color = color; }
  function draw_set_font(font: number): void { draw.config.font = font; }
  function draw_set_halign(halign: number): void { draw.config.halign = halign; }
  function draw_set_valign(valign: number): void { draw.config.valign = valign; }

  function draw_set_alpha(alpha: number): void { draw.alpha = alpha; }
  function draw_get_alpha(): number { return draw.alpha; }
  function draw_get_colour(): number { return draw.config.color; }

  // ---- Sprite drawing ----

  function drawSprite(
    spriteIndex: number, imageIndex: number, x: number, y: number,
    opts?: { image_alpha?: number; image_xscale?: number; image_yscale?: number },
  ): void {
    throw new Error("gamemaker runtime: drawSprite requires the sprite/texture/font/room data that the frontend no longer emits");
  }

  function draw_sprite(spriteIndex: number, imageIndex: number, x: number, y: number): void {
    drawSprite(spriteIndex, imageIndex, x, y);
  }

  function draw_sprite_ext(
    spriteIndex: number, imageIndex: number, x: number, y: number,
    xscale: number, yscale: number, rot: number, _color: number, alpha: number,
  ): void {
    throw new Error("gamemaker runtime: draw_sprite_ext requires the sprite/texture/font/room data that the frontend no longer emits");
  }

  function draw_self(): void {}

  function sprite_get_width(spriteIndex: number): number {
    throw new Error("gamemaker runtime: sprite_get_width requires the sprite/texture/font/room data that the frontend no longer emits");
  }

  function sprite_get_height(spriteIndex: number): number {
    throw new Error("gamemaker runtime: sprite_get_height requires the sprite/texture/font/room data that the frontend no longer emits");
  }

  // ---- Text drawing ----

  function draw_text(x: number, y: number, text: string): void {
    throw new Error("gamemaker runtime: draw_text requires the sprite/texture/font/room data that the frontend no longer emits");
  }

  function draw_text_ext(x: number, y: number, text: string, sep: number, w: number): void {
    const old = draw.config.ext;
    draw.config.ext = { sep, w };
    draw_text(x, y, text);
    draw.config.ext = old;
  }

  function draw_text_color(
    x: number, y: number, text: string,
    c1: number, _c2: number, _c3: number, _c4: number, alpha: number,
  ): void {
    const oldColor = draw.config.color;
    const oldAlpha = draw.alpha;
    draw.config.color = c1;
    draw.alpha = alpha;
    draw_text(x, y, text);
    draw.config.color = oldColor;
    draw.alpha = oldAlpha;
  }

  function draw_text_transformed(
    x: number, y: number, text: string,
    xscale: number, yscale: number, angle: number,
  ): void {
    const ctx = rt._gfx.ctx;
    ctx.save();
    ctx.translate(x, y);
    ctx.scale(xscale, yscale);
    if (angle !== 0) ctx.rotate(-angle * Math.PI / 180);
    draw_text(0, 0, text);
    ctx.restore();
  }

  function draw_text_ext_color(
    x: number, y: number, text: string, sep: number, w: number,
    c1: number, _c2: number, _c3: number, _c4: number, alpha: number,
  ): void {
    const oldColor = draw.config.color;
    const oldAlpha = draw.alpha;
    const oldExt = draw.config.ext;
    draw.config.color = c1;
    draw.alpha = alpha;
    draw.config.ext = { sep, w };
    draw_text(x, y, text);
    draw.config.color = oldColor;
    draw.alpha = oldAlpha;
    draw.config.ext = oldExt;
  }

  function draw_text_ext_transformed(
    x: number, y: number, text: string, sep: number, w: number,
    xscale: number, yscale: number, angle: number,
  ): void {
    const ctx = rt._gfx.ctx;
    const oldExt = draw.config.ext;
    draw.config.ext = { sep, w };
    ctx.save();
    ctx.translate(x, y);
    ctx.scale(xscale, yscale);
    if (angle !== 0) ctx.rotate(-angle * Math.PI / 180);
    draw_text(0, 0, text);
    ctx.restore();
    draw.config.ext = oldExt;
  }

  function draw_text_transformed_color(
    x: number, y: number, text: string,
    xscale: number, yscale: number, angle: number,
    c1: number, _c2: number, _c3: number, _c4: number, alpha: number,
  ): void {
    const ctx = rt._gfx.ctx;
    const oldColor = draw.config.color;
    const oldAlpha = draw.alpha;
    draw.config.color = c1;
    draw.alpha = alpha;
    ctx.save();
    ctx.translate(x, y);
    ctx.scale(xscale, yscale);
    if (angle !== 0) ctx.rotate(-angle * Math.PI / 180);
    draw_text(0, 0, text);
    ctx.restore();
    draw.config.color = oldColor;
    draw.alpha = oldAlpha;
  }

  function draw_text_ext_transformed_color(
    x: number, y: number, text: string, sep: number, w: number,
    xscale: number, yscale: number, angle: number,
    c1: number, _c2: number, _c3: number, _c4: number, alpha: number,
  ): void {
    const ctx = rt._gfx.ctx;
    const oldColor = draw.config.color;
    const oldAlpha = draw.alpha;
    const oldExt = draw.config.ext;
    draw.config.color = c1;
    draw.alpha = alpha;
    draw.config.ext = { sep, w };
    ctx.save();
    ctx.translate(x, y);
    ctx.scale(xscale, yscale);
    if (angle !== 0) ctx.rotate(-angle * Math.PI / 180);
    draw_text(0, 0, text);
    ctx.restore();
    draw.config.color = oldColor;
    draw.alpha = oldAlpha;
    draw.config.ext = oldExt;
  }

  function string_height_ext(text: string, sep: number, w: number): number {
    throw new Error("gamemaker runtime: string_height_ext requires the sprite/texture/font/room data that the frontend no longer emits");
  }

  // ---- Rectangle drawing ----

  function draw_rectangle(x1: number, y1: number, x2: number, y2: number, outline: boolean): void {
    const ctx = rt._gfx.ctx;
    const css = gmlColorToCss(draw.config.color);
    if (outline) {
      ctx.strokeStyle = css;
      ctx.strokeRect(x1, y1, x2 - x1 + 1, y2 - y1 + 1);
    } else {
      ctx.fillStyle = css;
      ctx.fillRect(x1, y1, x2 - x1 + 1, y2 - y1 + 1);
    }
  }

  function draw_set_ext(sep: number, w: number): void {
    draw.config.ext = { sep, w };
  }

  return {
    drawSprite, draw_sprite, draw_sprite_ext, draw_self,
    sprite_get_width, sprite_get_height,
    draw_text, draw_text_ext, draw_text_color, draw_text_transformed,
    draw_text_ext_color, draw_text_ext_transformed,
    draw_text_transformed_color, draw_text_ext_transformed_color,
    string_height_ext,
    draw_rectangle,
    draw_set_color, draw_set_font, draw_set_halign, draw_set_valign,
    draw_set_alpha, draw_get_alpha, draw_get_colour,
    draw_set_ext,
  };
}
