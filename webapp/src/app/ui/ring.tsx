import {useEffect, useRef} from 'react';
import {RingEngine, type RingMode} from './ring-engine';

const still = matchMedia('(prefers-reduced-motion: reduce)');

interface RingProps {
  mode: RingMode;
  /** Each change is a small push, as a keystroke is. */
  pulse?: number;
  className?: string;
}

/** Fills its box, in the ink's colour. Rests while it cannot be seen. */
export function Ring({mode, pulse = 0, className}: RingProps) {
  const canvas = useRef<HTMLCanvasElement>(null);
  const engine = useRef<RingEngine>(null);
  engine.current ??= new RingEngine();
  engine.current.mode = mode;

  useEffect(() => {
    if (pulse) engine.current!.push(0.18 + Math.random() * 0.12);
  }, [pulse]);

  useEffect(() => {
    const element = canvas.current!;
    const context = element.getContext('2d')!;
    const ring = engine.current!;
    let size = 0;
    let frame = 0;
    let drawn = 0;
    let seen = true;

    const draw = () => {
      if (!size) return;
      const scale = devicePixelRatio;
      const pixels = Math.round(size * scale);
      if (element.width !== pixels) element.width = element.height = pixels;
      context.setTransform(scale, 0, 0, scale, 0, 0);
      context.clearRect(0, 0, size, size);
      ring.draw(context, size, getComputedStyle(element).color);
    };
    const tick = (now: number) => {
      frame = requestAnimationFrame(tick);
      // 30 frames a second at rest and for a small ring, 60 otherwise
      if (now - drawn < (ring.mode === 'idle' || size <= 44 ? 30 : 14)) return;
      drawn = now;
      ring.step(now / 1000);
      draw();
    };
    const run = () => {
      cancelAnimationFrame(frame);
      frame = 0;
      if (still.matches) {
        ring.step(0);
        draw();
      } else if (seen && size) frame = requestAnimationFrame(tick);
    };

    const sizes = new ResizeObserver(([entry]) => {
      size = Math.min(entry.contentRect.width, entry.contentRect.height);
      run();
    });
    const sight = new IntersectionObserver(([entry]) => {
      seen = entry.isIntersecting;
      run();
    });
    const theme = new MutationObserver(draw);
    sizes.observe(element);
    sight.observe(element);
    theme.observe(document.documentElement, {attributeFilter: ['data-theme']});
    still.addEventListener('change', run);
    return () => {
      cancelAnimationFrame(frame);
      sizes.disconnect();
      sight.disconnect();
      theme.disconnect();
      still.removeEventListener('change', run);
    };
  }, []);

  return <canvas ref={canvas} className={className} aria-hidden="true" />;
}
