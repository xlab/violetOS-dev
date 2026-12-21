// @vitest-environment node
import {expect, test} from 'vitest';
import {readPixels} from './screenshot';

test('turns B, G, R, X rows with a stride into opaque R, G, B, A', () => {
  const buffer = new SharedArrayBuffer(16 + 2 * 12 + 32);
  const bytes = new Uint8Array(buffer);
  bytes.set([1, 2, 3, 0, 4, 5, 6, 9, 99, 99, 99, 99, 7, 8, 9, 0, 255, 254, 253, 0], 16);
  const image = readPixels({buffer, pixels: 16, record: 40, width: 2, height: 2, stride: 12});
  expect([...image]).toEqual([3, 2, 1, 255, 6, 5, 4, 255, 9, 8, 7, 255, 253, 254, 255, 255]);
});
