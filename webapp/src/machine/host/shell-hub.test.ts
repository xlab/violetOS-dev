// @vitest-environment node
import {afterEach, beforeEach, describe, expect, it, vi} from 'vitest';
import {createPaneTransport, runCommand} from '../pane-transport';
import type {ShellPhase} from '../types';
import {createNetRelay} from './net-relay';
import {ShellLaunchError} from './phone';
import {CONNECT, PhoneSockets, testRam} from './phone-sockets.testing';
import type {Conn} from './service';
import {createShellHub, SHELL_ENDPOINT, type ShellHub} from './shell-hub';

const HELLO = 1;
const OPEN = 2;
const OPENED = 3;
const DATA = 4;
const RESIZE = 5;
const CLOSE = 7;
const EXIT = 8;
const PING = 9;
const CREDIT = 10;
const HOSTREQ = 11;

const utf8 = (text: string) => new TextEncoder().encode(text);
const u32 = (...values: number[]) => new Uint8Array(Uint32Array.from(values).buffer);
const hello = (version = 1) => new Uint8Array([...utf8('VSH1'), version, 0, 0, 0, ...u32(100), ...utf8('VioletOS')]);
const frame = (type: number, pane: number, payload: Uint8Array) =>
  new Uint8Array([type, 0, pane, pane >> 8, ...u32(payload.length), ...payload]);

interface Frame {
  type: number;
  pane: number;
  payload: Uint8Array;
}

/** The shell's end of the connection: what vsh sends and what it got. */
class FakeShell {
  frames: Frame[] = [];
  ended = false;
  #conn: Conn;
  #bytes: number[] = [];

  constructor(hub: ShellHub) {
    this.#conn = hub.endpoint({queued: 0, send: bytes => this.receive(bytes), end: () => void (this.ended = true)});
  }

  receive(bytes: Uint8Array) {
    this.#bytes.push(...bytes);
    while (this.#bytes.length >= 8) {
      const size = this.#bytes[4] | (this.#bytes[5] << 8);
      expect(this.#bytes[6] | this.#bytes[7] | this.#bytes[1]).toBe(0);
      if (this.#bytes.length < 8 + size) return;
      const [type, , low, high] = this.#bytes;
      this.frames.push({type, pane: low | (high << 8), payload: Uint8Array.from(this.#bytes.slice(8, 8 + size))});
      this.#bytes.splice(0, 8 + size);
    }
  }

  send(type: number, pane: number, payload = new Uint8Array(), pieces = Infinity) {
    const bytes = frame(type, pane, payload);
    for (let at = 0; at < bytes.length; at += pieces) this.#conn.onData(bytes.subarray(at, at + pieces));
  }

  hangUp() {
    this.#conn.onEnd();
  }

  of(type: number): Frame[] {
    return this.frames.filter(frame => frame.type === type);
  }
}

let hub: ShellHub;
let launch: ReturnType<typeof vi.fn<() => Promise<void>>>;
let phases: ShellPhase[];
let logs: string[];
let requests: string[];
let ports: MessagePort[];

beforeEach(() => {
  [phases, logs, requests, ports] = [[], [], [], []];
  launch = vi.fn(async () => {});
  hub = createShellHub({
    launch,
    onPhase: phase => phases.push(phase),
    log: line => logs.push(line),
    onHostRequest: async text => {
      requests.push(text);
      return text === 'home' ? 'ok' : `no ${text}`;
    },
  });
});

afterEach(() => {
  for (const port of ports) port.close();
});

function newPort(): MessagePort {
  const {port1, port2} = new MessageChannel();
  ports.push(port1, port2);
  hub.attach(port2);
  return port1;
}

function openPane(size?: {cols: number; rows: number}) {
  const transport = createPaneTransport(newPort());
  const pane = {transport, output: '', exits: [] as {code: number | null; message: string}[], errors: [] as string[], connect};
  function connect() {
    transport.connect(
      {
        onData: bytes => void (pane.output += new TextDecoder().decode(bytes)),
        onExit: exit => pane.exits.push(exit),
        onError: message => pane.errors.push(message),
      },
      size,
    );
  }
  connect();
  return pane;
}

function shell({greet = true} = {}) {
  const shell = new FakeShell(hub);
  if (greet) shell.send(HELLO, 0, hello());
  return shell;
}

const until = (check: () => void) => vi.waitFor(check, {timeout: 1000, interval: 1});
/** Long enough for messages on the ports to arrive, for what must not happen. */
const settle = () => new Promise(resolve => setTimeout(resolve, 10));

describe('a pane', () => {
  it('waits for the shell, opens with its size and keeps what was typed meanwhile', async () => {
    const pane = openPane({cols: 300, rows: 50});
    pane.transport.sendInput('ls');
    pane.transport.sendInput('\r');
    await settle();
    const phone = shell({greet: false});
    expect(phone.frames).toEqual([]);
    // In single bytes: frames do not keep to the pieces a stream comes in.
    phone.send(HELLO, 0, hello(), 1);
    expect(phone.frames[0]).toEqual({type: HELLO, pane: 0, payload: new Uint8Array([...utf8('VSH1'), 1, 0, 0, 0, 0, 0, 0, 0])});
    expect(phone.frames[1]).toEqual({
      type: OPEN,
      pane: 1,
      payload: new Uint8Array([300 & 255, 1, 50, 0, 14, 0, ...utf8('xterm-256color')]),
    });
    expect(phone.of(DATA)).toEqual([]);
    phone.send(OPENED, 1, u32(0));
    expect(phone.of(DATA).map(frame => new TextDecoder().decode(frame.payload)).join('')).toBe('ls\r');
    phone.send(DATA, 1, utf8('héllo'), 9);
    await until(() => expect(pane.output).toBe('héllo'));
    expect(phases).toEqual(['connected']);
  });

  it('gets only its own bytes, and cuts a paste into frames', async () => {
    const phone = shell();
    const [a, b] = [openPane(), openPane()];
    await until(() => expect(phone.of(OPEN)).toHaveLength(2));
    for (const id of [1, 2]) phone.send(OPENED, id, u32(0));
    phone.send(DATA, 2, utf8('two'));
    phone.send(DATA, 1, utf8('one'));
    phone.send(DATA, 77, utf8('nobody'));
    await until(() => expect([a.output, b.output]).toEqual(['one', 'two']));
    b.transport.sendBytes(new Uint8Array(3000).fill(65).subarray(500));
    await until(() => expect(phone.of(DATA).map(frame => [frame.pane, frame.payload.length])).toEqual([[2, 1024], [2, 1024], [2, 452]]));
  });

  it('tells the phone a new size, also one that came while it opened', async () => {
    const phone = shell();
    const {transport} = openPane();
    transport.resize(100, 30);
    await settle();
    expect(phone.of(RESIZE)).toEqual([]);
    phone.send(OPENED, 1, u32(0));
    transport.resize(101, 31);
    await until(() => expect(phone.of(RESIZE).map(frame => [...frame.payload])).toEqual([[100, 0, 30, 0], [101, 0, 31, 0]]));
  });

  it('ends with the status of the shell and can connect again', async () => {
    const phone = shell();
    const pane = openPane();
    await until(() => expect(phone.of(OPEN)).toHaveLength(1));
    phone.send(OPENED, 1, u32(0));
    phone.send(DATA, 1, utf8('bye'));
    phone.send(EXIT, 1, u32(3));
    await until(() => expect(pane.exits).toEqual([{code: 3, message: 'Ended with status 3.'}]));
    expect(pane.output).toBe('bye');
    pane.transport.sendInput('lost');
    pane.connect();
    await until(() => expect(phone.of(OPEN)).toHaveLength(2));
    phone.send(OPENED, 2, u32(0));
    phone.send(DATA, 2, utf8(' again'));
    await until(() => expect(pane.output).toBe('bye again'));
    expect(phone.of(DATA)).toEqual([]);
  });

  it('reports an errno of the phone', async () => {
    const phone = shell();
    const pane = openPane();
    await until(() => expect(phone.of(OPEN)).toHaveLength(1));
    phone.send(OPENED, 1, u32(11));
    await until(() => expect(pane.exits).toEqual([{code: null, message: 'The phone could not open a pane (error 11).'}]));
  });

  it('closes for good: late output goes nowhere, its number stays taken until EXIT', async () => {
    const phone = shell();
    const pane = openPane();
    await until(() => expect(phone.of(OPEN)).toHaveLength(1));
    phone.send(OPENED, 1, u32(0));
    phone.send(DATA, 1, utf8('x'));
    pane.transport.disconnect();
    pane.connect();
    await until(() => expect(phone.of(OPEN)).toHaveLength(2));
    expect(phone.of(CLOSE).map(frame => frame.pane)).toEqual([1]);
    phone.send(DATA, 1, utf8('late'));
    phone.send(EXIT, 1, u32(0));
    phone.send(OPENED, 2, u32(0));
    phone.send(DATA, 2, utf8('new'));
    await until(() => expect(pane.output).toContain('new'));
    expect(pane.output).toBe('new');
    expect(pane.exits).toEqual([]);
  });

  it('never gives a second pane a number in use, also after 65535 panes', {timeout: 60_000}, () => {
    const phone = shell();
    const open = (port: Partial<MessagePort>) => {
      if (!port.onmessage) hub.attach(port as MessagePort);
      port.onmessage!.call(port as MessagePort, {data: {type: 'open', use: 1, cols: 80, rows: 24, term: '', command: ''}} as MessageEvent);
      return phone.frames.pop()!.pane;
    };
    const longLived = open({postMessage() {}});
    const other = {postMessage() {}};
    const seen = new Set<number>();
    for (let i = 0; i < 65535; i++) {
      const pane = open(other);
      phone.send(EXIT, pane, u32(0));
      seen.add(pane);
    }
    expect(seen.size).toBe(65534);
    expect(seen.has(longLived) || seen.has(0)).toBe(false);
  });
});

describe('credit', () => {
  const credited = (phone: FakeShell) => phone.of(CREDIT).reduce((sum, {payload}) => sum + new DataView(payload.buffer).getUint32(0, true), 0);

  it('returns every byte once, in steps, when the terminal has drawn it', async () => {
    const phone = shell();
    const transport = createPaneTransport(newPort());
    const drawing: (() => void)[] = [];
    transport.connect({onData: () => new Promise<void>(resolve => drawing.push(resolve))});
    await until(() => expect(phone.of(OPEN)).toHaveLength(1));
    phone.send(OPENED, 1, u32(0));
    for (let i = 0; i < 10; i++) phone.send(DATA, 1, new Uint8Array(4096));
    await until(() => expect(drawing).toHaveLength(10));
    await settle();
    expect(phone.of(CREDIT)).toEqual([]);
    for (const drawn of drawing.splice(0, 5)) drawn();
    await until(() => expect(credited(phone)).toBe(16384));
    for (const drawn of drawing.splice(0)) drawn();
    await until(() => expect(credited(phone)).toBe(40960));
    expect(phone.of(CREDIT)).toHaveLength(3);
  });

  it('does not count for the next connect what the last one still drew', async () => {
    const phone = shell();
    const transport = createPaneTransport(newPort());
    let drawn = () => {};
    transport.connect({onData: () => new Promise<void>(resolve => (drawn = resolve))});
    await until(() => expect(phone.of(OPEN)).toHaveLength(1));
    phone.send(OPENED, 1, u32(0));
    phone.send(DATA, 1, new Uint8Array(100));
    await settle();
    phone.send(EXIT, 1, u32(0));
    await settle();
    transport.connect({onData() {}});
    drawn();
    await until(() => expect(phone.of(OPEN)).toHaveLength(2));
    await settle();
    expect(phone.of(CREDIT)).toEqual([]);
  });
});

describe('the connection', () => {
  it('is launched when the phone is ready, and again every 15 s only while a pane wants it', async () => {
    const pass = (from: number, to: number) => {
      for (let now = from; now < to; now += 1000) hub.tick(now);
    };
    hub.tick(1000);
    expect(launch).not.toHaveBeenCalled();
    hub.phoneReady();
    pass(2000, 60_000);
    expect(launch).toHaveBeenCalledTimes(1);
    openPane();
    await settle();
    hub.tick(60_000);
    expect(launch).toHaveBeenCalledTimes(2);
    pass(61_000, 75_000);
    expect(launch).toHaveBeenCalledTimes(2);
    hub.tick(75_000);
    expect(launch).toHaveBeenCalledTimes(3);
    const phone = shell();
    pass(76_000, 85_000);
    expect(launch).toHaveBeenCalledTimes(3);
    phone.hangUp();
    pass(85_000, 89_000);
    expect(launch).toHaveBeenCalledTimes(3);
    pass(89_000, 120_000);
    expect(launch).toHaveBeenCalledTimes(4);
  });

  it('tells a waiting pane why the last launch failed, once, when it has to try again', async () => {
    launch.mockRejectedValue(new Error('too many apps'));
    hub.phoneReady();
    const pane = openPane();
    await settle();
    for (let now = 1000; now < 60_000; now += 1000) {
      hub.tick(now);
      await Promise.resolve();
    }
    await until(() => expect(pane.errors).toEqual(['too many apps']));
    expect(pane.exits).toEqual([]);
    shell();
    expect(phases).toEqual(['connected']);
  });

  it('gives up at once when the image has no shell, until the phone starts again', async () => {
    launch.mockRejectedValue(new ShellLaunchError(-2, 'not found'));
    hub.phoneReady();
    const pane = openPane();
    await settle();
    hub.tick(1000);
    await until(() => expect(pane.exits).toEqual([{code: null, message: 'This phone has no shell.'}]));
    pane.connect();
    await until(() => expect(pane.exits).toHaveLength(2));
    hub.tick(20_000);
    expect(launch).toHaveBeenCalledTimes(1);
    hub.phoneReady();
    expect(phases).toEqual(['missing', 'waiting']);
  });

  it('is lost when the phone hangs up: panes end, may connect again, and the shell gets time to dial', async () => {
    hub.phoneReady();
    const first = shell();
    const pane = openPane();
    await until(() => expect(first.of(OPEN)).toHaveLength(1));
    hub.tick(1000);
    first.hangUp();
    expect(first.ended).toBe(true);
    await until(() => expect(pane.exits).toEqual([{code: null, message: 'The shell on the phone went away.'}]));
    pane.connect();
    await settle();
    hub.tick(2000);
    hub.tick(5000);
    expect(launch).not.toHaveBeenCalled();
    const second = shell();
    expect(second.of(OPEN)).toHaveLength(1);
    expect(phases).toEqual(['connected', 'lost', 'connected']);
  });

  it('is given up after 15 s of silence, but not for the time this computer slept', async () => {
    const phone = shell();
    hub.tick(1000);
    for (let now = 2000; now <= 16_000; now += 1000) hub.tick(now);
    phone.send(PING, 0, new Uint8Array(8));
    for (let now = 17_000; now <= 32_000; now += 1000) hub.tick(now);
    expect(phone.ended).toBe(false);
    hub.tick(500_000);
    expect(phone.ended).toBe(false);
    for (let now = 501_000; now <= 515_000; now += 1000) hub.tick(now);
    expect(phone.ended).toBe(false);
    hub.tick(516_000);
    expect(phone.ended).toBe(true);
    expect(phases).toEqual(['connected', 'lost']);
  });

  it('goes to a new shell only once that has said HELLO', async () => {
    const first = shell();
    const stranger = shell({greet: false});
    stranger.send(DATA, 1, utf8('GET /'));
    expect(stranger.ended).toBe(true);
    const old = shell({greet: false});
    old.send(HELLO, 0, hello(2));
    expect(old.ended).toBe(true);
    expect(old.frames).toEqual([]);
    expect(first.ended).toBe(false);
    const second = shell();
    expect(first.ended).toBe(true);
    first.send(DATA, 1, utf8('late'));
    first.hangUp();
    expect(second.ended).toBe(false);
    expect(phases.at(-1)).toBe('connected');
  });

  it('ends at a frame that is too long, and skips types it does not know', () => {
    const phone = shell();
    phone.send(0x55, 9, utf8('later version'));
    phone.send(HOSTREQ, 1, utf8('open notes'));
    expect([phone.ended, requests]).toEqual([false, []]);
    phone.send(DATA, 1, new Uint8Array(4097), 1000);
    expect(phone.ended).toBe(true);
  });

  it('keeps nothing of what still comes when it is over', () => {
    const stranger = shell({greet: false});
    stranger.send(DATA, 1, utf8('GET /'));
    const copied = vi.spyOn(Uint8Array.prototype, 'set');
    for (let i = 0; i < 100; i++) stranger.send(DATA, 1, new Uint8Array(4096));
    expect(copied).not.toHaveBeenCalled();
    copied.mockRestore();
  });

  it('answers a request on a connection of its own, one on each, and leaves the panes alone', async () => {
    const phone = shell();
    const before = logs.length;
    const address = `open https://example.com/${'a'.repeat(4000)}`;
    for (const [request, answer] of [['home', 'ok'], [address, `no ${address}`]]) {
      const asker = shell({greet: false});
      asker.send(HOSTREQ, 0, utf8(request), 1000);
      // Nothing more is taken from it.
      asker.send(HOSTREQ, 0, utf8('open notes'));
      asker.send(HELLO, 0, hello());
      expect(asker.ended).toBe(false);
      await until(() => expect(asker.ended).toBe(true));
      expect(asker.frames).toEqual([{type: HOSTREQ, pane: 0, payload: utf8(answer)}]);
    }
    const gone = shell({greet: false});
    gone.send(HOSTREQ, 0, utf8('home'));
    gone.hangUp();
    await settle();
    expect(gone.frames).toEqual([]);
    expect(requests).toEqual(['home', address, 'home']);
    expect([phone.ended, phases, logs.length]).toEqual([false, ['connected'], before]);
  });
});

describe('runCommand', () => {
  it('sends the line behind TERM and gives back what it printed', async () => {
    const phone = shell();
    const parts: string[] = [];
    const run = runCommand(newPort(), 'echo é', text => parts.push(text));
    await until(() => expect(phone.of(OPEN)).toHaveLength(1));
    expect(phone.of(OPEN)[0].payload).toEqual(new Uint8Array([80, 0, 24, 0, 4, 0, ...utf8('dumb'), 7, 0, ...utf8('echo é')]));
    phone.send(OPENED, 1, u32(0));
    // The é and the CR LF each come in two frames.
    const bytes = utf8('é1\r\n50%\r60%\r\n\r');
    for (const [from, to] of [[0, 1], [1, 4], [4, 13], [13, 15]]) phone.send(DATA, 1, bytes.slice(from, to));
    phone.send(EXIT, 1, u32(130));
    await expect(run).resolves.toEqual({code: 130, output: 'é1\n50%\r60%\n\r'});
    expect(parts.join('')).toBe('é1\n50%\r60%\n\r');
  });

  it('rejects when the phone goes away, and when the line does not fit a frame', async () => {
    const phone = shell();
    const parts: string[] = [];
    const run = runCommand(newPort(), 'sleep 100', text => parts.push(text));
    await until(() => expect(phone.of(OPEN)).toHaveLength(1));
    phone.send(DATA, 1, utf8('half'));
    phone.hangUp();
    await expect(run).rejects.toThrow('The shell on the phone went away.');
    expect(parts).toEqual(['half']);
    await expect(runCommand(newPort(), 'é'.repeat(2001))).rejects.toThrow('too long');
    await expect(runCommand(newPort(), '  ')).resolves.toEqual({code: 0, output: ''});
  });

  it('closes its pane when it is aborted, on the phone or still waiting for it', async () => {
    const waiting = new AbortController();
    const never = runCommand(newPort(), 'ls', undefined, waiting.signal);
    waiting.abort(new Error('stopped'));
    await expect(never).rejects.toThrow('stopped');
    await settle();
    const phone = shell();
    expect(phone.of(OPEN)).toHaveLength(0);

    const running = new AbortController();
    const parts: string[] = [];
    const run = runCommand(newPort(), 'yes', text => parts.push(text), running.signal);
    await until(() => expect(phone.of(OPEN)).toHaveLength(1));
    phone.send(OPENED, 1, u32(0));
    phone.send(DATA, 1, utf8('y\n'));
    await until(() => expect(parts).toEqual(['y\n']));
    running.abort();
    await expect(run).rejects.toMatchObject({name: 'AbortError'});
    await until(() => expect(phone.of(CLOSE)).toMatchObject([{pane: 1}]));
    phone.send(DATA, 1, utf8('y\n'));
    phone.send(EXIT, 1, u32(137));
    await settle();
    expect(parts).toEqual(['y\n']);
    await expect(runCommand(newPort(), 'ls', undefined, running.signal)).rejects.toMatchObject({name: 'AbortError'});
  });
});

describe('over the phone\'s sockets', () => {
  it('carries much output through full rings, with the phone\'s own window', async () => {
    const ram = testRam();
    const relay = createNetRelay(ram, {endpoints: new Map([[SHELL_ENDPOINT, hub.endpoint]]), tunnelUrl: null, log() {}});
    const [host, port] = SHELL_ENDPOINT.split(':');
    const socket = new PhoneSockets(ram).open(11, CONNECT, {name: host, port: Number(port)});

    const total = 400_000;
    const text = Uint8Array.from({length: total}, (_, i) => 32 + ((i * 31) % 95));
    let queue: Uint8Array = frame(HELLO, 0, hello());
    let produced = 0;
    let credit = 131_072;
    const phone = {held: [] as number[], opened: false};

    const got: Uint8Array[] = [];
    const transport = createPaneTransport(newPort());
    transport.connect({onData: bytes => void got.push(bytes)});

    for (let turn = 0; turn < 20_000 && got.reduce((sum, part) => sum + part.length, 0) < total; turn++) {
      relay.pass(turn);
      phone.held.push(...socket.receive());
      while (phone.held.length >= 8 && phone.held.length >= 8 + (phone.held[4] | (phone.held[5] << 8))) {
        const size = 8 + (phone.held[4] | (phone.held[5] << 8));
        const [type, , pane, , , , , , a, b, c, d] = phone.held.splice(0, size);
        if (type === OPEN) {
          expect(pane).toBe(1);
          queue = new Uint8Array([...queue, ...frame(OPENED, 1, u32(0))]);
          phone.opened = true;
        } else if (type === CREDIT) credit += a | (b << 8) | (c << 16) | (d << 24);
      }
      while (phone.opened && produced < total && queue.length < 8000) {
        const part = text.subarray(produced, produced + Math.min(2048, credit));
        if (!part.length) break;
        produced += part.length;
        credit -= part.length;
        queue = new Uint8Array([...queue, ...frame(DATA, 1, part)]);
      }
      queue = queue.subarray(socket.send(queue));
      if (turn % 8 === 0) await new Promise(resolve => setImmediate(resolve));
    }
    expect(Buffer.concat(got).equals(Buffer.from(text))).toBe(true);

    relay.close();
    await settle();
    expect(phases).toEqual(['connected', 'lost']);
  });
});
