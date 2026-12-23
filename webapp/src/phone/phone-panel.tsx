import {PanelRight} from 'lucide-react';
import {useCallback, useEffect, useRef, useState} from 'react';
import type {Machine, MachineState} from '../machine/types';
import {useMachine, useMachineState} from '../machine/use-machine';
import {Controls, goHome, TextEntry} from './controls';
import {DeveloperTools} from './developer-tools';
import {Dialog} from './dialog';
import {PhoneDrawer} from './drawer';
import {useFullSize, useOwnTouches, type FullScreen} from './full-screen';
import {fills} from './geometry';
import {OptionsMenu, type Option} from './options-menu';
import {PhoneBody} from './phone-body';
import './phone.css';
import './full-screen.css';
import {saveScreenshot} from './screenshot';
import {useDrawer} from './use-drawer';

/** The Preview panel: header, phone, Home and Screenshot. Fills its parent. */
export interface PhonePanelProps {
  /** The panel's own close key: hides the panel, or shows the chat again. */
  onClose(): void;
  /** On a real phone: the panel can have the whole display. */
  fullScreen?: FullScreen | null;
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

export function PhonePanel({onClose, fullScreen = null}: PhonePanelProps) {
  const machine = useMachine();
  const status = useMachineState(subtitle);
  const on = useMachineState(state => state.phase !== 'off' && state.phase !== 'failed');
  const running = useMachineState(state => state.phase === 'running');
  const booting = useMachineState(state => state.phase === 'booting');
  const up = running || booting;
  const asleep = useMachineState(state => state.screen === 'asleep');
  const muted = useMachineState(state => state.muted);
  const ready = useMachineState(state => state.commandsReady);
  const micProblem = useMachineState(state => state.micProblem);
  const [typing, setTyping] = useState(false);
  const [stopping, setStopping] = useState(false);
  const [sheet, setSheet] = useState<'help' | 'tools' | null>(null);
  const [problem, setProblem] = useState<{text: string} | null>(null);
  const [volumePresses, setVolumePresses] = useState(0);
  const panel = useRef<HTMLElement>(null);
  const footer = useRef<HTMLElement>(null);
  const stage = useRef<HTMLDivElement>(null);
  const full = fullScreen?.on ?? false;
  const size = useFullSize(panel, full, typing);
  const stretched = size !== null && fills(size.width, size.height, fullScreen?.fill ?? null);
  useOwnTouches(stage, full);
  const drawer = useDrawer();
  const {setOpen} = drawer;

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
  useEffect(() => setOpen(false), [full, setOpen]);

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
  const countPress = () => setVolumePresses(count => count + 1);
  const stopTyping = () => {
    setTyping(false);
    footer.current?.focus({preventScroll: true});
  };

  const text = {label: typing ? 'Hide Text Entry' : 'Enter Text', disabled: !ready, run: () => setTyping(!typing)};
  const power = {label: asleep ? 'Wake Screen' : 'Lock Screen', disabled: !running, run: wake};
  const sound = {label: muted ? 'Unmute Sound' : 'Mute Sound', disabled: !running, run: () => machine.setMuted(!muted)};
  const whileRunning: Option[] = [text, power, sound, {label: 'Restart Preview', disabled: stopping, run: () => void boot(machine.restart())}];
  const options: Option[][] = [
    [{label: 'How to use Preview', run: () => setSheet('help')}],
    fullScreen ? [{label: 'Full Screen', run: fullScreen.enter}] : [],
    [
      ...(running ? whileRunning : []),
      on ? {label: 'Turn Off Preview', disabled: stopping, run: stop} : {label: 'Start Preview', run: start},
    ],
    [{label: 'Developer Tools', run: () => setSheet('tools')}],
  ];

  const title = (
    <div className="phone-title">
      <h2>Preview</h2>
      <p role="status" title={status}>
        {stopping ? 'Turning off…' : status}
      </p>
    </div>
  );
  const trouble = problem && (
    <p className="phone-problem" role="alert" onClick={() => setProblem(null)}>
      {problem.text}
    </p>
  );
  return (
    <section ref={panel} className="phone-panel" aria-label="Preview" data-full={full ? (stretched ? 'stretched' : 'shape') : undefined}>
      {!full && (
        <header className="phone-header">
          {title}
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
      )}
      {/* Before the phone in the order of the Tab key: its screen keeps that key for itself. */}
      <footer ref={footer} className="phone-footer" tabIndex={-1} data-theme={full ? 'dark' : undefined}>
        {full && trouble}
        {typing && <TextEntry onProblem={report} onClose={stopTyping} />}
        {running && !full && <Controls onProblem={report} />}
      </footer>
      <div ref={stage} className="phone-stage" style={size ?? undefined} {...(full && drawer.edgeHands)}>
        <PhoneBody
          onStart={start}
          onWake={wake}
          onProblem={report}
          volumePresses={volumePresses}
          onVolume={countPress}
          drawer={full ? drawer : null}
        />
        {!full && trouble}
      </div>
      {fullScreen && (
        <PhoneDrawer
          drawer={drawer}
          fullScreen={fullScreen}
          title={title}
          options={{
            home: {label: 'Home', disabled: !ready, run: () => void goHome(machine, report)},
            power,
            sound,
            text,
            screenshot: {label: 'Save Screenshot', disabled: !running, run: () => void saveScreenshot(machine).catch(report)},
          }}
          up={up}
          asleep={asleep}
          muted={muted}
          onVolume={countPress}
          fills={size && size.width < size.height ? stretched : null}
        />
      )}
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
          {fullScreen && <p>The tab on the right gives the phone the whole screen. There, swipe in from the right for its keys.</p>}
          <button type="button" className="phone-pill is-dark" onClick={() => setSheet(null)}>
            Got it
          </button>
        </Dialog>
      )}
      {sheet === 'tools' && <DeveloperTools onClose={() => setSheet(null)} />}
    </section>
  );
}
