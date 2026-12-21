/** The agent's ring: 522 grains of dust on a circle (the Mac app's Ring.swift).
 *  The order of the random calls gives the ring its shape: keep it. */
export type RingMode = 'idle' | 'listen' | 'think';

interface Grain {
  angle: number;
  offset: number;
  size: number;
  speed: number;
  phase: number;
  gain: number;
  faint: boolean;
  rate: number;
  /** Joins only while the ring listens or thinks. */
  extra: boolean;
}

const TAU = Math.PI * 2;
const POINTS = 90;
const HISTORY = 40;
const SHADES = 16;

const grains: readonly Grain[] = makeGrains();

function makeGrains(): Grain[] {
  let seed = (POINTS * 7 + 3) >>> 0;
  const random = () => {
    seed = (seed + 0x6d2b79f5) >>> 0;
    let x = Math.imul(seed ^ (seed >>> 15), 1 | seed) >>> 0;
    x = ((x + Math.imul(x ^ (x >>> 7), 61 | x)) >>> 0) ^ x;
    return ((x ^ (x >>> 14)) >>> 0) / 4294967296;
  };
  const made: Grain[] = [];
  for (let i = 0; i < Math.floor(POINTS * 3.4); i++) {
    const stray = random() < 0.2;
    const offset = stray ? (random() < 0.72 ? 1 : -0.7) * (0.07 + random() ** 2 * 0.3) : (random() + random() + random() - 1.5) * 0.085;
    const angle = random() * TAU;
    const size = 0.55 + random() ** 2 * 1.3;
    const speed = (0.35 + random() * 0.9) * (random() < 0.85 ? 1 : -0.5);
    const phase = random() * TAU;
    const gain = 0.35 + random() * 0.9;
    made.push({angle, offset, size, speed, phase, gain, faint: stray, rate: 0.7 + 0.9 * Math.abs(phase % 1), extra: false});
  }
  for (let i = 0; i < Math.floor(POINTS * 2.4); i++) {
    const offset = (random() + random() + random() - 1.5) * 0.06;
    const phase = random() * TAU;
    const angle = random() * TAU;
    const size = 0.4 + random() ** 2 * 0.9;
    const speed = 0.3 + random() * 0.8;
    const gain = 0.4 + random() * 0.9;
    made.push({angle, offset, size, speed, phase, gain, faint: false, rate: 0.7 + 0.9 * random(), extra: true});
  }
  return made;
}

const wrapped = (angle: number) => ((angle % TAU) + TAU) % TAU;

export class RingEngine {
  mode: RingMode = 'idle';
  #level = 0;
  #eased = 0;
  #spin = 0;
  #spinRate = 0.2;
  #owed = 0;
  #time = 0;
  #last: number | null = null;
  #think = 0;
  #idle = 1;
  #join = 0;
  #history = new Float64Array(HISTORY);
  #head = 0;

  /** A sound or a keystroke, 0..1; it fades by itself. */
  push(level: number) {
    this.#level = Math.max(this.#level, Math.min(1, Math.max(0, level)));
  }

  /** To the time `now` in seconds. A long gap counts as one frame. */
  step(now: number) {
    const dt = this.#last === null ? 1 / 60 : Math.min(0.05, Math.max(0, now - this.#last));
    this.#last = now;
    if (dt === 0) return;
    this.#time += dt;
    const toward = (rate: number) => 1 - Math.exp(-dt * rate);
    this.#eased += (this.#level - this.#eased) * toward(this.#level > this.#eased ? 14 : 4.5);
    this.#level *= Math.exp(-dt * 2.6);
    for (this.#owed += dt; this.#owed > 1 / 60; this.#owed -= 1 / 60) {
      this.#history[this.#head] = this.#eased;
      this.#head = (this.#head + 1) % HISTORY;
    }
    const thinking = this.mode === 'think';
    const idle = this.mode === 'idle';
    const joined = idle ? 0 : 1;
    this.#think += (Number(thinking) - this.#think) * toward(5);
    this.#idle += (Number(idle) - this.#idle) * toward(5);
    this.#join += (joined - this.#join) * toward(joined > this.#join ? 3 : 2);
    this.#spinRate += ((thinking ? 1.3 : idle ? 0.25 : 0.45 + this.#eased * 1.2) - this.#spinRate) * toward(5);
    this.#spin += dt * this.#spinRate;
  }

  /** `size` in CSS pixels; `context` is scaled for the display already. */
  draw(context: CanvasRenderingContext2D, size: number, color: string) {
    const t = this.#time;
    const think = this.#think;
    const middle = size / 2;
    const breathe = 1 + 0.028 * Math.sin(t * 0.82) + 0.011 * Math.sin(t * 1.93 + 1.3);
    const radius = size * 0.33 * (1 + 0.08 * this.#eased) * breathe;
    // a ring beside a line of text is drawn a little finer
    const fine = size <= 44 ? (this.mode === 'idle' ? 0.8 : 0.72) : Math.min(1, 0.8 + (0.2 * (size - 44)) / 46);
    const dot = Math.max(1, (size / 170) * 1.45) * fine;
    const heads = [0, 1, 2].map(k => t * 2.6 + (k * TAU) / 3);
    const every = size < 48 && think < 0.01 ? 2 : 1;
    const shades: number[][] = Array.from({length: SHADES}, () => []);
    grains.forEach((grain, index) => {
      if (grain.extra && (this.#join < 0.01 || index % every)) return;
      const angle = grain.angle + this.#spin * grain.speed * 0.5;
      const cos = Math.cos(angle);
      const sin = Math.sin(angle);
      const level = this.#past(Math.abs(Math.atan2(cos, -sin)) / Math.PI) * (1 - think) * (grain.extra ? 0.45 : 1);
      let near = 0;
      if (think > 0.001) {
        for (const head of heads) {
          const behind = wrapped(head - angle);
          near = Math.max(near, behind < Math.PI ? Math.exp(-behind * 1.25) : Math.exp(-((TAU - behind) ** 2) * 22));
        }
        near *= think;
      }
      const breath = 0.02 * Math.sin(t * 1.3 * grain.rate + grain.phase) + 0.008 * Math.sin(t * 0.6 + grain.phase * 2);
      const wave = 0.016 * Math.sin(3 * angle - t * 2.2) * think;
      const gather = 1 - 0.6 * near + 0.2 * think * (1 - near);
      const spread = grain.offset * gather * (1 + 2.4 * level * grain.gain + 0.5 * this.#eased);
      const r = radius * (1 + spread + 0.18 * level + breath + wave);
      const width = Math.min(
        dot * 2.6,
        dot * grain.size * (0.85 + 0.28 * level + 0.45 * near) * (1 + 0.06 * Math.sin(t * 1.1 * grain.rate + grain.phase)),
      );
      const base = (0.8 + 0.2 * level - 0.08 * this.#idle) * (1 - think) + (0.28 + (0.72 * near) / Math.max(think, 0.001)) * think;
      const shimmer = 0.94 + 0.06 * Math.sin(t * 0.9 * grain.rate + grain.phase * 3);
      const alpha =
        Math.min(1, base * shimmer * (grain.faint ? 0.7 : 1) * (1 - Math.min(0.45, Math.abs(grain.offset) * 1.2))) *
        (grain.extra ? this.#join * 0.85 : 1);
      if (alpha <= 0.005) return;
      shades[Math.min(SHADES - 1, Math.floor(alpha * 15.999))].push(middle + cos * r, middle + sin * r, width / 2);
    });
    context.fillStyle = color;
    shades.forEach((dots, shade) => {
      if (!dots.length) return;
      context.globalAlpha = (shade + 1) / SHADES;
      context.beginPath();
      for (let i = 0; i < dots.length; i += 3) {
        context.moveTo(dots[i] + dots[i + 2], dots[i + 1]);
        context.arc(dots[i], dots[i + 1], dots[i + 2], 0, TAU);
      }
      context.fill();
    });
    context.globalAlpha = 1;
  }

  #past(back: number): number {
    const steps = Math.min(HISTORY - 1, Math.max(0, Math.round(back * (HISTORY - 1))));
    return this.#history[(this.#head - 1 - steps + 2 * HISTORY) % HISTORY];
  }
}
