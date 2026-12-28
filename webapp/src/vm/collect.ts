/**
 * Safari keeps machine code that TinyARM has replaced until every thread of the page has collected its garbage since,
 * and a quiet thread never does. Core 0 says on this channel when it is time (TinyARM's docs/GUIDE.md, "Browser demo").
 */
const CHANNEL = 'tinyarm-collect';

type Movable = ArrayBuffer & {transfer(): Movable};

let rounds = 8;
let moved: Movable | undefined;
let channel: BroadcastChannel | undefined;

/**
 * Safari counts a buffer again each time it changes hands. Nobody writes to this one, so it takes no memory. It is small
 * because Safari lets about as much garbage pile up as a thread keeps.
 */
export function collect(): void {
  try {
    moved ??= new ArrayBuffer(1 << 25) as Movable;
    for (let i = 0; i < rounds; i++) moved = moved.transfer();
  } catch {
    // It only keeps Safari fast.
  }
}

/** Once in every thread, and again when it gets the machine's memory or gives it up: with that it takes more. */
export function collectWithCores(machineBytes = 0): void {
  rounds = Math.max(8, machineBytes / 2 ** 22);
  try {
    channel ??= new BroadcastChannel(CHANNEL);
    channel.onmessage = collect;
  } catch {
    // Some browsers refuse it to a page that gets no storage.
  }
}

/** An audio worklet has no such channel: the page passes the message on, as long as there is sound. */
export function passOn({port, context}: AudioWorkletNode): void {
  try {
    const toWorklet = new BroadcastChannel(CHANNEL);
    toWorklet.onmessage = () => port.postMessage(null);
    context.addEventListener('statechange', () => context.state === 'closed' && toWorklet.close());
  } catch {
    // As above.
  }
}
