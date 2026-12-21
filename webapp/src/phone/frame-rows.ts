/** Rows [y0, y1). */
export type Rows = readonly [y0: number, y1: number];

const COMMITTED = 0x5452_4944; // 'DIRT', once the phone committed its first frame
const WORD = {magic: 0, y0: 1, y1: 2, seq: 3, seen: 4} as const;

/**
 * Finds the rows of the screen that changed, from the record the phone keeps
 * after its pixels (docs/specs/phone-controller.md 2.2, 2.3).
 *
 * The phone adds a new change to the rows already in the record until `seen`
 * equals its counter, so `seen` is stored only after the rows were read.
 */
export class FrameRows {
  readonly #record: Int32Array;
  readonly #height: number;
  #taken: number | null = null;

  constructor(record: Int32Array, height: number) {
    this.#record = record;
    this.#height = height;
  }

  /** Calls `copy` for the changed rows and returns them, or null when nothing changed. */
  take(copy: (y0: number, y1: number) => void): Rows | null {
    const record = this.#record;
    if (Atomics.load(record, WORD.magic) !== COMMITTED) return null;
    let all: Rows | null = null;
    // Again when a frame arrived during the copy, but the phone may never pause.
    for (let round = 0; round < 3; round++) {
      const seq = Atomics.load(record, WORD.seq);
      if (seq === this.#taken) break;
      let y0 = Math.min(Atomics.load(record, WORD.y0) >>> 0, this.#height);
      let y1 = Math.min(Atomics.load(record, WORD.y1) >>> 0, this.#height);
      if (this.#taken === null || y0 >= y1) [y0, y1] = [0, this.#height];
      Atomics.store(record, WORD.seen, seq);
      this.#taken = seq;
      copy(y0, y1);
      all = union(all, [y0, y1]);
    }
    return all;
  }
}

export function union(a: Rows | null, b: Rows): Rows {
  return a ? [Math.min(a[0], b[0]), Math.max(a[1], b[1])] : b;
}
