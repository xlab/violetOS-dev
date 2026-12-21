import type {GuestMemory, UartPort} from '../types';

/**
 * VioletOS's side of the shared pages, for tests: written from the guest's sources
 * (runtime/open/shm.rs, shm_ring.rs, resume.rs; services/display/shm_touch.rs,
 * services/audio/process.rs; system/compositor/display.rs) and not from the host's code.
 * Nothing runs by itself: step() is one pass of the phone at the given time.
 */

const BASE = 0x4000_0000;
/** Up to the page after the framebuffer. Untouched pages cost nothing. */
const SIZE = 0x398b_6000;

export interface Finger {
  slot: number;
  x: number;
  y: number;
  state: number;
}

export interface GuestCommand {
  op: number;
  flags: number;
  arg0: number;
  arg1: number;
  text: string;
}

export interface ModelApp {
  name: string;
  title: string;
}

export class ModelGuest {
  readonly memory: GuestMemory;
  readonly uart0: UartPort;
  /** Bytes the Touch service got, in order. */
  readonly serialIn: number[] = [];
  readonly touches: Finger[][] = [];
  readonly commands: GuestCommand[] = [];
  readonly settings = new Map<string, string>();
  readonly typed: string[] = [];
  apps: ModelApp[] = [
    {name: 'chess', title: 'Chess'},
    {name: 'notes', title: 'Notes'},
    {name: 'vsh', title: 'vsh'},
  ];
  running = new Set<string>();
  front = 'home';
  locked = false;
  opened = false;
  asleep = false;
  homeRuns = false;
  presents = 0;
  /** Set to make the runtime ignore commands, as one that hangs does. */
  deaf = false;
  wallClock: bigint | null = null;
  level = 8;

  readonly #u8: Uint8Array;
  readonly #view: DataView;
  readonly #i32: Int32Array;
  #serialText = '';
  #touchSession = 0;
  #touchTail = 0;
  #session = 0;
  #commandTail = 0;
  #events = 0;
  #large = 0;
  #telemetrySeq = 0;
  #resumed = 0;
  #volume = {raw: 0, since: 0, pressed: false};

  constructor(buffer = new SharedArrayBuffer(SIZE), ringBytes = 256) {
    this.memory = {buffer, offset: 0, base: BASE, size: buffer.byteLength};
    this.uart0 = {ring: new SharedArrayBuffer(8 + ringBytes), wake: {buffer: new SharedArrayBuffer(16), offset: 4}};
    this.#u8 = new Uint8Array(buffer);
    this.#view = new DataView(buffer);
    this.#i32 = new Int32Array(buffer);
  }

  get32(addr: number): number {
    return Atomics.load(this.#i32, (addr - BASE) / 4) >>> 0;
  }

  set32(addr: number, value: number): void {
    Atomics.store(this.#i32, (addr - BASE) / 4, value);
  }

  get16(addr: number): number {
    return this.#view.getUint16(addr - BASE, true);
  }

  bytes(addr: number, length: number): Uint8Array<ArrayBuffer> {
    return new Uint8Array(this.#u8.slice(addr - BASE, addr - BASE + length));
  }

  // ------------------------------------------------------------------ start

  /** Display comes up and adopts the session. */
  startDisplay(): void {
    this.#adoptTouches();
  }

  /** The Open Runtime comes up: clears its own pages, then looks at the host's headers. */
  startRuntime(): void {
    for (const [addr, length] of [
      [0x4912_8000, 0x1000],
      [0x4912_9000, 0x4000],
      [0x4913_0000, 0x1_0000],
    ])
      this.#u8.fill(0, addr - BASE, addr - BASE + length);
    this.set32(0x4922_0004, 0);
    this.set32(0x4922_0000, 0x474f_4c4f);
    if (this.get32(0x4912_4000) === 0x4d48_5356) this.set32(0x4912_8008, this.get32(0x4912_4008));
    this.set32(0x4912_800c, 1);
    this.set32(0x4912_8014, 1);
    this.set32(0x4912_8004, 1);
    this.set32(0x4912_8000, 0x4d48_5356);
    this.#session = 0;
    this.#events = 0;
    this.#large = 0;
  }

  startHome(): void {
    this.homeRuns = true;
    this.front = 'home';
    this.running.add('home');
    this.log('[open] started /apps/home as pid 100\n');
  }

  /** A change of the picture in rows y0..y1. */
  commit(y0 = 0, y1 = 1600): void {
    const record = 0x798b_5000;
    this.set32(record + 4, y0);
    this.set32(record + 8, y1);
    this.set32(record, 0x5452_4944);
    this.set32(record + 12, this.get32(record + 12) + 1);
  }

  log(text: string): void {
    const bytes = new TextEncoder().encode(text);
    const small = this.get32(0x4922_0004);
    bytes.forEach((byte, i) => (this.#u8[0x4922_0008 - BASE + ((small + i) % 4088)] = byte));
    this.set32(0x4922_0004, small + bytes.length);
    if (this.get32(0x4912_8000) !== 0x4d48_5356) return;
    const head = this.get32(0x4912_8028);
    bytes.forEach((byte, i) => (this.#u8[0x4913_0000 - BASE + ((head + i) & 32767)] = byte));
    this.set32(0x4912_8028, head + bytes.length);
  }

  // ------------------------------------------------------------------- one pass

  step(now: number): void {
    this.#takeSerial();
    this.#takeTouches();
    this.#takeClock();
    this.#sampleVolume(now);
    if (!this.deaf) this.#takeCommands();
    this.report();
  }

  /** Telemetry under its sequence lock. */
  report(): void {
    if (this.get32(0x4912_8000) !== 0x4d48_5356) return;
    const at = 0x4912_8080;
    this.#telemetrySeq += 2;
    this.set32(at, this.#telemetrySeq - 1);
    this.set32(
      at + 0x04,
      Number(this.locked) | (Number(this.opened) << 1) | (Number(this.asleep) << 4) | (Number(this.homeRuns) << 8),
    );
    this.set32(at + 0x08, 100 + [...this.running].indexOf(this.front));
    this.set32(at + 0x0c, this.running.size);
    this.set32(at + 0x14, this.presents);
    this.#fixed(at + 0x20, this.homeRuns ? this.front : 'apps');
    this.#fixed(at + 0x40, this.asleep ? 'asleep' : this.locked ? 'lock' : 'app');
    this.set32(at, this.#telemetrySeq);
  }

  #fixed(addr: number, text: string): void {
    const bytes = new Uint8Array(32);
    bytes.set(new TextEncoder().encode(text).subarray(0, 31));
    this.#u8.set(bytes, addr - BASE);
  }

  /** TinyARM's part: whole console frames for channel 0, or it would lose its place. */
  #takeSerial(): void {
    const index = new Int32Array(this.uart0.ring, 0, 2);
    const data = new Uint8Array(this.uart0.ring, 8);
    let read = Atomics.load(index, 0);
    const write = Atomics.load(index, 1);
    while (read !== write) {
      this.#serialText += String.fromCharCode(data[read]);
      read = (read + 1) % data.length;
    }
    Atomics.store(index, 0, read);
    for (;;) {
      const end = this.#serialText.indexOf('\n');
      if (end < 0) break;
      const frame = /^\x1eMTMUX1\|I\|0\|((?:[0-9a-f]{2})+)$/.exec(this.#serialText.slice(0, end));
      if (!frame) throw new Error(`not a console frame: ${JSON.stringify(this.#serialText.slice(0, end))}`);
      this.serialIn.push(...frame[1].match(/../g)!.map(hex => parseInt(hex, 16)));
      this.#serialText = this.#serialText.slice(end + 1);
    }
  }

  #adoptTouches(): boolean {
    if (this.get32(0x4900_003c) !== 0x4442_4c31) return false;
    const session = this.get32(0x4912_0008);
    if (this.get32(0x4912_0000) !== 0x4d48_5356 || this.get32(0x4912_0004) !== 1 || !session) return false;
    if (session !== this.#touchSession) {
      this.#touchSession = session;
      this.#touchTail = this.get32(0x4912_0010);
      this.set32(0x4912_2008, session);
      this.set32(0x4912_200c, this.#touchTail);
      this.set32(0x4912_2004, 1);
      this.set32(0x4912_2000, 0x4d48_5356);
    }
    return true;
  }

  #takeTouches(): void {
    if (this.get32(0x4912_2000) !== 0x4d48_5356 || !this.#adoptTouches()) return;
    const head = this.get32(0x4912_0010);
    if (((head - this.#touchTail) >>> 0) > 64) this.#touchTail = (head - 64) >>> 0;
    while (this.#touchTail !== head) {
      const frame = 0x4912_1000 + (this.#touchTail & 63) * 64;
      this.#touchTail = (this.#touchTail + 1) >>> 0;
      if (this.get32(frame) !== this.#touchTail) throw new Error(`touch frame ${this.#touchTail} says ${this.get32(frame)}`);
      this.touches.push(
        Array.from({length: Math.min(this.get16(frame + 4), 6)}, (_, i) => {
          const at = frame + 16 + i * 8;
          const [slot, state] = this.bytes(at + 4, 2);
          return {slot, state, x: this.get16(at), y: this.get16(at + 2)};
        }),
      );
      this.set32(0x4912_200c, this.#touchTail);
    }
  }

  #takeClock(): void {
    const block = this.bytes(0x4910_0f00, 64);
    const view = new DataView(block.buffer);
    const generation = view.getUint32(4, true);
    if (view.getUint32(0, true) !== 0x314d_5352 || !generation || generation === this.#resumed) return;
    if (zlibCrc(block.subarray(0, 48)) !== view.getUint32(48, true)) return;
    this.#resumed = generation;
    this.wallClock = view.getBigUint64(8, true);
    this.set32(0x4910_0f34, generation);
  }

  /** The Audio service: a level counts after 20 ms without a change. */
  #sampleVolume(now: number): void {
    this.set32(0x4920_4008, 0x3144_5541);
    const raw = this.get32(0x4920_4000) & 3;
    const key = this.#volume;
    if (raw !== key.raw) Object.assign(key, {raw, since: now});
    if (now - key.since >= 20) {
      if (raw && !key.pressed) this.level = Math.min(15, Math.max(0, this.level + (raw === 1 ? 1 : -1)));
      key.pressed = raw !== 0;
    }
    this.set32(0x4920_4010, this.level);
  }

  // ------------------------------------------------------------------- commands

  #takeCommands(): void {
    if (this.get32(0x4912_8000) !== 0x4d48_5356) return;
    const session = this.get32(0x4912_4008);
    if (this.get32(0x4912_4000) !== 0x4d48_5356 || !session) return;
    const head = this.get32(0x4912_4010);
    if (session !== this.#session) {
      this.#commandTail = this.#session ? head : Math.max(0, head - 128);
      this.#session = session;
      this.set32(0x4912_8018, this.#commandTail);
      this.set32(0x4912_8008, session);
    }
    while (this.#commandTail !== head) {
      const slot = 0x4914_0000 + (this.#commandTail & 127) * 512;
      this.#commandTail = (this.#commandTail + 1) >>> 0;
      this.set32(0x4912_8018, this.#commandTail);
      const command: GuestCommand = {
        op: this.get16(slot + 4),
        flags: this.get16(slot + 6),
        arg0: this.get32(slot + 8),
        arg1: this.get32(slot + 12),
        text: new TextDecoder().decode(this.bytes(slot + 28, Math.min(this.get16(slot + 24), 484))),
      };
      if (command.op) this.commands.push(command);
      const [status, body] = this.#run(command);
      this.answer(this.get32(slot), status, body);
    }
  }

  /** CMD_DONE. Bodies over 220 bytes go through the one large buffer. */
  answer(request: number, status: number, text: string): void {
    const body = new TextEncoder().encode(text);
    const event = 0x4912_9000 + (this.#events & 63) * 256;
    this.#u8.fill(0, event - BASE, event - BASE + 256);
    this.#events = (this.#events + 1) >>> 0;
    this.set32(event, this.#events);
    this.#view.setUint16(event + 4 - BASE, 1, true);
    this.set32(event + 8, request);
    this.set32(event + 12, status);
    if (body.length <= 220) {
      this.#view.setUint16(event + 32 - BASE, body.length, true);
      this.#u8.set(body, event + 36 - BASE);
    } else {
      this.#u8.set(body.subarray(0, 32768), 0x4913_8000 - BASE);
      this.set32(0x4912_8034, ++this.#large);
      this.#view.setUint16(event + 6 - BASE, 1, true);
      this.set32(event + 16, Math.min(body.length, 32768));
      this.set32(event + 20, this.#large);
    }
    this.set32(0x4912_801c, this.#events);
  }

  #run({op, flags, arg0, text}: GuestCommand): [status: number, body: string] {
    const refuse = (status: number, error: string): [number, string] => [status, JSON.stringify({ok: false, error})];
    const ok: [number, string] = [0, '{"ok":true}'];
    const wake = () => {
      if (!(flags & 1)) this.asleep = false;
    };
    switch (op) {
      case 3:
      case 4:
        if (this.locked) return refuse(-13, 'locked_or_covered');
        this.typed.push(op === 3 ? text : `<${arg0.toString(16)}>`);
        return ok;
      case 5:
        if (!this.apps.some(({name}) => name === text)) return refuse(-2, `/apps/${text} not found`);
        wake();
        this.running.add(text);
        this.front = text;
        return ok;
      case 6:
        wake();
        this.front = 'home';
        return ok;
      case 7:
        return [
          0,
          JSON.stringify({
            ok: true,
            fg: this.front,
            apps: [{name: 'home', title: 'Home'}, ...this.apps].map(({name, title}) => ({
              name,
              path: `/apps/${name}`,
              title,
              running: this.running.has(name),
              pid: 0,
              fg: this.front === name,
            })),
          }),
        ];
      case 15:
        if (arg0 >= 3) this.set32(0x4900_2004, arg0 - 1);
        else this.asleep = arg0 === 2 ? !this.asleep : arg0 === 1;
        return ok;
      case 18: {
        const [key, value] = text.split(' ');
        this.settings.set(key, value);
        return ok;
      }
      case 19:
        return [0, `${this.settings.get(text.slice('get '.length)) ?? ''}\n`];
      default:
        return refuse(-38, 'unknown shm opcode');
    }
  }
}

/** The usual table-driven CRC-32, so that it does not share a mistake with crc32.ts. */
function zlibCrc(bytes: Uint8Array): number {
  const table = Array.from({length: 256}, (_, n) => {
    let c = n;
    for (let k = 0; k < 8; k++) c = c & 1 ? 0xedb8_8320 ^ (c >>> 1) : c >>> 1;
    return c >>> 0;
  });
  return (bytes.reduce((crc, byte) => table[(crc ^ byte) & 0xff] ^ (crc >>> 8), 0xffff_ffff) ^ 0xffff_ffff) >>> 0;
}
