import {beforeEach, expect, test} from 'vitest';
import {EdgeSwipe} from './edge-swipe';

let said: string[];
let edge: EdgeSwipe;
const take = () => said.splice(0);
const grip = {
  grab: (x: number) => void said.push(`grab ${x}`),
  pull: (x: number) => void said.push(`pull ${x}`),
  letGo: (now: number) => void said.push(`let go ${now}`),
};

beforeEach(() => {
  said = [];
  edge = new EdgeSwipe({
    press: (pointer, at) => said.push(`press ${pointer} ${at}`),
    move: (pointer, at) => said.push(`move ${pointer} ${at}`),
    lift: pointer => said.push(`lift ${pointer}`),
  });
  edge.hold(1, [385, 300], 0, grip);
});

test('a finger that goes left is the drawer’s, from where it began, and the phone never hears of it', () => {
  expect(edge.move(1, [380, 301], 16)).toBe(true);
  edge.tick(17);
  expect(take()).toEqual([]);
  edge.move(1, [370, 305], 33);
  edge.move(1, [340, 340], 50);
  edge.tick(500);
  expect(edge.release()).toBe(false); // another finger is nobody's meanwhile
  expect(edge.lift(1, [300, 340], 510)).toBe(true);
  expect(take()).toEqual(['grab 385', 'pull 370', 'pull 340', 'pull 300', 'let go 510']);
  expect(edge.move(1, [200, 340], 520)).toBe(false);
});

test('a tap is the phone’s, and lasts long enough to be one', () => {
  edge.move(1, [384, 301], 20);
  expect(edge.lift(1, [384, 301], 40)).toBe(true);
  expect(take()).toEqual(['press 1 385,300']);
  expect(edge.drop(1)).toBe(true); // the browser lets go of the pointer now
  edge.tick(60);
  expect(take()).toEqual([]);
  edge.tick(90);
  expect(take()).toEqual(['move 1 384,301', 'lift 1']);
});

test('a finger that rests is the phone’s after a moment', () => {
  edge.move(1, [380, 300], 5);
  for (let now = 16; now < 120; now += 16) edge.tick(now);
  expect(take()).toEqual([]);
  edge.tick(128);
  expect(take()).toEqual(['press 1 385,300']);
  edge.tick(144);
  expect(take()).toEqual(['move 1 380,300']);
  expect(edge.move(1, [300, 300], 150)).toBe(false); // too late for the drawer
});

test('a busy page waits longer: the moves come late to it, too', () => {
  edge.tick(90);
  edge.tick(180);
  edge.move(1, [370, 300], 181);
  expect(take()).toEqual(['grab 385', 'pull 370']);
});

test.each([
  ['up', [383, 288]],
  ['down', [384, 312]],
  ['more down than left', [377, 312]],
  ['aslant', [376, 309]],
  ['to the right', [397, 300]],
] as [string, [number, number]][])('a finger that goes %s is the phone’s, pressed where it began', (_, to) => {
  expect(edge.move(1, to, 16)).toBe(true);
  expect(take()).toEqual(['press 1 385,300']);
  edge.tick(17); // a move in the same instant would read as a flick
  expect(take()).toEqual([]);
  edge.move(1, [300, 200], 20);
  edge.tick(33);
  expect(take()).toEqual(['move 1 300,200']);
  expect(edge.move(1, [250, 100], 40)).toBe(false);
});

test('a flick up that is over before it was sent still goes all the way', () => {
  edge.move(1, [384, 280], 16);
  edge.lift(1, [380, 200], 20);
  edge.tick(33);
  expect(take()).toEqual(['press 1 385,300', 'move 1 380,200', 'lift 1']);
});

test('a second finger makes the first one the phone’s', () => {
  expect(edge.release()).toBe(true);
  expect(take()).toEqual(['press 1 385,300', 'move 1 385,300']);
  expect(edge.lift(1, [385, 300], 60)).toBe(false);
});

test('a finger the browser takes away was never there', () => {
  expect(edge.drop(1)).toBe(false);
  edge.tick(500);
  expect(take()).toEqual([]);
  edge.hold(2, [385, 300], 0, grip);
  edge.move(2, [360, 300], 16);
  edge.drop(2);
  expect(take()).toEqual(['grab 385', 'pull 360', 'let go Infinity']);
});
