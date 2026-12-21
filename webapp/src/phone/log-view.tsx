import {ArrowDownToLine} from 'lucide-react';
import {useEffect, useRef, useState, type RefObject} from 'react';
import type {LogStream} from '../machine/types';
import {useMachine} from '../machine/use-machine';
import {createLogCleaner} from './log-text';

const MOST_CHARS = 400_000;

interface LogViewProps {
  stream: LogStream;
  /** The element with the text, for Copy. */
  text: RefObject<HTMLPreElement | null>;
  onEmpty(empty: boolean): void;
}

/** One log, growing at its end. Stays at the end until somebody scrolls up. */
export function LogView({stream, text, onEmpty}: LogViewProps) {
  const machine = useMachine();
  const box = useRef<HTMLDivElement>(null);
  const [atEnd, setAtEnd] = useState(true);
  const toEnd = () => box.current?.scrollTo(0, box.current.scrollHeight);

  useEffect(() => {
    const pre = text.current!;
    const clean = createLogCleaner();
    let length = 0;
    let waiting = '';
    let frame = 0;
    // Straight into the page: thousands of lines may come while the phone starts.
    const append = () => {
      frame = 0;
      if (!waiting) return;
      const {scrollTop, scrollHeight, clientHeight} = box.current!;
      const follow = scrollHeight - scrollTop - clientHeight < 24;
      pre.append(waiting);
      length += waiting.length;
      waiting = '';
      while (length > MOST_CHARS && pre.firstChild !== pre.lastChild) {
        length -= pre.firstChild!.textContent!.length;
        pre.firstChild!.remove();
      }
      onEmpty(false);
      if (follow) toEnd();
    };
    onEmpty(true);
    const unfollow = machine.follow(stream, piece => {
      waiting = (waiting + clean(piece)).slice(-MOST_CHARS);
      frame ||= requestAnimationFrame(append);
    });
    return () => {
      unfollow();
      cancelAnimationFrame(frame);
      pre.replaceChildren();
    };
  }, [machine, stream, text, onEmpty]);

  return (
    <div className="phone-log">
      <div
        ref={box}
        className="phone-log-text"
        role="log"
        aria-live="off"
        aria-label={`${stream} log`}
        tabIndex={0}
        onScroll={event => {
          const {scrollTop, scrollHeight, clientHeight} = event.currentTarget;
          setAtEnd(scrollHeight - scrollTop - clientHeight < 24);
        }}
      >
        <pre ref={text} />
      </div>
      {!atEnd && (
        <button type="button" className="phone-pill is-raised phone-log-end" onClick={toEnd}>
          <ArrowDownToLine size={13} aria-hidden="true" />
          Newest
        </button>
      )}
    </div>
  );
}
