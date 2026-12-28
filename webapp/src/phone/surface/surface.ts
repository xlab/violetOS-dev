import type {Hole} from './hole';

export interface Picture {
  width: number;
  height: number;
  /** Bytes per row of B, G, R, A. */
  stride: number;
}

/** Draws the phone's picture on one canvas, scaled to the canvas's size. */
export interface Surface {
  /** What its canvas can be. A context keeps its kind for good, and an opaque canvas costs the browser less. */
  kind: 'opaque' | 'clear' | 'both';
  /** Rows [y0, y1) of `pixels` changed; `pixels` is the whole picture. It is the same array each time, and draw() may
   *  look at it again. */
  upload(pixels: Uint8Array<ArrayBuffer>, y0: number, y1: number): void;
  /** In the hole a pixel's alpha counts: what lies behind the canvas shows there. An 'opaque' surface never gets one. */
  draw(hole: Hole | null): void;
  close(): void;
}

/** Null (or a rejection) when this browser cannot. `onLost`: it stopped working, for good. `clear`: a surface that can
 *  draw holes; without it one for the picture alone. */
export type OpenSurface = (canvas: HTMLCanvasElement, picture: Picture, onLost: () => void, clear: boolean) => Promise<Surface | null>;

/*
 * How both shaders scale: a pixel of the canvas is the mean of the part of the
 * picture it covers, at least one pixel wide. Smaller than 1:1 that loses no
 * line and does not shimmer, at 1:1 it is the picture itself, and larger it is
 * plain linear filtering.
 *
 * In a hole that is the mean of the alpha too, and colours are premultiplied. A
 * colour brighter than its alpha allows is the ground's, for a phone without a
 * layer: it counts as much as the alpha does, so nothing of it is left at 0.
 */
