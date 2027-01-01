import {afterEach, beforeEach, expect, test, vi} from 'vitest';
import type {VmExit, VmOptions} from '../machine/types';
import {eraseDisk, startVm} from './vm';

const INFO = 1024;
let worker: FakeWorker;

class FakeWorker {
  onmessage: ((event: {data: unknown}) => void) | null = null;
  onerror: unknown = null;
  postMessage = vi.fn();
  terminate = vi.fn();
  constructor() {
    worker = this;
  }
  says(data: unknown): void {
    this.onmessage!({data});
  }
}

beforeEach(() => {
  vi.stubGlobal('crossOriginIsolated', true);
  vi.stubGlobal('Worker', FakeWorker);
});
afterEach(() => {
  vi.unstubAllGlobals();
  vi.useRealTimers();
});

const options = (signal: AbortSignal): VmOptions => ({
  words: [],
  signal,
  onProgress: vi.fn(),
  onSerial: vi.fn(),
  onUnkept: vi.fn(),
});

/** The machine's record (TinyARM's machine_info.zig), in a memory of its own. */
function machine(running: boolean) {
  const memory = new WebAssembly.Memory({initial: 1, maximum: 1, shared: true});
  new Int32Array(memory.buffer, INFO, 3).set([0x4d524154, 1, running ? 1 : 0]);
  new BigUint64Array(memory.buffer, INFO + 16, 5).set([0x4000_0000n, 4096n, 8192n, 128n, 132n]);
  return {type: 'machine', memory, info: INFO};
}

test('does not go on looking at a machine that was given up', async () => {
  const load = vi.spyOn(Atomics, 'load');
  const giveUp = new AbortController();
  const start = startVm(options(giveUp.signal));
  start.catch(() => {});
  worker.says(machine(false));
  await vi.waitFor(() => expect(load).toHaveBeenCalled());
  giveUp.abort();
  await expect(start).rejects.toThrow('stopped while it was starting');
  await new Promise(resolve => setTimeout(resolve, 30));
  load.mockClear();
  await new Promise(resolve => setTimeout(resolve, 60));
  expect(load).not.toHaveBeenCalled();
  expect(worker.terminate).toHaveBeenCalled();
});

test('ends with the reason when a core after the first fails', async () => {
  const start = startVm(options(new AbortController().signal));
  const {port1, port2} = new MessageChannel();
  worker.says({type: 'core', core: 2, port: port1});
  worker.says(machine(true));
  const vm = await start;
  port2.postMessage({type: 'ready'});
  port2.postMessage({type: 'cpu-error', detail: 'unreachable'});
  const exit: VmExit = await vm.exited;
  expect(exit).toEqual({reason: 'failed', message: 'Core 2 of the emulator failed: unreachable'});
  port2.close();
});

/** What a browser says when the visitor leaves, and comes back: `persisted` when it keeps the page for its Back button. */
const transition = (type: 'pagehide' | 'pageshow', persisted: boolean) => dispatchEvent(Object.assign(new Event(type), {persisted}));

test('lets go of the disk when the browser keeps the page that is left, and begins anew when it comes back', async () => {
  const reload = vi.fn();
  vi.stubGlobal('location', {href: location.href, search: '', reload});
  const start = startVm(options(new AbortController().signal));
  worker.says(machine(true));
  const vm = await start;
  transition('pagehide', false);
  transition('pageshow', true);
  expect(worker.terminate).not.toHaveBeenCalled();
  expect(reload).not.toHaveBeenCalled();
  transition('pagehide', true);
  expect(worker.terminate).toHaveBeenCalledTimes(1);
  expect(reload).not.toHaveBeenCalled();
  transition('pageshow', true);
  expect(reload).toHaveBeenCalledTimes(1);

  // a phone that is off holds nothing
  worker.says({type: 'exit', code: 0});
  await vm.exited;
  transition('pagehide', true);
  transition('pageshow', true);
  expect(reload).toHaveBeenCalledTimes(1);
});

test('tells the emulator the touch points, which only the page of an iPad knows', () => {
  vi.stubGlobal('navigator', {maxTouchPoints: 5});
  startVm(options(new AbortController().signal)).catch(() => {});
  expect(worker.postMessage).toHaveBeenCalledWith(expect.objectContaining({jit: true, maxTouchPoints: 5}));
});

test('says why the disk cannot be erased while another tab uses it', async () => {
  vi.useFakeTimers();
  const removeEntry = vi.fn().mockRejectedValue(new DOMException('modifications are not allowed', 'NoModificationAllowedError'));
  vi.stubGlobal('navigator', {storage: {getDirectory: async () => ({removeEntry})}});
  const erased = eraseDisk();
  erased.catch(() => {});
  await vi.advanceTimersByTimeAsync(10_000);
  await expect(erased).rejects.toThrow('another tab');
});
