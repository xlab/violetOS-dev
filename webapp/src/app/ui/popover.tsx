import {useEffect, useLayoutEffect, useRef, type KeyboardEvent, type ReactNode} from 'react';
import {createPortal} from 'react-dom';

/** What a popover stands at: an element, or a point (a right-click). */
export type Anchor = HTMLElement | {x: number; y: number};

interface PopoverProps {
  anchor: Anchor;
  label: string;
  role?: 'menu' | 'dialog';
  /** Which edge of the anchor it lines up with. */
  align?: 'start' | 'center' | 'end';
  /** The side it opens to when there is room. */
  side?: 'above' | 'below';
  className?: string;
  onClose(): void;
  children: ReactNode;
}

const GAP = 8;
const EDGE = 8;

/** A box over the page. A press outside or Escape closes it and the focus goes back. */
export function Popover({anchor, label, role = 'dialog', align = 'start', side = 'below', className = '', onClose, children}: PopoverProps) {
  const box = useRef<HTMLDivElement>(null);
  const close = useRef(onClose);
  close.current = onClose;

  useLayoutEffect(() => {
    const place = () => {
      const {width, height} = box.current!.getBoundingClientRect();
      const from = anchor instanceof HTMLElement ? anchor.getBoundingClientRect() : new DOMRect(anchor.x, anchor.y, 0, 0);
      const gap = anchor instanceof HTMLElement ? GAP : 0;
      const left = align === 'start' ? from.left : align === 'end' ? from.right - width : from.left + (from.width - width) / 2;
      const above = from.top - gap - height;
      const below = from.bottom + gap;
      const fitsAbove = above >= EDGE;
      const fitsBelow = below + height <= innerHeight - EDGE;
      const top = side === 'above' ? (fitsAbove || !fitsBelow ? above : below) : fitsBelow || !fitsAbove ? below : above;
      const {style} = box.current!;
      style.left = `${Math.max(EDGE, Math.min(left, innerWidth - EDGE - width))}px`;
      style.top = `${Math.max(EDGE, Math.min(top, innerHeight - EDGE - height))}px`;
    };
    place();
    addEventListener('resize', place);
    return () => removeEventListener('resize', place);
  }, [anchor, align, side]);

  useEffect(() => {
    const before = document.activeElement;
    box.current!.querySelector<HTMLElement>('[aria-checked="true"], button:not(:disabled), a, input')?.focus({preventScroll: true});
    const press = (event: PointerEvent) => {
      const target = event.target as Node;
      if (box.current?.contains(target)) return;
      // the anchor's own click would open it again
      if (anchor instanceof HTMLElement && anchor.contains(target)) return;
      close.current();
    };
    addEventListener('pointerdown', press, true);
    return () => {
      removeEventListener('pointerdown', press, true);
      if (before instanceof HTMLElement && (document.activeElement === document.body || !document.activeElement)) before.focus({preventScroll: true});
    };
  }, [anchor]);

  const onKeyDown = (event: KeyboardEvent) => {
    if (event.key === 'Escape') {
      event.stopPropagation();
      close.current();
    }
    if (role !== 'menu') return;
    if (event.key === 'Tab') close.current();
    const step = event.key === 'ArrowDown' ? 1 : event.key === 'ArrowUp' ? -1 : 0;
    if (!step) return;
    event.preventDefault();
    const items = [...box.current!.querySelectorAll<HTMLElement>('button:not(:disabled), a')];
    items.at((items.indexOf(document.activeElement as HTMLElement) + step) % items.length)?.focus();
  };

  return createPortal(
    <div ref={box} role={role} aria-label={label} className={`app-popover ${className}`} onKeyDown={onKeyDown}>
      {children}
    </div>,
    document.body,
  );
}
