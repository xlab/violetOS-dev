import type {StartVm, VmExit, VmHandle} from '../machine/types';
import {collectWithCores} from './collect';
import {openGpu, type Gpu} from './gpu';
import {manifestUrl} from './packs';

const RING_BYTES = 64 * 1024;

/** tinyarm's machine_info.zig */
const INFO_MAGIC = 0x4d524154; // 'TARM'
const RUNNING = 1;
/** The status TinyARM ends with when it was asked to stop. */
const STOPPED = 78;
const STOP_WITHIN_MS = 3000;
/** virtio's number for a graphics chip. */
const GPU = 16;

type FromWorker =
  | {type: 'progress'; text: string; fraction: number | null}
  | {type: 'unkept'; message: string}
  | {type: 'gpu'}
  | {type: 'core'; core: number; port: MessagePort}
  | {type: 'machine'; memory: WebAssembly.Memory; info: number}
  | {type: 'serial'; bytes: Uint8Array}
  | {type: 'stderr'; text: string}
  | {type: 'exit'; code: number}
  | {type: 'failed'; message: string; stack?: string};

type FromCore = {type: 'cpu-error'; detail: string} | {type: 'stderr'; buffer: ArrayBuffer} | {type: 'ready'};

const sleep = (ms: number) => new Promise(resolve => setTimeout(resolve, ms));

/** For development: `?image=NAME` boots packs/NAME, `?no-jit` interprets (slow, but
 *  tells a translator bug from any other), `?vm-env=A=1,B=2` sets TinyARM's variables,
 *  `?gpu=0` leaves the graphics chip out, `?gpu=stats` writes what it does to the console. */
function query(name: string): string | null {
  return new URLSearchParams(location.search).get(name);
}

export const startVm: StartVm = async options => {
  if (!crossOriginIsolated) throw new Error('This page needs cross-origin isolation (COOP and COEP headers) to run the phone.');
  collectWithCores();
  const ring = new SharedArrayBuffer(8 + RING_BYTES);
  const worker = new Worker(`/vm/vm-worker.js?v=${__VM_VERSION__}`, {name: 'violetos-core0'});
  let end!: (exit: VmExit) => void;
  const exited = new Promise<VmExit>(resolve => (end = resolve));
  let over = false;
  let opening: Promise<Gpu | null> = Promise.resolve(null);
  const finish = (exit: VmExit) => {
    over = true;
    collectWithCores();
    worker.terminate();
    void opening.then(gpu => gpu?.close());
    end(exit);
  };
  const giveUp = () => finish({reason: 'stopped', message: ''});
  options.signal.addEventListener('abort', giveUp);

  const machine = new Promise<{memory: WebAssembly.Memory; info: number}>(resolve => {
    worker.onmessage = ({data}: MessageEvent<FromWorker>) => {
      switch (data.type) {
        case 'progress':
          options.onProgress({text: data.text, fraction: data.fraction});
          break;
        case 'core': // its own line: core 0's worker hears nothing while the machine runs
          data.port.onmessage = ({data: said}: MessageEvent<FromCore>) => {
            if (said.type === 'cpu-error') finish({reason: 'failed', message: `Core ${data.core} of the emulator failed: ${said.detail}`});
            else if (said.type === 'stderr') console.warn('tinyarm:', new TextDecoder().decode(said.buffer).trimEnd());
          };
          break;
        case 'gpu': // the image can use a graphics chip, and its download has begun
          opening = openGpu(query('gpu') === 'stats').catch(() => null);
          void opening.then(gpu => worker.postMessage({gpu: gpu !== null}));
          break;
        case 'machine':
          resolve(data);
          break;
        case 'serial':
          options.onSerial(data.bytes);
          break;
        case 'stderr':
          console.warn('tinyarm:', data.text.trimEnd());
          break;
        case 'unkept':
          options.onUnkept(data.message);
          break;
        case 'exit':
          finish(
            data.code === STOPPED
              ? {reason: 'stopped', message: ''}
              : data.code === 0
                ? {reason: 'halted', message: ''}
                : {reason: 'failed', message: `The emulator ended with status ${data.code}.`},
          );
          break;
        case 'failed':
          console.error(data.stack ?? data.message);
          finish({reason: 'failed', message: data.message});
          break;
      }
    };
    worker.onerror = event => finish({reason: 'failed', message: event.message || 'The emulator could not start.'});
  });

  worker.postMessage({
    manifestUrl: manifestUrl(query('image') ?? undefined),
    wasmUrl: `/vm/tinyarm.wasm?v=${__VM_VERSION__}`,
    words: options.words,
    ring,
    jit: query('no-jit') === null,
    // Safari on an iPad says it is a Mac, and hides this from workers. The JIT compiles less for it.
    maxTouchPoints: navigator.maxTouchPoints,
    env: (query('vm-env') ?? '').split(',').filter(Boolean),
    // That the page answers when it is asked for one. This worker may be newer than the page.
    gpu: query('gpu') !== '0',
  });

  const ended = exited.then(({message}) => {
    throw new Error(message || 'The phone stopped while it was starting.');
  });
  ended.catch(() => {});
  const {memory, info} = await Promise.race([machine, ended]);
  const place = await Promise.race([whenRunning(memory, info, () => over), ended]);
  collectWithCores(place.buffer.byteLength);
  const gpu = await opening;
  if (gpu && place.gpu) gpu.start({memory, record: place.gpu, ram: {address: place.ramOffset, guest: place.ramBase, size: place.ramSize}});
  options.signal.removeEventListener('abort', giveUp);

  const handle: VmHandle = {
    ram: {buffer: place.buffer, offset: place.ramOffset, base: place.ramBase, size: place.ramSize},
    uart0: {ring, wake: {buffer: place.buffer, offset: place.wake}},
    layer: place.gpu ? (gpu?.layer ?? null) : null,
    exited,
    async stop() {
      const wake = new Int32Array(place.buffer, place.wake, 1);
      Atomics.store(new Uint8Array(place.buffer), place.stop, 1);
      Atomics.add(wake, 0, 1);
      Atomics.notify(wake, 0);
      // The worker flushes the disk and lets go of it. One that hangs is pulled out.
      await Promise.race([exited, sleep(STOP_WITHIN_MS)]);
      finish({reason: 'stopped', message: ''});
    },
  };
  return handle;
};

/** Core 0 fills in the record once the images are in RAM, and tells nobody. */
async function whenRunning(memory: WebAssembly.Memory, info: number, over: () => boolean) {
  while (!over()) {
    // The memory grows while TinyARM starts, and an old buffer ends where it ended.
    const buffer = memory.buffer as unknown as SharedArrayBuffer;
    const words = new Int32Array(buffer, info, 12);
    if (Atomics.load(words, 2) === RUNNING) {
      const wide = new BigUint64Array(buffer, info + 16, 5);
      const [ramBase, ramSize, ramOffset, wake, stop] = [...wide].map(Number);
      if (words[0] !== INFO_MAGIC || words[1] !== 1) throw new Error('The page and its emulator do not match. Run `make tinyarm`.');
      if (ramOffset + ramSize <= buffer.byteLength) return {buffer, ramBase, ramSize, ramOffset, wake, stop, gpu: gpuRecord(buffer, info)};
    }
    await sleep(10);
  }
  throw new Error('The phone stopped while it was starting.');
}

/** Where the record of the graphics chip is, if the machine has one: the only device that is left to the page. */
function gpuRecord(buffer: SharedArrayBuffer, info: number): number | null {
  const [count] = new Uint32Array(buffer, info + 136, 1);
  const [record] = new BigUint64Array(buffer, info + 128, 1);
  return count === 1 && new Uint32Array(buffer, Number(record), 1)[0] === GPU ? Number(record) : null;
}

/** Only while no VM runs: the disk is locked until its worker is gone. */
export async function eraseDisk(): Promise<void> {
  const root = await navigator.storage.getDirectory();
  for (let attempt = 0; ; attempt++) {
    try {
      await root.removeEntry('violetos-disk', {recursive: true});
      return;
    } catch (error) {
      const {name} = error as DOMException;
      if (name === 'NotFoundError') return;
      if (attempt === 100) {
        throw name === 'NoModificationAllowedError' ? new Error('VioletOS runs in another tab. Turn it off there first.') : error;
      }
      await sleep(50);
    }
  }
}
