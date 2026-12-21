export interface Picture {
  width: number;
  height: number;
  /** Bytes per row of B, G, R, X. */
  stride: number;
}

/** Draws the phone's picture on one canvas, scaled to the canvas's size. */
export interface Surface {
  /** Rows [y0, y1) of `pixels` changed; `pixels` is the whole picture. */
  upload(pixels: Uint8Array<ArrayBuffer>, y0: number, y1: number): void;
  draw(): void;
  close(): void;
}

/** Null (or a rejection) when this browser cannot. `onLost`: it stopped working, for good. */
export type OpenSurface = (canvas: HTMLCanvasElement, picture: Picture, onLost: () => void) => Promise<Surface | null>;

/*
 * How both shaders scale: a pixel of the canvas is the mean of the part of the
 * picture it covers, at least one pixel wide. Smaller than 1:1 that loses no
 * line and does not shimmer, at 1:1 it is the picture itself, and larger it is
 * plain linear filtering.
 */
