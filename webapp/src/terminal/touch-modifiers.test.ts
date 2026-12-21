import {expect, it} from 'vitest';
import {TouchModifiers} from './touch-modifiers';

it('a tap on Ctrl counts for one key', () => {
  const keys = new TouchModifiers();
  keys.press('ctrl', 0);
  keys.release('ctrl', 100);
  expect(keys.apply('c')).toBe('\x03');
  expect(keys.apply('c')).toBe('c');
});

it('a held Ctrl counts until it is let go, and does not stay', () => {
  const keys = new TouchModifiers();
  keys.press('ctrl', 0);
  expect(keys.apply('a')).toBe('\x01');
  expect(keys.apply('e')).toBe('\x05');
  keys.release('ctrl', 100);
  expect(keys.apply('e')).toBe('e');
});

it('a long hold without a key does not stay either', () => {
  const keys = new TouchModifiers();
  keys.press('alt', 0);
  keys.release('alt', 500);
  expect(keys.apply('b')).toBe('b');
});

it('Shift stays until the next tap, and joins the others', () => {
  const keys = new TouchModifiers();
  keys.press('shift', 0);
  keys.release('shift', 50);
  expect(keys.apply('a/')).toBe('A?');
  keys.press('alt', 100);
  keys.release('alt', 150);
  expect(keys.apply('b')).toBe('\x1bB');
  expect(keys.apply('b')).toBe('B');
  keys.press('shift', 200);
  keys.release('shift', 250);
  expect(keys.apply('b')).toBe('b');
});

it('leaves what is not a character alone', () => {
  const keys = new TouchModifiers();
  keys.press('ctrl', 0);
  expect(keys.apply('\x1b[A')).toBe('\x1b[A');
  expect(keys.apply(' ')).toBe('\0');
});
