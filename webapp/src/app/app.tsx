import '@fontsource-variable/nunito/wght.css';
import {lazy, Suspense, useCallback, useEffect, useState} from 'react';
import {useMachine} from '../machine/use-machine';
import {PhonePanel} from '../phone/phone-panel';
import {TerminalPanes} from '../terminal/terminal-panes';
import {SourceBlock} from './agent/source-block';
import './app.css';
import {chats, useChats} from './chat/chats';
import {clearDraft} from './chat/draft';
import {Home} from './chat/home';
import {runInChat} from './chat/run';
import {Thread} from './chat/thread';
import {ShopPage, VioletPage} from './pages/about';
import {AppsPage, GamesPage} from './pages/apps';
import {SettingsPage} from './pages/settings';
import {DockEdge} from './shell/dock-edge';
import {Sidebar} from './shell/sidebar';
import {Switcher} from './shell/switcher';
import {TopBar} from './shell/top-bar';
import {missingForVm} from './state/browser';
import {go, usePlace, type Place} from './state/place';
import {autostart, dockHeight, usePref} from './state/prefs';
import {dockFit, type ShellAction} from './state/shell';
import {followAppearance} from './state/theme';
import {useKeyboardRoom, useViewport} from './state/viewport';
import {useShell, WindowProvider} from './state/window';

const MissionsPage = lazy(() => import('./pages/missions'));

followAppearance();
addEventListener('pagehide', chats.save);

/** The window. The phone and the terminal stay mounted however it is arranged. */
export function App() {
  const machine = useMachine();
  const place = usePlace();
  const {width, height} = useViewport();
  const parts = useShell(place, width);
  const {layout, act} = parts;
  const wanted = usePref(dockHeight);
  const dock = dockFit(wanted, height);
  const [dragging, setDragging] = useState(false);
  useKeyboardRoom();
  useShortcuts(act);

  useEffect(() => {
    // a failure shows in the machine's state
    if (autostart.get() && !missingForVm()) machine.start().catch(() => {});
  }, [machine]);

  const send = useCallback(
    (command: string) => {
      const {chatId, runId} = chats.ask(place.page === 'chat' ? place.id : null, command);
      clearDraft();
      if (place.page !== 'chat' || place.id !== chatId) go({page: 'chat', id: chatId});
      void runInChat(machine, chats, chatId, runId, command);
    },
    [machine, place],
  );

  const compact = layout.mode === 'compact';
  const collapsed = !compact && layout.terminal === 'full';
  return (
    <WindowProvider value={parts}>
      <div
        className="app-window"
        data-mode={layout.mode}
        data-sidebar={layout.sidebar || undefined}
        data-phone={layout.phone || undefined}
        data-terminal={layout.terminal}
        data-dragging={dragging || undefined}
        style={{'--dock': `${dock}px`} as React.CSSProperties}
      >
        <aside className="app-side" inert={!layout.sidebar}>
          <Sidebar place={place} />
        </aside>
        {compact && layout.sidebar && <button type="button" className="app-scrim" aria-label="Close the sidebar" onClick={() => act('close-drawer')} />}
        <main className="app-main" inert={compact && (layout.phone || layout.sidebar)}>
          {(!compact || layout.page) && <TopBar place={place} />}
          <div className="app-page" hidden={!layout.page} key={place.page}>
            <PageOf place={place} onSend={send} />
          </div>
          <section className="app-terminal" aria-label="Terminal" inert={layout.terminal === 'off'}>
            {layout.terminal === 'dock' && <DockEdge height={dock} room={height} onDragging={setDragging} onClose={() => act('terminal')} />}
            <div className="app-terminal-body">
              <TerminalPanes visible={layout.terminal !== 'off'} />
            </div>
          </section>
        </main>
        <aside className="app-phone" aria-label="Phone" inert={!layout.phone || (compact && layout.sidebar)}>
          <div className="app-phone-fill">
            <PhonePanel onClose={() => act(compact ? {tab: 'chat'} : collapsed ? 'chat' : 'phone')} />
          </div>
          {collapsed && <SourceBlock />}
        </aside>
        {compact && <Switcher place={place} />}
      </div>
    </WindowProvider>
  );
}

function PageOf({place, onSend}: {place: Place; onSend(command: string): void}) {
  const list = useChats();
  switch (place.page) {
    case 'chat': {
      const chat = list.find(({id}) => id === place.id);
      return chat ? <Thread key={chat.id} chat={chat} onSend={onSend} /> : <Home onSend={onSend} />;
    }
    case 'missions':
      return (
        <Suspense>
          <MissionsPage />
        </Suspense>
      );
    case 'apps':
      return <AppsPage />;
    case 'games':
      return <GamesPage />;
    case 'violet':
      return <VioletPage />;
    case 'shop':
      return <ShopPage />;
    case 'settings':
      return <SettingsPage />;
    default:
      return <Home onSend={onSend} />;
  }
}

/** The Mac app's keys, and Ctrl+` for the terminal. They come before the terminal
 *  and the phone, which take every other key. */
function useShortcuts(act: (action: ShellAction) => void) {
  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (!event.ctrlKey || event.altKey || event.shiftKey || event.repeat) return;
      const action = event.metaKey ? {KeyS: 'sidebar' as const, KeyC: 'chat' as const}[event.code] : event.code === 'Backquote' ? 'terminal' : undefined;
      if (!action) return;
      event.preventDefault();
      event.stopPropagation();
      act(action);
    };
    addEventListener('keydown', onKeyDown, true);
    return () => removeEventListener('keydown', onKeyDown, true);
  }, [act]);
}
