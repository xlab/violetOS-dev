import type {TouchState} from '../types';

type Contact = (slot: number, x: number, y: number, state: TouchState) => void;

const X = 359;
/** Up from the bottom strip at once: a finger that rests 120 ms belongs to the app. */
const STEPS: readonly [afterMs: number, y: number, state: TouchState][] = [
  [0, 1586, 1],
  [100, 1520, 2],
  [35, 1450, 2],
  [35, 1350, 2],
  [35, 1200, 2],
  [35, 1000, 2],
  [35, 840, 2],
  [35, 840, 3],
];

/** Goes Home with a finger, for the time before the phone takes commands. */
export class HomeSwipe {
  readonly #contact: Contact;
  #next = STEPS.length;
  #last = 0;
  #done: () => void = () => {};

  constructor(contact: Contact) {
    this.#contact = contact;
  }

  get active(): boolean {
    return this.#next < STEPS.length;
  }

  start(): Promise<void> {
    this.#next = 0;
    return new Promise(resolve => (this.#done = resolve));
  }

  pass(now: number): void {
    if (!this.active) return;
    const [afterMs, y, state] = STEPS[this.#next];
    if (now - this.#last < afterMs) return;
    this.#contact(0, X, y, state);
    this.#last = now;
    this.#next++;
    if (!this.active) this.#done();
  }
}
