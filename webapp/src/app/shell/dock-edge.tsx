import {useState, type KeyboardEvent, type PointerEvent} from 'react';
import {dockHeight} from '../state/prefs';
import {DOCK_CLOSES, dockFit} from '../state/shell';

interface DockEdgeProps {
  height: number;
  /** The main area's height. */
  room: number;
  onDragging(dragging: boolean): void;
  onClose(): void;
}

/** The terminal dock's top edge: drag it, or use the arrow keys. */
export function DockEdge({height, room, onDragging, onClose}: DockEdgeProps) {
  const [from, setFrom] = useState<{y: number; height: number} | null>(null);

  const down = (event: PointerEvent) => {
    if (event.button) return;
    event.currentTarget.setPointerCapture(event.pointerId);
    setFrom({y: event.clientY, height});
    onDragging(true);
  };
  const wanted = (event: PointerEvent) => from!.height + from!.y - event.clientY;
  const move = (event: PointerEvent) => {
    if (from) dockHeight.set(dockFit(wanted(event), room));
  };
  const up = (event: PointerEvent) => {
    if (!from) return;
    setFrom(null);
    onDragging(false);
    if (wanted(event) > DOCK_CLOSES) return;
    dockHeight.set(from.height);
    onClose();
  };
  const onKeyDown = (event: KeyboardEvent) => {
    const step = {ArrowUp: 24, ArrowDown: -24}[event.key];
    if (!step) return;
    event.preventDefault();
    dockHeight.set(dockFit(height + step, room));
  };

  return (
    <div
      className="app-dock-edge"
      role="separator"
      aria-label="Terminal height"
      aria-orientation="horizontal"
      aria-valuenow={height}
      aria-valuemin={dockFit(0, room)}
      aria-valuemax={dockFit(room, room)}
      tabIndex={0}
      onPointerDown={down}
      onPointerMove={move}
      onPointerUp={up}
      onPointerCancel={() => {
        setFrom(null);
        onDragging(false);
      }}
      onDoubleClick={() => dockHeight.set(null)}
      onKeyDown={onKeyDown}
    />
  );
}
