import {sameHole, type Hole} from './hole';
import type {OpenSurface} from './surface';

export const openCanvas2d: OpenSurface = async (canvas, {width, height, stride}, onLost, clear) => {
  const context = canvas.getContext('2d', {alpha: clear});
  const picture = document.createElement('canvas');
  Object.assign(picture, {width, height});
  const pictureContext = picture.getContext('2d', {alpha: clear});
  if (!context || !pictureContext) return null;
  const image = new ImageData(width, height);
  const rgba = new Uint32Array(image.data.buffer);
  let bgra = new Uint32Array(0);
  let hole: Hole | null = null;
  canvas.addEventListener('contextlost', onLost, {once: true});

  function convert(y0: number, y1: number): void {
    for (let y = y0; y < y1; y++) {
      const [from, to] = [y * (stride >> 2), y * width];
      for (let x = 0; x < width; x++) {
        const pixel = bgra[from + x];
        rgba[to + x] = 0xff00_0000 | ((pixel & 0xff) << 16) | (pixel & 0xff00) | ((pixel >> 16) & 0xff);
      }
      if (hole && y >= hole.y0 && y < hole.y1) {
        for (let x = hole.x0; x < hole.x1; x++) if (bgra[from + x] < 0xff00_0000) rgba[to + x] = unmixed(bgra[from + x]);
      }
    }
    pictureContext!.putImageData(image, 0, 0, 0, y0, width, y1 - y0);
  }

  return {
    kind: clear ? 'clear' : 'opaque',
    upload(pixels, y0, y1) {
      bgra = new Uint32Array(pixels.buffer, pixels.byteOffset, pixels.byteLength >> 2);
      convert(y0, y1);
    },
    draw(next) {
      if (!sameHole(hole, next)) {
        const [before, now] = [hole ?? next!, next ?? hole!];
        hole = next;
        convert(Math.min(before.y0, now.y0), Math.max(before.y1, now.y1));
      }
      context.imageSmoothingQuality = 'high';
      if (clear) context.globalCompositeOperation = 'copy';
      context.drawImage(picture, 0, 0, canvas.width, canvas.height);
    },
    close: () => canvas.removeEventListener('contextlost', onLost),
  };
};

/** ImageData is not premultiplied, the phone's pixels are (surface.ts). B, G, R, A to R, G, B, A. */
export function unmixed(pixel: number): number {
  const alpha = pixel >>> 24;
  if (!alpha) return 0;
  const color = (shift: number) => Math.min(255, Math.round((((pixel >>> shift) & 0xff) * 255) / alpha));
  return ((alpha << 24) | (color(0) << 16) | (color(8) << 8) | color(16)) >>> 0;
}
