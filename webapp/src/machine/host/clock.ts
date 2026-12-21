import {crc32} from './crc32';
import type {GuestRam} from './guest-ram';
import {CLOCK, RSM1} from './layout';

const APPLIED = CLOCK + 0x34;

/**
 * Hands the phone the time and fresh random bytes (docs/specs/phone-controller.md 8). The
 * phone boots with the time its image was built and takes a block whose generation is new.
 * Returns the generation: clockTaken() says when the phone used it.
 */
export function setClock(ram: GuestRam, unixMs: number): number {
  const last = Math.max(ram.load32(CLOCK + 4), ram.load32(APPLIED));
  const generation = (last + 1) >>> 0 || 1;
  const block = new Uint8Array(48);
  const view = new DataView(block.buffer);
  view.setUint32(0, RSM1, true);
  view.setUint32(4, generation, true);
  view.setBigUint64(8, BigInt(Math.trunc(unixMs)) * 1_000_000n, true);
  crypto.getRandomValues(block.subarray(16));
  ram.write(CLOCK + 8, block.subarray(8));
  ram.store32(CLOCK + 48, crc32(block));
  ram.store32(CLOCK, RSM1);
  ram.store32(CLOCK + 4, generation);
  return generation;
}

export function clockTaken(ram: GuestRam, generation: number): boolean {
  return ram.load32(APPLIED) === generation;
}
