import type {MachineState, ShellPhase} from '../types';
import {createAudioFeed} from './audio-feed';
import {GuestRam} from './guest-ram';
import type {FromHost, Request, ToHost} from './messages';
import {createMicFeed} from './mic-feed';
import {createNetRelay} from './net-relay';
import {Phone, ShellLaunchError} from './phone';
import type {HostService} from './service';
import {createShellHub, SHELL_ENDPOINT, type ShellHub} from './shell-hub';

const BUSY_MS = 1;
const WAITING_MS = 4;
/** An answer to what just moved often follows. */
const STAY_AWAKE_MS = 200;
const IDLE_MS = 20;

interface Boot {
  session: number;
  phone: Phone;
  /** By name, for the log. The phone goes on without one that throws. */
  extras: Map<string, HostService>;
}

/** Everything the host does for the phone, without the thread it runs on (serve.ts). */
export class Host {
  readonly #post: (message: FromHost) => void;
  readonly #sound: SharedArrayBuffer;
  readonly #voice: SharedArrayBuffer;
  readonly #tunnelUrl: string | null;
  /** Outlives a boot: panes stay open while the phone restarts. */
  readonly #shell: ShellHub;
  #shellMissing = false;
  #boot: Boot | null = null;
  #movedAt = -Infinity;

  constructor({sound, voice, tunnelUrl}: Extract<ToHost, {type: 'init'}>, post: (message: FromHost) => void) {
    this.#post = post;
    this.#sound = sound;
    this.#voice = voice;
    this.#tunnelUrl = tunnelUrl;
    this.#shell = createShellHub({
      launch: () => this.#launchShell(),
      onPhase: phase => this.#shellPhase(phase),
      log: line => this.#log(line),
      onHostRequest: text => this.#shellAsks(text),
    });
  }

  get running(): boolean {
    return this.#boot !== null;
  }

  handle(message: Exclude<ToHost, {type: 'init'}>): void {
    const phone = this.#boot?.phone;
    switch (message.type) {
      case 'attach':
        return this.#attach(message);
      case 'detach':
        return this.#detach();
      case 'pane':
        return this.#shell.attach(message.port);
      case 'contact':
        return phone?.contact(message.slot, message.x, message.y, message.state);
      case 'lift':
        return phone?.liftAll();
      case 'side-key':
        return phone?.sideKey(message.key, message.down);
      case 'battery':
        return phone?.battery(message.percent);
      case 'resumed':
        return phone?.resumed();
      case 'request': {
        const answer = (error: string | null) => this.#post({type: 'answer', id: message.id, error});
        if (!phone) return answer('The phone is off.');
        perform(phone, message.request).then(
          () => answer(null),
          error => answer(error instanceof Error ? error.message : String(error)),
        );
      }
    }
  }

  /** Looks once at everything. Returns how long to sleep before the next pass, in ms. */
  pass(now: number): number {
    const boot = this.#boot;
    if (!boot) return IDLE_MS;
    let moved = boot.phone.pass(now);
    for (const [name, service] of boot.extras) {
      try {
        if (service.pass(now)) moved = true;
      } catch (error) {
        boot.extras.delete(name);
        this.#log(`${name} stopped: ${error instanceof Error ? (error.stack ?? error.message) : error}`);
      }
    }
    if (moved) this.#movedAt = now;
    if (moved) return BUSY_MS;
    return boot.phone.waiting || now - this.#movedAt < STAY_AWAKE_MS ? WAITING_MS : IDLE_MS;
  }

  #attach({session, ram: memory, uart0}: Extract<ToHost, {type: 'attach'}>): void {
    this.#endBoot();
    const ram = new GuestRam(memory);
    let homeUp = false;
    const phone = new Phone(ram, uart0, session, {
      state: change => this.#post({type: 'state', session, change}),
      log: (stream, text) => this.#post({type: 'log', stream, text}),
      power: want => this.#post({type: 'power', session, want}),
      diskClosed: why => this.#post({type: 'disk-closed', session, why}),
      homeReady: () => {
        homeUp = true;
        this.#shell.phoneReady();
      },
    });
    this.#shellMissing = false;
    this.#boot = {
      session,
      phone,
      extras: new Map<string, HostService>([
        [
          'net',
          createNetRelay(ram, {
            endpoints: new Map([[SHELL_ENDPOINT, this.#shell.endpoint]]),
            tunnelUrl: this.#tunnelUrl,
            log: line => this.#log(line),
            now: () => phone.now(),
          }),
        ],
        ['sound', createAudioFeed(ram, this.#sound)],
        ['microphone', createMicFeed(ram, this.#voice, wanted => this.#post({type: 'microphone', session, wanted}))],
        // The hub knows nothing of boots, and would ask this one for a shell too early.
        ['shell', everySecond(now => homeUp && this.#shell.tick(now))],
      ]),
    };
  }

  #detach(): void {
    this.#endBoot();
    this.#post({type: 'detached'});
  }

  #endBoot(): void {
    if (!this.#boot) return;
    const {phone, extras} = this.#boot;
    phone.close();
    for (const service of extras.values()) service.close();
    this.#boot = null;
    letGo();
  }

  async #launchShell(): Promise<void> {
    if (!this.#boot) throw new Error('The phone is off.');
    try {
      await this.#boot.phone.launchShell();
    } catch (error) {
      if (error instanceof ShellLaunchError && error.missing) {
        this.#shellMissing = true;
        this.#shellPhase('missing');
      }
      throw error;
    }
  }

  /** `home`, `open NAME` and `open ADDRESS` (docs/specs/shell.md 8.3). Gives 'ok', or why not. */
  async #shellAsks(text: string): Promise<string> {
    const phone = this.#boot?.phone;
    if (!phone) return 'The phone is off.';
    const [, what] = /^open (.+)$/s.exec(text) ?? [];
    try {
      if (what && /^https?:/i.test(what)) this.#post({type: 'open-page', url: webAddress(what)});
      else if (what) await phone.launch(what);
      else if (text === 'home') await phone.goHome();
      else throw new Error('this page does not know that request');
      return 'ok';
    } catch (error) {
      const why = error instanceof Error ? error.message : String(error);
      this.#log(`shell: ${text.slice(0, 200)}: ${why}`);
      return why;
    }
  }

  /** This image has no shell: what the hub says about connecting to it does not matter. */
  #shellPhase(phase: ShellPhase): void {
    if (phase === 'connected') this.#shellMissing = false;
    const change: Partial<MachineState> = {shell: this.#shellMissing ? 'missing' : phase};
    if (this.#boot) this.#post({type: 'state', session: this.#boot.session, change});
  }

  #log(line: string): void {
    this.#post({type: 'log', stream: 'host', text: `${line}\n`});
  }
}

/** An address for a tab of its own. Before the host somebody's name could stand, which looks like a host. */
function webAddress(text: string): string {
  if (!URL.canParse(text)) throw new Error('This is not a web address.');
  const url = new URL(text);
  if (url.username || url.password) throw new Error('An address with a name or a password in it is not opened.');
  return url.href;
}

/**
 * The browser does not see how much memory hangs on a phone that was turned off, and this thread
 * allocates too little to be cleaned up on its own. Asking for much makes it look.
 */
function letGo(): void {
  try {
    new ArrayBuffer(128 << 20);
  } catch {
    // then there is pressure enough
  }
}

function everySecond(tick: (now: number) => void): HostService {
  let next = 0;
  return {
    pass(now) {
      if (now >= next) {
        next = now + 1000;
        tick(now);
      }
      return false;
    },
    close() {},
  };
}

function perform(phone: Phone, request: Request): Promise<void> {
  switch (request.do) {
    case 'home':
      return phone.goHome();
    case 'launch':
      return phone.launch(request.app);
    case 'type':
      return phone.type(request.text);
    case 'key':
      return phone.key(request.usage);
    case 'reboot':
      return phone.reboot();
  }
}
