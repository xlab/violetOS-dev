import {describe, expect, it} from 'vitest';
import {dockFit, layoutOf, shellAfter, type ShellAction, type ShellState} from './shell';

const start: ShellState = {sidebar: true, phone: true, phoneAsked: false, chatHidden: false, dock: true, tab: 'chat', drawer: false};
const chat = (width: number) => ({width, atChat: true, phoneAllowed: true});
const after = (width: number, ...actions: ShellAction[]) => actions.reduce<ShellState>((state, action) => shellAfter(state, action, chat(width)), start);
const shown = (width: number, ...actions: ShellAction[]) => layoutOf(after(width, ...actions), chat(width));

describe('a window wide enough for all', () => {
  it('shows the sidebar, the page over the dock, and the phone', () => {
    expect(shown(1008)).toEqual({mode: 'wide', sidebar: true, page: true, terminal: 'dock', phone: true});
  });

  it('hides the chat for the terminal and brings the phone, then back to the same', () => {
    expect(shown(1440, 'phone', 'chat')).toMatchObject({page: false, terminal: 'full', phone: true});
    expect(shown(1440, 'chat', 'chat')).toMatchObject({page: true, terminal: 'dock', phone: true});
  });

  it('keeps pages in view while the chat is hidden', () => {
    const state = after(1440, 'chat');
    expect(layoutOf(state, {width: 1440, atChat: false, phoneAllowed: true})).toMatchObject({page: true, terminal: 'dock'});
    expect(layoutOf(state, {width: 1440, atChat: false, phoneAllowed: false}).phone).toBe(false);
  });

  it('brings a hidden chat back when one is opened', () => {
    expect(shown(1440, 'chat', 'show-chat')).toMatchObject({page: true, terminal: 'dock', phone: true});
    expect(shown(1440, 'show-chat')).toEqual(shown(1440));
    expect(shown(390, 'terminal', 'sidebar', 'show-chat')).toMatchObject({page: true, sidebar: false});
  });

  it('leaves the terminal alone when it is all there is', () => {
    expect(shown(1440, 'chat', 'terminal', 'chat').terminal).toBe('dock');
  });
});

describe('a window with room for one side', () => {
  it('starts with the sidebar and gives its place to the phone only when asked', () => {
    expect(shown(1007)).toMatchObject({mode: 'narrow', sidebar: true, phone: false});
    expect(shown(900, 'phone')).toMatchObject({sidebar: false, phone: true});
  });

  it('gives it back when the sidebar is asked for', () => {
    expect(shown(900, 'phone', 'sidebar')).toMatchObject({sidebar: true, phone: false});
    expect(shown(900, 'phone', 'phone')).toMatchObject({sidebar: true, phone: false});
  });

  it('shows the phone when the sidebar goes', () => {
    expect(shown(900, 'sidebar')).toMatchObject({sidebar: false, phone: true});
  });
});

describe('a phone browser', () => {
  it('shows one part at a time', () => {
    for (const actions of [[], ['terminal'], ['phone'], ['show-terminal'], ['show-phone']] as ShellAction[][]) {
      const {page, terminal, phone} = shown(390, ...actions);
      expect([page, terminal === 'full', phone].filter(Boolean)).toHaveLength(1);
    }
  });

  it('slides the sidebar over it, and away when a tab is chosen', () => {
    expect(shown(390, 'sidebar')).toMatchObject({sidebar: true, page: true});
    expect(shown(390, 'sidebar', {tab: 'phone'})).toMatchObject({sidebar: false, phone: true});
  });

  it('leaves the wide window as it was', () => {
    expect(layoutOf(after(390, 'sidebar', {tab: 'terminal'}), chat(1440))).toEqual(shown(1440));
  });
});

describe('dockFit', () => {
  it('takes a third at first, and what was dragged after that', () => {
    expect(dockFit(null, 820)).toBe(279);
    expect(dockFit(null, 1600)).toBe(360);
    expect(dockFit(500, 900)).toBe(500);
  });

  it('leaves the page some room, and is never too small to read', () => {
    expect(dockFit(900, 800)).toBe(620);
    expect(dockFit(10, 800)).toBe(120);
    expect(dockFit(400, 200)).toBe(120);
  });
});
