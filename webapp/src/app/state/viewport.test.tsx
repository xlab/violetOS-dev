import {act} from 'react';
import {createRoot} from 'react-dom/client';
import {expect, test, vi} from 'vitest';
import {useKeyboardRoom} from './viewport';

function Probe() {
  useKeyboardRoom();
  return null;
}

test('the page ends above the keyboard, also when iOS has zoomed a little into the field', async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
  vi.stubGlobal('scrollTo', () => {});
  vi.stubGlobal('matchMedia', () => ({matches: true}));
  const view = Object.assign(new EventTarget(), {height: 700, scale: 1});
  vi.stubGlobal('visualViewport', view);
  const root = document.documentElement;
  vi.spyOn(root, 'clientHeight', 'get').mockReturnValue(700);
  await act(async () => createRoot(document.body).render(<Probe />));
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
