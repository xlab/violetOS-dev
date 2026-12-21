import {useEffect, useRef, type KeyboardEvent, type ReactNode, type RefObject} from 'react';

interface PopoverProps {
  /** The button that opened it: gets the focus back, and closes it by itself. */
  anchor: RefObject<HTMLButtonElement | null>;
  onClose(): void;
  className: string;
  label: string;
  children: ReactNode;
}

const rows = (list: HTMLElement) => [...list.querySelectorAll<HTMLButtonElement>('button:not(:disabled)')];

/** A menu under or over its button: arrows move, Escape and a press elsewhere close. */
export function Popover({anchor, onClose, className, label, children}: PopoverProps) {
  const list = useRef<HTMLDivElement>(null);
  const close = useRef(onClose);
  useEffect(() => {
    close.current = onClose;
  });

  useEffect(() => {
    rows(list.current!)[0]?.focus({preventScroll: true});
    const pressed = (event: PointerEvent) => {
      const target = event.target as Node;
      if (!list.current?.contains(target) && !anchor.current?.contains(target)) close.current();
    };
    const left = () => close.current();
    document.addEventListener('pointerdown', pressed, true);
    window.addEventListener('blur', left);
    return () => {
      document.removeEventListener('pointerdown', pressed, true);
      window.removeEventListener('blur', left);
    };
  }, [anchor]);

  function keyDown(event: KeyboardEvent) {
    const all = rows(list.current!);
    const now = all.indexOf(document.activeElement as HTMLButtonElement);
    const next = {
      ArrowDown: (now + 1) % all.length,
      ArrowUp: (now - 1 + all.length) % all.length,
      Home: 0,
      End: all.length - 1,
    }[event.key];
    if (next !== undefined) all[next].focus();
    else if (event.key === 'Escape') {
      onClose();
      anchor.current?.focus();
    } else if (event.key === 'Tab') {
      // The focus goes on from the button, not from a row that is about to go.
      onClose();
      return anchor.current?.focus();
    } else return;
    event.preventDefault();
    event.stopPropagation();
  }

  return (
    <div ref={list} className={`phone-popover ${className}`} role="menu" aria-label={label} onKeyDown={keyDown}>
      {children}
    </div>
  );
}
