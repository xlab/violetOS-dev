import {X} from 'lucide-react';
import {useEffect, useState} from 'react';
import {useMachine} from '../../machine/use-machine';

/** A program that asks sooner after its last page than this gets the note. */
const APART_MS = 1000;
const LONGEST_HOST = 60;

/** Shows what programs on the phone open with xdg-open in tabs of their own. A browser allows that only shortly after a key
 *  or a tap. Otherwise a note over the page has the address, and the last one stands. */
export function PageNote() {
  const machine = useMachine();
  const [address, setAddress] = useState<string | null>(null);

  useEffect(() => {
    let last = -Infinity;
    return machine.onOpenPage(url => {
      const again = performance.now() - last < APART_MS;
      last = performance.now();
      setAddress(!again && openTab(url) ? null : url);
    });
  }, [machine]);

  // There before it says something, so that a screen reader reads that out.
  return <div role="status">{address && <Note address={address} onDone={() => setAddress(null)} />}</div>;
}

function Note({address, onDone}: {address: string; onDone(): void}) {
  const {host, origin} = new URL(address);
  const path = address.slice(origin.length);
  return (
    // the terminal keeps the focus, and the keyboard stays open
    <div className="app-page-note" onMouseDown={event => event.preventDefault()}>
      <div className="app-page-note-text" title={address}>
        <p>The phone wants to open a page</p>
        {/* the end of a host says whose it is */}
        <b>{host.length > LONGEST_HOST ? `…${host.slice(-LONGEST_HOST)}` : host}</b>
        {path !== '/' && <small>{path}</small>}
      </div>
      <a className="app-pill dark h32" href={address} target="_blank" rel="noopener noreferrer" onClick={onDone}>
        Open
      </a>
      <button type="button" className="app-plain-key" aria-label="Close" onClick={onDone}>
        <X aria-hidden="true" />
      </button>
    </div>
  );
}

/** False when the browser did not allow it: asked for a tab without an opener it would not tell. */
function openTab(url: string): boolean {
  const tab = window.open(url, '_blank');
  if (tab) tab.opener = null;
  return tab !== null;
}
