import {useState} from 'react';
import {useMachineState} from '../machine/use-machine';
import {IdleView} from './idle-view';
import {LiveScreen} from './live-screen';
import {SideKey} from './side-key';
import {VolumeLevel} from './volume-level';

interface PhoneBodyProps {
  onStart(): void;
  onWake(): void;
  onProblem(error: unknown): void;
}

/** The phone: its body, the keys on its edges, and its screen. */
export function PhoneBody({onStart, onWake, onProblem}: PhoneBodyProps) {
  const up = useMachineState(state => state.phase === 'booting' || state.phase === 'running');
  const asleep = useMachineState(state => state.screen === 'asleep');
  const [picture, setPicture] = useState(false);
  const [volumePresses, setVolumePresses] = useState(0);
  const live = up && picture;
  const countPress = () => setVolumePresses(count => count + 1);

  return (
    <div className="phone-body" data-live={live || undefined}>
      <SideKey name="volume-up" label="Volume up" hint="Volume up" enabled={up} onPress={countPress} />
      <SideKey name="volume-down" label="Volume down" hint="Volume down" enabled={up} onPress={countPress} />
      <SideKey name="power" label="Power" hint="Power: locks and wakes the screen" enabled={up} />
      <div className="phone-screen">
        <LiveScreen onPicture={setPicture} onWake={live && asleep ? onWake : null} onProblem={onProblem} />
        {!live && <IdleView onStart={onStart} />}
        <VolumeLevel presses={volumePresses} />
      </div>
    </div>
  );
}
