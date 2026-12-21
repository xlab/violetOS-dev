// @vitest-environment node
import {expect, test} from 'vitest';
import {KeptLog} from './kept-log';

test('replays the end in whole lines, then follows without a gap', () => {
  const log = new KeptLog();
  const line = (i: number) => `line ${i} ${'.'.repeat(90)}\n`;
  for (let i = 0; i < 10_000; i++) log.append(line(i));
  let seen = '';
  const stop = log.follow(text => (seen += text));
  expect(seen.length).toBeGreaterThan(200 * 1024);
  expect(seen.length).toBeLessThan(330 * 1024);
  expect(seen).toMatch(/^line \d+ /);
  log.append(line(10_000));
  expect(seen.endsWith(line(9999) + line(10_000))).toBe(true);
  stop();
  log.append('unseen');
  expect(seen.endsWith('unseen')).toBe(false);
});

test('cuts a stream that has no lines', () => {
  const log = new KeptLog();
  log.append('x'.repeat(1_000_000));
  log.follow(text => expect(text.length).toBe(256 * 1024));
});
