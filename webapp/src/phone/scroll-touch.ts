import {SCREEN_HEIGHT, SCREEN_WIDTH, type TouchState} from '../machine/types';
import {clamp, type Point} from './geometry';

/** The finger touches after this many guest pixels: more than the phone's tap slop (28). */
const THRESHOLD = 30;
/** Longer than the 80 ms after which the phone takes a finger as stopped: a wheel never flings. */
const QUIET_MS = 150;
/** How long a scroll below the threshold waits for more. */
const PATIENCE_MS = 1000;
/** A move in the instant of the touch would read as a flick of enormous speed. */
const SETTLE_MS = 8;
/** The finger goes down at least this far from the edge it moves to. */
const ROOM = 120;
/** Rising from below this line, a finger would go Home. */
const HOME_LINE = SCREEN_HEIGHT - 112 - 56;

const LINE = 16;
const NOTCH = 48;

/** One axis of a WheelEvent as guest pixels. `scale`: guest pixels per CSS pixel. */
export function wheelPixels(delta: number, mode: number, page: number, scale: number): number {
  if (!delta || mode === WheelEvent.DOM_DELTA_PIXEL) return delta * scale;
  const lines = mode === WheelEvent.DOM_DELTA_LINE ? LINE : page;
  return Math.sign(delta) * Math.max(Math.abs(delta) * lines * scale, NOTCH);
}

/**
 * Turns the scroll wheel into one finger (from the Mac app's ScrollTouch.swift).
 * The finger goes down at the pointer, follows the scroll, takes hold again when
 * it runs into the edge of the screen, and lifts when the wheel is quiet.
 */
export class ScrollTouch {
  readonly #send: (state: TouchState, x: number, y: number) => void;
  #state: 'idle' | 'pending' | 'down' = 'idle';
  #pointer: Point = [0, 0];
  #grip: Point = [0, 0];
  /** Since the finger went down; it can point past the edge, where the finger cannot go. */
  #travel: Point = [0, 0];
  #sent: Point = [0, 0];
  #downAt = 0;
  #lastWheel = 0;

  constructor(send: (state: TouchState, x: number, y: number) => void) {
    this.#send = send;
  }

  /** dx, dy: how far the content should move, in guest pixels. */
  wheel(at: Point, dx: number, dy: number, now: number): void {
    this.#endWhenQuiet(now);
    if (this.#state === 'idle') {
      this.#state = 'pending';
      this.#travel = [0, 0];
    }
    if (this.#state === 'pending') this.#pointer = at;
    this.#lastWheel = now;
    this.#advance(dx, dy, now);
  }

  /** Sends a move that waited, and ends a scroll that has gone quiet. */
  tick(now: number): void {
    this.#follow(now >= this.#downAt + SETTLE_MS);
    this.#endWhenQuiet(now);
  }

  /** A finger that went down moves before it lifts, so a scroll is never a tap. */
  lift(): void {
    this.#follow(true);
    if (this.#state === 'down') this.#send(3, ...this.#sent);
    this.#state = 'idle';
  }

  #endWhenQuiet(now: number): void {
    const wait = this.#state === 'down' ? QUIET_MS : PATIENCE_MS;
    if (this.#state !== 'idle' && now >= this.#lastWheel + wait) this.lift();
  }

  #target(): Point {
    return [
      clamp(this.#grip[0] + this.#travel[0], 0, SCREEN_WIDTH - 1),
      clamp(this.#grip[1] + this.#travel[1], 0, SCREEN_HEIGHT - 1),
    ];
  }

  #past(): Point {
    const [x, y] = this.#target();
    return [this.#grip[0] + this.#travel[0] - x, this.#grip[1] + this.#travel[1] - y];
  }

  #advance(dx: number, dy: number, now: number): void {
    let [tx, ty] = this.#travel;
    if (this.#state === 'down') {
      // Turning round at the edge moves the finger at once.
      const [px, py] = this.#past();
      if (px * dx < 0) tx -= px;
      if (py * dy < 0) ty -= py;
    }
    this.#travel = [tx + dx, ty + dy];
    if (this.#state === 'pending') {
      if (beyond(this.#travel)) this.#takeHold(now);
      return;
    }
    const past = this.#past();
    if (!beyond(past)) return this.#follow(now >= this.#downAt + SETTLE_MS);
    this.#follow(true);
    this.#send(3, ...this.#sent);
    this.#travel = past;
    this.#takeHold(now);
  }

  #takeHold(now: number): void {
    const [tx, ty] = this.#travel;
    let [x, y] = this.#pointer;
    if (tx > THRESHOLD) x = Math.min(x, SCREEN_WIDTH - 1 - ROOM);
    if (tx < -THRESHOLD) x = Math.max(x, ROOM);
    if (ty > THRESHOLD) y = Math.min(y, SCREEN_HEIGHT - 1 - ROOM);
    if (ty < -THRESHOLD) y = clamp(y, ROOM, HOME_LINE - 1);
    this.#grip = this.#sent = [x, y];
    this.#state = 'down';
    this.#downAt = now;
    this.#send(1, x, y);
  }

  #follow(allowed: boolean): void {
    if (this.#state !== 'down' || !allowed) return;
    const [x, y] = this.#target().map(Math.round);
    if (x === this.#sent[0] && y === this.#sent[1]) return;
    this.#sent = [x, y];
    this.#send(2, x, y);
  }
}

const beyond = ([x, y]: Point) => Math.abs(x) > THRESHOLD || Math.abs(y) > THRESHOLD;
