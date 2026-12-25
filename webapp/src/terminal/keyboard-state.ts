/** The keyboard of a touch screen, as far as a page can know it: focus, and the size of what is left. */
export interface KeyboardState {
  shown: boolean;
  focused: boolean;
  /** While it slides, the sizes in between mean nothing. */
  intent: {open: boolean; until: number} | null;
}

const SLIDE_MS = 650;
const KEYBOARD_PX = 140;

export const KEYBOARD_CLOSED: KeyboardState = {shown: false, focused: false, intent: null};

/** Asked for with the bar's keyboard key. */
export function keyboardAsked(state: KeyboardState, open: boolean, now: number): KeyboardState {
  return {...state, shown: open, intent: {open, until: now + SLIDE_MS}};
}

export function keyboardFocus(focused: boolean, now: number): KeyboardState {
  return {shown: focused, focused, intent: {open: focused, until: now + SLIDE_MS}};
}

/** `covered`: how many pixels of the window the keyboard takes now. */
export function keyboardCovers(state: KeyboardState, covered: number, now: number): KeyboardState {
  const open = covered > KEYBOARD_PX;
  const {intent} = state;
  if (intent && now < intent.until && intent.open !== open) return state;
  return {...state, shown: open, intent: null};
}

/** Whether the page asked for `interactive-widget=resizes-content` (index.html does in Chrome on Android). */
export function pageResizesContent() {
  return /resizes-content/.test(document.querySelector<HTMLMetaElement>('meta[name=viewport]')?.content ?? '');
}

/** Whether something has the focus that a keyboard writes into. */
export function fieldHasFocus() {
  return document.activeElement?.matches('input, textarea, [contenteditable]') ?? false;
}

/**
 * The height the on-screen keyboard takes from the page. `typing`: whether a field has the focus.
 *
 * With `interactive-widget=resizes-content` the layout viewport shrinks too, so `innerHeight` does not show it. The
 * window keeps its height: what it has beyond the page is the browser's own bars, and more than that is the keyboard.
 * The bars alone can be higher than a low keyboard, and they go in full screen, so without a field all of it is theirs.
 * Elsewhere `innerHeight` stays, and the visual viewport alone shrinks.
 */
export function keyboardMeter(resizesContent: boolean) {
  // By the window's shape and zoom: the bars differ, and `innerHeight` is zoomed while `outerHeight` is not.
  const barsOf = new Map<string, number>();
  let last = {bars: 0, keyboard: 0};
  let hiddenPage = 0;
  return ({outerWidth, outerHeight, innerHeight, devicePixelRatio}: WindowSize, visibleHeight: number, typing: boolean) => {
    if (!resizesContent || outerHeight < innerHeight) {
      // A page loaded in a background tab has no window yet, and may get its first one together with the keyboard.
      if (outerHeight === 0) hiddenPage = innerHeight;
      return innerHeight - visibleHeight;
    }
    const shape = `${outerWidth}x${outerHeight}@${devicePixelRatio}`;
    if (!typing) {
      last = {bars: outerHeight - innerHeight, keyboard: 0};
      hiddenPage = 0;
      barsOf.set(shape, last.bars);
      return 0;
    }
    // Turned over with the keyboard open, the new shape has not been seen without it.
    const known = barsOf.get(shape) ?? (last.keyboard > KEYBOARD_PX ? last.bars : Infinity);
    const page = Math.max(innerHeight, hiddenPage <= outerHeight ? hiddenPage : 0);
    const bars = Math.min(known, outerHeight - page);
    hiddenPage = 0;
    barsOf.set(shape, bars);
    last = {bars, keyboard: outerHeight - bars - visibleHeight};
    return last.keyboard;
  };
}

type WindowSize = Pick<Window, 'outerWidth' | 'outerHeight' | 'innerHeight' | 'devicePixelRatio'>;
