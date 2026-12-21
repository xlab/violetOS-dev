// @vitest-environment node
import {pbkdf2Sync} from 'node:crypto';
import {crc32 as zlibCrc32} from 'node:zlib';
import {expect, test} from 'vitest';
import {bootWords, NETWORKS} from './boot-words';

const words = new Map(bootWords({session: 0x1234_5678, battery: 85}));

function bytesAt(addr: number, length: number): Buffer {
  const out = Buffer.alloc(length);
  for (let at = 0; at < length; at += 4) out.writeUInt32LE(words.get(addr + at) ?? 0, at);
  return out;
}

test('announces the session in both VSHM headers and chooses ring touches', () => {
  for (const header of [0x4912_0000, 0x4912_4000]) {
    expect(bytesAt(header, 4).toString()).toBe('VSHM');
    expect(words.get(header + 4)).toBe(1);
    expect(words.get(header + 8)).toBe(0x1234_5678);
    expect(words.has(header + 16)).toBe(false); // no touch and no command yet
  }
  expect(words.get(0x4900_003c)).toBe(0x4442_4c31);
  expect(words.has(0x4900_5000)).toBe(false); // a frame bell without a UART1 stops Display
  expect(words.get(0x4900_2000)).toBe(85);
});

test('writes every address once, aligned and not zero', () => {
  const list = bootWords({session: 1, battery: 0});
  expect(new Set(list.map(([addr]) => addr)).size).toBe(list.length);
  for (const [addr, value] of list) expect([addr % 4, value !== 0]).toEqual([0, true]);
});

test('lists the networks as tools/run.py does', () => {
  NETWORKS.forEach(({name, key}, i) => {
    const record = bytesAt(0x4900_1100 + i * 20, 20);
    expect(record.readUInt32LE(0)).toBe(zlibCrc32(name));
    expect(record.subarray(4).toString()).toBe(name.padEnd(16, '\0'));
    if (key) {
      const pmk = pbkdf2Sync('violet-home', name, 4096, 32, 'sha1');
      expect(bytesAt(0x4900_1200 + i * 36, 36)).toEqual(Buffer.concat([Buffer.from([1, 0, 0, 0]), pmk]));
    }
  });
});
