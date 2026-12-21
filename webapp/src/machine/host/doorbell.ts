import type {UartPort} from '../types';

/** The byte that makes the phone's Touch service wake Display or the Open Runtime. */
const BELLS = {touch: 0x5a, commands: 0xa5};
const INDEX_BYTES = 8;

/**
 * The only writer of UART0's input. The ring carries TinyARM console frames, so a bell is
 * `\x1eMTMUX1|I|0|5a5a\n`: two bytes, because a real PL011 interrupts at two.
 * A bell only says "look at your ring", so any number of unsent ones become one.
 */
export class Doorbell {
  readonly #index: Int32Array;
  readonly #ring: Uint8Array;
  readonly #wake: Int32Array;
  readonly #due = new Set<keyof typeof BELLS>();

  constructor({ring, wake}: UartPort) {
    this.#index = new Int32Array(ring, 0, 2);
    this.#ring = new Uint8Array(ring, INDEX_BYTES);
    this.#wake = new Int32Array(wake.buffer, wake.offset, 1);
  }

  ring(bell: keyof typeof BELLS): void {
    this.#due.add(bell);
    this.flush();
  }

  /** Sends what waits for room. A frame goes in whole or not at all. */
  flush(): void {
    if (!this.#due.size) return;
    const hex = [...this.#due].map(bell => BELLS[bell].toString(16).repeat(2)).join('');
    const frame = new TextEncoder().encode(`\x1eMTMUX1|I|0|${hex}\n`);
    const size = this.#ring.length;
    const write = Atomics.load(this.#index, 1);
    const used = (write - Atomics.load(this.#index, 0) + size) % size;
    // Equal indices mean empty, so one byte always stays free.
    if (frame.length > size - 1 - used) return;
    frame.forEach((byte, i) => (this.#ring[(write + i) % size] = byte));
    Atomics.store(this.#index, 1, (write + frame.length) % size);
    Atomics.add(this.#wake, 0, 1);
    Atomics.notify(this.#wake, 0);
    this.#due.clear();
  }
}
