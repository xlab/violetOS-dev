import type {GuestRam} from './guest-ram';
import {AUDIO_CONTROL, AUDIO_GUEST, AUDIO_RING} from './layout';
import type {HostService} from './service';

/**
 * The ring between the host worker and the AudioWorklet: a few words, then stereo
 * s16 frames at SOUND_RATE. The writer never looks at the reader, so that the phone
 * is served the same whether a browser plays, is muted or has no sound yet; a reader
 * that falls behind skips ahead by itself.
 */
export const SOUND_RATE = 48_000;
export const SOUND_FRAMES = 16_384;
/** Frames written so far, modulo 2^32. */
export const SOUND_WRITTEN = 0;
export const SOUND_MUTED = 1;

export function createSoundRing(): SharedArrayBuffer {
  return new SharedArrayBuffer(HEADER_BYTES + SOUND_FRAMES * 4);
}

export function openSoundRing(ring: SharedArrayBuffer): {words: Int32Array; samples: Int16Array} {
  return {words: new Int32Array(ring, 0, HEADER_BYTES / 4), samples: new Int16Array(ring, HEADER_BYTES)};
}

const HEADER_BYTES = 16;

const HOST_MAGIC = 0x4855_4156; // 'VAUH'
const GUEST_MAGIC = 0x4455_4156; // 'VAUD'
const VERSION = 1;
const PHONE_FRAMES = 32_768;
/** How far ahead of the clock the phone writes: 30 ms. */
const LEAD = 1440;

const READY = 1;
const PLAYING = 2;
const SLEEPING = 8;

/** Indices of the 64-bit fields in both headers. */
const SESSION = 1;
const FRAME = 2;
const SESSION_TAKEN = 3;
const LAST_SOUND = 3;

/** Older sound than this is late, and dropped. */
const MAX_BURST = 8192;
const QUIET_MS = 250;

/**
 * Moves the phone's sound from guest memory to `ring`, which audio-out.ts plays
 * (docs/specs/host-services.md 6.1). The phone writes at the pace of its own clock and
 * only stops when its ring is full, so each pass takes all there is.
 */
export function createAudioFeed(ram: GuestRam, ring: SharedArrayBuffer): HostService {
  const start = ram.bytes.byteOffset;
  const host = new BigInt64Array(ram.bytes.buffer, start + ram.at(AUDIO_CONTROL), 4);
  const guest = new BigInt64Array(ram.bytes.buffer, start + ram.at(AUDIO_GUEST), 4);
  const source = new Int16Array(ram.bytes.buffer, start + ram.at(AUDIO_RING), PHONE_FRAMES * 2);
  const {words, samples} = openSoundRing(ring);
  let session = 0n;
  let read = 0;
  let soundAt = -Infinity;
  let asleep = true;

  const setFlags = (flags: number) => ram.store32(AUDIO_CONTROL + 0x20, flags);

  /** While asleep the phone leaves silence out, and this service has nothing to do. */
  function setAsleep(next: boolean) {
    if (next === asleep) return;
    asleep = next;
    setFlags(READY | (asleep ? SLEEPING : PLAYING));
  }

  function copy(from: number, to: number) {
    let written = words[SOUND_WRITTEN];
    while (from < to) {
      const [at, into] = [from % PHONE_FRAMES, written & (SOUND_FRAMES - 1)];
      const count = Math.min(to - from, PHONE_FRAMES - at, SOUND_FRAMES - into);
      samples.set(source.subarray(at * 2, (at + count) * 2), into * 2);
      from += count;
      written = (written + count) | 0;
    }
    Atomics.store(words, SOUND_WRITTEN, written);
  }

  ram.store32(AUDIO_CONTROL + 4, VERSION);
  Atomics.store(host, SESSION, BigInt(Date.now()));
  Atomics.store(host, FRAME, 0n);
  Atomics.store(host, SESSION_TAKEN, 0n);
  ram.store32(AUDIO_CONTROL + 0x24, 0x8000); // full volume
  setFlags(READY | SLEEPING);
  ram.store32(AUDIO_CONTROL, HOST_MAGIC);

  return {
    pass(now) {
      if (ram.load32(AUDIO_GUEST) !== GUEST_MAGIC || ram.load32(AUDIO_GUEST + 4) !== VERSION) return false;
      const current = Atomics.load(guest, SESSION);
      // The phone writes the last sound's position before the end's.
      const written = Number(Atomics.load(guest, FRAME));
      const lastSound = Number(Atomics.load(guest, LAST_SOUND));
      if (current !== session || written < read) read = 0;
      if (lastSound > read) {
        soundAt = now;
        setAsleep(false);
      }
      const moved = written !== read && !asleep;
      if (moved) copy(written - read > MAX_BURST ? written - LEAD : read, written);
      read = written;
      Atomics.store(host, FRAME, BigInt(read));
      if (current !== session) {
        session = current;
        Atomics.store(host, SESSION_TAKEN, current);
      }
      if (now - soundAt > QUIET_MS) setAsleep(true);
      return moved;
    },
    close() {
      setFlags(0);
    },
  };
}
