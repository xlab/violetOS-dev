import {Volume2, VolumeX} from 'lucide-react';
import {useEffect, useRef, useState} from 'react';
import {useMachineState} from '../machine/use-machine';

const LEVELS = 15;
const SHOWN_MS = 1400;

/** The volume beside its keys, for a moment after it changed or a key was pressed. */
export function VolumeLevel({presses}: {presses: number}) {
  const volume = useMachineState(state => state.volume);
  const muted = useMachineState(state => state.muted);
  const before = useRef({volume, muted, presses});
  const [shown, setShown] = useState(false);

  useEffect(() => {
    const old = before.current;
    before.current = {volume, muted, presses};
    const same = old.volume === volume && old.muted === muted && old.presses === presses;
    if (same) return;
    // The first level the phone reports is no change.
    const show = volume !== null && old.volume !== null;
    setShown(show);
    if (!show) return;
    const timer = setTimeout(() => setShown(false), SHOWN_MS);
    return () => clearTimeout(timer);
  }, [volume, muted, presses]);

  const text = muted ? 'Sound is muted' : `Volume ${volume} of ${LEVELS}`;
  return (
    <div className="phone-volume" data-shown={shown || undefined}>
      <span className="phone-volume-track" aria-hidden="true">
        <span style={{transform: `scaleY(${muted ? 0 : (volume ?? 0) / LEVELS})`}} />
      </span>
      {muted ? <VolumeX size={15} aria-hidden="true" /> : <Volume2 size={15} aria-hidden="true" />}
      <span className="phone-hidden" role="status">
        {shown && text}
      </span>
    </div>
  );
}
