// Sizes of what WebGL 2 stores and takes.

/** Bytes that a pixel of an internal format takes on the chip. Three channels take the room of four. */
const STORED = new Map<number, number>([
  [0x8229, 1], [0x8f94, 1], [0x8231, 1], [0x8232, 1], // R8, R8_SNORM, R8I, R8UI
  [0x822b, 2], [0x8f95, 2], [0x8237, 2], [0x8238, 2], // RG8, RG8_SNORM, RG8I, RG8UI
  [0x8051, 4], [0x8f96, 4], [0x8c41, 4], [0x8d8f, 4], [0x8d7d, 4], // RGB8, RGB8_SNORM, SRGB8, RGB8I, RGB8UI
  [0x8058, 4], [0x8f97, 4], [0x8c43, 4], [0x8d8e, 4], [0x8d7c, 4], // RGBA8, RGBA8_SNORM, SRGB8_ALPHA8, RGBA8I, RGBA8UI
  [0x8d62, 2], [0x8056, 2], [0x8057, 2], // RGB565, RGBA4, RGB5_A1
  [0x8059, 4], [0x906f, 4], [0x8c3a, 4], [0x8c3d, 4], // RGB10_A2, RGB10_A2UI, R11F_G11F_B10F, RGB9_E5
  [0x822d, 2], [0x8233, 2], [0x8234, 2], // R16F, R16I, R16UI
  [0x822f, 4], [0x8239, 4], [0x823a, 4], // RG16F, RG16I, RG16UI
  [0x881b, 8], [0x8d89, 8], [0x8d77, 8], // RGB16F, RGB16I, RGB16UI
  [0x881a, 8], [0x8d88, 8], [0x8d76, 8], // RGBA16F, RGBA16I, RGBA16UI
  [0x822e, 4], [0x8235, 4], [0x8236, 4], // R32F, R32I, R32UI
  [0x8230, 8], [0x823b, 8], [0x823c, 8], // RG32F, RG32I, RG32UI
  [0x8815, 16], [0x8d83, 16], [0x8d71, 16], // RGB32F, RGB32I, RGB32UI
  [0x8814, 16], [0x8d82, 16], [0x8d70, 16], // RGBA32F, RGBA32I, RGBA32UI
  [0x81a5, 2], [0x81a6, 4], [0x8cac, 4], // DEPTH_COMPONENT16, 24, 32F
  [0x88f0, 4], [0x8cad, 8], [0x8d48, 1], // DEPTH24_STENCIL8, DEPTH32F_STENCIL8, STENCIL_INDEX8
]);

export function storedBytes(internalFormat: number): number | undefined {
  return STORED.get(internalFormat);
}

const CHANNELS = new Map<number, number>([
  [0x1903, 1], [0x8d94, 1], [0x1902, 1], // RED, RED_INTEGER, DEPTH_COMPONENT
  [0x8227, 2], [0x8228, 2], // RG, RG_INTEGER
  [0x1907, 3], [0x8d98, 3], // RGB, RGB_INTEGER
  [0x1908, 4], [0x8d99, 4], // RGBA, RGBA_INTEGER
]);

/** How WebGL wants to be given the pixels of a type. */
export type View = 'i8' | 'u8' | 'i16' | 'u16' | 'i32' | 'u32' | 'f32';

const TYPES = new Map<number, {view: View; bytes: number}>([
  [0x1400, {view: 'i8', bytes: 1}],
  [0x1401, {view: 'u8', bytes: 1}],
  [0x1402, {view: 'i16', bytes: 2}],
  [0x1403, {view: 'u16', bytes: 2}],
  [0x1404, {view: 'i32', bytes: 4}],
  [0x1405, {view: 'u32', bytes: 4}],
  [0x1406, {view: 'f32', bytes: 4}],
  [0x140b, {view: 'u16', bytes: 2}], // HALF_FLOAT
]);

const PACKED = new Map<number, {view: View; bytes: number; formats: number[]}>([
  [0x8363, {view: 'u16', bytes: 2, formats: [0x1907]}], // UNSIGNED_SHORT_5_6_5
  [0x8033, {view: 'u16', bytes: 2, formats: [0x1908]}], // UNSIGNED_SHORT_4_4_4_4
  [0x8034, {view: 'u16', bytes: 2, formats: [0x1908]}], // UNSIGNED_SHORT_5_5_5_1
  [0x8368, {view: 'u32', bytes: 4, formats: [0x1908, 0x8d99]}], // UNSIGNED_INT_2_10_10_10_REV
  [0x8c3b, {view: 'u32', bytes: 4, formats: [0x1907]}], // UNSIGNED_INT_10F_11F_11F_REV
  [0x8c3e, {view: 'u32', bytes: 4, formats: [0x1907]}], // UNSIGNED_INT_5_9_9_9_REV
  [0x84fa, {view: 'u32', bytes: 4, formats: [0x84f9]}], // UNSIGNED_INT_24_8, DEPTH_STENCIL
]);

/** The pixels of an upload, or null for a format and a type that do not belong together. `element`: bytes of one entry of the view. */
export function pixelLayout(format: number, type: number): {view: View; element: number; pixel: number} | null {
  const packed = PACKED.get(type);
  if (packed) return packed.formats.includes(format) ? {view: packed.view, element: packed.bytes, pixel: packed.bytes} : null;
  const [channels, plain] = [CHANNELS.get(format), TYPES.get(type)];
  return channels && plain ? {view: plain.view, element: plain.bytes, pixel: channels * plain.bytes} : null;
}
