/**
 * Text entry with the on-screen keyboards of Android.
 *
 * What Chrome 159 reports for the terminal's hidden `<textarea>`, recorded on a Pixel with Simple Keyboard
 * and on a REDMAGIC with Gboard:
 *
 * 1. A keyboard deletes with `InputConnection.deleteSurroundingText()`. If the field is empty there is nothing
 *    to delete: the page gets `keydown` 229 + `keyup` 229, without a key and without an `input` event.
 * 2. A keyboard that sends key events instead need not fill in the scan code, and then `event.code` is empty.
 *    WraithTerm looks keys up by `code` alone, and it cancels the event, so Enter, Backspace, Tab and the
 *    arrows did nothing. Gboard fills it in; Simple Keyboard and `adb shell input` do not.
 *
 * So the field always holds some spaces while it is focused, which makes a deletion an `input` event
 * (`deleteContentBackward`), and `codeOfKeyEvent` names the key when the event does not. The keyboard repeats a held
 * Backspace itself: each repetition is one of these events.
 *
 * The spaces stay in the field while text goes in: changing the value under a composition would end it. WraithTerm
 * copes, as it reads `event.data`. xterm.js compares the value in a timer, by when the field may be refilled already,
 * so it gets all text from here (`onText`).
 */

/** Also a tablet that asks for desktop sites, as large ones do by themselves: it calls itself Linux then. */
export function hasAndroidKeyboard(): boolean {
  if (typeof navigator === 'undefined') return false;
  if (/\bAndroid\b/i.test(navigator.userAgent)) return true;
  return (
    /Linux/.test(navigator.platform) &&
    navigator.maxTouchPoints > 0 &&
    Boolean(window.matchMedia?.('(pointer: coarse)').matches)
  );
}

export const ANDROID_IME_FILL = ' '.repeat(16);

const NAMED_KEYS = new Set([
  'Enter', 'Backspace', 'Tab', 'Escape', 'Delete', 'Insert', 'Home', 'End', 'PageUp', 'PageDown',
  'ArrowLeft', 'ArrowRight', 'ArrowUp', 'ArrowDown',
  'F1', 'F2', 'F3', 'F4', 'F5', 'F6', 'F7', 'F8', 'F9', 'F10', 'F11', 'F12',
]);

/**
 * The `KeyboardEvent.code` of a key whose event came without one, or null if the terminal copes without:
 * it has a code, it is text, it is a shortcut of the system, or it belongs to an input method (`Unidentified`,
 * `Process`, `Dead`).
 */
export function codeOfKeyEvent(
  e: Pick<KeyboardEvent, 'key' | 'code' | 'altKey' | 'metaKey' | 'isComposing'>,
): string | null {
  if (e.code || e.isComposing || e.metaKey) return null;
  if (NAMED_KEYS.has(e.key)) return e.key;
  // Text needs no code, except that Alt is dropped without one.
  if (e.altKey && /^[a-z]$/i.test(e.key)) return `Key${e.key.toUpperCase()}`;
  if (e.altKey && /^[0-9]$/.test(e.key)) return `Digit${e.key}`;
  return null;
}

export interface AndroidImeHost {
  onKey(key: 'Backspace' | 'Enter'): void;
  /** Several lines at once, from the clipboard of the keyboard. */
  onPaste(text: string): void;
  /** Only for a renderer that finds typed text by comparing the field's value: takes the text in its place. */
  onText?(text: string): void;
}

export interface AndroidImeController {
  dispose(): void;
}

/** Call after the terminal has added its own listeners to `ta`: the refill has to come after them. */
export function attachAndroidIme(
  ta: HTMLTextAreaElement,
  host: AndroidImeHost,
  enabled = hasAndroidKeyboard(),
): AndroidImeController {
  if (!enabled) return {dispose: () => {}};

  const abort = new AbortController();
  const {signal} = abort;
  let composing = false;
  let pressed = false;

  const fill = () => {
    if (signal.aborted || composing || document.activeElement !== ta) return;
    const end = ANDROID_IME_FILL.length;
    if (ta.value !== ANDROID_IME_FILL) ta.value = ANDROID_IME_FILL;
    if (ta.selectionStart !== end || ta.selectionEnd !== end) ta.setSelectionRange(end, end);
  };

  ta.addEventListener('focus', () => {
    composing = false;
    fill();
  }, {signal});
  ta.addEventListener('blur', () => {
    composing = false;
    ta.value = '';
  }, {signal});
  ta.addEventListener('compositionstart', () => {
    composing = true;
  }, {signal, capture: true});
  ta.addEventListener('compositionend', ({data}) => {
    composing = false;
    if (host.onText) {
      if (data) host.onText(data);
      fill();
    } else {
      window.setTimeout(fill, 0);
    }
  }, {signal});
  // xterm.js sends some text of a real keyboard on `keypress` (capitals, AltGr), and the `input` event comes after that.
  ta.addEventListener('keydown', () => {
    pressed = false;
  }, {signal, capture: true});
  ta.addEventListener('keypress', () => {
    pressed = true;
  }, {signal, capture: true});
  ta.addEventListener('beforeinput', e => {
    // Chrome would report each line on its own, and the breaks between them as nothing.
    if (e.isComposing || e.inputType !== 'insertText' || !e.data?.includes('\n') || e.data === '\n') return;
    e.preventDefault();
    host.onPaste(e.data);
  }, {signal});

  // On the parent, to come before every listener of the terminal on the field itself.
  (ta.parentElement ?? ta).addEventListener('input', e => {
    const {inputType, data, isComposing} = e as InputEvent;
    // Deleting the last letter of a composition comes with isComposing false, just before `compositionend`.
    if (e.target !== ta || composing || isComposing) return;
    if (/^delete.*Backward$/.test(inputType)) {
      host.onKey('Backspace');
    } else if (inputType === 'insertLineBreak' || inputType === 'insertParagraph') {
      host.onKey('Enter');
    } else if (host.onText && inputType === 'insertText' && data) {
      if (!pressed) host.onText(data);
      pressed = false;
    } else {
      return;
    }
    e.stopImmediatePropagation();
    fill();
  }, {signal, capture: true});
  // The terminal's own listener has read the text by now, and emptied the field.
  ta.addEventListener('input', fill, {signal});
  // xterm.js empties it on Enter as well, which is a key event only.
  ta.addEventListener('keyup', ({isComposing}) => {
    composing &&= isComposing; // Enter can end a composition without a `compositionend`
    fill();
  }, {signal});

  fill();
  return {
    dispose() {
      abort.abort();
      if (ta.value === ANDROID_IME_FILL) ta.value = '';
    },
  };
}
