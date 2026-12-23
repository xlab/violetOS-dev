import type {Point} from './geometry';
import type {Grip} from './slide';

/** The strip along the right edge of the display, in CSS pixels. The phone's keys come to 8 px from the side. */
export const EDGE = 14;

/** The drawer has the finger after this many pixels to the left... */
const REACH = 10;
/** ...if it went this much further across than up or down. */
const FLATTER = 1.5;
/** No swipe by then: somebody holds a key down. */
const PATIENCE_MS = 120;
/** A longer frame counts as this much of it: a page that is busy sees the moves late as well. */
const FRAME_MS = 20;
/** A move in the instant of the touch would read as a flick of enormous speed. */
const SETTLE_MS = 8;
/** What the phone takes as a tap for sure. */
const TAP_MS = 50;

/** Where a finger goes that is the phone's: points of the page. */
export interface PhoneFingers {
  press(pointer: number, at: Point): void;
  move(pointer: number, at: Point): void;
  lift(pointer: number): void;
}

/**
 * Whose a finger is that starts at the right edge: the drawer's or the phone's.
 * It is held back until that is clear. The phone never hears of the drawer's
 * finger, and gets its own as it was: pressed where it began, then the rest.
 */
export class EdgeSwipe {
  readonly #phone: PhoneFingers;
  #finger: {
    pointer: number;
    from: Point;
    at: Point;
    /** While it is held: for how long, as counted at `since`. */
    waited: number;
    /** After that: when the phone got it. */
    since: number;
    state: 'held' | 'pressed' | 'lifted';
    grip: Grip;
    pulls: boolean;
  } | null = null;

  constructor(phone: PhoneFingers) {
    this.#phone = phone;
  }

  hold(pointer: number, at: Point, now: number, grip: Grip): void {
    this.release();
    this.#finger = {pointer, from: at, at, waited: 0, since: now, state: 'held', grip, pulls: false};
  }

  /** True as long as the phone's fingers must not hear of it. */
  move(pointer: number, at: Point, now: number): boolean {
    const finger = this.#finger;
    if (finger?.pointer !== pointer) return false;
    finger.at = at;
    if (finger.pulls) finger.grip.pull(at[0], now);
    else if (finger.state === 'held') {
      const [dx, dy] = [at[0] - finger.from[0], at[1] - finger.from[1]];
      if (Math.hypot(dx, dy) < REACH) return true;
      if (-dx < Math.abs(dy) * FLATTER) this.#press(now);
      else if (-dx >= REACH) {
        finger.pulls = true;
        finger.grip.grab(finger.from[0]);
        finger.grip.pull(at[0], now);
      }
    }
    return true;
  }

  lift(pointer: number, at: Point, now: number): boolean {
    if (!this.move(pointer, at, now)) return false;
    const finger = this.#finger!;
    if (finger.pulls) {
      finger.grip.letGo(now);
      this.#finger = null;
      return true;
    }
    if (finger.state === 'held') this.#press(now);
    finger.state = 'lifted';
    return true;
  }

  /** Once per animation frame. */
  tick(now: number): void {
    const finger = this.#finger;
    if (!finger || finger.pulls) return;
    if (finger.state === 'held') {
      finger.waited += Math.min(now - finger.since, FRAME_MS);
      finger.since = now;
      if (finger.waited >= PATIENCE_MS) this.#press(now);
      return;
    }
    const tapped = finger.state === 'lifted' && Math.hypot(finger.at[0] - finger.from[0], finger.at[1] - finger.from[1]) < REACH;
    if (now >= finger.since + (tapped ? TAP_MS : SETTLE_MS)) this.release();
  }

  /** Another finger, so this one was no swipe. False: the drawer has it, and nobody else gets one meanwhile. */
  release(): boolean {
    const finger = this.#finger;
    if (!finger) return true;
    if (finger.pulls) return false;
    if (finger.state === 'held') this.#press(finger.since);
    this.#phone.move(finger.pointer, finger.at);
    if (finger.state === 'lifted') this.#phone.lift(finger.pointer);
    this.#finger = null;
    return true;
  }

  /** The browser took the finger. True: it had lifted already, and its tap is still on the way. */
  drop(pointer: number): boolean {
    if (this.#finger?.pointer !== pointer) return false;
    if (this.#finger.state === 'lifted') return true;
    this.forget();
    return false;
  }

  forget(): void {
    const finger = this.#finger;
    this.#finger = null;
    if (finger?.pulls) finger.grip.letGo(Infinity);
  }

  #press(now: number): void {
    const finger = this.#finger!;
    finger.state = 'pressed';
    finger.since = now;
    this.#phone.press(finger.pointer, finger.from);
  }
}
