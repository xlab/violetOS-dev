import {ArrowUp, Check, ChevronDown, Copy, X} from 'lucide-react';
import {useEffect, useLayoutEffect, useRef, useState, type KeyboardEvent} from 'react';
import {useCopy} from '../ui/copy';
import {Popover} from '../ui/popover';
import {putAway, typed, useDraft} from './draft';

const sizesItself = CSS.supports('field-sizing', 'content');

interface ComposerProps {
  onSend(command: string): void;
  onType?(): void;
}

/** The raised box. What is typed runs on the phone; a starter's prompt is only copied. */
export function Composer({onSend, onType}: ComposerProps) {
  const draft = useDraft();
  const input = useRef<HTMLTextAreaElement>(null);
  const {copied, copy} = useCopy();

  useEffect(() => {
    if (matchMedia('(pointer: fine)').matches && document.activeElement === document.body) input.current!.focus();
  }, []);

  useLayoutEffect(() => {
    const element = input.current!;
    if (draft.forAgent) element.scrollTop = 0;
    if (sizesItself) return;
    element.style.height = 'auto';
    element.style.height = `${element.scrollHeight}px`;
  }, [draft]);

  const command = draft.text.trim();
  const send = () => {
    if (command && !draft.forAgent) onSend(command);
  };
  const onKeyDown = (event: KeyboardEvent) => {
    // 229: in Safari the Return that accepts an input method's word comes after the composition
    const composing = event.nativeEvent.isComposing || event.keyCode === 229;
    if (event.key !== 'Enter' || event.shiftKey || event.altKey || composing || draft.forAgent) return;
    event.preventDefault();
    send();
  };

  return (
    <div className="app-composer" onPointerDown={event => event.target === event.currentTarget && setTimeout(() => input.current?.focus())}>
      <textarea
        ref={input}
        rows={1}
        value={draft.text}
        aria-label={draft.forAgent ? 'Prompt for your coding agent' : 'Command for the phone'}
        placeholder="Type a command for the phone, like ls /apps"
        autoCapitalize="off"
        autoComplete="off"
        autoCorrect="off"
        spellCheck={draft.forAgent}
        enterKeyHint={draft.forAgent ? 'enter' : 'send'}
        onChange={event => {
          typed(event.target.value);
          onType?.();
        }}
        onKeyDown={onKeyDown}
      />
      <div className="app-composer-keys">
        {draft.forAgent ? (
          <>
            <button type="button" className="app-round s32" aria-label="Put the prompt away" title="Put the prompt away" onClick={putAway}>
              <X aria-hidden="true" />
            </button>
            <span className="app-composer-note">A prompt for your coding agent</span>
            <button type="button" className="app-pill dark h32" onClick={() => copy(draft.text)}>
              {copied ? <Check aria-hidden="true" /> : <Copy aria-hidden="true" />}
              {copied === false ? 'Couldn’t copy' : copied ? 'Copied' : 'Copy for your agent'}
            </button>
          </>
        ) : (
          <>
            <AnsweredBy />
            <button type="button" className="app-send" aria-label="Run on the phone" title="Run on the phone" disabled={!command} onClick={send}>
              <ArrowUp aria-hidden="true" />
            </button>
          </>
        )}
      </div>
    </div>
  );
}

/** Who answers. The Mac app's models are listed, and cannot be chosen here. */
function AnsweredBy() {
  const [anchor, setAnchor] = useState<HTMLElement | null>(null);
  return (
    <>
      <button
        type="button"
        className="app-quiet"
        aria-haspopup="menu"
        aria-expanded={!!anchor}
        onClick={event => setAnchor(anchor ? null : event.currentTarget)}
      >
        Phone shell
        <ChevronDown aria-hidden="true" />
      </button>
      {anchor && (
        <Popover anchor={anchor} role="menu" side="above" label="Answered by" className="app-models" onClose={() => setAnchor(null)}>
          <p className="app-menu-heading">Answered by</p>
          <button type="button" role="menuitemradio" aria-checked="true" onClick={() => setAnchor(null)}>
            <span>
              Phone shell <small>on the phone</small>
            </span>
            <small>Runs each message on its own, from the home folder</small>
            <Check aria-hidden="true" />
          </button>
          <button type="button" role="menuitemradio" aria-checked="false" aria-disabled="true">
            <span>
              ChatGPT <small>GPT-6.2 Sol</small>
            </span>
            <small>Needs the Mac app</small>
          </button>
        </Popover>
      )}
    </>
  );
}
