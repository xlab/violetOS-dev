import {Columns2, Rows2, X} from 'lucide-react';
import {useLayoutEffect, useRef, useState, useSyncExternalStore} from 'react';
import type {MachineState} from '../machine/types';
import {useMachine, useMachineState} from '../machine/use-machine';
import {DividerBar} from './divider';
import {FindBar} from './find-bar';
import {KeyPanel} from './key-panel';
import {boxes, paneIds, type Box} from './layout';
import {PaneMenu} from './pane-menu';
import {paneNote} from './pane-note';
import {PaneSet, type PaneInfo} from './pane-set';
import {keysOf, type PaneAction} from './shortcuts';
import {useSoftKeyboard} from './soft-keyboard';
import {COARSE_POINTER, type TerminalView} from './terminal-view';
import './terminal.css';

let mounted: PaneSet | null = null;
const waiting: string[] = [];

/**
 * Types a command line into the pane used last and runs it; opens a pane when
 * there is none, and waits for the shell when it is not up yet. Does not move
 * the focus: set `visible` to show the terminal.
 */
export function runInTerminal(command: string): void {
  if (mounted) mounted.run(command);
  else waiting.push(command);
}

/** Split panes, each a WraithTerm on the phone's shell. Fills its parent. */
export interface TerminalPanesProps {
  /** False while the page shows something else: panes keep running, unfocused and undrawn. */
  visible: boolean;
}

export function TerminalPanes({visible}: TerminalPanesProps) {
  const machine = useMachine();
  const [set] = useState(() => new PaneSet(machine));
  const {layout, focused, panes, finding, typing, menu, notice} = useSyncExternalStore(set.subscribe, set.getState);
  const root = useRef<HTMLDivElement>(null);
  const surface = useRef<HTMLDivElement>(null);
  const wasVisible = useRef(visible);
  const [area, setArea] = useState<Box>({left: 0, top: 0, width: 0, height: 0});
  const keyboard = useSoftKeyboard(COARSE_POINTER, typing, root);

  useLayoutEffect(() => {
    set.start();
    mounted = set;
    for (const command of waiting.splice(0)) set.run(command);
    return () => {
      mounted = null;
      set.stop();
    };
  }, [set]);

  useLayoutEffect(() => {
    set.setVisible(visible);
    // Shown at the user's wish, not at the start of the page.
    if (visible && !wasVisible.current) set.focusCurrent();
    wasVisible.current = visible;
  }, [set, visible]);

  useLayoutEffect(() => {
    const measure = () => {
      const {clientWidth: width, clientHeight: height} = surface.current!;
      if (!width || !height) return; // hidden: the panes keep the size they had
      const next = {left: 0, top: 0, width, height};
      set.setArea(next);
      setArea(next);
    };
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(surface.current!);
    return () => observer.disconnect();
  }, [set]);

  const placed = layout && boxes(layout, area);
  const several = paneIds(layout).length > 1;
  const current = focused ? set.view(focused) : undefined;

  return (
    <div
      ref={root}
      className="term"
      role="group"
      aria-label="Terminal"
      hidden={!visible}
      style={{paddingBottom: keyboard.covered}}
    >
      <div ref={surface} className="term-surface">
        {placed && [...placed.panes].map(([id, box]) => (
          <TerminalPane
            key={id}
            id={id}
            set={set}
            box={box}
            info={panes[id]}
            view={set.view(id)}
            current={several && id === focused}
            finding={id === finding}
            notice={notice?.pane === id ? notice.text : null}
          />
        ))}
        {placed?.dividers.map(divider => (
          <DividerBar key={divider.path} divider={divider} onRatio={ratio => set.setRatio(divider.path, ratio)} />
        ))}
        {!layout && (
          <div className="term-note is-alone">
            <span>No terminal open</span>
            <button type="button" className="term-pill" autoFocus={!COARSE_POINTER} onClick={() => set.open()}>
              New terminal
            </button>
          </div>
        )}
      </div>
      {COARSE_POINTER && current && (
        <KeyPanel
          modifiers={set.modifiers}
          keyboardShown={keyboard.shown}
          onKey={(key, modifiers) => current.pressKey(key, modifiers)}
          onText={text => current.typeText(text)}
          onCopy={() => set.act(focused!, 'copy')}
          onPaste={() => set.act(focused!, 'paste')}
          onKeyboard={open => {
            keyboard.asked(open);
            if (open) current.focus();
            else current.blur();
          }}
        />
      )}
      {menu && (
        <PaneMenu
          x={menu.x}
          y={menu.y}
          groups={menuItems(set, menu.pane)}
          onClose={() => {
            set.closeMenu();
            set.focus(menu.pane);
          }}
        />
      )}
    </div>
  );
}

function menuItems(set: PaneSet, id: string) {
  const item = (label: string, action: PaneAction, refusal: string | null = null) => ({
    label,
    keys: keysOf(action),
    refusal,
    choose: () => set.act(id, action),
  });
  return [
    [item('Copy', 'copy'), item('Paste', 'paste'), item('Select all', 'select-all')],
    [
      item('Find', 'find', set.view(id)?.canFind() ? null : 'Search needs WebGPU'),
      {label: 'Clear', choose: () => set.view(id)?.clear()},
    ],
    [item('Bigger text', 'bigger'), item('Smaller text', 'smaller'), item('Normal size', 'normal-size')],
    [
      item('Split right', 'split-right', set.refusal(id, 'right')),
      item('Split down', 'split-down', set.refusal(id, 'down')),
      item('Close', 'close'),
    ],
  ];
}

interface TerminalPaneProps {
  id: string;
  set: PaneSet;
  box: Box;
  info: PaneInfo | undefined;
  view: TerminalView | undefined;
  current: boolean;
  finding: boolean;
  notice: string | null;
}

function TerminalPane({id, set, box, info, view, current, finding, notice}: TerminalPaneProps) {
  const body = useRef<HTMLDivElement>(null);
  useLayoutEffect(() => {
    if (view) body.current!.append(view.el);
  }, [view]);

  const title = info?.title || (id === '1' ? 'Shell' : `Shell ${id}`);
  const splitButton = (direction: 'right' | 'down', action: PaneAction, label: string, icon: React.ReactNode) => {
    const refusal = set.refusal(id, direction);
    return (
      <button
        type="button"
        className="term-button"
        aria-label={label}
        title={refusal ?? `${label}  ${keysOf(action)}`}
        disabled={refusal !== null}
        onClick={() => set.split(id, direction)}
      >
        {icon}
      </button>
    );
  };

  return (
    <section className={`term-pane${current ? ' is-current' : ''}`} aria-label={title} style={box}>
      <header
        className="term-head"
        onMouseDown={event => {
          const target = event.target as Element;
          if (target.closest('input')) return;
          event.preventDefault(); // the keyboard stays where it is
          if (!target.closest('button')) set.focus(id);
        }}
      >
        {finding && view ? (
          <FindBar find={(text, older) => view.find(text, older)} onClose={() => set.endFind()} />
        ) : (
          <>
            <span className="term-title">{title}</span>
            {splitButton('right', 'split-right', 'Split right', <Columns2 size={14} />)}
            {splitButton('down', 'split-down', 'Split down', <Rows2 size={14} />)}
            <button
              type="button"
              className="term-button"
              aria-label="Close"
              title={`Close  ${keysOf('close')}`}
              onClick={() => set.close(id)}
            >
              <X size={14} />
            </button>
          </>
        )}
      </header>
      <div ref={body} className="term-body" />
      {info && <Note id={id} set={set} info={info} notice={notice} />}
    </section>
  );
}

function Note({id, set, info, notice}: {id: string; set: PaneSet; info: PaneInfo; notice: string | null}) {
  const machine = useMachine();
  const phase = useMachineState((state: MachineState) => state.phase);
  const detail = useMachineState((state: MachineState) => state.detail);
  const shell = useMachineState((state: MachineState) => state.shell);
  const note = notice ? {text: notice} : paneNote(info, {phase, detail, shell});
  if (!note) return null;
  return (
    <div className={`term-note${info.used ? '' : ' is-alone'}`} role="status">
      <span>{note.text}</span>
      {note.action && (
        <button
          type="button"
          className="term-pill"
          onClick={() => {
            // A start that fails says so in the machine's state.
            if (note.action!.does === 'start-phone') void machine.start().catch(() => {});
            else set.renew(id);
          }}
        >
          {note.action.label}
        </button>
      )}
    </div>
  );
}
