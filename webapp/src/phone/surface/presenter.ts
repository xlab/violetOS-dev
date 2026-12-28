import type {FrameSource, GpuLayer} from '../../machine/types';
import {FrameRows, union, type Rows} from '../frame-rows';
import {openCanvas2d} from './canvas2d';
import {holeIn, sameHole, type Hole} from './hole';
import type {OpenSurface, Picture, Surface} from './surface';
import {openWebGl} from './webgl';
import {openWebGpu} from './webgpu';

const OPENERS: readonly OpenSurface[] = [openWebGpu, openWebGl, openCanvas2d];
/** A way of drawing that is lost this often is given up for the next one. */
const MAX_LOSSES = 2;

interface Sheet {
  canvas: HTMLCanvasElement;
  surface: Surface;
}

/**
 * Shows a phone's screen in `host`. A canvas can only ever have one kind of
 * context, so every attempt gets a canvas of its own.
 *
 * The canvas of the phone's graphics chip lies behind it. While that shows a
 * layer, the phone's picture has a hole in its place, as far as its pixels are
 * transparent there. Otherwise the picture is opaque, and all is as without a chip.
 */
export class Presenter {
  readonly #host: HTMLElement;
  readonly #onPicture: (visible: boolean) => void;
  readonly #openers: readonly OpenSurface[];
  readonly #sizes: ResizeObserver;
  readonly #places: IntersectionObserver;
  /** Somebody can see it: the panel may be off the page while the phone runs. */
  #onPage = true;
  #opener = 0;
  #losses = 0;
  /** Counts attempts, so that one that ends late is dropped. */
  #attempt = 0;
  /** What draws the picture now. */
  #sheet: Sheet | null = null;
  /** What is in the page: a canvas that lost its surface stays until the next one is ready. */
  #canvas: HTMLCanvasElement | null = null;
  /** Of the other kind, where a surface has only one: opened for the first hole, and kept for the next. */
  #spare: Sheet | null = null;
  #spareAsked = false;
  /** What they were opened for. */
  #picture: Picture | null = null;
  #box: ResizeObserverEntry | null = null;
  #ratio = 0;
  /** In device pixels. */
  #width = 0;
  #height = 0;

  #source: FrameSource | null = null;
  #rows: FrameRows | null = null;
  #shared: Uint8Array = new Uint8Array(0);
  /** Private copy: some browsers refuse shared memory in an upload. */
  #pixels = new Uint8Array(0);
  /** Rows of #pixels the surface has not got. */
  #waiting: Rows | null = null;
  #visible = false;

  #layer: GpuLayer | null = null;
  #scene: Int32Array | null = null;
  /** The layer's canvas is not hidden. */
  #layerShown = false;
  /** Of the picture as it was drawn last. */
  #hole: Hole | null = null;

  constructor(host: HTMLElement, onPicture: (visible: boolean) => void, openers = OPENERS) {
    this.#host = host;
    this.#onPicture = onPicture;
    this.#openers = openers;
    this.#sizes = new ResizeObserver(([box]) => {
      this.#box = box;
      this.#measure();
    });
    this.#places = new IntersectionObserver(entries => (this.#onPage = entries.at(-1)!.isIntersecting));
    this.#places.observe(host);
    try {
      this.#sizes.observe(host, {box: 'device-pixel-content-box'});
    } catch {
      this.#sizes.observe(host); // Safari
    }
  }

  /** Once per animation frame. Null: there is no picture. */
  present(source: FrameSource | null): void {
    if (source !== this.#source) this.#follow(source);
    if (!source || !this.#rows || !this.#onPage) return;
    if (devicePixelRatio !== this.#ratio) this.#measure();
    const changed = this.#rows.take((y0, y1) => {
      const from = y0 * source.stride;
      this.#pixels.set(this.#shared.subarray(from, y1 * source.stride), from);
    });
    if (changed) this.#waiting = union(this.#waiting, changed);
    const hole = this.#nextHole();
    if (!this.#sheet || !this.#width) return;
    if (!this.#waiting && (!this.#visible || sameHole(hole, this.#hole))) return;
    const {surface} = this.#sheet;
    if (this.#waiting) surface.upload(this.#pixels, ...this.#waiting);
    surface.draw(hole);
    this.#waiting = null;
    this.#hole = hole;
    this.#show(true);
  }

  close(): void {
    this.#sizes.disconnect();
    this.#places.disconnect();
    this.#closeSheets();
    this.#canvas?.remove();
    this.#setLayer(null);
  }

  #follow(source: FrameSource | null): void {
    this.#source = source;
    this.#waiting = null;
    this.#show(false);
    this.#setLayer(source?.layer ?? null);
    if (!source) {
      this.#rows = null;
      this.#shared = new Uint8Array(0); // the phone's memory is a gigabyte: let go of it
      return;
    }
    const {buffer, pixels, record, width, height, stride} = source;
    const length = stride * height;
    this.#shared = new Uint8Array(buffer, pixels, length);
    if (this.#pixels.length !== length) this.#pixels = new Uint8Array(length);
    this.#rows = new FrameRows(new Int32Array(buffer, record, 5), height);
    const {width: w, height: h, stride: s} = this.#picture ?? {};
    if (!this.#sheet || w !== width || h !== height || s !== stride) void this.#open({width, height, stride});
  }

  #setLayer(layer: GpuLayer | null): void {
    if (this.#holds(this.#layer)) this.#layer!.canvas.remove();
    this.#layer = layer;
    this.#scene = layer && new Int32Array(layer.scene);
    this.#hole = null;
    if (layer) this.#takeLayer(layer);
  }

  #holds(layer: GpuLayer | null): boolean {
    return layer?.canvas.parentNode === this.#host;
  }

  #takeLayer(layer: GpuLayer): void {
    layer.canvas.className = 'phone-layer';
    layer.canvas.style.visibility = 'hidden';
    this.#layerShown = false;
    this.#host.prepend(layer.canvas);
    this.#fitLayer();
  }

  #fitLayer(): void {
    if (this.#width && this.#height && this.#holds(this.#layer)) this.#layer!.fit(this.#width, this.#height);
  }

  /**
   * The hole for the picture that is drawn next. The layer's canvas is there one frame before the first hole and stays one
   * longer than the last: its worker and this page do not draw in step, and nobody should see the ground behind both.
   */
  #nextHole(): Hole | null {
    const layer = this.#layer;
    let hole: Hole | null = null;
    if (layer) {
      // Another presenter had it, and is closed.
      if (!layer.canvas.parentNode) this.#takeLayer(layer);
      const {width, height} = this.#picture ?? {width: 0, height: 0};
      const place = this.#sheet && this.#visible && this.#holds(layer) ? holeIn(this.#scene!, width, height) : null;
      if (this.#layerShown) hole = place;
      const shown = place !== null || this.#hole !== null;
      if (shown !== this.#layerShown && this.#holds(layer)) layer.canvas.style.visibility = shown ? '' : 'hidden';
      this.#layerShown = shown;
    }
    return this.#turnFor(hole) ? hole : null;
  }

  /** Puts the surface of the kind that `hole` needs into the page. The first time it has to be opened. */
  #turnFor(hole: Hole | null): boolean {
    if (!this.#sheet || this.#sheet.surface.kind === 'both') return true;
    const opaque = this.#sheet.surface.kind === 'opaque';
    if (opaque === !hole) return true;
    if (!this.#spare) {
      if (hole) void this.#openClear();
      return !hole;
    }
    [this.#sheet, this.#spare] = [this.#spare, this.#sheet];
    this.#put(this.#sheet.canvas);
    Object.assign(this.#spare.canvas, {width: 1, height: 1}); // or the browser keeps a picture for it
    if (this.#visible || this.#waiting) this.#waiting = [0, this.#picture!.height];
    this.#fitCanvas();
    return true;
  }

  #put(canvas: HTMLCanvasElement): void {
    if (this.#canvas) this.#canvas.replaceWith(canvas);
    else this.#host.append(canvas);
    this.#canvas = canvas;
  }

  async #openClear(): Promise<void> {
    if (this.#spareAsked) return;
    this.#spareAsked = true;
    const attempt = this.#attempt;
    const canvas = document.createElement('canvas');
    const surface = await this.#openers[this.#opener](canvas, this.#picture!, () => this.#lost(attempt), true).catch(() => null);
    if (attempt !== this.#attempt) return surface?.close();
    if (surface) this.#spare = {canvas, surface};
    else if (this.#opener < this.#openers.length - 1) {
      this.#opener++;
      void this.#open(this.#picture!);
    }
  }

  async #open(picture: Picture): Promise<void> {
    this.#closeSheets();
    const attempt = this.#attempt;
    while (this.#opener < this.#openers.length) {
      const canvas = document.createElement('canvas');
      const open = this.#openers[this.#opener];
      const surface = await open(canvas, picture, () => this.#lost(attempt), false).catch(() => null);
      if (attempt !== this.#attempt) return surface?.close();
      if (surface) {
        this.#sheet = {canvas, surface};
        this.#picture = picture;
        if (this.#visible || this.#waiting) this.#waiting = [0, picture.height];
        this.#fitCanvas();
        this.#put(canvas);
        return;
      }
      this.#opener++;
    }
  }

  #closeSheets(): void {
    this.#attempt++; // also for one that is still opening
    for (const sheet of [this.#sheet, this.#spare]) sheet?.surface.close();
    this.#sheet = this.#spare = null;
    this.#spareAsked = false;
    this.#hole = null;
  }

  /** One of the two, but what takes one mostly takes both. */
  #lost(attempt: number): void {
    if (attempt !== this.#attempt) return;
    this.#closeSheets();
    if (++this.#losses >= MAX_LOSSES && this.#opener < this.#openers.length - 1) {
      this.#losses = 0;
      this.#opener++;
    }
    if (this.#source) void this.#open(this.#picture!);
  }

  #measure(): void {
    if (!this.#box) return;
    this.#ratio = devicePixelRatio;
    const {contentRect, devicePixelContentBoxSize} = this.#box;
    const [exact] = devicePixelContentBoxSize ?? [];
    // The browser knows how it rounded the box, but not every one, and not in device emulation.
    const pixels = (css: number, told = NaN) => {
      const guess = css * devicePixelRatio;
      return Math.abs(told - guess) <= 1 ? told : Math.round(guess);
    };
    this.#width = pixels(contentRect.width, exact?.inlineSize);
    this.#height = pixels(contentRect.height, exact?.blockSize);
    this.#fitLayer();
    this.#fitCanvas();
  }

  /** A canvas that changes its size is empty: draw before the browser shows it. */
  #fitCanvas(): void {
    if (!this.#sheet || !this.#width || !this.#height) return;
    const {canvas, surface} = this.#sheet;
    if (canvas.width === this.#width && canvas.height === this.#height) return;
    Object.assign(canvas, {width: this.#width, height: this.#height});
    if (this.#visible && !this.#waiting) surface.draw(this.#hole);
  }

  #show(visible: boolean): void {
    if (visible === this.#visible) return;
    this.#visible = visible;
    this.#onPicture(visible);
  }
}
