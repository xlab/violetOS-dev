import {useEffect, useRef, useState, useSyncExternalStore} from 'react';
import type {FullScreen} from '../../phone/full-screen';
import {fillScreen, usePref} from './prefs';
import {COMPACT} from './shell';
import {setBlackBars} from './theme';

/** Not `hover: none` as well: many browsers on Samsung's phones say that a finger can hover. */
const TOUCH = '(pointer: coarse)';

/** A phone, not a tablet: the shorter side counts, so that turning it changes nothing. */
const isPhone = () => matchMedia(TOUCH).matches && Math.min(screen.width, screen.height) < COMPACT;

function follow(listener: () => void) {
  const touch = matchMedia(TOUCH);
  touch.addEventListener('change', listener);
  addEventListener('resize', listener); // a phone that folds
  return () => {
    touch.removeEventListener('change', listener);
    removeEventListener('resize', listener);
  };
}

/** TypeScript's DOM has no lock(): not every browser does. */
type Orientation = {lock?(to: 'portrait'): Promise<void>; unlock?(): void} | undefined;

/** The phone over the whole display, or null where that is not offered. The state is
 *  the page's own. The browser's full screen comes on top where there is one: iPhones
 *  have none, and any browser may refuse. */
export function useFullScreen(onEnter: () => void): FullScreen | null {
  const offered = useSyncExternalStore(follow, isPhone);
  const [wanted, setWanted] = useState(false);
  const fill = usePref(fillScreen);
  const on = offered && wanted;
  const showing = useRef(on);

  useEffect(() => {
    showing.current = on;
    if (!on) return;
    setBlackBars(true);
    // Back on Android, or Escape: the browser has left by itself. Before it was
    // there, that is only the end of the last time.
    let there = false;
    const changed = () => {
      if (document.fullscreenElement) there = true;
      else if (there) setWanted(false);
    };
    document.addEventListener('fullscreenchange', changed);
    return () => {
      setBlackBars(false);
      document.removeEventListener('fullscreenchange', changed);
      try {
        (screen.orientation as Orientation)?.unlock?.();
      } catch {
        // a page that is hidden may not
      }
      if (document.fullscreenElement) document.exitFullscreen().catch(() => {});
    };
  }, [on]);
  useEffect(() => {
    if (!offered) setWanted(false);
  }, [offered]);

  if (!offered) return null;
  return {
    on,
    enter() {
      setWanted(true);
      onEnter();
      if (document.fullscreenEnabled) void takeDisplay(showing);
    },
    leave: () => setWanted(false),
    fill,
    setFill: fillScreen.set,
    hint: homeScreenHint(),
  };
}

/** The element is the whole document, so that dialogs show over it. */
async function takeDisplay(showing: {readonly current: boolean}) {
  try {
    await document.documentElement.requestFullscreen({navigationUI: 'hide'});
    if (showing.current) await (screen.orientation as Orientation)?.lock?.('portrait');
    else await document.exitFullscreen(); // left before the browser was there
  } catch {
    // refused: the page's own full screen does without
  }
}

/** Safari on an iPhone keeps its bars. A page on the Home Screen has none. */
function homeScreenHint(): string {
  if (document.fullscreenEnabled || !/iPhone/.test(navigator.userAgent)) return '';
  return matchMedia('(display-mode: standalone)').matches ? '' : 'To use the whole display: Safari’s page menu, Share, View More, Add to Home Screen.';
}
