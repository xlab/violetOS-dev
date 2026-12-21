import type {GuestRam} from './guest-ram';
import {AUD1, POWER, VOLUME} from './layout';

const POWER_WAKE_LINES = POWER + 0x34;
const POWER_KEY_HELD = POWER + 0x44;
const POWER_KEY_PRESSES = POWER + 0x48;
const WAKE_POWER_KEY = 1;

const LONG_PRESS_MS = 400;

/**
 * The power key. The guest can time a press itself, but then a short one acts 320 ms after
 * its end, and up to 2 s after when the phone sleeps. So, as in the Mac app, a short press
 * is a command and only a long one is the key: that calls the agent.
 */
export class PowerKey {
  readonly #ram: GuestRam;
  /** What the phone says about its screen, or null while it takes no commands: then every press is the key. */
  readonly #screen: () => 'awake' | 'asleep' | null;
  readonly #toggle: () => void;
  #down = false;
  #since: number | null = null;
  #held = false;

  constructor(ram: GuestRam, screen: () => 'awake' | 'asleep' | null, toggle: () => void) {
    this.#ram = ram;
    this.#screen = screen;
    this.#toggle = toggle;
  }

  get waiting(): boolean {
    return this.#down && !this.#held;
  }

  set(down: boolean): void {
    if (down === this.#down) return;
    this.#down = down;
    this.#since = null;
    if (down && !this.#screen()) this.#hold(true);
    else if (this.#held) this.#hold(false);
    else if (!down) this.#toggle();
  }

  pass(now: number): void {
    if (!this.waiting) return;
    this.#since ??= now;
    if (now - this.#since >= LONG_PRESS_MS) this.#hold(true);
  }

  #hold(held: boolean): void {
    this.#held = held;
    if (held) this.#ram.store32(POWER_KEY_PRESSES, this.#ram.load32(POWER_KEY_PRESSES) + 1);
    this.#ram.store32(POWER_KEY_HELD, held ? 1 : 0);
    // To a phone that is awake this line says: sleep.
    if (held && this.#screen() === 'asleep') this.#ram.or32(POWER_WAKE_LINES, WAKE_POWER_KEY);
  }
}

/** The phone's volume, 0..15, or null before its Audio service runs. */
export function volumeLevel(ram: GuestRam): number | null {
  return ram.load32(VOLUME + 8) === AUD1 ? ram.load32(VOLUME + 16) : null;
}

const PRESS_MS = 60;
/** When the level does not move: at an end of the scale, or before Audio runs. */
const PRESS_AT_MOST_MS = 300;
const GAP_MS = 60;

/**
 * One volume key. The guest sees a level and wants it steady for 20 ms of its own time,
 * pressed or not. A click of the mouse can be shorter, so a press lasts until the
 * volume moved, and quick clicks are played one after the other.
 */
export class VolumeKey {
  readonly #ram: GuestRam;
  readonly #bit: number;
  readonly #steps: boolean[] = [];
  #asked = false;
  #held = false;
  #since = -Infinity;
  #levelBefore: number | null = null;

  constructor(ram: GuestRam, key: 'volume-up' | 'volume-down') {
    this.#ram = ram;
    this.#bit = key === 'volume-up' ? 1 : 2;
  }

  get waiting(): boolean {
    return this.#steps.length > 0;
  }

  set(down: boolean): void {
    if (down === this.#asked) return;
    this.#asked = down;
    this.#steps.push(down);
  }

  pass(now: number): void {
    if (!this.#steps.length || now - this.#since < this.#lasts()) return;
    this.#held = this.#steps.shift()!;
    this.#since = now;
    this.#levelBefore = volumeLevel(this.#ram);
    const others = this.#ram.load32(VOLUME) & ~this.#bit;
    this.#ram.store32(VOLUME, this.#held ? others | this.#bit : others);
  }

  /** How long the present position has to stay. */
  #lasts(): number {
    if (!this.#held) return GAP_MS;
    return volumeLevel(this.#ram) === this.#levelBefore ? PRESS_AT_MOST_MS : PRESS_MS;
  }
}
