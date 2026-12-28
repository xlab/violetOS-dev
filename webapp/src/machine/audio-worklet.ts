import {collect} from '../vm/collect';
import {openSoundRing, SOUND_FRAMES, SOUND_MUTED, SOUND_RATE, SOUND_WRITTEN} from './host/audio-feed';

/** Frames of the ring kept ahead of the speaker. More after each gap in a sound (the
 *  phone runs slower than its clock at times), this again once a sound has ended. */
const TARGET = 2048;
const MAX_TARGET = 7200;
/** Far more than the target: the reader was away. */
const TOO_MANY = 10_240;
/** Frames of a fade: 3 ms, too short to notice and long enough not to click. */
const FADE = 128;
/** The phone's clock and the speaker's differ a little, and either may pause: play
 *  this much faster or slower while the ring is off its target by more than a quarter. */
const NUDGE = 0.005;
const TOLERANCE = 0.25;
/** A sound that stops louder than this was cut off. */
const LOUD = 0.01;

/** Plays the ring that audio-feed.ts fills. */
export class SoundPlayer {
  readonly #words: Int32Array;
  readonly #samples: Int16Array;
  /** Ring frames per output frame. */
  readonly #ratio: number;
  #read: number;
  #fraction = 0;
  #gain = 0;
  #playing = false;
  #target = TARGET;
  #waited = 0;
  /** Frames ahead, smoothed. */
  #level = 0;
  #loudness = 0;

  constructor(ring: SharedArrayBuffer, rate: number) {
    ({words: this.#words, samples: this.#samples} = openSoundRing(ring));
    this.#ratio = SOUND_RATE / rate;
    this.#read = Atomics.load(this.#words, SOUND_WRITTEN);
  }

  /** Fills both channels, which come in silent. */
  render(left: Float32Array, right: Float32Array): void {
    let ahead = (Atomics.load(this.#words, SOUND_WRITTEN) - this.#read) | 0;
    if (!this.#playing) {
      if (ahead <= 0) return;
      // A click is shorter than the target: play it after the time the target takes.
      this.#waited += left.length * this.#ratio;
      if (ahead < this.#target && this.#waited < this.#target) return;
      if (ahead > 2 * this.#target) ahead = this.#skip(ahead);
      this.#playing = true;
      this.#level = ahead;
    }
    this.#level += (ahead - this.#level) * 0.02;
    const off = this.#level / this.#target - 1;
    const step = this.#ratio * (1 + (Math.abs(off) > TOLERANCE ? NUDGE * Math.sign(off) : 0));
    const late = ahead > TOO_MANY;
    const muted = this.#words[SOUND_MUTED] === 1;

    for (let i = 0; i < left.length; i++) {
      if (ahead < 2) return this.#runDry(ahead);
      const audible = !late && !muted && ahead > (FADE + 2) * step;
      this.#gain = audible ? Math.min(1, this.#gain + 1 / FADE) : Math.max(0, this.#gain - 1 / FADE);
      const [l, r] = [this.#sample(0), this.#sample(1)];
      this.#loudness = Math.max(Math.abs(l), Math.abs(r));
      left[i] = l * this.#gain;
      right[i] = r * this.#gain;
      this.#fraction += step;
      const whole = Math.floor(this.#fraction);
      this.#fraction -= whole;
      this.#read = (this.#read + whole) | 0;
      ahead -= whole;
    }
    if (late && this.#gain === 0) this.#level = this.#skip(ahead);
  }

  #sample(channel: number): number {
    const at = (frame: number) => this.#samples[(frame & (SOUND_FRAMES - 1)) * 2 + channel];
    const before = at(this.#read);
    return (before + (at(this.#read + 1) - before) * this.#fraction) / 32768;
  }

  /** Leaves out all but the target. Returns how many frames are ahead then. */
  #skip(ahead: number): number {
    this.#read = (this.#read + ahead - this.#target) | 0;
    return this.#target;
  }

  #runDry(left: number): void {
    this.#read = (this.#read + left) | 0;
    this.#target = this.#loudness > LOUD ? Math.min(MAX_TARGET, this.#target * 1.5) : TARGET;
    this.#playing = false;
    this.#waited = 0;
    this.#gain = 0;
  }
}

/** The worklet's own globals, which TypeScript's DOM library leaves out. */
declare const sampleRate: number;
declare class AudioWorkletProcessor {
  readonly port: MessagePort;
}
declare function registerProcessor(name: string, processor: new (options: AudioWorkletNodeOptions) => AudioWorkletProcessor): void;

registerProcessor(
  'violetos-sound',
  class extends AudioWorkletProcessor {
    readonly #player: SoundPlayer;

    constructor({processorOptions}: AudioWorkletNodeOptions) {
      super();
      this.port.onmessage = collect;
      this.#player = new SoundPlayer(processorOptions.ring, sampleRate);
    }

    process(_inputs: Float32Array[][], [[left, right]]: Float32Array[][]): boolean {
      this.#player.render(left, right);
      return true;
    }
  },
);
