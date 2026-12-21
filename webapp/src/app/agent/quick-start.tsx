import {useState} from 'react';
import {isMac} from '../state/browser';
import {useCopy} from '../ui/copy';
import {Popover} from '../ui/popover';
import {draftLink, QUICK_START, type CodingAgent} from './prompts';

const AGENTS: readonly CodingAgent[] = ['Codex', 'Claude', 'Other'];

/** "Quick start": copies the setup prompt, and on a Mac opens the agent with it. */
export function QuickStart() {
  const [anchor, setAnchor] = useState<HTMLElement | null>(null);
  return (
    <>
      <button type="button" className="app-glass" aria-haspopup="dialog" aria-expanded={!!anchor} onClick={event => setAnchor(anchor ? null : event.currentTarget)}>
        Quick start
      </button>
      {anchor && (
        <Popover anchor={anchor} align="center" side="above" label="Quick start" className="app-handoff" onClose={() => setAnchor(null)}>
          <Handoff />
        </Popover>
      )}
    </>
  );
}

function Handoff() {
  const {copy} = useCopy();
  const [said, setSaid] = useState('');
  const hand = async (agent: CodingAgent) => {
    const done = await copy(QUICK_START);
    const paste = isMac ? '⌘V' : 'Ctrl+V';
    if (!done) setSaid('Couldn’t copy. Try again.');
    else if (isMac && agent !== 'Other') setSaid(`✓ Copied. No prompt in ${agent}? Press ${paste}.`);
    else setSaid(`✓ Copied. Paste in your agent with ${paste}.`);
  };
  return (
    <>
      <p>
        Choose an agent to copy the setup prompt.
        <br />
        Then paste it in a new chat.
      </p>
      {AGENTS.map(agent => {
        const link = isMac ? draftLink(agent, QUICK_START) : null;
        const content = (
          <>
            {agent !== 'Other' && <Mark agent={agent} />}
            {agent}
          </>
        );
        return link ? (
          <a key={agent} className="app-pill dark h44" href={link} onClick={() => void hand(agent)}>
            {content}
          </a>
        ) : (
          <button key={agent} type="button" className="app-pill dark h44" onClick={() => void hand(agent)}>
            {content}
          </button>
        );
      })}
      <p className="app-handoff-said" role="status">
        {said}
      </p>
    </>
  );
}

const CLOUD = 'M6 20Q2 19 2 15Q1 6 6 6Q10 0 16 5Q22 5 22 11Q24 21 17 20Q12 23 6 20M7 9L10 12L7 15M13 15L17 15';
const RAYS = Array.from({length: 14}, (_, i) => {
  const angle = (i * Math.PI) / 7 + 0.1;
  const length = [10, 11, 8, 10, 11, 9][i % 6];
  return `M12 12L${(12 + length * Math.cos(angle)).toFixed(2)} ${(12 + length * Math.sin(angle)).toFixed(2)}`;
}).join('');

function Mark({agent}: {agent: 'Codex' | 'Claude'}) {
  return (
    <svg viewBox="0 0 24 24" aria-hidden="true" fill="none" stroke="currentColor" strokeWidth="1.65" strokeLinecap="round" strokeLinejoin="round">
      <path d={agent === 'Codex' ? CLOUD : RAYS} />
    </svg>
  );
}
