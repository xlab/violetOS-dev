import {collect} from '../vm/collect';
import {openVoiceRing, VOICE_RATE, VOICE_SAMPLES, VOICE_WRITTEN} from './host/mic-feed';

/** How far the low-pass reaches to each side, in samples of the lower rate: 1 ms. */
const REACH = 16;
/** Its edge, as a part of the lower rate. What lies above half of that rate would come
 *  back as other tones. */
const EDGE = 0.45;

/** Brings the microphone to VOICE_RATE and fills the ring that mic-feed.ts reads. */
export class VoiceWriter {
  readonly #words: Int32Array;
  readonly #samples: Int16Array;
  /** `#down` input samples last as long as `#up` samples of the voice. */
  readonly #up: number;
  readonly #down: number;
  readonly #taps: number;
  /** A row of taps for each place between two input samples where an output sample can lie. */
  readonly #filter: Float32Array;
  /** The last inputs, twice, so that they always lie in one piece somewhere. */
  readonly #held: Float32Array;
  #at = 0;
  /** From here to the next output sample, in 1/#up of an input sample. */
  #due = 0;

  constructor(ring: SharedArrayBuffer, rate: number) {
    ({words: this.#words, samples: this.#samples} = openVoiceRing(ring));
    const common = divisor(rate, VOICE_RATE);
    this.#up = VOICE_RATE / common;
    this.#down = rate / common;
    const lower = Math.min(rate, VOICE_RATE) / rate;
    const side = Math.ceil(REACH / lower);
    this.#taps = 2 * side;
    this.#held = new Float32Array(2 * this.#taps);
    this.#filter = new Float32Array(this.#up * this.#taps);
    for (let place = 0; place < this.#up; place++) {
      const row = this.#filter.subarray(place * this.#taps, (place + 1) * this.#taps);
      row.forEach((_, i) => (row[i] = lowPass(i - side + 1 - place / this.#up, 2 * EDGE * lower, side)));
      const sum = row.reduce((total, tap) => total + tap, 0);
      row.forEach((tap, i) => (row[i] = tap / sum));
    }
  }

  write(input: Float32Array): void {
    let written = this.#words[VOICE_WRITTEN];
    for (const sample of input) {
      this.#held[this.#at] = this.#held[this.#at + this.#taps] = sample;
      this.#at = (this.#at + 1) % this.#taps;
      for (; this.#due < this.#up; this.#due += this.#down) {
        this.#samples[written & (VOICE_SAMPLES - 1)] = this.#next();
        written = (written + 1) | 0;
      }
      this.#due -= this.#up;
    }
    Atomics.store(this.#words, VOICE_WRITTEN, written);
  }

  #next(): number {
    const row = this.#due * this.#taps;
    let sum = 0;
    for (let i = 0; i < this.#taps; i++) sum += this.#held[this.#at + i] * this.#filter[row + i];
    return Math.max(-32767, Math.min(32767, Math.round(sum * 32767)));
  }
}

/** A sinc under a Hann window that ends at `side`. */
function lowPass(t: number, edge: number, side: number): number {
  if (Math.abs(t) >= side) return 0;
  const x = Math.PI * edge * t;
  return (x === 0 ? 1 : Math.sin(x) / x) * (1 + Math.cos((Math.PI * t) / side));
}

function divisor(a: number, b: number): number {
  return b === 0 ? a : divisor(b, a % b);
}

/** The worklet's own globals, which TypeScript's DOM library leaves out. */
declare const sampleRate: number;
declare class AudioWorkletProcessor {
  readonly port: MessagePort;
}
declare function registerProcessor(name: string, processor: new (options: AudioWorkletNodeOptions) => AudioWorkletProcessor): void;

registerProcessor(
  'violetos-microphone',
  class extends AudioWorkletProcessor {
    readonly #writer: VoiceWriter;

    constructor({processorOptions}: AudioWorkletNodeOptions) {
      super();
      this.port.onmessage = collect;
      this.#writer = new VoiceWriter(processorOptions.ring, sampleRate);
    }

    /** There is no channel before the microphone starts and after it ended. */
    process([[voice]]: Float32Array[][]): boolean {
      if (voice) this.#writer.write(voice);
      return true;
    }
  },
);
