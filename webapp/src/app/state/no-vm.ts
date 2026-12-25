import type {Machine, MachineState} from '../../machine/types';

/** The phone of a page that cannot run the VM: always failed, and it says why.
 *  The rest of the window works as usual. */
export function machineWithoutVm(why: string): Machine {
  const state: MachineState = {
    phase: 'failed',
    detail: why,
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
    fps: 0,
    readyAt: null,
    shell: 'waiting',
    micProblem: '',
    diskUnreadable: false,
  };
  const refuse = () => Promise.reject(new Error(why));
  const nothing = () => {};
  return {
    getState: () => state,
    subscribe: () => nothing,
    start: refuse,
    stop: async () => {},
    restart: refuse,
    eraseDisk: refuse,
    frames: () => null,
    touch: {contact: nothing, liftAll: nothing},
    sideKey: nothing,
    home: refuse,
    launch: refuse,
    type: refuse,
    key: refuse,
    setMuted: nothing,
    screenshot: refuse,
    openPane: () => ({connect: nothing, disconnect: nothing, sendInput: nothing, sendBytes: nothing, resize: nothing}),
    run: refuse,
    onOpenPage: () => nothing,
    follow: () => nothing,
  };
}
