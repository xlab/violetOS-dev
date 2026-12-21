import {afterEach, beforeEach, describe, expect, it, vi} from 'vitest';
import type {MachinePhase, PaneTransport, ShellPhase} from '../machine/types';
import {PaneSession, type SessionState} from './pane-session';

type Callbacks = Parameters<PaneTransport['connect']>[0];

function setup() {
  const connections: {callbacks: Callbacks; size?: {cols: number; rows: number}}[] = [];
  const sent: string[] = [];
  const sizes: [number, number][] = [];
  let disconnects = 0;
  const transport: PaneTransport = {
    connect: (callbacks, size) => void connections.push({callbacks, size}),
    disconnect: () => void disconnects++,
    sendInput: text => void sent.push(text),
    sendBytes: () => {},
    resize: (cols, rows) => void sizes.push([cols, rows]),
  };
  let state: SessionState = {status: 'idle', code: null, problem: ''};
  let read = () => {};
  let screen = '';
  const session = new PaneSession(transport, {
    write(data) {
      screen += typeof data === 'string' ? data : new TextDecoder().decode(data);
      return new Promise(resolve => (read = resolve));
    },
    onState: next => void (state = next),
  });
  const last = () => connections.at(-1)!.callbacks;
  return {
    session,
    connections,
    sent,
    sizes,
    phone: (phase: MachinePhase, shell: ShellPhase = 'waiting') => session.follow({phase, shell}),
    data: (text: string, callbacks = last()) => callbacks.onData(new TextEncoder().encode(text)),
    exit: (code: number | null, message = '') => last().onExit?.({code, message}),
    read: () => read(),
    last,
    get status() {
      return state.status;
    },
    get code() {
      return state.code;
    },
    get problem() {
      return state.problem;
    },
    get screen() {
      return screen;
    },
    get disconnects() {
      return disconnects;
    },
  };
}

/** A pane with a prompt. */
function live() {
  const pane = setup();
  pane.session.resize({cols: 80, rows: 24});
  pane.phone('running', 'connected');
  pane.data('$ ');
  return pane;
}

beforeEach(() => void vi.useFakeTimers());
afterEach(() => void vi.useRealTimers());

describe('PaneSession', () => {
  it('connects once the terminal has a size and the phone runs, in either order', () => {
    const first = setup();
    first.phone('running');
    expect(first.connections).toHaveLength(0);
    first.session.resize({cols: 100, rows: 30});
    expect(first.connections[0].size).toEqual({cols: 100, rows: 30});

    const second = setup();
    second.session.resize({cols: 80, rows: 24});
    second.phone('starting');
    second.phone('booting');
    expect(second.connections).toHaveLength(0);
    second.phone('running');
    second.phone('running', 'connected');
    expect(second.connections).toHaveLength(1);
    expect(second.status).toBe('connecting');
  });

  it('sends a size that changed while it was connecting, and no size twice', () => {
    const pane = setup();
    pane.session.resize({cols: 80, rows: 24});
    pane.phone('running');
    pane.session.resize({cols: 90, rows: 20});
    expect(pane.sizes).toEqual([]);
    pane.data('$ ');
    pane.session.resize({cols: 90, rows: 20});
    expect(pane.sizes).toEqual([[90, 20]]);
  });

  it('starts over by itself when the phone restarted, without a word from the transport', () => {
    const pane = live();
    const before = pane.last();
    pane.phone('off');
    expect(pane.disconnects).toBe(1);
    expect(pane.status).toBe('idle');
    pane.data('late', before);
    expect(pane.screen).toBe('$ ');
    pane.phone('starting');
    pane.phone('booting');
    pane.phone('running');
    expect(pane.connections).toHaveLength(2);
    expect(pane.screen).toContain('\x1b[?2004l');
  });

  it('reconnects a lost connection, but not a shell that ended', () => {
    const pane = live();
    pane.exit(null);
    expect(pane.status).toBe('idle');
    pane.phone('running', 'lost');
    expect(pane.connections).toHaveLength(1);
    vi.advanceTimersByTime(500);
    expect(pane.connections).toHaveLength(2);
    pane.data('$ ');
    pane.exit(3);
    expect([pane.status, pane.code]).toEqual(['ended', 3]);
    pane.phone('running', 'connected');
    vi.advanceTimersByTime(60_000);
    expect(pane.connections).toHaveLength(2);
  });

  it('tries less and less often while it fails, and at once when the shell is back', () => {
    const pane = live();
    pane.phone('running', 'lost');
    for (const wait of [500, 1000, 2000, 4000, 8000, 8000]) {
      const before = pane.connections.length;
      pane.exit(null);
      vi.advanceTimersByTime(wait - 1);
      expect(pane.connections).toHaveLength(before);
      vi.advanceTimersByTime(1);
      expect(pane.connections).toHaveLength(before + 1);
    }
    pane.exit(null);
    const before = pane.connections.length;
    pane.phone('running', 'connected');
    expect(pane.connections).toHaveLength(before + 1);
    vi.advanceTimersByTime(60_000);
    expect(pane.connections).toHaveLength(before + 1);
  });

  it('gives a new shell for Enter only after the old one ended', () => {
    const pane = live();
    pane.session.input('\r');
    pane.exit(0);
    pane.session.input('x');
    expect(pane.connections).toHaveLength(1);
    pane.session.input('\r');
    expect(pane.connections).toHaveLength(2);
    expect(pane.sent).toEqual(['\r']);
  });

  it('leaves clearing the screen to the shell, and does it when there is none', () => {
    const pane = live();
    pane.session.input('\f');
    expect(pane.sent).toEqual(['\f']);
    pane.exit(0);
    pane.session.input('\f');
    expect(pane.sent).toEqual(['\f']);
    expect(pane.screen).toMatch(/\x1b\[H\x1b\[2J$/);
    expect(pane.status).toBe('ended');
  });

  it('types commands when a shell is there, in order, over a half-typed line', async () => {
    const pane = setup();
    pane.session.run('ps');
    pane.session.run('ls /apps\n');
    pane.session.resize({cols: 80, rows: 24});
    pane.phone('running');
    expect(pane.sent).toEqual([]);
    pane.data('$ ');
    await Promise.resolve();
    expect(pane.sent).toEqual(['\x05\x15ps\r', '\x05\x15ls /apps\r']);
    pane.exit(0);
    pane.session.run('free');
    expect(pane.connections).toHaveLength(2);
    pane.data('$ ');
    await Promise.resolve();
    expect(pane.sent.at(-1)).toBe('\x05\x15free\r');
  });

  it('does not try where there is no shell', () => {
    const pane = setup();
    pane.session.resize({cols: 80, rows: 24});
    pane.phone('running', 'missing');
    expect(pane.connections).toHaveLength(0);
    const asked = live();
    asked.phone('running', 'missing');
    asked.exit(null);
    vi.advanceTimersByTime(60_000);
    expect(asked.connections).toHaveLength(1);
  });

  it('keeps what the transport said until a shell is there or the phone is off', () => {
    const pane = setup();
    pane.session.resize({cols: 80, rows: 24});
    pane.phone('running');
    pane.last().onError?.('It does not answer');
    expect([pane.status, pane.problem]).toEqual(['connecting', 'It does not answer']);
    pane.exit(null, 'No free pane');
    vi.advanceTimersByTime(500);
    expect([pane.status, pane.problem]).toEqual(['connecting', 'No free pane']);
    pane.data('$ ');
    expect(pane.problem).toBe('');
    pane.last().onError?.('Late');
    expect(pane.problem).toBe('');
    pane.exit(null, 'The phone was turned off');
    pane.phone('off');
    pane.phone('running');
    expect(pane.problem).toBe('');
  });

  it('tells the transport when the bytes were read', async () => {
    const pane = live();
    let done = false;
    void Promise.resolve(pane.data('much')).then(() => (done = true));
    await Promise.resolve();
    expect(done).toBe(false);
    pane.read();
    await vi.advanceTimersByTimeAsync(0);
    expect(done).toBe(true);
  });

  it('is silent after close', () => {
    const pane = live();
    pane.exit(null);
    pane.session.close();
    vi.advanceTimersByTime(60_000);
    expect(pane.connections).toHaveLength(1);
  });
});
