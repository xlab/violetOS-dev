import type {GuestRam} from './guest-ram';
import {MIC_RING, MIC_WANTED, MIC_WRITTEN} from './layout';
import type {HostService} from './service';

/**
 * The ring between the page's microphone and the host worker: a few words, then mono
 * s16 samples at VOICE_RATE, the phone's own. The writer never looks at the reader.
 */
export const VOICE_RATE = 16_000;
export const VOICE_SAMPLES = 32_768;
/** Samples written so far, modulo 2^32. */
export const VOICE_WRITTEN = 0;

export function createVoiceRing(): SharedArrayBuffer {
  return new SharedArrayBuffer(HEADER_BYTES + VOICE_SAMPLES * 2);
}

export function openVoiceRing(ring: SharedArrayBuffer): {words: Int32Array; samples: Int16Array} {
  return {words: new Int32Array(ring, 0, HEADER_BYTES / 4), samples: new Int16Array(ring, HEADER_BYTES)};
}

const HEADER_BYTES = 16;

const PHONE_SAMPLES = 4096;
/** The phone does not say how far it has read, and skips when a whole ring waits for it.
 *  It looks every millisecond, so half a ring at once is safe... */
const BURST = PHONE_SAMPLES / 2;
/** ...and what a pause of this thread left over follows at four times the pace of the voice. */
const PER_MS = 4 * (VOICE_RATE / 1000);
/** This thread was away for so long that the writer may overtake it. */
const TOO_MANY = VOICE_SAMPLES - BURST;

/**
 * Moves the computer's microphone from `ring`, which microphone.ts fills, to the phone
 * (docs/specs/host-services.md 6.3). `onWanted` says when an app on the phone starts and
 * stops to listen. The phone takes what comes at the pace it comes, so no clocks can drift.
 */
export function createMicFeed(ram: GuestRam, ring: SharedArrayBuffer, onWanted: (wanted: boolean) => void): HostService {
  const target = new Int16Array(ram.bytes.buffer, ram.bytes.byteOffset + ram.at(MIC_RING), PHONE_SAMPLES);
  const {words, samples} = openVoiceRing(ring);
  let wanted = false;
  let read = 0;
  let allowed = 0;
  let passedAt = 0;

  function copy(count: number) {
    let total = ram.load32(MIC_WRITTEN);
    for (let left = count; left > 0; ) {
      const [at, into] = [read & (VOICE_SAMPLES - 1), total % PHONE_SAMPLES];
      const size = Math.min(left, VOICE_SAMPLES - at, PHONE_SAMPLES - into);
      target.set(samples.subarray(at, at + size), into);
      read = (read + size) | 0;
      total = (total + size) >>> 0;
      left -= size;
    }
    ram.store32(MIC_WRITTEN, total);
  }

  return {
    pass(now) {
      const wants = (ram.load32(MIC_WANTED) & 1) === 1;
      const written = Atomics.load(words, VOICE_WRITTEN);
      if (wants !== wanted) {
        wanted = wants;
        read = written; // what is left of the last time is old
        onWanted(wanted);
      }
      allowed = Math.min(BURST, allowed + (now - passedAt) * PER_MS);
      passedAt = now;
      if (!wanted) return false;
      if (((written - read) | 0) > TOO_MANY) read = (written - VOICE_SAMPLES / 2) | 0;
      const count = Math.min((written - read) | 0, Math.floor(allowed));
      if (count <= 0) return false;
      allowed -= count;
      copy(count);
      return true;
    },
    close() {},
  };
}
