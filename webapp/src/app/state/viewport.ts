import {useEffect, useSyncExternalStore} from 'react';
import {fieldHasFocus, keyboardMeter, pageResizesContent} from '../../terminal/keyboard-state';

function onResize(listener: () => void) {
  addEventListener('resize', listener);
  return () => removeEventListener('resize', listener);
}

export function useViewport(): {width: number; height: number} {
  const width = useSyncExternalStore(onResize, () => innerWidth);
  const height = useSyncExternalStore(onResize, () => innerHeight);
  return {width, height};
}

/** A software keyboard covers this much at least. */
const KEYBOARD = 140;

/** Zoomed more than this, somebody looks at something. Less may come from the keyboard itself. */
const ZOOMED = 1.1;

/** Keeps the page above a phone's software keyboard: Safari lays it over the page
 *  and scrolls. Chrome on Android makes the page smaller by itself.
 *  Sets --view-height, and data-keyboard while one is up. Also takes
 *  the page back to its top: from the Home Screen, iOS leaves a page that was turned
 *  over and back scrolled by the clock's bar. It is drawn right then, but touches go
 *  that much too far down. */
export function useKeyboardRoom() {
  useEffect(() => {
    const view = visualViewport;
    if (!view || !matchMedia('(pointer: coarse)').matches) return;
    const root = document.documentElement;
    const shrinks = pageResizesContent();
    const taken = keyboardMeter(shrinks);
    const fit = () => {
      const visible = view.height * view.scale;
      // a pinch changes the viewport as well; that is not a keyboard
      const covered = view.scale >= ZOOMED ? 0 : shrinks ? taken(window, visible, fieldHasFocus()) : root.clientHeight - visible;
      const keyboard = covered > KEYBOARD;
      root.toggleAttribute('data-keyboard', keyboard);
      if (keyboard) root.style.setProperty('--view-height', `${view.height}px`);
      else root.style.removeProperty('--view-height');
      // less than 0 is Safari's pull to refresh, and in a zoomed page a finger scrolls
      if (keyboard || (view.scale <= 1 && scrollY > 0)) scrollTo(0, 0);
    };
    if (shrinks) fit(); // the page's height without a keyboard
    view.addEventListener('resize', fit);
    view.addEventListener('scroll', fit);
    return () => {
      view.removeEventListener('resize', fit);
      view.removeEventListener('scroll', fit);
    };
  }, []);
}
