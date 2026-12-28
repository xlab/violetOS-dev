import {SCREEN_HEIGHT, SCREEN_WIDTH, type GpuLayer, type LayerPicture} from '../machine/types';

/** A browser that says nothing for this long gets a phone without a graphics chip. */
const OPEN_WITHIN_MS = 5000;
/** A screenshot does not wait longer for the layer's part of it. */
const READ_WITHIN_MS = 2000;
const SCENE_BYTES = 32;

type FromGpu =
  | {type: 'opened'; ok: true; renderer: string}
  | {type: 'opened'; ok: false; error: string}
  | {type: 'ready'; ok: boolean; error?: string}
  | {type: 'read'; id: number; picture: LayerPicture | null}
  | {type: 'log'; level: string; text: string}
  | {type: 'lost' | 'restored'}
  | {type: 'stats'; [name: string]: unknown};

/** The phone's memory, and in it the record of the device that TinyARM leaves to the page (its docs/VIRT.md). */
export interface GpuPlace {
  memory: WebAssembly.Memory;
  record: number;
  ram: {address: number; guest: number; size: number};
}

export interface Gpu {
  layer: GpuLayer;
  /** Once, before the phone looks for the device. */
  start(place: GpuPlace): void;
  close(): void;
}

/** The worker that is the phone's graphics chip: it serves the device and draws with WebGL 2 (docs/specs/gpu.md). Null
 *  when this browser cannot. What goes wrong later is only told in the console: the phone's apps go on without it. */
export async function openGpu(stats: boolean): Promise<Gpu | null> {
  if (typeof OffscreenCanvas === 'undefined' || !('transferControlToOffscreen' in HTMLCanvasElement.prototype)) return null;
  const canvas = document.createElement('canvas');
  Object.assign(canvas, {width: SCREEN_WIDTH, height: SCREEN_HEIGHT});
  const offscreen = canvas.transferControlToOffscreen();
  const worker = new Worker(new URL('../gpu/worker.ts', import.meta.url), {type: 'module', name: 'violetos-gpu'});
  const scene = new SharedArrayBuffer(SCENE_BYTES);
  const reads = new Map<number, (picture: LayerPicture | null) => void>();
  let asked = 0;
  let place: GpuPlace | null = null;

  const close = () => {
    worker.terminate();
    for (const answer of reads.values()) answer(null);
    reads.clear();
  };
  const layer: GpuLayer = {
    canvas,
    scene,
    fit: (width, height) => worker.postMessage({type: 'fit', width, height}),
    read: () =>
      new Promise(resolve => {
        const id = ++asked;
        const answer = (picture: LayerPicture | null) => {
          clearTimeout(timer);
          reads.delete(id);
          resolve(picture);
        };
        const timer = setTimeout(answer, READ_WITHIN_MS, null);
        reads.set(id, answer);
        worker.postMessage({type: 'read', id});
      }),
  };
  /** TinyARM then shows the phone an empty slot, unless it has looked already. */
  const withdraw = () => place && Atomics.store(new Uint32Array(place.memory.buffer, place.record, 1), 0, 0);

  const error = await new Promise<string | null>(resolve => {
    const timer = setTimeout(resolve, OPEN_WITHIN_MS, 'the browser says nothing');
    worker.onerror = event => {
      event.preventDefault();
      console.warn('gpu:', event.message || 'the worker does not start');
      resolve(event.message || 'its worker does not start');
    };
    worker.onmessage = ({data}: MessageEvent<FromGpu>) => {
      switch (data.type) {
        case 'opened':
          clearTimeout(timer);
          return resolve(data.ok ? null : data.error);
        case 'ready':
          if (data.ok) return;
          withdraw();
          return console.warn('gpu: the phone gets no graphics chip:', data.error);
        case 'read':
          return reads.get(data.id)?.(data.picture);
        case 'log':
          return void (data.level === 'error' || data.level === 'warn' ? console.warn : console.info)('gpu:', data.text.trimEnd());
        case 'lost':
          return console.warn('gpu: the browser took the graphics chip away');
        case 'restored':
          return console.info('gpu: the graphics chip is back');
        case 'stats': {
          const {type: _, ...numbers} = data;
          return console.info('gpu:', Object.entries(numbers).map(([name, value]) => `${name} ${value}`).join(', '));
        }
      }
    };
    worker.postMessage({type: 'open', canvas: offscreen, width: SCREEN_WIDTH, height: SCREEN_HEIGHT}, [offscreen]);
  });
  if (error !== null) {
    console.info('gpu: this phone has no graphics chip:', error);
    close();
    return null;
  }
  if (stats) worker.postMessage({type: 'stats', on: true});
  return {
    layer,
    start(at) {
      place = at;
      worker.postMessage({type: 'start', ...at, scene});
    },
    close,
  };
}
