import {useCallback, useRef, useState} from 'react';
import type {LogStream, MachinePhase, ShellPhase} from '../machine/types';
import {useMachine, useMachineState} from '../machine/use-machine';
import {Dialog} from './dialog';
import {LogView} from './log-view';

const STREAMS: readonly [LogStream, string][] = [
  ['serial', 'Serial'],
  ['runtime', 'Runtime'],
  ['host', 'Host'],
];
const PHASES: Record<MachinePhase, string> = {
  off: 'Off',
  starting: 'Starting',
  booting: 'Booting',
  running: 'Running',
  failed: 'Failed',
};
const SHELLS: Record<ShellPhase, string> = {
  waiting: 'Shell waiting',
  connected: 'Shell connected',
  lost: 'Shell lost',
  missing: 'No shell on this phone',
};

/** What the phone writes, how it runs, and its disk. */
export function DeveloperTools({onClose}: {onClose(): void}) {
  return (
    <Dialog title="Developer Tools" className="is-tools" onClose={onClose}>
      <button type="button" className="phone-pill is-dark phone-tools-done" onClick={onClose}>
        Done
      </button>
      <StateLine />
      <Logs />
      <EraseDisk />
    </Dialog>
  );
}

function StateLine() {
  const phase = useMachineState(state => state.phase);
  const fps = useMachineState(state => Math.round(state.fps));
  const shell = useMachineState(state => state.shell);
  const app = useMachineState(state => state.frontApp);
  const parts = [`State: ${PHASES[phase]}`];
  if (phase === 'running') parts.push(`${fps} fps`, SHELLS[shell]);
  if (app) parts.push(`In front: ${app}`);
  return (
    <p className="phone-tools-state" data-phase={phase}>
      {parts.join(' · ')}
    </p>
  );
}

function Logs() {
  const text = useRef<HTMLPreElement>(null);
  const [stream, setStream] = useState<LogStream>('serial');
  const [empty, setEmpty] = useState(true);
  const [note, setNote] = useState('');
  const onEmpty = useCallback((is: boolean) => {
    setEmpty(is);
    if (is) setNote('');
  }, []);
  const copy = () =>
    navigator.clipboard.writeText(text.current!.textContent!).then(
      () => setNote('Copied'),
      () => setNote('Couldn’t copy'),
    );
  return (
    <section className="phone-card is-logs" aria-label="Logs">
      <div className="phone-card-head">
        <div className="phone-segments" role="group" aria-label="Log">
          {STREAMS.map(([name, label]) => (
            <button key={name} type="button" aria-pressed={stream === name} onClick={() => setStream(name)}>
              {label}
            </button>
          ))}
        </div>
        <span className="phone-card-note" role="status">
          {note}
        </span>
        <button type="button" className="phone-pill is-small" disabled={empty} onClick={copy}>
          Copy
        </button>
      </div>
      <LogView stream={stream} text={text} onEmpty={onEmpty} />
      {empty && <p className="phone-log-empty">No {stream} output yet.</p>}
    </section>
  );
}

function EraseDisk() {
  const machine = useMachine();
  const off = useMachineState(state => state.phase === 'off' || state.phase === 'failed');
  const [step, setStep] = useState<'idle' | 'asking' | 'erasing'>('idle');
  const [result, setResult] = useState('');

  async function erase() {
    setStep('erasing');
    try {
      await machine.eraseDisk();
      setResult('The disk is empty. The phone starts like new.');
    } catch (error) {
      setResult(error instanceof Error ? error.message : String(error));
    } finally {
      setStep('idle');
    }
  }
  const asking = off && step !== 'idle';
  return (
    <section className="phone-card is-disk" aria-label="Disk">
      <p role="status">
        {asking
          ? 'Erase the phone’s disk? Apps, chats and settings on it are lost.'
          : off
            ? result || 'Everything the phone saved is on its disk, in this browser.'
            : 'Turn Off Preview to erase its disk.'}
      </p>
      {asking ? (
        <>
          <button
            key="cancel"
            type="button"
            className="phone-pill is-small"
            autoFocus
            disabled={step === 'erasing'}
            onClick={() => setStep('idle')}
          >
            Cancel
          </button>
          <button
            key="erase"
            type="button"
            className="phone-pill is-small is-problem"
            disabled={step === 'erasing'}
            // The second click of a double click on "Erase Disk…" is not an answer.
            onClick={event => event.detail < 2 && erase()}
          >
            Erase Disk
          </button>
        </>
      ) : (
        <button
          key="ask"
          type="button"
          className="phone-pill is-small"
          autoFocus
          disabled={!off}
          onClick={() => {
            setResult('');
            setStep('asking');
          }}
        >
          Erase Disk…
        </button>
      )}
    </section>
  );
}
