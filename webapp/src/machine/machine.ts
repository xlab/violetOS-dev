import {createAudioOut} from './audio-out';
import {bootWords, newSession} from './host/boot-words';
import {KeptLog} from './host/kept-log';
import {FRAME, FRAME_RECORD} from './host/layout';
import {HostLink} from './host/link';
import type {Request} from './host/messages';
import {screenshot} from './host/screenshot';
import {createMicrophone} from './microphone';
import {createPaneTransport, runCommand} from './pane-transport';
import {
  SCREEN_HEIGHT,
  SCREEN_WIDTH,
  type FrameSource,
  type GpuLayer,
  type GuestMemory,
  type LogStream,
  type Machine,
  type MachineState,
  type StartVm,
  type VmHandle,
} from './types';

export interface MachineOptions {
  /** Deletes the phone's disk. Called only while no VM has it. */
  eraseDisk?(): Promise<void>;
  /** WebSocket URL of a TCP tunnel for the phone's network. Without it only names that the page answers work. */
  tunnelUrl?: string;
}

const OFF: MachineState = {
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
  kept: true,
  diskUnreadable: false,
  fps: 0,
  readyAt: null,
  shell: 'waiting',
  micProblem: '',
};

/** Shown when the browser does not tell the battery's level. */
const BATTERY = 85;

/** The phone's own word for a first start with too little chance in its clock. The next one has more. */
const NO_ENTROPY = 'DATA NO ENTROPY';

/** What the loader says when it does not start the system (docs/specs/host-services.md 7). */
const REFUSALS: Record<string, string> = {
  1: 'the image has no manifest',
  2: 'the image is for another phone',
  3: 'the image is signed with an unknown key',
  4: 'the signature of the image is wrong',
  5: 'the image is older than one that ran before',
  6: 'the image does not say which apps belong to it',
  7: 'the kernel does not match the manifest',
  8: 'the root task does not match the manifest',
  9: 'the apps do not match the manifest',
};

/** From the start of a VM until its disk is released. */
interface Boot {
  session: number;
  /** Null until startVm() was called. */
  vm: Promise<VmHandle> | null;
  frames: FrameSource | null;
  /** Aborted when the boot ends: nobody waits for the rest of a download. */
  start: AbortController;
  ending: Promise<void> | null;
}

export function createMachine(startVm: StartVm, {eraseDisk, tunnelUrl}: MachineOptions = {}): Machine {
  const listeners = new Set<() => void>();
  const pageListeners = new Set<(url: string) => void>();
  const logs: Record<LogStream, KeptLog> = {serial: new KeptLog(), runtime: new KeptLog(), host: new KeptLog()};
  const sound = createAudioOut();
  const microphone = createMicrophone(micProblem => set({micProblem}), note);
  let state = OFF;
  let boot: Boot | null = null;
  let restarting: Promise<void> | null = null;
  let stops = 0;
  let brokenHost = '';
  let battery = BATTERY;

  const host = new HostLink({sound: sound.ring, voice: microphone.ring, tunnelUrl: tunnelUrl ?? null}, event => {
    switch (event.type) {
      case 'log':
        return logs[event.stream].append(event.text);
      case 'broken':
        brokenHost = `The part of this page that talks to the phone broke: ${event.message}. Reload the page.`;
        note(brokenHost);
        if (boot) void end(boot, 'failed', brokenHost);
        return;
      case 'state':
        if (event.session !== boot?.session || boot.ending) return;
        return set(event.change.phase === 'running' ? {...event.change, readyAt: performance.now()} : event.change);
      case 'microphone':
        if (event.session === boot?.session && !boot.ending) microphone.listen(event.wanted);
        return;
      case 'open-page':
        for (const listener of pageListeners) listener(event.url);
        return;
      case 'disk-closed': {
        if (event.session !== boot?.session || boot.ending) return;
        note(`the phone does not open its disk: ${event.why}`);
        if (event.why === NO_ENTROPY) return void end(boot, 'failed', 'The phone could not set up its disk this time.');
        void end(boot, 'failed', 'The phone cannot read its disk in this browser. If trying again does not help, erase the disk.', true);
        return;
      }
      case 'power':
        if (event.session !== boot?.session || boot.ending) return;
        note(event.want === 'off' ? 'the phone was switched off' : 'the phone asks for a restart');
        if (event.want === 'off') void end(boot, 'off');
        else void restart(false);
    }
  });

  function set(change: Partial<MachineState>): void {
    state = {...state, ...change};
    for (const listener of listeners) listener();
  }

  function note(line: string): void {
    logs.host.append(`${line}\n`);
  }

  async function start(): Promise<void> {
    // No await without need: a stop() right after start() has to find the boot.
    if (boot?.ending) await boot.ending;
    if (boot) return;
    if (brokenHost) return set({phase: 'failed', detail: brokenHost});
    const current: Boot = {session: newSession(), vm: null, frames: null, start: new AbortController(), ending: null};
    boot = current;
    set({...OFF, muted: state.muted, phase: 'starting', detail: 'Starting VioletOS'});
    const serial = new TextDecoder();
    let line = '';
    try {
      current.vm = startVm({
        words: bootWords({session: current.session, battery}),
        onProgress({text, fraction}) {
          if (!current.ending && !current.frames) set({detail: text, progress: fraction});
        },
        onUnkept(why) {
          note(why);
          if (!current.ending) set({kept: false});
        },
        signal: current.start.signal,
        onSerial(bytes) {
          const text = serial.decode(bytes, {stream: true});
          logs.serial.append(text);
          line = (line + text).slice(-200);
          const [, reason] = /boot refused, reason (\d+)\b/.exec(line) ?? [];
          if (reason) void end(current, 'failed', `VioletOS did not start: ${REFUSALS[reason] ?? `reason ${reason}`}.`);
        },
      });
      const vm = await current.vm;
      if (current.ending) return;
      current.frames = frameSource(vm.ram, vm.layer ?? null);
      set({detail: 'Waiting for the first picture', progress: null});
      host.send({type: 'attach', session: current.session, ram: vm.ram, uart0: vm.uart0});
      host.send({type: 'battery', percent: battery});
      void vm.exited.then(({reason, message}) => {
        if (current.ending) return;
        note(`the VM ended (${reason}): ${message}`);
        void end(current, reason === 'failed' ? 'failed' : 'off', message);
      });
    } catch (error) {
      await end(current, 'failed', error instanceof Error ? error.message : String(error));
    }
  }

  /** `phase` and `detail` are what the page shows afterwards. The first call for a boot decides. */
  function end(current: Boot, phase: 'off' | 'failed', detail = '', diskUnreadable = false): Promise<void> {
    return (current.ending ??= (async () => {
      microphone.listen(false);
      const after = {...OFF, muted: state.muted, phase, detail, diskUnreadable};
      set(phase === 'failed' ? after : {detail: 'Turning off', progress: null, touchReady: false, commandsReady: false});
      if (!brokenHost) await host.detach();
      current.frames = null;
      current.start.abort();
      const vm = await current.vm?.catch(() => null);
      await vm?.stop().catch(error => note(`stopping the VM: ${error}`));
      boot = null;
      set(after);
    })());
  }

  async function stop(): Promise<void> {
    stops++;
    if (boot) await end(boot, 'off');
    else set({...OFF, muted: state.muted});
  }

  /** `ask`: the phone has not saved its files for this yet. */
  function restart(ask: boolean): Promise<void> {
    return (restarting ??= (async () => {
      const before = stops;
      if (ask && state.commandsReady) {
        await host.request({do: 'reboot'}).catch(error => note(`restarting without the phone's help: ${error.message}`));
      }
      if (boot) await end(boot, 'off');
      if (stops === before) await start();
    })().finally(() => (restarting = null)));
  }

  function ask(request: Request): Promise<void> {
    if (boot?.frames) return host.request(request);
    return Promise.reject(new Error(boot ? 'The phone is still starting.' : 'The phone is off.'));
  }

  void watchBattery(percent => {
    battery = percent;
    host.send({type: 'battery', percent});
  });
  document.addEventListener('visibilitychange', () => {
    if (!document.hidden) host.send({type: 'resumed'});
  });

  return {
    getState: () => state,
    subscribe(listener) {
      listeners.add(listener);
      return () => void listeners.delete(listener);
    },
    start,
    stop,
    restart: () => restart(true),
    async eraseDisk() {
      if (boot) throw new Error('Turn the phone off first.');
      if (!eraseDisk) throw new Error('This page has no disk to erase.');
      await eraseDisk();
      if (state.diskUnreadable) set({phase: 'off', detail: '', diskUnreadable: false});
    },
    frames: () => boot?.frames ?? null,
    touch: {
      contact: (slot, x, y, touch) => host.send({type: 'contact', slot, x, y, state: touch}),
      liftAll: () => host.send({type: 'lift'}),
    },
    sideKey: (key, down) => host.send({type: 'side-key', key, down}),
    home: () => ask({do: 'home'}),
    launch: app => ask({do: 'launch', app}),
    type: text => ask({do: 'type', text}),
    key: usage => ask({do: 'key', usage}),
    setMuted(muted) {
      sound.setMuted(muted);
      set({muted});
    },
    async screenshot() {
      if (!boot?.frames) throw new Error('The phone is off.');
      return screenshot(boot.frames);
    },
    openPane: () => createPaneTransport(host.openPane()),
    run: (command, onOutput, signal) => runCommand(host.openPane(), command, onOutput, signal),
    onOpenPage(listener) {
      pageListeners.add(listener);
      return () => void pageListeners.delete(listener);
    },
    follow: (stream, listener) => logs[stream].follow(listener),
  };
}

function frameSource({buffer, offset, base}: GuestMemory, layer: GpuLayer | null): FrameSource {
  return {
    buffer,
    pixels: offset + FRAME - base,
    record: offset + FRAME_RECORD - base,
    width: SCREEN_WIDTH,
    height: SCREEN_HEIGHT,
    stride: SCREEN_WIDTH * 4,
    layer,
  };
}

/** Only Chromium browsers tell. */
async function watchBattery(onPercent: (percent: number) => void): Promise<void> {
  const {getBattery} = navigator as {getBattery?: () => Promise<EventTarget & {level: number}>};
  const battery = await getBattery?.call(navigator).catch(() => null);
  if (!battery) return;
  const tell = () => onPercent(Math.round(battery.level * 100));
  battery.addEventListener('levelchange', tell);
  tell();
}
