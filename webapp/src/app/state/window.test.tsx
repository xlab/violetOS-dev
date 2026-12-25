import {act} from 'react';
import {createRoot} from 'react-dom/client';
import {expect, test, vi} from 'vitest';
import {placeOf} from './place';
import {useShell} from './window';

test.for([
  ['', 'phone'],
  ['#/', 'phone'],
  ['#/chat/7', 'phone'],
  ['#/apps', 'page'],
  ['#/settings', 'page'],
])('a small screen begins with the phone, unless the address names a page: "%s"', async ([hash, first]) => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
  let shown: string[] = [];
  function Probe() {
    const {layout} = useShell(placeOf(hash), 405);
    shown = [layout.phone && 'phone', layout.page && 'page', layout.terminal === 'full' && 'terminal'].filter(part => part !== false);
    return null;
  }
  const root = createRoot(document.createElement('div'));
  await act(async () => root.render(<Probe />));
  expect(shown).toEqual([first]);
  await act(async () => root.unmount());
});
