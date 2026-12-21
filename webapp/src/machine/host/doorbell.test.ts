// @vitest-environment node
import {expect, test} from 'vitest';
import {Doorbell} from './doorbell';

function port(bytes: number) {
  const ring = new SharedArrayBuffer(8 + bytes);
  const memory = new SharedArrayBuffer(64);
  const index = new Int32Array(ring, 0, 2);
  const data = new Uint8Array(ring, 8);
  return {
    uart: {ring, wake: {buffer: memory, offset: 12}},
    wakes: () => new Int32Array(memory)[3],
    /** Reads everything, as the VM does. */
    take() {
      let text = '';
      for (let at = index[0]; at !== index[1]; at = (at + 1) % bytes) text += String.fromCharCode(data[at]);
      index[0] = index[1];
      return text;
    },
  };
}

test('waits for room for a whole frame and then rings once for all', () => {
  const {uart, take, wakes} = port(40); // two frames of 17 bytes, not three
  const bell = new Doorbell(uart);
  for (let i = 0; i < 5; i++) bell.ring('touch');
  bell.ring('commands');
  expect(wakes()).toBe(2);
  expect(take()).toBe('\x1eMTMUX1|I|0|5a5a\n'.repeat(2));
  bell.flush();
  bell.flush();
  expect(take()).toBe('\x1eMTMUX1|I|0|5a5aa5a5\n');
  expect(wakes()).toBe(3);
});

test('fills the ring up to the last free byte and goes round it', () => {
  const {uart, take} = port(18);
  const bell = new Doorbell(uart);
  for (let i = 0; i < 20; i++) {
    bell.ring('commands');
    expect(take()).toBe('\x1eMTMUX1|I|0|a5a5\n');
  }
  const small = port(17);
  new Doorbell(small.uart).ring('touch');
  expect(small.take()).toBe(''); // full would look like empty
});
