import {describe, expect, test, vi} from 'vitest';
import {FrameRows, type Rows} from './frame-rows';

const HEIGHT = 64;

/** The phone's side, step by step as system/compositor/display.rs does it. */
function phone() {
  const record = new Int32Array(new SharedArrayBuffer(32));
  const rows = new Uint8Array(HEIGHT);
  let paint = 0;
  function commit(y0: number, y1: number) {
    rows.fill(++paint, y0, y1);
    const seq = record[3];
    const behind = Atomics.load(record, 4) !== seq;
    record[1] = behind ? Math.min(y0, record[1]) : y0;
    record[2] = behind ? Math.max(y1, record[2]) : y1;
    record[0] = 0x54524944;
    Atomics.store(record, 3, seq + 1);
  }
  return {record, rows, commit};
}

function reader(record: Int32Array, rows: Uint8Array) {
  const frames = new FrameRows(record, HEIGHT);
  const seen = new Uint8Array(HEIGHT);
  const copy = (y0: number, y1: number) => seen.set(rows.subarray(y0, y1), y0);
  return {seen, take: (during?: () => void): Rows | null => frames.take((y0, y1) => (copy(y0, y1), during?.()))};
}

describe('FrameRows', () => {
  test('waits for the first commit, takes the whole frame once, then only what changed', () => {
    const {record, rows, commit} = phone();
    const {take} = reader(record, rows);
    expect(take()).toBeNull();
    expect(record[4]).toBe(0);
    commit(10, 20);
    expect(take()).toEqual([0, HEIGHT]);
    expect(take()).toBeNull();
    commit(30, 31);
    expect(take()).toEqual([30, 31]);
    expect(record[4]).toBe(record[3]);
  });

  test('takes everything that was committed since the last look', () => {
    const {record, rows, commit} = phone();
    const {take, seen} = reader(record, rows);
    commit(0, HEIGHT);
    take();
    commit(5, 6);
    commit(40, 50);
    commit(8, 9);
    expect(take()).toEqual([5, 50]);
    expect(seen).toEqual(rows);
  });

  test('looks again when a frame arrives during the copy, but not for ever', () => {
    const {record, rows, commit} = phone();
    const {take, seen} = reader(record, rows);
    commit(0, HEIGHT);
    take();
    commit(1, 2);
    const during = vi.fn(() => commit(60, 61));
    expect(take(during)).toEqual([1, 61]);
    expect(during).toHaveBeenCalledTimes(3);
    expect(take()).toEqual([60, 61]);
    expect(seen).toEqual(rows);
  });

  test('a counter that wraps is a change like any other', () => {
    const {record, rows, commit} = phone();
    record[3] = record[4] = 0x7fff_ffff;
    const {take} = reader(record, rows);
    commit(0, HEIGHT);
    take();
    expect(record[3]).toBe(-0x8000_0000);
    record[3] = record[4] = -1;
    take();
    commit(3, 4);
    expect(record[3]).toBe(0);
    expect(take()).toEqual([3, 4]);
  });

  test('rows that make no sense give the whole frame, and never rows outside it', () => {
    const {record, rows, commit} = phone();
    const {take} = reader(record, rows);
    commit(0, 1);
    take();
    commit(20, 20);
    expect(take()).toEqual([0, HEIGHT]);
    commit(60, HEIGHT);
    record[2] = 9999;
    expect(take()).toEqual([60, HEIGHT]);
  });

  test('ends up with the phone’s picture whatever the order of commits and looks', () => {
    let seed = 7;
    const random = (n: number) => (seed = (seed * 48271) % 2147483647) % n;
    const {record, rows, commit} = phone();
    const {take, seen} = reader(record, rows);
    const commitSomewhere = () => {
      const y0 = random(HEIGHT);
      commit(y0, y0 + 1 + random(HEIGHT - y0));
    };
    for (let step = 0; step < 2000; step++) {
      if (random(3)) commitSomewhere();
      else take(random(2) ? commitSomewhere : undefined);
    }
    take();
    expect(seen).toEqual(rows);
  });
});
