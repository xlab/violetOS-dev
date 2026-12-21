import {Check, CircleDashed, Copy, Square, SquareTerminal} from 'lucide-react';
import {memo, useEffect, useLayoutEffect, useRef, type UIEvent} from 'react';
import {runInTerminal} from '../../terminal/terminal-panes';
import {ringPlace, usePref} from '../state/prefs';
import {useWindow} from '../state/window';
import {useCopy} from '../ui/copy';
import {Ring} from '../ui/ring';
import {isOpen, type Chat, type Run} from './chats';
import {Composer} from './composer';
import {PhoneNote} from './home';
import {stopRun} from './run';

export function Thread({chat, onSend}: {chat: Chat; onSend(command: string): void}) {
  const stick = useStick<HTMLDivElement>(chat.runs, chat.runs.length);
  const busy = chat.runs.some(run => run.state === 'waiting');
  return (
    <div className="app-thread-page">
      <div className="app-thread" {...stick}>
        <ol className="app-column" aria-label={chat.title}>
          {chat.runs.map(run => (
            <RunView key={run.id} run={run} />
          ))}
        </ol>
      </div>
      <div className="app-thread-composer">
        {busy && <PhoneNote />}
        <Composer onSend={onSend} />
      </div>
    </div>
  );
}

const RunView = memo(function RunView({run}: {run: Run}) {
  const {act} = useWindow();
  const named = usePref(ringPlace) === 'named';
  const {copied, copy} = useCopy();
  const stick = useStick<HTMLPreElement>(run.output);
  const open = isOpen(run);
  return (
    <li>
      <p className="app-asked">{run.command}</p>
      <div className="app-answer" aria-busy={open}>
        <div className="app-mark">
          {open ? <Ring mode="think" /> : <CircleDashed aria-hidden="true" />}
          {named && <span>Phone shell</span>}
          <span className="app-visually-hidden" role="status">
            {open ? 'Running' : 'Ended'}
          </span>
        </div>
        {run.cut && <p className="app-run-note">Only the end is shown.</p>}
        {run.output && (
          <pre {...stick} tabIndex={0} aria-label={`Output of ${run.command}`}>
            {run.output}
          </pre>
        )}
        <Ending run={run} />
        {/* Apart by their keys: Stop must not turn into a button that runs the command again. */}
        {open ? (
          <div key="open" className="app-run-keys">
            <button type="button" className="app-quiet" onClick={() => stopRun(run.id)}>
              <Square aria-hidden="true" />
              Stop
            </button>
          </div>
        ) : (
          <div key="ended" className="app-run-keys">
            <button
              type="button"
              className="app-quiet"
              onClick={event => {
                if (event.detail > 1) return; // the second half of a double click on Stop
                act('show-terminal');
                runInTerminal(run.command);
              }}
            >
              <SquareTerminal aria-hidden="true" />
              Open in terminal
            </button>
            {run.output && (
              <button type="button" className="app-quiet" onClick={() => copy(run.output)}>
                {copied ? <Check aria-hidden="true" /> : <Copy aria-hidden="true" />}
                {copied === false ? 'Couldn’t copy' : copied ? 'Copied' : 'Copy output'}
              </button>
            )}
          </div>
        )}
      </div>
    </li>
  );
});

function Ending({run}: {run: Run}) {
  if (run.state === 'waiting') return <p className="app-run-note">Waiting for the phone’s shell…</p>;
  if (run.state === 'stopped') return <p className="app-run-note">Stopped</p>;
  if (run.state === 'failed') return <p className="app-run-note problem">{run.problem}</p>;
  if (run.state !== 'done') return null;
  if (run.code === null) return <p className="app-run-note">Ended without an exit status</p>;
  if (run.code !== 0) return <p className="app-run-note problem">Exit status {run.code}</p>;
  return run.output ? null : <p className="app-run-note">Done, with nothing printed</p>;
}

/** For a box that follows the end of its content, unless it was scrolled away
 *  from there. A change of `asked` always goes to the end. */
function useStick<T extends HTMLElement>(content: unknown, asked = 0) {
  const ref = useRef<T>(null);
  const stuck = useRef(true);
  const last = useRef(asked);
  useLayoutEffect(() => {
    if (last.current !== asked) stuck.current = true;
    last.current = asked;
    if (stuck.current && ref.current) ref.current.scrollTop = ref.current.scrollHeight;
  }, [content, asked]);
  useEffect(() => {
    const element = ref.current;
    if (!element) return;
    const observer = new ResizeObserver(() => {
      if (stuck.current) element.scrollTop = element.scrollHeight;
    });
    observer.observe(element);
    return () => observer.disconnect();
  }, []);
  const onScroll = (event: UIEvent<T>) => {
    const {scrollHeight, scrollTop, clientHeight} = event.currentTarget;
    stuck.current = scrollHeight - scrollTop - clientHeight < 24;
  };
  return {ref, onScroll};
}
