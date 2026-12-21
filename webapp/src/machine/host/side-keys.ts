import type {GuestRam} from './guest-ram';
import {AUD1, POWER, VOLUME} from './layout';

const POWER_WAKE_LINES = POWER + 0x34;
const POWER_KEY_HELD = POWER + 0x44;
const POWER_KEY_PRESSES = POWER + 0x48;
const WAKE_POWER_KEY = 1;

/** The guest times the press itself: short is sleep, two are the power sheet, long calls the agent. */
export function powerKey(ram: GuestRam, down: boolean): void {
  if (down) ram.store32(POWER_KEY_PRESSES, ram.load32(POWER_KEY_PRESSES) + 1);
  ram.store32(POWER_KEY_HELD, down ? 1 : 0);
  if (down) ram.or32(POWER_WAKE_LINES, WAKE_POWER_KEY);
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
