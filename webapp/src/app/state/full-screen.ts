import {useEffect, useRef, useState, useSyncExternalStore} from 'react';
import type {FullScreen} from '../../phone/full-screen';
import {fillScreen, usePref} from './prefs';
import {COMPACT} from './shell';
import {setBlackBars} from './theme';

const TOUCH = '(hover: none) and (pointer: coarse)';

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
  const asked = useRef(false);

  useEffect(() => {
    if (!on) return;
    setBlackBars(true);
    // Back on Android, or Escape: the browser has left by itself
    const changed = () => document.fullscreenElement || setWanted(false);
    document.addEventListener('fullscreenchange', changed);
    return () => {
      asked.current = false;
      setBlackBars(false);
      document.removeEventListener('fullscreenchange', changed);
      (screen.orientation as Orientation)?.unlock?.();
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
      asked.current = true;
      setWanted(true);
      onEnter();
      if (document.fullscreenEnabled) void takeDisplay(asked);
    },
    leave: () => setWanted(false),
    fill,
    setFill: fillScreen.set,
    hint: homeScreenHint(),
  };
}

/** The element is the whole document, so that dialogs show over it. */
async function takeDisplay(asked: {readonly current: boolean}) {
  try {
    await document.documentElement.requestFullscreen({navigationUI: 'hide'});
    if (asked.current) await (screen.orientation as Orientation)?.lock?.('portrait');
    else await document.exitFullscreen(); // left before the browser was there
  } catch {
    // refused: the page's own full screen does without
  }
}

/** Safari on an iPhone keeps its bars. A page on the Home Screen has none. */
function homeScreenHint(): string {
  if (document.fullscreenEnabled || !/iPhone/.test(navigator.userAgent)) return '';
  return matchMedia('(display-mode: standalone)').matches ? '' : 'To use the whole display: Share, then Add to Home Screen.';
}
