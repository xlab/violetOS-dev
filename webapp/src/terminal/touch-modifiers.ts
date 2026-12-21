import type {Modifiers} from './renderer';

type Modifier = keyof Modifiers;

const NONE: Modifiers = {ctrl: false, alt: false, shift: false};
const TAP_MS = 180;

const SHIFTED: Record<string, string> = {
  '1': '!', '2': '@', '3': '#', '4': '$', '5': '%', '6': '^', '7': '&', '8': '*', '9': '(', '0': ')',
  '-': '_', '=': '+', '[': '{', ']': '}', '\\': '|', ';': ':', "'": '"', ',': '<', '.': '>', '/': '?', '`': '~',
};

/** Ctrl, Alt and Shift of the touch bar: a tap keeps one down for the next key, a hold works like a real one. */
export class TouchModifiers {
  private held = NONE;
  private kept = NONE;
  private down: Record<Modifier, {at: number; used: boolean}> = {
    ctrl: {at: 0, used: false},
    alt: {at: 0, used: false},
    shift: {at: 0, used: false},
  };
  private snapshot = {held: NONE, kept: NONE, on: NONE};
  private listeners = new Set<() => void>();

  subscribe = (listener: () => void) => {
    this.listeners.add(listener);
    return () => void this.listeners.delete(listener);
  };

  /** What the bar shows, and `on`: what applies to a key now. */
  getState = () => this.snapshot;

  press(modifier: Modifier, now = performance.now()): void {
    this.down[modifier] = {at: now, used: false};
    this.set({...this.held, [modifier]: true}, this.kept);
  }

  release(modifier: Modifier, now = performance.now()): void {
    if (!this.held[modifier]) return;
    const {at, used} = this.down[modifier];
    const tapped = !used && now - at < TAP_MS;
    this.set({...this.held, [modifier]: false}, tapped ? {...this.kept, [modifier]: !this.kept[modifier]} : this.kept);
  }

  /** A key was typed: Ctrl and Alt let go, Shift stays until it is tapped again. */
  used(): void {
    for (const modifier of ['ctrl', 'alt', 'shift'] as const) this.down[modifier].used = true;
    if (this.kept.ctrl || this.kept.alt) this.set(this.held, {...this.kept, ctrl: false, alt: false});
  }

  reset(): void {
    this.set(NONE, NONE);
  }

  /** What a typed character becomes. */
  apply(text: string): string {
    const {ctrl, alt, shift} = this.snapshot.on;
    if (!text || (!ctrl && !alt && !shift) || text.startsWith('\x1b')) return text;
    let typed = shift ? [...text].map(char => SHIFTED[char] ?? char.toUpperCase()).join('') : text;
    if (ctrl && typed.length === 1) {
      const code = typed.toUpperCase().charCodeAt(0);
      if (code >= 0x40 && code <= 0x5f) typed = String.fromCharCode(code & 0x1f);
      else if (typed === ' ') typed = '\0';
    }
    this.used();
    return alt ? `\x1b${typed}` : typed;
  }

  private set(held: Modifiers, kept: Modifiers): void {
    this.held = held;
    this.kept = kept;
    const on = {ctrl: held.ctrl || kept.ctrl, alt: held.alt || kept.alt, shift: held.shift || kept.shift};
    this.snapshot = {held, kept, on};
    for (const listener of this.listeners) listener();
  }
}
