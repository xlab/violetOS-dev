import {afterEach, beforeEach, describe, expect, test, vi} from 'vitest';
import {ModelGuest} from './host/model-guest';
import type {PagePort} from './host/serve';
import type {ShellHubOptions} from './host/shell-hub';
import {createMachine, type MachineOptions} from './machine';
import type {Machine, MachineState, VmExit, VmOptions} from './types';

/** The other parts of the host have their own tests. These say what the Machine did with them. */
const streams = vi.hoisted(() => ({
  calls: [] as string[],
  hub: null as ShellHubOptions | null,
  panes: [] as MessagePort[],
  micProblem: (_text: string) => {},
}));
vi.mock('./audio-out', () => ({
  createAudioOut: () => ({
    ring: new SharedArrayBuffer(16),
    setMuted: (muted: boolean) => streams.calls.push(`muted ${muted}`),
    close() {},
  }),
}));
vi.mock('./microphone', () => ({
  createMicrophone: (onProblem: (text: string) => void) => {
    streams.micProblem = onProblem;
    return {ring: new SharedArrayBuffer(1 << 17), listen: (on: boolean) => streams.calls.push(`microphone ${on ? 'on' : 'off'}`)};
  },
}));
vi.mock('./pane-transport', () => ({
  createPaneTransport: (port: MessagePort) => ({
    connect: () => port.postMessage('connect'),
    disconnect() {},
    sendInput: (text: string) => port.postMessage(text),
    sendBytes() {},
    resize() {},
  }),
  runCommand: async () => ({code: 0, output: ''}),
}));
vi.mock('./host/audio-feed', () => ({createAudioFeed: () => ({pass: () => false, close: () => streams.calls.push('sound closed')})}));
vi.mock('./host/net-relay', () => ({
  createNetRelay: (_ram: unknown, options: {endpoints: Map<string, unknown>}) => {
    streams.calls.push(`net to ${[...options.endpoints.keys()]}`);
    return {pass: () => false, close: () => streams.calls.push('net closed')};
  },
}));
vi.mock('./host/shell-hub', () => ({
  SHELL_ENDPOINT: 'shell.violet:7681',
  createShellHub: (options: ShellHubOptions) => {
    streams.hub = options;
    return {
      endpoint: () => ({}),
      attach(port: MessagePort) {
        streams.panes.push(port);
        port.onmessage = ({data}) => streams.calls.push(`pane: ${data}`);
      },
      phoneReady: () => streams.calls.push('phone ready'),
      tick() {},
      close() {},
    };
  },
}));

const RealChannel = MessageChannel;
class FairChannel {
  readonly port1 = {onmessage: () => {}};
  readonly port2 = {postMessage: () => void setImmediate(() => this.port1.onmessage())};
}

/** host-worker.ts on this thread: messages still go through a real port. */
class HereWorker {
  onmessage: ((event: MessageEvent) => void) | null = null;
  onerror: ((event: ErrorEvent) => void) | null = null;
  readonly #port: MessagePort;

  constructor(url: URL) {
    expect(url.pathname).toMatch(/machine\/host-worker\.ts$/);
    const {port1, port2} = new MessageChannel();
    this.#port = port1;
    port1.onmessage = event => this.onmessage?.(event);
    ports.push(port1, port2);
    void import('./host/serve').then(({serveHost}) => {
      // Node runs messages that ports send each other before any timer; browsers are fair.
      vi.stubGlobal('MessageChannel', FairChannel);
      serveHost(port2 as unknown as PagePort);
      vi.stubGlobal('MessageChannel', RealChannel);
    });
  }

  postMessage(message: unknown, transfer: Transferable[] = []): void {
    this.#port.postMessage(message, transfer);
  }
}

/** The machine that runs the tests may be busy. */
const PATIENCE = 15_000;
vi.setConfig({testTimeout: 2 * PATIENCE});

const ports: MessagePort[] = [];
const memory = new ModelGuest().memory.buffer;

/** A VM whose guest is the model, stepped by a timer. */
class ModelVm {
  readonly log: string[] = [];
  readonly boots: {guest: ModelGuest; options: VmOptions; exit(exit: VmExit): void}[] = [];
  failWith = '';
  delayMs = 0;
  bootHome = true;
  canGiveUp = false;
  #timer: ReturnType<typeof setInterval> | undefined;

  readonly start = async (options: VmOptions) => {
    this.log.push('start');
    options.onProgress({text: 'Downloading VioletOS', fraction: 0.5});
    await new Promise(resolve => {
      setTimeout(resolve, this.delayMs);
      if (this.canGiveUp) options.signal.onabort = resolve;
    });
    if (options.signal.aborted && this.canGiveUp) throw new Error('given up');
    if (this.failWith) throw new Error(this.failWith);
    const all = new Uint8Array(memory);
    all.fill(0, 0x0900_0000, 0x0931_0000);
    all.fill(0, 0x398b_5000, 0x398b_6000);
    const guest = new ModelGuest(memory);
    for (const [addr, value] of options.words) guest.set32(addr, value);
    guest.startDisplay();
    guest.startRuntime();
    guest.commit();
    guest.presents = 1;
    if (this.bootHome) guest.startHome();
    this.#timer = setInterval(() => guest.step(performance.now()), 2);
    let exit!: (exit: VmExit) => void;
    const exited = new Promise<VmExit>(resolve => (exit = resolve));
    this.boots.push({guest, options, exit});
    return {
      ram: guest.memory,
      uart0: guest.uart0,
      exited,
      stop: async () => {
        clearInterval(this.#timer);
        this.log.push('stop');
        exit({reason: 'stopped', message: ''});
      },
    };
  };

  get guest(): ModelGuest {
    return this.boots.at(-1)!.guest;
  }
}

let vm: ModelVm;
const machines: Machine[] = [];
function make(options?: MachineOptions): Machine {
  const machine = createMachine(vm.start, options);
  machines.push(machine);
  return machine;
}

beforeEach(() => {
  vm = new ModelVm();
  streams.calls.length = 0;
  streams.panes.length = 0;
  vi.stubGlobal('Worker', HereWorker);
});
afterEach(async () => {
  // All tests share the phone's memory: nothing may go on running in it.
  for (const machine of machines.splice(0)) await machine.stop();
  for (const port of [...ports.splice(0), ...streams.panes]) port.close();
  vi.unstubAllGlobals();
});

async function until(machine: Machine, what: (state: MachineState) => boolean): Promise<void> {
  await vi.waitFor(() => expect(what(machine.getState())).toBe(true), {timeout: PATIENCE, interval: 5});
}

describe('a boot', () => {
  test('goes through its phases, runs commands and turns off', async () => {
    const machine = make();
    const phases: string[] = [];
    machine.subscribe(() => {
      const {phase, detail} = machine.getState();
      if (phases.at(-1) !== `${phase}: ${detail}`) phases.push(`${phase}: ${detail}`);
    });
    expect(machine.frames()).toBeNull();
    await machine.start();
    const frames = machine.frames()!;
    expect(frames).toMatchObject({pixels: 0x3945_0000, record: 0x398b_5000, width: 720, height: 1600, stride: 2880});
    expect(new Int32Array(frames.buffer, frames.record, 1)[0]).toBe(0x5452_4944);

    await until(machine, ({phase, volume, apps}) => phase === 'running' && volume === 8 && apps.length > 0);
    expect(phases).toEqual([
      'starting: Starting VioletOS',
      'starting: Downloading VioletOS',
      'starting: Waiting for the first picture',
      'running: ',
    ]);
    expect(machine.getState().readyAt).toBeGreaterThan(0);

    machine.touch.contact(0, 10, 20, 1);
    machine.touch.liftAll();
    await machine.type('hello');
    expect(vm.guest.typed).toEqual(['hello']);
    expect(vm.guest.touches).toHaveLength(2);
    await expect(machine.launch('nothing')).rejects.toThrow('There is no app named "nothing".');

    await machine.stop();
    expect(machine.getState()).toMatchObject({phase: 'off', detail: '', commandsReady: false, readyAt: null, apps: []});
    expect(machine.frames()).toBeNull();
    expect(vm.log).toEqual(['start', 'stop']);
    expect(streams.calls).toEqual(expect.arrayContaining(['net closed', 'sound closed']));
    await expect(machine.home()).rejects.toThrow('The phone is off.');
  });

  test('says why it failed, and can start again', async () => {
    const machine = make();
    vm.failWith = 'This browser has too little memory.';
    await machine.start();
    expect(machine.getState()).toMatchObject({phase: 'failed', detail: 'This browser has too little memory.'});
    vm.failWith = '';
    await machine.start();
    await until(machine, ({phase}) => phase === 'running');
    await machine.stop();
  });

  test('understands the loader when it refuses the image', async () => {
    vm.bootHome = false;
    const machine = make();
    await machine.start();
    const text = new TextEncoder().encode('VioletOS loader: boot refused, reason 9\r\n');
    vm.boots[0].options.onSerial(text.subarray(0, 25));
    vm.boots[0].options.onSerial(text.subarray(25));
    await until(machine, ({phase}) => phase === 'failed');
    expect(machine.getState().detail).toContain('the apps do not match');
    let serial = '';
    machine.follow('serial', part => (serial += part));
    expect(serial).toContain('reason 9');
  });

  test('ends when the phone cannot read its disk, and an erased one is a fresh start', async () => {
    vm.bootHome = false;
    const eraseDisk = vi.fn(async () => {});
    const machine = make({eraseDisk});
    await machine.start();
    vm.guest.log('[open] /data: volume cl');
    await new Promise(resolve => setTimeout(resolve, 120));
    vm.guest.log('osed (DATA KEY)\n');
    await until(machine, ({phase}) => phase === 'failed');
    expect(machine.getState()).toMatchObject({diskUnreadable: true, detail: expect.stringContaining('cannot read its disk')});
    await vi.waitFor(() => expect(vm.log).toEqual(['start', 'stop']), {timeout: PATIENCE});
    await machine.eraseDisk();
    expect(machine.getState()).toMatchObject({phase: 'off', detail: '', diskUnreadable: false});
    vm.bootHome = true;
    await machine.start();
    await until(machine, ({phase}) => phase === 'running');
  });

  test('does not offer to erase a disk that was only not set up yet', async () => {
    vm.bootHome = false;
    const machine = make();
    await machine.start();
    vm.guest.log('[open] /data: volume closed (DATA NO ENTROPY)\n');
    await until(machine, ({phase}) => phase === 'failed');
    expect(machine.getState().diskUnreadable).toBe(false);
  });

  test('stopping while it starts still releases the disk', async () => {
    const machine = make();
    vm.delayMs = 30;
    const started = machine.start();
    await machine.stop();
    await started;
    expect(vm.log).toEqual(['start', 'stop']);
    expect(machine.getState().phase).toBe('off');
  });

  test('stopping while it downloads does not wait for the rest', async () => {
    const machine = make();
    vm.delayMs = 10 * PATIENCE;
    vm.canGiveUp = true;
    const started = machine.start();
    await machine.stop();
    await started;
    expect(vm.log).toEqual(['start']);
    expect(machine.getState()).toMatchObject({phase: 'off', detail: ''});
    vm.delayMs = 0;
    await machine.start();
    await until(machine, ({phase}) => phase === 'running');
    vm.boots[0].options.onUnkept('no place');
    expect(machine.getState().kept).toBe(false);
    await machine.stop();
    expect(machine.getState().kept).toBe(true);
  });

  test('two calls of start are one boot', async () => {
    const machine = make();
    await Promise.all([machine.start(), machine.start()]);
    expect(vm.log).toEqual(['start']);
    await machine.stop();
  });

  test.each([
    ['halted', 'off'],
    ['failed', 'failed'],
  ] as const)('a VM that %s by itself leaves the phone %s', async (reason, phase) => {
    const machine = make();
    await machine.start();
    vm.boots[0].exit({reason, message: 'core 2 trapped'});
    await until(machine, state => state.phase === phase && state.detail === 'core 2 trapped');
    await vi.waitFor(() => expect(vm.log).toEqual(['start', 'stop']), {timeout: PATIENCE});
  });
});

describe('a restart', () => {
  test('asks the phone, then boots once with a new session', async () => {
    const machine = make();
    await machine.start();
    await until(machine, ({commandsReady}) => commandsReady);
    const [before, {guest}] = [machine.frames(), vm.boots[0]];
    await machine.restart();
    expect(guest.commands).toContainEqual(expect.objectContaining({op: 15, arg0: 4}));
    expect(vm.log).toEqual(['start', 'stop', 'start']);
    const [first, second] = vm.boots.map(({options}) => new Map(options.words).get(0x4912_0008));
    expect(second).not.toBe(first);
    expect(machine.frames()).not.toBe(before);
    await until(machine, ({phase}) => phase === 'running');
    await machine.type('b');
    await machine.stop();
  });

  test('follows the phone when it asks on its own screen', async () => {
    const machine = make();
    await machine.start();
    await until(machine, ({phase}) => phase === 'running');
    vm.guest.set32(0x4900_2004, 3);
    await vi.waitFor(() => expect(vm.log).toEqual(['start', 'stop', 'start']), {timeout: PATIENCE});
    await until(machine, ({phase}) => phase === 'running');
    vm.guest.set32(0x4900_2004, 2);
    await until(machine, ({phase}) => phase === 'off');
    expect(vm.log).toEqual(['start', 'stop', 'start', 'stop']);
  });

  test('stays off when somebody turns the phone off meanwhile', async () => {
    const machine = make();
    await machine.start();
    const restarted = machine.restart();
    await machine.stop();
    await restarted;
    expect(machine.getState().phase).toBe('off');
    expect(vm.log).toEqual(['start', 'stop']);
  });
});

describe('the rest of the page', () => {
  test('a pane opened before the phone reaches the hub', async () => {
    const machine = make();
    machine.openPane().connect({onData() {}});
    await vi.waitFor(() => expect(streams.calls).toContain('pane: connect'), {timeout: PATIENCE});
  });

  test('shell: launched when Home is up; missing wins over what the hub says about its connection', async () => {
    const machine = make();
    await machine.start();
    await vi.waitFor(() => expect(streams.calls).toContain('phone ready'), {timeout: PATIENCE});
    expect(streams.calls).toContain('net to shell.violet:7681');
    await streams.hub!.launch();
    expect(vm.guest.front).toBe('home');
    streams.hub!.onPhase('connected');
    await until(machine, ({shell}) => shell === 'connected');

    vm.guest.apps = [];
    await expect(streams.hub!.launch()).rejects.toThrow('did not start');
    streams.hub!.onPhase('lost');
    await until(machine, ({shell}) => shell === 'missing');
    await machine.stop();
    expect(machine.getState().shell).toBe('waiting');
  });

  test('does what the shell asks, and says and writes down what it could not', async () => {
    const machine = make();
    let host = '';
    machine.follow('host', text => (host += text));
    await machine.start();
    await until(machine, ({phase}) => phase === 'running');
    const ask = streams.hub!.onHostRequest;
    await expect(ask('open chess')).resolves.toBe('ok');
    await until(machine, ({frontApp}) => frontApp === 'chess');
    await expect(ask('home')).resolves.toBe('ok');
    await until(machine, ({frontApp}) => frontApp === 'home');
    await expect(ask('open nothing')).resolves.toBe('There is no app named "nothing".');
    await expect(ask('reboot')).resolves.toBe('this page does not know that request');
    await vi.waitFor(() => expect(host).toContain('shell: reboot: this page does not know that request'), {timeout: PATIENCE});
    expect(host).toContain('shell: open nothing: There is no app named "nothing".');
    expect(vm.log).toEqual(['start']);
    await machine.stop();
    await expect(ask('home')).resolves.toBe('The phone is off.');
  });

  test('gives the page the web addresses that a program opens, and refuses those that mislead', async () => {
    const machine = make();
    const opened: string[] = [];
    const stop = machine.onOpenPage(url => opened.push(url));
    await machine.start();
    await until(machine, ({phase}) => phase === 'running');
    const ask = streams.hub!.onHostRequest;
    for (const address of ['https://example.com/a?b=1&c=%20#d', 'HTTP://Bücher.example'])
      await expect(ask(`open ${address}`)).resolves.toBe('ok');
    for (const address of ['https://', 'https://exa mple.com', 'https://bank.example@evil.example/', 'https://:x@evil.example/'])
      await expect(ask(`open ${address}`)).resolves.not.toBe('ok');
    await expect(ask('open javascript:alert(1)')).resolves.toBe('There is no app named "javascript:alert(1)".');
    const pages = ['https://example.com/a?b=1&c=%20#d', 'http://xn--bcher-kva.example/'];
    await vi.waitFor(() => expect(opened).toEqual(pages), {timeout: PATIENCE});
    stop();
    await ask('open https://example.com/');
    await machine.stop();
    expect(opened).toEqual(pages);
  });

  test('takes the microphone while the phone listens, and never keeps it after a boot', async () => {
    const machine = make();
    await machine.start();
    await until(machine, ({phase}) => phase === 'running');
    expect(streams.calls.filter(call => call.startsWith('microphone'))).toEqual([]);
    const heard = async (call: string) => {
      await vi.waitFor(() => expect(streams.calls).toContain(call), {timeout: PATIENCE});
      streams.calls.length = 0;
    };
    vm.guest.set32(0x4920_4030, 1);
    await heard('microphone on');
    streams.micProblem('Connect one.');
    expect(machine.getState().micProblem).toBe('Connect one.');
    vm.guest.set32(0x4920_4030, 0);
    await heard('microphone off');
    vm.guest.set32(0x4920_4030, 1);
    await heard('microphone on');
    const stopped = machine.stop();
    expect(streams.calls).toEqual(['microphone off']);
    await stopped;
    expect(streams.calls).not.toContain('microphone on');
    expect(machine.getState().micProblem).toBe('');
  });

  test('erases the disk only while off', async () => {
    const eraseDisk = vi.fn(async () => {});
    const machine = make({eraseDisk});
    await machine.start();
    await expect(machine.eraseDisk()).rejects.toThrow('Turn the phone off first.');
    await machine.stop();
    await machine.eraseDisk();
    expect(eraseDisk).toHaveBeenCalledTimes(1);
  });

  test('keeps the muted switch over a restart', async () => {
    const machine = make();
    machine.setMuted(true);
    await machine.start();
    await machine.restart();
    expect(machine.getState().muted).toBe(true);
    expect(streams.calls).toContain('muted true');
    await machine.stop();
  });
});
