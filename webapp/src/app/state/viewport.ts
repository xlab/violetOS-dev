import {useEffect, useSyncExternalStore} from 'react';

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

/** Keeps the page above a phone's software keyboard: Safari lays it over the page
 *  and scrolls. Sets --view-height, and data-keyboard while one is up. */
export function useKeyboardRoom() {
  useEffect(() => {
    const view = visualViewport;
    if (!view || !matchMedia('(pointer: coarse)').matches) return;
    const root = document.documentElement;
    const fit = () => {
      // a pinch changes the viewport as well; that is not a keyboard
      const covered = view.scale === 1 ? innerHeight - view.height : 0;
      root.toggleAttribute('data-keyboard', covered > KEYBOARD);
      if (covered > KEYBOARD) {
        root.style.setProperty('--view-height', `${view.height}px`);
        scrollTo(0, 0);
      } else root.style.removeProperty('--view-height');
    };
    view.addEventListener('resize', fit);
    view.addEventListener('scroll', fit);
    return () => {
      view.removeEventListener('resize', fit);
      view.removeEventListener('scroll', fit);
    };
  }, []);
}
