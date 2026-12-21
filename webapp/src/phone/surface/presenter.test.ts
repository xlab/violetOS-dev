import {beforeEach, expect, test, vi} from 'vitest';
import type {FrameSource} from '../../machine/types';
import {Presenter} from './presenter';
import type {OpenSurface} from './surface';

const [WIDTH, HEIGHT] = [2, 8];

function phone() {
  const buffer = new SharedArrayBuffer(WIDTH * HEIGHT * 4 + 32);
  const source: FrameSource = {buffer, pixels: 0, record: WIDTH * HEIGHT * 4, width: WIDTH, height: HEIGHT, stride: WIDTH * 4};
  const bytes = new Uint8Array(buffer);
  const record = new Int32Array(buffer, source.record);
  return {
    source,
    commit(y0: number, y1: number, value: number) {
      bytes.fill(value, y0 * source.stride, y1 * source.stride);
      record.set([0x54524944, y0, y1, record[3] + 1]);
    },
  };
}

let resize: (width: number, height: number) => void;
let place: (isIntersecting: boolean) => void;
let calls: string[];
let lose: () => void;
let shared = false;
const take = () => calls.splice(0);
const settle = () => new Promise(resolve => setTimeout(resolve));

const surface = (name: string): OpenSurface => async (_canvas, _picture, onLost) => {
  calls.push(`open ${name}`);
  lose = onLost;
  return {
    upload: (pixels, y0, y1) => {
      shared ||= (pixels.buffer as unknown) instanceof SharedArrayBuffer;
      calls.push(`upload ${y0}-${y1}`);
    },
    draw: () => void calls.push('draw'),
    close: () => void calls.push(`close ${name}`),
  };
};
const never: OpenSurface = async () => null;
const broken: OpenSurface = () => Promise.reject(new Error('no adapter'));

beforeEach(() => {
  calls = [];
  vi.stubGlobal(
    'ResizeObserver',
    class {
      constructor(callback: (entries: unknown[]) => void) {
        resize = (width, height) => callback([{contentRect: {width, height}}]);
      }
      observe() {}
      disconnect() {}
    },
  );
  vi.stubGlobal(
    'IntersectionObserver',
    class {
      constructor(callback: (entries: unknown[]) => void) {
        place = isIntersecting => callback([{isIntersecting}]);
      }
      observe() {}
      disconnect() {}
    },
  );
});

async function start(openers: OpenSurface[]) {
  const host = document.createElement('div');
  const visible = vi.fn();
  const presenter = new Presenter(host, visible, openers);
  resize(20, 40);
  const {source, commit} = phone();
  presenter.present(source);
  await settle();
  return {host, visible, presenter, source, commit};
}

test('draws the first frame whole, then the rows that changed, and nothing in between', async () => {
  const {host, visible, presenter, source, commit} = await start([surface('a')]);
  presenter.present(source);
  expect(take()).toEqual(['open a']);
  expect(visible).not.toHaveBeenCalled();
  commit(0, 3, 1);
  presenter.present(source);
  expect(take()).toEqual(['upload 0-8', 'draw']);
  expect(visible.mock.calls).toEqual([[true]]);
  presenter.present(source);
  expect(take()).toEqual([]);
  commit(4, 5, 2);
  presenter.present(source);
  expect(take()).toEqual(['upload 4-5', 'draw']);
  expect(shared).toBe(false);
  expect(host.querySelector('canvas')).toMatchObject({width: 20, height: 40});
});

test('frames that come while the surface opens are not lost', async () => {
  const presenter = new Presenter(document.createElement('div'), () => {}, [surface('a')]);
  resize(20, 40);
  const {source, commit} = phone();
  commit(0, 8, 1);
  presenter.present(source);
  commit(2, 3, 2);
  presenter.present(source);
  await settle();
  presenter.present(source);
  expect(take()).toEqual(['open a', 'upload 0-8', 'draw']);
});

test('goes on to a way of drawing that works', async () => {
  const {commit, presenter, source} = await start([never, broken, surface('c')]);
  commit(0, 8, 1);
  presenter.present(source);
  expect(take()).toEqual(['open c', 'upload 0-8', 'draw']);
});

test('comes back after a loss, and gives up what is lost twice', async () => {
  const {host, commit, presenter, source} = await start([surface('a'), surface('b')]);
  commit(0, 8, 1);
  presenter.present(source);
  take();
  const canvas = host.querySelector('canvas');
  lose();
  await settle();
  presenter.present(source);
  expect(take()).toEqual(['open a', 'upload 0-8', 'draw']);
  expect(host.querySelector('canvas')).not.toBe(canvas);
  expect(host.children).toHaveLength(1);
  for (let losses = 0; losses < 4; losses++) {
    lose();
    await settle();
  }
  expect(take().filter(call => call.startsWith('open'))).toEqual(['open b', 'open b', 'open b', 'open b']);
});

test('follows a phone that restarts, on the surface it has', async () => {
  const {visible, commit, presenter, source} = await start([surface('a')]);
  commit(0, 8, 1);
  presenter.present(source);
  presenter.present(null);
  const next = phone();
  presenter.present(next.source);
  expect(visible.mock.calls).toEqual([[true], [false]]);
  next.commit(3, 4, 1);
  presenter.present(next.source);
  expect(take()).toEqual(['open a', 'upload 0-8', 'draw', 'upload 0-8', 'draw']);
  expect(visible).toHaveBeenLastCalledWith(true);
});

test('a surface that is lost while the phone is off is opened again', async () => {
  const {commit, presenter, source} = await start([surface('a')]);
  presenter.present(null);
  lose();
  await settle();
  expect(take()).toEqual(['open a']);
  presenter.present(source);
  await settle();
  commit(0, 1, 1);
  presenter.present(source);
  expect(take()).toEqual(['open a', 'upload 0-8', 'draw']);
});

test('a new size draws at once, before any new frame', async () => {
  const {host, commit, presenter, source} = await start([surface('a')]);
  resize(30, 60);
  expect(take()).toEqual(['open a']);
  commit(0, 8, 1);
  presenter.present(source);
  take();
  resize(15, 30);
  expect(take()).toEqual(['draw']);
  expect(host.querySelector('canvas')).toMatchObject({width: 15, height: 30});
});

test('rests while the panel is off the page, and then has every row it missed', async () => {
  const {commit, presenter, source} = await start([surface('a')]);
  commit(0, 8, 1);
  presenter.present(source);
  take();
  place(false);
  commit(1, 2, 2);
  presenter.present(source);
  expect(take()).toEqual([]);
  commit(1, 6, 3); // the phone adds its new rows to those that were not taken
  place(true);
  presenter.present(source);
  expect(take()).toEqual(['upload 1-6', 'draw']);
});
