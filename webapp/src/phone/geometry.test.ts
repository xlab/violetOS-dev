import {expect, test} from 'vitest';
import {fills, mirrored, toGuest} from './geometry';

const box = {left: 100, top: 50, width: 296, height: 658};

test('maps the screen on the page to guest pixels and stops at the edges', () => {
  expect(toGuest(100, 50, box)).toEqual([0, 0]);
  expect(toGuest(248, 379, box)).toEqual([360, 800]);
  expect(toGuest(396, 708, box)).toEqual([719, 1599]);
  expect(toGuest(-40, 5000, box)).toEqual([0, 1599]);
});

test('a screen that has no size yet gives a point on the screen', () => {
  expect(toGuest(10, 10, {left: 0, top: 0, width: 0, height: 0})).toEqual([0, 0]);
});

test('the second finger is across the centre, on the last pixel at the corner', () => {
  expect(mirrored([0, 0])).toEqual([719, 1599]);
  expect(mirrored([100, 1500])).toEqual([619, 99]);
});

test('fills a display much like the phone, and keeps its shape on any other', () => {
  expect(fills(393, 852, null)).toBe(true);
  expect(fills(390, 664, null)).toBe(true); // Safari's bars are there
  expect(fills(412, 915, null)).toBe(true);
  expect(fills(669, 951, null)).toBe(false); // an unfolded one
  expect(fills(320, 1000, null)).toBe(false);
});

test('a choice counts more than the shape, but not lying down', () => {
  expect(fills(669, 951, true)).toBe(true);
  expect(fills(393, 852, false)).toBe(false);
  expect(fills(844, 390, true)).toBe(false);
  expect(fills(844, 390, null)).toBe(false);
});

test('a touch on the stretched picture lands on what is under it', () => {
  expect(toGuest(195, 332, {left: 0, top: 0, width: 390, height: 664})).toEqual([360, 800]);
  expect(toGuest(389.9, 663.9, {left: 0, top: 0, width: 390, height: 664})).toEqual([719, 1599]);
});
