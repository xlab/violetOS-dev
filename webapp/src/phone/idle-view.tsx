import {useState} from 'react';
import {useMachine, useMachineState} from '../machine/use-machine';
import homeUrl from './home-small.jpg';
import {LoadRing} from './load-ring';

/** What the dark screen says before the phone draws on it. */
export function IdleView({onStart}: {onStart(): void}) {
  const phase = useMachineState(state => state.phase);
  const detail = useMachineState(state => state.detail);
  const progress = useMachineState(state => state.progress);
  const diskUnreadable = useMachineState(state => state.diskUnreadable);
  return (
    <div className="phone-idle" data-theme="dark">
      <img src={homeUrl} alt="" draggable={false} />
      <div className="phone-idle-box">
        {phase === 'off' && (
          <>
            <p>{detail || 'Start a VioletOS phone here, in your browser.'}</p>
            <button type="button" className="phone-pill is-raised" onClick={onStart}>
              Start Preview
            </button>
          </>
        )}
        {phase === 'failed' && (
          <>
            <p className="phone-idle-why" title={detail}>
              {detail || 'VioletOS stopped.'}
            </p>
            <button type="button" className="phone-pill is-raised" onClick={onStart}>
              Try Again
            </button>
            {diskUnreadable && <EraseAndStart onStart={onStart} />}
          </>
        )}
        {phase !== 'off' && phase !== 'failed' && (
          <>
            <LoadRing size={64} />
            <p>{detail || 'Starting VioletOS'}</p>
            <div
              className="phone-progress"
              role="progressbar"
              aria-label="Starting VioletOS"
              aria-valuenow={progress === null ? undefined : Math.round(progress * 100)}
              hidden={progress === null}
            >
              <span style={{transform: `scaleX(${progress ?? 0})`}} />
            </div>
          </>
        )}
      </div>
    </div>
  );
}

/** The way out when the phone cannot read its disk, and does not start without it. */
function EraseAndStart({onStart}: {onStart(): void}) {
  const machine = useMachine();
  const [step, setStep] = useState<'idle' | 'asking' | 'erasing'>('idle');
  const [problem, setProblem] = useState('');
  async function erase() {
    setStep('erasing');
    try {
      await machine.eraseDisk();
      onStart();
    } catch (error) {
      setProblem(error instanceof Error ? error.message : String(error));
      setStep('idle');
    }
  }
  if (step === 'idle') {
    return (
      <>
        {problem && <p role="alert">{problem}</p>}
        <button type="button" className="phone-pill is-raised" onClick={() => setStep('asking')}>
          Erase Disk…
        </button>
      </>
    );
  }
  return (
    <>
      <p role="alert">Apps, files, settings and the passcode on it are lost.</p>
      <button
        type="button"
        className="phone-pill is-raised is-problem"
        disabled={step === 'erasing'}
        // The second click of a double click on "Erase Disk…" is not an answer.
        onClick={event => event.detail < 2 && void erase()}
      >
        Erase and Start
      </button>
    </>
  );
}
