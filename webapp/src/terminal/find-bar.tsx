import {ChevronDown, ChevronUp, X} from 'lucide-react';
import {useEffect, useRef, useState} from 'react';
import type {FindResult} from './renderer';

interface FindBarProps {
  find(text: string, older: boolean): Promise<FindResult>;
  onClose(): void;
}

/** Searches the screen and the history, newest first. */
export function FindBar({find, onClose}: FindBarProps) {
  const [text, setText] = useState('');
  const [found, setFound] = useState<FindResult | null>(null);
  const input = useRef<HTMLInputElement>(null);
  const newest = useRef(0);

  useEffect(() => input.current?.focus(), []);

  const go = (needle: string, older: boolean) => {
    const turn = ++newest.current;
    find(needle, older).then(
      result => {
        if (turn === newest.current) setFound(needle ? result : null);
      },
      () => {
        // A newer search took its place.
      },
    );
  };

  return (
    <div className="term-find" role="search">
      <input
        ref={input}
        value={text}
        placeholder="Find"
        aria-label="Find in this terminal"
        spellCheck={false}
        autoCapitalize="off"
        onChange={event => {
          setText(event.target.value);
          go(event.target.value, true);
        }}
        onKeyDown={event => {
          event.stopPropagation();
          if (event.key === 'Escape') onClose();
          else if (event.key === 'Enter' && text) go(text, !event.shiftKey);
        }}
      />
      <span className="term-find-count" role="status">
        {found && (found.total ? `${found.index + 1} of ${found.total}` : 'None')}
      </span>
      <button type="button" className="term-button" title="Older  ↩" aria-label="Older match" disabled={!found?.total} onClick={() => go(text, true)}>
        <ChevronUp size={14} />
      </button>
      <button type="button" className="term-button" title="Newer  ⇧↩" aria-label="Newer match" disabled={!found?.total} onClick={() => go(text, false)}>
        <ChevronDown size={14} />
      </button>
      <button type="button" className="term-button" title="Close  esc" aria-label="Close search" onClick={onClose}>
        <X size={14} />
      </button>
    </div>
  );
}
