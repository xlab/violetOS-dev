// @vitest-environment node
import {afterEach, beforeEach, describe, expect, it, vi} from 'vitest';
import type {GuestRam} from './guest-ram';
import {NET} from './layout';
import {createNetRelay, type NetRelayOptions} from './net-relay';
import {ACCEPT, CONNECT, FAILED, LISTEN, OPEN, PEER_CLOSED, PhoneSockets, UDP, testRam} from './phone-sockets.testing';
import type {ConnSink, HostService} from './service';

/** Endpoint 'test.violet:7' that a test plays by hand. */
class Peer {
  sink!: ConnSink;
  got: number[] = [];
  /** Bytes it still takes. */
  appetite = Infinity;
  ends = 0;
  endpoint = (sink: ConnSink) => {
    this.sink = sink;
    return {
      onData: (bytes: Uint8Array) => {
        const taken = Math.min(this.appetite, bytes.length);
        this.appetite -= taken;
        this.got.push(...bytes.subarray(0, taken));
        return taken;
      },
      onEnd: () => void this.ends++,
    };
  };
}

const pattern = (length: number, from = 0) => Uint8Array.from({length}, (_, i) => ((from + i) * 7 + ((from + i) >> 8)) & 255);

let ram: GuestRam;
let phone: PhoneSockets;
let peer: Peer;
let relay: HostService;
let logs: string[];

/** Each connection gets a Peer of its own, in `peer`. */
const answerCall = (sink: ConnSink) => {
  peer = new Peer();
  return peer.endpoint(sink);
};

function start(options: Partial<NetRelayOptions> = {}) {
  relay = createNetRelay(ram, {
    endpoints: new Map([['test.violet:7', answerCall]]),
    tunnelUrl: null,
    log: line => logs.push(line),
    ...options,
  });
}

beforeEach(() => {
  ram = testRam();
  phone = new PhoneSockets(ram);
  logs = [];
  start();
});

const dial = (slot = 0) => {
  const socket = phone.open(slot, CONNECT, {name: 'test.violet', address: 0xc6120001, port: 7});
  relay.pass(0);
  expect(socket.state()).toEqual([OPEN, 0]);
  return socket;
};

describe('streams', () => {
  it('is online as the emulator host, and offline once closed', () => {
    expect(phone.online()).toBe(3);
    relay.close();
    expect(phone.online()).toBe(0);
  });

  it('carries bytes both ways across many wraps of both rings', () => {
    const socket = dial(9);
    const total = 100_000;
    const up = pattern(total);
    const down = pattern(total, 5);
    const received: number[] = [];
    let sent = 0;
    for (let at = 0; at < total; at += 3000) peer.sink.send(down.slice(at, at + 3000));
    for (let i = 0; i < 200 && (received.length < total || peer.got.length < total); i++) {
      sent += socket.send(up.subarray(sent, sent + 5000));
      relay.pass(i);
      received.push(...socket.receive(7001));
    }
    expect(Uint8Array.from(peer.got)).toEqual(up);
    expect(Uint8Array.from(received)).toEqual(down);
    expect(peer.sink.queued).toBe(0);
  });

  it('keeps counting when the ring counters pass 2^32', () => {
    const socket = dial();
    for (const word of [7, 8]) socket.set(word, 0xffff_fff0);
    for (const word of [9, 10]) socket.set(word, 0xffff_fff8);
    socket.send(pattern(100));
    peer.sink.send(pattern(100, 50));
    relay.pass(0);
    expect(Uint8Array.from(peer.got)).toEqual(pattern(100));
    expect(socket.unsent()).toBe(0);
    expect(socket.receive()).toEqual(pattern(100, 50));
  });

  it('never writes over bytes the phone has not read', () => {
    const socket = dial();
    peer.sink.send(pattern(40_000));
    for (let i = 0; i < 5; i++) relay.pass(i);
    expect(socket.ready()).toBe(16384);
    expect(peer.sink.queued).toBe(40_000 - 16384);
    expect(socket.receive(10)).toEqual(pattern(10));
    relay.pass(9);
    expect(socket.receive()).toEqual(pattern(16384, 10));
  });

  it('offers again what the other side did not take', () => {
    const socket = dial();
    peer.appetite = 3;
    socket.send(pattern(10));
    socket.shutdownSend();
    relay.pass(0);
    expect(socket.unsent()).toBe(7);
    expect(peer.ends).toBe(0);
    peer.appetite = 100;
    relay.pass(1);
    expect(Uint8Array.from(peer.got)).toEqual(pattern(10));
    expect(peer.ends).toBe(1);
  });

  it('closes each direction by itself', () => {
    const socket = dial();
    peer.sink.send(pattern(20_000));
    peer.sink.end();
    relay.pass(0);
    // Not closed before the last byte is in the ring.
    expect(socket.state()[0]).toBe(OPEN);
    expect(socket.receive()).toEqual(pattern(16384));
    relay.pass(1);
    expect(socket.state()[0]).toBe(PEER_CLOSED);
    expect(socket.receive()).toEqual(pattern(20_000 - 16384, 16384));
    socket.send(pattern(5));
    socket.shutdownSend();
    relay.pass(2);
    expect(peer.got).toHaveLength(5);
    expect(peer.ends).toBe(1);
    socket.close();
    relay.pass(3);
    expect(peer.ends).toBe(1);
  });

  it('gives a reused slot nothing of the connection before it', () => {
    const socket = dial();
    const old = peer;
    old.appetite = 0;
    socket.send(pattern(50));
    old.sink.send(pattern(30));
    relay.pass(0);
    old.sink.send(pattern(10));

    // Closed and opened again before the relay looks.
    socket.close();
    socket.open(CONNECT, 'test.violet', 0, 7);
    expect(socket.ready()).toBe(0);
    socket.send(pattern(4, 99));
    old.appetite = 100;
    relay.pass(1);
    expect(old.got).toEqual([]);
    expect(old.ends).toBe(1);
    expect(Uint8Array.from(peer.got)).toEqual(pattern(4, 99));
    old.sink.send(pattern(10));
    old.sink.end();
    relay.pass(2);
    expect(socket.state()).toEqual([OPEN, 0]);
    expect(socket.ready()).toBe(0);
  });

  // The phone may close the slot and open it again at any moment of a pass.
  it.each(['load32', 'read'] as const)('keeps the next connection\'s bytes from the old one (during %s)', method => {
    const socket = dial();
    socket.send(pattern(20));
    relay.pass(0);
    socket.send(pattern(5));
    const old = peer;
    old.got = [];
    const at = method === 'load32' ? NET + 0x1000 + 7 * 4 : NET + 0x5000 + 20;
    const real = ram[method].bind(ram) as (addr: number, length: number) => never;
    vi.spyOn(ram, method).mockImplementation((addr: number, length = 0) => {
      if (addr === at) {
        vi.restoreAllMocks();
        socket.close();
        socket.open(CONNECT, 'other.example', 0, 443);
        socket.send(pattern(30, 77));
      }
      return real(addr, length);
    });
    relay.pass(1);
    expect(old.got).toEqual([]);
    relay.pass(2);
    expect(old.ends).toBe(1);
    expect(socket.state()).toEqual([FAILED, 101]);
  });

  it('delivers in the same pass what an endpoint says at once', () => {
    relay.close();
    const greeting = (sink: ConnSink) => {
      sink.send(pattern(3));
      return answerCall(sink);
    };
    start({endpoints: new Map([['test.violet:7', greeting]])});
    expect(dial(3).receive()).toEqual(pattern(3));
  });
});

describe('refusals', () => {
  const answer = (command: number, to: {name?: string; address?: number; port?: number}) => {
    const socket = phone.open(1, command, to);
    relay.pass(0);
    return socket.state();
  };

  it('answers with the errno the phone expects', () => {
    expect(answer(CONNECT, {name: 'example.com', port: 443})).toEqual([FAILED, 101]);
    expect(answer(CONNECT, {address: 0x01020304, port: 80})).toEqual([FAILED, 101]);
    expect(answer(CONNECT, {name: 'agent-relay.violet', port: 80})).toEqual([FAILED, 111]);
    expect(answer(CONNECT, {name: 'test.violet', port: 8})).toEqual([FAILED, 111]);
    expect(answer(CONNECT, {name: '127.1', port: 80})).toEqual([FAILED, 2]);
    expect(answer(CONNECT, {name: '0x7f000001', port: 80})).toEqual([FAILED, 2]);
    expect(answer(LISTEN, {port: 8080})).toEqual([FAILED, 95]);
    expect(answer(ACCEPT, {address: 1})).toEqual([FAILED, 22]);
    expect(logs[1]).toBe('net: 1.2.3.4:80: no way out of this page');
  });

  it('logs a destination once', () => {
    for (let i = 0; i < 3; i++) answer(CONNECT, {name: 'example.com', port: 443});
    expect(logs).toHaveLength(1);
  });
});

describe('tunnel', () => {
  class FakeSocket {
    static all: FakeSocket[] = [];
    /** Bytes as numbers, text as it is. */
    sent: (number[] | string)[] = [];
    bufferedAmount = 0;
    closed = false;
    onmessage!: (event: {data: ArrayBuffer | string}) => void;
    onclose!: (event: {reason: string}) => void;
    readonly url: string;
    readonly protocol: string;
    constructor(url: URL, protocol: string) {
      this.url = url.href;
      this.protocol = protocol;
      FakeSocket.all.push(this);
    }
    send(message: Uint8Array | string) {
      this.sent.push(typeof message === 'string' ? message : [...message]);
    }
    close() {
      this.closed = true;
    }
    says(message: Uint8Array<ArrayBuffer> | string) {
      this.onmessage({data: typeof message === 'string' ? message : message.buffer});
    }
  }
  const connect = () => {
    relay.close();
    start({tunnelUrl: 'wss://tunnel.example/tcp'});
    const socket = phone.open(2, CONNECT, {name: 'example.com', port: 443});
    socket.send(Uint8Array.of(1, 2, 3));
    relay.pass(0);
    return {socket, web: FakeSocket.all.at(-1)!};
  };
  const open = () => {
    const pair = connect();
    pair.web.says('open');
    relay.pass(1);
    expect(pair.socket.state()).toEqual([OPEN, 0]);
    pair.web.sent = [];
    return pair;
  };
  beforeEach(() => vi.stubGlobal('WebSocket', FakeSocket));
  afterEach(() => vi.unstubAllGlobals());

  it('connects, carries bytes and half-closes with an empty message', () => {
    const {socket, web} = connect();
    expect(web.url).toBe('wss://tunnel.example/tcp?host=example.com&port=443');
    expect(web.protocol).toBe('violet-tcp');
    expect(socket.state()).toEqual([1, 0]);
    web.says('open');
    relay.pass(1);
    expect(socket.state()).toEqual([OPEN, 0]);
    expect(web.sent).toEqual([[1, 2, 3]]);
    web.bufferedAmount = 1 << 20;
    socket.send(Uint8Array.of(4));
    relay.pass(2);
    expect(socket.unsent()).toBe(1);
    web.bufferedAmount = 0;
    socket.shutdownSend();
    relay.pass(3);
    expect(web.sent).toEqual([[1, 2, 3], [4], []]);
    web.says('');
    web.says(Uint8Array.of(9, 8));
    web.says(new Uint8Array());
    web.onclose({reason: ''});
    relay.pass(4);
    expect(socket.state()).toEqual([PEER_CLOSED, 0]);
    expect([...socket.receive()]).toEqual([9, 8]);
    relay.pass(5);
    expect(socket.state()).toEqual([PEER_CLOSED, 0]);
    expect(logs).toEqual([]);
  });

  it.each([
    ['no-name', 2, 'there is no such name'],
    ['refused', 111, 'the other side refused'],
    ['timeout', 110, 'no answer'],
    ['unreachable', 113, 'cannot be reached'],
    ['forbidden', 13, 'the tunnel does not connect there'],
    ['busy', 111, 'too many connections through the tunnel'],
    ['something new', 111, 'something new'],
  ])('tells the phone and the log what "%s" means', (answer, errno, why) => {
    const {socket, web} = connect();
    web.says(answer);
    web.onclose({reason: ''});
    expect(socket.state()).toEqual([FAILED, errno]);
    expect(logs).toEqual([`net: example.com:443: ${why}`]);
  });

  it('refuses when the tunnel does not open, unless the slot moved on', () => {
    const {socket, web} = connect();
    web.onclose({reason: ''});
    expect(socket.state()).toEqual([FAILED, 111]);

    const again = connect();
    again.socket.close();
    relay.pass(1);
    expect(again.web.closed).toBe(true);
    again.web.says('open');
    again.web.onclose({reason: ''});
    relay.pass(2);
    expect(again.socket.get(3)).toBe(0);
    expect(logs).toEqual(['net: example.com:443: the tunnel did not connect']);
  });

  it('gives the phone all that came before it broke, and then an error, not an end', () => {
    const {socket, web} = open();
    web.says(pattern(20_000));
    web.onclose({reason: 'it was open for too long'});
    relay.pass(2);
    relay.pass(3);
    expect(socket.state()).toEqual([OPEN, 0]);
    expect(socket.receive()).toEqual(pattern(16384));
    relay.pass(4);
    expect(socket.state()).toEqual([OPEN, 0]);
    relay.pass(5);
    expect(socket.state()).toEqual([FAILED, 104]);
    expect(socket.receive()).toEqual(pattern(20_000 - 16384, 16384));
    expect(logs).toEqual(['net: example.com:443: cut off: it was open for too long']);
  });

  it('tells a phone that still sends that the tunnel broke', () => {
    const {socket, web} = open();
    web.says(new Uint8Array());
    relay.pass(2);
    expect(socket.state()).toEqual([PEER_CLOSED, 0]);
    web.onclose({reason: ''});
    socket.send(Uint8Array.of(1));
    relay.pass(3);
    expect(socket.state()).toEqual([FAILED, 104]);
    expect(web.sent).toEqual([]);
  });

  it('says how much the phone has read, not how much came', () => {
    const {socket, web} = open();
    for (let i = 0; i < 20; i++) web.says(pattern(16384));
    for (let i = 0; i < 7; i++) {
      relay.pass(i);
      socket.receive();
    }
    expect(web.sent).toEqual([]);
    for (let i = 0; i < 13; i++) {
      relay.pass(i);
      socket.receive();
    }
    expect(web.sent).toEqual([String(8 * 16384), String(8 * 16384)]);
  });
});

describe('time', () => {
  const NONCE = [0xde, 0xad, 0xbe, 0xef, 1, 2, 3, 4];
  const request = () => {
    const packet = new Uint8Array(48);
    packet[0] = (4 << 3) | 3;
    packet.set(NONCE, 40);
    return packet;
  };

  /** runtime/open/sntp.rs check() and timestamp(): the server's time in ms, or why not. */
  const check = (p: Uint8Array) => {
    const view = new DataView(p.buffer, p.byteOffset);
    const time = (at: number) => {
      const seconds = view.getUint32(at);
      expect(seconds + view.getUint32(at + 4)).not.toBe(0);
      const unix = seconds >= 2 ** 31 ? seconds - 2_208_988_800 : seconds + 2 ** 32 - 2_208_988_800;
      return unix * 1000 + (view.getUint32(at + 4) * 1000) / 2 ** 32;
    };
    expect(p.length).toBeGreaterThanOrEqual(48);
    expect(p[0] & 7).toBe(4);
    expect([3, 4]).toContain((p[0] >> 3) & 7);
    expect([...p.subarray(24, 32)]).toEqual(NONCE);
    expect(p[0] >> 6).not.toBe(3);
    expect(p[1]).toBeGreaterThanOrEqual(1);
    expect(p[1]).toBeLessThanOrEqual(15);
    expect(view.getUint32(4) / 2 + view.getUint32(8)).toBeLessThanOrEqual((3 * 65536) / 2);
    expect(time(40)).toBeGreaterThanOrEqual(time(32));
    return time(40);
  };

  it('gives the time it is told to', () => {
    start({now: () => 1_000_000_000_500});
    const socket = phone.open(4, UDP);
    socket.sendDatagram('pool.ntp.org', 0, 123, request());
    relay.pass(0);
    expect(check(socket.receiveDatagram()!.data)).toBeCloseTo(1_000_000_000_500, 0);
  });

  it('answers three servers from three addresses, by name and then by address', () => {
    const socket = phone.open(4, UDP);
    // The phone queues its first requests before the relay takes the command.
    const names = ['time.cloudflare.com', 'time.google.com', 'pool.ntp.org'];
    for (const name of names) expect(socket.sendDatagram(name, 0, 123, request())).toBe(true);
    relay.pass(0);
    expect(socket.state()).toEqual([OPEN, 0]);
    expect(socket.get(12)).toBeGreaterThan(0);
    const found = names.map(() => socket.receiveDatagram()!);
    expect(new Set(found.map(answer => answer.address)).size).toBe(3);
    for (const {address, port, data} of found) {
      expect(port).toBe(123);
      // An address of 198.18.0.0/15 would be taken for a name.
      expect(address >>> 17).not.toBe(0xc612_0000 >>> 17);
      expect(Math.abs(check(data) - Date.now())).toBeLessThan(1000);
      socket.sendDatagram('', address, 123, request());
      relay.pass(1);
      const timed = socket.receiveDatagram()!;
      expect(timed.address).toBe(address);
      expect(Math.abs(check(timed.data) - Date.now())).toBeLessThan(1000);
    }
  });

  it('drops other datagrams, frames that make no sense, and answers without room', () => {
    const socket = phone.open(4, UDP, {port: 5353});
    socket.sendDatagram('dns.example', 0, 53, request());
    socket.sendDatagram('time.google.com', 0, 123, new Uint8Array(20));
    relay.pass(0);
    expect(socket.get(12)).toBe(5353);
    expect(socket.unsent()).toBe(0);
    expect(socket.ready()).toBe(0);

    socket.send(Uint8Array.of(3, 0, 1, 1, 1, 1, 1));
    relay.pass(1);
    expect(socket.unsent()).toBe(0);

    for (let i = 0; i < 400; i++) {
      socket.sendDatagram('pool.ntp.org', 0, 123, request());
      relay.pass(2);
    }
    expect(socket.unsent()).toBe(0);
    // Only whole frames of 57 bytes, and still readable from the first on.
    expect(socket.ready()).toBe(Math.floor(16384 / 57) * 57);
    let answers = 0;
    for (; socket.receiveDatagram(); answers++);
    expect(answers).toBe(Math.floor(16384 / 57));
  });

  it('answers across the end of both rings', () => {
    const socket = phone.open(4, UDP);
    relay.pass(0);
    for (let i = 0; i < 1000; i++) {
      socket.sendDatagram('pool.ntp.org', 0, 123, request());
      relay.pass(i);
      check(socket.receiveDatagram()!.data);
    }
  });
});

it('leaves the Bluetooth pages between the rings alone', () => {
  const before = ram.read(NET + 0x40000, 0x2000);
  for (let slot = 0; slot < 32; slot++) {
    dial(slot);
    peer.sink.send(pattern(16384));
    relay.pass(0);
  }
  expect(ram.read(NET + 0x40000, 0x2000)).toEqual(before);
});
