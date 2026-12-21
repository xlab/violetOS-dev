import {useMachineState} from '../machine/use-machine';
import homeUrl from './home-small.jpg';
import {LoadRing} from './load-ring';

/** What the dark screen says before the phone draws on it. */
export function IdleView({onStart}: {onStart(): void}) {
  const phase = useMachineState(state => state.phase);
  const detail = useMachineState(state => state.detail);
  const progress = useMachineState(state => state.progress);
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
