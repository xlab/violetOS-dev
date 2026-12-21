import type {FromHost, Request, ToHost} from './messages';

type Event = Extract<FromHost, {type: 'state' | 'power' | 'microphone' | 'log' | 'broken'}>;

/** The page's end of the host worker. */
export class HostLink {
  readonly #worker: Worker;
  readonly #bell = new Int32Array(new SharedArrayBuffer(4));
  readonly #asked = new Map<number, {resolve(): void; reject(error: Error): void}>();
  #nextId = 1;
  #detached: (() => void) | null = null;

  constructor(options: {sound: SharedArrayBuffer; voice: SharedArrayBuffer; tunnelUrl: string | null}, onEvent: (event: Event) => void) {
    this.#worker = new Worker(new URL('../host-worker.ts', import.meta.url), {type: 'module', name: 'violet-host'});
    const broken = (message: string) => {
      onEvent({type: 'broken', message});
      this.#detached?.();
    };
    this.#worker.onmessage = ({data: message}: MessageEvent<FromHost>) => {
      if (message.type === 'answer') this.#answer(message.id, message.error);
      else if (message.type === 'detached') this.#detached?.();
      else if (message.type === 'broken') broken(message.message);
      else onEvent(message);
    };
    // The worker keeps its later errors to itself (host-worker.ts).
    this.#worker.onerror = event => broken(event.message || 'it did not load');
    this.send({type: 'init', bell: this.#bell.buffer, ...options});
  }

  send(message: ToHost, transfer: Transferable[] = []): void {
    this.#worker.postMessage(message, transfer);
    this.#ring();
  }

  request(request: Request): Promise<void> {
    const id = this.#nextId++;
    return new Promise((resolve, reject) => {
      this.#asked.set(id, {resolve, reject});
      this.send({type: 'request', id, request});
    });
  }

  /** Afterwards the worker does not touch the phone's memory again. */
  async detach(): Promise<void> {
    await new Promise<void>(resolve => {
      this.#detached = resolve;
      this.send({type: 'detach'});
    });
    for (const id of [...this.#asked.keys()]) this.#answer(id, 'The phone was turned off.');
  }

  /** The page's end of a new shell pane. */
  openPane(): MessagePort {
    const {port1, port2} = new MessageChannel();
    // Keys typed in a pane should not wait until the worker wakes up by itself.
    const post = port1.postMessage.bind(port1) as (message: unknown, options?: StructuredSerializeOptions) => void;
    port1.postMessage = (message: unknown, options?: StructuredSerializeOptions | Transferable[]) => {
      post(message, Array.isArray(options) ? {transfer: options} : options);
      this.#ring();
    };
    this.send({type: 'pane', port: port2}, [port2]);
    return port1;
  }

  #ring(): void {
    Atomics.add(this.#bell, 0, 1);
    Atomics.notify(this.#bell, 0);
  }

  #answer(id: number, error: string | null): void {
    const asked = this.#asked.get(id);
    this.#asked.delete(id);
    if (error === null) asked?.resolve();
    else asked?.reject(new Error(error));
  }
}
