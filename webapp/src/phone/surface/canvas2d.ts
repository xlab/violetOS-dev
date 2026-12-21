import type {OpenSurface} from './surface';

export const openCanvas2d: OpenSurface = async (canvas, {width, height, stride}, onLost) => {
  const context = canvas.getContext('2d', {alpha: false});
  const picture = document.createElement('canvas');
  Object.assign(picture, {width, height});
  const pictureContext = picture.getContext('2d', {alpha: false});
  if (!context || !pictureContext) return null;
  const image = new ImageData(width, height);
  const rgba = new Uint32Array(image.data.buffer);
  canvas.addEventListener('contextlost', onLost, {once: true});

  return {
    upload(pixels, y0, y1) {
      const bgrx = new Uint32Array(pixels.buffer, pixels.byteOffset, pixels.byteLength >> 2);
      for (let y = y0; y < y1; y++) {
        const [from, to] = [y * (stride >> 2), y * width];
        for (let x = 0; x < width; x++) {
          const pixel = bgrx[from + x];
          rgba[to + x] = 0xff00_0000 | ((pixel & 0xff) << 16) | (pixel & 0xff00) | ((pixel >> 16) & 0xff);
        }
      }
      pictureContext.putImageData(image, 0, 0, 0, y0, width, y1 - y0);
    },
    draw() {
      context.imageSmoothingQuality = 'high';
      context.drawImage(picture, 0, 0, canvas.width, canvas.height);
    },
    close: () => canvas.removeEventListener('contextlost', onLost),
  };
};
