import {
  ArrowBigUp,
  ArrowDown,
  ArrowLeft,
  ArrowLeftToLine,
  ArrowRight,
  ArrowRightToLine,
  ArrowUp,
  ChevronsDown,
  ChevronsUp,
  ClipboardPaste,
  Copy,
  Delete,
  Keyboard,
  KeyboardOff,
} from 'lucide-react';
import {useEffect, useRef, useSyncExternalStore, type PointerEvent, type ReactNode} from 'react';
import type {BarKey, Modifiers} from './renderer';
import type {TouchModifiers} from './touch-modifiers';

const REPEAT_AFTER_MS = 280;
const REPEAT_MS = 60;
const ICON = {size: 15, strokeWidth: 2};

interface KeyPanelProps {
  modifiers: TouchModifiers;
  keyboardShown: boolean;
  onKey(key: BarKey, modifiers: Modifiers): void;
  onText(text: string): void;
  onCopy(): void;
  onPaste(): void;
  onKeyboard(open: boolean): void;
}

interface KeyProps {
  label: string;
  children: ReactNode;
  repeat?: boolean;
  press(): void;
}

/** Acts on touch, not on release, and leaves the focus where it is. */
function Key({label, children, repeat, press}: KeyProps) {
  const timer = useRef<ReturnType<typeof setTimeout>>(undefined);
  const act = useRef(press);
  act.current = press;
  const stop = () => clearTimeout(timer.current);
  useEffect(() => stop, []);
  return (
    <button
      type="button"
      className="term-key"
      aria-label={label}
      onPointerDown={event => {
        event.preventDefault();
        act.current();
        if (!repeat) return;
        const again = () => {
          act.current();
          timer.current = setTimeout(again, REPEAT_MS);
        };
        timer.current = setTimeout(again, REPEAT_AFTER_MS);
      }}
      onPointerUp={stop}
      onPointerCancel={stop}
      onPointerLeave={stop}
      onClick={event => event.detail === 0 && act.current()} // from a keyboard or a screen reader
    >
      {children}
    </button>
  );
}

/** The keys a touch keyboard lacks. Shift gives the second layer: @ # * &, Home, End, Page Up and Page Down. */
export function KeyPanel({modifiers, keyboardShown, onKey, onText, onCopy, onPaste, onKeyboard}: KeyPanelProps) {
  const {held, kept, on} = useSyncExternalStore(modifiers.subscribe, modifiers.getState);
  const shownAtPress = useRef(false);

  const key = (name: BarKey, label: string, face: ReactNode, repeat = false) => (
    <Key label={label} repeat={repeat} press={() => {
      // Shift chose this key already; only Tab tells the two apart by itself.
      onKey(name, {...modifiers.getState().on, shift: name === 'Tab' && on.shift});
      modifiers.used();
    }}>
      {face}
    </Key>
  );
  const text = (plain: string, shifted: string) => {
    const char = on.shift ? shifted : plain;
    // The layer has done what Shift would do.
    return <Key label={char} press={() => onText(char)}>{char}</Key>;
  };
  const modifier = (name: keyof Modifiers, label: string, face: ReactNode) => {
    const release = (event: PointerEvent) => {
      event.preventDefault();
      modifiers.release(name);
    };
    return (
      <button
        type="button"
        className={`term-key${held[name] ? ' is-held' : ''}${kept[name] ? ' is-kept' : ''}`}
        aria-label={label}
        aria-pressed={on[name]}
        onPointerDown={event => {
          event.preventDefault();
          event.currentTarget.setPointerCapture(event.pointerId);
          modifiers.press(name);
        }}
        onPointerUp={release}
        onPointerCancel={release}
        onClick={event => {
          if (event.detail) return;
          modifiers.press(name);
          modifiers.release(name);
        }}
      >
        {face}
      </button>
    );
  };

  return (
    <div className="term-keys" role="group" aria-label="Terminal keys">
      <div className="term-key-row">
        {key('Escape', 'Escape', 'esc')}
        {modifier('ctrl', 'Control', 'ctrl')}
        {modifier('alt', 'Alt', 'alt')}
        {key('Tab', on.shift ? 'Back tab' : 'Tab', 'tab', true)}
        {key('Enter', 'Return', 'ret')}
        <Key label="Copy" press={onCopy}><Copy {...ICON} /></Key>
        <Key label="Paste" press={onPaste}><ClipboardPaste {...ICON} /></Key>
        <button
          type="button"
          className="term-key"
          aria-label={keyboardShown ? 'Hide keyboard' : 'Show keyboard'}
          // The press itself may take the focus away, and with it the keyboard.
          onPointerDown={() => (shownAtPress.current = keyboardShown)}
          // iOS shows its keyboard only for a focus() inside a click that nobody prevented.
          onClick={() => onKeyboard(!shownAtPress.current)}
        >
          {keyboardShown ? <KeyboardOff {...ICON} /> : <Keyboard {...ICON} />}
        </button>
      </div>
      <div className="term-key-row">
        {modifier('shift', 'Shift', <ArrowBigUp {...ICON} />)}
        {text('~', '@')}
        {text('|', '#')}
        {text('/', '*')}
        {text('-', '&')}
        {on.ctrl
          ? <Key label="Control C" press={() => onText('c')}>^C</Key>
          : on.shift
          ? key('Delete', 'Delete forward', <Delete {...ICON} style={{transform: 'scaleX(-1)'}} />, true)
          : key('Backspace', 'Backspace', <Delete {...ICON} />, true)}
        {on.shift
          ? key('Home', 'Home', <ArrowLeftToLine {...ICON} />)
          : key('ArrowLeft', 'Left', <ArrowLeft {...ICON} />, true)}
        {on.shift
          ? key('PageUp', 'Page up', <ChevronsUp {...ICON} />, true)
          : key('ArrowUp', 'Up', <ArrowUp {...ICON} />, true)}
        {on.shift
          ? key('PageDown', 'Page down', <ChevronsDown {...ICON} />, true)
          : key('ArrowDown', 'Down', <ArrowDown {...ICON} />, true)}
        {on.shift
          ? key('End', 'End', <ArrowRightToLine {...ICON} />)
          : key('ArrowRight', 'Right', <ArrowRight {...ICON} />, true)}
      </div>
    </div>
  );
}
