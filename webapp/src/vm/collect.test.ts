import {beforeEach, expect, test, vi} from 'vitest';

let channels: {name: string; closed: boolean; onmessage: ((event: {data: unknown}) => void) | null}[];
let moves: number;

beforeEach(() => {
  vi.resetModules();
  [channels, moves] = [[], 0];
  vi.stubGlobal(
    'BroadcastChannel',
    class {
      onmessage = null;
      closed = false;
      constructor(readonly name: string) {
        channels.push(this);
      }
      close() {
        this.closed = true;
      }
    },
  );
  vi.stubGlobal(
    'ArrayBuffer',
    class {
      transfer() {
        moves++;
        return this;
      }
    },
  );
});
const due = () => channels.forEach(channel => channel.onmessage?.({data: 0}));

test('a thread collects when core 0 says so, and does more while it has the machine’s memory', async () => {
  const {collectWithCores} = await import('./collect');
  collectWithCores();
  due();
  expect(moves).toBe(8);
  collectWithCores(4 * 2 ** 30);
  due();
  expect(moves).toBe(8 + 1024);
  collectWithCores();
  due();
  expect(moves).toBe(8 + 1024 + 8);
  expect(channels.map(channel => channel.name)).toEqual(['tinyarm-collect']);
});

test('a worklet is told as long as its sound lives', async () => {
  const {passOn} = await import('./collect');
  const context = Object.assign(new EventTarget(), {state: 'running'});
  const postMessage = vi.fn();
  passOn({port: {postMessage}, context} as unknown as AudioWorkletNode);
  due();
  expect(postMessage).toHaveBeenCalledTimes(1);
  context.dispatchEvent(new Event('statechange'));
  expect(channels[0].closed).toBe(false);
  context.state = 'closed';
  context.dispatchEvent(new Event('statechange'));
  expect(channels[0].closed).toBe(true);
});

test('a browser that cannot do it goes on', async () => {
  const {collect} = await import('./collect');
  vi.stubGlobal('ArrayBuffer', class {});
  expect(collect).not.toThrow();
});

test('a browser that refuses the channel goes on', async () => {
  const {collectWithCores, passOn} = await import('./collect');
  vi.stubGlobal(
    'BroadcastChannel',
    class {
      constructor() {
        throw new DOMException('refused', 'SecurityError');
      }
    },
  );
  expect(() => collectWithCores()).not.toThrow();
  expect(() => passOn({port: {}, context: new EventTarget()} as unknown as AudioWorkletNode)).not.toThrow();
});
