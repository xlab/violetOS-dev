import {Cpu, Hammer, Shield, Smartphone, X} from 'lucide-react';
import {useEffect, useRef, useState} from 'react';
import {useMachine, useMachineState} from '../../machine/use-machine';
import {STARTERS, type StarterKind} from '../agent/prompts';
import {missingForVm} from '../state/browser';
import {go} from '../state/place';
import {bannerClosed, usePref} from '../state/prefs';
import {Ring} from '../ui/ring';
import {TinyArm, WHAT_TINYARM_IS} from '../ui/sources';
import {Composer} from './composer';
import {fill} from './draft';

const ICONS: Record<StarterKind, typeof Hammer> = {app: Hammer, os: Cpu, security: Shield};

export function Home({onSend}: {onSend(command: string): void}) {
  const [pulse, setPulse] = useState(0);
  const [heard, setHeard] = useState(false);
  const quiet = useRef<ReturnType<typeof setTimeout>>(undefined);
  useEffect(() => () => clearTimeout(quiet.current), []);

  // the ring listens for a second after each keystroke
  const listen = () => {
    setPulse(count => count + 1);
    setHeard(true);
    clearTimeout(quiet.current);
    quiet.current = setTimeout(() => setHeard(false), 1000);
  };

  return (
    <div className="app-home-page">
      <ConnectBanner />
      <div className="app-home">
        <div className="app-home-column">
          <Ring className="app-home-ring" mode={heard ? 'listen' : 'idle'} pulse={pulse} />
          <h1>What should we build?</h1>
          <Composer onSend={onSend} onType={listen} />
          <div className="app-chips">
            {STARTERS.map(starter => {
              const Icon = ICONS[starter.kind];
              return (
                <button key={starter.kind} type="button" className="app-pill h36" onClick={() => fill(starter)}>
                  <Icon aria-hidden="true" />
                  {starter.title}
                </button>
              );
            })}
          </div>
          <PhoneNote />
          <p className="app-note app-credit">
            The phone runs on <TinyArm />, {WHAT_TINYARM_IS}.
          </p>
        </div>
      </div>
    </div>
  );
}

function ConnectBanner() {
  const closed = usePref(bannerClosed);
  if (closed) return null;
  return (
    <div className="app-banner">
      <Smartphone aria-hidden="true" />
      <span>Have a Violet?</span>
      <button type="button" className="app-pill dark" onClick={() => go({page: 'violet'})}>
        Connect it
      </button>
      <button type="button" className="app-plain-key" aria-label="Close" title="Close" onClick={() => bannerClosed.set(true)}>
        <X aria-hidden="true" />
      </button>
    </div>
  );
}

/** Who answers a command, and what stands in its way. */
export function PhoneNote() {
  const machine = useMachine();
  const phase = useMachineState(state => state.phase);
  const detail = useMachineState(state => state.detail);
  const shell = useMachineState(state => state.shell);
  const missing = missingForVm();
  if (missing) return <p className="app-note problem">{missing}</p>;
  if (phase === 'failed') {
    return (
      <>
        <p className="app-note problem" role="alert">
          {detail || 'VioletOS didn’t start.'}
        </p>
        <button type="button" className="app-pill dark h34" onClick={() => void machine.start().catch(() => {})}>
          Try again
        </button>
      </>
    );
  }
  let text = 'The phone’s own shell answers. There is no language model on this page.';
  if (phase === 'off') text = 'The phone is off. Sending a command starts it.';
  else if (shell === 'missing') text = 'This phone has no shell, so commands do not work.';
  else if (shell === 'lost') text = 'The phone’s shell went away. A command waits until it is back.';
  else if (shell === 'waiting') text = 'VioletOS is starting. A command waits for its shell.';
  return <p className="app-note">{text}</p>;
}
