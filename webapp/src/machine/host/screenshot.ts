import type {FrameSource} from '../types';

/** The screen as R, G, B, 255. Copies again when the phone drew meanwhile, but not for ever. */
export function readPixels({buffer, pixels, record, width, height, stride}: FrameSource): Uint8ClampedArray<ArrayBuffer> {
  const seq = new Int32Array(buffer, record + 12, 1);
  const screen = new Uint32Array(buffer, pixels, (stride / 4) * height);
  const out = new Uint32Array(width * height);
  for (let round = 0; round < 3; round++) {
    const before = Atomics.load(seq, 0);
    for (let y = 0; y < height; y++) {
      out.set(screen.subarray((y * stride) / 4, (y * stride) / 4 + width), y * width);
    }
    if (Atomics.load(seq, 0) === before) break;
  }
  for (let i = 0; i < out.length; i++) {
    const bgrx = out[i];
    out[i] = ((bgrx & 0xff) << 16) | (bgrx & 0xff00) | ((bgrx >>> 16) & 0xff) | 0xff00_0000;
  }
  return new Uint8ClampedArray(out.buffer);
}

export async function screenshot(source: FrameSource): Promise<Blob> {
  const canvas = new OffscreenCanvas(source.width, source.height);
  const context = canvas.getContext('2d');
  if (!context) throw new Error('This browser gives no 2D canvas.');
  context.putImageData(new ImageData(readPixels(source), source.width, source.height), 0, 0);
  return canvas.convertToBlob({type: 'image/png'});
}
