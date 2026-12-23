import {useEffect, useId, useRef} from 'react';
import {useMachine, useMachineState} from '../machine/use-machine';
import {attachScreenInput} from './screen-input';
import type {Grip} from './slide';
import {Presenter} from './surface/presenter';

interface LiveScreenProps {
  /** The phone's own picture is there, or not any more. */
  onPicture(visible: boolean): void;
  /** Touches do not wake a phone, so its dark screen is a key. Null while it is awake. */
  onWake: (() => void) | null;
  onProblem(error: unknown): void;
  /** What a swipe from the right edge pulls, or null. */
  grip: Grip | null;
}

/** The phone's picture, and the hands on it. */
export function LiveScreen({onPicture, onWake, onProblem, grip}: LiveScreenProps) {
  const machine = useMachine();
  const on = useMachineState(state => state.phase !== 'off' && state.phase !== 'failed');
  const screen = useRef<HTMLDivElement>(null);
  const picture = useRef<HTMLDivElement>(null);
  const typing = useRef<HTMLTextAreaElement>(null);
  const presenter = useRef<Presenter | null>(null);
  const drawer = useRef(grip);
  const hintId = useId();

  useEffect(() => {
    drawer.current = grip;
  }, [grip]);
  useEffect(() => {
    const created = (presenter.current = new Presenter(picture.current!, onPicture));
    return () => created.close();
  }, [onPicture]);

  useEffect(() => {
    if (!on) return;
    const input = attachScreenInput(screen.current!, typing.current!, machine, onProblem, () => drawer.current);
    let frame = requestAnimationFrame(function next() {
      input.tick(performance.now());
      presenter.current?.present(machine.frames());
      frame = requestAnimationFrame(next);
    });
    return () => {
      cancelAnimationFrame(frame);
      input.detach();
      presenter.current?.present(null);
    };
  }, [on, machine, onProblem]);

  return (
    <>
      <div ref={screen} className="phone-live">
        <div ref={picture} className="phone-picture" />
        <textarea
          ref={typing}
          className="phone-typing"
          aria-label="Phone screen"
          aria-describedby={hintId}
          inputMode="none"
          autoCapitalize="off"
          autoComplete="off"
          autoCorrect="off"
          spellCheck={false}
          rows={1}
        />
        <span id={hintId} hidden>
          What you type goes to the phone. Shift+Tab leaves its screen.
        </span>
      </div>
      {onWake && (
        <button
          type="button"
          className="phone-asleep"
          data-theme="dark"
          onClick={() => {
            typing.current?.focus({preventScroll: true});
            onWake();
          }}
        >
          <span>The screen is asleep</span>
          <span className="phone-pill is-raised">Wake Screen</span>
        </button>
      )}
    </>
  );
}
