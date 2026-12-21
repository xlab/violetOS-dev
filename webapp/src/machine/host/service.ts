/**
 * The host side of the phone runs in one worker (host-worker.ts): a loop that
 * gives each service a pass over guest memory. Nothing in guest memory tells the
 * host that it changed, so the loop polls: fast while something moves, slowly
 * otherwise.
 */
export interface HostService {
  /** Looks once and never blocks. True when it moved something: pass again soon. */
  pass(now: number): boolean;
  close(): void;
}

/** One TCP connection the phone made, as the host sees it. */
export interface Conn {
  /** Phone -> host. Returns how many bytes it took; the rest is offered again. */
  onData(bytes: Uint8Array): number;
  /** The phone closed its sending side, or the connection is gone. Called once. */
  onEnd(): void;
}

export interface ConnSink {
  /** Host -> phone. Bytes queue until the phone reads them; `queued` says how many wait.
   *  The array is kept, not copied: do not write to it afterwards. */
  send(bytes: Uint8Array): void;
  readonly queued: number;
  end(): void;
}

/** Answers connections to a name, in the page: 'shell.violet:7681'. */
export type Endpoint = (sink: ConnSink) => Conn;
