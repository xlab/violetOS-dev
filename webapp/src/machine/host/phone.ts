import type {LogStream, MachineState, PhoneApp, SideKey, TouchState, UartPort} from '../types';
import {aheadOfCity, cityFor} from './cities';
import {clockTaken, setClock} from './clock';
import {CommandRing, NO_WAKE, OP, textParts, type Answer, type Command} from './command-ring';
import {Doorbell} from './doorbell';
import type {GuestRam} from './guest-ram';
import {CLOSE_SEARCH, HomeSwipe, TO_HOME} from './home-swipe';
import {BOOT_REPORT, DIRT, FRAME_RECORD, POWER} from './layout';
import {RuntimeLog} from './runtime-log';
import type {HostService} from './service';
import {PowerKey, VolumeKey, volumeLevel} from './side-keys';
import {readTelemetry, type Telemetry} from './telemetry';
import {TouchRing} from './touch-ring';

const LOOK_EVERY_MS = 50;
const LIST_APPS_EVERY_MS = 1000;
const SLOW_BOOT_MS = 180_000;
const SHELL = 'vsh';
const POWER_OFF = 2;
const REBOOT = 3;
/** What the POWER command takes. */
const TOGGLE_SCREEN = 2;
const RESTART = 4;

/** The supervisor's names for its processes, by number (system/supervisor/supervisor.c). */
const COMPONENTS: Record<number, string> = {
  3: 'Runtime',
  4: 'Touch',
  5: 'Display',
  6: 'Storage',
  7: 'Radio',
  8: 'Power',
  22: 'Audio',
  23: 'Bluetooth',
  24: 'Open Runtime',
  25: 'Camera',
  26: 'Sentinel',
  27: 'process manager',
  28: 'network bridge',
  29: 'file bridge',
};

export interface PhoneEvents {
  state(change: Partial<MachineState>): void;
  log(stream: LogStream, text: string): void;
  /** The phone was switched off, or asks for a restart, on its own screen. */
  power(want: 'off' | 'reboot'): void;
  /** Storage does not open the disk. The phone stays locked and never starts Home. */
  diskClosed(why: string): void;
  /** Home has been up for a second. */
  homeReady(): void;
}

interface Waiter {
  resolve(): void;
  reject(error: Error): void;
}

/** One boot of VioletOS, as the host sees it through guest memory. */
export class Phone implements HostService {
  readonly #ram: GuestRam;
  readonly #events: PhoneEvents;
  readonly #bell: Doorbell;
  readonly #touch: TouchRing;
  readonly #commands: CommandRing;
  readonly #log: RuntimeLog;
  readonly #swipe: HomeSwipe;
  readonly #sideKeys: Record<SideKey, PowerKey | VolumeKey>;

  #sent: Partial<MachineState> = {};
  #telemetry: Telemetry | null = null;
  #startedAt: number | null = null;
  #lookAt = 0;
  #powerAsked = false;
  /** The end of the log so far, until Home is up. */
  #lastLog = '';
  #frames: {seq: number; at: number} | null = null;
  #home: {since: number; told: boolean} | null = null;
  #apps = {asked: '', at: -Infinity};
  #clock: number | null = null;
  /** Added to the phone's time where none of its cities has the clock of this place. */
  #clockShift = 0;
  #zoneIsOld = true;
  #shell: Waiter | null = null;

  constructor(ram: GuestRam, uart0: UartPort, session: number, events: PhoneEvents) {
    this.#ram = ram;
    this.#events = events;
    this.#bell = new Doorbell(uart0);
    this.#touch = new TouchRing(ram, this.#bell, session);
    this.#commands = new CommandRing(ram, this.#bell, session);
    this.#log = new RuntimeLog(ram);
    this.#swipe = new HomeSwipe((slot, x, y, state) => this.#touch.contact(slot, x, y, state));
    this.#sideKeys = {
      power: new PowerKey(
        ram,
        () => this.#telemetry && (this.#telemetry.asleep ? 'asleep' : 'awake'),
        () => void this.#toggleScreen(),
      ),
      'volume-up': new VolumeKey(ram, 'volume-up'),
      'volume-down': new VolumeKey(ram, 'volume-down'),
    };
  }

  /** The phone may answer within milliseconds. */
  get waiting(): boolean {
    return (
      this.#commands.waiting ||
      this.#touch.fingers > 0 ||
      this.#swipe.active ||
      Object.values(this.#sideKeys).some(key => key.waiting)
    );
  }

  pass(now: number): boolean {
    this.#startedAt ??= now;
    this.#bell.flush();
    this.#swipe.pass(now);
    for (const key of Object.values(this.#sideKeys)) key.pass(now);
    this.#watchPower();
    if (this.#shell && !this.#touch.fingers && !this.#commands.waiting) this.#sendShellLaunch(this.#shell);
    const moved = this.#commands.pass(now);
    if (moved || now >= this.#lookAt) {
      this.#lookAt = now + LOOK_EVERY_MS;
      this.#look(now);
    }
    return moved;
  }

  close(): void {
    this.#commands.close('The phone was turned off.');
    this.#shell?.reject(new Error('The phone was turned off.'));
    this.#shell = null;
  }

  contact(slot: number, x: number, y: number, state: TouchState): void {
    if (this.#swipe.active) return;
    // A sleeping phone does not look at touches: only the power key wakes it.
    if (state === 1 && this.#telemetry?.asleep) return;
    this.#touch.contact(slot, x, y, state);
  }

  liftAll(): void {
    if (!this.#swipe.active) this.#touch.liftAll();
  }

  sideKey(key: SideKey, down: boolean): void {
    this.#sideKeys[key].set(down);
  }

  battery(percent: number): void {
    this.#ram.store32(POWER, percent);
  }

  /** The page was in the background: the computer may have slept, and the phone's clock with it, or moved. */
  resumed(): void {
    if (this.#home) this.#setClock();
    this.#zoneIsOld = true;
  }

  async goHome(): Promise<void> {
    const free = () => this.#touch.ready && !this.#touch.fingers && !this.#swipe.active;
    if (this.#telemetry) {
      const {frontApp, asleep, locked} = this.#telemetry;
      this.#accept(await this.#command({op: OP.home}));
      // To the phone this is Home already, also when its Search covers it.
      if (free() && frontApp === 'home' && !asleep && !locked) await this.#swipe.start(CLOSE_SEARCH);
    } else if (free()) {
      await this.#swipe.start(TO_HOME);
    } else {
      throw new Error('The phone is still starting.');
    }
  }

  async launch(app: string): Promise<void> {
    const answer = await this.#command({op: OP.launch, text: app});
    if (answer.status >= 0) return;
    const reason = errorOf(answer);
    if (answer.status === -22 || reason.endsWith('not found')) throw new Error(`There is no app named "${app}".`);
    throw new Error(`${app} did not start: ${reason}`);
  }

  async type(text: string): Promise<void> {
    // All parts queue now, so that a key pressed later stays behind them.
    const answers = await Promise.all(textParts(text).map(part => this.#command({op: OP.text, text: part})));
    for (const answer of answers) this.#accept(answer);
  }

  async key(usage: number): Promise<void> {
    this.#accept(await this.#command({op: OP.key, arg0: 0x100 | usage, arg1: 2}));
  }

  /** Resolves when the phone has saved its files and wants the machine to restart. */
  async reboot(): Promise<void> {
    this.#accept(await this.#command({op: OP.power, arg0: RESTART}));
  }

  async #toggleScreen(): Promise<void> {
    try {
      this.#accept(await this.#command({op: OP.power, arg0: TOGGLE_SCREEN}));
    } catch (error) {
      this.#events.log('host', `power key: ${(error as Error).message}\n`);
    }
  }

  /**
   * Starts the shell program behind whatever is in front. Starting puts it in front for a
   * moment, so it waits until no finger is down and brings the old app back at once.
   */
  launchShell(): Promise<void> {
    if (!this.#home?.told) return Promise.reject(new Error('Home is not up yet.'));
    this.#shell?.reject(new Error('Asked again.'));
    return new Promise((resolve, reject) => (this.#shell = {resolve, reject}));
  }

  #sendShellLaunch({resolve, reject}: Waiter): void {
    this.#shell = null;
    const front = this.#telemetry?.frontApp;
    const back: Command =
      front && front !== 'home' && front !== SHELL
        ? {op: OP.launch, flags: NO_WAKE, text: front}
        : {op: OP.home, flags: NO_WAKE};
    this.#commands.sendBatch([{op: OP.launch, flags: NO_WAKE, text: SHELL}, back]).then(([launched]) => {
      if (launched.status >= 0) resolve();
      else reject(new ShellLaunchError(launched.status, errorOf(launched)));
    }, reject);
  }

  #command(command: Command): Promise<Answer> {
    if (!this.#telemetry) return Promise.reject(new Error('The phone is still starting.'));
    return this.#commands.send(command);
  }

  #accept(answer: Answer): void {
    if (answer.status >= 0) return;
    if (answer.status === -13)
      throw new Error(this.#telemetry?.locked ? 'Unlock the phone first.' : 'Answer the question on the phone first.');
    if (answer.status === -19) throw new Error('No app is open on the phone.');
    throw new Error(`The phone refused: ${errorOf(answer)}`);
  }

  #update(change: Partial<MachineState>): void {
    const news = Object.entries(change).filter(([key, value]) => this.#sent[key as keyof MachineState] !== value);
    if (!news.length) return;
    Object.assign(this.#sent, change);
    this.#events.state(Object.fromEntries(news));
  }

  #watchPower(): void {
    const want = this.#ram.load32(POWER + 4);
    if (this.#powerAsked || (want !== POWER_OFF && want !== REBOOT)) return;
    this.#powerAsked = true;
    this.#events.power(want === REBOOT ? 'reboot' : 'off');
  }

  #look(now: number): void {
    const log = this.#log.read();
    if (log) {
      this.#events.log('runtime', log);
      if (!this.#home) this.#watchDisk(log);
    }

    this.#countFrames(now);
    const report = this.#commands.ready ? readTelemetry(this.#ram) : null;
    if (report) this.#telemetry = report;
    this.#update({touchReady: this.#touch.ready, commandsReady: this.#telemetry !== null, volume: volumeLevel(this.#ram)});
    if (this.#telemetry) {
      const {locked, asleep, frontApp} = this.#telemetry;
      this.#update({locked, screen: asleep ? 'asleep' : 'awake', frontApp});
    }
    if (this.#telemetry?.homeRuns) this.#withHome(now, this.#telemetry);

    // Home reports itself before its first picture is on the screen.
    const detail = !this.#home && now - this.#startedAt! >= SLOW_BOOT_MS ? this.#whyNoHome() : '';
    if (this.#frames) this.#update({phase: this.#home ? 'running' : 'booting', detail, progress: null});
    else if (detail) this.#update({detail});

    if (this.#clock !== null && clockTaken(this.#ram, this.#clock)) {
      this.#clock = null;
      this.#events.log('host', 'clock: the phone took the time\n');
    }
  }

  /** docs/specs/host-services.md 4.1 has what closes it. */
  #watchDisk(log: string): void {
    const text = this.#lastLog + log;
    const [, why] = /\/data: volume closed \(([^)\n]*)\)/.exec(text) ?? [];
    this.#lastLog = why === undefined ? text.slice(-100) : '';
    if (why !== undefined) this.#events.diskClosed(why);
  }

  #countFrames(now: number): void {
    if (this.#ram.load32(FRAME_RECORD) !== DIRT) return;
    const seq = this.#ram.load32(FRAME_RECORD + 12);
    this.#frames ??= {seq, at: now};
    const elapsed = now - this.#frames.at;
    if (elapsed < 1000) return;
    this.#update({fps: Math.round((((seq - this.#frames.seq) >>> 0) * 1000) / elapsed)});
    this.#frames = {seq, at: now};
  }

  #withHome(now: number, telemetry: Telemetry): void {
    if (!this.#home) {
      this.#home = {since: now, told: false};
      this.#setClock();
    }
    // Behind a lock screen Home has nothing to show yet.
    if (!this.#home.told && (telemetry.presents > 0 || telemetry.locked) && now - this.#home.since >= 1000) {
      this.#home.told = true;
      this.#events.homeReady();
    }
    // Settings are on the disk, which stays closed until the first unlock.
    if (telemetry.frontApp !== 'settings' && this.#zoneIsOld && (telemetry.opened || !telemetry.locked)) {
      this.#zoneIsOld = false;
      this.#setTimeZone().catch(error => this.#events.log('host', `time zone: ${error.message}\n`));
    }
    if (telemetry.frontApp === 'settings') this.#zoneIsOld = true; // a city can be chosen there
    const apps = `${telemetry.frontPid} ${telemetry.running} ${telemetry.frontApp}`;
    if (apps !== this.#apps.asked && now - this.#apps.at >= LIST_APPS_EVERY_MS) {
      this.#apps = {asked: apps, at: now};
      this.#listApps().catch(error => {
        this.#apps.asked = '';
        this.#events.log('host', `list of apps: ${error.message}\n`);
      });
    }
  }

  async #listApps(): Promise<void> {
    const {text} = await this.#command({op: OP.listApps});
    const {apps} = JSON.parse(text) as {apps: {name: string; title: string; running: boolean; fg: boolean}[]};
    const list = apps
      .filter(({name}) => name !== SHELL)
      .map(({name, title, running, fg}): PhoneApp => ({name, title, running, front: fg}));
    this.#update({apps: list});
  }

  /**
   * Gives the phone this computer's zone, unless the user chose a city there. The page notes its own
   * choice beside theirs, because which city is closest to a zone can change with the season.
   */
  async #setTimeZone(): Promise<void> {
    const setting = async (key: string) => (await this.#command({op: OP.query, text: `get ${key}`})).text.trim();
    const set = async (key: string, value: number) =>
      this.#accept(await this.#command({op: OP.setSetting, text: `${key} ${value}`}));
    const [chosen, noted] = [await setting('time.city'), await setting('web.city')];
    const zone = Intl.DateTimeFormat().resolvedOptions().timeZone;
    const city = cityFor(zone, Date.now());
    const ours = !chosen || chosen === (noted || `${city}`);
    if (ours && noted !== `${city}`) await set('web.city', city);
    if (ours && chosen !== `${city}`) await set('time.city', city);
    // Its 20 cities leave out half of the world. A clock that is wrong in UTC shows the right time.
    const shift = ours ? aheadOfCity(zone, city, Date.now()) : 0;
    if (shift === this.#clockShift) return;
    this.#clockShift = shift;
    this.#setClock();
  }

  /** The time as the phone should have it, in ms since 1970. */
  now(): number {
    return Date.now() + this.#clockShift;
  }

  #setClock(): void {
    this.#clock = setClock(this.#ram, this.now());
  }

  #whyNoHome(): string {
    const [restarts, failed] = [this.#ram.load32(BOOT_REPORT + 8) - 1, this.#ram.load32(BOOT_REPORT + 16)];
    if (restarts < 0) return 'VioletOS is taking long: its services have not started yet.';
    if (restarts === 0) return 'VioletOS is taking long: Home has not started yet.';
    return `VioletOS is taking long: it restarted its services ${restarts} times, last because of ${COMPONENTS[failed] ?? `part ${failed}`}.`;
  }
}

/** The shell program is missing from the image (-2), or did not start. */
export class ShellLaunchError extends Error {
  readonly missing: boolean;

  constructor(status: number, reason: string) {
    super(`the shell did not start: ${reason}`);
    this.missing = status === -2;
  }
}

function errorOf({status, text}: Answer): string {
  try {
    return String((JSON.parse(text) as {error: string}).error);
  } catch {
    return `error ${-status}`;
  }
}
