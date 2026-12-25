import {describe, expect, it} from 'vitest';
import {KEYBOARD_CLOSED, keyboardAsked, keyboardCovers, keyboardFocus, keyboardMeter} from './keyboard-state';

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

describe('the height of the keyboard', () => {
  const win = (outerHeight: number, innerHeight: number, outerWidth = 448, devicePixelRatio = 2.4) =>
    ({outerWidth, outerHeight, innerHeight, devicePixelRatio});

  it('is what the visual viewport lacks where the page keeps its height (Safari, Firefox)', () => {
    const height = keyboardMeter(false);
    expect(height(win(874, 714), 714, true)).toBe(0);
    expect(height(win(874, 714), 384, true)).toBe(330);
  });

  it('is found where the page shrinks too, with the numbers of two phones', () => {
    // Pixel 10 Pro XL, Chrome 159
    const pixel = keyboardMeter(true);
    expect(pixel(win(987, 864), 864, true)).toBe(0);
    expect(pixel(win(987, 537), 537, true)).toBe(327);
    expect(pixel(win(987, 864), 864, true)).toBe(0);
    // REDMAGIC 11 Pro, Chrome 159 with its toolbar at the bottom, which goes away with the keyboard
    const redmagic = keyboardMeter(true);
    expect(redmagic(win(974, 802), 802, true)).toBe(0);
    expect(redmagic(win(974, 570), 570, true)).toBeGreaterThan(140);
  });

  it('is nothing without a field in use, however high the bars of the browser are', () => {
    // REDMAGIC 11 Pro: back from full screen, where there were no bars
    const height = keyboardMeter(true);
    expect(height(win(974, 974), 974, false)).toBe(0);
    expect(height(win(974, 802), 802, false)).toBe(0);
    expect(height(win(974, 802), 802, true)).toBe(0);
    expect(height(win(974, 570), 570, true)).toBe(232);
  });

  it('survives a rotation with the keyboard open', () => {
    const height = keyboardMeter(true);
    height(win(987, 864), 864, true);
    height(win(987, 537), 537, true);
    expect(height(win(443, 537, 987), 537, true)).toBe(0); // on the way: the window has turned, the page has not
    expect(height(win(443, 130, 987), 130, true)).toBeGreaterThan(140);
    expect(height(win(443, 330, 987), 330, true)).toBe(0);
    expect(height(win(987, 864), 864, true)).toBe(0);
  });

  it('does not take a page loaded in a background tab for one with a keyboard', () => {
    const height = keyboardMeter(true);
    expect(height(win(0, 802, 0), 802, true)).toBe(0);
    expect(height(win(974, 802), 802, true)).toBe(0);
    expect(height(win(974, 570), 570, true)).toBeGreaterThan(140);
    // Its first window comes with the keyboard already open
    const late = keyboardMeter(true);
    late(win(0, 802, 0), 802, true);
    expect(late(win(974, 570), 570, true)).toBeGreaterThan(140);
    expect(late(win(974, 802), 802, true)).toBe(0);
  });

  it('does not take the zoom of the browser for a keyboard', () => {
    const height = keyboardMeter(true);
    height(win(987, 864), 864, true);
    expect(height(win(987, 691, 448, 3), 691, true)).toBe(0);
    expect(height(win(443, 220, 987, 3), 220, true)).toBe(0);
    expect(height(win(987, 691, 448, 3), 691, true)).toBe(0);
  });
});
