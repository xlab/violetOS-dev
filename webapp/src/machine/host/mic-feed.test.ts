// @vitest-environment node
import {beforeEach, describe, expect, it, vi} from 'vitest';
import type {GuestRam} from './guest-ram';
import {createMicFeed, createVoiceRing, openVoiceRing, VOICE_RATE, VOICE_SAMPLES, VOICE_WRITTEN} from './mic-feed';
import {testRam} from './phone-sockets.testing';
import type {HostService} from './service';

const CARD = 0x4920_4000;
const RING = 0x4920_d000;
const SAMPLES = 4096;

/** The phone's Audio service: targets/qemu/audio.rs, mic_start() and mic_read(). */
class PhoneMic {
  skipped = 0;
  readonly heard: number[] = [];
  readonly #ram: GuestRam;
  #read = 0;

  constructor(ram: GuestRam) {
    this.#ram = ram;
  }

  start(): void {
    this.#read = this.#ram.load32(CARD + 13 * 4);
    this.#ram.store32(CARD + 12 * 4, 1);
  }

  stop(): void {
    this.#ram.store32(CARD + 12 * 4, 0);
  }

  poll(): void {
    const written = this.#ram.load32(CARD + 13 * 4);
    if ((written - this.#read) >>> 0 > SAMPLES) {
      this.#read = (written - SAMPLES / 2) >>> 0;
      this.skipped++;
    }
    for (; this.#read !== written; this.#read = (this.#read + 1) >>> 0) {
      this.heard.push((this.#ram.load16(RING + (this.#read % SAMPLES) * 2) << 16) >> 16);
    }
  }
}

let ram: GuestRam;
let ring: SharedArrayBuffer;
let feed: HostService;
let phone: PhoneMic;
let spoken: number;
const asked: boolean[] = [];

beforeEach(() => {
  ram = testRam();
  ring = createVoiceRing();
  asked.length = 0;
  feed = createMicFeed(ram, ring, wanted => asked.push(wanted));
  phone = new PhoneMic(ram);
  spoken = 0;
});

/** The page's microphone hears `count` more samples: 1, 2, 3... */
function speak(count: number): void {
  const {words, samples} = openVoiceRing(ring);
  for (let i = 0; i < count; i++) samples[(words[VOICE_WRITTEN] + i) & (VOICE_SAMPLES - 1)] = (spoken++ % 30_000) + 1;
  words[VOICE_WRITTEN] += count;
}
const ramp = (from: number, to: number) => Array.from({length: to - from}, (_, i) => ((from + i) % 30_000) + 1);

describe('microphone feed', () => {
  it('says once when the phone starts and stops to listen, and is quiet otherwise', () => {
    speak(100);
    expect(feed.pass(0)).toBe(false);
    phone.start();
    feed.pass(4);
    feed.pass(8);
    expect(asked).toEqual([true]);
    phone.stop();
    speak(100);
    expect(feed.pass(12)).toBe(false);
    expect(asked).toEqual([true, false]);
    expect(ram.load32(CARD + 13 * 4)).toBe(0);
  });

  it('passes on every sample in order, over the end of both rings and of the counters', () => {
    openVoiceRing(ring).words[VOICE_WRITTEN] = -5000;
    ram.store32(CARD + 13 * 4, -7000);
    phone.start();
    feed.pass(0);
    for (let ms = 1; ms < 4000; ms++) {
      if (ms % 3 === 0) speak(48);
      if (ms % 4 === 0) feed.pass(ms);
      phone.poll();
    }
    feed.pass(4000);
    phone.poll();
    expect(phone.heard).toEqual(ramp(0, spoken));
    expect(phone.skipped).toBe(0);
  });

  it('leaves out what was said before the phone listened', () => {
    phone.start();
    feed.pass(0);
    phone.stop();
    feed.pass(4);
    speak(1000);
    phone.start();
    feed.pass(5000);
    speak(10);
    feed.pass(5004);
    phone.poll();
    expect(phone.heard).toEqual(ramp(1000, 1010));
  });

  it('makes up for a pause of this thread without running over a phone that is slow', () => {
    phone.start();
    feed.pass(0);
    speak(VOICE_RATE);
    for (let ms = 1000; ms < 1500; ms++) {
      speak(16);
      feed.pass(ms);
      if (ms % 25 === 0) phone.poll();
    }
    phone.poll();
    expect(phone.heard).toEqual(ramp(0, spoken));
    expect(phone.skipped).toBe(0);
  });

  it('goes on near now when it was away for too long', () => {
    phone.start();
    feed.pass(0);
    speak(100_000);
    for (let ms = 7000; ms < 7500; ms++) {
      feed.pass(ms);
      phone.poll();
    }
    expect(phone.heard).toEqual(ramp(spoken - VOICE_SAMPLES / 2, spoken));
  });
});

describe('voice writer', async () => {
  vi.stubGlobal('AudioWorkletProcessor', class {});
  vi.stubGlobal('registerProcessor', () => {});
  const {VoiceWriter} = await import('../mic-worklet');

  /** A second of `wave` in, what comes out, in parts of full scale. */
  function convert(rate: number, wave: (seconds: number) => number): number[] {
    const own = createVoiceRing();
    const {words, samples} = openVoiceRing(own);
    words[VOICE_WRITTEN] = -5000;
    const writer = new VoiceWriter(own, rate);
    for (let from = 0; from < rate; from += 128) {
      writer.write(Float32Array.from({length: Math.min(128, rate - from)}, (_, i) => wave((from + i) / rate)));
    }
    const count = words[VOICE_WRITTEN] + 5000;
    return Array.from({length: count}, (_, i) => samples[(i - 5000) & (VOICE_SAMPLES - 1)] / 32767);
  }
  const tone = (hz: number, loudness = 0.5) => (seconds: number) => Math.sin(2 * Math.PI * hz * seconds) * loudness;
  const loudest = (out: number[]) => out.slice(200).reduce((most, value) => Math.max(most, Math.abs(value)), 0);

  it.each([48_000, 44_100, 96_000, 16_000, 8000])('keeps time, pitch and loudness from %i Hz', rate => {
    const out = convert(rate, tone(1000));
    expect(out).toHaveLength(VOICE_RATE);
    const tail = out.slice(200);
    const rises = tail.filter((value, i) => i > 0 && tail[i - 1] < 0 && value >= 0).length;
    expect(rises / (tail.length / VOICE_RATE)).toBeCloseTo(1000, -1);
    expect(loudest(out)).toBeCloseTo(0.5, 2);
    // The one tone and nothing else: samples of a sine meet this rule.
    const twice = 2 * Math.cos((2 * Math.PI * 1000) / VOICE_RATE);
    const off = tail.slice(2).map((value, i) => value - twice * tail[i + 1] + tail[i]);
    expect(Math.max(...off.map(Math.abs))).toBeLessThan(0.002);
  });

  it.each([48_000, 44_100])('leaves out what the phone’s rate cannot hold, from %i Hz', rate => {
    expect(loudest(convert(rate, tone(6000)))).toBeGreaterThan(0.45);
    for (const hz of [9000, 10_000, 15_000, 20_000]) expect(loudest(convert(rate, tone(hz)))).toBeLessThan(0.005);
  });

  it('cuts what is too loud instead of turning it over', () => {
    const out = convert(48_000, tone(200, 1.5));
    expect(loudest(out)).toBe(1);
    const steps = out.slice(1).map((value, i) => Math.abs(value - out[i]));
    expect(Math.max(...steps)).toBeLessThan(0.2);
  });
});
