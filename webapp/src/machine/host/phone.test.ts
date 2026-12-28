// @vitest-environment node
import {beforeEach, describe, expect, test, vi} from 'vitest';
import type {LogStream, MachineState} from '../types';
import {bootWords} from './boot-words';
import {GuestRam} from './guest-ram';
import {ModelGuest} from './model-guest';
import {Phone} from './phone';

const SESSION = 0xcafe_0001;
/** One for the file: the windows in use are cleared between tests. */
const memory = new ModelGuest().memory.buffer;

let guest: ModelGuest;
let phone: Phone;
let now: number;
let state: Partial<MachineState>;
let logs: Record<LogStream, string>;
let events: string[];
let zone: string;

beforeEach(() => {
  zone = 'Europe/Berlin';
  vi.spyOn(Intl.DateTimeFormat.prototype, 'resolvedOptions').mockImplementation(() => ({timeZone: zone}) as Intl.ResolvedDateTimeFormatOptions);
  const all = new Uint8Array(memory);
  all.fill(0, 0x0900_0000, 0x0931_0000);
  all.fill(0, 0x398b_5000, 0x398b_6000);
  guest = new ModelGuest(memory);
  for (const [addr, value] of bootWords({session: SESSION, battery: 85})) guest.set32(addr, value);
  now = 1000;
  state = {};
  logs = {serial: '', runtime: '', host: ''};
  events = [];
  phone = new Phone(new GuestRam(guest.memory), guest.uart0, SESSION, {
    state: change => Object.assign(state, change),
    log: (stream, text) => (logs[stream] += text),
    power: want => events.push(want),
    diskClosed: why => events.push(`disk closed: ${why}`),
    homeReady: () => events.push('home ready'),
  });
});

/** Host and guest take turns every 10 ms; promises settle in between, as in the worker. */
async function run(ms: number): Promise<void> {
  for (const until = now + ms; now < until; now += 10) {
    phone.pass(now);
    guest.step(now);
    await null;
    await null;
    await null;
    await null;
  }
}

async function boot(): Promise<void> {
  guest.startDisplay();
  guest.startRuntime();
  guest.commit();
  guest.startHome();
  guest.presents = 1;
  await run(200);
}

/** What the promise did after some time on both sides. */
async function outcome(promise: Promise<unknown>, ms = 500): Promise<unknown> {
  let result: unknown = 'pending';
  promise.then(
    () => (result = 'done'),
    error => (result = (error as Error).message),
  );
  await run(ms);
  return result;
}

describe('the way up', () => {
  test('goes from the first picture to Home', async () => {
    await run(100);
    expect(state).toMatchObject({touchReady: false, commandsReady: false, volume: 8});
    expect(state.phase).toBeUndefined();

    guest.startDisplay();
    guest.commit();
    await run(100);
    expect(state).toMatchObject({phase: 'booting', touchReady: true, commandsReady: false});

    guest.startRuntime();
    await run(100);
    expect(state).toMatchObject({phase: 'booting', commandsReady: true, frontApp: ''});

    guest.startHome();
    await run(100);
    expect(state).toMatchObject({phase: 'running', frontApp: 'home', locked: false, screen: 'awake'});
    expect(events).toEqual([]);
    guest.presents = 1;
    await run(1100);
    expect(events).toEqual(['home ready']);
  });

  test('Home that reports itself before its first picture runs once the picture is there', async () => {
    guest.startDisplay();
    guest.startRuntime();
    guest.startHome();
    await run(100);
    expect(state).toMatchObject({commandsReady: true, frontApp: 'home'});
    expect(state.phase).toBeUndefined();
    guest.commit();
    await run(100);
    expect(state).toMatchObject({phase: 'running', detail: ''});
  });

  test('gives the phone the time once Home runs', async () => {
    const before = BigInt(Date.now()) * 1_000_000n;
    await boot();
    await run(100);
    expect(guest.wallClock).toBeGreaterThanOrEqual(before);
    expect(logs.host).toContain('clock');
    guest.wallClock = null;
    phone.resumed();
    await run(50);
    expect(guest.wallClock).toBeGreaterThanOrEqual(before);
  });

  test('sets the time zone only when nobody chose one', async () => {
    await boot();
    await run(200);
    expect(guest.settings.get('time.city')).toBe('15');
  });

  test('shows the right time where none of its cities is', async () => {
    zone = 'Asia/Dubai';
    guest.settings.set('time.city', '18');
    await boot();
    await run(200);
    // Mumbai is an hour and a half ahead.
    const late = Date.now() - Number(guest.wallClock! / 1_000_000n);
    expect(late).toBeGreaterThanOrEqual(90 * 60_000);
    expect(late).toBeLessThan(91 * 60_000);
    guest.wallClock = null;
    phone.resumed();
    await run(50);
    expect(Date.now() - Number(guest.wallClock! / 1_000_000n)).toBeGreaterThanOrEqual(90 * 60_000);
  });

  test('knows its own choice of a city when the season changed what is closest', async () => {
    zone = 'America/Phoenix';
    const april = Date.UTC(2027, 3, 10);
    vi.spyOn(Date, 'now').mockReturnValue(april);
    guest.settings.set('time.city', '8'); // Denver, the closest in winter
    guest.settings.set('web.city', '8');
    await boot();
    await run(200);
    expect(guest.settings.get('time.city')).toBe('0');
    expect(guest.settings.get('web.city')).toBe('0');
    expect(Number(guest.wallClock! / 1_000_000n)).toBe(april);
  });

  test('gives a city that is chosen later its own time, and takes the shift back up', async () => {
    zone = 'Asia/Dubai';
    await boot();
    await run(200);
    const ours = guest.settings.get('time.city')!;
    const visitSettings = async (city: string) => {
      guest.front = 'settings';
      await run(1100);
      guest.settings.set('time.city', city);
      guest.front = 'home';
      guest.wallClock = null;
      await run(1100);
      return Math.abs(Date.now() - Number(guest.wallClock! / 1_000_000n));
    };
    expect(await visitSettings('16')).toBeLessThan(60_000);
    expect(guest.settings.get('time.city')).toBe('16');
    expect(await visitSettings(ours)).toBeGreaterThan(30 * 60_000);
  });

  test('leaves a chosen time zone alone', async () => {
    guest.settings.set('time.city', '7');
    await boot();
    await run(200);
    expect(guest.settings.get('time.city')).toBe('7');
    expect(guest.commands.some(({op}) => op === 18)).toBe(false);
    expect(Math.abs(Date.now() - Number(guest.wallClock! / 1_000_000n))).toBeLessThan(60_000);
  });

  test('says what is known when Home does not come, and still notices it later', async () => {
    guest.startDisplay();
    guest.commit();
    guest.startRuntime();
    guest.set32(0x4930_0008, 3);
    guest.set32(0x4930_0010, 6);
    await run(1000);
    now += 200_000;
    await run(100);
    expect(state.detail).toContain('2 times, last because of Storage');
    guest.startHome();
    await run(100);
    expect(state).toMatchObject({phase: 'running', detail: ''});
  });
});

describe('touch', () => {
  test('needs the phone to have taken the session', async () => {
    guest.set32(0x4912_2000, 0x4d48_5356);
    guest.set32(0x4912_2008, SESSION + 1);
    phone.contact(0, 10, 10, 1);
    guest.startDisplay();
    await run(50);
    expect(guest.touches).toEqual([]);
  });

  test('sends each finger with all the others in the order they came, clamped to the screen', async () => {
    await boot();
    phone.contact(0, 100.9, 200, 1);
    phone.contact(1, -5, 5000, 1);
    phone.contact(0, 110, 210, 2);
    phone.contact(3, 1, 1, 2); // was never down
    phone.contact(1, 0, 1599, 2);
    phone.contact(0, 110, 210, 3);
    phone.contact(0, 7, 7, 1); // comes again, after the other one
    phone.liftAll();
    await run(10);
    expect(guest.touches.map(frame => frame.map(({slot, x, y, state}) => [slot, x, y, state]))).toEqual([
      [[0, 100, 200, 1]],
      [[0, 100, 200, 2], [1, 0, 1599, 1]],
      [[0, 110, 210, 2], [1, 0, 1599, 2]],
      [[0, 110, 210, 2], [1, 0, 1599, 2]],
      [[0, 110, 210, 3], [1, 0, 1599, 2]],
      [[1, 0, 1599, 2], [0, 7, 7, 1]],
      [[1, 0, 1599, 3], [0, 7, 7, 2]],
      [[0, 7, 7, 3]],
    ]);
    expect(guest.serialIn.every(byte => byte === 0x5a || byte === 0xa5)).toBe(true);
    expect(phone.waiting).toBe(false);
  });

  test('goes round the ring of 64 frames', async () => {
    await boot();
    phone.contact(0, 0, 0, 1);
    for (let x = 1; x < 200; x++) {
      phone.contact(0, x, x, 2);
      if (x % 50 === 0) await run(10);
    }
    phone.contact(0, 5, 5, 3);
    await run(10);
    expect(guest.touches).toHaveLength(201);
    expect(guest.touches[150][0]).toMatchObject({x: 150, state: 2});
    expect(guest.touches.at(-1)![0].state).toBe(3);
  });

  test('does not start on a sleeping screen, but a finger that is down can lift', async () => {
    await boot();
    phone.contact(0, 50, 50, 1);
    guest.asleep = true;
    await run(100);
    expect(state.screen).toBe('asleep');
    phone.contact(0, 50, 50, 3);
    phone.contact(0, 60, 60, 1);
    phone.contact(0, 60, 60, 3);
    await run(10);
    expect(guest.touches.map(([finger]) => finger.state)).toEqual([1, 3]);
  });

  test('goes Home with a finger before commands work', async () => {
    guest.startDisplay();
    const done = phone.goHome();
    phone.contact(0, 1, 1, 1); // the swipe has the glass
    expect(await outcome(done)).toBe('done');
    const path = guest.touches.map(([{y, state}]) => [y, state]);
    expect(path[0]).toEqual([1586, 1]);
    expect(path.at(-1)).toEqual([840, 3]);
    expect(path).toHaveLength(8);
    expect(guest.commands).toEqual([]);
  });
});

describe('commands', () => {
  test('keeps text and keys in order and cuts text between characters', async () => {
    await boot();
    const long = `${'x'.repeat(483)}\u{1f49c}${'é'.repeat(300)}`;
    const done = Promise.all([phone.type(long), phone.key(0x28), phone.type('end')]);
    expect(await outcome(done)).toBe('done');
    expect(guest.typed).toEqual(['x'.repeat(483), `\u{1f49c}${'é'.repeat(240)}`, 'é'.repeat(60), '<128>', 'end']);
  });

  test('explains refusals', async () => {
    await boot();
    expect(await outcome(phone.launch('chess'))).toBe('done');
    expect(await outcome(phone.launch('nothing'))).toBe('There is no app named "nothing".');
    expect(await outcome(phone.launch('x'.repeat(600)))).toBe('That is too long.');
    guest.locked = true;
    await run(100);
    expect(await outcome(phone.type('a'))).toBe('Unlock the phone first.');
    expect(await outcome(phone.goHome())).toBe('done');
  });

  test('says so when the phone is not ready', async () => {
    expect(await outcome(phone.goHome(), 50)).toBe('The phone is still starting.');
    expect(await outcome(phone.launch('chess'), 50)).toBe('The phone is still starting.');
  });

  test('lists apps when they change, without the shell, and not all the time', async () => {
    guest.apps = Array.from({length: 40}, (_, i) => ({name: `app${i}`, title: `App ${i}`})).concat(guest.apps);
    await boot();
    await run(3000);
    const lists = () => guest.commands.filter(({op}) => op === 7).length;
    expect(state.apps).toHaveLength(43);
    expect(state.apps![0]).toEqual({name: 'home', title: 'Home', running: true, front: true});
    expect(state.apps!.some(({name}) => name === 'vsh')).toBe(false);
    expect(lists()).toBe(1);

    expect(await outcome(phone.launch('chess'), 1500)).toBe('done');
    expect(lists()).toBe(2);
    expect(state.frontApp).toBe('chess');
    expect(state.apps!.filter(({front}) => front).map(({name}) => name)).toEqual(['chess']);
  });

  test('does not take a large answer that another one replaced', async () => {
    guest.apps = Array.from({length: 40}, (_, i) => ({name: `app${i}`, title: `App ${i}`}));
    await boot();
    const answer = guest.answer.bind(guest);
    let replaced = 0;
    guest.answer = (request, status, text) => {
      answer(request, status, text);
      if (text.length > 220 && !replaced++) answer(0xffff, 0, `{"apps":[]${' '.repeat(text.length - 11)}}`);
    };
    guest.front = 'app1';
    await run(3000);
    expect(replaced).toBeGreaterThan(1);
    expect(state.apps!.find(({front}) => front)?.name).toBe('app1');
  });

  test('gives up on a phone that hangs, takes the command back, and goes on', async () => {
    await boot();
    await run(1500);
    guest.deaf = true;
    const lost = phone.type('lost');
    expect(await outcome(lost, 16_000)).toBe('The phone did not answer.');
    guest.deaf = false;
    expect(await outcome(phone.type('kept'))).toBe('done');
    expect(guest.typed).toEqual(['kept']);
  });

  test('a runtime that restarts does not get old commands again', async () => {
    await boot();
    for (let i = 0; i < 150; i++) expect(await outcome(phone.type(`${i};`), 30)).toBe('done');
    expect(guest.typed).toHaveLength(150);
    guest.startRuntime();
    await run(500);
    expect(guest.typed).toHaveLength(150);
    expect(await outcome(phone.type('after'))).toBe('done');
    expect(guest.typed.at(-1)).toBe('after');
  });

  test('ends every wait when the machine stops', async () => {
    await boot();
    guest.deaf = true;
    const waits = [phone.type('a'), phone.type('b'), phone.key(1)];
    await run(20);
    phone.close();
    expect((await Promise.allSettled(waits)).map(({status}) => status)).toEqual(['rejected', 'rejected', 'rejected']);
  });
});

describe('the shell', () => {
  test('is started behind the front app in one go, but never under a finger', async () => {
    await boot();
    await run(1200);
    await outcome(phone.launch('chess'));
    guest.commands.length = 0;
    phone.contact(0, 1, 1, 1);
    const started = phone.launchShell();
    await run(500);
    expect(guest.commands.filter(({op}) => op === 5)).toEqual([]);
    phone.contact(0, 1, 1, 3);
    expect(await outcome(started)).toBe('done');
    expect(guest.commands.filter(({op}) => op === 5).map(({text, flags}) => [text, flags])).toEqual([
      ['vsh', 1],
      ['chess', 1],
    ]);
    expect(guest.front).toBe('chess');
  });

  test('goes back to Home, and says when the image has no shell', async () => {
    await boot();
    expect(await outcome(phone.launchShell(), 50)).toBe('Home is not up yet.');
    await run(1200);
    expect(await outcome(phone.launchShell())).toBe('done');
    expect(guest.front).toBe('home');
    guest.apps = [];
    const refused = phone.launchShell().catch((error: unknown) => error);
    await run(200);
    expect(await refused).toMatchObject({missing: true});
  });
});

describe('Home', () => {
  test('when it is in front already, a touch closes the Search that may cover it', async () => {
    await boot();
    expect(await outcome(phone.launch('chess'))).toBe('done');
    expect(await outcome(phone.goHome())).toBe('done');
    expect(guest.touches).toHaveLength(0);
    // Twice at once: one swipe, and both answer.
    expect(await outcome(Promise.all([phone.goHome(), phone.goHome()]))).toBe('done');
    const ys = guest.touches.map(([finger]) => finger.y);
    expect(ys).toEqual([1590, 1564, 1591, 1591]);
    guest.asleep = true;
    await run(100);
    guest.touches.length = 0;
    expect(await outcome(phone.goHome())).toBe('done');
    expect(guest.touches).toHaveLength(0);
  });
});

describe('side keys and power', () => {
  test('a click on a volume key is one step however short it is', async () => {
    await boot();
    for (let i = 0; i < 3; i++) {
      phone.sideKey('volume-up', true);
      phone.sideKey('volume-up', false);
    }
    await run(1000);
    expect(state.volume).toBe(11);
    guest.level = 15;
    phone.sideKey('volume-up', true);
    phone.sideKey('volume-up', false);
    await run(1000);
    expect(guest.get32(0x4920_4000)).toBe(0);
  });

  const powerWords = () => [guest.get32(0x4900_2044), guest.get32(0x4900_2048), guest.get32(0x4900_2034)];

  test('a short press of the power key turns the screen off and on at once', async () => {
    await boot();
    for (const screen of ['asleep', 'awake', 'asleep']) {
      phone.sideKey('power', true);
      await run(120);
      phone.sideKey('power', false);
      await run(100);
      expect(state.screen).toBe(screen);
    }
    expect(powerWords()).toEqual([0, 0, 0]);
  });

  test('a click on it may be shorter than a pass', async () => {
    await boot();
    phone.sideKey('power', true);
    phone.sideKey('power', false);
    await run(100);
    expect(state.screen).toBe('asleep');
  });

  test('a long press is the key itself, until it is let go', async () => {
    await boot();
    phone.sideKey('power', true);
    await run(390);
    expect(powerWords()).toEqual([0, 0, 0]);
    await run(50);
    expect(powerWords()).toEqual([1, 1, 0]);
    phone.sideKey('power', false);
    await run(100);
    expect(powerWords()).toEqual([0, 1, 0]);
    expect(state.screen).toBe('awake');
  });

  test('a long press raises the wake line only for a phone that sleeps', async () => {
    await boot();
    guest.asleep = true;
    await run(100);
    phone.sideKey('power', true);
    await run(450);
    expect(powerWords()).toEqual([1, 1, 1]);
    phone.sideKey('power', false);
  });

  test('is the key itself while the phone takes no commands', () => {
    phone.sideKey('power', true);
    expect(powerWords()).toEqual([1, 1, 0]);
    phone.sideKey('power', false);
    expect(powerWords()).toEqual([0, 1, 0]);
  });

  test('tells once that the phone wants to be off or to restart', async () => {
    await boot();
    expect(await outcome(phone.reboot())).toBe('done');
    expect(events.filter(event => event === 'reboot')).toHaveLength(1);
  });
});

describe('what the phone says', () => {
  test('follows the log round its ring and through a restart of the runtime', async () => {
    guest.startRuntime();
    let expected = '';
    for (let i = 0; i < 900; i++) {
      const line = `[open] line ${i} ÄÖ\u{1f49c} ${'.'.repeat(i % 70)}\n`;
      guest.log(line);
      expected += line;
      if (i % 40 === 0) await run(60);
    }
    await run(60);
    expect(logs.runtime).toBe(expected);

    guest.startRuntime();
    guest.log('[open] again\n');
    await run(60);
    expect(logs.runtime).toBe(`${expected}[open] again\n`);
  });

  test('keeps the end of a log that was faster than the host', async () => {
    guest.startRuntime();
    guest.log(`${'a'.repeat(5000)}\n`);
    guest.log(`${'b'.repeat(32767)}\n`);
    await run(60);
    expect(logs.runtime).toBe(`${'b'.repeat(32767)}\n`);
  });

  test('does not believe a report that is being written', async () => {
    await boot();
    phone.pass((now += 100));
    guest.locked = true;
    guest.report();
    const seq = guest.get32(0x4912_8080);
    guest.set32(0x4912_8080, seq - 1);
    phone.pass((now += 100));
    expect(state.locked).toBe(false);
    guest.set32(0x4912_8080, seq);
    phone.pass((now += 100));
    expect(state.locked).toBe(true);
  });

  test('counts frames per second, over the wrap of the counter too', async () => {
    guest.set32(0x798b_500c, 0xffff_fff0);
    guest.commit();
    for (let i = 0; i < 100; i++) {
      guest.commit();
      await run(20);
    }
    expect(state.fps).toBe(50);
    await run(2000);
    expect(state.fps).toBe(0);
  });
});
