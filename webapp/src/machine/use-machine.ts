import {createContext, useContext, useSyncExternalStore} from 'react';
import type {Machine, MachineState} from './types';

export const MachineContext = createContext<Machine | null>(null);

export function useMachine(): Machine {
  const machine = useContext(MachineContext);
  if (!machine) throw new Error('no MachineContext');
  return machine;
}

/** One value out of the state; the component renders again only when it changes. */
export function useMachineState<T>(select: (state: MachineState) => T): T {
  const machine = useMachine();
  return useSyncExternalStore(machine.subscribe, () => select(machine.getState()));
}
