import {useEffect, useRef} from 'react';

const TAU = Math.PI * 2;

/** The Mac app's particle ring while it loads (docs/specs/mac-ui.md 3.4, mode "load"). */
export function LoadRing({size}: {size: number}) {
  const ref = useRef<HTMLCanvasElement>(null);
  useEffect(() => {
    const canvas = ref.current!;
    const context = canvas.getContext('2d');
    if (!context) return;
    const scale = Math.max(devicePixelRatio, 1);
    canvas.width = canvas.height = Math.round(size * scale);
    const grains = scatter();
    const draw = (seconds: number) => {
      context.setTransform(scale, 0, 0, scale, 0, 0);
      context.clearRect(0, 0, size, size);
      drawRing(context, size, grains, seconds);
    };
    draw(1);
    if (matchMedia('(prefers-reduced-motion: reduce)').matches) return;
    let frame = requestAnimationFrame(function next(now) {
      draw(now / 1000);
      frame = requestAnimationFrame(next);
    });
    return () => cancelAnimationFrame(frame);
  }, [size]);
  return <canvas ref={ref} style={{width: size, height: size}} aria-hidden="true" />;
}

interface Grain {
  angle: number;
  /** From the ring, as a part of its radius. */
  offset: number;
  size: number;
  speed: number;
  phase: number;
  rate: number;
  strength: number;
}

/** The Mac's grains: the order of the random() calls gives its picture. */
function scatter(): Grain[] {
  let seed = 633;
  const random = () => {
    seed = (seed + 0x6d2b79f5) >>> 0;
    let x = Math.imul(seed ^ (seed >>> 15), 1 | seed) >>> 0;
    x = ((x + Math.imul(x ^ (x >>> 7), 61 | x)) ^ x) >>> 0;
    return ((x ^ (x >>> 14)) >>> 0) / 2 ** 32;
  };
  const near = () => random() + random() + random() - 1.5;
  const grains: Grain[] = [];
  for (let i = 0; i < 306; i++) {
    const stray = random() < 0.2;
    const offset = stray ? (random() < 0.72 ? 1 : -0.7) * (0.07 + random() ** 2 * 0.3) : near() * 0.085;
    const angle = random() * TAU;
    const size = 0.55 + random() ** 2 * 1.3;
    const speed = (0.35 + random() * 0.9) * (random() < 0.85 ? 1 : -0.5);
    const phase = random() * TAU;
    random();
    grains.push({angle, offset, size, speed, phase, rate: 0.7 + 0.9 * (phase % 1), strength: stray ? 0.7 : 1});
  }
  for (let i = 0; i < 216; i++) {
    const offset = near() * 0.06;
    const phase = random() * TAU;
    const angle = random() * TAU;
    const size = 0.4 + random() ** 2 * 0.9;
    const speed = 0.3 + random() * 0.8;
    random();
    grains.push({angle, offset, size, speed, phase, rate: 0.7 + 0.9 * random(), strength: 0.85});
  }
  return grains;
}

function drawRing(context: CanvasRenderingContext2D, size: number, grains: Grain[], t: number) {
  const radius = size * 0.33 * (1 + 0.028 * Math.sin(t * 0.82) + 0.011 * Math.sin(t * 1.93 + 1.3));
  const dot = Math.max(1, (size / 170) * 1.45);
  // The lit part runs round, and grows and shrinks on the way.
  const head = t * 3.6 + 0.7 * Math.sin(t * 2.1);
  const length = 1.25 + 0.95 * Math.sin(t * 2.1 + 1.4);
  context.fillStyle = '#fff';
  for (const {angle, offset, size: own, speed, phase, rate, strength} of grains) {
    const a = angle + t * 0.125 * speed;
    const behind = (((head - a) % TAU) + TAU) % TAU;
    const lit = behind > length ? 0 : Math.min(1, behind / 0.1) * Math.min(1, (length - behind) / 0.4);
    const wander = 0.02 * Math.sin(t * 1.3 * rate + phase) + 0.008 * Math.sin(t * 0.6 + phase * 2);
    const r = radius * (1 + offset * (1.3 - 1.05 * lit) + wander);
    const width = Math.min(dot * 2.6, dot * own * (0.85 + 0.35 * lit) * (1 + 0.06 * Math.sin(t * 1.1 * rate + phase)));
    const shimmer = 0.94 + 0.06 * Math.sin(t * 0.9 * rate + phase * 3);
    context.globalAlpha = (0.12 + 0.88 * lit) * shimmer * strength * (1 - Math.min(0.45, Math.abs(offset) * 1.2));
    context.beginPath();
    context.arc(size / 2 + Math.cos(a) * r, size / 2 + Math.sin(a) * r, width / 2, 0, TAU);
    context.fill();
  }
}
