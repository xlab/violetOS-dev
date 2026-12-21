/**
 * The panes' keys. Browsers and window managers leave these alone:
 * the scheme is kitty's (Ctrl+Shift+Enter, [ and ]), the same on every system.
 */
export type PaneAction =
  | 'copy'
  | 'paste'
  | 'select-all'
  | 'find'
  | 'split-right'
  | 'split-down'
  | 'close'
  | 'next'
  | 'previous'
  | 'bigger'
  | 'smaller'
  | 'normal-size';

type KeyPress = Pick<KeyboardEvent, 'key' | 'code' | 'metaKey' | 'ctrlKey' | 'altKey' | 'shiftKey'> &
  Partial<Pick<KeyboardEvent, 'getModifierState'>>;

export const IS_MAC = typeof navigator !== 'undefined' && /Mac|iPhone|iPad/.test(navigator.platform);

/** By what the key types; by its place on layouts without that letter, such as Cyrillic. */
function isKey(event: KeyPress, code: string, ...keys: string[]): boolean {
  const key = event.key.toLowerCase();
  return keys.includes(key) || (event.code === code && !/^[a-z]$/.test(key));
}

export function paneAction(event: KeyPress, mac = IS_MAC): PaneAction | null {
  const {ctrlKey: ctrl, shiftKey: shift, altKey: alt, metaKey: meta} = event;
  if (meta) {
    if (!mac || ctrl || shift || alt) return null;
    if (isKey(event, 'KeyC', 'c')) return 'copy';
    if (isKey(event, 'KeyV', 'v')) return 'paste';
    if (isKey(event, 'KeyA', 'a')) return 'select-all';
    return null;
  }
  if (!ctrl) return null;
  if (shift && event.key === 'Enter') return alt ? 'split-down' : 'split-right';
  if (shift && !alt) {
    if (isKey(event, 'KeyC', 'c')) return 'copy';
    if (isKey(event, 'KeyV', 'v')) return 'paste';
    if (isKey(event, 'KeyF', 'f')) return 'find';
    if (event.key === 'Backspace') return 'close';
    if (event.code === 'BracketRight') return 'next';
    if (event.code === 'BracketLeft') return 'previous';
  }
  // AltGr reports itself as Ctrl+Alt on Windows and types characters such as }.
  if (alt && !shift && !event.getModifierState?.('AltGraph')) {
    if (isKey(event, 'Equal', '=', '+')) return 'bigger';
    if (isKey(event, 'Minus', '-')) return 'smaller';
    if (event.code === 'Digit0') return 'normal-size';
  }
  return null;
}

const KEYS: Record<PaneAction, readonly [mac: string, other: string]> = {
  copy: ['⌘C', 'Ctrl+Shift+C'],
  paste: ['⌘V', 'Ctrl+Shift+V'],
  'select-all': ['⌘A', ''],
  find: ['⌃⇧F', 'Ctrl+Shift+F'],
  'split-right': ['⌃⇧↩', 'Ctrl+Shift+Enter'],
  'split-down': ['⌃⌥⇧↩', 'Ctrl+Alt+Shift+Enter'],
  close: ['⌃⇧⌫', 'Ctrl+Shift+Backspace'],
  next: ['⌃⇧]', 'Ctrl+Shift+]'],
  previous: ['⌃⇧[', 'Ctrl+Shift+['],
  bigger: ['⌃⌥=', 'Ctrl+Alt+='],
  smaller: ['⌃⌥-', 'Ctrl+Alt+-'],
  'normal-size': ['⌃⌥0', 'Ctrl+Alt+0'],
};

export function keysOf(action: PaneAction, mac = IS_MAC): string {
  return KEYS[action][mac ? 0 : 1];
}

/** Held while clicking a link. */
export function opensLinks(event: Pick<MouseEvent, 'metaKey' | 'ctrlKey' | 'altKey'>, mac = IS_MAC): boolean {
  return !event.altKey && (mac ? event.metaKey && !event.ctrlKey : event.ctrlKey && !event.metaKey);
}
