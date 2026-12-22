import type {GuestRam} from './guest-ram';
import {NET} from './layout';
import type {Conn, ConnSink, Endpoint, HostService} from './service';

export interface NetRelayOptions {
  /** The time to answer when the phone asks for it, in ms since 1970. */
  now?(): number;
  /** By 'name:port'. */
  endpoints: ReadonlyMap<string, Endpoint>;
  /** WebSocket URL of a TCP tunnel for every other destination (docs/network.md), or null for none. */
  tunnelUrl: string | null;
  log(line: string): void;
}

const MAGIC = 0x3254_454e;
const EMULATOR_HOST = 3;
const SLOTS = 32;
const TX_SIZE = 8192;
const RX_SIZE = 16384;
const NAME_SIZE = 256;

/** Words of a slot's header. */
const SEQ = 0;
const COMMAND = 1;
const ACK = 2;
const STATE = 3;
const ERRNO = 4;
const ADDRESS = 5;
const PORT = 6;
const TX_HEAD = 7;
const TX_TAIL = 8;
const RX_HEAD = 9;
const RX_TAIL = 10;
const TX_SHUT = 11;
const LOCAL_PORT = 12;
const LOCAL_ADDRESS = 13;
const WAITING = 15;

const CONNECT = 1;
const UDP = 3;
const LISTEN = 4;
const ACCEPT = 5;

const IDLE = 0;
const CONNECTING = 1;
const OPEN = 2;
const PEER_CLOSED = 3;
const FAILED = 4;

const ENOENT = 2;
const EACCES = 13;
const EINVAL = 22;
const EOPNOTSUPP = 95;
const ENETUNREACH = 101;
const ECONNRESET = 104;
const ETIMEDOUT = 110;
const ECONNREFUSED = 111;
const EHOSTUNREACH = 113;

const PHONE_ADDRESS = 0x0a00_020f;
const FIRST_UDP_PORT = 49152;

/** The host's end of the phone's sockets (docs/specs/host-services.md 1). */
export function createNetRelay(ram: GuestRam, {endpoints, tunnelUrl, log, now = Date.now}: NetRelayOptions): HostService {
  const slots = Array.from({length: SLOTS}, (_, index) => new Slot(ram, index));
  const uses = new Map<Slot, Stream | Datagrams>();
  const reported = new Set<string>();

  function connect(slot: Slot) {
    const name = slot.name();
    const host = name || dotted(slot.get(ADDRESS));
    const port = slot.get(PORT) & 0xffff;
    const stream = new Stream(slot);
    uses.set(slot, stream);
    const report = (why: string) => {
      const line = `net: ${host}:${port}: ${why}`;
      if (reported.has(line)) return;
      reported.add(line);
      log(line);
    };
    const refuse = (errno: number, why: string) => {
      if (stream.fail(errno)) report(why);
    };
    const endpoint = endpoints.get(`${host}:${port}`);
    if (endpoint) stream.open(endpoint(stream));
    else if (name.endsWith('.violet')) refuse(ECONNREFUSED, 'nothing answers this name here');
    else if (isAddress(name)) refuse(ENOENT, 'an address was given as a name');
    else if (tunnelUrl) dialTunnel(stream, tunnelUrl, host, port, {refuse, report});
    else refuse(ENETUNREACH, 'no way out of this page');
  }

  function takeCommand(slot: Slot) {
    const seq = slot.get(SEQ);
    uses.get(slot)?.drop();
    uses.delete(slot);
    for (const word of [TX_TAIL, RX_HEAD, LOCAL_PORT, LOCAL_ADDRESS, WAITING, ERRNO]) slot.set(word, 0);
    switch (slot.get(COMMAND)) {
      case CONNECT:
        slot.set(STATE, CONNECTING);
        connect(slot);
        break;
      case UDP:
        slot.set(LOCAL_PORT, slot.get(PORT) || FIRST_UDP_PORT + slot.index);
        slot.set(LOCAL_ADDRESS, PHONE_ADDRESS);
        slot.set(STATE, OPEN);
        uses.set(slot, new Datagrams(slot, now));
        break;
      case LISTEN:
        slot.fail(EOPNOTSUPP);
        break;
      case ACCEPT:
        slot.fail(EINVAL);
        break;
      default:
        slot.set(STATE, IDLE);
    }
    slot.set(ACK, seq);
  }

  [EMULATOR_HOST, SLOTS, TX_SIZE, RX_SIZE].forEach((value, i) => ram.store32(NET + 4 + i * 4, value));
  ram.store32(NET, MAGIC);

  return {
    pass() {
      let moved = false;
      for (const slot of slots) {
        if (slot.superseded) {
          takeCommand(slot);
          moved = true;
        }
        if (uses.get(slot)?.pump()) moved = true;
      }
      return moved;
    },
    close() {
      ram.store32(NET, 0);
      for (const use of uses.values()) use.drop();
      uses.clear();
    },
  };
}

class Slot {
  readonly index: number;
  readonly #ram: GuestRam;
  readonly #header: number;
  readonly #tx: number;
  readonly #rx: number;

  constructor(ram: GuestRam, index: number) {
    this.index = index;
    this.#ram = ram;
    this.#header = NET + 0x1000 + index * 512;
    // The Bluetooth pages sit between the rings of slots 8 and 9.
    this.#tx = NET + (index < 9 ? 0x5000 + index * 0x6000 : 0x43000 + (index - 9) * 0x6000);
    this.#rx = this.#tx + TX_SIZE;
  }

  get(word: number): number {
    return this.#ram.load32(this.#header + word * 4);
  }

  set(word: number, value: number): void {
    this.#ram.store32(this.#header + word * 4, value);
  }

  fail(errno: number): void {
    this.set(ERRNO, errno);
    this.set(STATE, FAILED);
  }

  /** The phone gave the slot a new command, which has not been taken. */
  get superseded(): boolean {
    return this.get(SEQ) !== this.get(ACK);
  }

  name(): string {
    const bytes = this.#ram.read(this.#header + 64, NAME_SIZE);
    const end = bytes.indexOf(0);
    return new TextDecoder().decode(bytes.subarray(0, end < 0 ? NAME_SIZE : end));
  }

  /** What the phone queued after `tail`. Null when the slot has a new command: the
   *  ring may then already hold another connection's bytes. Asked after the copy,
   *  because the phone does not wait for the relay to open the slot again. */
  queued(tail: number): Uint8Array<ArrayBuffer> | null {
    const length = Math.min((this.get(TX_HEAD) - tail) >>> 0, TX_SIZE);
    const at = tail % TX_SIZE;
    const first = Math.min(length, TX_SIZE - at);
    const bytes = new Uint8Array(length);
    bytes.set(this.#ram.read(this.#tx + at, first));
    bytes.set(this.#ram.read(this.#tx, length - first), first);
    return this.superseded ? null : bytes;
  }

  /** Free bytes of the receive ring when `head` is written. */
  room(head: number): number {
    return RX_SIZE - ((head - this.get(RX_TAIL)) >>> 0);
  }

  /** Puts bytes in the receive ring; they count once RX_HEAD is set. */
  put(head: number, bytes: Uint8Array): void {
    const at = head % RX_SIZE;
    this.#ram.write(this.#rx + at, bytes.subarray(0, RX_SIZE - at));
    this.#ram.write(this.#rx, bytes.subarray(RX_SIZE - at));
  }
}

/** One TCP connection of the phone. A new command in the slot drops it, and
 *  whatever its other side still does then reaches nothing. */
class Stream implements ConnSink {
  onDrop: (() => void) | null = null;
  /** Told how many bytes went to the phone. */
  onRead: ((bytes: number) => void) | null = null;
  readonly #slot: Slot;
  readonly #inbound: Uint8Array[] = [];
  #queued = 0;
  #conn: Conn | null = null;
  #state = CONNECTING;
  #peerEnded = false;
  #phoneEnded = false;
  #broken = false;

  constructor(slot: Slot) {
    this.#slot = slot;
  }

  get queued(): number {
    return this.#queued;
  }

  send(bytes: Uint8Array): void {
    if (this.#peerEnded || !bytes.length) return;
    this.#inbound.push(bytes);
    this.#queued += bytes.length;
  }

  end(): void {
    this.#peerEnded = true;
  }

  /** The connection is gone. True when that cut something off: the phone then gets an error after the last
   *  byte, because an end would say that this was all. */
  break(): boolean {
    this.#broken = !(this.#peerEnded && this.#phoneEnded);
    return this.#broken && (this.#state === OPEN || this.#state === PEER_CLOSED);
  }

  open(conn: Conn): void {
    if (this.#state !== CONNECTING) return;
    this.#conn = conn;
    this.#state = OPEN;
    this.#slot.set(STATE, OPEN);
  }

  /** False when it was open or dropped already. */
  fail(errno: number): boolean {
    if (this.#state !== CONNECTING) return false;
    this.#state = FAILED;
    this.#slot.fail(errno);
    return true;
  }

  drop(): void {
    this.#state = IDLE;
    this.#endPhone();
    this.onDrop?.();
  }

  pump(): boolean {
    if (this.#state !== OPEN && this.#state !== PEER_CLOSED) return false;
    const sent = !this.#broken && this.#pumpOut();
    const received = this.#state === OPEN && this.#pumpIn();
    if (sent || received || !this.#broken || this.#inbound.length) return sent || received;
    // In a pass without bytes: the phone looks for bytes first and at the state after that.
    this.#state = FAILED;
    this.#slot.fail(ECONNRESET);
    return true;
  }

  #pumpOut(): boolean {
    const slot = this.#slot;
    // Read before the head: the phone queues nothing more once it has set this.
    const shut = slot.get(TX_SHUT) === 1;
    const tail = slot.get(TX_TAIL);
    const bytes = slot.queued(tail);
    if (!bytes) return false;
    const taken = bytes.length ? this.#conn!.onData(bytes) : 0;
    slot.set(TX_TAIL, tail + taken);
    if (shut && taken === bytes.length) this.#endPhone();
    return taken > 0;
  }

  #pumpIn(): boolean {
    const slot = this.#slot;
    const start = slot.get(RX_HEAD);
    let head = start;
    let room = slot.room(head);
    while (room > 0 && this.#inbound.length) {
      const next = this.#inbound[0];
      const bytes = next.subarray(0, room);
      if (bytes.length === next.length) this.#inbound.shift();
      else this.#inbound[0] = next.subarray(room);
      slot.put(head, bytes);
      head = (head + bytes.length) >>> 0;
      room -= bytes.length;
      this.#queued -= bytes.length;
    }
    slot.set(RX_HEAD, head);
    let moved = head !== start;
    if (moved) this.onRead?.((head - start) >>> 0);
    if (this.#peerEnded && !this.#inbound.length) {
      this.#state = PEER_CLOSED;
      slot.set(STATE, PEER_CLOSED);
      moved = true;
    }
    return moved;
  }

  #endPhone(): void {
    if (this.#phoneEnded) return;
    this.#phoneEnded = true;
    this.#conn?.onEnd();
  }
}

const TUNNEL_PROTOCOL = 'violet-tcp';
const TUNNEL_BACKLOG = 256 * 1024;
/** Much less than the tunnel sends without hearing from us. */
const TUNNEL_REPORT = 128 * 1024;

/** What the tunnel answers in place of 'open'. */
const TUNNEL_REFUSALS: Record<string, [errno: number, why: string]> = {
  'no-name': [ENOENT, 'there is no such name'],
  refused: [ECONNREFUSED, 'the other side refused'],
  timeout: [ETIMEDOUT, 'no answer'],
  unreachable: [EHOSTUNREACH, 'cannot be reached'],
  forbidden: [EACCES, 'the tunnel does not connect there'],
  busy: [ECONNREFUSED, 'too many connections through the tunnel'],
};

interface Reports {
  refuse(errno: number, why: string): void;
  report(why: string): void;
}

/** A TCP connection through a WebSocket (docs/network.md). A message of bytes is data, and an empty one says that this
 *  side sends no more. Text is about the connection: from the tunnel first what became of it and then, now and then,
 *  nothing, to stay alive; from us how many bytes the phone has read. */
function dialTunnel(stream: Stream, tunnelUrl: string, host: string, port: number, {refuse, report}: Reports): void {
  const url = new URL(tunnelUrl);
  url.searchParams.set('host', host);
  url.searchParams.set('port', String(port));
  // Chrome opens one WebSocket to a server at a time. In this protocol it is open before the other side
  // answers, so a host that is slow to answer does not hold up the phone's other connections.
  const socket = new WebSocket(url, TUNNEL_PROTOCOL);
  socket.binaryType = 'arraybuffer';
  let unreported = 0;
  const conn: Conn = {
    onData(bytes: Uint8Array<ArrayBuffer>) {
      if (socket.bufferedAmount > TUNNEL_BACKLOG) return 0;
      socket.send(bytes);
      return bytes.length;
    },
    onEnd: () => socket.send(new Uint8Array()),
  };
  socket.onmessage = ({data}: MessageEvent<ArrayBuffer | string>) => {
    if (data === 'open') stream.open(conn);
    else if (typeof data === 'string') {
      if (data) refuse(...(TUNNEL_REFUSALS[data] ?? [ECONNREFUSED, data]));
    } else if (data.byteLength) stream.send(new Uint8Array(data));
    else stream.end();
  };
  stream.onRead = bytes => {
    unreported += bytes;
    if (unreported < TUNNEL_REPORT) return;
    socket.send(String(unreported));
    unreported = 0;
  };
  socket.onclose = ({reason}) => {
    refuse(ECONNREFUSED, 'the tunnel did not connect');
    if (stream.break()) report(reason ? `cut off: ${reason}` : 'cut off');
  };
  stream.onDrop = () => socket.close();
}

const DATAGRAM_HEADER = 9;

/** A UDP socket of the phone. The page can send no datagrams, so only the time
 *  servers answer; the rest is lost, as on any network. */
class Datagrams {
  readonly #slot: Slot;
  readonly #now: () => number;

  constructor(slot: Slot, now: () => number) {
    this.#slot = slot;
    this.#now = now;
  }

  drop(): void {}

  pump(): boolean {
    const tail = this.#slot.get(TX_TAIL);
    const queued = this.#slot.queued(tail);
    if (!queued?.length) return false;
    let at = 0;
    while (at + 2 <= queued.length) {
      const size = 2 + (queued[at] | (queued[at + 1] << 8));
      if (size < DATAGRAM_HEADER || size > TX_SIZE) at = queued.length;
      else if (at + size > queued.length) break;
      else {
        this.#send(queued.subarray(at, at + size));
        at += size;
      }
    }
    this.#slot.set(TX_TAIL, tail + at);
    return at > 0;
  }

  #send(frame: Uint8Array): void {
    const view = new DataView(frame.buffer, frame.byteOffset, frame.length);
    const payload = DATAGRAM_HEADER + frame[8];
    if (payload > frame.length || view.getUint16(6, true) !== NTP_PORT) return;
    const name = new TextDecoder().decode(frame.subarray(DATAGRAM_HEADER, payload));
    const server = name ? TIME_SERVERS.indexOf(name) : view.getUint32(2, true) - TIME_ADDRESS;
    if (server < 0 || server >= TIME_SERVERS.length) return;
    const answer = answerTime(frame.subarray(payload), this.#now());
    if (answer) this.#receive(TIME_ADDRESS + server, NTP_PORT, answer);
  }

  #receive(address: number, port: number, payload: Uint8Array): void {
    const frame = new Uint8Array(DATAGRAM_HEADER + payload.length);
    const view = new DataView(frame.buffer);
    view.setUint16(0, frame.length - 2, true);
    view.setUint32(2, address, true);
    view.setUint16(6, port, true);
    frame.set(payload, DATAGRAM_HEADER);
    const head = this.#slot.get(RX_HEAD);
    if (this.#slot.room(head) < frame.length) return;
    this.#slot.put(head, frame);
    this.#slot.set(RX_HEAD, head + frame.length);
  }
}

const NTP_PORT = 123;
const NTP_PACKET = 48;
const NTP_CLIENT = 3;
const NTP_SERVER = 4;
/** Seconds from 1900 to 1970. */
const NTP_UNIX = 2_208_988_800;

/** The servers the phone asks (runtime/open/sntp.rs). It wants two that agree and
 *  takes one address for one server, so each has its own: 192.0.2.1 and up,
 *  which are nobody's (RFC 5737). */
const TIME_SERVERS = ['time.cloudflare.com', 'time.google.com', 'pool.ntp.org'];
const TIME_ADDRESS = 0xc000_0201;

/** An SNTP server's answer (RFC 4330). */
function answerTime(request: Uint8Array, unixMs: number): Uint8Array | null {
  if (request.length < NTP_PACKET || (request[0] & 7) !== NTP_CLIENT) return null;
  const answer = new Uint8Array(NTP_PACKET);
  const view = new DataView(answer.buffer);
  answer[0] = (request[0] & 0x38) | NTP_SERVER;
  answer[1] = 2;
  answer[2] = request[2];
  view.setInt8(3, -10); // 2^-10 s: Date.now() counts milliseconds
  const seconds = Math.floor(unixMs / 1000) + NTP_UNIX;
  const fraction = Math.floor(((unixMs % 1000) / 1000) * 2 ** 32);
  // Reference, receive and transmit time; between them the request's own stamp.
  for (const at of [16, 32, 40]) {
    view.setUint32(at, seconds);
    view.setUint32(at + 4, fraction);
  }
  answer.set(request.subarray(40, 48), 24);
  return answer;
}

function dotted(address: number): string {
  return [24, 16, 8, 0].map(shift => (address >>> shift) & 255).join('.');
}

/** Whether inet_aton would take the name for an address: "127.1", "0x7f000001". */
function isAddress(name: string): boolean {
  return /^(0x[\da-f]*|\d+)(\.(0x[\da-f]*|\d+)){0,3}$/i.test(name);
}
