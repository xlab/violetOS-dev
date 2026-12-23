import {afterEach, beforeEach, describe, expect, test, vi} from 'vitest';
import type {Machine, MachineState} from '../machine/types';
import {attachScreenInput, type ScreenInput} from './screen-input';

let state: Partial<MachineState>;
let sent: string[];
let answer: () => Promise<void>;
let screen: HTMLElement;
let typing: HTMLTextAreaElement;
let input: ScreenInput;
let machine: Machine;
const problems = vi.fn();
const take = () => sent.splice(0);

beforeEach(() => {
  state = {touchReady: true, commandsReady: true};
  sent = [];
  answer = async () => {};
  problems.mockClear();
  screen = document.createElement('div');
  typing = document.createElement('textarea');
  screen.append(typing);
  document.body.replaceChildren(screen);
  screen.getBoundingClientRect = () => new DOMRect(0, 0, 360, 800);
  screen.setPointerCapture = () => {};
  const say = (text: string) => (sent.push(text), answer());
  machine = {
    getState: () => state,
    touch: {
      contact: (slot: number, x: number, y: number, kind: number) => sent.push(`${slot}:${x},${y}:${kind}`),
      liftAll: () => sent.push('lift all'),
    },
    type: (text: string) => say(`type ${JSON.stringify(text)}`),
    key: (usage: number) => say(`key ${usage.toString(16)}`),
  } as unknown as Machine;
  input = attachScreenInput(screen, typing, machine, problems);
});
afterEach(() => input.detach());

const pointer = (type: string, x: number, y: number, more: PointerEventInit = {}) =>
  screen.dispatchEvent(
    new PointerEvent(type, {clientX: x, clientY: y, pointerId: 1, pointerType: 'mouse', bubbles: true, cancelable: true, ...more}),
  );
/** True when the browser may still act on it. */
const key = (name: string, more: KeyboardEventInit = {}) =>
  typing.dispatchEvent(new KeyboardEvent('keydown', {key: name, bubbles: true, cancelable: true, ...more}));
/** What a browser does with text: it goes into the field, then it says so. */
const enter = (text: string) => {
  typing.value += text;
  typing.dispatchEvent(new InputEvent('input', {data: text}));
};

test('a press ends where the pointer lets go, also when a later move was never seen', () => {
  pointer('pointerdown', 10, 20);
  pointer('pointermove', 20, 30);
  pointer('pointerup', 40, 50);
  input.tick(0);
  expect(take()).toEqual(['0:20,40:1', '0:80,100:2', '0:80,100:3']);
  expect(document.activeElement).toBe(typing);
});

test('losing the window lifts the finger, and the pointer that is still down does nothing', () => {
  pointer('pointerdown', 10, 20);
  take();
  window.dispatchEvent(new Event('blur'));
  expect(take()).toEqual(['lift all']);
  pointer('pointermove', 20, 30);
  pointer('pointerup', 20, 30);
  input.tick(0);
  expect(take()).toEqual([]);
});

test('no touches before the phone takes them', () => {
  state = {touchReady: false, commandsReady: false};
  pointer('pointerdown', 10, 20);
  pointer('pointerup', 10, 20);
  screen.dispatchEvent(new WheelEvent('wheel', {deltaY: 500, cancelable: true}));
  input.tick(1000);
  expect(key('Tab')).toBe(true);
  enter('x');
  expect(take()).toEqual([]);
  expect(typing.value).toBe('');
});

test('a press takes over from the wheel', () => {
  screen.dispatchEvent(new WheelEvent('wheel', {deltaY: 50, clientX: 180, clientY: 400, cancelable: true}));
  pointer('pointerdown', 10, 20);
  screen.dispatchEvent(new WheelEvent('wheel', {deltaY: 50, clientX: 180, clientY: 400, cancelable: true}));
  input.tick(performance.now());
  expect(take()).toEqual(['0:360,800:1', '0:360,700:2', '0:360,700:3', '0:20,40:1']);
});

test('sends text and keys in order, and leaves the browser its own', () => {
  key('a');
  enter('a');
  expect(key('Enter')).toBe(false);
  expect(key('Delete')).toBe(false);
  expect(key('v', {metaKey: true})).toBe(true);
  expect(key('Enter', {ctrlKey: true})).toBe(true);
  expect(key('Tab', {shiftKey: true})).toBe(true);
  expect(take()).toEqual(['type "a"', 'key 28', 'key 2a']);
});

test('an input method sends only what it ends with, and keeps its own keys', () => {
  typing.dispatchEvent(new CompositionEvent('compositionstart'));
  enter('に');
  expect(key('Enter')).toBe(true);
  typing.value = '日本';
  typing.dispatchEvent(new CompositionEvent('compositionend', {data: '日本'}));
  typing.dispatchEvent(new InputEvent('input')); // Firefox says it once more
  key('Enter', {keyCode: 229}); // Safari's Enter that ended it
  expect(take()).toEqual(['type "日本"']);
});

test('pastes with one Enter per line', () => {
  const event = Object.assign(new Event('paste', {cancelable: true}), {clipboardData: {getData: () => 'a\r\nb\rc'}});
  typing.dispatchEvent(event);
  expect(take()).toEqual(['type "a\\nb\\nc"']);
  expect(event.defaultPrevented).toBe(true);
});

test('a held key waits for a slow phone', async () => {
  let done = () => {};
  answer = () => new Promise(resolve => (done = resolve));
  key('Backspace');
  key('Backspace', {repeat: true});
  expect(key('Backspace', {repeat: true})).toBe(false);
  expect(take()).toHaveLength(2);
  done();
  await new Promise(resolve => setTimeout(resolve));
  key('Backspace', {repeat: true});
  expect(take()).toHaveLength(1);
});

test('says why the phone did not take it', async () => {
  const locked = new Error('The phone is locked.');
  answer = () => Promise.reject(locked);
  key('Enter');
  await new Promise(resolve => setTimeout(resolve));
  expect(problems).toHaveBeenCalledWith(locked);
});

describe('the right edge in full screen', () => {
  let pulled: string[];
  let full: boolean;
  const finger = (type: string, x: number, y: number, id = 1) => pointer(type, x, y, {pointerId: id, pointerType: 'touch'});
  beforeEach(() => {
    vi.stubGlobal('innerWidth', 360);
    pulled = [];
    full = true;
    const grip = {grab: () => pulled.push('grab'), pull: (x: number) => pulled.push(`pull ${x}`), letGo: () => pulled.push('let go')};
    input.detach();
    input = attachScreenInput(screen, typing, machine, problems, () => (full ? grip : null));
    take();
  });
  afterEach(() => vi.unstubAllGlobals());

  test('a swipe from it pulls the drawer, and the phone hears nothing', () => {
    finger('pointerdown', 355, 400);
    finger('pointermove', 340, 402);
    finger('pointermove', 280, 410);
    finger('pointerup', 260, 410);
    finger('lostpointercapture', 260, 410);
    input.tick(performance.now() + 1000);
    expect(pulled).toEqual(['grab', 'pull 340', 'pull 280', 'pull 260', 'let go']);
    expect(take()).toEqual([]);
  });

  test('a tap on it is the phone’s, also after the browser let go of the pointer', () => {
    finger('pointerdown', 355, 400);
    finger('pointerup', 355, 400);
    finger('lostpointercapture', 355, 400);
    expect(take()).toEqual(['0:710,800:1']);
    input.tick(performance.now() + 1000);
    expect(take()).toEqual(['0:710,800:3']);
  });

  test('a second finger presses after the first, each with its own', () => {
    finger('pointerdown', 355, 400);
    finger('pointerdown', 100, 100, 2);
    expect(take()).toEqual(['0:710,800:1', '1:200,200:1']);
    finger('pointerdown', 356, 200, 3); // while others are down the edge is like anywhere
    expect(take()).toEqual(['2:712,400:1']);
  });

  test('a press on it takes over from the wheel as well, also from one that turns while it waits', () => {
    const wheel = () => screen.dispatchEvent(new WheelEvent('wheel', {deltaY: 50, clientX: 180, clientY: 400, cancelable: true}));
    wheel();
    finger('pointerdown', 355, 400);
    wheel();
    finger('pointermove', 355, 380);
    finger('pointerup', 355, 340);
    input.tick(performance.now() + 1000);
    expect(take()).toEqual(['0:360,800:1', '0:360,600:2', '0:360,600:3', '0:710,800:1', '0:710,680:2', '0:710,680:3']);
  });

  test('a phone that takes no touches yet still has its drawer', () => {
    state = {touchReady: false};
    finger('pointerdown', 355, 400);
    finger('pointerup', 355, 400);
    input.tick(performance.now() + 1000);
    expect(take()).toEqual([]);
    finger('pointerdown', 355, 400, 2);
    finger('pointermove', 300, 400, 2);
    expect(pulled).toEqual(['grab', 'pull 300']);
  });

  test('it is like any other place for a mouse, further in, and out of full screen', () => {
    pointer('pointerdown', 355, 400);
    pointer('pointerup', 355, 400);
    finger('pointerdown', 340, 400);
    finger('pointerup', 340, 400);
    full = false;
    finger('pointerdown', 355, 400);
    finger('pointerup', 355, 400);
    expect(take()).toEqual(['0:710,800:1', '0:710,800:3', '0:680,800:1', '0:680,800:3', '0:710,800:1', '0:710,800:3']);
    expect(pulled).toEqual([]);
  });
});
