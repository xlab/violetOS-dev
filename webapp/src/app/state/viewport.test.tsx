import {act} from 'react';
import {createRoot} from 'react-dom/client';
import {beforeEach, expect, test, vi} from 'vitest';
import {useKeyboardRoom} from './viewport';

function Probe() {
  useKeyboardRoom();
  return null;
}

const root = document.documentElement;
const scrolled = vi.fn();
let view: EventTarget & {height: number; scale: number};
let show: () => Promise<void>;

beforeEach(async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
  vi.stubGlobal('scrollTo', scrolled.mockClear());
  vi.stubGlobal('matchMedia', () => ({matches: true}));
  vi.stubGlobal('visualViewport', (view = Object.assign(new EventTarget(), {height: 700, scale: 1})));
  vi.spyOn(root, 'clientHeight', 'get').mockReturnValue(700);
  const page = createRoot(document.body);
  show = () => act(async () => page.render(<Probe />));
  return () => act(async () => page.unmount());
});

test('the page ends above the keyboard, also when iOS has zoomed a little into the field', async () => {
  await show();
  /** The height the page has, or '' for all of it. */
  const after = (height: number, scale: number) => {
    Object.assign(view, {height, scale}).dispatchEvent(new Event('resize'));
    const room = root.style.getPropertyValue('--view-height');
    expect(root.hasAttribute('data-keyboard')).toBe(room !== '');
    return room;
  };
  expect(after(400, 1)).toBe('400px');
  expect(after(700, 1)).toBe('');
  expect(after(388, 1.03)).toBe('388px');
  expect(after(680, 1.03)).toBe('');
  expect(after(350, 2)).toBe(''); // somebody looks closer
});

test('a page that iOS leaves scrolled goes back to its top; a zoomed one and Safari’s pull to refresh do not', async () => {
  await show();
  const after = (scrollY: number, scale = 1) => {
    vi.stubGlobal('scrollY', scrollY);
    Object.assign(view, {height: 700 / scale, scale}).dispatchEvent(new Event('scroll'));
    return scrolled.mock.calls.splice(0);
  };
  expect(after(62)).toEqual([[0, 0]]);
  expect(after(0)).toEqual([]);
  expect(after(62, 1.05)).toEqual([]);
  expect(after(62, 2)).toEqual([]);
  expect(after(-40)).toEqual([]);
});

test('the keyboard is noticed where the page shrinks with it (Chrome on Android)', async () => {
  document.head.innerHTML = '<meta name="viewport" content="width=device-width, interactive-widget=resizes-content">';
  const after = (height: number) => {
    vi.stubGlobal('innerHeight', height);
    vi.spyOn(root, 'clientHeight', 'get').mockReturnValue(height);
    Object.assign(view, {height}).dispatchEvent(new Event('resize'));
    return root.hasAttribute('data-keyboard');
  };
  vi.stubGlobal('outerHeight', 974);
  vi.stubGlobal('innerHeight', 802);
  Object.assign(view, {height: 802});
  await show();
  expect(after(974)).toBe(false); // full screen
  expect(after(802)).toBe(false);
  const field = document.body.appendChild(document.createElement('textarea'));
  field.focus();
  expect(after(570)).toBe(true);
  expect(after(802)).toBe(false);
  field.remove();
  document.head.innerHTML = '';
});
