import {useEffect, useLayoutEffect, useRef, useState, type RefObject} from 'react';
import {SLOP} from './use-drawer';

/** The phone over the whole display of a real one (docs/architecture.md). The window
 *  knows which devices have it, and speaks with the browser. */
export interface FullScreen {
  on: boolean;
  /** Call them in the tap itself: browsers give their full screen only then. */
  enter(): void;
  leave(): void;
  /** What somebody chose for "Fill the Screen", or null. */
  fill: boolean | null;
  setFill(fill: boolean): void;
  /** What this device needs for the browser's bars to go as well, for people. Else ''. */
  hint: string;
}

/** As long as a device's keyboard may take to go. */
const KEYBOARD_GOES_MS = 500;

/** The panel's size in full screen, which is the page's: that of an iPhone has no keyboard
 *  in it. Another device's keyboard makes the page lower: while somebody types (`typing`)
 *  the phone's picture keeps its size, and the keyboard lies over it. */
export function useFullSize(panel: RefObject<HTMLElement | null>, on: boolean, typing: boolean): {width: number; height: number} | null {
  const [size, setSize] = useState<{width: number; height: number} | null>(null);
  const keyboard = useRef(false);
  const measure = useRef(() => {
    const {clientWidth: width, clientHeight: height} = document.documentElement;
    setSize(old => {
      const same = old?.width === width && (old.height === height || (keyboard.current && old.height > height));
      return same ? old : {width, height};
    });
  }).current;

  useLayoutEffect(() => {
    if (!on) return;
    measure();
    const sizes = new ResizeObserver(measure);
    sizes.observe(panel.current!);
    return () => {
      sizes.disconnect();
      setSize(null);
    };
  }, [on, panel, measure]);
  useEffect(() => {
    if (!on) return;
    if (typing) return void (keyboard.current = true);
    const timer = setTimeout(() => {
      keyboard.current = false;
      measure();
    }, KEYBOARD_GOES_MS);
    return () => clearTimeout(timer);
  }, [on, typing, measure]);
  return size;
}

/** As far from the side as Safari still goes back or forward with a finger. */
const SIDE = 24;

/** Keeps the browser's hands off the fingers on `stage`. Safari asks no touch-action
 *  before it goes back, forward or to the top, only a touch that is taken. Such a
 *  touch gives no click: a key gets it from here. */
export function useOwnTouches(stage: RefObject<HTMLElement | null>, on: boolean) {
  useEffect(() => {
    const {current} = stage;
    if (!on || !current) return;
    let tap: {key: HTMLElement; x: number; y: number} | null = null;
    const take = (event: TouchEvent) => {
      const {clientX: x, clientY: y} = event.changedTouches[0];
      const target = event.target as Element;
      const free = !target.closest('.phone-live') && x > SIDE && x < innerWidth - SIDE;
      tap = null;
      if (free || !event.cancelable) return;
      event.preventDefault();
      const key = target.closest('button');
      if (key && event.touches.length === 1) tap = {key, x, y};
    };
    const end = (event: TouchEvent) => {
      const {clientX: x, clientY: y} = event.changedTouches[0];
      if (tap && Math.hypot(x - tap.x, y - tap.y) < SLOP) tap.key.click();
      tap = null;
    };
    current.addEventListener('touchstart', take, {passive: false});
    current.addEventListener('touchend', end);
    return () => {
      current.removeEventListener('touchstart', take);
      current.removeEventListener('touchend', end);
    };
  }, [stage, on]);
}
