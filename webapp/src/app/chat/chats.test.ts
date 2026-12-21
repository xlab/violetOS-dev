import {beforeEach, describe, expect, it, vi} from 'vitest';
import type {Machine, MachineState} from '../../machine/types';
import {ago, ChatStore} from './chats';
import {runInChat, shellReady, stopRun} from './run';

class Memory {
  data = new Map<string, string>();
  limit = Infinity;
  getItem = (key: string) => this.data.get(key) ?? null;
  setItem = (key: string, value: string) => {
    if (value.length > this.limit) throw new DOMException('full', 'QuotaExceededError');
    this.data.set(key, value);
  };
}

let memory: Memory;
let store: ChatStore;
beforeEach(() => {
  memory = new Memory();
  store = new ChatStore(memory);
});
const reopened = () => {
  store.save();
  return new ChatStore(memory);
};

describe('ChatStore', () => {
  it('names a chat after its first command and keeps the name', () => {
    const {chatId} = store.ask(null, '  ls   /apps\nsecond line');
    store.ask(chatId, 'pwd');
    expect(store.list()).toHaveLength(1);
    expect(store.get(chatId)).toMatchObject({title: 'ls /apps', runs: [{command: '  ls   /apps\nsecond line'}, {command: 'pwd'}]});
    expect(store.ask(null, 'x'.repeat(99)).chatId && store.list()[0].title).toHaveLength(60);
  });

  it('puts the chat asked last on top', () => {
    const first = store.ask(null, 'first', 1).chatId;
    store.ask(null, 'second', 2);
    store.ask(first, 'again', 3);
    expect(store.list().map(chat => chat.title)).toEqual(['first', 'second']);
  });

  it('asks in a new chat when the old one was deleted', () => {
    const {chatId} = store.ask(null, 'one');
    store.remove(chatId);
    expect(store.ask(chatId, 'two').chatId).not.toBe(chatId);
  });

  it('ignores output for a deleted chat', () => {
    const {chatId, runId} = store.ask(null, 'yes');
    store.remove(chatId);
    store.update(chatId, runId, {output: 'y'});
    expect(store.list()).toEqual([]);
  });

  it('does not take an empty name', () => {
    const {chatId} = store.ask(null, 'ls');
    store.rename(chatId, '   ');
    expect(store.get(chatId)?.title).toBe('ls');
  });

  it('comes back after a reload, with what was running ended', () => {
    const {chatId, runId} = store.ask(null, 'ls');
    store.update(chatId, runId, {state: 'done', code: 0, output: 'apps'});
    store.ask(chatId, 'sleep 99');
    const runs = reopened().get(chatId)?.runs;
    expect(runs?.[0]).toMatchObject({state: 'done', code: 0, output: 'apps'});
    expect(runs?.[1]).toMatchObject({state: 'failed', problem: 'The page was closed before this ended.'});
  });

  it('keeps the chats when their output is over the quota', () => {
    const {chatId, runId} = store.ask(null, 'cat big');
    store.update(chatId, runId, {state: 'done', output: `${'x'.repeat(9_000)}\nthe end`});
    memory.limit = 2_000;
    expect(reopened().get(chatId)?.runs[0]).toMatchObject({command: 'cat big', output: 'the end', cut: true});
  });

  it('starts empty from anything else in storage', () => {
    memory.data.set('violet.chats', '{"a":1}');
    expect(new ChatStore(memory).list()).toEqual([]);
    memory.data.set('violet.chats', '[null,{"id":"x"},3]');
    expect(new ChatStore(memory).list()).toEqual([]);
    memory.data.set('violet.chats', 'not json');
    expect(new ChatStore(memory).list()).toEqual([]);
  });
});

describe('two tabs', () => {
  let other: ChatStore;
  const titles = (of: ChatStore) => of.list().map(chat => chat.title);
  beforeEach(() => {
    const {chatId, runId} = store.ask(null, 'old', 1);
    store.update(chatId, runId, {state: 'done', code: 0});
    store.save();
    other = new ChatStore(memory);
  });

  it('leaves alone what the other wrote when it has nothing to write', () => {
    other.ask(null, 'theirs', 2);
    other.save();
    store.save();
    expect(titles(new ChatStore(memory))).toEqual(['theirs', 'old']);
  });

  it('keeps the chats of both when both have something to write', () => {
    other.ask(null, 'theirs', 2);
    other.save();
    store.ask(null, 'mine', 3);
    store.save();
    expect(titles(new ChatStore(memory))).toEqual(['mine', 'theirs', 'old']);
    expect(titles(store)).toEqual(['mine', 'theirs', 'old']);
  });

  it('shows what the other changed and deleted, and does not bring it back', () => {
    const {chatId} = other.ask(null, 'theirs', 2);
    other.remove(other.list()[1].id);
    other.save();
    const told = vi.fn();
    store.subscribe(told);
    store.sync();
    expect(titles(store)).toEqual(['theirs']);
    expect(told).toHaveBeenCalledOnce();
    store.sync();
    expect(told).toHaveBeenCalledOnce();
    other.rename(chatId, 'renamed');
    other.save();
    store.ask(null, 'mine', 3);
    store.save();
    expect(titles(new ChatStore(memory))).toEqual(['mine', 'renamed']);
  });

  it('keeps a command that runs here, and says that one there runs elsewhere', () => {
    const {chatId, runId} = store.ask(null, 'yes', 2);
    store.save();
    other.sync();
    expect(other.get(chatId)?.runs[0]).toMatchObject({state: 'failed', problem: expect.stringContaining('another tab')});
    other.rename(chatId, 'renamed');
    other.save();
    store.sync();
    expect(store.get(chatId)?.runs[0].state).toBe('waiting');
    store.update(chatId, runId, {state: 'done', code: 0, output: 'y'});
    store.save();
    other.sync();
    expect(other.get(chatId)?.runs[0]).toMatchObject({state: 'done', output: 'y'});
  });

  it('keeps the whole of a long output that the storage has only the end of', () => {
    const {chatId, runId} = store.ask(null, 'cat big', 2);
    store.update(chatId, runId, {state: 'done', output: 'line\n'.repeat(9_000)});
    store.save();
    other.sync();
    other.ask(null, 'theirs', 3);
    other.save();
    store.sync();
    expect(titles(store)).toEqual(['theirs', 'cat big', 'old']);
    expect(store.get(chatId)?.runs[0].output).toHaveLength(45_000);
  });

  it('keeps its chats when the storage was cleared', () => {
    memory.data.clear();
    store.sync();
    expect(titles(store)).toEqual(['old']);
  });
});

/** A phone whose state the test sets. */
function phone(start: Partial<MachineState>) {
  const listeners = new Set<() => void>();
  let state = {phase: 'off', detail: '', shell: 'waiting', ...start} as MachineState;
  const machine = {
    getState: () => state,
    subscribe(listener: () => void) {
      listeners.add(listener);
      return () => void listeners.delete(listener);
    },
    start: vi.fn(async () => {}),
    run: vi.fn(async () => ({code: 0, output: ''})),
  };
  const set = (next: Partial<MachineState>) => {
    state = {...state, ...next};
    for (const listener of [...listeners]) listener();
  };
  return {machine: machine as unknown as Machine & typeof machine, set, listeners};
}

describe('shellReady', () => {
  it('starts a phone that is off and waits for its shell', async () => {
    const {machine, set, listeners} = phone({});
    const ready = shellReady(machine);
    expect(machine.start).toHaveBeenCalledOnce();
    set({phase: 'starting'});
    set({phase: 'running'});
    set({shell: 'connected'});
    await ready;
    expect(listeners.size).toBe(0);
  });

  it('tries a failed phone again, and says why it failed again', async () => {
    const {machine, set} = phone({phase: 'failed', detail: 'old reason'});
    const ready = shellReady(machine);
    set({phase: 'starting', detail: ''});
    set({phase: 'failed', detail: 'No room for the disk.'});
    await expect(ready).rejects.toThrow('No room for the disk.');
  });

  it('says why when the start comes to nothing', async () => {
    const {machine} = phone({phase: 'failed', detail: 'Reload the page.'});
    await expect(shellReady(machine)).rejects.toThrow('Reload the page.');
  });

  it('does not start a phone that is on its way', async () => {
    const {machine, set} = phone({phase: 'booting'});
    const ready = shellReady(machine);
    set({shell: 'missing'});
    await expect(ready).rejects.toThrow('no shell');
    expect(machine.start).not.toHaveBeenCalled();
  });

  it('gives up when it is aborted', async () => {
    const {machine, listeners} = phone({phase: 'booting'});
    const stop = new AbortController();
    const ready = shellReady(machine, stop.signal);
    stop.abort();
    await expect(ready).rejects.toMatchObject({name: 'AbortError'});
    expect(listeners.size).toBe(0);
  });
});

describe('runInChat', () => {
  it('streams, then settles on what the phone says it all was', async () => {
    vi.useFakeTimers();
    const {machine} = phone({phase: 'running', shell: 'connected'});
    let end: (result: {code: number; output: string}) => void = () => {};
    let print: (text: string) => void = () => {};
    machine.run = vi.fn((_command: string, onOutput: (text: string) => void) => {
      print = onOutput;
      return new Promise(resolve => (end = resolve));
    }) as never;
    const {chatId, runId} = store.ask(null, 'make');
    const done = runInChat(machine, store, chatId, runId, 'make');
    await vi.advanceTimersByTimeAsync(0);
    const run = () => store.get(chatId)!.runs[0];
    expect(run().state).toBe('running');
    print('10%\r');
    print('20%\r');
    expect(run().output).toBe('');
    await vi.advanceTimersByTimeAsync(100);
    expect(run().output).toBe('20%');
    print('late');
    end({code: 2, output: '10%\r20%\r\nno rule\r\n'});
    await done;
    await vi.advanceTimersByTimeAsync(100);
    expect(run()).toMatchObject({state: 'done', code: 2, output: '20%\nno rule'});
    vi.useRealTimers();
  });

  it('keeps what was printed when the phone goes away', async () => {
    const {machine} = phone({phase: 'running', shell: 'connected'});
    machine.run = vi.fn(async (_command: string, onOutput: (text: string) => void) => {
      onOutput('half');
      throw new Error('The phone was turned off.');
    }) as never;
    const {chatId, runId} = store.ask(null, 'cat log');
    await runInChat(machine, store, chatId, runId, 'cat log');
    expect(store.get(chatId)?.runs[0]).toMatchObject({state: 'failed', output: 'half', problem: 'The phone was turned off.'});
  });
});

/** What run() does before there is a shell. */
function waitingRun(machine: ReturnType<typeof phone>['machine']): AbortSignal[] {
  const signals: AbortSignal[] = [];
  machine.run = vi.fn((_command: string, _onOutput: unknown, signal: AbortSignal) => {
    signals.push(signal);
    return new Promise((_, reject) => signal.addEventListener('abort', () => reject(signal.reason)));
  }) as never;
  return signals;
}

describe('stopRun', () => {
  it('ends a command that prints and keeps what it printed', async () => {
    const {machine} = phone({phase: 'running', shell: 'connected'});
    machine.run = vi.fn((_command: string, onOutput: (text: string) => void, signal: AbortSignal) => {
      onOutput('y\ny\n');
      return new Promise((_, reject) => signal.addEventListener('abort', () => reject(signal.reason)));
    }) as never;
    const {chatId, runId} = store.ask(null, 'yes');
    const done = runInChat(machine, store, chatId, runId, 'yes');
    await vi.waitFor(() => expect(machine.run).toHaveBeenCalled());
    stopRun(runId);
    await done;
    expect(store.get(chatId)?.runs[0]).toMatchObject({state: 'stopped', output: 'y\ny', problem: ''});
    stopRun(runId);
  });

  it('ends one that still waits for the phone', async () => {
    const {machine, listeners} = phone({phase: 'booting'});
    const signals = waitingRun(machine);
    const {chatId, runId} = store.ask(null, 'ls');
    const done = runInChat(machine, store, chatId, runId, 'ls');
    expect(store.get(chatId)?.runs[0].state).toBe('waiting');
    stopRun(runId);
    await done;
    expect(signals[0].aborted).toBe(true);
    expect(listeners.size).toBe(0);
    expect(store.get(chatId)?.runs[0]).toMatchObject({state: 'stopped', output: ''});
  });
});

describe('a phone that does not come up', () => {
  it('has the pane from the start, for the shell, and gives it back', async () => {
    const {machine, set} = phone({});
    const signals = waitingRun(machine);
    const {chatId, runId} = store.ask(null, 'ls');
    const done = runInChat(machine, store, chatId, runId, 'ls');
    expect(signals).toHaveLength(1);
    set({phase: 'starting'});
    set({phase: 'failed', detail: 'No room for the disk.'});
    await done;
    expect(signals[0].aborted).toBe(true);
    expect(store.get(chatId)?.runs[0]).toMatchObject({state: 'failed', problem: 'No room for the disk.'});
  });
});

describe('ago', () => {
  const now = Date.UTC(2026, 11, 22, 12);
  it('speaks of the largest whole unit', () => {
    expect(ago(now, now)).toBe('Now');
    expect(ago(now + 5000, now)).toBe('Now');
    expect(ago(now - 59_000, now)).toBe('Now');
    expect(ago(now - 5 * 60_000, now)).toBe('5 minutes ago');
    expect(ago(now - 25 * 3600_000, now)).toBe('yesterday');
    expect(ago(now - 6 * 86400_000, now)).toBe('6 days ago');
  });
});
