// The cases of the Mac app's Tests/ScrollTouchHost.swift that a wheel without gesture phases can meet.
import {expect, test} from 'vitest';
import {SCREEN_HEIGHT, type TouchState} from '../machine/types';
import type {Point} from './geometry';
import {ScrollTouch, wheelPixels} from './scroll-touch';

type Touch = [TouchState, number, number];

function wheel() {
  const sent: Touch[] = [];
  const scroll = new ScrollTouch((state, x, y) => sent.push([state, x, y]));
  let clock = 0;
  return {
    take: () => sent.splice(0),
    lift: () => scroll.lift(),
    tick: (now: number) => scroll.tick(now),
    turn(dx: number, dy: number, {at = [360, 800] as Point, now = clock + 10} = {}) {
      clock = now;
      scroll.wheel(at, dx, dy, now);
    },
  };
}

/** What the phone makes of it: how far the content was dragged, and the touches that were taps. */
function phone(touches: Touch[]) {
  let [dragged, taps, downs] = [0, 0, 0];
  let press: {x: number; y: number; dragging: boolean; last: number} | null = null;
  for (const [state, x, y] of touches) {
    if (state === 1) {
      expect(press).toBeNull();
      press = {x, y, dragging: false, last: y};
      downs++;
    } else {
      expect(press).not.toBeNull();
      if (state === 2) {
        press!.dragging ||= Math.abs(y - press!.y) > 28 || Math.abs(x - press!.x) > 28;
        if (press!.dragging) {
          dragged += y - press!.last;
          press!.last = y;
        }
      } else {
        if (!press!.dragging) taps++;
        press = null;
      }
    }
  }
  expect(press).toBeNull();
  return {dragged, taps, downs};
}

test('goes down alone, follows, and lifts once when the wheel is quiet', () => {
  const {turn, tick, take} = wheel();
  turn(0, -40, {now: 1000});
  expect(take()).toEqual([[1, 360, 800]]);
  tick(1007);
  expect(take()).toEqual([]);
  turn(0, -40, {now: 1050});
  expect(take()).toEqual([[2, 360, 720]]);
  tick(1199);
  expect(take()).toEqual([]);
  tick(1200);
  expect(take()).toEqual([[3, 360, 720]]);
  tick(2000);
  expect(take()).toEqual([]);
});

test('the finger goes the way the content goes, on both axes', () => {
  for (const [dx, dy] of [[0, 50], [0, -50], [60, 0], [-60, 0]]) {
    const {turn, lift, take} = wheel();
    turn(dx, dy);
    lift();
    expect(take()).toEqual([[1, 360, 800], [2, 360 + dx, 800 + dy], [3, 360 + dx, 800 + dy]]);
  }
});

test('a late timer: the next notch ends the old touch before it starts its own', () => {
  const {turn, tick, take} = wheel();
  turn(0, -40, {now: 1000});
  turn(0, -40, {now: 2000, at: [100, 300]});
  tick(3000);
  expect(take()).toEqual([[1, 360, 800], [2, 360, 760], [3, 360, 760], [1, 100, 300], [2, 100, 260], [3, 100, 260]]);
});

test('small steps add up across pauses, but not for ever, and never tap', () => {
  const {turn, tick, take} = wheel();
  turn(0, 12, {now: 1000});
  turn(0, 12, {now: 1500});
  expect(take()).toEqual([]);
  turn(0, 12, {now: 2000});
  tick(3000);
  expect(take()).toEqual([[1, 360, 800], [2, 360, 836], [3, 360, 836]]);
  turn(0, 20, {now: 5000});
  tick(6000);
  turn(0, 20, {now: 7000});
  tick(9000);
  expect(take()).toEqual([]);
});

test('lifted at once, it still moves first', () => {
  const {turn, lift, take} = wheel();
  turn(0, 50);
  lift();
  lift();
  expect(take()).toEqual([[1, 360, 800], [2, 360, 850], [3, 360, 850]]);
});

test('stops at the edge and comes back as soon as the wheel turns round', () => {
  const {turn, take} = wheel();
  turn(0, 50, {at: [360, 1500]});
  turn(0, 60);
  expect(take()).toEqual([[1, 360, 1479], [2, 360, 1589]]);
  turn(0, 30);
  turn(0, -100);
  expect(take()).toEqual([[2, 360, 1599], [2, 360, 1499]]);
});

test('takes hold again at the edge, so one long stroke loses nothing', () => {
  const {turn, lift, take} = wheel();
  for (let step = 0; step < 300; step++) turn(step ? 0.5 : 0, -10, {at: [360, 300]});
  lift();
  expect(phone(take())).toEqual({dragged: -3000, taps: 0, downs: 10});
});

test('starts with room to move, inside the screen, whatever the event says', () => {
  const {turn, lift, take} = wheel();
  turn(0, -100, {at: [0, 3]});
  lift();
  expect(take()).toEqual([[1, 0, 120], [2, 0, 20], [3, 0, 20]]);
  turn(-900, 5000, {at: [700, 1500]});
  lift();
  expect(take()).toEqual([[1, 700, 1479], [2, 0, 1599], [3, 0, 1599]]);
});

test('scrolling down at the bottom of the screen does not go Home', () => {
  const {turn, take} = wheel();
  turn(0, -60, {at: [360, 1590]});
  const [[, , y]] = take();
  expect(y).toBeLessThan(SCREEN_HEIGHT - 112 - 56);
});

test('a notch of a classic wheel always scrolls', () => {
  const {DOM_DELTA_PIXEL, DOM_DELTA_LINE, DOM_DELTA_PAGE} = WheelEvent;
  expect(wheelPixels(0.1, DOM_DELTA_LINE, 658, 2.4)).toBe(48);
  expect(wheelPixels(-5, DOM_DELTA_LINE, 658, 2.5)).toBe(-200);
  expect(wheelPixels(0, DOM_DELTA_LINE, 658, 2.4)).toBe(0);
  expect(wheelPixels(1, DOM_DELTA_PAGE, 658, 2)).toBe(1316);
  expect(wheelPixels(-3, DOM_DELTA_PIXEL, 658, 2)).toBe(-6);
});
