import {GuestRam} from './guest-ram';
import {NET} from './layout';

/** The phone's side of the socket pages, for tests: runtime/open/net.rs line by
 *  line, so that the relay is judged by the rules it has to meet. */

export const CONNECT = 1;
export const UDP = 3;
export const LISTEN = 4;
export const ACCEPT = 5;

export const CONNECTING = 1;
export const OPEN = 2;
export const PEER_CLOSED = 3;
export const FAILED = 4;

const TX = 8192;
const RX = 16384;

/** Only the part of guest RAM that the host services touch. */
export function testRam(): GuestRam {
  const [base, size] = [0x4910_0000, 0x40_0000];
  return new GuestRam({buffer: new SharedArrayBuffer(size), offset: 0, base, size});
}

export class PhoneSockets {
  readonly #ram: GuestRam;

  constructor(ram: GuestRam) {
    this.#ram = ram;
  }

  online(): number {
    const word = (i: number) => this.#ram.load32(NET + i * 4);
    return word(0) === 0x3254454e && word(3) === TX && word(4) === RX && word(2) >= 32 ? word(1) : 0;
  }

  open(slot: number, command: number, {name = '', address = 0, port = 0} = {}): PhoneSocket {
    return new PhoneSocket(this.#ram, slot).open(command, name, address, port);
  }
}

export class PhoneSocket {
  readonly #ram: GuestRam;
  readonly #slot: number;

  constructor(ram: GuestRam, slot: number) {
    this.#ram = ram;
    this.#slot = slot;
  }

  get(word: number): number {
    return this.#ram.load32(NET + 0x1000 + this.#slot * 512 + word * 4);
  }

  set(word: number, value: number): void {
    this.#ram.store32(NET + 0x1000 + this.#slot * 512 + word * 4, value);
  }

  get #tx(): number {
    return NET + (this.#slot < 9 ? 0x5000 + this.#slot * 0x6000 : 0x43000 + (this.#slot - 9) * 0x6000);
  }

  get #taken(): boolean {
    return this.get(0) === this.get(2);
  }

  open(command: number, name: string, address: number, port: number): this {
    const field = new Uint8Array(256);
    field.set(new TextEncoder().encode(name));
    this.#ram.write(NET + 0x1000 + this.#slot * 512 + 64, field);
    this.set(5, address);
    this.set(6, port);
    for (const word of [7, 10, 11]) this.set(word, 0);
    this.set(3, CONNECTING);
    this.set(4, 0);
    this.set(1, command);
    this.set(0, this.get(0) + 1);
    return this;
  }

  close(): void {
    this.set(1, 2);
    this.set(0, this.get(0) + 1);
  }

  /** [state, errno] */
  state(): [number, number] {
    return this.#taken ? [this.get(3), this.get(4)] : [CONNECTING, 0];
  }

  unsent(): number {
    return (this.get(7) - this.get(8)) >>> 0;
  }

  send(data: Uint8Array): number {
    const sent = this.#taken ? this.get(8) : 0;
    const head = this.get(7);
    const count = Math.min(Math.max(0, TX - ((head - sent) >>> 0)), data.length);
    for (let i = 0; i < count; i++) this.#ram.write(this.#tx + ((head + i) % TX), data.subarray(i, i + 1));
    this.set(7, head + count);
    return count;
  }

  shutdownSend(): void {
    this.set(11, 1);
  }

  ready(): number {
    return this.#taken ? Math.min((this.get(9) - this.get(10)) >>> 0, RX) : 0;
  }

  receive(max = RX): Uint8Array {
    const count = Math.min(this.ready(), max);
    const bytes = this.#peek(0, count);
    this.set(10, this.get(10) + count);
    return bytes;
  }

  sendDatagram(name: string, address: number, port: number, data: Uint8Array): boolean {
    const host = new TextEncoder().encode(name);
    const frame = new Uint8Array(9 + host.length + data.length);
    const view = new DataView(frame.buffer);
    view.setUint16(0, frame.length - 2, true);
    view.setUint32(2, address, true);
    view.setUint16(6, port, true);
    frame[8] = host.length;
    frame.set(host, 9);
    frame.set(data, 9 + host.length);
    return this.send(frame) === frame.length;
  }

  receiveDatagram(): {address: number; port: number; data: Uint8Array} | null {
    const ready = this.ready();
    if (ready < 2) return null;
    const [low, high] = this.#peek(0, 2);
    const body = low | (high << 8);
    if (ready < body + 2 || body < 7) return null;
    const frame = this.#peek(0, body + 2);
    const view = new DataView(frame.buffer);
    this.set(10, this.get(10) + body + 2);
    return {address: view.getUint32(2, true), port: view.getUint16(6, true), data: frame.slice(9 + frame[8])};
  }

  #peek(from: number, count: number): Uint8Array {
    const bytes = new Uint8Array(count);
    const tail = this.get(10);
    for (let i = 0; i < count; i++) bytes[i] = this.#ram.read(this.#tx + TX + ((tail + from + i) % RX), 1)[0];
    return bytes;
  }
}
