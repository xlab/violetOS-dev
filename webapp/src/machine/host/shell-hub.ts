import type {ShellPhase} from '../types';
import {ShellLaunchError} from './phone';
import type {ConnSink, Endpoint} from './service';

export const SHELL_ENDPOINT = 'shell.violet:7681';

export interface ShellHubOptions {
  /** Starts /apps/vsh on the phone, then puts Home back in front. */
  launch(): Promise<void>;
  onPhase(phase: ShellPhase): void;
  log(line: string): void;
  /** `open NAME`, `open ADDRESS` or `home`: the phone lets no app in the background do it. Gives 'ok', or why not. */
  onHostRequest(text: string): Promise<string>;
}

/** Joins the phone's one shell connection to any number of panes. */
export interface ShellHub {
  /** For the net relay, under SHELL_ENDPOINT. */
  endpoint: Endpoint;
  /** The other end is a pane-transport.ts on the page. */
  attach(port: MessagePort): void;
  /** Home runs: the shell can be launched (again). */
  phoneReady(): void;
  /** About once a second: liveness, relaunch. */
  tick(now: number): void;
  close(): void;
}

/** What a pane's port carries. `use` counts the pane's connects, so that what is
 *  still on its way for an earlier one can be told apart. */
export type ToPane =
  | {type: 'data'; use: number; bytes: Uint8Array}
  | {type: 'exit'; use: number; code: number | null; message: string}
  /** Trouble; the pane goes on waiting for the shell. */
  | {type: 'problem'; use: number; message: string};

export type FromPane =
  /** With a command the phone runs that one line and exits; without, a session. */
  | {type: 'open'; use: number; cols: number; rows: number; term: string; command: string}
  | {type: 'input'; bytes: Uint8Array}
  | {type: 'resize'; cols: number; rows: number}
  | {type: 'drawn'; use: number; count: number}
  | {type: 'close'};

const HELLO = 0x01;
const OPEN = 0x02;
const OPENED = 0x03;
const DATA = 0x04;
const RESIZE = 0x05;
const CLOSE = 0x07;
const EXIT = 0x08;
const CREDIT = 0x0a;
const HOSTREQ = 0x0b;

const MAGIC = 0x3148_5356; // 'VSH1'
const VERSION = 1;
const HEADER = 8;
const MAX_PAYLOAD = 4096;
const INPUT_FRAME = 1024;
const MAX_PANE = 65535;

const KEPT_INPUT = 64 * 1024;
const CREDIT_STEP = 16 * 1024;

/** The phone sends a PING every 2 s of its own time. */
const SILENCE_MS = 15_000;
/** A longer gap between ticks means that this thread slept, and the phone with it. */
const SLEPT_MS = 5_000;
const LAUNCH_EVERY_MS = 15_000;
/** A shell that lost its connection dials again by itself after 2 s. */
const REDIAL_MS = 5_000;

export function createShellHub({launch, onPhase, log, onHostRequest}: ShellHubOptions): ShellHub {
  /** Only a connection that said HELLO. */
  let link: Link | null = null;
  const waiting = new Set<Pane>();
  let phase: ShellPhase = 'waiting';
  let phoneUp = false;
  /** Launch once without a pane that asks: the first one then opens at once. */
  let due = false;
  let ticked = 0;
  let launchAt = 0;
  let problem = '';

  function setPhase(next: ShellPhase) {
    if (next === phase) return;
    phase = next;
    onPhase(next);
  }

  function ended(old: Link, message: string) {
    log(`shell: ${message}`);
    if (old !== link) return;
    link = null;
    problem = '';
    due = true;
    launchAt = ticked + REDIAL_MS;
    setPhase('lost');
  }

  function greeted(next: Link, banner: string) {
    link?.end('The shell on the phone started again.');
    link = next;
    problem = '';
    log(`shell: connected: ${banner}`);
    for (const pane of waiting) next.open(pane);
    waiting.clear();
    setPhase('connected');
  }

  async function start() {
    problem = 'The shell started, but it does not answer.';
    try {
      await launch();
    } catch (error) {
      problem = error instanceof Error ? error.message : String(error);
      log(`shell: ${problem}`);
      if (!(error instanceof ShellLaunchError && error.missing)) return;
      setPhase('missing');
      for (const pane of waiting) pane.end(null, NO_SHELL);
      waiting.clear();
    }
  }

  function enter(pane: Pane) {
    if (link) link.open(pane);
    else if (phase === 'missing') pane.end(null, NO_SHELL);
    else waiting.add(pane);
  }

  return {
    endpoint: sink => {
      const next = new Link(sink, {
        greeted: banner => greeted(next, banner),
        ended: message => ended(next, message),
        hostRequest: onHostRequest,
      });
      return {
        onData: bytes => {
          next.receive(bytes);
          return bytes.length;
        },
        onEnd: () => next.end('The shell on the phone went away.'),
      };
    },
    attach(port) {
      let pane: Pane | null = null;
      const leave = () => {
        if (pane) waiting.delete(pane);
        pane?.leave();
      };
      port.onmessage = ({data: message}: MessageEvent<FromPane>) => {
        if (message.type === 'open') {
          leave();
          pane = new Pane(port, message);
          enter(pane);
        } else if (message.type === 'close') leave();
        else pane?.handle(message);
      };
    },
    phoneReady() {
      phoneUp = true;
      due = true;
      problem = '';
      launchAt = 0;
      if (phase === 'missing') setPhase('waiting');
    },
    tick(now) {
      const slept = now - ticked > SLEPT_MS;
      ticked = now;
      if (link?.silent(now, slept)) link.end('The shell on the phone stopped answering.');
      if (link || !phoneUp || !(due || waiting.size) || now < launchAt) return;
      due = false;
      launchAt = now + LAUNCH_EVERY_MS;
      if (problem) for (const pane of waiting) pane.tell(problem);
      void start();
    },
    close() {
      link?.end('The phone was turned off.');
      for (const pane of waiting) pane.end(null, 'The phone was turned off.');
      waiting.clear();
    },
  };
}

const NO_SHELL = 'This phone has no shell.';

type Send = (type: number, payload?: Uint8Array) => void;

interface LinkEvents {
  greeted(banner: string): void;
  /** Once, and not after a request alone. Its panes have been told. */
  ended(message: string): void;
  hostRequest(text: string): Promise<string>;
}

/** One connection from the phone: its frames (docs/specs/shell.md 8.3) and the panes on it. */
class Link {
  readonly #sink: ConnSink;
  readonly #events: LinkEvents;
  /** Also panes the page closed: their numbers are free after EXIT. */
  readonly #panes = new Map<number, Pane>();
  #lastPane = 0;
  #held = new Uint8Array();
  #greeted = false;
  #asked = false;
  #over = false;
  #heard = true;
  #heardAt = 0;

  constructor(sink: ConnSink, events: LinkEvents) {
    this.#sink = sink;
    this.#events = events;
  }

  receive(bytes: Uint8Array): void {
    this.#heard = true;
    const all = new Uint8Array(this.#held.length + bytes.length);
    all.set(this.#held);
    all.set(bytes, this.#held.length);
    const view = new DataView(all.buffer);
    let at = 0;
    while (!this.#over && all.length - at >= HEADER) {
      const size = view.getUint32(at + 4, true);
      if (size > MAX_PAYLOAD) return this.end(`The phone sent a frame of ${size} bytes.`);
      const next = at + HEADER + size;
      if (next > all.length) break;
      this.#frame(all[at], view.getUint16(at + 2, true), all.slice(at + HEADER, next));
      at = next;
    }
    this.#held = all.slice(at);
  }

  /** Whether nothing came for too long. */
  silent(now: number, slept: boolean): boolean {
    if (this.#heard || slept) {
      this.#heard = false;
      this.#heardAt = now;
    }
    return now - this.#heardAt > SILENCE_MS;
  }

  open(pane: Pane): void {
    do this.#lastPane = (this.#lastPane % MAX_PANE) + 1;
    while (this.#panes.has(this.#lastPane));
    const id = this.#lastPane;
    this.#panes.set(id, pane);
    pane.begin((type, payload) => this.#send(type, id, payload));
  }

  end(message: string): void {
    if (this.#over) return;
    this.#over = true;
    this.#sink.end();
    for (const pane of this.#panes.values()) pane.end(null, message);
    if (!this.#asked) this.#events.ended(message);
  }

  #send(type: number, pane: number, payload: Uint8Array = new Uint8Array()): void {
    if (this.#over) return;
    const frame = new Uint8Array(HEADER + payload.length);
    const view = new DataView(frame.buffer);
    frame[0] = type;
    view.setUint16(2, pane, true);
    view.setUint32(4, payload.length, true);
    frame.set(payload, HEADER);
    this.#sink.send(frame);
  }

  #frame(type: number, id: number, payload: Uint8Array): void {
    if (this.#asked) return;
    if (type === HELLO) return this.#hello(payload);
    if (!this.#greeted && type === HOSTREQ) return void this.#answer(payload);
    if (!this.#greeted) return this.end('Something else than the shell called.');
    const pane = this.#panes.get(id);
    switch (type) {
      case OPENED: {
        const errno = number(payload);
        if (!errno) pane?.opened();
        else {
          this.#panes.delete(id);
          pane?.end(null, `The phone could not open a pane (error ${errno}).`);
        }
        break;
      }
      case DATA:
        pane?.show(payload);
        break;
      case EXIT: {
        this.#panes.delete(id);
        const status = number(payload) | 0;
        pane?.end(status, status > 128 ? `Ended by signal ${status - 128}.` : `Ended with status ${status}.`);
        break;
      }
      case HOSTREQ:
        void this.#events.hostRequest(new TextDecoder().decode(payload));
    }
  }

  /** A shell that a program started has no panes: it calls with one request, and waits for the answer. */
  async #answer(request: Uint8Array): Promise<void> {
    this.#asked = true;
    const answer = await this.#events.hostRequest(new TextDecoder().decode(request));
    this.#send(HOSTREQ, 0, new TextEncoder().encode(answer).subarray(0, MAX_PAYLOAD));
    this.end('');
  }

  #hello(payload: Uint8Array): void {
    if (this.#greeted) return;
    const version = payload.length < 12 || number(payload) !== MAGIC ? 0 : payload[4] | (payload[5] << 8);
    if (version !== VERSION)
      return this.end(version ? `The shell on the phone speaks version ${version}, not ${VERSION}.` : 'Something else than the shell called.');
    this.#greeted = true;
    const answer = new Uint8Array(12);
    new DataView(answer.buffer).setUint32(0, MAGIC, true);
    answer[4] = VERSION;
    this.#send(HELLO, 0, answer);
    this.#events.greeted(new TextDecoder().decode(payload.subarray(12)));
  }
}

/** One connect() of a pane, from the page's request to its exit. */
class Pane {
  readonly #port: MessagePort;
  readonly #request: Extract<FromPane, {type: 'open'}>;
  #size: Uint8Array;
  #send: Send | null = null;
  #opened = false;
  #over = false;
  #resized = false;
  /** Typed before the phone opened the pane. */
  #kept: Uint8Array[] = [];
  #keptBytes = 0;
  #undrawn = 0;
  #owed = 0;
  #told = '';

  constructor(port: MessagePort, request: Extract<FromPane, {type: 'open'}>) {
    this.#port = port;
    this.#request = request;
    this.#size = sizeOf(request);
  }

  begin(send: Send): void {
    const {term, command} = this.#request;
    this.#send = send;
    send(OPEN, joined([this.#size, counted(term), command ? counted(command) : new Uint8Array()]));
  }

  opened(): void {
    this.#opened = true;
    if (this.#over) return;
    if (this.#resized) this.#send?.(RESIZE, this.#size);
    for (const bytes of this.#kept.splice(0)) this.#type(bytes);
  }

  show(bytes: Uint8Array): void {
    if (this.#over) return;
    this.#undrawn += bytes.length;
    this.#post({type: 'data', use: this.#request.use, bytes}, [bytes.buffer as ArrayBuffer]);
  }

  tell(message: string): void {
    if (message === this.#told) return;
    this.#told = message;
    this.#post({type: 'problem', use: this.#request.use, message});
  }

  end(code: number | null, message: string): void {
    if (this.#over) return;
    this.#over = true;
    this.#post({type: 'exit', use: this.#request.use, code, message});
  }

  /** The page closed it. */
  leave(): void {
    if (this.#over) return;
    this.#over = true;
    this.#send?.(CLOSE);
  }

  handle(message: Exclude<FromPane, {type: 'open' | 'close'}>): void {
    if (this.#over) return;
    switch (message.type) {
      case 'input':
        return this.#type(message.bytes);
      case 'resize':
        this.#size = sizeOf(message);
        this.#resized = true;
        if (this.#opened) this.#send?.(RESIZE, this.#size);
        return;
      case 'drawn':
        if (message.use === this.#request.use) this.#drawn(message.count);
    }
  }

  #type(bytes: Uint8Array): void {
    if (this.#opened) {
      for (let at = 0; at < bytes.length; at += INPUT_FRAME) this.#send?.(DATA, bytes.subarray(at, at + INPUT_FRAME));
    } else if (this.#keptBytes + bytes.length <= KEPT_INPUT) {
      this.#kept.push(bytes);
      this.#keptBytes += bytes.length;
    }
  }

  /** The phone stops a pane that has 128 KiB on the way: give back what was drawn
   *  in steps, and all of it when nothing is left to draw. */
  #drawn(count: number): void {
    this.#undrawn -= count;
    this.#owed += count;
    if (this.#owed < CREDIT_STEP && this.#undrawn > 0) return;
    const credit = new Uint8Array(4);
    new DataView(credit.buffer).setUint32(0, this.#owed, true);
    this.#owed = 0;
    this.#send?.(CREDIT, credit);
  }

  #post(message: ToPane, transfer: Transferable[] = []): void {
    this.#port.postMessage(message, transfer);
  }
}

function sizeOf({cols, rows}: {cols: number; rows: number}): Uint8Array {
  return new Uint8Array([cols, cols >> 8, rows, rows >> 8]);
}

/** Text in UTF-8 behind its length. */
function counted(text: string): Uint8Array {
  const bytes = new TextEncoder().encode(text);
  return joined([new Uint8Array([bytes.length, bytes.length >> 8]), bytes]);
}

function joined(parts: Uint8Array[]): Uint8Array {
  const all = new Uint8Array(parts.reduce((length, part) => length + part.length, 0));
  let at = 0;
  for (const part of parts) {
    all.set(part, at);
    at += part.length;
  }
  return all;
}

/** The u32 a payload begins with. */
function number(payload: Uint8Array): number {
  return payload.length < 4 ? 0 : new DataView(payload.buffer, payload.byteOffset).getUint32(0, true);
}
