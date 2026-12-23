import {Camera, ChevronLeft, House, Keyboard, LockKeyhole, Maximize2, Minimize2, Minus, Plus, Sun, Volume2, VolumeX, type LucideIcon} from 'lucide-react';
import {useEffect, useId, useMemo, useRef, type ReactNode} from 'react';
import type {SideKey} from '../machine/types';
import type {FullScreen} from './full-screen';
import type {Option} from './options-menu';
import {useSideKey} from './side-key';
import {handsOf, type Drawer} from './use-drawer';

/** Dragged this far, the slip outside full screen is a tap on it. */
const ENTER = 20;

interface PhoneDrawerProps {
  drawer: Drawer;
  fullScreen: FullScreen;
  /** The phone's name and what it does. */
  title: ReactNode;
  options: Record<'home' | 'power' | 'sound' | 'text' | 'screenshot', Option>;
  /** The side keys work. */
  up: boolean;
  asleep: boolean;
  muted: boolean;
  onVolume(): void;
  /** Whether the picture is stretched, or null where that is no question. */
  fills: boolean | null;
}

/** On a real phone: the slip at the right edge, and in full screen the drawer it opens. */
export function PhoneDrawer({drawer, fullScreen, title, options, up, asleep, muted, onVolume, fills}: PhoneDrawerProps) {
  const {open, setOpen, room, sheet} = drawer;
  const {on, enter, leave, setFill, hint} = fullScreen;
  const slip = useRef<HTMLButtonElement>(null);
  const id = useId();
  const latest = useRef(enter);
  useEffect(() => {
    latest.current = enter;
  });
  const slipHands = useMemo(() => {
    let [from, to] = [0, 0];
    return handsOf({
      grab: x => void (from = x),
      pull: x => void (to = x),
      letGo: now => now !== Infinity && from - to > ENTER && latest.current(),
    });
  }, []);

  useEffect(() => {
    // the "…" menu it came from is gone
    if (on && document.activeElement === document.body) slip.current?.focus({preventScroll: true});
  }, [on]);
  useEffect(() => {
    if (!open) return;
    const box = sheet.current;
    const before = document.activeElement;
    box?.focus({preventScroll: true});
    return () => {
      const now = document.activeElement;
      if (now !== document.body && !box?.contains(now)) return; // a control has put it somewhere
      const back = before instanceof HTMLElement && before !== document.body && before.isConnected ? before : slip.current;
      back?.focus({preventScroll: true});
    };
  }, [open, sheet]);

  const row = (Icon: LucideIcon, {label, disabled, run}: Option, stays = false) => (
    <button
      type="button"
      className="phone-menu-row"
      disabled={disabled}
      onClick={() => {
        if (!stays) setOpen(false);
        run();
      }}
    >
      <Icon aria-hidden="true" />
      {label}
    </button>
  );
  return (
    <div
      ref={room}
      className="phone-room"
      data-open={open || undefined}
      {...(on ? drawer.hands : slipHands)}
      onKeyDown={event => {
        if (event.key !== 'Escape' || !open) return;
        event.stopPropagation();
        setOpen(false);
      }}
    >
      {on && (
        <>
          <div className="phone-shade" onClick={() => setOpen(false)} />
          <aside ref={sheet} id={id} className="phone-drawer" data-theme="dark" role="dialog" aria-label="Phone controls" tabIndex={-1} inert={!open}>
            {title}
            <button type="button" className="phone-pill is-dark" onClick={leave}>
              <Minimize2 size={14} aria-hidden="true" />
              Exit Full Screen
            </button>
            <div className="phone-menu-group">
              {row(House, options.home)}
              {row(asleep ? Sun : LockKeyhole, options.power)}
              <div className="phone-menu-row is-volume" role="group" aria-label="Volume">
                {muted ? <VolumeX aria-hidden="true" /> : <Volume2 aria-hidden="true" />}
                <span aria-hidden="true">Volume</span>
                <VolumeKey name="volume-down" label="Volume down" Icon={Minus} enabled={up} onPress={onVolume} />
                <VolumeKey name="volume-up" label="Volume up" Icon={Plus} enabled={up} onPress={onVolume} />
              </div>
              {row(muted ? Volume2 : VolumeX, options.sound, true)}
            </div>
            <div className="phone-menu-group">
              {row(Keyboard, options.text)}
              {row(Camera, options.screenshot)}
              {fills !== null && (
                <button type="button" role="switch" aria-checked={fills} className="phone-menu-row is-switch" onClick={() => setFill(!fills)}>
                  <Maximize2 aria-hidden="true" />
                  Fill the Screen
                </button>
              )}
            </div>
            {hint && <p className="phone-drawer-hint">{hint}</p>}
          </aside>
        </>
      )}
      <button
        ref={slip}
        type="button"
        className="phone-slip"
        aria-label={on ? 'Phone controls' : 'Full Screen'}
        title={on ? 'Phone controls' : 'Full Screen'}
        aria-expanded={on ? open : undefined}
        aria-controls={on ? id : undefined}
        onClick={() => (on ? setOpen(!open) : enter())}
      >
        <span>{on ? <ChevronLeft aria-hidden="true" /> : <Maximize2 aria-hidden="true" />}</span>
      </button>
    </div>
  );
}

function VolumeKey({name, label, Icon, enabled, onPress}: {name: SideKey; label: string; Icon: LucideIcon; enabled: boolean; onPress(): void}) {
  const key = useSideKey(name, enabled, onPress);
  return (
    <button type="button" className="phone-round is-ink" aria-label={label} {...key}>
      <Icon size={16} aria-hidden="true" />
    </button>
  );
}
