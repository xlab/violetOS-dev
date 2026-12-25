import '@fontsource-variable/nunito/wght.css';
import {useCallback, useEffect, useState} from 'react';
import type {Machine} from '../machine/types';
import {useMachine} from '../machine/use-machine';
import {PhonePanel} from '../phone/phone-panel';
import {TerminalPanes} from '../terminal/terminal-panes';
import {SourceBlock} from './agent/source-block';
import './app.css';
import {chats, useChats} from './chat/chats';
import {clearDraft} from './chat/draft';
import {Home} from './chat/home';
import {isRunning, runInChat} from './chat/run';
import {Thread} from './chat/thread';
import {ShopPage, VioletPage} from './pages/about';
import {AppsPage, GamesPage} from './pages/apps';
import {MissionsPage} from './pages/missions';
import {SettingsPage} from './pages/settings';
import {DockEdge} from './shell/dock-edge';
import {PageNote} from './shell/page-note';
import {Sidebar} from './shell/sidebar';
import {Switcher} from './shell/switcher';
import {TopBar} from './shell/top-bar';
import {missingForVm} from './state/browser';
import {go, usePlace, type Place} from './state/place';
import {autostart, dockHeight, usePref} from './state/prefs';
import {dockFit, type ShellAction} from './state/shell';
import {useFullScreen} from './state/full-screen';
import {followAppearance} from './state/theme';
import {useKeyboardRoom, useViewport} from './state/viewport';
import {useShell, WindowProvider} from './state/window';

followAppearance();
addEventListener('pagehide', chats.save);
addEventListener('storage', chats.sync);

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
  const fullScreen = useFullScreen(() => act('show-phone'));
  const full = fullScreen?.on;
  useKeyboardRoom();
  useShortcuts(act);
  useLeaveQuestion(machine);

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
        data-full={full || undefined}
        style={{'--dock': `${dock}px`} as React.CSSProperties}
      >
        <aside className="app-side" inert={!layout.sidebar || full}>
          <Sidebar place={place} />
        </aside>
        {compact && layout.sidebar && <button type="button" className="app-scrim" aria-label="Close the sidebar" onClick={() => act('close-drawer')} />}
        <main className="app-main" inert={full || (compact && (layout.phone || layout.sidebar))}>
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
        <aside className="app-phone" aria-label="Phone" inert={!full && (!layout.phone || (compact && layout.sidebar))}>
          <div className="app-phone-fill">
            <PhonePanel onClose={() => act(compact ? {tab: 'chat'} : collapsed ? 'chat' : 'phone')} fullScreen={fullScreen} />
          </div>
          {collapsed && !full && <SourceBlock />}
        </aside>
        {compact && !full && <Switcher place={place} />}
        <PageNote />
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
      return <MissionsPage />;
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

/** Closing the page ends the phone and its programs. Outside a Mac that is one Ctrl+W away,
 *  the shell's key for erasing a word, and no page can take that key from the browser. */
function useLeaveQuestion(machine: Machine) {
  useEffect(() => {
    if (import.meta.env.DEV) return; // the page reloads itself after a change
    const onLeave = (event: BeforeUnloadEvent) => {
      const {phase} = machine.getState();
      if (phase === 'off' || phase === 'failed') return;
      if (isRunning() || document.activeElement?.closest('.app-terminal')) event.preventDefault();
    };
    addEventListener('beforeunload', onLeave);
    return () => removeEventListener('beforeunload', onLeave);
  }, [machine]);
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
