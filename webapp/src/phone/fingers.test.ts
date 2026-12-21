import {beforeEach, expect, test} from 'vitest';
import type {TouchInput, TouchState} from '../machine/types';
import {Contacts, Fingers, Pinch} from './fingers';

let sent: [slot: number, x: number, y: number, state: TouchState][];
let lifted: number;
let contacts: Contacts;
let fingers: Fingers;
const take = () => sent.splice(0);

beforeEach(() => {
  sent = [];
  lifted = 0;
  const touch: TouchInput = {
    contact: (...contact) => void sent.push(contact),
    liftAll: () => void lifted++,
  };
  contacts = new Contacts({touch});
  fingers = new Fingers(contacts);
});

test('sends one move per frame, and the last one before the finger lifts', () => {
  fingers.press(1, [10, 10], false);
  fingers.move(1, [20, 20], false);
  fingers.move(1, [30, 30], false);
  expect(take()).toEqual([[0, 10, 10, 1]]);
  contacts.flush();
  contacts.flush();
  expect(take()).toEqual([[0, 30, 30, 2]]);
  fingers.move(1, [40, 40], false);
  fingers.lift(1);
  contacts.flush();
  expect(take()).toEqual([[0, 40, 40, 2], [0, 40, 40, 3]]);
});

test('a freed slot is used again while other fingers stay down', () => {
  fingers.press(7, [1, 1], false);
  fingers.press(8, [2, 2], false);
  fingers.press(9, [3, 3], false);
  fingers.lift(8);
  fingers.press(10, [4, 4], false);
  expect(take().map(([slot, , , state]) => [slot, state])).toEqual([[0, 1], [1, 1], [2, 1], [1, 3], [1, 1]]);
});

test('a seventh finger is ignored to its end', () => {
  for (let id = 0; id < 6; id++) expect(fingers.press(id, [id, id], false)).toBe(true);
  take();
  expect(fingers.press(6, [6, 6], false)).toBe(false);
  fingers.move(6, [60, 60], false);
  fingers.lift(6);
  contacts.flush();
  expect(take()).toEqual([]);
});

test('Option adds a mirrored finger, also halfway through a drag', () => {
  fingers.press(1, [100, 200], true);
  expect(take()).toEqual([[0, 100, 200, 1], [1, 619, 1399, 1]]);
  fingers.move(1, [110, 210], true);
  contacts.flush();
  expect(take()).toEqual([[0, 110, 210, 2], [1, 609, 1389, 2]]);
  fingers.move(1, [120, 220], false);
  contacts.flush();
  expect(take()).toEqual([[1, 599, 1379, 2], [1, 599, 1379, 3], [0, 120, 220, 2]]);
  fingers.move(1, [120, 220], true);
  fingers.lift(1);
  expect(take()).toEqual([[1, 599, 1379, 1], [1, 599, 1379, 3], [0, 120, 220, 3]]);
});

test('after liftAll nothing that was down can move or lift', () => {
  fingers.press(1, [10, 10], true);
  fingers.move(1, [20, 20], true);
  take();
  fingers.liftAll();
  fingers.move(1, [30, 30], true);
  fingers.lift(1);
  contacts.flush();
  expect(take()).toEqual([]);
  expect(lifted).toBe(1);
  expect(fingers.any).toBe(false);
});

test('a pinch starts at the resting gap, stops at its limits and turns round there at once', () => {
  const pinch = new Pinch(contacts);
  pinch.zoom(1.5, 0);
  contacts.flush();
  expect(take()).toEqual([[0, 360, 580, 1], [1, 360, 1020, 1], [0, 360, 470, 2], [1, 360, 1130, 2]]);
  pinch.zoom(100, 10);
  contacts.flush();
  expect(take()).toEqual([[0, 360, 120, 2], [1, 360, 1480, 2]]);
  pinch.zoom(0.5, 20);
  contacts.flush();
  expect(take()).toEqual([[0, 360, 460, 2], [1, 360, 1140, 2]]);
  pinch.tick(100);
  expect(take()).toEqual([]);
  pinch.tick(170);
  pinch.tick(400);
  expect(take()).toEqual([[0, 360, 460, 3], [1, 360, 1140, 3]]);
});
