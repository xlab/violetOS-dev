/** Which parts of the window show (docs/specs/mac-ui.md 2.2), with the terminal
 *  dock the web adds. Pure: the window keeps the state, this says what it means. */

export type Tab = 'chat' | 'terminal' | 'phone';

export interface ShellState {
  sidebar: boolean;
  /** The phone panel is wanted... */
  phone: boolean;
  /** ...and was asked for: in a narrow window it then takes the sidebar's place. */
  phoneAsked: boolean;
  chatHidden: boolean;
  dock: boolean;
  /** Below COMPACT one part shows at a time; the sidebar slides over it. */
  tab: Tab;
  drawer: boolean;
}

export interface Surroundings {
  width: number;
  /** The new chat or a saved one: the only places Hide chat applies to. */
  atChat: boolean;
  /** Settings and Shop stand alone. */
  phoneAllowed: boolean;
}

export interface Layout {
  mode: 'wide' | 'narrow' | 'compact';
  sidebar: boolean;
  page: boolean;
  /** 'dock' under the page, 'full' in its place. */
  terminal: 'off' | 'dock' | 'full';
  phone: boolean;
}

/** Sidebar 248, phone 340 and 420 of chat. */
export const FITS_ALL = 1008;
export const COMPACT = 700;

export function layoutOf(state: ShellState, {width, atChat, phoneAllowed}: Surroundings): Layout {
  if (width < COMPACT) {
    return {
      mode: 'compact',
      sidebar: state.drawer,
      page: state.tab === 'chat',
      terminal: state.tab === 'terminal' ? 'full' : 'off',
      phone: state.tab === 'phone',
    };
  }
  const wide = width >= FITS_ALL;
  const collapsed = state.chatHidden && atChat;
  const phone = state.phone && phoneAllowed && (wide || !state.sidebar || state.phoneAsked);
  return {
    mode: wide ? 'wide' : 'narrow',
    sidebar: state.sidebar && (wide || !phone),
    page: !collapsed,
    terminal: collapsed ? 'full' : state.dock ? 'dock' : 'off',
    phone,
  };
}

export type ShellAction = 'sidebar' | 'phone' | 'show-phone' | 'chat' | 'show-chat' | 'terminal' | 'show-terminal' | {tab: Tab} | 'close-drawer';

export function shellAfter(state: ShellState, action: ShellAction, around: Surroundings): ShellState {
  const now = layoutOf(state, around);
  const compact = now.mode === 'compact';
  if (typeof action === 'object') return {...state, tab: action.tab, drawer: false};
  switch (action) {
    case 'sidebar':
      if (compact) return {...state, drawer: !state.drawer};
      return now.sidebar ? {...state, sidebar: false} : {...state, sidebar: true, phoneAsked: false};
    case 'close-drawer':
      return state.drawer ? {...state, drawer: false} : state;
    case 'phone':
      if (now.phone && !compact) return {...state, phone: false, phoneAsked: false};
      return {...state, phone: true, phoneAsked: true, tab: 'phone'};
    case 'show-phone':
      return {...state, phone: true, phoneAsked: true, tab: 'phone', drawer: false};
    case 'chat':
      if (compact) return {...state, tab: state.tab === 'chat' ? 'terminal' : 'chat'};
      return state.chatHidden ? {...state, chatHidden: false} : {...state, chatHidden: true, phone: true, phoneAsked: true};
    case 'show-chat':
      return {...state, chatHidden: false, tab: 'chat', drawer: false};
    case 'terminal':
      if (compact) return {...state, tab: state.tab === 'terminal' ? 'chat' : 'terminal'};
      // with the chat hidden the terminal is all there is
      return now.terminal === 'full' ? state : {...state, dock: !state.dock};
    case 'show-terminal':
      return compact ? {...state, tab: 'terminal'} : {...state, dock: true};
  }
}

const DOCK_LEAST = 120;
const PAGE_LEAST = 180;
/** Dragged below this, the dock closes. */
export const DOCK_CLOSES = 72;

/** The dock's height in a main area `room` high: as dragged, or a third of it. */
export function dockFit(wanted: number | null, room: number): number {
  const height = wanted ?? Math.min(360, room * 0.34);
  return Math.round(Math.max(DOCK_LEAST, Math.min(height, room - PAGE_LEAST)));
}
