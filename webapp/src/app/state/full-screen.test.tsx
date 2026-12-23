import {act} from 'react';
import {createRoot, type Root} from 'react-dom/client';
import {afterEach, beforeEach, expect, test, vi} from 'vitest';
import type {FullScreen} from '../../phone/full-screen';

const device = vi.hoisted(() => {
  const device = {touch: true, standalone: false};
  const matches = (query: string) => (query.includes('coarse') ? device.touch : query.includes('standalone') && device.standalone);
  globalThis.matchMedia = query => ({matches: matches(query), addEventListener() {}, removeEventListener() {}}) as unknown as MediaQueryList;
  return device;
});
const {useFullScreen} = await import('./full-screen');

let root: Root;
let full: FullScreen | null;
let showing: Element | null;
const onEnter = vi.fn();
const orientation = {lock: vi.fn(async () => {}), unlock: vi.fn()};
const request = vi.fn(async () => browser(document.documentElement));
const exit = vi.fn(async () => browser(null));

const put = (target: object, name: string, value: unknown) => Object.defineProperty(target, name, {configurable: true, writable: true, value});
/** The browser's full screen comes or goes, whoever asked. */
function browser(element: Element | null) {
  showing = element;
  document.dispatchEvent(new Event('fullscreenchange'));
}
async function turn(width: number, height: number) {
  put(screen, 'width', width);
  put(screen, 'height', height);
  await act(async () => void dispatchEvent(new Event('resize')));
}
const enter = () => act(async () => full!.enter());
const leave = () => act(async () => full!.leave());
const bars = () => document.querySelector('meta')!.content;

function Probe() {
  full = useFullScreen(onEnter);
  return null;
}

beforeEach(async () => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
  vi.clearAllMocks();
  Object.assign(device, {touch: true, standalone: false});
  showing = null;
  document.head.innerHTML = '<meta name="theme-color" content="#ffffff">';
  document.body.innerHTML = '<div></div>';
  Object.defineProperty(document, 'fullscreenElement', {configurable: true, get: () => showing});
  put(document, 'fullscreenEnabled', true);
  put(document, 'exitFullscreen', exit);
  put(document.documentElement, 'requestFullscreen', request);
  put(screen, 'orientation', orientation);
  put(screen, 'width', 393);
  put(screen, 'height', 852);
  root = createRoot(document.body.firstElementChild!);
  await act(async () => root.render(<Probe />));
});
afterEach(() => act(async () => root.unmount()));

test('only a small screen that is touched has it, however it is turned or folded', async () => {
  expect(full).toMatchObject({on: false, fill: null, hint: ''});
  await turn(852, 393);
  expect(full).not.toBeNull();
  await enter();
  await turn(1024, 768);
  expect(full).toBeNull();
  expect(showing).toBeNull();
  await turn(393, 852);
  expect(full!.on).toBe(false);
  device.touch = false;
  await turn(393, 852);
  expect(full).toBeNull();
});

test('takes the browser’s full screen with it, upright, and gives both back', async () => {
  await enter();
  expect(full!.on).toBe(true);
  expect(onEnter).toHaveBeenCalledOnce();
  expect(request).toHaveBeenCalledExactlyOnceWith({navigationUI: 'hide'});
  expect(orientation.lock).toHaveBeenCalledExactlyOnceWith('portrait');
  expect(bars()).toBe('#000000');
  await leave();
  expect(full!.on).toBe(false);
  expect(showing).toBeNull();
  expect(orientation.unlock).toHaveBeenCalledOnce();
  expect(bars()).not.toBe('#000000');
});

test('ends when the browser ends its own', async () => {
  await enter();
  await act(async () => browser(null));
  expect(full!.on).toBe(false);
  expect(exit).not.toHaveBeenCalled();
});

test('does without where the browser has none, or refuses', async () => {
  put(document, 'fullscreenEnabled', undefined);
  await enter();
  expect(full!.on).toBe(true);
  expect(request).not.toHaveBeenCalled();
  await leave();
  put(document, 'fullscreenEnabled', true);
  request.mockRejectedValueOnce(new TypeError('Permissions check failed'));
  await enter();
  expect(full!.on).toBe(true);
  expect(orientation.lock).not.toHaveBeenCalled();
  await leave();
  orientation.lock.mockRejectedValueOnce(new DOMException('', 'NotSupportedError'));
  await enter();
  expect(full!.on).toBe(true);
  expect(showing).not.toBeNull();
});

test('a browser that comes too late is sent back', async () => {
  let come = () => {};
  request.mockReturnValueOnce(new Promise(resolve => (come = () => resolve(browser(document.documentElement)))));
  await enter();
  await leave();
  await act(async () => come());
  expect(showing).toBeNull();
  expect(full!.on).toBe(false);
});

test('an iPhone is told how to be rid of the bars, until it is', async () => {
  const agent = vi.spyOn(navigator, 'userAgent', 'get').mockReturnValue('Mozilla/5.0 (iPhone; CPU iPhone OS 27_0 like Mac OS X)');
  put(document, 'fullscreenEnabled', undefined);
  await turn(393, 853);
  await enter();
  expect(full!.hint).toContain('Add to Home Screen');
  device.standalone = true;
  await leave();
  expect(full!.hint).toBe('');
  agent.mockRestore();
});

test('from an iPhone’s Home Screen something black comes to the top for iOS to see, and goes', async () => {
  vi.useFakeTimers();
  put(navigator, 'standalone', true);
  await enter();
  const strip = document.body.lastElementChild as HTMLElement;
  expect(strip.style).toMatchObject({position: 'fixed', background: 'rgb(0, 0, 0)'});
  vi.runAllTimers();
  expect(strip.isConnected).toBe(false);
  Reflect.deleteProperty(navigator, 'standalone');
  vi.useRealTimers();
});

test('the choice to fill the screen is kept', async () => {
  await act(async () => full!.setFill(false));
  expect(full!.fill).toBe(false);
  expect(localStorage.getItem('violet.fillScreen')).toBe('false');
});
