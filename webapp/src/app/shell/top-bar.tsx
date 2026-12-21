import {MessageCircle, PanelLeft, Smartphone, SquarePen, SquareTerminal} from 'lucide-react';
import {isMac} from '../state/browser';
import {go, HOME, isChat, type Place} from '../state/place';
import {useWindow} from '../state/window';

/** Over the main area: the keys that show and hide the rest of the window. */
export function TopBar({place}: {place: Place}) {
  const {layout, act} = useWindow();
  const compact = layout.mode === 'compact';
  const alone = layout.terminal === 'full';
  const phoneAllowed = place.page !== 'settings' && place.page !== 'shop';
  return (
    <header className="app-bar">
      {(compact || !layout.sidebar) && (
        <div className="app-bar-pair">
          <button type="button" className="app-round s30" aria-label="Show the sidebar" title={`Show the sidebar${isMac ? '  ⌃⌘S' : ''}`} onClick={() => act('sidebar')}>
            <PanelLeft aria-hidden="true" />
          </button>
          <button
            type="button"
            className="app-round s30"
            aria-label="New chat"
            title="New chat"
            onClick={() => {
              go(HOME);
              act('show-chat');
            }}
          >
            <SquarePen aria-hidden="true" />
          </button>
        </div>
      )}
      {!compact && isChat(place) && (
        <button type="button" className="app-glass" title={`${alone ? 'Show' : 'Hide'} chat${isMac ? '  ⌃⌘C' : ''}`} onClick={() => act('chat')}>
          <MessageCircle aria-hidden="true" />
          {alone ? 'Show chat' : 'Hide chat'}
        </button>
      )}
      <span className="app-bar-space" />
      {!compact && !alone && (
        <button
          type="button"
          className="app-round s30"
          aria-label="Terminal"
          title={`${layout.terminal === 'dock' ? 'Hide' : 'Show'} the terminal  ⌃\``}
          aria-pressed={layout.terminal === 'dock'}
          onClick={() => act('terminal')}
        >
          <SquareTerminal aria-hidden="true" />
        </button>
      )}
      {!compact && phoneAllowed && !(alone && layout.phone) && (
        <button type="button" className="app-round s30" aria-label="Phone" title={`${layout.phone ? 'Hide' : 'Show'} the phone`} aria-pressed={layout.phone} onClick={() => act('phone')}>
          <Smartphone aria-hidden="true" />
        </button>
      )}
    </header>
  );
}
