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
