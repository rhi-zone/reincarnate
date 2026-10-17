// HANDWRITTEN: This file is a temporary implementation placeholder. All exports
// will be replaced by code generated from IR bodies once implemented. Do not
// add new functionality here — implement it in the appropriate runtime_bodies.rs
// (or equivalent source-engine registration file) instead.

/** GML math state — the seedable PRNG — and the math functions imported by name. */

// ---- Seedable PRNG (xorshift128) ----

// HANDWRITTEN
export class XorGen {
  x: number[];
  i: number;

  constructor(seed: number) {
    this.x = [];
    this.i = 0;

    if (seed === (seed | 0)) {
      this.x[0] = seed;
    }
    while (this.x.length < 8) this.x.push(0);
    let found = false;
    for (let j = 0; j < 8; j++) {
      if (this.x[j] !== 0) { found = true; break; }
    }
    if (!found) this.x[7] = -1;

    // Warm up
    for (let j = 0; j < 256; j++) this.next();
  }

  next(): number {
    const X = this.x;
    let i = this.i;
    let t = X[i]!; t ^= (t >>> 7);
    let v = t ^ (t << 24);
    t = X[(i + 1) & 7]!; v ^= t ^ (t >>> 10);
    t = X[(i + 3) & 7]!; v ^= t ^ (t >>> 3);
    t = X[(i + 4) & 7]!; v ^= t ^ (t << 7);
    t = X[(i + 7) & 7]!; t = t ^ (t << 13); v ^= t ^ (t << 9);
    X[i] = v;
    this.i = (i + 1) & 7;
    return v;
  }
}

// PRNG constants (used by the random functions)
// HANDWRITTEN
export const _UINT32_MAX = 4294967295;
// HANDWRITTEN
export const _UINT32_OFFSET = 2147483648;

// HANDWRITTEN
export class MathState {
  prng = new XorGen(0);
}

// ---- Standard math (pure — no runtime needed) ----

// HANDWRITTEN
export function median(...nums: number[]): number {
  const sorted = nums.slice().sort((a, b) => a - b);
  const mid = sorted.length >> 1;
  return sorted.length % 2 === 0 ? (sorted[mid - 1]! + sorted[mid]!) / 2 : sorted[mid]!;
}

