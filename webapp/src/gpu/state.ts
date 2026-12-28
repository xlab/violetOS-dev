// WebGL's state, set only when something is drawn. Every submission begins with the state of a new context and most of them set
// the same things again, so what is wanted and what WebGL has are kept apart, and only the difference is sent.

export const ARRAY_BUFFER = 0x8892;
export const ELEMENT_ARRAY_BUFFER = 0x8893;
export const UNIFORM_BUFFER = 0x8a11;
export const READ_FRAMEBUFFER = 0x8ca8;
export const DRAW_FRAMEBUFFER = 0x8ca9;
export const TEXTURE_2D = 0x0de1;
const TEXTURE0 = 0x84c0;
const FRONT = 0x404;
const BACK = 0x405;

/** The capabilities of WebGL 2, by the bit that stands for them here. */
const CAPABILITIES = [
  0x0be2, // BLEND
  0x0b44, // CULL_FACE
  0x0b71, // DEPTH_TEST
  0x0bd0, // DITHER
  0x8037, // POLYGON_OFFSET_FILL
  0x809e, // SAMPLE_ALPHA_TO_COVERAGE
  0x80a0, // SAMPLE_COVERAGE
  0x0c11, // SCISSOR_TEST
  0x0b90, // STENCIL_TEST
  0x8c89, // RASTERIZER_DISCARD
];
export const BLEND = 1;
export const CULL = 2;
export const DEPTH_TEST = 4;
const DITHER = 8;
export const OFFSET_FILL = 16;
export const SCISSOR_TEST = 128;
export const STENCIL_TEST = 256;

/** The bit of a capability, 0 for one that WebGL 2 has not. */
export function capability(name: number): number {
  const i = CAPABILITIES.indexOf(name);
  return i < 0 ? 0 : 1 << i;
}

/** Groups of words, each set with one call (two for some). */
const GROUPS = [4, 4, 1, 6, 4, 1, 2, 7, 7, 2, 2] as const;
const STARTS = GROUPS.map((_, i) => GROUPS.slice(0, i).reduce((sum, n) => sum + n, 0));
const WORDS = STARTS[STARTS.length - 1] + GROUPS[GROUPS.length - 1];
export const G = {viewport: 0, scissor: 1, caps: 2, blend: 3, blendColor: 4, colorMask: 5, depth: 6, front: 7, back: 8, cull: 9, offset: 10} as const;
const ALL_GROUPS = (1 << GROUPS.length) - 1;
const CAPS = STARTS[G.caps];

/** What a new context has; the sizes of viewport and scissor are set where the picture's size is known. */
const DEFAULTS = Int32Array.of(
  ...[0, 0, 0, 0],
  ...[0, 0, 0, 0],
  DITHER,
  ...[1, 0, 1, 0, 0x8006, 0x8006], // ONE, ZERO, FUNC_ADD
  ...[0, 0, 0, 0],
  15,
  ...[0x201, 1], // LESS
  ...[0x207, 0, -1, 0x1e00, 0x1e00, 0x1e00, -1], // ALWAYS, KEEP
  ...[0x207, 0, -1, 0x1e00, 0x1e00, 0x1e00, -1],
  ...[BACK, 0x901], // CCW
  ...[0, 0],
);

export interface BoundTexture {
  gl: WebGLTexture;
  target: number;
}

export interface Attribute {
  buffer: WebGLBuffer | null;
  size: number;
  type: number;
  normalized: number;
  integer: number;
  stride: number;
  offset: number;
  divisor: number;
}

interface Block {
  buffer: WebGLBuffer | null;
  offset: number;
  bytes: number;
}

const newAttribute = (): Attribute => ({buffer: null, size: 4, type: 0x1406, normalized: 0, integer: 0, stride: 0, offset: 0, divisor: 0});
const newBlock = (): Block => ({buffer: null, offset: 0, bytes: 0});

/** Bits up to a bit, for the masks of what is to be looked at. */
const lowest = (mask: number) => 31 - Math.clz32(mask & -mask);

export class State {
  /** Attributes, units and blocks that a stream may use. All fit a mask of 32 bits. */
  readonly attributes: number;
  readonly units: number;
  readonly blocks: number;
  /** Nobody's streams reach this unit: here textures are bound to be filled, and pictures to be shown. */
  readonly #scratchUnit: number;

  program: WebGLProgram | null = null;
  target: WebGLFramebuffer | null = null;
  elements: WebGLBuffer | null = null;

  readonly #gl: WebGL2RenderingContext;
  readonly #want = new Int32Array(DEFAULTS);
  readonly #wantFloats = new Float32Array(this.#want.buffer);
  readonly #have = new Int32Array(DEFAULTS);
  readonly #clear = new Float64Array([0, 0, 0, 0, 1, 0]);
  #dirty = ALL_GROUPS;

  #haveProgram: WebGLProgram | null = null;
  #haveDraw: WebGLFramebuffer | null = null;
  #haveRead: WebGLFramebuffer | null = null;
  #haveElements: WebGLBuffer | null = null;
  #haveArray: WebGLBuffer | null = null;
  #haveUniform: WebGLBuffer | null = null;

  readonly #wantAttributes: Attribute[];
  readonly #haveAttributes: Attribute[];
  #enabled = 0;
  #haveEnabled = 0;
  #dirtyAttributes = 0;

  readonly #wantUnits: (BoundTexture | null)[];
  readonly #haveUnits: (BoundTexture | null)[];
  #setUnits = 0;
  #dirtyUnits = 0;
  #unit = 0;
  #scratch: BoundTexture | null = null;

  readonly #wantBlocks: Block[];
  readonly #haveBlocks: Block[];
  #setBlocks = 0;
  #dirtyBlocks = 0;

  constructor(gl: WebGL2RenderingContext, sizes: {attributes: number; units: number; blocks: number}) {
    this.#gl = gl;
    this.attributes = Math.min(32, sizes.attributes);
    this.units = Math.min(32, sizes.units - 1);
    this.blocks = Math.min(32, sizes.blocks);
    this.#scratchUnit = sizes.units - 1;
    this.#wantAttributes = Array.from({length: this.attributes}, newAttribute);
    this.#haveAttributes = Array.from({length: this.attributes}, newAttribute);
    this.#wantUnits = new Array(this.units).fill(null);
    this.#haveUnits = new Array(this.units).fill(null);
    this.#wantBlocks = Array.from({length: this.blocks}, newBlock);
    this.#haveBlocks = Array.from({length: this.blocks}, newBlock);
  }

  /** The state of a new context whose canvas is `target`. */
  reset(target: WebGLFramebuffer | null, width: number, height: number): void {
    this.#want.set(DEFAULTS);
    this.whole(width, height);
    this.#dirty = ALL_GROUPS;
    this.program = null;
    this.target = target;
    this.elements = null;
    this.#dirtyAttributes = this.#enabled | this.#haveEnabled;
    this.#enabled = 0;
    for (let mask = this.#setUnits; mask; mask &= mask - 1) this.#wantUnits[lowest(mask)] = null;
    this.#dirtyUnits |= this.#setUnits;
    this.#setUnits = 0;
    for (let mask = this.#setBlocks; mask; mask &= mask - 1) this.#wantBlocks[lowest(mask)].buffer = null;
    this.#dirtyBlocks |= this.#setBlocks;
    this.#setBlocks = 0;
    // A sampler can name any unit: what lies in this one may be another app's.
    if (this.#scratch) this.scratch(null);
  }

  /** Viewport and scissor box over the whole of a picture. */
  whole(width: number, height: number): void {
    this.set(G.viewport, 0, 0, width, height);
    this.set(G.scissor, 0, 0, width, height);
  }

  // ---- what is wanted ----

  set(group: number, a: number, b = 0, c = 0, d = 0, e = 0, f = 0, g = 0): void {
    const at = STARTS[group];
    const n = GROUPS[group];
    const want = this.#want;
    want[at] = a;
    if (n > 1) want[at + 1] = b;
    if (n > 2) want[at + 2] = c;
    if (n > 3) want[at + 3] = d;
    if (n > 4) want[at + 4] = e;
    if (n > 5) want[at + 5] = f;
    if (n > 6) want[at + 6] = g;
    this.#dirty |= 1 << group;
  }

  enable(bit: number, on: boolean): void {
    if (on) this.#want[CAPS] |= bit;
    else this.#want[CAPS] &= ~bit;
    this.#dirty |= 1 << G.caps;
  }

  /** The caller fills it in. */
  attribute(index: number): Attribute {
    this.#enabled |= 1 << index;
    this.#dirtyAttributes |= 1 << index;
    return this.#wantAttributes[index];
  }

  attributeOff(index: number): void {
    this.#enabled &= ~(1 << index);
    this.#dirtyAttributes |= 1 << index;
  }

  texture(unit: number, texture: BoundTexture | null): void {
    this.#wantUnits[unit] = texture;
    this.#setUnits |= 1 << unit;
    this.#dirtyUnits |= 1 << unit;
  }

  block(binding: number, buffer: WebGLBuffer | null, offset: number, bytes: number): void {
    const block = this.#wantBlocks[binding];
    block.buffer = buffer;
    block.offset = offset;
    block.bytes = bytes;
    this.#setBlocks |= 1 << binding;
    this.#dirtyBlocks |= 1 << binding;
  }

  // ---- what WebGL gets ----

  /** For a clear, a blit and a draw: where they go and what holds pixels back. */
  flushRaster(): void {
    if (this.target !== this.#haveDraw) {
      this.#gl.bindFramebuffer(DRAW_FRAMEBUFFER, this.target);
      this.#haveDraw = this.target;
    }
    const want = this.#want;
    const have = this.#have;
    for (let mask = this.#dirty; mask; mask &= mask - 1) {
      const group = lowest(mask);
      const from = STARTS[group];
      const to = from + GROUPS[group];
      for (let i = from; i < to; i++) {
        if (want[i] === have[i]) continue;
        this.#send(group, from);
        for (; i < to; i++) have[i] = want[i];
      }
    }
    this.#dirty = 0;
  }

  flushDraw(indexed: boolean): void {
    const gl = this.#gl;
    this.flushRaster();
    this.useProgram(this.program);
    if (this.#dirtyAttributes) this.#flushAttributes();
    if (this.#dirtyUnits) this.#flushUnits();
    if (this.#dirtyBlocks) this.#flushBlocks();
    if (indexed && this.elements !== this.#haveElements) {
      gl.bindBuffer(ELEMENT_ARRAY_BUFFER, this.elements);
      this.#haveElements = this.elements;
    }
  }

  useProgram(program: WebGLProgram | null): void {
    if (program === this.#haveProgram) return;
    this.#gl.useProgram(program);
    this.#haveProgram = program;
  }

  readFrom(framebuffer: WebGLFramebuffer | null): void {
    if (framebuffer === this.#haveRead) return;
    this.#gl.bindFramebuffer(READ_FRAMEBUFFER, framebuffer);
    this.#haveRead = framebuffer;
  }

  /** To attach to it or to choose its draw buffers. The next draw binds what it wants. */
  drawTo(framebuffer: WebGLFramebuffer | null): void {
    if (framebuffer === this.#haveDraw) return;
    this.#gl.bindFramebuffer(DRAW_FRAMEBUFFER, framebuffer);
    this.#haveDraw = framebuffer;
  }

  clear(mask: number, r: number, g: number, b: number, a: number, depth: number, stencil: number): void {
    const gl = this.#gl;
    const have = this.#clear;
    this.flushRaster();
    if (r !== have[0] || g !== have[1] || b !== have[2] || a !== have[3]) {
      gl.clearColor(r, g, b, a);
      have[0] = r;
      have[1] = g;
      have[2] = b;
      have[3] = a;
    }
    if (depth !== have[4]) gl.clearDepth((have[4] = depth));
    if (stencil !== have[5]) gl.clearStencil((have[5] = stencil));
    gl.clear(mask);
  }

  /** Binds a buffer to be filled: WebGL lets an index buffer be bound as nothing else. */
  fill(target: number, buffer: WebGLBuffer): void {
    const gl = this.#gl;
    if (target === ELEMENT_ARRAY_BUFFER) {
      if (buffer !== this.#haveElements) gl.bindBuffer(target, (this.#haveElements = buffer));
    } else if (target === UNIFORM_BUFFER) {
      if (buffer !== this.#haveUniform) gl.bindBuffer(target, (this.#haveUniform = buffer));
    } else if (buffer !== this.#haveArray) gl.bindBuffer(target, (this.#haveArray = buffer));
  }

  /** Binds a texture to be filled or read, away from the units of the streams. Returns its unit. */
  scratch(texture: BoundTexture | null): number {
    const old = this.#scratch;
    if (old !== texture) {
      this.#useUnit(this.#scratchUnit);
      if (old && old.target !== texture?.target) this.#gl.bindTexture(old.target, null);
      if (texture) this.#gl.bindTexture(texture.target, texture.gl);
      this.#scratch = texture;
    } else if (texture) this.#useUnit(this.#scratchUnit);
    return this.#scratchUnit;
  }

  // ---- what goes: WebGL takes a deleted object out of every binding ----

  dropBuffer(buffer: WebGLBuffer): void {
    if (this.elements === buffer) this.elements = null;
    if (this.#haveElements === buffer) this.#haveElements = null;
    if (this.#haveArray === buffer) this.#haveArray = null;
    if (this.#haveUniform === buffer) this.#haveUniform = null;
    for (const list of [this.#wantAttributes, this.#haveAttributes, this.#wantBlocks, this.#haveBlocks])
      for (const user of list) if (user.buffer === buffer) user.buffer = null;
  }

  dropTexture(texture: BoundTexture): void {
    if (this.#scratch === texture) this.#scratch = null;
    for (const list of [this.#wantUnits, this.#haveUnits]) for (let i = 0; i < list.length; i++) if (list[i] === texture) list[i] = null;
  }

  dropFramebuffer(framebuffer: WebGLFramebuffer, picture: WebGLFramebuffer | null): void {
    if (this.target === framebuffer) this.target = picture;
    if (this.#haveDraw === framebuffer) this.#haveDraw = null;
    if (this.#haveRead === framebuffer) this.#haveRead = null;
  }

  dropProgram(program: WebGLProgram): void {
    if (this.program === program) this.program = null;
    // The current program would live on.
    if (this.#haveProgram === program) this.useProgram(null);
  }

  // ----

  #send(group: number, at: number): void {
    const gl = this.#gl;
    const w = this.#want;
    const f = this.#wantFloats;
    switch (group) {
      case G.viewport:
        return gl.viewport(w[at], w[at + 1], w[at + 2], w[at + 3]);
      case G.scissor:
        return gl.scissor(w[at], w[at + 1], w[at + 2], w[at + 3]);
      case G.caps:
        for (let mask = w[at] ^ this.#have[at]; mask; mask &= mask - 1) {
          const bit = lowest(mask);
          if (w[at] & (1 << bit)) gl.enable(CAPABILITIES[bit]);
          else gl.disable(CAPABILITIES[bit]);
        }
        return;
      case G.blend:
        gl.blendFuncSeparate(w[at], w[at + 1], w[at + 2], w[at + 3]);
        return gl.blendEquationSeparate(w[at + 4], w[at + 5]);
      case G.blendColor:
        return gl.blendColor(f[at], f[at + 1], f[at + 2], f[at + 3]);
      case G.colorMask:
        return gl.colorMask((w[at] & 1) !== 0, (w[at] & 2) !== 0, (w[at] & 4) !== 0, (w[at] & 8) !== 0);
      case G.depth:
        gl.depthFunc(w[at]);
        return gl.depthMask(w[at + 1] !== 0);
      case G.front:
      case G.back: {
        const face = group === G.front ? FRONT : BACK;
        gl.stencilFuncSeparate(face, w[at], w[at + 1], w[at + 2] >>> 0);
        gl.stencilOpSeparate(face, w[at + 3], w[at + 4], w[at + 5]);
        return gl.stencilMaskSeparate(face, w[at + 6] >>> 0);
      }
      case G.cull:
        gl.cullFace(w[at]);
        return gl.frontFace(w[at + 1]);
      case G.offset:
        return gl.polygonOffset(f[at], f[at + 1]);
    }
  }

  #flushAttributes(): void {
    const gl = this.#gl;
    for (let mask = this.#dirtyAttributes; mask; mask &= mask - 1) {
      const i = lowest(mask);
      const bit = 1 << i;
      if (!(this.#enabled & bit)) {
        if (this.#haveEnabled & bit) gl.disableVertexAttribArray(i);
        this.#haveEnabled &= ~bit;
        continue;
      }
      const want = this.#wantAttributes[i];
      const have = this.#haveAttributes[i];
      if (
        want.buffer !== have.buffer ||
        want.offset !== have.offset ||
        want.stride !== have.stride ||
        want.size !== have.size ||
        want.type !== have.type ||
        want.normalized !== have.normalized ||
        want.integer !== have.integer
      ) {
        if (want.buffer !== this.#haveArray) gl.bindBuffer(ARRAY_BUFFER, (this.#haveArray = want.buffer));
        if (want.integer) gl.vertexAttribIPointer(i, want.size, want.type, want.stride, want.offset);
        else gl.vertexAttribPointer(i, want.size, want.type, want.normalized !== 0, want.stride, want.offset);
      }
      if (want.divisor !== have.divisor) gl.vertexAttribDivisor(i, want.divisor);
      Object.assign(have, want);
      if (!(this.#haveEnabled & bit)) gl.enableVertexAttribArray(i);
      this.#haveEnabled |= bit;
    }
    this.#dirtyAttributes = 0;
  }

  #flushUnits(): void {
    const gl = this.#gl;
    for (let mask = this.#dirtyUnits; mask; mask &= mask - 1) {
      const i = lowest(mask);
      const [want, have] = [this.#wantUnits[i], this.#haveUnits[i]];
      if (want === have) continue;
      this.#useUnit(i);
      if (have && have.target !== want?.target) gl.bindTexture(have.target, null);
      if (want) gl.bindTexture(want.target, want.gl);
      this.#haveUnits[i] = want;
    }
    this.#dirtyUnits = 0;
  }

  #flushBlocks(): void {
    const gl = this.#gl;
    for (let mask = this.#dirtyBlocks; mask; mask &= mask - 1) {
      const i = lowest(mask);
      const [want, have] = [this.#wantBlocks[i], this.#haveBlocks[i]];
      if (want.buffer === have.buffer && (!want.buffer || (want.offset === have.offset && want.bytes === have.bytes))) continue;
      if (want.buffer) gl.bindBufferRange(UNIFORM_BUFFER, i, want.buffer, want.offset, want.bytes);
      else gl.bindBufferBase(UNIFORM_BUFFER, i, null);
      // Both also bind it to be filled.
      this.#haveUniform = want.buffer;
      Object.assign(have, want);
    }
    this.#dirtyBlocks = 0;
  }

  #useUnit(unit: number): void {
    if (unit === this.#unit) return;
    this.#gl.activeTexture(TEXTURE0 + unit);
    this.#unit = unit;
  }
}
