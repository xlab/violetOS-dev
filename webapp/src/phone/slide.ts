import {clamp} from './geometry';

/** What a finger does with the drawer. `x`: where it is on the page. */
export interface Grip {
  grab(x: number): void;
  pull(x: number, now: number): void;
  /** `now` far from the last pull: the finger had stopped. */
  letGo(now: number): void;
}

/** Pixels per millisecond: from here on the direction decides. */
const FLICK = 0.3;
const MEMORY_MS = 80;

/** The drawer under a finger: how far out it is, 0 to 1, and which way it goes from there. */
export class Slide {
  readonly #from: number;
  readonly #width: number;
  #out: number;
  #trail: {x: number; at: number}[] = [];

  constructor(x: number, out: number, width: number) {
    this.#from = x + out * width;
    this.#out = out;
    this.#width = width;
  }

  move(x: number, now: number): number {
    this.#trail = [...this.#trail.filter(({at}) => now - at <= MEMORY_MS), {x, at: now}];
    return (this.#out = clamp((this.#from - x) / this.#width, 0, 1));
  }

  /** A quick finger decides by its direction, any other by where it stopped. */
  opens(now: number): boolean {
    const [first, last] = [this.#trail[0], this.#trail.at(-1)];
    const speed = first && last && last.at > first.at && now - last.at <= MEMORY_MS ? (first.x - last.x) / (last.at - first.at) : 0;
    return Math.abs(speed) >= FLICK ? speed > 0 : this.#out >= 0.5;
  }
}
