import {expect, it} from 'vitest';
import {KEYBOARD_CLOSED, keyboardAsked, keyboardCovers, keyboardFocus} from './keyboard-state';

it('does not flicker while the keyboard slides in', () => {
  let state = keyboardAsked(KEYBOARD_CLOSED, true, 1000);
  for (const [covered, now] of [[0, 1050], [80, 1140]]) {
    state = keyboardCovers(state, covered, now);
    expect(state.shown).toBe(true);
  }
  state = keyboardFocus(true, 1160);
  state = keyboardCovers(state, 320, 1260);
  expect(state).toEqual({shown: true, focused: true, intent: null});
});

it('does not come back while the keyboard slides out', () => {
  let state = keyboardCovers(keyboardFocus(true, 1000), 320, 1200);
  state = keyboardAsked(state, false, 2000);
  state = keyboardCovers(state, 320, 2080);
  expect(state.shown).toBe(false);
  expect(keyboardCovers(state, 0, 2260).shown).toBe(false);
});

it('believes the window once the slide is over: a refused keyboard, one put away with Back', () => {
  expect(keyboardCovers(keyboardAsked(KEYBOARD_CLOSED, true, 1000), 0, 1700).shown).toBe(false);
  const open = keyboardCovers(keyboardFocus(true, 1000), 320, 1200);
  expect(keyboardCovers(open, 0, 5000)).toEqual({shown: false, focused: true, intent: null});
});
