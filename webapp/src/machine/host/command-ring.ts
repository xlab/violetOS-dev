import type {Doorbell} from './doorbell';
import type {GuestRam} from './guest-ram';
import {
  COMMAND_HEAD,
  COMMAND_RING,
  COMMAND_TAIL,
  EVENT_HEAD,
  EVENT_RING,
  GUEST_HEADER,
  LARGE_ANSWER,
  LARGE_ANSWER_SEQ,
  SESSION,
  VSHM,
} from './layout';

export const OP = {text: 3, key: 4, launch: 5, home: 6, listApps: 7, power: 15, setSetting: 18, query: 19} as const;
/** For launch and home: leave a sleeping screen off. */
export const NO_WAKE = 1;

const COMMANDS = 128;
const COMMAND_BYTES = 512;
export const PAYLOAD_MAX = 484;
const EVENTS = 64;
const EVENT_BYTES = 256;
const EVENT_PAYLOAD_MAX = 220;
const LARGE_MAX = 32768;
const COMMAND_DONE = 1;
const LARGE = 1;
const ANSWER_WITHIN_MS = 15_000;
const encoder = new TextEncoder();

export interface Command {
  op: (typeof OP)[keyof typeof OP];
  flags?: number;
  arg0?: number;
  arg1?: number;
  /** At most 484 bytes of UTF-8. */
  text?: string;
}

export interface Answer {
  /** 0 or more: done. Else a negative Linux errno. */
  status: number;
  text: string;
}

interface Batch {
  commands: readonly Command[];
  resolve(answers: Answer[]): void;
  reject(reason: Error): void;
}

interface Flight {
  batch: Batch;
  /** By request id. */
  open: Map<number, {slot: number; index: number}>;
  answers: Answer[];
  sentAt: number;
}

/**
 * Commands to the Open Runtime and their answers (docs/specs/phone-controller.md 4).
 * One batch is under way at a time: that keeps typed text in order, and the guest has a
 * single buffer for large answers. A batch reaches the guest with one store, and the
 * guest runs it in one go. Nothing announces an answer: pass() looks for it.
 */
export class CommandRing {
  readonly #ram: GuestRam;
  readonly #bell: Doorbell;
  readonly #session: number;
  readonly #queue: Batch[] = [];
  #flight: Flight | null = null;
  #head = 0;
  #events = 0;
  #request = 0;

  constructor(ram: GuestRam, bell: Doorbell, session: number) {
    this.#ram = ram;
    this.#bell = bell;
    this.#session = session;
  }

  get ready(): boolean {
    return this.#ram.load32(GUEST_HEADER) === VSHM && this.#ram.load32(GUEST_HEADER + SESSION) === this.#session;
  }

  /** Something is queued or not yet answered. */
  get waiting(): boolean {
    return this.#flight !== null || this.#queue.length > 0;
  }

  async send(command: Command): Promise<Answer> {
    return (await this.sendBatch([command]))[0];
  }

  /** Resolves with one answer per command, refusals included. Rejects when no answer comes. */
  sendBatch(commands: readonly Command[]): Promise<Answer[]> {
    if (commands.some(({text = ''}) => encoder.encode(text).length > PAYLOAD_MAX)) return Promise.reject(new Error('That is too long.'));
    return new Promise((resolve, reject) => this.#queue.push({commands, resolve, reject}));
  }

  pass(now: number): boolean {
    if (!this.waiting) return false;
    const ready = this.ready;
    const answered = ready && this.#takeEvents();
    if (this.#flight && now - this.#flight.sentAt > ANSWER_WITHIN_MS) {
      const {batch, open} = this.#flight;
      for (const {slot} of open.values()) this.#forget(slot);
      this.#flight = null;
      batch.reject(new Error('The phone did not answer.'));
    }
    return (ready && this.#sendNext(now)) || answered;
  }

  close(reason: string): void {
    for (const batch of [...(this.#flight ? [this.#flight.batch] : []), ...this.#queue]) batch.reject(new Error(reason));
    this.#flight = null;
    this.#queue.length = 0;
  }

  #sendNext(now: number): boolean {
    const batch = this.#queue[0];
    if (this.#flight || !batch) return false;
    // Commands nobody answered may still fill the ring.
    if (((this.#head - this.#ram.load32(COMMAND_TAIL)) >>> 0) + batch.commands.length >= COMMANDS) return false;
    this.#queue.shift();
    const open: Flight['open'] = new Map();
    batch.commands.forEach((command, index) => {
      const slot = COMMAND_RING + ((this.#head + index) % COMMANDS) * COMMAND_BYTES;
      open.set(this.#write(slot, command), {slot, index});
    });
    this.#head = (this.#head + batch.commands.length) >>> 0;
    this.#ram.store32(COMMAND_HEAD, this.#head);
    this.#ram.store32(COMMAND_HEAD + 4, this.#head);
    this.#flight = {batch, open, answers: [], sentAt: now};
    this.#bell.ring('commands');
    return true;
  }

  #write(slot: number, {op, flags = 0, arg0 = 0, arg1 = 0, text = ''}: Command): number {
    const ram = this.#ram;
    const payload = encoder.encode(text);
    this.#request = (this.#request + 1) >>> 0 || 1;
    ram.fill(slot, COMMAND_BYTES);
    ram.store16(slot + 4, op);
    ram.store16(slot + 6, flags);
    ram.store32(slot + 8, arg0);
    ram.store32(slot + 12, arg1);
    ram.store16(slot + 24, payload.length);
    ram.write(slot + 28, payload);
    ram.store32(slot, this.#request);
    return this.#request;
  }

  /** A runtime that restarts goes through the last 128 slots again. Without an op that does nothing. */
  #forget(slot: number): void {
    this.#ram.store32(slot + 4, 0);
  }

  #takeEvents(): boolean {
    const ram = this.#ram;
    const head = ram.load32(EVENT_HEAD);
    const behind = (head - this.#events) | 0;
    // Below zero: the runtime restarted and counts from 0 again.
    if (behind > EVENTS || behind < 0) this.#events = (head - Math.min(head, EVENTS)) >>> 0;
    let answered = false;
    for (; this.#events !== head; this.#events = (this.#events + 1) >>> 0) {
      const event = EVENT_RING + (this.#events % EVENTS) * EVENT_BYTES;
      const command = this.#flight?.open.get(ram.load32(event + 8));
      if (!this.#flight || !command || ram.load16(event + 4) !== COMMAND_DONE) continue;
      answered = true;
      this.#forget(command.slot);
      this.#flight.open.delete(ram.load32(event + 8));
      this.#flight.answers[command.index] = this.#answer(event);
      if (this.#flight.open.size) continue;
      this.#flight.batch.resolve(this.#flight.answers);
      this.#flight = null;
    }
    return answered;
  }

  #answer(event: number): Answer {
    const ram = this.#ram;
    const status = ram.load32(event + 12) | 0;
    let body: Uint8Array;
    if (ram.load16(event + 6) & LARGE) {
      body = ram.read(LARGE_ANSWER, Math.min(ram.load32(event + 16), LARGE_MAX));
      // The next large answer replaces this one, so check after the copy.
      if (ram.load32(LARGE_ANSWER_SEQ) !== ram.load32(event + 20)) return {status: -5, text: ''};
    } else {
      body = ram.read(event + 36, Math.min(ram.load16(event + 32), EVENT_PAYLOAD_MAX));
    }
    return {status, text: new TextDecoder().decode(body)};
  }
}

/** Cuts text into payloads, between characters. */
export function textParts(text: string): string[] {
  const parts: string[] = [];
  let part = '';
  let size = 0;
  for (const character of text) {
    const bytes = encoder.encode(character).length;
    if (size + bytes > PAYLOAD_MAX) {
      parts.push(part);
      part = '';
      size = 0;
    }
    part += character;
    size += bytes;
  }
  if (part) parts.push(part);
  return parts;
}
