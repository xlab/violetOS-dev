import {Ellipsis} from 'lucide-react';
import {useRef, useState} from 'react';
import {Popover} from './popover';

export interface Option {
  label: string;
  disabled?: boolean;
  run(): void;
}

/** The "…" key. `groups` are divided by a line; an empty one is left out. */
export function OptionsMenu({groups}: {groups: readonly (readonly Option[])[]}) {
  const button = useRef<HTMLButtonElement>(null);
  const [open, setOpen] = useState(false);
  return (
    <div className="phone-options">
      <button
        ref={button}
        type="button"
        className="phone-round is-ink"
        aria-label="Preview options"
        title="Preview options"
        aria-haspopup="menu"
        aria-expanded={open}
        onClick={() => setOpen(!open)}
      >
        <Ellipsis size={17} strokeWidth={2.5} aria-hidden="true" />
      </button>
      {open && (
        <Popover anchor={button} onClose={() => setOpen(false)} className="is-options" label="Preview options">
          {groups
            .filter(group => group.length > 0)
            .map(group => (
              <div key={group[0].label} role="group" className="phone-menu-group">
                {group.map(({label, disabled, run}) => (
                  <button
                    key={label}
                    type="button"
                    role="menuitem"
                    className="phone-menu-row"
                    disabled={disabled}
                    onPointerEnter={event => event.currentTarget.focus({preventScroll: true})}
                    onClick={() => {
                      setOpen(false);
                      button.current?.focus();
                      run();
                    }}
                  >
                    {label}
                  </button>
                ))}
              </div>
            ))}
        </Popover>
      )}
    </div>
  );
}
