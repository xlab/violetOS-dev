import {PanelRight} from 'lucide-react';
import {useCallback, useEffect, useRef, useState} from 'react';
import type {Machine, MachineState} from '../machine/types';
import {useMachine, useMachineState} from '../machine/use-machine';
import {Controls, TextEntry} from './controls';
import {DeveloperTools} from './developer-tools';
import {Dialog} from './dialog';
import {OptionsMenu, type Option} from './options-menu';
import {PhoneBody} from './phone-body';
import './phone.css';

/** The Preview panel: header, phone, Home and Screenshot. Fills its parent. */
export interface PhonePanelProps {
  /** The panel's own close key: hides the panel, or shows the chat again. */
  onClose(): void;
}

const POWER_PRESS_MS = 120;
const PROBLEM_MS = 6000;
const OPTION_KEY = /Mac|iPhone|iPad/.test(navigator.platform) ? 'Option' : 'Alt';

function pressPower(machine: Machine) {
  machine.sideKey('power', true);
  setTimeout(() => machine.sideKey('power', false), POWER_PRESS_MS);
}

function subtitle({phase, detail, screen, locked, kept, micProblem}: MachineState): string {
  if (phase === 'off') return 'Off';
  if (phase === 'failed') return 'Couldn’t start';
  if (phase === 'booting' && detail) return detail; // why Home does not come up
  if (phase !== 'running') return 'Starting…';
  if (detail) return `${detail}…`; // it runs, but not for long: "Turning off"
  if (screen === 'asleep') return 'Screen asleep';
  if (locked) return 'Screen locked';
  if (micProblem) return 'No microphone';
  return kept ? 'In this browser' : 'Not saved in this browser';
}

export function PhonePanel({onClose}: PhonePanelProps) {
  const machine = useMachine();
  const status = useMachineState(subtitle);
  const on = useMachineState(state => state.phase !== 'off' && state.phase !== 'failed');
  const running = useMachineState(state => state.phase === 'running');
  const booting = useMachineState(state => state.phase === 'booting');
  const asleep = useMachineState(state => state.screen === 'asleep');
  const muted = useMachineState(state => state.muted);
  const ready = useMachineState(state => state.commandsReady);
  const micProblem = useMachineState(state => state.micProblem);
  const [typing, setTyping] = useState(false);
  const [stopping, setStopping] = useState(false);
  const [sheet, setSheet] = useState<'help' | 'tools' | null>(null);
  const [problem, setProblem] = useState<{text: string} | null>(null);
  const footer = useRef<HTMLElement>(null);

  const report = useCallback((error: unknown) => {
    setProblem({text: error instanceof Error ? error.message : String(error)});
  }, []);
  useEffect(() => {
    if (!problem) return;
    const timer = setTimeout(() => setProblem(null), PROBLEM_MS);
    return () => clearTimeout(timer);
  }, [problem]);
  useEffect(() => {
    if (!micProblem) return;
    report(micProblem);
    return () => setProblem(null);
  }, [micProblem, report]);
  useEffect(() => {
    if (!running) setTyping(false);
  }, [running]);

  // A start that fails says why on the screen itself.
  const boot = (work: Promise<void>) =>
    work.catch(error => {
      if (machine.getState().phase !== 'failed') report(error);
    });
  const start = () => {
    setProblem(null);
    void boot(machine.start());
  };
  const stop = async () => {
    setStopping(true);
    await machine.stop().catch(report);
    setStopping(false);
  };
  const wake = () => pressPower(machine);
  const stopTyping = () => {
    setTyping(false);
    footer.current?.focus({preventScroll: true});
  };

  const whileRunning: Option[] = [
    {label: typing ? 'Hide Text Entry' : 'Enter Text', disabled: !ready, run: () => setTyping(!typing)},
    {label: asleep ? 'Wake Screen' : 'Lock Screen', run: wake},
    {label: muted ? 'Unmute Sound' : 'Mute Sound', run: () => machine.setMuted(!muted)},
    {label: 'Restart Preview', disabled: stopping, run: () => void boot(machine.restart())},
  ];
  const options: Option[][] = [
    [{label: 'How to use Preview', run: () => setSheet('help')}],
    [
      ...(running ? whileRunning : []),
      on ? {label: 'Turn Off Preview', disabled: stopping, run: stop} : {label: 'Start Preview', run: start},
    ],
    [{label: 'Developer Tools', run: () => setSheet('tools')}],
  ];

  return (
    <section className="phone-panel" aria-label="Preview">
      <header className="phone-header">
        <div className="phone-title">
          <h2>Preview</h2>
          <p role="status" title={status}>
            {stopping ? 'Turning off…' : status}
          </p>
        </div>
        {(stopping || booting) && <span className="phone-spinner" aria-hidden="true" />}
        {running && asleep && !stopping && (
          <button type="button" className="phone-pill" onClick={wake}>
            Wake
          </button>
        )}
        <OptionsMenu groups={options} />
        <button type="button" className="phone-round" aria-label="Hide Preview" title="Hide Preview" onClick={onClose}>
          <PanelRight size={15} strokeWidth={2.25} aria-hidden="true" />
        </button>
      </header>
      {/* Before the phone in the order of the Tab key: its screen keeps that key for itself. */}
      <footer ref={footer} className="phone-footer" tabIndex={-1}>
        {typing && <TextEntry onProblem={report} onClose={stopTyping} />}
        {running && <Controls onProblem={report} />}
      </footer>
      <div className="phone-stage">
        <PhoneBody onStart={start} onWake={wake} onProblem={report} />
        {problem && (
          <p className="phone-problem" role="alert" onClick={() => setProblem(null)}>
            {problem.text}
          </p>
        )}
      </div>
      {sheet === 'help' && (
        <Dialog title="Using Preview" className="is-help" onClose={() => setSheet(null)}>
          <p>
            Click to tap, drag to swipe, scroll, or click a text field and type. Hold {OPTION_KEY} while dragging to
            pinch.
          </p>
          <p>
            While the phone has a ring around it, your keyboard types on the phone. Shift+Tab leaves it. The keys on its
            sides are volume and power.
          </p>
          <button type="button" className="phone-pill is-dark" onClick={() => setSheet(null)}>
            Got it
          </button>
        </Dialog>
      )}
      {sheet === 'tools' && <DeveloperTools onClose={() => setSheet(null)} />}
    </section>
  );
}
