import {beforeEach, describe, expect, it} from 'vitest';
import {createMockMachine} from '../machine/mock/mock-machine';
import type {MachineState} from '../machine/types';
import {MAX_PANES, paneIds} from './layout';
import type {SessionState} from './pane-session';
import {PaneSet, type CreatePane, type Pane} from './pane-set';

interface FakePane {
  ran: string[];
  closed: boolean;
  phases: string[];
  report(state: Partial<SessionState>): void;
}

/** Panes without a terminal: the DOM's focus is `keyboard`. */
function setup() {
  const made: FakePane[] = [];
  const page = {keyboard: -1};
  const create: CreatePane = (_machine, _look, _visible, _modifiers, host) => {
    const index = made.length;
    const pane: FakePane = {
      ran: [],
      closed: false,
      phases: [],
      report: state => host.onState({status: 'idle', code: null, problem: '', ...state}),
    };
    made.push(pane);
    return {
      view: {
        focus() {
          page.keyboard = index;
          host.onFocus(true);
        },
        setVisible() {},
        setLook() {},
        dispose() {},
      },
      session: {
        follow: (state: MachineState) => void pane.phases.push(state.phase),
        run: (command: string) => void pane.ran.push(command),
        renew() {},
        close: () => (pane.closed = true),
      },
    } as unknown as Pane;
  };
  const machine = createMockMachine();
  const set = new PaneSet(machine, create);
  set.setArea({left: 0, top: 0, width: 4000, height: 4000});
  set.start();
  return {set, made, page, machine, ids: () => paneIds(set.getState().layout)};
}

beforeEach(() => localStorage.clear());

describe('PaneSet', () => {
  it('makes no terminal before the panes are shown or needed', () => {
    const {set, made} = setup();
    expect(made).toHaveLength(0);
    set.run('ps');
    expect(made.map(pane => pane.ran)).toEqual([['ps']]);
    set.setVisible(true);
    expect(made).toHaveLength(1);
  });

  it('gives the keyboard to a new pane, and to a neighbour when it closes', () => {
    const {set, made, page, ids} = setup();
    set.setVisible(true);
    set.split('1', 'right');
    set.split('2', 'down');
    expect([ids(), set.getState().focused, page.keyboard]).toEqual([['1', '2', '3'], '3', 2]);
    set.close('3');
    expect([ids(), set.getState().focused, page.keyboard]).toEqual([['1', '2'], '2', 1]);
    expect(made[2].closed).toBe(true);
    set.close('1');
    expect(set.getState().focused).toBe('2');
  });

  it('stops at the most panes and says so', () => {
    const {set, ids} = setup();
    set.setVisible(true);
    for (let i = 0; i < MAX_PANES + 2; i++) set.split('1', i % 2 ? 'right' : 'down');
    expect(ids()).toHaveLength(MAX_PANES);
    expect(set.getState().notice?.text).toContain(String(MAX_PANES));
  });

  it('does without panes until one is asked for', () => {
    const {set, made, ids} = setup();
    set.setVisible(true);
    set.close('1');
    expect([ids(), set.getState().focused]).toEqual([[], null]);
    set.run('ls');
    expect(ids()).toEqual(['1']);
    expect([made.length, made[1].ran]).toEqual([2, ['ls']]);
  });

  it('runs a command in the pane used last without moving the keyboard', () => {
    const {set, made, page} = setup();
    set.setVisible(true);
    set.split('1', 'right');
    set.focus('1');
    set.setVisible(false);
    page.keyboard = -1;
    set.run('ls');
    expect([made[0].ran, made[1].ran, page.keyboard]).toEqual([['ls'], [], -1]);
  });

  it('keeps layout and text size for the next visit, but not nonsense', () => {
    const first = setup();
    first.set.setVisible(true);
    first.set.split('1', 'right');
    first.set.act('1', 'bigger');
    const saved = localStorage.getItem('violet.terminal')!;
    expect(JSON.parse(saved).fontSize).toBe(14);
    expect(setup().ids()).toEqual(['1', '2']);
    localStorage.setItem('violet.terminal', '{"layout":{"split":"up"},"fontSize":400}');
    const broken = setup();
    expect(broken.ids()).toEqual(['1']);
    broken.set.setVisible(true);
    broken.set.act('1', 'bigger');
    expect(JSON.parse(localStorage.getItem('violet.terminal')!).fontSize).toBe(14);
  });

  it('remembers that a pane was used, also when its shell is gone', () => {
    const {set, made} = setup();
    set.setVisible(true);
    made[0].report({status: 'connecting', problem: 'Slow'});
    expect(set.getState().panes['1']).toMatchObject({used: false, problem: 'Slow'});
    made[0].report({status: 'live'});
    made[0].report({status: 'ended', code: 2});
    expect(set.getState().panes['1']).toMatchObject({used: true, status: 'ended', code: 2, problem: ''});
  });

  it('starts anew in the same layout after a stop, deaf to the old panes', () => {
    const {set, made, ids} = setup();
    set.setVisible(true);
    set.split('1', 'right');
    set.stop();
    expect(made.every(pane => pane.closed)).toBe(true);
    made[0].report({status: 'live'});
    expect(set.getState().panes).toEqual({});
    set.start();
    expect([ids(), made.length]).toEqual([['1', '2'], 4]);
  });
});
