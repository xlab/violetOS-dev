import type {GuestRam} from './guest-ram';
import {BOOT_LOG, GUEST_HEADER, LOG_HEAD, LOG_RING, OLOG, VSHM} from './layout';

/**
 * The Open Runtime's log. The runtime writes every line to two rings, a large one in the
 * VSHM window and a small one that needs no VSHM, and counts bytes the same way in both.
 */
export class RuntimeLog {
  readonly #ram: GuestRam;
  #tail = 0;
  #decoder = new TextDecoder();

  constructor(ram: GuestRam) {
    this.#ram = ram;
  }

  /** What was written since the last call, or ''. */
  read(): string {
    const ring = this.#ring();
    if (!ring) return '';
    const head = this.#ram.load32(ring.head);
    if (head === this.#tail) return '';
    if (head < this.#tail) {
      // The runtime restarted.
      this.#tail = 0;
      this.#decoder = new TextDecoder();
    }
    const from = Math.max(this.#tail, head - ring.size);
    const bytes = new Uint8Array(head - from);
    const at = from % ring.size;
    const first = Math.min(bytes.length, ring.size - at);
    bytes.set(this.#ram.read(ring.data + at, first));
    bytes.set(this.#ram.read(ring.data, bytes.length - first), first);
    // The runtime may have gone round the ring while we copied.
    const lost = Math.max(0, this.#ram.load32(ring.head) - ring.size - from);
    this.#tail = head;
    return this.#decoder.decode(bytes.subarray(Math.min(lost, bytes.length)), {stream: true});
  }

  #ring(): {head: number; data: number; size: number} | null {
    if (this.#ram.load32(GUEST_HEADER) === VSHM) return {head: LOG_HEAD, data: LOG_RING, size: 32768};
    if (this.#ram.load32(BOOT_LOG) === OLOG) return {head: BOOT_LOG + 4, data: BOOT_LOG + 8, size: 4088};
    return null;
  }
}
