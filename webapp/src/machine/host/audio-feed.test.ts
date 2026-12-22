// @vitest-environment node
import {beforeEach, describe, expect, it, vi} from 'vitest';
import {createAudioFeed, createSoundRing, openSoundRing, SOUND_FRAMES, SOUND_MUTED, SOUND_WRITTEN} from './audio-feed';
import type {GuestRam} from './guest-ram';
import {AUDIO_CONTROL, AUDIO_GUEST, AUDIO_RING} from './layout';
import {testRam} from './phone-sockets.testing';
import type {HostService} from './service';

const LEAD = 1440;
const RING = 32768;

/** The phone's Audio service: targets/qemu/vaud.rs, writable() and write_frames(). */
class PhoneSound {
  written = 0;
  paced = 0;
  lastSound = 0;
  readonly #ram: GuestRam;
  readonly #session: bigint;

  constructor(ram: GuestRam, session = 77n) {
    this.#ram = ram;
    this.#session = session;
    ram.store32(AUDIO_GUEST, 0);
    ram.store32(AUDIO_GUEST + 4, 1);
    ram.store64(AUDIO_GUEST + 8, session);
    ram.store64(AUDIO_GUEST + 0x10, 0n);
    ram.store64(AUDIO_GUEST + 0x18, 0n);
    ram.store32(AUDIO_GUEST, 0x44554156);
  }

  #host() {
    const word = (at: number) => this.#ram.load32(AUDIO_CONTROL + at);
    const wide = (at: number) => (BigInt(word(at + 4)) << 32n) | BigInt(word(at));
    const known = word(0) === 0x48554156 && word(4) === 1;
    const flags = known ? word(0x20) : 0;
    return {ready: (flags & 1) !== 0, asleep: (flags & 8) !== 0, read: Number(wide(0x10)), ours: wide(0x18) === this.#session};
  }

  /** Frames due `ms` after the sound began. */
  writable(ms: number): number {
    const host = this.#host();
    const due = ms * 48 + LEAD;
    this.paced = Math.max(this.paced, due - LEAD);
    let room = Math.min(due - this.paced, 4096);
    if (host.ready && !host.asleep && host.ours) room = Math.min(room, RING - (this.written - host.read));
    return room;
  }

  write(frames: number[]): void {
    this.paced += frames.length;
    const host = this.#host();
    const loud = frames.findLastIndex(sample => sample !== 0);
    if (loud < 0 && host.ready && host.asleep && this.written === host.read) return;
    const room = host.ready && host.ours ? RING - Math.min(RING, this.written - host.read) : frames.length;
    const taken = frames.slice(0, room);
    taken.forEach((sample, i) => {
      const frame = Int16Array.of(sample, -sample);
      this.#ram.write(AUDIO_RING + ((this.written + i) % RING) * 4, new Uint8Array(frame.buffer));
    });
    if (loud >= 0 && loud < taken.length) {
      this.lastSound = this.written + loud + 1;
      this.#ram.store64(AUDIO_GUEST + 0x18, BigInt(this.lastSound));
    }
    this.written += taken.length;
    this.#ram.store64(AUDIO_GUEST + 0x10, BigInt(this.written));
  }
}

let ram: GuestRam;
let ring: SharedArrayBuffer;
let feed: HostService;

beforeEach(() => {
  ram = testRam();
  ring = createSoundRing();
  feed = createAudioFeed(ram, ring);
});

const flags = () => ram.load32(AUDIO_CONTROL + 0x20);
const readFrame = () => ram.load32(AUDIO_CONTROL + 0x10);
const passed = () => Atomics.load(openSoundRing(ring).words, SOUND_WRITTEN);
/** Left samples of the ring's frames from..to. */
const heard = (from: number, to: number) => {
  const {samples} = openSoundRing(ring);
  const at = (i: number) => ((from + i) & (SOUND_FRAMES - 1)) * 2;
  const left = Array.from({length: to - from}, (_, i) => samples[at(i)]);
  expect(left.every((sample, i) => samples[at(i) + 1] + sample === 0)).toBe(true);
  return left;
};
const ramp = (length: number, from = 0) => Array.from({length}, (_, i) => ((from + i) % 30_000) + 1);

describe('audio feed', () => {
  it('is ready before the phone is', () => {
    expect(ram.load32(AUDIO_CONTROL)).toBe(0x48554156);
    expect(flags()).toBe(1 | 8);
    expect(feed.pass(0)).toBe(false);
  });

  it('passes on every frame in order while nobody plays, and never holds the phone up', () => {
    const phone = new PhoneSound(ram);
    let checked = 0;
    for (let ms = 0; ms < 3000; ms += 5) {
      const due = phone.writable(ms);
      expect(due).toBe(ms ? 240 : LEAD);
      phone.write(ramp(due, phone.written));
      expect(feed.pass(ms)).toBe(true);
      expect(readFrame()).toBe(phone.written);
      expect(passed()).toBe(phone.written);
      expect(heard(checked, phone.written)).toEqual(ramp(phone.written - checked, checked));
      checked = phone.written;
    }
    expect(checked).toBeGreaterThan(4 * RING);
  });

  it('keeps short silences, sleeps after a long one and wakes with the first frame of the next sound', () => {
    const phone = new PhoneSound(ram);
    const say = (ms: number, sample: number) => {
      phone.write(Array(phone.writable(ms)).fill(sample));
      return feed.pass(ms);
    };
    say(0, 5);
    for (let ms = 5; ms <= 200; ms += 5) expect(say(ms, 0)).toBe(true);
    expect(passed()).toBe(phone.paced);
    for (let ms = 205; ms <= 400; ms += 5) say(ms, 0);
    expect(flags()).toBe(1 | 8);
    const before = passed();
    expect(before).toBeLessThan(phone.paced);
    expect(say(405, 0)).toBe(false);
    expect(readFrame()).toBe(phone.written);

    expect(say(410, 9)).toBe(true);
    expect(flags()).toBe(1 | 2);
    expect(heard(before, passed())).toEqual(Array(240).fill(9));
  });

  it('drops what is late after a pause of this thread', () => {
    const phone = new PhoneSound(ram);
    phone.write(ramp(100));
    feed.pass(0);
    for (let ms = 0; ms < 700; ms += 5) phone.write(ramp(phone.writable(ms), phone.written));
    expect(phone.written).toBe(100 + RING);
    feed.pass(700);
    expect(passed()).toBe(100 + LEAD);
    expect(heard(100, 100 + LEAD)).toEqual(ramp(LEAD, phone.written - LEAD));
    expect(phone.writable(701)).toBeGreaterThan(0);
  });

  it('follows a phone that started again, and lets go of it when closed', () => {
    let phone = new PhoneSound(ram);
    phone.write(ramp(5000));
    feed.pass(0);
    phone = new PhoneSound(ram, 78n);
    feed.pass(10);
    expect(readFrame()).toBe(0);
    phone.write(ramp(300));
    feed.pass(20);
    expect(heard(5000, 5300)).toEqual(ramp(300));
    feed.close();
    for (let ms = 0; ms < 2000; ms += 5) phone.write(ramp(phone.writable(ms)));
    expect(phone.writable(2000)).toBe(240);
  });
});

describe('sound player', async () => {
  vi.stubGlobal('AudioWorkletProcessor', class {});
  vi.stubGlobal('registerProcessor', () => {});
  const {SoundPlayer} = await import('../audio-worklet');

  const QUANTUM = 128;
  const TARGET = 2048;

  /** Writes frames as the feed does, counting on from a position near the wrap of 2^32. */
  function setUp(rate = 48_000) {
    const sound = createSoundRing();
    const {words, samples} = openSoundRing(sound);
    words[SOUND_WRITTEN] = -5000;
    const player = new SoundPlayer(sound, rate);
    let count = 0;
    return {
      words,
      write(frames: number, wave: (n: number) => number) {
        for (let i = 0; i < frames; i++, count++) {
          const at = ((words[SOUND_WRITTEN] + i) & (SOUND_FRAMES - 1)) * 2;
          samples[at] = Math.round(wave(count) * 32767);
          samples[at + 1] = -samples[at];
        }
        words[SOUND_WRITTEN] += frames;
      },
      render(quanta = 1) {
        const out: number[] = [];
        for (let i = 0; i < quanta; i++) {
          const [left, right] = [new Float32Array(QUANTUM), new Float32Array(QUANTUM)];
          player.render(left, right);
          expect(left.every((value, k) => value + right[k] === 0)).toBe(true);
          out.push(...left);
        }
        return out;
      },
    };
  }
  const steady = () => 0.5;
  const loudest = (out: number[]) => out.reduce((most, value) => Math.max(most, Math.abs(value)), 0);
  const steepest = (out: number[]) => loudest(out.slice(1).map((value, i) => value - out[i]));

  it('waits for the target, then plays every frame once and in order', () => {
    const {write, render} = setUp();
    const saw = (n: number) => (n % 1000) / 2000;
    write(TARGET - 1, saw);
    expect(loudest(render())).toBe(0);
    write(1, saw);
    const out = render(10);
    for (let i = 128; i < out.length; i++) expect(out[i]).toBeCloseTo(saw(i), 3);
  });

  it('plays a click that is shorter than the target', () => {
    const {write, render} = setUp();
    render(50);
    write(900, steady);
    const out = render(40);
    expect(out.filter(value => value === 0.5).length).toBeGreaterThan(500);
    expect(steepest(out)).toBeLessThan(0.005);
  });

  it('waits for the target again before the next sound, however long the pause was', () => {
    const {write, render} = setUp();
    // One frame is left over: the reader needs two for each sample.
    write(900, steady);
    render(500);
    write(200, steady);
    expect(loudest(render(5))).toBe(0);
  });

  it('fades at a gap, waits longer after it, and goes on without a click', () => {
    const {write, render} = setUp();
    write(TARGET, steady);
    const out = render(20);
    expect(out.at(-1)).toBe(0);
    write(TARGET, steady);
    out.push(...render(2));
    expect(out.at(-1)).toBe(0);
    write(TARGET / 2, steady);
    out.push(...render(5));
    expect(out.at(-1)).toBeCloseTo(0.5, 3);
    expect(steepest(out)).toBeLessThan(0.005);
  });

  it('takes the sound while muted without playing it', () => {
    const {words, write, render} = setUp();
    write(TARGET + 1000, steady);
    const out = render(4);
    words[SOUND_MUTED] = 1;
    for (let i = 0; i < 100; i++) {
      write(QUANTUM, steady);
      out.push(...render());
    }
    expect(out.at(-1)).toBe(0);
    words[SOUND_MUTED] = 0;
    write(QUANTUM, steady);
    out.push(...render(2));
    // On at once: nothing had piled up and nothing ran dry.
    expect(out.at(-1)).toBeCloseTo(0.5, 3);
    expect(steepest(out)).toBeLessThan(0.005);
  });

  it('skips to now after it was away', () => {
    const {write, render} = setUp();
    write(TARGET, steady);
    render(4);
    const from = TARGET + 200_000;
    write(200_000, steady);
    const late = render(2);
    expect(steepest(late)).toBeLessThan(0.005);
    write(QUANTUM, n => (n - from) / 1000);
    // The target is ahead: the marked frames come after it.
    const out = render(17);
    const mark = out.findIndex((value, i) => i > 200 && value < 0.4);
    expect(mark).toBeGreaterThan(TARGET - 3 * QUANTUM);
    expect(mark).toBeLessThan(TARGET + QUANTUM);
  });

  it('keeps the pitch at another rate of the output', () => {
    const {write, render} = setUp(44_100);
    const tone = (n: number) => Math.sin((2 * Math.PI * 1000 * n) / 48_000) / 2;
    write(TARGET, tone);
    const out: number[] = [];
    let owed = 0;
    for (let i = 0; i < 1000; i++) {
      out.push(...render());
      owed += (QUANTUM * 48_000) / 44_100;
      write(Math.floor(owed), tone);
      owed %= 1;
    }
    const tail = out.slice(1000);
    const rises = tail.filter((value, i) => i > 0 && tail[i - 1] < 0 && value >= 0).length;
    expect(rises / (tail.length / 44_100)).toBeCloseTo(1000, -1);
    expect(steepest(tail)).toBeLessThan(0.075);
  });

  it.each([1.002, 0.998])('never skips or runs dry when the phone\'s clock runs at %s', {timeout: 60_000}, speed => {
    const {write, render} = setUp();
    write(TARGET, steady);
    render(2);
    let worst = 0;
    let owed = 0;
    for (let i = 0; i < 40_000; i++) {
      owed += QUANTUM * speed;
      write(Math.floor(owed), steady);
      owed %= 1;
      for (const value of render()) worst = Math.max(worst, Math.abs(value - 0.5));
    }
    expect(worst).toBeLessThan(0.001);
  });
});
