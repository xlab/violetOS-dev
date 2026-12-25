import homeUrl from './home.png?url';
import {
  SCREEN_HEIGHT,
  SCREEN_WIDTH,
  type FrameSource,
  type LogStream,
  type Machine,
  type MachineState,
  type PaneTransport,
  type PhoneApp,
} from '../types';

const RECORD = SCREEN_WIDTH * SCREEN_HEIGHT * 4;
const DIRTY = 0x54524944;
const APPS = ['home', 'agent', 'arcade', 'calculator', 'chess', 'compass', 'health', 'maps', 'music', 'notes', 'recorder', 'settings', 'store'];

/** A picture of Home that shows touches as dots, and a shell that echoes. */
export function createMockMachine({startDelayMs = 900} = {}): Machine {
  const buffer = new SharedArrayBuffer(RECORD + 32);
  const pixels = new Uint8Array(buffer);
  const record = new Int32Array(buffer, RECORD, 8);
  const source: FrameSource = {
    buffer,
    pixels: 0,
    record: RECORD,
    width: SCREEN_WIDTH,
    height: SCREEN_HEIGHT,
    stride: SCREEN_WIDTH * 4,
  };
  let clean: Uint8Array | null = null;
  const listeners = new Set<() => void>();
  const pageListeners = new Set<(url: string) => void>();
  const logs: Record<LogStream, {text: string; listeners: Set<(text: string) => void>}> = {
    serial: {text: '', listeners: new Set()},
    runtime: {text: '', listeners: new Set()},
    host: {text: '', listeners: new Set()},
  };
  let state: MachineState = {
    phase: 'off',
    detail: '',
    progress: null,
    touchReady: false,
    commandsReady: false,
    screen: 'awake',
    locked: false,
    frontApp: '',
    volume: null,
    muted: false,
    apps: [],
    fps: 0,
    readyAt: null,
    kept: true,
    shell: 'waiting',
    micProblem: '',
    diskUnreadable: false,
  };
  const set = (next: Partial<MachineState>) => {
    state = {...state, ...next};
    for (const listener of listeners) listener();
  };
  const log = (stream: LogStream, text: string) => {
    logs[stream].text += text;
    for (const listener of logs[stream].listeners) listener(text);
  };
  const commit = (y0: number, y1: number) => {
    record[1] = y0;
    record[2] = y1;
    record[0] = DIRTY;
    Atomics.add(record, 3, 1);
  };
  const wait = (ms: number) => new Promise(resolve => setTimeout(resolve, ms));
  const front = (name: string) =>
    set({frontApp: name, apps: state.apps.map((app): PhoneApp => ({...app, front: app.name === name, running: app.running || app.name === name}))});

  async function start() {
    if (state.phase === 'starting' || state.phase === 'booting' || state.phase === 'running') return;
    set({phase: 'starting', detail: 'Downloading VioletOS', progress: 0});
    for (let step = 1; step <= 4; step++) {
      await wait(startDelayMs / 4);
      set({progress: step / 4});
    }
    log('serial', 'Bootstrapping kernel\r\nBooting all finished, dropped to user space\r\n');
    set({phase: 'booting', detail: '', progress: null});
    if (!clean) {
      const bitmap = await createImageBitmap(await (await fetch(homeUrl)).blob());
      const canvas = new OffscreenCanvas(SCREEN_WIDTH, SCREEN_HEIGHT);
      const context = canvas.getContext('2d')!;
      context.drawImage(bitmap, 0, 0);
      const rgba = context.getImageData(0, 0, SCREEN_WIDTH, SCREEN_HEIGHT).data;
      clean = new Uint8Array(rgba.length);
      for (let at = 0; at < rgba.length; at += 4) clean.set([rgba[at + 2], rgba[at + 1], rgba[at], 0], at);
    }
    pixels.set(clean);
    commit(0, SCREEN_HEIGHT);
    await wait(startDelayMs / 2);
    log('runtime', '[open] started /apps/home as pid 100\n[open] home: ready\n');
    set({
      phase: 'running',
      touchReady: true,
      commandsReady: true,
      frontApp: 'home',
      volume: 8,
      readyAt: performance.now(),
      shell: 'connected',
      apps: APPS.map(name => ({name, title: name[0].toUpperCase() + name.slice(1), running: name === 'home', front: name === 'home'})),
    });
  }

  async function stop() {
    pixels.fill(0, 0, RECORD);
    set({phase: 'off', touchReady: false, commandsReady: false, shell: 'waiting', apps: [], frontApp: '', volume: null, readyAt: null});
  }

  function dot(x: number, y: number) {
    const r = 14;
    const [y0, y1] = [Math.max(0, y - r), Math.min(SCREEN_HEIGHT, y + r)];
    for (let row = y0; row < y1; row++)
      for (let col = Math.max(0, x - r); col < Math.min(SCREEN_WIDTH, x + r); col++)
        if ((row - y) ** 2 + (col - x) ** 2 < r * r) pixels.set([0xec, 0x5b, 0x24, 0], (row * SCREEN_WIDTH + col) * 4);
    commit(y0, y1);
  }

  function reply(line: string): string {
    const [name, ...args] = line.trim().split(/\s+/);
    if (!name) return '';
    if (name === 'echo') return `${args.join(' ')}\r\n`;
    if (name === 'ls') return 'apps  bin  data  dev  tmp\r\n';
    if (name === 'help') return 'mock shell: echo, ls, xdg-open ADDRESS [SECONDS], help\r\n';
    if (name === 'xdg-open' && args[0]) {
      setTimeout(() => {
        for (const listener of pageListeners) listener(args[0]);
      }, Number(args[1] ?? 0) * 1000);
      return '';
    }
    return `${name}: not found\r\n`;
  }

  function openPane(): PaneTransport {
    let onData: ((bytes: Uint8Array) => void) | null = null;
    let line = '';
    const print = (text: string) => onData?.(new TextEncoder().encode(text));
    const prompt = () => print('\x1b[35mviolet\x1b[0m:\x1b[34m/data\x1b[0m$ ');
    return {
      connect(callbacks) {
        onData = callbacks.onData;
        print('VioletOS mock shell\r\n');
        prompt();
      },
      disconnect() {
        onData = null;
      },
      sendInput(text) {
        for (const ch of text) {
          if (ch === '\r') {
            print(`\r\n${reply(line)}`);
            line = '';
            prompt();
          } else if (ch === '\x7f') {
            if (line) print('\b \b');
            line = line.slice(0, -1);
          } else if (ch >= ' ') {
            line += ch;
            print(ch);
          }
        }
      },
      sendBytes(bytes) {
        this.sendInput(new TextDecoder().decode(bytes));
      },
      resize() {},
    };
  }

  const down = new Map<number, [number, number]>();
  return {
    getState: () => state,
    subscribe(listener) {
      listeners.add(listener);
      return () => void listeners.delete(listener);
    },
    start,
    stop,
    async restart() {
      await stop();
      await start();
    },
    async eraseDisk() {},
    frames: () => (state.phase === 'off' ? null : source),
    touch: {
      contact(slot, x, y, touchState) {
        const at: [number, number] = [Math.trunc(x), Math.trunc(y)];
        log('host', `touch ${slot} ${touchState} ${at}\n`);
        if (touchState === 3) down.delete(slot);
        else down.set(slot, at);
        dot(...at);
        if (!down.size && clean) {
          setTimeout(() => {
            if (down.size || !clean) return;
            pixels.set(clean);
            commit(0, SCREEN_HEIGHT);
          }, 400);
        }
      },
      liftAll: () => down.clear(),
    },
    sideKey(key, pressed) {
      log('host', `${key} ${pressed ? 'down' : 'up'}\n`);
      if (pressed) return;
      if (key === 'power') set({screen: state.screen === 'awake' ? 'asleep' : 'awake'});
      else set({volume: Math.max(0, Math.min(15, (state.volume ?? 8) + (key === 'volume-up' ? 1 : -1)))});
    },
    home: async () => front('home'),
    launch: async app => front(app),
    type: async text => log('host', `type ${JSON.stringify(text)}\n`),
    key: async usage => log('host', `key 0x${usage.toString(16)}\n`),
    setMuted: muted => set({muted}),
    async screenshot() {
      const canvas = new OffscreenCanvas(SCREEN_WIDTH, SCREEN_HEIGHT);
      const image = new ImageData(SCREEN_WIDTH, SCREEN_HEIGHT);
      for (let at = 0; at < RECORD; at += 4) image.data.set([pixels[at + 2], pixels[at + 1], pixels[at], 255], at);
      canvas.getContext('2d')!.putImageData(image, 0, 0);
      return canvas.convertToBlob({type: 'image/png'});
    },
    openPane,
    async run(command, onOutput, signal) {
      await wait(150);
      signal?.throwIfAborted();
      const output = reply(command).replaceAll('\r\n', '\n');
      onOutput?.(output);
      return {code: output.endsWith('not found\n') ? 127 : 0, output};
    },
    onOpenPage(listener) {
      pageListeners.add(listener);
      return () => void pageListeners.delete(listener);
    },
    follow(stream, listener) {
      const entry = logs[stream];
      if (entry.text) listener(entry.text);
      entry.listeners.add(listener);
      return () => void entry.listeners.delete(listener);
    },
  };
}
