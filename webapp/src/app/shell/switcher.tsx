import {MessageCircle, Smartphone, SquareTerminal} from 'lucide-react';
import {go, HOME, isChat, type Place} from '../state/place';
import type {Tab} from '../state/shell';
import {useWindow} from '../state/window';

const TABS: readonly {tab: Tab; label: string; Icon: typeof Smartphone}[] = [
  {tab: 'chat', label: 'Chat', Icon: MessageCircle},
  {tab: 'terminal', label: 'Terminal', Icon: SquareTerminal},
  {tab: 'phone', label: 'Phone', Icon: Smartphone},
];

/** On a small screen: one part at a time. */
export function Switcher({place}: {place: Place}) {
  const {layout, act} = useWindow();
  const shown: Tab = layout.phone ? 'phone' : layout.page ? 'chat' : 'terminal';
  return (
    <nav className="app-switcher" aria-label="Parts">
      {TABS.map(({tab, label, Icon}) => (
        <button
          key={tab}
          type="button"
          aria-current={tab === shown ? 'true' : undefined}
          onClick={() => {
            // from Missions and the like, Chat leads back to the chat
            if (tab === 'chat' && shown === 'chat' && !isChat(place)) go(HOME);
            act({tab});
          }}
        >
          <Icon aria-hidden="true" />
          {label}
        </button>
      ))}
    </nav>
  );
}
