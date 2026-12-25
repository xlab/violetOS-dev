import {afterEach, beforeEach, describe, expect, it, vi} from 'vitest';
import {bindGestures} from './touch-gestures';

describe('fingers on a terminal', () => {
  const el = document.createElement('div');
  const host = {
    geometry: () => ({left: 0, top: 0, cols: 40, rows: 20, cellWidth: 10, cellHeight: 20}),
    scroll: vi.fn(),
    select: vi.fn(),
    press: vi.fn(),
    tap: vi.fn(),
    menu: vi.fn(),
  };
  let unbind: () => void;

  beforeEach(() => {
    vi.useFakeTimers();
    vi.clearAllMocks();
    unbind = bindGestures(el, host);
  });
  afterEach(() => {
    unbind();
    vi.useRealTimers();
  });

  const touch = (type: string, touches: [x: number, y: number][], lifted: [number, number] = [55, 50]) => {
    const point = ([clientX, clientY]: [number, number]) => ({clientX, clientY});
    const event = new Event(type, {bubbles: true, cancelable: true});
    el.dispatchEvent(Object.assign(event, {touches: touches.map(point), changedTouches: [point(lifted)]}));
  };

  it('tells of a finger when it lands, and of a tap when it is lifted', () => {
    touch('touchstart', [[55, 50]]);
    expect(host.press).toHaveBeenCalledExactlyOnceWith(55, 50);
    expect(host.tap).not.toHaveBeenCalled();
    touch('touchmove', [[58, 54]]);
    touch('touchend', []);
    expect(host.tap).toHaveBeenCalledExactlyOnceWith(false);
  });

  it('tells a finger that stops the scrolling from a tap', () => {
    const tap = () => {
      touch('touchstart', [[55, 50]]);
      touch('touchend', []);
    };
    const flick = () => {
      touch('touchstart', [[55, 150]]);
      vi.advanceTimersByTime(16);
      touch('touchmove', [[55, 50]]);
      touch('touchend', []);
    };
    flick();
    vi.advanceTimersByTime(50);
    tap();
    expect(host.tap).toHaveBeenLastCalledWith(true);
    const scrolled = host.scroll.mock.calls.length;
    vi.advanceTimersByTime(1000);
    expect(host.scroll).toHaveBeenCalledTimes(scrolled);
    tap();
    expect(host.tap).toHaveBeenLastCalledWith(false);

    flick();
    vi.advanceTimersByTime(10_000);
    tap();
    expect(host.tap).toHaveBeenLastCalledWith(false);
  });

  it('takes a scroll, a long press and two fingers for no tap', () => {
    touch('touchstart', [[55, 50]]);
    touch('touchmove', [[55, 120]]);
    touch('touchend', []);
    expect(host.scroll).toHaveBeenCalled();

    touch('touchstart', [[55, 50]]);
    vi.advanceTimersByTime(500);
    touch('touchend', []);
    expect(host.select).toHaveBeenCalledWith({x: 5, y: 2}, {x: 5, y: 2});

    touch('touchstart', [[55, 50]]);
    touch('touchstart', [[55, 50], [95, 50]]);
    touch('touchend', [[55, 50]]);
    touch('touchend', []);
    expect(host.menu).toHaveBeenCalledOnce();

    expect(host.tap).not.toHaveBeenCalled();
  });
});
