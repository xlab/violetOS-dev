import {useLayoutEffect, useMemo, useRef, useState, type MouseEvent, type PointerEvent, type RefObject} from 'react';
import {EDGE} from './edge-swipe';
import {Slide, type Grip} from './slide';

/** A finger that went this far across drags. One that went up or down first does not. */
export const SLOP = 8;

export interface Drawer {
  open: boolean;
  setOpen(open: boolean): void;
  /** What the drawer, its slip and the shade are in. */
  room: RefObject<HTMLDivElement | null>;
  sheet: RefObject<HTMLElement | null>;
  grip: Grip;
  /** Drag it by any part of the room... */
  hands: Hands;
  /** ...or in from the edge, where the phone's screen is not. */
  edgeHands: Hands;
}

/** The drawer's place: open, closed, or under a finger. */
export function useDrawer(): Drawer {
  const [place, setPlace] = useState({open: false});
  const room = useRef<HTMLDivElement>(null);
  const sheet = useRef<HTMLElement>(null);
  const [setOpen, grip, own, fromEdge] = useMemo(() => {
    let slide: Slide | null = null;
    const setOpen = (open: boolean) => {
      slide = null; // a finger that is still on it pulls nothing any more
      setPlace({open});
    };
    const grip: Grip = {
      grab(x) {
        const {current} = sheet;
        if (current) slide = new Slide(x, current.hasAttribute('inert') ? 0 : 1, current.offsetWidth);
      },
      // Without a render for every step of the finger: the phone needs the time.
      pull(x, now) {
        if (!slide) return;
        room.current?.setAttribute('data-pulled', '');
        room.current?.style.setProperty('--out', String(slide.move(x, now)));
      },
      letGo(now) {
        if (slide) setOpen(slide.opens(now));
      },
    };
    const own = handsOf(grip);
    const atEdge = (event: PointerEvent) => event.clientX >= innerWidth - EDGE && !(event.target as Element).closest('.phone-live');
    return [setOpen, grip, own, {...own, onPointerDown: (event: PointerEvent) => atEdge(event) && own.onPointerDown(event)}] as const;
  }, []);
  useLayoutEffect(() => {
    room.current?.removeAttribute('data-pulled');
    room.current?.style.removeProperty('--out');
  }, [place]);
  return {open: place.open, setOpen, room, sheet, grip, hands: own, edgeHands: fromEdge};
}

export type Hands = ReturnType<typeof handsOf>;

/** Pointer handlers that give a finger that goes across to `grip`, and leave the others alone. */
export function handsOf(grip: Grip) {
  let from: {pointer: number; x: number; y: number} | null = null;
  let dragged = false;
  const end = (event: PointerEvent) => {
    if (from?.pointer !== event.pointerId) return;
    from = null;
    if (dragged) grip.letGo(event.type === 'pointerup' ? event.timeStamp : Infinity);
  };
  return {
    /** A first finger: the last drag is over. Its click may never have come (a touch gives
     *  none), nor its end, where full screen went from under the finger. */
    onPointerDownCapture: (event: PointerEvent) => {
      if (!event.isPrimary) return;
      from = null;
      dragged = false;
    },
    onPointerDown: (event: PointerEvent) => {
      if (from || event.button) return;
      from = {pointer: event.pointerId, x: event.clientX, y: event.clientY};
      dragged = false;
    },
    onPointerMove: (event: PointerEvent) => {
      if (from?.pointer !== event.pointerId) return;
      if (!dragged) {
        const [across, along] = [Math.abs(event.clientX - from.x), Math.abs(event.clientY - from.y)];
        if (Math.max(across, along) < SLOP) return;
        if (across < along) return void (from = null);
        dragged = true;
        event.currentTarget.setPointerCapture(event.pointerId); // a key that is held lets go
        grip.grab(from.x);
      }
      grip.pull(event.clientX, event.timeStamp);
    },
    onPointerUp: end,
    onPointerCancel: end,
    /** The end of a drag is no click. */
    onClickCapture: (event: MouseEvent) => {
      if (!dragged || !event.detail) return;
      dragged = false;
      event.stopPropagation();
      event.preventDefault();
    },
  };
}
