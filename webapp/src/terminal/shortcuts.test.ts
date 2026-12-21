import {describe, expect, it} from 'vitest';
import {opensLinks, paneAction} from './shortcuts';

const press = (keys: string, key: string, code = '', altGraph = false) => ({
  key,
  code,
  ctrlKey: keys.includes('c'),
  shiftKey: keys.includes('s'),
  altKey: keys.includes('a'),
  metaKey: keys.includes('m'),
  getModifierState: (name: string) => altGraph && name === 'AltGraph',
});

describe('pane keys', () => {
  it('leaves the shell its control keys', () => {
    for (const key of 'acdefklruwyz') expect(paneAction(press('c', key, `Key${key.toUpperCase()}`), false)).toBeNull();
    expect(paneAction(press('', 'Enter', 'Enter'))).toBeNull();
    expect(paneAction(press('c', '[', 'BracketLeft'))).toBeNull();
  });

  it('leaves the browser its own', () => {
    for (const [mods, key, code] of [
      ['c', '=', 'Equal'],
      ['c', '-', 'Minus'],
      ['cs', '+', 'Equal'],
      ['cs', 'T', 'KeyT'],
      ['cs', 'N', 'KeyN'],
      ['cs', 'W', 'KeyW'],
      ['m', 'f', 'KeyF'],
      ['m', 'd', 'KeyD'],
      ['ms', '[', 'BracketLeft'],
    ])
      for (const mac of [true, false]) expect(paneAction(press(mods, key, code), mac)).toBeNull();
  });

  it('copies with Cmd on a Mac only, with Ctrl+Shift everywhere, on any layout', () => {
    expect(paneAction(press('m', 'c', 'KeyC'), true)).toBe('copy');
    expect(paneAction(press('m', 'c', 'KeyC'), false)).toBeNull();
    expect(paneAction(press('cs', 'С', 'KeyC'), false)).toBe('copy');
    expect(paneAction(press('m', 'м', 'KeyV'), true)).toBe('paste');
    // Dvorak: J is where C is on QWERTY.
    expect(paneAction(press('m', 'j', 'KeyC'), true)).toBeNull();
  });

  it('splits with Enter, the other way with Alt', () => {
    expect(paneAction(press('cs', 'Enter', 'Enter'))).toBe('split-right');
    expect(paneAction(press('csa', 'Enter', 'NumpadEnter'))).toBe('split-down');
  });

  it('does not take the characters of AltGr', () => {
    expect(paneAction(press('ca', '=', 'Equal'))).toBe('bigger');
    expect(paneAction(press('ca', '}', 'Digit0', true))).toBeNull();
  });

  it('opens links with Cmd on a Mac and Ctrl elsewhere', () => {
    expect(opensLinks({metaKey: true, ctrlKey: false, altKey: false}, true)).toBe(true);
    expect(opensLinks({metaKey: false, ctrlKey: true, altKey: false}, true)).toBe(false);
    expect(opensLinks({metaKey: false, ctrlKey: true, altKey: false}, false)).toBe(true);
  });
});
