import {SCREEN_HEIGHT, SCREEN_WIDTH, type TouchInput, type TouchState} from '../machine/types';
import {clamp, mirrored, type Point} from './geometry';

const SLOTS = 6;

/** Passes contacts on, with at most one move per finger between two flushes. */
export class Contacts implements TouchInput {
  readonly #phone: {readonly touch: TouchInput};
  readonly #moves = new Map<number, Point>();

  constructor(phone: {readonly touch: TouchInput}) {
    this.#phone = phone;
  }

  contact(slot: number, x: number, y: number, state: TouchState): void {
    if (state === 2) return void this.#moves.set(slot, [x, y]);
    this.#sendMove(slot);
    this.#phone.touch.contact(slot, x, y, state);
  }

  /** Once per animation frame. */
  flush(): void {
    for (const slot of [...this.#moves.keys()]) this.#sendMove(slot);
  }

  liftAll(): void {
    this.#moves.clear();
    this.#phone.touch.liftAll();
  }

  #sendMove(slot: number): void {
    const at = this.#moves.get(slot);
    if (!at) return;
    this.#moves.delete(slot);
    this.#phone.touch.contact(slot, ...at, 2);
  }
}

interface Finger {
  slot: number;
  at: Point;
  /** Slot of the second finger while Option is held. */
  second: number | null;
}

/** Gives every pointer of the page a finger on the phone, or two with Option. */
export class Fingers {
  readonly #out: TouchInput;
  readonly #down = new Map<number, Finger>();

  constructor(out: TouchInput) {
    this.#out = out;
  }

  get any(): boolean {
    return this.#down.size > 0;
  }

  /** False when six fingers are down already. */
  press(pointer: number, at: Point, two: boolean): boolean {
    this.lift(pointer);
    const slot = this.#freeSlot();
    if (slot === null) return false;
    const finger: Finger = {slot, at, second: null};
    this.#down.set(pointer, finger);
    this.#out.contact(slot, ...at, 1);
    if (two) this.#pressSecond(finger);
    return true;
  }

  move(pointer: number, at: Point, two: boolean): void {
    const finger = this.#down.get(pointer);
    if (!finger) return;
    if (at[0] !== finger.at[0] || at[1] !== finger.at[1]) {
      finger.at = at;
      this.#out.contact(finger.slot, ...at, 2);
      if (finger.second !== null) this.#out.contact(finger.second, ...mirrored(at), 2);
    }
    if (two && finger.second === null) this.#pressSecond(finger);
    if (!two) this.#liftSecond(finger);
  }

  lift(pointer: number): void {
    const finger = this.#down.get(pointer);
    if (!finger) return;
    this.#liftSecond(finger);
    this.#down.delete(pointer);
    this.#out.contact(finger.slot, ...finger.at, 3);
  }

  liftAll(): void {
    this.#down.clear();
    this.#out.liftAll();
  }

  #pressSecond(finger: Finger): void {
    finger.second = this.#freeSlot();
    if (finger.second !== null) this.#out.contact(finger.second, ...mirrored(finger.at), 1);
  }

  #liftSecond(finger: Finger): void {
    if (finger.second === null) return;
    this.#out.contact(finger.second, ...mirrored(finger.at), 3);
    finger.second = null;
  }

  #freeSlot(): number | null {
    const taken = new Set([...this.#down.values()].flatMap(({slot, second}) => [slot, second]));
    for (let slot = 0; slot < SLOTS; slot++) if (!taken.has(slot)) return slot;
    return null;
  }
}

const PINCH_QUIET_MS = 150;
const HALF_GAP = 220;
const [LEAST, MOST] = [60 / HALF_GAP, 680 / HALF_GAP];

/** A trackpad pinch as two fingers above and below the centre (docs/specs/phone-controller.md 3.4). */
export class Pinch {
  readonly #out: TouchInput;
  #scale: number | null = null;
  #last = 0;

  constructor(out: TouchInput) {
    this.#out = out;
  }

  /** `factor`: how much larger the content gets with this event. */
  zoom(factor: number, now: number): void {
    if (this.#scale === null) {
      this.#scale = 1;
      this.#send(1);
    }
    this.#scale = clamp(this.#scale * factor, LEAST, MOST);
    this.#last = now;
    this.#send(2);
  }

  tick(now: number): void {
    if (this.#scale !== null && now >= this.#last + PINCH_QUIET_MS) this.lift();
  }

  lift(): void {
    if (this.#scale === null) return;
    this.#send(3);
    this.#scale = null;
  }

  #send(state: TouchState): void {
    const gap = Math.round(HALF_GAP * this.#scale!);
    this.#out.contact(0, SCREEN_WIDTH / 2, SCREEN_HEIGHT / 2 - gap, state);
    this.#out.contact(1, SCREEN_WIDTH / 2, SCREEN_HEIGHT / 2 + gap, state);
  }
}
