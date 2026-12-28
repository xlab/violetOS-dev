import {SCREEN_HEIGHT, SCREEN_WIDTH, type TouchState} from '../types';
import type {Doorbell} from './doorbell';
import type {GuestRam} from './guest-ram';
import {SESSION, TOUCH_ACK, TOUCH_HEAD, TOUCH_RING, VSHM} from './layout';

const FRAMES = 64;
const FRAME_BYTES = 64;
const FINGERS = 6;

/** Fingers on the glass, as frames in shared memory (docs/specs/phone-controller.md 3.3). */
export class TouchRing {
  readonly #ram: GuestRam;
  readonly #bell: Doorbell;
  readonly #session: number;
  readonly #down = new Map<number, readonly [x: number, y: number]>();
  #seq = 0;

  constructor(ram: GuestRam, bell: Doorbell, session: number) {
    this.#ram = ram;
    this.#bell = bell;
    this.#session = session;
  }

  /** Display starts reading at the newest frame when it adopts a session: earlier ones are lost. */
  get ready(): boolean {
    return this.#ram.load32(TOUCH_ACK) === VSHM && this.#ram.load32(TOUCH_ACK + SESSION) === this.#session;
  }

  get fingers(): number {
    return this.#down.size;
  }

  contact(slot: number, x: number, y: number, state: TouchState): void {
    if (!this.ready || !(slot >= 0 && slot < FINGERS)) return;
    const at = [clamp(x, SCREEN_WIDTH - 1), clamp(y, SCREEN_HEIGHT - 1)] as const;
    const held = this.#down.get(slot);
    if (state === 1) {
      if (held) this.contact(slot, ...held, 3);
    } else if (!held) {
      return;
    }
    this.#down.set(slot, at);
    // Every frame lists all the fingers: the guest may drop frames it is too late for. They are in the
    // order in which they came down, which is all that says it when several are new to the guest.
    const contacts = [...this.#down].map(([other, where]) => [other, where, other === slot ? state : 2] as const);
    if (state === 3) this.#down.delete(slot);
    this.#send(contacts);
  }

  liftAll(): void {
    for (const [slot, at] of [...this.#down]) this.contact(slot, ...at, 3);
  }

  #send(contacts: readonly (readonly [slot: number, at: readonly [number, number], state: TouchState])[]): void {
    const ram = this.#ram;
    const frame = TOUCH_RING + (this.#seq % FRAMES) * FRAME_BYTES;
    this.#seq = (this.#seq + 1) >>> 0;
    ram.fill(frame, FRAME_BYTES);
    ram.store16(frame + 4, contacts.length);
    ram.store16(frame + 6, (this.#down.size ? 0 : 1) | (contacts.length > 1 ? 2 : 0));
    contacts.forEach(([slot, [x, y], state], i) => {
      const contact = frame + 16 + i * 8;
      ram.store16(contact, x);
      ram.store16(contact + 2, y);
      ram.store16(contact + 4, slot | (state << 8));
    });
    ram.store32(frame, this.#seq);
    ram.store32(TOUCH_HEAD + 4, this.#seq);
    ram.store32(TOUCH_HEAD, this.#seq);
    this.#bell.ring('touch');
  }
}

/** The guest does not check positions. */
function clamp(value: number, max: number): number {
  return Math.min(Math.max(Math.trunc(value) || 0, 0), max);
}
