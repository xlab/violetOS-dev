import {useRef, type KeyboardEvent, type PointerEvent} from 'react';
import {ratioAt, type Divider} from './layout';

interface DividerBarProps {
  divider: Divider;
  onRatio(ratio: number): void;
}

/** Drag, arrow keys, or a double click for equal halves. */
export function DividerBar({divider, onRatio}: DividerBarProps) {
  const {line, area, split, ratio} = divider;
  const drags = useRef(false);
  const sideways = split === 'right';

  const at = (event: PointerEvent<HTMLDivElement>) => {
    const surface = event.currentTarget.parentElement!.getBoundingClientRect();
    return ratioAt(divider, event.clientX - surface.left, event.clientY - surface.top);
  };
  const onKeyDown = (event: KeyboardEvent) => {
    const [less, more] = sideways ? ['ArrowLeft', 'ArrowRight'] : ['ArrowUp', 'ArrowDown'];
    const step = event.key === less ? -0.02 : event.key === more ? 0.02 : 0;
    if (!step) return;
    event.preventDefault();
    const length = sideways ? area.width : area.height;
    const next = (sideways ? area.left : area.top) + (ratio + step) * length;
    onRatio(ratioAt(divider, next, next));
  };

  return (
    <div
      className={`term-divider ${sideways ? 'is-upright' : 'is-level'}`}
      role="separator"
      tabIndex={0}
      aria-label="Divider between panes"
      aria-orientation={sideways ? 'vertical' : 'horizontal'}
      aria-valuenow={Math.round(ratio * 100)}
      style={line}
      onPointerDown={event => {
        if (event.button !== 0) return;
        event.preventDefault();
        event.currentTarget.setPointerCapture(event.pointerId);
        drags.current = true;
      }}
      onPointerMove={event => {
        if (drags.current) onRatio(at(event));
      }}
      onPointerUp={() => (drags.current = false)}
      onPointerCancel={() => (drags.current = false)}
      onDoubleClick={() => onRatio(0.5)}
      onKeyDown={onKeyDown}
    />
  );
}
