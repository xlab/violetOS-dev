// @vitest-environment node
import {expect, test} from 'vitest';
import {aheadOfCity, cityFor} from './cities';

const JANUARY = Date.UTC(2027, 0, 15);
const JULY = Date.UTC(2027, 6, 15);

test.each([
  ['Europe/Berlin', 15],
  ['America/New_York', 4],
  ['Europe/Rome', 14], // Paris: same offset and summer time
  ['Asia/Calcutta', 18], // an old name of Asia/Kolkata
  ['Europe/Lisbon', 13],
  ['America/Phoenix', 8], // Denver in winter; no summer time anywhere at -7
  ['Asia/Seoul', 16],
  ['Pacific/Auckland', 17], // nothing at +13: Sydney is closest
])('%s in January', (zone, city) => expect(cityFor(zone, JANUARY)).toBe(city));

test('prefers the present offset over the one in half a year', () => {
  expect(cityFor('America/Phoenix', JULY)).toBe(0); // -7 is San Francisco's summer time
});

test('knows how wrong the closest clock is', () => {
  expect(aheadOfCity('Asia/Dubai', cityFor('Asia/Dubai', JANUARY), JANUARY)).toBe(-90 * 60_000); // Mumbai
  expect(aheadOfCity('Asia/Seoul', 16, JANUARY)).toBe(0);
});

test('UTC is a zone too', () => expect(cityFor('UTC', JANUARY)).toBe(13));
