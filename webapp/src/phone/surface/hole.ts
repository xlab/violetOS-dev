/**
 * Where the phone's picture lets the layer behind it through (docs/specs/gpu.md 6): the pixels [x0, x1) by [y0, y1) of
 * the phone's screen, as far as they are transparent.
 */
export interface Hole {
  x0: number;
  y0: number;
  x1: number;
  y1: number;
}

/** Words of the record that the graphics chip's worker keeps. The page compares the place itself, so it does not matter
 *  that the place may be half written: the next look finds the rest. */
const WORD = {visible: 1, x: 2, y: 3, width: 4, height: 5} as const;

/** Null while no layer shows, or one that is outside of the screen. */
export function holeIn(scene: Int32Array, width: number, height: number): Hole | null {
  if (Atomics.load(scene, WORD.visible) !== 1) return null;
  const [x, y] = [Atomics.load(scene, WORD.x), Atomics.load(scene, WORD.y)];
  const x0 = Math.max(0, x);
  const y0 = Math.max(0, y);
  const x1 = Math.min(width, x + Atomics.load(scene, WORD.width));
  const y1 = Math.min(height, y + Atomics.load(scene, WORD.height));
  return x0 < x1 && y0 < y1 ? {x0, y0, x1, y1} : null;
}

export function sameHole(a: Hole | null, b: Hole | null): boolean {
  if (!a || !b) return a === b;
  return a.x0 === b.x0 && a.y0 === b.y0 && a.x1 === b.x1 && a.y1 === b.y1;
}
