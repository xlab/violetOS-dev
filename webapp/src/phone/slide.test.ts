import {expect, test} from 'vitest';
import {Slide} from './slide';

test('the drawer follows the finger, as far as it goes', () => {
  const slide = new Slide(390, 0, 200);
  expect(slide.move(340, 0)).toBe(0.25);
  expect(slide.move(100, 16)).toBe(1);
  expect(slide.move(400, 32)).toBe(0);
  expect(new Slide(250, 1, 200).move(300, 0)).toBe(0.75);
});

test('a finger that stopped leaves it where most of it is', () => {
  const slide = new Slide(390, 0, 200);
  slide.move(300, 0);
  slide.move(292, 100);
  expect(slide.opens(300)).toBe(false);
  slide.move(288, 400);
  expect(slide.opens(600)).toBe(true);
});

test('a quick finger decides by its direction', () => {
  const opening = new Slide(390, 0, 200);
  opening.move(375, 0);
  opening.move(350, 30);
  expect(opening.opens(35)).toBe(true);
  expect(opening.opens(200)).toBe(false); // it waited
  const closing = new Slide(250, 1, 200);
  closing.move(260, 0);
  closing.move(290, 40);
  expect(closing.opens(41)).toBe(false);
});

test('a finger that never moved changes nothing', () => {
  expect(new Slide(390, 0, 200).opens(0)).toBe(false);
  expect(new Slide(390, 1, 200).opens(0)).toBe(true);
});
