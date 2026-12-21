import {Ellipsis, Flag, Gamepad2, LayoutGrid, PanelLeft, Settings, ShoppingBag, Smartphone, SquarePen, type LucideIcon} from 'lucide-react';
import {useEffect, useState, type FormEvent, type MouseEvent, type ReactNode} from 'react';
import {useMachineState} from '../../machine/use-machine';
import {ago, chats, useChats, type Chat} from '../chat/chats';
import {stopRun} from '../chat/run';
import {isMac} from '../state/browser';
import {go, HOME, isChat, type Page, type Place} from '../state/place';
import {useWindow} from '../state/window';
import {Dialog} from '../ui/dialog';
import {Popover, type Anchor} from '../ui/popover';

export function Sidebar({place}: {place: Place}) {
  const {act} = useWindow();
  const list = useChats();
  const appCount = useMachineState(state => state.apps.filter(app => app.name !== 'home').length);
  const now = useMinute();
  const visit = (to: Place) => {
    go(to);
    act(isChat(to) ? 'show-chat' : {tab: 'chat'});
  };
  const row = (page: Page, label: string, icon: LucideIcon, trailing?: ReactNode) => (
    <Row icon={icon} selected={place.page === page} onClick={() => visit({page})}>
      <span className="app-row-title">{label}</span>
      {trailing}
    </Row>
  );
  return (
    <nav className="app-sidebar" aria-label="Violet">
      <div className="app-sidebar-top">
        <button type="button" className="app-round s28" aria-label="Hide the sidebar" title={`Hide the sidebar${isMac ? '  ⌃⌘S' : ''}`} onClick={() => act('sidebar')}>
          <PanelLeft aria-hidden="true" />
        </button>
      </div>
      <Row icon={SquarePen} selected={place.page === 'home'} onClick={() => visit(HOME)}>
        <span className="app-row-title">New chat</span>
      </Row>
      {row('missions', 'Missions', Flag)}
      {row('apps', 'Apps', LayoutGrid, appCount > 0 && <span className="app-row-count">{appCount}</span>)}
      {row('games', 'Games', Gamepad2)}
      <h2>Chats</h2>
      <ul className="app-history">
        {(place.page === 'home' || !list.length) && (
          <li>
            <Row onClick={() => visit(HOME)}>
              <span className="app-row-title">New chat</span>
              <span className="app-row-when">Now</span>
            </Row>
          </li>
        )}
        {list.map(chat => (
          <ChatRow key={chat.id} chat={chat} when={ago(chat.at, now)} selected={place.page === 'chat' && place.id === chat.id} onOpen={() => visit({page: 'chat', id: chat.id})} />
        ))}
      </ul>
      {row('violet', 'Violet', Smartphone)}
      {row('shop', 'Shop', ShoppingBag)}
      {row('settings', 'Settings', Settings)}
    </nav>
  );
}

interface RowProps {
  icon?: LucideIcon;
  selected?: boolean;
  onClick(): void;
  children: ReactNode;
}

function Row({icon: Icon, selected, onClick, children}: RowProps) {
  return (
    <button type="button" className={Icon ? 'app-row' : 'app-row two'} aria-current={selected ? 'page' : undefined} onClick={onClick}>
      {Icon && <Icon aria-hidden="true" />}
      {children}
    </button>
  );
}

function ChatRow({chat, when, selected, onOpen}: {chat: Chat; when: string; selected: boolean; onOpen(): void}) {
  const [menu, setMenu] = useState<Anchor | null>(null);
  const [renaming, setRenaming] = useState(false);
  const openMenu = (event: MouseEvent) => {
    event.preventDefault();
    setMenu({x: event.clientX, y: event.clientY});
  };
  const remove = () => {
    for (const run of chat.runs) stopRun(run.id);
    chats.remove(chat.id);
    if (selected) go(HOME);
  };
  return (
    <li className="app-chat-row" data-menu={menu ? '' : undefined} onContextMenu={openMenu}>
      <Row selected={selected} onClick={onOpen}>
        <span className="app-row-title">{chat.title}</span>
        <span className="app-row-when">{when}</span>
      </Row>
      <button
        type="button"
        className="app-plain-key"
        aria-label={`Options for ${chat.title}`}
        aria-haspopup="menu"
        aria-expanded={!!menu}
        onClick={event => setMenu(menu ? null : event.currentTarget)}
      >
        <Ellipsis aria-hidden="true" />
      </button>
      {menu && (
        <Popover anchor={menu} role="menu" label={chat.title} onClose={() => setMenu(null)}>
          <button
            type="button"
            role="menuitem"
            onClick={() => {
              setMenu(null);
              setRenaming(true);
            }}
          >
            Rename
          </button>
          <button type="button" role="menuitem" className="danger" onClick={remove}>
            Delete chat
          </button>
        </Popover>
      )}
      {renaming && <Rename chat={chat} onEnd={() => setRenaming(false)} />}
    </li>
  );
}

function Rename({chat, onEnd}: {chat: Chat; onEnd(): void}) {
  const [title, setTitle] = useState(chat.title);
  return (
    <Dialog
      title="Rename chat"
      action="Rename"
      onCancel={onEnd}
      onDone={() => {
        chats.rename(chat.id, title);
        onEnd();
      }}
    >
      <input aria-label="Name" value={title} maxLength={120} autoFocus onFocus={event => event.target.select()} onInput={(event: FormEvent<HTMLInputElement>) => setTitle(event.currentTarget.value)} />
    </Dialog>
  );
}

/** The time, a minute at a time. */
function useMinute(): number {
  const [now, setNow] = useState(Date.now);
  useEffect(() => {
    const timer = setInterval(() => setNow(Date.now()), 60_000);
    return () => clearInterval(timer);
  }, []);
  return now;
}
