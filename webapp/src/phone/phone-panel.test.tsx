import {act} from 'react';
import {createRoot, type Root} from 'react-dom/client';
import {afterEach, beforeEach, expect, test, vi} from 'vitest';
import type {Machine, MachineState} from '../machine/types';
import {MachineContext} from '../machine/use-machine';
import {PhonePanel} from './phone-panel';

const OFF: MachineState = {
  phase: 'off',
  detail: '',
  progress: null,
  touchReady: false,
  commandsReady: false,
  screen: 'awake',
  locked: false,
  frontApp: '',
  volume: null,
  muted: false,
  apps: [],
  fps: 0,
  readyAt: null,
  kept: true,
  diskUnreadable: false,
  shell: 'waiting',
  micProblem: '',
};
const RUNNING: MachineState = {...OFF, phase: 'running', touchReady: true, commandsReady: true, volume: 8};

let state: MachineState;
let listeners: Set<() => void>;
let root: Root;
let machine: Machine;
const onClose = vi.fn();

const set = (next: MachineState) =>
  act(async () => {
    state = next;
    for (const listener of listeners) listener();
  });
const find = (name: string) => {
  const all = [...document.querySelectorAll<HTMLButtonElement>('button')];
  return all.find(button => (button.getAttribute('aria-label') ?? button.textContent) === name);
};
const click = (name: string) => act(async () => find(name)!.click());
const fire = (target: EventTarget, event: Event) => act(async () => void target.dispatchEvent(event));
const menu = () => [...document.querySelectorAll('[role=menuitem]')].map(row => row.textContent);
const status = () => document.querySelector('.phone-title p')!.textContent;

beforeEach(async () => {
  vi.useFakeTimers();
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true);
  for (const name of ['ResizeObserver', 'IntersectionObserver']) vi.stubGlobal(name, class { observe() {} disconnect() {} });
  HTMLCanvasElement.prototype.getContext = () => null;
  HTMLElement.prototype.setPointerCapture = () => {};
  onClose.mockClear();
  state = OFF;
  listeners = new Set();
  machine = {
    getState: () => state,
    subscribe: listener => (listeners.add(listener), () => void listeners.delete(listener)),
    start: vi.fn(async () => {}),
    stop: vi.fn(async () => {}),
    restart: vi.fn(async () => {}),
    eraseDisk: vi.fn(async () => {}),
    frames: () => null,
    touch: {contact: vi.fn(), liftAll: vi.fn()},
    sideKey: vi.fn(),
    home: vi.fn(async () => {}),
    launch: vi.fn(async () => {}),
    type: vi.fn(async () => {}),
    key: vi.fn(async () => {}),
    setMuted: vi.fn(),
    screenshot: vi.fn(async () => new Blob()),
    openPane: vi.fn(),
    run: vi.fn(),
    follow: vi.fn(() => () => {}),
  };
  document.body.innerHTML = '<div></div>';
  root = createRoot(document.body.firstElementChild!);
  await act(async () =>
    root.render(
      <MachineContext value={machine}>
        <PhonePanel onClose={onClose} />
      </MachineContext>,
    ),
  );
});
afterEach(async () => {
  await act(async () => root.unmount());
  vi.useRealTimers();
});

test('says what state the phone is in', async () => {
  expect(status()).toBe('Off');
  await set({...OFF, phase: 'starting', detail: 'Downloading VioletOS', progress: 0.25});
  expect(status()).toBe('Starting…');
  expect(document.querySelector('.phone-idle')!.textContent).toContain('Downloading VioletOS');
  expect(document.querySelector('[role=progressbar]')!.getAttribute('aria-valuenow')).toBe('25');
  await set(RUNNING);
  expect(status()).toBe('In this browser');
  await set({...RUNNING, locked: true});
  expect(status()).toBe('Screen locked');
  await set({...RUNNING, locked: true, screen: 'asleep'});
  expect(status()).toBe('Screen asleep');
  await set({...RUNNING, detail: 'Turning off'});
  expect(status()).toBe('Turning off…');
  await set({...OFF, phase: 'failed', detail: 'No shared memory.'});
  expect(status()).toBe('Couldn’t start');
  expect(document.querySelector('.phone-idle')!.textContent).toContain('No shared memory.');
  await click('Try Again');
  expect(machine.start).toHaveBeenCalledOnce();
  await set({...OFF, phase: 'booting', detail: 'VioletOS is taking long.'});
  expect(status()).toBe('VioletOS is taking long.');
  await set({...RUNNING, kept: false});
  expect(status()).toBe('Not saved in this browser');
});

test('the menu has what can be done now', async () => {
  await click('Preview options');
  expect(menu()).toEqual(['How to use Preview', 'Start Preview', 'Developer Tools']);
  await set({...OFF, phase: 'starting'});
  expect(menu()).toEqual(['How to use Preview', 'Turn Off Preview', 'Developer Tools']);
  await set({...RUNNING, muted: true, screen: 'asleep'});
  expect(menu()).toEqual([
    'How to use Preview',
    'Enter Text',
    'Wake Screen',
    'Unmute Sound',
    'Restart Preview',
    'Turn Off Preview',
    'Developer Tools',
  ]);
  await click('Unmute Sound');
  expect(machine.setMuted).toHaveBeenCalledWith(false);
  expect(menu()).toEqual([]);
});

test('waking is a short press of the power key', async () => {
  await set({...RUNNING, screen: 'asleep'});
  await click('Wake');
  expect(vi.mocked(machine.sideKey).mock.calls).toEqual([['power', true]]);
  await act(async () => vi.advanceTimersByTime(120));
  expect(vi.mocked(machine.sideKey).mock.calls).toEqual([['power', true], ['power', false]]);
});

test('a side key is down for as long as it is held, whatever ends it', async () => {
  await set(RUNNING);
  const calls = vi.mocked(machine.sideKey).mock.calls;
  const key = find('Volume up')!;
  const press = () => fire(key, new PointerEvent('pointerdown', {button: 0, bubbles: true}));
  const ends: (() => Promise<void>)[] = [
    () => fire(key, new PointerEvent('pointerup', {bubbles: true})),
    () => fire(key, new PointerEvent('lostpointercapture', {bubbles: true})),
    () => fire(window, new Event('blur')),
    () => set({...RUNNING, phase: 'failed'}),
  ];
  for (const end of ends) {
    await press();
    expect(calls).toEqual([['volume-up', true]]);
    await end();
    expect(calls).toEqual([['volume-up', true], ['volume-up', false]]);
    calls.length = 0;
  }
  await set(RUNNING);
  await fire(key, new KeyboardEvent('keydown', {key: ' ', bubbles: true}));
  await fire(key, new KeyboardEvent('keydown', {key: ' ', repeat: true, bubbles: true}));
  await fire(key, new KeyboardEvent('keyup', {key: ' ', bubbles: true}));
  expect(calls).toEqual([['volume-up', true], ['volume-up', false]]);
});

test('shows the volume when it changes or its key is pressed, not when it is first known', async () => {
  const shown = () => document.querySelector('.phone-volume')!.hasAttribute('data-shown');
  await set({...RUNNING, volume: null});
  await set(RUNNING);
  expect(shown()).toBe(false);
  await set({...RUNNING, volume: 9});
  expect(shown()).toBe(true);
  expect(document.querySelector('.phone-volume')!.textContent).toBe('Volume 9 of 15');
  await act(async () => vi.advanceTimersByTime(1500));
  expect(shown()).toBe(false);
  await fire(find('Volume down')!, new PointerEvent('pointerdown', {button: 0, bubbles: true}));
  expect(shown()).toBe(true);
});

test('turning off says so until the phone is off, and can be asked once', async () => {
  await set(RUNNING);
  let done = () => {};
  vi.mocked(machine.stop).mockReturnValue(new Promise(resolve => (done = resolve)));
  await click('Preview options');
  await click('Turn Off Preview');
  expect(status()).toBe('Turning off…');
  await click('Preview options');
  expect(find('Turn Off Preview')!.disabled).toBe(true);
  await set(OFF);
  await act(async () => done());
  expect(status()).toBe('Off');
});

test('what went wrong is a line that goes away', async () => {
  await set(RUNNING);
  vi.mocked(machine.home).mockRejectedValue(new Error('timeout'));
  await click('Home');
  expect(document.querySelector('[role=alert]')!.textContent).toBe('Couldn’t open Home. Try restarting Preview.');
  await act(async () => vi.advanceTimersByTime(6000));
  expect(document.querySelector('[role=alert]')).toBeNull();
});

test('a phone that hears nothing says what to do, until it stops to listen', async () => {
  const alert = () => document.querySelector('[role=alert]')?.textContent;
  await set({...RUNNING, micProblem: 'Allow the microphone.'});
  expect(alert()).toBe('Allow the microphone.');
  expect(status()).toBe('No microphone');
  await act(async () => vi.advanceTimersByTime(6000));
  expect(alert()).toBeUndefined();
  expect(status()).toBe('No microphone');
  await set(RUNNING);
  await set({...RUNNING, micProblem: 'Allow the microphone.'});
  expect(alert()).toBe('Allow the microphone.');
  await set(RUNNING);
  expect(alert()).toBeUndefined();
  expect(status()).toBe('In this browser');
});

test('a failed start is told on the screen, not twice', async () => {
  vi.mocked(machine.start).mockImplementation(async () => {
    await set({...OFF, phase: 'failed', detail: 'No disk.'});
    throw new Error('No disk.');
  });
  await click('Start Preview');
  expect(document.querySelector('[role=alert]')).toBeNull();
  expect(document.querySelector('.phone-idle')!.textContent).toContain('No disk.');
});

test('a disk that cannot be read can be erased, after a question', async () => {
  await set({...OFF, phase: 'failed', detail: 'No disk.'});
  expect(find('Erase Disk…')).toBeUndefined();
  await set({...OFF, phase: 'failed', detail: 'Unreadable.', diskUnreadable: true});
  await click('Erase Disk…');
  expect(machine.eraseDisk).not.toHaveBeenCalled();
  vi.mocked(machine.eraseDisk).mockRejectedValueOnce(new Error('VioletOS runs in another tab.'));
  await click('Erase and Start');
  expect(document.querySelector('.phone-idle')!.textContent).toContain('another tab');
  expect(machine.start).not.toHaveBeenCalled();
  await click('Erase Disk…');
  await click('Erase and Start');
  expect(machine.eraseDisk).toHaveBeenCalledTimes(2);
  expect(machine.start).toHaveBeenCalledTimes(1);
});

test('text from the row goes to the phone; an empty row is Return', async () => {
  await set(RUNNING);
  await click('Preview options');
  await click('Enter Text');
  const field = document.querySelector<HTMLInputElement>('.phone-text input')!;
  expect(document.activeElement).toBe(field);
  await act(async () => {
    Object.getOwnPropertyDescriptor(HTMLInputElement.prototype, 'value')!.set!.call(field, 'hello');
    field.dispatchEvent(new Event('input', {bubbles: true}));
  });
  await click('Insert');
  expect(machine.type).toHaveBeenCalledWith('hello');
  expect(field.value).toBe('');
  await click('Enter');
  expect(machine.key).toHaveBeenCalledWith(0x28);
  await set(OFF);
  await set(RUNNING);
  expect(document.querySelector('.phone-text')).toBeNull();
});

test('the panel’s own key closes it', async () => {
  await click('Hide Preview');
  expect(onClose).toHaveBeenCalledOnce();
});
