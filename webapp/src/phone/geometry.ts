import {SCREEN_HEIGHT, SCREEN_WIDTH} from '../machine/types';

export const clamp = (value: number, low: number, high: number) => Math.min(Math.max(value, low), high);

export type Point = readonly [x: number, y: number];

/** A point of the page to a guest pixel. Outside the screen it stops at the edge. */
export function toGuest(clientX: number, clientY: number, box: Pick<DOMRect, 'left' | 'top' | 'width' | 'height'>): Point {
  const along = (at: number, length: number, pixels: number) =>
    Math.min(pixels - 1, Math.trunc(clamp(length > 0 ? at / length : 0, 0, 1) * pixels));
  return [along(clientX - box.left, box.width, SCREEN_WIDTH), along(clientY - box.top, box.height, SCREEN_HEIGHT)];
}

/** Where the second finger of an Option-drag is: across the centre of the screen. */
export const mirrored = ([x, y]: Point): Point => [SCREEN_WIDTH - 1 - x, SCREEN_HEIGHT - 1 - y];

const SHAPE = SCREEN_WIDTH / SCREEN_HEIGHT;

/** Whether the picture is stretched over the whole of a display this large. Without a
 *  choice it is where nobody minds: a very different shape would look broken. */
export function fills(width: number, height: number, choice: boolean | null): boolean {
  if (width >= height) return false;
  const stretch = width / height / SHAPE;
  return choice ?? (stretch >= 0.75 && stretch <= 1.45);
}
