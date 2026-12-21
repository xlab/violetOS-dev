import {useLayoutEffect, useRef, useState, type KeyboardEvent} from 'react';
import {createPortal} from 'react-dom';

export interface MenuItem {
  label: string;
  keys?: string;
  /** Why it cannot be chosen now. */
  refusal?: string | null;
  choose(): void;
}

interface PaneMenuProps {
  x: number;
  y: number;
  /** Groups, with a line between them. */
  groups: MenuItem[][];
  onClose(): void;
}

const MARGIN = 8;

export function PaneMenu({x, y, groups, onClose}: PaneMenuProps) {
  const menu = useRef<HTMLDivElement>(null);
  const [place, setPlace] = useState({left: x, top: y});

  useLayoutEffect(() => {
    const {offsetWidth, offsetHeight} = menu.current!;
    setPlace({
      left: Math.max(MARGIN, Math.min(x, window.innerWidth - offsetWidth - MARGIN)),
      top: Math.max(MARGIN, Math.min(y, window.innerHeight - offsetHeight - MARGIN)),
    });
    menu.current!.focus();
  }, [x, y]);

  const onKeyDown = (event: KeyboardEvent) => {
    event.stopPropagation();
    if (event.key === 'Escape' || event.key === 'Tab') {
      event.preventDefault();
      return onClose();
    }
    if (event.key !== 'ArrowDown' && event.key !== 'ArrowUp') return;
    event.preventDefault();
    const items = [...menu.current!.querySelectorAll<HTMLButtonElement>('button:enabled')];
    const at = items.indexOf(document.activeElement as HTMLButtonElement);
    const next = event.key === 'ArrowDown' ? at + 1 : at < 0 ? items.length - 1 : at - 1;
    items[(next + items.length) % items.length]?.focus();
  };

  return createPortal(
    <div
      className="term-menu-back"
      onPointerDown={event => {
        if (event.target === event.currentTarget) onClose();
      }}
      onContextMenu={event => event.preventDefault()}
    >
      <div ref={menu} className="term-menu" role="menu" tabIndex={-1} style={place} onKeyDown={onKeyDown}>
        {groups.map((items, group) => (
          <div key={group} role="group">
            {items.map(({label, keys, refusal, choose}) => (
              <button
                key={label}
                type="button"
                role="menuitem"
                disabled={Boolean(refusal)}
                title={refusal ?? undefined}
                onClick={() => {
                  onClose();
                  choose();
                }}
              >
                <span>{label}</span>
                <kbd>{keys}</kbd>
              </button>
            ))}
          </div>
        ))}
      </div>
    </div>,
    document.body,
  );
}

