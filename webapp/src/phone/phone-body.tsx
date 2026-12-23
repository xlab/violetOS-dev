import {useState} from 'react';
import {useMachineState} from '../machine/use-machine';
import {IdleView} from './idle-view';
import {LiveScreen} from './live-screen';
import {SideKey} from './side-key';
import type {Drawer} from './use-drawer';
import {VolumeLevel} from './volume-level';

interface PhoneBodyProps {
  onStart(): void;
  onWake(): void;
  onProblem(error: unknown): void;
  volumePresses: number;
  onVolume(): void;
  /** In full screen: what comes in from the right edge. */
  drawer: Drawer | null;
}

/** The phone: its body, the keys on its edges, and its screen. */
export function PhoneBody({onStart, onWake, onProblem, volumePresses, onVolume, drawer}: PhoneBodyProps) {
  const up = useMachineState(state => state.phase === 'booting' || state.phase === 'running');
  const asleep = useMachineState(state => state.screen === 'asleep');
  const [picture, setPicture] = useState(false);
  const live = up && picture;

  return (
    <div className="phone-body" data-live={live || undefined} inert={drawer?.open}>
      {!drawer && (
        <>
          <SideKey name="volume-up" label="Volume up" hint="Volume up" enabled={up} onPress={onVolume} />
          <SideKey name="volume-down" label="Volume down" hint="Volume down" enabled={up} onPress={onVolume} />
          <SideKey name="power" label="Power" hint="Power: locks and wakes the screen" enabled={up} />
        </>
      )}
      <div className="phone-screen">
        <LiveScreen onPicture={setPicture} onWake={live && asleep ? onWake : null} onProblem={onProblem} grip={drawer?.grip ?? null} />
        {!live && <IdleView onStart={onStart} />}
        <VolumeLevel presses={volumePresses} />
      </div>
    </div>
  );
}
