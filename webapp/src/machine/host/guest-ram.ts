import type {GuestMemory} from '../types';

/**
 * Guest RAM by guest-physical address, while guest cores run in other threads.
 *
 * load32/store32 are sequentially consistent: read a counter with load32 before
 * the data it announces, and write data before the store32 that announces it.
 * Bytes come out as private copies, because TextDecoder and others refuse views
 * of a SharedArrayBuffer.
 */
export class GuestRam {
  readonly bytes: Uint8Array;
  readonly #words: Int32Array;
  readonly #halves: Uint16Array;
  readonly #base: number;

  constructor({buffer, offset, base, size}: GuestMemory) {
    this.bytes = new Uint8Array(buffer, offset, size);
    this.#words = new Int32Array(buffer, offset, size >> 2);
    this.#halves = new Uint16Array(buffer, offset, size >> 1);
    this.#base = base;
  }

  /** Index into `bytes`. */
  at(addr: number): number {
    return addr - this.#base;
  }

  load32(addr: number): number {
    return Atomics.load(this.#words, this.at(addr) >>> 2) >>> 0;
  }

  store32(addr: number, value: number): void {
    Atomics.store(this.#words, this.at(addr) >>> 2, value | 0);
  }

  or32(addr: number, bits: number): number {
    return Atomics.or(this.#words, this.at(addr) >>> 2, bits) >>> 0;
  }

  load16(addr: number): number {
    return this.#halves[this.at(addr) >>> 1];
  }

  store16(addr: number, value: number): void {
    this.#halves[this.at(addr) >>> 1] = value;
  }

  /** Low word first; the guest must not depend on both halves changing at once. */
  store64(addr: number, value: bigint): void {
    this.store32(addr, Number(value & 0xffff_ffffn));
    this.store32(addr + 4, Number((value >> 32n) & 0xffff_ffffn));
  }

  read(addr: number, length: number): Uint8Array<ArrayBuffer> {
    const out = new Uint8Array(length);
    out.set(this.bytes.subarray(this.at(addr), this.at(addr) + length));
    return out;
  }

  write(addr: number, data: Uint8Array): void {
    this.bytes.set(data, this.at(addr));
  }

  fill(addr: number, length: number, value = 0): void {
    this.bytes.fill(value, this.at(addr), this.at(addr) + length);
  }
}
