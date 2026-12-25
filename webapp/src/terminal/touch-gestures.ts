import type {Cell, Geometry} from './renderer';

export interface GestureHost {
  geometry(): Geometry | null;
  scroll(rows: number, x: number, y: number): void;
  /** Whole words between two cells; the same cell twice is one word. */
  select(from: Cell, to: Cell): void;
  /** A finger landed; what it does is not known yet. */
  press(x: number, y: number): void;
  /** `stopped`: it landed on a screen that was still gliding, and may have been meant only to stop that. */
  tap(stopped: boolean): void;
  menu(x: number, y: number): void;
}

const LONG_PRESS_MS = 450;
const SLOP = 10;
const MENU_TAP_MS = 350;

/** One finger scrolls and taps, a long press selects, two fingers open the menu. Returns the end of it. */
export function bindGestures(el: HTMLElement, host: GestureHost): () => void {
  const off = new AbortController();
  const {signal} = off;
  let start: {x: number; y: number} | null = null;
  let last = {x: 0, y: 0, at: 0};
  let moved = false;
  let anchor: Cell | null = null;
  let rest = 0;
  let speed = 0;
  let twoSince = 0;
  let press: ReturnType<typeof setTimeout> | undefined;
  let glide = 0;
  let stopped = false;

  const cell = (x: number, y: number): Cell | null => {
    const geometry = host.geometry();
    if (!geometry) return null;
    const {left, top, cols, rows, cellWidth, cellHeight} = geometry;
    return {
      x: Math.min(cols - 1, Math.max(0, Math.floor((x - left) / cellWidth))),
      y: Math.min(rows - 1, Math.max(0, Math.floor((y - top) / cellHeight))),
    };
  };
  const scroll = (pixels: number) => {
    const height = host.geometry()?.cellHeight ?? 16;
    rest += pixels;
    const rows = Math.trunc(rest / height);
    if (!rows) return;
    rest -= rows * height;
    host.scroll(rows, last.x, last.y);
  };
  const stop = () => {
    clearTimeout(press);
    cancelAnimationFrame(glide);
    glide = 0;
  };

  // The terminal's own pointer handling is for mice: it would select while the finger scrolls.
  for (const type of ['pointerdown', 'pointermove', 'pointerup', 'pointercancel'] as const)
    el.addEventListener(type, event => {
      if (event.pointerType === 'touch') event.stopPropagation();
    }, {signal, capture: true});

  el.addEventListener('touchstart', event => {
    stopped = glide !== 0;
    stop();
    if (event.touches.length !== 1) {
      start = null;
      twoSince = event.touches.length === 2 ? event.timeStamp : 0;
      return;
    }
    const {clientX: x, clientY: y} = event.touches[0];
    start = {x, y};
    last = {x, y, at: event.timeStamp};
    [moved, anchor, rest, speed, twoSince] = [false, null, 0, 0, 0];
    host.press(x, y);
    press = setTimeout(() => {
      anchor = cell(x, y);
      if (anchor) host.select(anchor, anchor);
    }, LONG_PRESS_MS);
  }, {signal, capture: true, passive: true});

  el.addEventListener('touchmove', event => {
    if (!start || event.touches.length !== 1) return;
    const {clientX: x, clientY: y} = event.touches[0];
    if (!moved && !anchor) {
      if (Math.hypot(x - start.x, y - start.y) <= SLOP) return;
      moved = true;
      clearTimeout(press);
    }
    event.preventDefault();
    if (anchor) {
      const end = cell(x, y);
      if (end) host.select(anchor, end);
      return;
    }
    const way = last.y - y;
    speed = way / Math.max(1, event.timeStamp - last.at);
    last = {x, y, at: event.timeStamp};
    scroll(way);
  }, {signal, capture: true, passive: false});

  el.addEventListener('touchend', event => {
    clearTimeout(press);
    const {clientX: x, clientY: y} = event.changedTouches[0];
    if (twoSince) {
      if (event.touches.length) return;
      event.preventDefault();
      if (event.timeStamp - twoSince < MENU_TAP_MS) host.menu(x, y);
      twoSince = 0;
      return;
    }
    if (!start) return;
    start = null;
    event.preventDefault();
    if (anchor) return;
    if (!moved) return host.tap(stopped);
    let step = speed * 16;
    const go = () => {
      step *= 0.94;
      if (Math.abs(step) < 0.6) return void (glide = 0);
      scroll(step);
      glide = requestAnimationFrame(go);
    };
    if (Math.abs(step) > 2) glide = requestAnimationFrame(go);
  }, {signal, capture: true, passive: false});

  el.addEventListener('touchcancel', () => {
    stop();
    start = null;
  }, {signal});

  return () => {
    stop();
    off.abort();
  };
}
