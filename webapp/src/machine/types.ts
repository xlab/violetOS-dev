/**
 * What the parts of the page agree on.
 *
 *   vm/        runs TinyARM: gives a VmHandle (guest RAM, one serial input)
 *   machine/   speaks VioletOS's memory protocols on that RAM: gives a Machine
 *   phone/     draws a Machine's screen and sends it touches and keys
 *   terminal/  shows a Machine's shell in panes
 *   app/       everything around them
 *
 * Parts import types from here and nothing else from each other, except the
 * two components app/ mounts: phone/phone-panel and terminal/terminal-panes.
 */

export const SCREEN_WIDTH = 720;
export const SCREEN_HEIGHT = 1600;

/* ------------------------------------------------------------- vm -> machine */

/** Guest-physical address and 32-bit value, stored before the first instruction. */
export type BootWord = readonly [addr: number, value: number];

export interface VmOptions {
  /** Added to the words every boot needs (vm/ knows none of the host protocols). */
  words: readonly BootWord[];
  onProgress(progress: VmProgress): void;
  /** Bytes the guest wrote to UART0: kernel, supervisor and services. */
  onSerial(bytes: Uint8Array): void;
  /** The browser has no place for the disk: it is in memory and goes with the VM. */
  onUnkept(why: string): void;
  /** Gives up a start that has not finished. Afterwards stop() is the way. */
  signal: AbortSignal;
}

export interface VmProgress {
  /** What is happening, for people: "Downloading VioletOS". */
  text: string;
  /** 0..1, or null when there is nothing to measure. */
  fraction: number | null;
}

export interface VmExit {
  /** 'stopped' after stop(); 'halted' when the guest ended by itself; 'failed' otherwise. */
  reason: 'stopped' | 'halted' | 'failed';
  message: string;
}

/** Guest RAM inside the VM's shared WebAssembly memory. Structured-cloneable. */
export interface GuestMemory {
  buffer: SharedArrayBuffer;
  /** Byte offset in `buffer` of guest-physical address `base`. */
  offset: number;
  /** 0x40000000. */
  base: number;
  /** 0x40000000 (1 GiB). */
  size: number;
}

/** The host's end of UART0's receiver. Structured-cloneable; one writer at a time. */
export interface UartPort {
  /** Ring the VM reads: Int32 read index, Int32 write index, then the bytes. */
  ring: SharedArrayBuffer;
  /** The VM's memory and the byte offset in it of the word its boot core sleeps on. */
  wake: {buffer: SharedArrayBuffer; offset: number};
}

/** What an app draws with the browser's graphics chip (docs/specs/gpu.md 6). It lies behind the phone's screen and shows
 *  where the app leaves its own pixels transparent. */
export interface GpuLayer {
  /** A worker draws on it. The page only gives it its place. */
  canvas: HTMLCanvasElement;
  /** 8 Int32 that the worker writes: 0 rises at every change, 1 whether it shows, 2 to 5 its x, y, width and height in the
   *  phone's pixels, 6 pictures shown. */
  scene: SharedArrayBuffer;
  /** The size of the canvas, in the display's pixels. */
  fit(width: number, height: number): void;
  /** The picture that shows now, or null when none does. */
  read(): Promise<LayerPicture | null>;
}

/** A part of the phone's screen, and what is there. */
export interface LayerPicture {
  x: number;
  y: number;
  width: number;
  height: number;
  /** R, G, B, A of `width` times `height` pixels, the top row first. */
  data: Uint8ClampedArray;
}

export interface VmHandle {
  ram: GuestMemory;
  uart0: UartPort;
  /** Null: this phone has no graphics chip. */
  layer?: GpuLayer | null;
  exited: Promise<VmExit>;
  /** Stops every core and flushes the disk. Resolves once the disk is released. */
  stop(): Promise<void>;
}

export type StartVm = (options: VmOptions) => Promise<VmHandle>;

/* --------------------------------------------------------- machine -> the page */

export type MachinePhase =
  /** Nothing runs. */
  | 'off'
  /** Files, workers, first instructions: nothing on the screen yet. */
  | 'starting'
  /** The screen shows something; Home is not up yet. */
  | 'booting'
  | 'running'
  | 'failed';

export type ShellPhase = 'waiting' | 'connected' | 'lost' | 'missing';

export interface PhoneApp {
  /** 'chess': what launch() takes. */
  name: string;
  title: string;
  running: boolean;
  front: boolean;
}

/** An immutable snapshot; a change gives a new object (useSyncExternalStore). */
export interface MachineState {
  phase: MachinePhase;
  /** For people. While starting: the step. When failed: why. While it runs: what is
   *  unusual ('Turning off', a slow start). Else ''. */
  detail: string;
  /** 0..1 while starting, when it can be measured. */
  progress: number | null;
  /** Touches reach the phone (its Display service adopted this session). */
  touchReady: boolean;
  /** Commands work: home(), launch(), type(), key(). */
  commandsReady: boolean;
  screen: 'awake' | 'asleep';
  locked: boolean;
  /** Name of the app in front, or ''. */
  frontApp: string;
  /** 0..15 as the phone reports it, or null before its Audio service runs. */
  volume: number | null;
  muted: boolean;
  apps: readonly PhoneApp[];
  /** This browser keeps the phone's disk. Not so in most private windows. */
  kept: boolean;
  /** 'failed' because the phone cannot read its disk: only eraseDisk() helps if another start does not. */
  diskUnreadable: boolean;
  /** Frames the phone committed in the last second. */
  fps: number;
  /** performance.now() when Home came up, or null. */
  readyAt: number | null;
  shell: ShellPhase;
  /** For people, while the phone listens and hears nothing: why, and what to do. Else ''. */
  micProblem: string;
}

/** Where to read the screen. The guest writes, the reader copies (docs/specs/phone-controller.md 2). */
export interface FrameSource {
  buffer: SharedArrayBuffer;
  /** Byte offset of the first pixel: B, G, R, A. The alpha counts only where the layer shows. */
  pixels: number;
  /** Byte offset of the dirty record. */
  record: number;
  width: number;
  height: number;
  /** Bytes per row. */
  stride: number;
  layer?: GpuLayer | null;
}

/** 1 down, 2 move, 3 up. */
export type TouchState = 1 | 2 | 3;

export interface TouchInput {
  /** One finger (slot 0..5) at a guest pixel. Out-of-range positions are clamped. */
  contact(slot: number, x: number, y: number, state: TouchState): void;
  /** Lifts every finger that is down: blur, hidden page, reset. */
  liftAll(): void;
}

export type SideKey = 'power' | 'volume-up' | 'volume-down';

export type LogStream = 'serial' | 'runtime' | 'host';

/** A pane's byte stream to the shell (same shape as microterm's). */
export interface PaneTransport {
  connect(
    callbacks: {
      /** A promise says when the bytes are drawn: the phone is held back until then. */
      onData(bytes: Uint8Array): void | Promise<void>;
      /** The program ended or the phone went away. The pane may connect() again. */
      onExit?(info: {code: number | null; message: string}): void;
      onError?(message: string): void;
    },
    size?: {cols: number; rows: number},
  ): void;
  disconnect(): void;
  sendInput(text: string): void;
  sendBytes(bytes: Uint8Array): void;
  resize(cols: number, rows: number): void;
}

export interface Machine {
  getState(): MachineState;
  /** Returns the unsubscribe function. Bound: safe to pass around. */
  subscribe(listener: () => void): () => void;

  start(): Promise<void>;
  /** Like pulling the battery, after a flush of the disk. */
  stop(): Promise<void>;
  /** Asks the phone to restart; forces it when the phone does not answer. */
  restart(): Promise<void>;
  /** Forgets everything on the phone's disk. Only while off. */
  eraseDisk(): Promise<void>;

  /** Null until the VM's memory exists. A restart gives a new object. */
  frames(): FrameSource | null;
  touch: TouchInput;

  /** Held until the matching `down: false`. */
  sideKey(key: SideKey, down: boolean): void;
  /** Rejects with a message for people when the phone cannot. */
  home(): Promise<void>;
  launch(app: string): Promise<void>;
  /** Text into the app in front, whole characters. */
  type(text: string): Promise<void>;
  /** A key by USB HID usage: Enter 0x28, Escape 0x29, Backspace 0x2a, Tab 0x2b, arrows 0x4f-0x52. */
  key(usage: number): Promise<void>;
  setMuted(muted: boolean): void;
  /** The screen now, as a 720x1600 PNG. */
  screenshot(): Promise<Blob>;

  /** A new pane. Works before the shell is up: it connects when it can. */
  openPane(): PaneTransport;
  /** Runs one command line in a pane of its own and collects what it prints.
   *  Aborting ends its programs at once and rejects with the signal's reason. */
  run(
    command: string,
    onOutput?: (text: string) => void,
    signal?: AbortSignal,
  ): Promise<{code: number | null; output: string}>;
  /** A program on the phone has a web page to show, at this http or https address. Returns the unsubscribe function. */
  onOpenPage(listener: (url: string) => void): () => void;

  /** Replays what is kept, then follows. Returns the unsubscribe function. */
  follow(stream: LogStream, listener: (text: string) => void): () => void;
}
