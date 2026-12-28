import type {FrameSource, LayerPicture} from '../types';

/** The screen as R, G, B, 255, with the layer where the phone's pixels let it through. Copies again when the phone drew
 *  meanwhile, but not for ever. */
export function readPixels(
  {buffer, pixels, record, width, height, stride}: FrameSource,
  layer: LayerPicture | null = null,
): Uint8ClampedArray<ArrayBuffer> {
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
  if (layer) putBehind(out, width, height, layer);
  for (let i = 0; i < out.length; i++) {
    const bgrx = out[i];
    out[i] = ((bgrx & 0xff) << 16) | (bgrx & 0xff00) | ((bgrx >>> 16) & 0xff) | 0xff00_0000;
  }
  return new Uint8ClampedArray(out.buffer);
}

/** The same sum as the browser's for the two canvases (docs/specs/gpu.md 6). A colour that is brighter than its alpha
 *  allows is the ground's, for a phone without a layer. */
function putBehind(screen: Uint32Array, width: number, height: number, layer: LayerPicture): void {
  const {data} = layer;
  for (let y = Math.max(0, layer.y); y < Math.min(height, layer.y + layer.height); y++) {
    for (let x = Math.max(0, layer.x); x < Math.min(width, layer.x + layer.width); x++) {
      const pixel = screen[y * width + x];
      const alpha = pixel >>> 24;
      if (alpha === 255) continue;
      const from = ((y - layer.y) * layer.width + x - layer.x) * 4;
      const mixed = (shift: number, behind: number) =>
        (Math.min((pixel >>> shift) & 0xff, alpha) + Math.round((behind * (255 - alpha)) / 255)) << shift;
      screen[y * width + x] = mixed(0, data[from + 2]) | mixed(8, data[from + 1]) | mixed(16, data[from]);
    }
  }
}

export async function screenshot(source: FrameSource): Promise<Blob> {
  const canvas = new OffscreenCanvas(source.width, source.height);
  const context = canvas.getContext('2d');
  if (!context) throw new Error('This browser gives no 2D canvas.');
  const layer = (await source.layer?.read()) ?? null;
  context.putImageData(new ImageData(readPixels(source, layer), source.width, source.height), 0, 0);
  return canvas.convertToBlob({type: 'image/png'});
}
