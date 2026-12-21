import type {Machine} from '../machine/types';
import {copyText, readClipboard} from './clipboard';
import {boxes, hasRoom, MAX_PANES, newPaneId, paneIds, parseLayout, removePane, setRatio, splitPane, type Box, type Layout, type SplitDirection} from './layout';
import {PaneSession, type SessionState} from './pane-session';
import type {Look} from './renderer';
import type {PaneAction} from './shortcuts';
import {COARSE_POINTER, TerminalView, type TerminalHost} from './terminal-view';
import {followTheme, pageTheme} from './themes';
import {TouchModifiers} from './touch-modifiers';

export interface PaneInfo extends SessionState {
  title: string;
  /** Something was printed: messages must not cover it. */
  used: boolean;
}

export interface PanesState {
  layout: Layout | null;
  focused: string | null;
  /** By pane id. A pane of the layout is missing here until it is first needed. */
  panes: Readonly<Record<string, PaneInfo>>;
  /** The pane whose search field is open. */
  finding: string | null;
  /** The keyboard goes to a terminal. */
  typing: boolean;
  menu: {pane: string; x: number; y: number} | null;
  /** A short message about the last thing asked for. */
  notice: {pane: string; text: string} | null;
}

export interface Pane {
  view: TerminalView;
  session: PaneSession;
}

export type CreatePane = (
  machine: Machine,
  look: Look,
  visible: boolean,
  modifiers: TouchModifiers,
  host: Omit<TerminalHost, 'onInput' | 'onResize'> & {onState(state: SessionState): void},
) => Pane;

const STORAGE_KEY = 'violet.terminal';
const FONT_SIZE = {normal: 13, least: 9, most: 24};
const NOTICE_MS = 3000;

const createPane: CreatePane = (machine, look, visible, modifiers, host) => {
  const session = new PaneSession(machine.openPane(), {
    write: data => view.write(data),
    onState: host.onState,
  });
  const view = new TerminalView(look, visible, modifiers, {
    ...host,
    onInput: text => session.input(text),
    onResize: grid => session.resize(grid),
  });
  return {view, session};
};

function load(): {layout: Layout; fontSize: number} {
  let saved: {layout?: unknown; fontSize?: unknown} = {};
  try {
    saved = JSON.parse(localStorage.getItem(STORAGE_KEY) ?? '{}') ?? {};
  } catch {
    // No storage, or not ours: start afresh.
  }
  const size = Number(saved.fontSize);
  return {
    layout: parseLayout(saved.layout) ?? {pane: '1'},
    fontSize: size >= FONT_SIZE.least && size <= FONT_SIZE.most ? size : FONT_SIZE.normal,
  };
}

/** The panes, their layout and which of them has the keyboard. */
export class PaneSet {
  readonly modifiers = new TouchModifiers();
  private readonly live = new Map<string, Pane>();
  private readonly listeners = new Set<() => void>();
  private state: PanesState;
  private look: Look;
  private visible = false;
  private area: Box = {left: 0, top: 0, width: 0, height: 0};
  private unfollow: (() => void)[] = [];
  private noticeTimer: ReturnType<typeof setTimeout> | undefined;

  constructor(
    private readonly machine: Machine,
    private readonly create: CreatePane = createPane,
  ) {
    const {layout, fontSize} = load();
    this.look = {theme: pageTheme(), fontSize};
    this.state = {layout, focused: paneIds(layout)[0], panes: {}, finding: null, typing: false, menu: null, notice: null};
  }

  subscribe = (listener: () => void) => {
    this.listeners.add(listener);
    return () => void this.listeners.delete(listener);
  };

  getState = () => this.state;

  start(): void {
    const follow = () => {
      for (const {session} of this.live.values()) session.follow(this.machine.getState());
    };
    this.unfollow = [
      this.machine.subscribe(follow),
      followTheme(theme => this.setLook({...this.look, theme})),
    ];
    this.setLook({...this.look, theme: pageTheme()});
    if (this.visible) this.fill();
  }

  /** Ends every shell. start() begins again with new ones in the same layout. */
  stop(): void {
    for (const unfollow of this.unfollow.splice(0)) unfollow();
    clearTimeout(this.noticeTimer);
    for (const id of [...this.live.keys()]) this.end(id);
    this.set({panes: {}, finding: null, typing: false, menu: null, notice: null});
  }

  view(id: string): TerminalView | undefined {
    return this.live.get(id)?.view;
  }

  setVisible(visible: boolean): void {
    this.visible = visible;
    if (visible) this.fill();
    else this.set({menu: null, typing: false});
    for (const {view} of this.live.values()) view.setVisible(visible);
  }

  setArea(area: Box): void {
    this.area = area;
  }

  /** The pane used last takes the keyboard. */
  focusCurrent(): void {
    const {focused} = this.state;
    // On a phone or tablet this would raise the keyboard over half the page.
    if (focused && this.visible && !COARSE_POINTER) this.view(focused)?.focus();
  }

  focus(id: string): void {
    if (id !== this.state.focused) this.set({focused: id});
    this.focusCurrent();
  }

  open(): void {
    if (this.state.layout) return;
    this.setLayout({pane: '1'}, '1');
    this.focusCurrent();
  }

  /** Why a pane cannot be split now, or null when it can. */
  refusal(id: string, direction: SplitDirection): string | null {
    const {layout} = this.state;
    if (!layout) return 'There is no pane to split';
    if (paneIds(layout).length >= MAX_PANES) return `${MAX_PANES} panes are the most`;
    const box = boxes(layout, this.area).panes.get(id);
    return box && hasRoom(box, direction) ? null : 'No room for another pane here';
  }

  split(id: string, direction: SplitDirection): void {
    const {layout} = this.state;
    const refusal = this.refusal(id, direction);
    if (!layout || refusal) return this.notify(id, refusal ?? '');
    const added = newPaneId(layout);
    this.setLayout(splitPane(layout, id, added, direction), added);
    this.focusCurrent();
  }

  close(id: string): void {
    const {layout, focused, finding, panes} = this.state;
    if (!layout) return;
    const before = paneIds(layout);
    const next = removePane(layout, id);
    this.end(id);
    const {[id]: _closed, ...rest} = panes;
    this.set({panes: rest, finding: finding === id ? null : finding});
    const neighbour = before[before.indexOf(id) - 1] ?? before[1] ?? null;
    this.setLayout(next, focused === id ? neighbour : focused);
    this.focusCurrent();
  }

  setRatio(path: string, ratio: number): void {
    if (this.state.layout) this.setLayout(setRatio(this.state.layout, path, ratio), this.state.focused);
  }

  /** Types a command line into the pane used last. Leaves the keyboard where it is. */
  run(command: string): void {
    if (!this.state.layout) this.setLayout({pane: '1'}, '1');
    this.fill();
    this.live.get(this.state.focused!)?.session.run(command);
  }

  renew(id: string): void {
    this.live.get(id)?.session.renew();
    this.focus(id);
  }

  act(id: string, action: PaneAction): void {
    const view = this.view(id);
    if (!view) return;
    switch (action) {
      case 'copy':
        return void copyText(view.selection()).then(result => {
          if (result === 'blocked') this.notify(id, 'The browser did not let the text be copied');
        });
      case 'paste':
        return void readClipboard().then(text => {
          if (text) view.paste(text);
          else if (text === null) this.notify(id, 'The browser did not let the clipboard be read');
        });
      case 'select-all':
        return view.selectAll();
      case 'find':
        if (view.canFind()) this.set({finding: id});
        else this.notify(id, 'Search needs WebGPU, which this browser does not have');
        return;
      case 'split-right':
        return this.split(id, 'right');
      case 'split-down':
        return this.split(id, 'down');
      case 'close':
        return this.close(id);
      case 'next':
        return this.step(1);
      case 'previous':
        return this.step(-1);
      case 'bigger':
        return this.setFontSize(this.look.fontSize + 1);
      case 'smaller':
        return this.setFontSize(this.look.fontSize - 1);
      case 'normal-size':
        return this.setFontSize(FONT_SIZE.normal);
    }
  }

  endFind(): void {
    const {finding} = this.state;
    if (!finding) return;
    void this.view(finding)?.find('', true).catch(() => {});
    this.set({finding: null});
    this.focus(finding);
  }

  closeMenu(): void {
    this.set({menu: null});
  }

  private step(by: 1 | -1): void {
    const ids = paneIds(this.state.layout);
    const at = ids.indexOf(this.state.focused ?? '');
    this.focus(ids[(at + by + ids.length) % ids.length]);
  }

  private setFontSize(size: number): void {
    const fontSize = Math.min(FONT_SIZE.most, Math.max(FONT_SIZE.least, size));
    this.setLook({...this.look, fontSize});
    this.save();
  }

  private setLook(look: Look): void {
    this.look = look;
    for (const {view} of this.live.values()) view.setLook(look);
  }

  private notify(pane: string, text: string): void {
    clearTimeout(this.noticeTimer);
    this.set({notice: {pane, text}});
    this.noticeTimer = setTimeout(() => this.set({notice: null}), NOTICE_MS);
  }

  private setLayout(layout: Layout | null, focused: string | null): void {
    this.set({layout, focused});
    if (this.visible) this.fill();
    this.save();
  }

  /** Every pane of the layout gets its terminal and its shell. */
  private fill(): void {
    for (const id of paneIds(this.state.layout)) {
      if (this.live.has(id)) continue;
      const change = (info: Partial<PaneInfo>) => {
        const now = this.state.panes[id];
        if (now) this.set({panes: {...this.state.panes, [id]: {...now, ...info}}});
      };
      this.set({panes: {...this.state.panes, [id]: {status: 'idle', code: null, problem: '', title: '', used: false}}});
      const pane = this.create(this.machine, this.look, this.visible, this.modifiers, {
        onState: state => change(state.status === 'live' ? {...state, used: true} : state),
        onTitle: title => change({title}),
        onFocus: focused => {
          if (focused) this.set({focused: id, typing: true});
          else if (this.state.focused === id) this.set({typing: false});
        },
        onAction: action => this.act(id, action),
        onMenu: (x, y) => this.set({focused: id, menu: {pane: id, x, y}}),
      });
      this.live.set(id, pane);
      pane.session.follow(this.machine.getState());
    }
  }

  private end(id: string): void {
    const pane = this.live.get(id);
    this.live.delete(id);
    pane?.session.close();
    pane?.view.dispose();
  }

  private set(change: Partial<PanesState>): void {
    this.state = {...this.state, ...change};
    for (const listener of this.listeners) listener();
  }

  private save(): void {
    try {
      localStorage.setItem(STORAGE_KEY, JSON.stringify({layout: this.state.layout, fontSize: this.look.fontSize}));
    } catch {
      // Private windows may refuse; the panes work without it.
    }
  }
}
