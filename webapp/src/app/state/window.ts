import {createContext, use, useCallback, useMemo, useState} from 'react';
import {isChat, type Place} from './place';
import {chatHidden, sidebarOpen} from './prefs';
import {layoutOf, shellAfter, type Layout, type ShellAction, type ShellState} from './shell';

export interface WindowParts {
  layout: Layout;
  act(action: ShellAction): void;
}

const WindowContext = createContext<WindowParts | null>(null);
export const WindowProvider = WindowContext.Provider;

/** Which parts show, and the way to change it. */
export function useWindow(): WindowParts {
  const parts = use(WindowContext);
  if (!parts) throw new Error('no WindowContext');
  return parts;
}

/** The dock is open at first when the window has the height for it. */
const DOCK_FROM = 820;

export function useShell(place: Place, width: number): WindowParts {
  const [state, setState] = useState<ShellState>(() => ({
    sidebar: sidebarOpen.get(),
    phone: true,
    phoneAsked: false,
    chatHidden: chatHidden.get(),
    dock: innerHeight >= DOCK_FROM,
    // a small screen begins with the phone, unless the address names a page
    tab: isChat(place) ? 'phone' : 'chat',
    drawer: false,
  }));
  const atChat = isChat(place);
  const phoneAllowed = place.page !== 'settings' && place.page !== 'shop';
  const act = useCallback(
    (action: ShellAction) =>
      setState(state => {
        const next = shellAfter(state, action, {width, atChat, phoneAllowed});
        sidebarOpen.set(next.sidebar);
        chatHidden.set(next.chatHidden);
        return next;
      }),
    [width, atChat, phoneAllowed],
  );
  const layout = useMemo(() => layoutOf(state, {width, atChat, phoneAllowed}), [state, width, atChat, phoneAllowed]);
  return useMemo(() => ({layout, act}), [layout, act]);
}
