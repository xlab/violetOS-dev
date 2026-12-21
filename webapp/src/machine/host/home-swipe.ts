import type {TouchState} from '../types';

type Contact = (slot: number, x: number, y: number, state: TouchState) => void;

type Steps = readonly (readonly [afterMs: number, y: number, state: TouchState])[];

const X = 359;
/** Goes Home. Up from the bottom strip at once: a finger that rests 120 ms belongs to the app. */
export const TO_HOME: Steps = [
  [0, 1586, 1],
  [100, 1520, 2],
  [35, 1450, 2],
  [35, 1350, 2],
  [35, 1200, 2],
  [35, 1000, 2],
  [35, 840, 2],
  [35, 840, 3],
];
/** Closes Home's Search. Home itself scrolls with it, and back: it does not see a return to
 *  the very pixel the finger came from. */
export const CLOSE_SEARCH: Steps = [
  [0, 1590, 1],
  [40, 1564, 2],
  [60, 1591, 2],
  [120, 1591, 3],
];

/** What only a finger can do. */
export class HomeSwipe {
  readonly #contact: Contact;
  #steps: Steps = [];
  #next = 0;
  #last = 0;
  #done: () => void = () => {};

  constructor(contact: Contact) {
    this.#contact = contact;
  }

  get active(): boolean {
    return this.#next < this.#steps.length;
  }

  start(steps: Steps): Promise<void> {
    this.#steps = steps;
    this.#next = 0;
    return new Promise(resolve => (this.#done = resolve));
  }

  pass(now: number): void {
    if (!this.active) return;
    const [afterMs, y, state] = this.#steps[this.#next];
    if (now - this.#last < afterMs) return;
    this.#contact(0, X, y, state);
    this.#last = now;
    this.#next++;
    if (!this.active) this.#done();
  }
}
