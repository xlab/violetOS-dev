import {REPOSITORY} from './prompts';
import {QuickStart} from './quick-start';

/** Under the phone while the chat is hidden. */
export function SourceBlock() {
  return (
    <div className="app-source">
      <p>VioletOS is open source</p>
      <div>
        <QuickStart />
        <a className="app-glass" href={REPOSITORY} target="_blank" rel="noreferrer">
          Show source
        </a>
      </div>
    </div>
  );
}
