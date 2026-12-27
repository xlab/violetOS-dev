// @vitest-environment jsdom
import {act, useRef} from 'react';
import {createRoot} from 'react-dom/client';
import {expect, test, vi} from 'vitest';
import {useSoftKeyboard} from './soft-keyboard';

test('a window that gets shorter for the keyboard leaves nothing for the terminal to keep free', async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
  const view = Object.assign(new EventTarget(), {height: 900, offsetTop: 0, scale: 1});
  vi.stubGlobal('visualViewport', view);
  const watched = new Map<Element, () => void>();
  vi.stubGlobal('ResizeObserver', class {
    constructor(private listener: () => void) {}
    observe(part: Element) { watched.set(part, this.listener); }
    disconnect() {}
  });

  let bottom = 900; // of the terminal
  let covered = -1;
  function Terminal() {
    const root = useRef<HTMLDivElement>(null);
    covered = useSoftKeyboard(true, true, root).covered;
    return <div ref={node => { root.current = node; if (node) node.getBoundingClientRect = () => ({bottom}) as DOMRect; }} />;
  }
  document.body.innerHTML = '<div></div>';
  const page = createRoot(document.body.firstElementChild!);
  await act(async () => page.render(<Terminal />));
  expect(covered).toBe(0);

  // The keyboard comes in two steps. Each time the terminal hears of it first, and then the window follows. The
  // terminal keeps its height and only moves.
  for (const height of [520, 400]) {
    view.height = height;
    await act(async () => view.dispatchEvent(new Event('resize')));
    bottom = height;
    await act(async () => watched.get(document.body.firstElementChild!)?.());
    expect(covered).toBe(0);
  }
  await act(async () => page.unmount());
});
