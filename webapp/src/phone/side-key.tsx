import {useEffect, useRef, useState, type KeyboardEvent, type MouseEvent, type PointerEvent} from 'react';
import type {SideKey as Key} from '../machine/types';
import {useMachine} from '../machine/use-machine';

interface SideKeyProps {
  name: Key;
  label: string;
  hint: string;
  enabled: boolean;
  onPress?(): void;
}

/** A key on the edge of the phone. */
export function SideKey({name, label, hint, enabled, onPress}: SideKeyProps) {
  const key = useSideKey(name, enabled, onPress);
  return <button type="button" className={`phone-side-key is-${name}`} aria-label={label} title={hint} {...key} />;
}

/** What makes a button one of the phone's keys: down as long as it is held. */
export function useSideKey(name: Key, enabled: boolean, onPress?: () => void) {
  const machine = useMachine();
  const held = useRef(false);
  const [pressed, setPressed] = useState(false);

  function hold(down: boolean) {
    if (held.current === down) return;
    held.current = down;
    setPressed(down);
    machine.sideKey(name, down);
    if (down) onPress?.();
  }
  const release = useRef(() => {});
  useEffect(() => {
    release.current = () => hold(false);
  });
  useEffect(() => {
    // A key that is off, a page that is hidden or a panel that is gone gets no "up".
    const letGo = () => release.current();
    window.addEventListener('blur', letGo);
    document.addEventListener('visibilitychange', letGo);
    return () => {
      window.removeEventListener('blur', letGo);
      document.removeEventListener('visibilitychange', letGo);
      letGo();
    };
  }, [enabled]);

  const isPress = (event: KeyboardEvent) => event.key === ' ' || event.key === 'Enter';
  const pointer = (down: boolean) => (event: PointerEvent<HTMLButtonElement>) => {
    if (down && event.button !== 0) return;
    if (down) event.currentTarget.setPointerCapture(event.pointerId);
    hold(down);
  };
  return {
    disabled: !enabled,
    'data-pressed': pressed || undefined,
    onPointerDown: pointer(true),
    onPointerUp: pointer(false),
    onLostPointerCapture: pointer(false),
    onContextMenu: (event: MouseEvent) => event.preventDefault(),
    onKeyDown: (event: KeyboardEvent) => {
      if (!isPress(event)) return;
      event.preventDefault();
      if (!event.repeat) hold(true);
    },
    onKeyUp: (event: KeyboardEvent) => isPress(event) && hold(false),
    onBlur: () => hold(false),
  };
}
