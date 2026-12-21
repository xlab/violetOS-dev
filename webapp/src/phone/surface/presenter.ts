import type {FrameSource} from '../../machine/types';
import {FrameRows, union, type Rows} from '../frame-rows';
import {openCanvas2d} from './canvas2d';
import type {OpenSurface, Picture, Surface} from './surface';
import {openWebGl} from './webgl';
import {openWebGpu} from './webgpu';

const OPENERS: readonly OpenSurface[] = [openWebGpu, openWebGl, openCanvas2d];
/** A way of drawing that is lost this often is given up for the next one. */
const MAX_LOSSES = 2;

/**
 * Shows a phone's screen in `host`. A canvas can only ever have one kind of
 * context, so every attempt gets a canvas of its own.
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
  #canvas: HTMLCanvasElement | null = null;
  #surface: Surface | null = null;
  /** What #surface was opened for. */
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
    if (!this.#surface || !this.#waiting || !this.#width) return;
    this.#surface.upload(this.#pixels, ...this.#waiting);
    this.#surface.draw();
    this.#waiting = null;
    this.#show(true);
  }

  close(): void {
    this.#attempt++;
    this.#sizes.disconnect();
    this.#places.disconnect();
    this.#surface?.close();
    this.#surface = null;
    this.#canvas?.remove();
  }

  #follow(source: FrameSource | null): void {
    this.#source = source;
    this.#waiting = null;
    this.#show(false);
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
    if (!this.#surface || w !== width || h !== height || s !== stride) void this.#open({width, height, stride});
  }

  async #open(picture: Picture): Promise<void> {
    const attempt = ++this.#attempt;
    this.#surface?.close();
    this.#surface = null;
    while (this.#opener < this.#openers.length) {
      const canvas = document.createElement('canvas');
      const open = this.#openers[this.#opener];
      const surface = await open(canvas, picture, () => this.#lost(attempt)).catch(() => null);
      if (attempt !== this.#attempt) return surface?.close();
      if (surface) {
        this.#surface = surface;
        this.#picture = picture;
        this.#canvas = canvas;
        if (this.#visible || this.#waiting) this.#waiting = [0, picture.height];
        this.#fitCanvas();
        this.#host.replaceChildren(canvas);
        return;
      }
      this.#opener++;
    }
  }

  #lost(attempt: number): void {
    if (attempt !== this.#attempt) return;
    this.#surface = null;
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
    this.#fitCanvas();
  }

  /** A canvas that changes its size is empty: draw before the browser shows it. */
  #fitCanvas(): void {
    const canvas = this.#canvas;
    if (!canvas || !this.#width || !this.#height) return;
    if (canvas.width === this.#width && canvas.height === this.#height) return;
    Object.assign(canvas, {width: this.#width, height: this.#height});
    if (this.#visible && !this.#waiting) this.#surface?.draw();
  }

  #show(visible: boolean): void {
    if (visible === this.#visible) return;
    this.#visible = visible;
    this.#onPicture(visible);
  }
}
