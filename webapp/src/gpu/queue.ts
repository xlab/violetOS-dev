// TinyARM's record of a device that the page serves (its docs/VIRT.md), and the split virtqueues in the phone's memory.

/** Words of the record. */
export const DEVICE_ID = 0;
export const STATUS = 1;
export const KICK = 2;
export const RESET_SEEN = 4;
export const RESETS = 5;
export const CONFIG_GENERATION = 9;
export const CONFIG = 12;
const QUEUES = 28;

export const DRIVER_OK = 4;

const NEXT = 1;
const WRITE = 2;
const INDIRECT = 4;
/** The driver's requests have three. */
const MOST_DESCRIPTORS = 1024;

export interface Ram {
  /** All of the phone's memory. */
  bytes: Uint8Array;
  /** Where the phone has it. */
  guest: number;
}

export interface Chain {
  head: number;
  /** Of what the phone wrote. */
  length: number;
  /** Of the space for the answer. */
  space: number;
  /** Pairs of an offset in `Ram.bytes` and a length: first what is read, then what is written. */
  readonly parts: number[];
  /** How many of the pairs are read. */
  reads: number;
}

export class Record {
  readonly i32: Int32Array;
  readonly u32: Uint32Array;
  readonly at: number;

  constructor(memory: SharedArrayBuffer, address: number) {
    this.i32 = new Int32Array(memory);
    this.u32 = new Uint32Array(memory);
    this.at = address / 4;
  }

  load(field: number): number {
    return Atomics.load(this.u32, this.at + field);
  }

  store(field: number, value: number): void {
    Atomics.store(this.u32, this.at + field, value >>> 0);
  }

  /** An address: they are all below 2^53. */
  address(field: number): number {
    return this.load(field) + this.load(field + 1) * 2 ** 32;
  }
}

/** Queue 0. The phone asks for no interrupt: it looks at the used ring itself. */
export class Queue {
  ready = false;
  /** Chains that made no sense. */
  bad = 0;
  #size = 0;
  #seen = 0;
  #pushed = 0;
  #desc = 0;
  #avail = 0;
  #used = 0;
  readonly #record: Record;
  readonly #ram: Ram;
  readonly #view: DataView;
  readonly #u16: Uint16Array;

  constructor(record: Record, ram: Ram) {
    const {buffer, byteOffset, byteLength} = ram.bytes;
    this.#record = record;
    this.#ram = ram;
    this.#view = new DataView(buffer, byteOffset, byteLength);
    this.#u16 = new Uint16Array(buffer, byteOffset, byteLength >>> 1);
  }

  /** Takes over what the driver has set up. False while the queue cannot be used. */
  refresh(): boolean {
    const record = this.#record;
    if (!record.load(QUEUES)) {
      this.forget();
      return false;
    }
    if (this.ready) return true;
    const size = record.load(QUEUES + 1);
    if (!size || size > 32768 || size & (size - 1)) return false;
    const desc = this.#offset(record.address(QUEUES + 2), size * 16);
    const avail = this.#offset(record.address(QUEUES + 4), 6 + size * 2);
    const used = this.#offset(record.address(QUEUES + 6), 6 + size * 8);
    if (desc < 0 || avail < 0 || used < 0 || avail & 1 || used & 3) return false;
    this.#size = size;
    this.#desc = desc;
    this.#avail = avail;
    this.#used = used;
    this.#seen = this.#pushed = 0;
    this.ready = true;
    return true;
  }

  forget(): void {
    this.ready = false;
  }

  waiting(): boolean {
    return this.ready && Atomics.load(this.#u16, (this.#avail + 2) / 2) !== this.#seen;
  }

  /** While the page works through the queue the phone need not knock. */
  quiet(on: boolean): void {
    if (this.ready) Atomics.store(this.#u16, this.#used / 2, on ? 1 : 0);
  }

  /** The next request, or null. A chain that makes no sense is given back empty. */
  take(): Chain | null {
    while (this.waiting()) {
      const head = this.#view.getUint16(this.#avail + 4 + (this.#seen & (this.#size - 1)) * 2, true);
      this.#seen = (this.#seen + 1) & 0xffff;
      const chain = this.#walk(head);
      if (chain) return chain;
      this.bad++;
      if (head < this.#size) this.give(head, 0);
    }
    return null;
  }

  /** Copies from the request, from `from` on. Returns how much there was. */
  read(chain: Chain, from: number, to: Uint8Array, length = to.length): number {
    let done = 0;
    for (let i = 0; i < chain.reads && done < length; i++) {
      const at = chain.parts[i * 2];
      const size = chain.parts[i * 2 + 1];
      if (from >= size) {
        from -= size;
        continue;
      }
      const n = Math.min(size - from, length - done);
      to.set(this.#ram.bytes.subarray(at + from, at + from + n), done);
      done += n;
      from = 0;
    }
    return done;
  }

  /** Writes into the answer, from `from` on. Returns how much there was space for. */
  write(chain: Chain, from: number, data: Uint8Array, length = data.length): number {
    let done = 0;
    for (let i = chain.reads; i < chain.parts.length / 2 && done < length; i++) {
      const at = chain.parts[i * 2];
      const size = chain.parts[i * 2 + 1];
      if (from >= size) {
        from -= size;
        continue;
      }
      const n = Math.min(size - from, length - done);
      this.#ram.bytes.set(data.subarray(done, done + n), at + from);
      done += n;
      from = 0;
    }
    return done;
  }

  give(head: number, length: number): void {
    const at = this.#used + 4 + (this.#pushed & (this.#size - 1)) * 8;
    this.#view.setUint32(at, head, true);
    this.#view.setUint32(at + 4, length, true);
    this.#pushed = (this.#pushed + 1) & 0xffff;
    Atomics.store(this.#u16, (this.#used + 2) / 2, this.#pushed);
  }

  /** Where an address of the phone is in its memory, -1 if any of it is not. */
  #offset(address: number, length: number): number {
    const at = address - this.#ram.guest;
    const size = this.#ram.bytes.length;
    return at >= 0 && length <= size && at <= size - length ? at : -1;
  }

  #walk(head: number): Chain | null {
    const view = this.#view;
    const parts: number[] = [];
    const answer: number[] = [];
    let [length, space] = [0, 0];
    let [table, entries, indirect] = [this.#desc, this.#size, false];
    let i = head;
    for (let n = 0; ; n++) {
      if (i >= entries || n > MOST_DESCRIPTORS) return null;
      const d = table + i * 16;
      const size = view.getUint32(d + 8, true);
      const flags = view.getUint16(d + 12, true);
      const next = view.getUint16(d + 14, true);
      const at = this.#offset(view.getUint32(d, true) + view.getUint32(d + 4, true) * 2 ** 32, size);
      if (at < 0) return null;
      if (flags & INDIRECT) {
        if (indirect || flags & NEXT || !size || size & 15) return null;
        [table, entries, indirect] = [at, size / 16, true];
        i = 0;
        continue;
      }
      if (flags & WRITE) {
        answer.push(at, size);
        space += size;
      } else {
        if (answer.length) return null;
        parts.push(at, size);
        length += size;
      }
      if (!(flags & NEXT)) break;
      i = next;
    }
    const reads = parts.length / 2;
    parts.push(...answer);
    return {head, length, space, parts, reads};
  }
}
