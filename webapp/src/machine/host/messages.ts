import type {GuestMemory, LogStream, MachineState, SideKey, TouchState, UartPort} from '../types';

/** What the page asks the phone for and gets an answer to. */
export type Request =
  | {do: 'home'}
  | {do: 'launch'; app: string}
  | {do: 'type'; text: string}
  | {do: 'key'; usage: number}
  | {do: 'reboot'};

/** Page -> host worker. After each one the page rings the bell, which ends the worker's sleep. */
export type ToHost =
  | {type: 'init'; bell: SharedArrayBuffer; sound: SharedArrayBuffer; voice: SharedArrayBuffer; tunnelUrl: string | null}
  /** A boot begins. `session` is the one in its boot words, and names the boot in what comes back. */
  | {type: 'attach'; session: number; ram: GuestMemory; uart0: UartPort}
  /** Answered with 'detached': from then on the host leaves that memory alone. */
  | {type: 'detach'}
  | {type: 'contact'; slot: number; x: number; y: number; state: TouchState}
  | {type: 'lift'}
  | {type: 'side-key'; key: SideKey; down: boolean}
  | {type: 'battery'; percent: number}
  /** The page came back from the background. */
  | {type: 'resumed'}
  | {type: 'request'; id: number; request: Request}
  /** A shell pane: the other end of a pane-transport.ts. */
  | {type: 'pane'; port: MessagePort};

/** Host worker -> page. */
export type FromHost =
  | {type: 'state'; session: number; change: Partial<MachineState>}
  | {type: 'power'; session: number; want: 'off' | 'reboot'}
  /** The phone does not open its disk, and starts nothing without it. `why` is its own word. */
  | {type: 'disk-closed'; session: number; why: string}
  /** An app on the phone starts or stops to listen. */
  | {type: 'microphone'; session: number; wanted: boolean}
  /** A program on the phone has a web page to show. */
  | {type: 'open-page'; url: string}
  | {type: 'detached'}
  | {type: 'answer'; id: number; error: string | null}
  | {type: 'log'; stream: LogStream; text: string}
  /** The host cannot go on. */
  | {type: 'broken'; message: string};
