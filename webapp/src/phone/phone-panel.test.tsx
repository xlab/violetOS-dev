import {act} from 'react';
import {createRoot, type Root} from 'react-dom/client';
import {afterEach, beforeEach, describe, expect, onTestFinished, test, vi} from 'vitest';
import type {Machine, MachineState} from '../machine/types';
import {MachineContext} from '../machine/use-machine';
import type {FullScreen} from './full-screen';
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
const render = (fullScreen?: FullScreen) =>
  act(async () =>
    root.render(
      <MachineContext value={machine}>
        <PhonePanel onClose={onClose} fullScreen={fullScreen} />
      </MachineContext>,
    ),
  );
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
    onOpenPage: vi.fn(() => () => {}),
    follow: vi.fn(() => () => {}),
  };
  document.body.innerHTML = '<div></div>';
  root = createRoot(document.body.firstElementChild!);
  await render();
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
  const level = () => document.querySelector<HTMLElement>('.phone-volume-track span')!.style.transform;
  const loud = level();
  await set({...RUNNING, volume: 9, muted: true});
  expect(document.querySelector('.phone-volume')!.textContent).toBe('Volume 9 of 15, muted');
  expect(level()).toBe(loud);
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
  // a press that took the focus would put an iPhone's keyboard away
  const press = new MouseEvent('mousedown', {bubbles: true, cancelable: true});
  await fire(find('Insert')!, press);
  expect(press.defaultPrevented).toBe(true);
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

describe('full screen', () => {
  const full = (more: Partial<FullScreen> = {}): FullScreen => ({on: true, enter: vi.fn(), leave: vi.fn(), fill: null, setFill: vi.fn(), hint: '', ...more});
  const drawer = () => document.querySelector<HTMLElement>('.phone-drawer')!;
  const open = () => !drawer().hasAttribute('inert') && document.querySelector('.phone-room')!.hasAttribute('data-open');
  const row = (name: string) => [...drawer().querySelectorAll('button')].find(button => (button.getAttribute('aria-label') ?? button.textContent) === name)!;
  const press = (name: string) => act(async () => row(name).click());
  const size = (width: number, height: number) => {
    vi.spyOn(HTMLElement.prototype, 'clientWidth', 'get').mockReturnValue(width);
    vi.spyOn(HTMLElement.prototype, 'clientHeight', 'get').mockReturnValue(height);
    vi.spyOn(HTMLElement.prototype, 'offsetWidth', 'get').mockReturnValue(200); // the drawer
  };
  const finger = (target: Element, type: string, clientX: number, timeStamp: number, pointerId = 5) => {
    const event = new PointerEvent(type, {clientX, clientY: 100, pointerId, isPrimary: true, button: 0, bubbles: true});
    Object.defineProperty(event, 'timeStamp', {value: timeStamp});
    return fire(target, event);
  };
  beforeEach(() => size(393, 852));
  afterEach(() => void vi.restoreAllMocks());

  test('nothing of it shows on a computer', async () => {
    await set(RUNNING);
    expect(document.querySelector('.phone-room')).toBeNull();
    await click('Preview options');
    expect(menu()).not.toContain('Full Screen');
  });

  test('the slip and the menu ask for it', async () => {
    const off = full({on: false});
    await render(off);
    expect(drawer()).toBeNull();
    await click('Full Screen');
    expect(off.enter).toHaveBeenCalledTimes(1);
    await click('Preview options');
    await act(async () => [...document.querySelectorAll<HTMLElement>('[role=menuitem]')].find(item => item.textContent === 'Full Screen')!.click());
    expect(off.enter).toHaveBeenCalledTimes(2);
  });

  test('keeps the phone’s screen, and shows nothing but it and the slip', async () => {
    await render(full({on: false}));
    await set(RUNNING);
    const screen = document.querySelector('.phone-picture');
    await render(full());
    expect(document.querySelector('.phone-picture')).toBe(screen);
    expect(document.querySelector('.phone-header, .phone-controls, .phone-side-key')).toBeNull();
    expect(document.querySelector('.phone-panel')!.getAttribute('data-full')).toBe('stretched');
    expect(open()).toBe(false);
    await render(full({on: false}));
    expect(document.querySelector('.phone-picture')).toBe(screen);
    expect(find('Home')).toBeDefined();
  });

  test('the drawer takes the focus and gives it back; Escape and a tap beside it close it', async () => {
    await render(full());
    await set(RUNNING);
    find('Phone controls')!.focus();
    await click('Phone controls');
    expect(open()).toBe(true);
    expect(document.activeElement).toBe(drawer());
    expect(document.querySelector('.phone-body')!.hasAttribute('inert')).toBe(true);
    await fire(drawer(), new KeyboardEvent('keydown', {key: 'Escape', bubbles: true}));
    expect(open()).toBe(false);
    expect(document.activeElement).toBe(find('Phone controls'));
    await click('Phone controls');
    await act(async () => document.querySelector<HTMLElement>('.phone-shade')!.click());
    expect(open()).toBe(false);
  });

  test('its keys do what the panel’s do, and close it when the phone is what one wants to see', async () => {
    const shown = full();
    await render(shown);
    await set(RUNNING);
    const calls = vi.mocked(machine.sideKey).mock.calls;
    await click('Phone controls');
    expect(status()).toBe('In this browser');

    await fire(row('Volume up'), new PointerEvent('pointerdown', {button: 0, bubbles: true}));
    await fire(row('Volume up'), new PointerEvent('pointerup', {bubbles: true}));
    expect(calls.splice(0)).toEqual([['volume-up', true], ['volume-up', false]]);
    expect(document.querySelector('.phone-volume')!.hasAttribute('data-shown')).toBe(true);
    await press('Mute Sound');
    expect(machine.setMuted).toHaveBeenCalledWith(true);
    for (const muted of [false, true]) {
      await set({...RUNNING, muted});
      const icon = (part: Element) => part.querySelector('svg')!.innerHTML;
      expect(icon(drawer().querySelector('.is-volume')!)).not.toBe(icon(row(muted ? 'Unmute Sound' : 'Mute Sound')));
    }
    await set(RUNNING);
    expect(row('Fill the Screen').getAttribute('aria-checked')).toBe('true');
    await press('Fill the Screen');
    expect(shown.setFill).toHaveBeenCalledWith(false);
    expect(open()).toBe(true);

    await press('Home');
    expect(machine.home).toHaveBeenCalledOnce();
    expect(open()).toBe(false);
    await click('Phone controls');
    await press('Lock Screen');
    expect(calls).toEqual([['power', true]]);
    expect(open()).toBe(false);
    await click('Phone controls');
    await press('Exit Full Screen');
    expect(shown.leave).toHaveBeenCalledOnce();
  });

  test('a phone that is off has only the way out', async () => {
    await render(full({hint: 'Share, then Add to Home Screen.'}));
    await click('Phone controls');
    const usable = [...drawer().querySelectorAll('button')].filter(button => !button.disabled).map(button => button.textContent);
    expect(usable).toEqual(['Exit Full Screen', 'Fill the Screen']);
    expect(drawer().textContent).toContain('Add to Home Screen');
  });

  test('the device’s keyboard makes the page lower, but not the phone', async () => {
    let resized = () => {};
    vi.stubGlobal('ResizeObserver', class { constructor(seen: () => void) { resized = () => seen(); } observe() {} disconnect() {} });
    const resize = (width: number, height: number) => act(async () => (size(width, height), resized()));
    const box = () => ((stage: HTMLElement) => [stage.style.width, stage.style.height])(document.querySelector('.phone-stage')!);
    await render(full());
    await set(RUNNING);
    await click('Phone controls');
    await press('Enter Text');
    expect(document.activeElement).toBe(document.querySelector('.phone-text input'));
    await resize(393, 520);
    expect(box()).toEqual(['393px', '852px']);
    await click('Close text entry');
    expect(box()).toEqual(['393px', '852px']);
    await resize(393, 852);
    await act(async () => vi.advanceTimersByTime(1000));
    await resize(393, 740); // the browser's own bars
    expect(box()).toEqual(['393px', '740px']);
    await resize(852, 393);
    expect(document.querySelector('.phone-panel')!.getAttribute('data-full')).toBe('shape');
    expect(row('Fill the Screen')).toBeUndefined();
  });

  test('an iPhone turned with its keyboard up: only the page’s parts are lower, not the phone', async () => {
    size(393, 480);
    const root = document.documentElement;
    Object.defineProperty(root, 'clientHeight', {value: 852, configurable: true});
    onTestFinished(() => void Reflect.deleteProperty(root, 'clientHeight'));
    await render(full());
    await set(RUNNING);
    expect(document.querySelector<HTMLElement>('.phone-stage')!.style.height).toBe('852px');
  });

  test('what goes wrong is told over the picture', async () => {
    await render(full());
    await set(RUNNING);
    vi.mocked(machine.home).mockRejectedValue(new Error('timeout'));
    await click('Phone controls');
    await press('Home');
    expect(document.querySelector('.phone-footer [role=alert]')!.textContent).toContain('Couldn’t open Home');
  });

  test('a finger on the drawer pulls it, and is no press of the key it began on', async () => {
    await render(full());
    await set(RUNNING);
    await click('Phone controls');
    const room = document.querySelector<HTMLElement>('.phone-room')!;
    await finger(row('Home'), 'pointerdown', 250, 1);
    await finger(row('Home'), 'pointermove', 300, 100);
    expect(room.style.getPropertyValue('--out')).toBe('0.75');
    await finger(room, 'pointermove', 370, 300);
    await finger(room, 'pointerup', 370, 310);
    await fire(row('Home'), new MouseEvent('click', {detail: 1, bubbles: true}));
    expect(open()).toBe(false);
    expect(room.style.getPropertyValue('--out')).toBe('');
    expect(machine.home).not.toHaveBeenCalled();
  });

  test('a drag that brings no click, as on a touch screen, does not cost the next tap', async () => {
    await render(full());
    await click('Phone controls');
    await finger(drawer(), 'pointerdown', 250, 1);
    await finger(drawer(), 'pointermove', 380, 100);
    await finger(drawer(), 'pointerup', 380, 110);
    expect(open()).toBe(false);
    await finger(find('Start Preview')!, 'pointerdown', 200, 500, 6);
    await finger(find('Start Preview')!, 'pointerup', 200, 550, 6);
    await fire(find('Start Preview')!, new MouseEvent('click', {detail: 1, bubbles: true}));
    expect(machine.start).toHaveBeenCalledOnce();
  });

  test('full screen that goes from under a finger leaves nothing of the drag', async () => {
    const slip = () => find('Phone controls')!;
    const pulled = () => document.querySelector<HTMLElement>('.phone-room')!.style.getPropertyValue('--out');
    await render(full());
    await set(RUNNING);
    await finger(slip(), 'pointerdown', 380, 1);
    await finger(slip(), 'pointermove', 280, 100);
    expect(pulled()).toBe('0.5');
    await render(full({on: false}));
    expect(pulled()).toBe('');
    await finger(find('Full Screen')!, 'pointerup', 180, 200);
    expect(document.querySelector('.phone-room')!.hasAttribute('data-open')).toBe(false);

    await render(full());
    await finger(slip(), 'pointerdown', 380, 1000, 6);
    await finger(slip(), 'pointermove', 180, 1100, 6);
    await finger(slip(), 'pointerup', 180, 1300, 6);
    expect(open()).toBe(true);
  });

  test('a key at the side, where the browser gets no touch, is pressed by a tap and by nothing else', async () => {
    await render(full());
    const touch = async (type: string, clientX: number) => {
      const at = [{clientX, clientY: 600}];
      const event = Object.assign(new Event(type, {bubbles: true, cancelable: true}), {changedTouches: at, touches: at});
      await fire(find('Start Preview')!, event);
      return event.defaultPrevented;
    };
    expect(await touch('touchstart', 200)).toBe(false); // the browser's click follows
    await touch('touchend', 200);
    expect(await touch('touchstart', 5)).toBe(true);
    await touch('touchend', 120);
    expect(machine.start).not.toHaveBeenCalled();
    await touch('touchstart', 5);
    await touch('touchend', 6);
    expect(machine.start).toHaveBeenCalledOnce();
  });

  test('from the menu the focus goes to the slip, as the menu is gone', async () => {
    await render(full({on: false}));
    await click('Preview options');
    await render(full());
    expect(document.activeElement).toBe(find('Phone controls'));
  });
});
