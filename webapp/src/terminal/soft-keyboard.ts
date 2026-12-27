import {useEffect, useMemo, useRef, useState, type RefObject} from 'react';
import {
  fieldHasFocus, KEYBOARD_CLOSED, keyboardAsked, keyboardCovers, keyboardFocus, keyboardMeter, pageResizesContent, type KeyboardState,
} from './keyboard-state';

const SETTLED_MS = 700;

/** For touch screens: whether the keyboard is up and how much of `root` it covers. */
export function useSoftKeyboard(enabled: boolean, typing: boolean, root: RefObject<HTMLElement | null>) {
  const [state, setState] = useState<KeyboardState>(KEYBOARD_CLOSED);
  const [covered, setCovered] = useState(0);
  const settle = useRef<ReturnType<typeof setTimeout>>(undefined);
  const taken = useMemo(() => keyboardMeter(pageResizesContent()), []);

  const measure = useRef(() => {
    const view = window.visualViewport;
    const box = root.current?.getBoundingClientRect();
    if (!view || !box) return;
    const pixels = taken(window, view.height * view.scale, fieldHasFocus());
    setState(now => keyboardCovers(now, pixels, performance.now()));
    setCovered(Math.max(0, Math.round(box.bottom - view.offsetTop - view.height)));
  }).current;

  useEffect(() => {
    const view = window.visualViewport;
    if (!enabled || !view) return;
    measure(); // the bars, while no keyboard is up
    view.addEventListener('resize', measure);
    view.addEventListener('scroll', measure);
    // The window gets shorter for the keyboard after these events (src/app/state/viewport.ts): then less is covered. A
    // terminal below others only moves up then, so watch what it is in as well.
    const observer = new ResizeObserver(measure);
    for (let part: Element | null = root.current; part; part = part.parentElement) observer.observe(part, {box: 'border-box'});
    return () => {
      observer.disconnect();
      view.removeEventListener('resize', measure);
      view.removeEventListener('scroll', measure);
      clearTimeout(settle.current);
    };
  }, [enabled, measure, root]);

  /** A browser that refuses the keyboard sends no event, so look once more. */
  const lookAgain = () => {
    clearTimeout(settle.current);
    settle.current = setTimeout(measure, SETTLED_MS);
  };

  useEffect(() => {
    if (!enabled) return;
    setState(keyboardFocus(typing, performance.now()));
    lookAgain();
  }, [enabled, typing]);

  return {
    shown: state.shown,
    covered: enabled ? covered : 0,
    asked(open: boolean) {
      setState(now => keyboardAsked(now, open, performance.now()));
      lookAgain();
    },
  };
}
