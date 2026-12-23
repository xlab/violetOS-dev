import {ArrowDownToLine, Camera, Check, CircleX, Copy, House} from 'lucide-react';
import {useEffect, useRef, useState, type FormEvent} from 'react';
import type {Machine} from '../machine/types';
import {useMachine, useMachineState} from '../machine/use-machine';
import {Popover} from './popover';
import {copyScreenshot, saveScreenshot} from './screenshot';

const ENTER = 0x28;
const COPIED_MS = 1500;

interface ControlsProps {
  onProblem(error: unknown): void;
}

export const goHome = (machine: Machine, onProblem: (error: unknown) => void) =>
  machine.home().catch(() => onProblem('Couldn’t open Home. Try restarting Preview.'));

/** Home and Screenshot, under the phone. */
export function Controls({onProblem}: ControlsProps) {
  const machine = useMachine();
  const ready = useMachineState(state => state.commandsReady);
  const camera = useRef<HTMLButtonElement>(null);
  const [choosing, setChoosing] = useState(false);
  const [copied, setCopied] = useState(false);
  useEffect(() => {
    if (!copied) return;
    const timer = setTimeout(() => setCopied(false), COPIED_MS);
    return () => clearTimeout(timer);
  }, [copied]);

  function choose(action: Promise<void>) {
    setChoosing(false);
    camera.current?.focus();
    return action.catch(onProblem);
  }
  return (
    <div className="phone-controls">
      <button
        type="button"
        title="Go to Home in Preview"
        disabled={!ready}
        onClick={() => goHome(machine, onProblem)}
      >
        <House size={17} strokeWidth={2} aria-hidden="true" />
        Home
      </button>
      <div className="phone-controls-cell">
        <button
          ref={camera}
          type="button"
          title="Copy or save a screenshot of Preview"
          aria-haspopup="menu"
          aria-expanded={choosing}
          onClick={() => setChoosing(!choosing)}
        >
          {copied ? <Check size={17} strokeWidth={2} aria-hidden="true" /> : <Camera size={17} strokeWidth={2} aria-hidden="true" />}
          <span aria-live="polite">{copied ? 'Copied' : 'Screenshot'}</span>
        </button>
        {choosing && (
          <Popover anchor={camera} onClose={() => setChoosing(false)} className="is-screenshot" label="Screenshot">
            <button
              type="button"
              role="menuitem"
              className="phone-pill"
              onClick={() => choose(copyScreenshot(machine).then(() => setCopied(true)))}
            >
              <Copy size={14} aria-hidden="true" />
              Copy Screenshot
            </button>
            <button type="button" role="menuitem" className="phone-pill" onClick={() => choose(saveScreenshot(machine))}>
              <ArrowDownToLine size={14} aria-hidden="true" />
              Save Screenshot
            </button>
          </Popover>
        )}
      </div>
    </div>
  );
}

/** A line of text for the app in front, typed here first. */
export function TextEntry({onProblem, onClose}: ControlsProps & {onClose(): void}) {
  const machine = useMachine();
  const field = useRef<HTMLInputElement>(null);
  const [text, setText] = useState('');
  const [sending, setSending] = useState(false);
  useEffect(() => field.current?.focus({preventScroll: true}), []);

  async function insert(event: FormEvent) {
    event.preventDefault();
    if (sending) return;
    setSending(true);
    try {
      await (text ? machine.type(text) : machine.key(ENTER));
      setText('');
    } catch (error) {
      onProblem(error);
    } finally {
      setSending(false);
    }
  }
  return (
    <form
      className="phone-text"
      onSubmit={insert}
      onKeyDown={event => {
        if (event.key === 'Escape') onClose();
      }}
    >
      <input
        ref={field}
        value={text}
        onChange={event => setText(event.target.value)}
        placeholder="Type in Preview"
        aria-label="Type in Preview"
        autoComplete="off"
        readOnly={sending}
      />
      {/* The focus stays in the field: without it an iPhone puts its keyboard away. */}
      <button
        type="submit"
        disabled={sending}
        title={text ? 'Insert text in Preview' : 'Press Return in Preview'}
        onMouseDown={event => event.preventDefault()}
      >
        {text ? 'Insert' : 'Enter'}
      </button>
      <button type="button" aria-label="Close text entry" title="Close text entry" onClick={onClose}>
        <CircleX size={16} aria-hidden="true" />
      </button>
    </form>
  );
}
