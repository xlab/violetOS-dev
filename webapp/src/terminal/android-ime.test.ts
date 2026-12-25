import {afterEach, beforeEach, describe, expect, it, vi} from 'vitest';
import {ANDROID_IME_FILL, attachAndroidIme, codeOfKeyEvent, type AndroidImeController} from './android-ime';

const key = (key: string, init: KeyboardEventInit = {}) => new KeyboardEvent('keydown', {key, ...init});

describe('codeOfKeyEvent', () => {
  it('names the keys that come without a code', () => {
    for (const k of ['Enter', 'Backspace', 'Tab', 'Escape', 'ArrowUp', 'Home', 'PageDown', 'F1', 'F12']) {
      expect(codeOfKeyEvent(key(k))).toBe(k);
    }
    expect(codeOfKeyEvent(key('f', {altKey: true}))).toBe('KeyF');
    expect(codeOfKeyEvent(key('F', {altKey: true, shiftKey: true}))).toBe('KeyF');
    expect(codeOfKeyEvent(key('3', {altKey: true}))).toBe('Digit3');
  });

  it('leaves everything else to the terminal', () => {
    expect(codeOfKeyEvent(key('Enter', {code: 'Enter'}))).toBeNull();
    expect(codeOfKeyEvent(key('Enter', {code: 'NumpadEnter'}))).toBeNull();
    expect(codeOfKeyEvent(key('Enter', {isComposing: true}))).toBeNull();
    for (const k of ['Unidentified', 'Process', 'Dead', 'Shift', 'Control', 'a', '3', ' ', 'ä']) {
      expect(codeOfKeyEvent(key(k))).toBeNull();
    }
    expect(codeOfKeyEvent(key('c', {ctrlKey: true}))).toBeNull();
    expect(codeOfKeyEvent(key('ArrowLeft', {metaKey: true}))).toBeNull();
  });
});

describe('attachAndroidIme', () => {
  let ta: HTMLTextAreaElement;
  let ime: AndroidImeController | null = null;
  const onKey = vi.fn();
  const onPaste = vi.fn();

  /** What Chrome does for a text edit of the keyboard: nothing at all if there is nothing to delete. */
  const edit = (inputType: string, data: string | null = null, isComposing = false) => {
    if (inputType.startsWith('delete')) {
      if (!ta.value) return;
      ta.value = ta.value.slice(0, -1);
    } else {
      ta.value += data ?? '\n';
    }
    ta.dispatchEvent(new InputEvent('input', {inputType, data, isComposing, bubbles: true}));
  };

  /** WraithTerm's listeners: they read the event's data and empty the field. */
  const typed: string[] = [];
  const attachTerminal = () => {
    let composing = false;
    ta.addEventListener('compositionstart', () => (composing = true));
    ta.addEventListener('compositionend', e => {
      composing = false;
      if ((e as CompositionEvent).data) typed.push((e as CompositionEvent).data);
      ta.value = '';
    });
    ta.addEventListener('input', e => {
      if (composing) return;
      if ((e as InputEvent).data) typed.push((e as InputEvent).data!);
      ta.value = '';
    });
  };

  beforeEach(() => {
    const el = document.createElement('div');
    ta = document.createElement('textarea');
    el.append(ta);
    document.body.append(el);
    typed.length = 0;
    onKey.mockClear();
    onPaste.mockClear();
    attachTerminal();
  });

  afterEach(() => {
    ime?.dispose();
    ta.parentElement!.remove();
  });

  it('turns every deletion into one Backspace, also on an empty line and while the key is held', () => {
    ime = attachAndroidIme(ta, {onKey, onPaste}, true);
    ta.focus();
    for (let i = 0; i < 40; i += 1) edit('deleteContentBackward');
    expect(onKey.mock.calls).toEqual(Array(40).fill(['Backspace']));
    expect(ta.value).toBe(ANDROID_IME_FILL);
    expect(ta.selectionStart).toBe(ANDROID_IME_FILL.length);
    expect(typed).toEqual([]);
  });

  it('leaves typed text to the terminal and is ready for a deletion right after it', () => {
    ime = attachAndroidIme(ta, {onKey, onPaste}, true);
    ta.focus();
    edit('insertText', 'l');
    edit('insertText', 's');
    edit('deleteContentBackward');
    expect(typed).toEqual(['l', 's']);
    expect(onKey.mock.calls).toEqual([['Backspace']]);
  });

  it('takes a line break that comes as text for Enter', () => {
    ime = attachAndroidIme(ta, {onKey, onPaste}, true);
    ta.focus();
    edit('insertLineBreak');
    expect(onKey.mock.calls).toEqual([['Enter']]);
    expect(typed).toEqual([]);
    expect(ta.value).toBe(ANDROID_IME_FILL);
  });

  it('does not touch the field during a composition', () => {
    vi.useFakeTimers();
    try {
      ime = attachAndroidIme(ta, {onKey, onPaste}, true);
      ta.focus();
      ta.dispatchEvent(new CompositionEvent('compositionstart'));
      edit('insertCompositionText', 'に', true);
      expect(ta.value).toBe(`${ANDROID_IME_FILL}に`);
      edit('deleteContentBackward', null, true);
      expect(onKey).not.toHaveBeenCalled();
      edit('insertCompositionText', '日', true);
      ta.dispatchEvent(new CompositionEvent('compositionend', {data: '日'}));
      expect(typed).toEqual(['日']);
      vi.runAllTimers();
      expect(ta.value).toBe(ANDROID_IME_FILL);
      edit('deleteContentBackward');
      expect(onKey.mock.calls).toEqual([['Backspace']]);
    } finally {
      vi.useRealTimers();
    }
  });

  it('passes text on in place of a terminal that compares values', () => {
    const onText = vi.fn();
    ime = attachAndroidIme(ta, {onKey, onPaste, onText}, true);
    ta.focus();
    edit('insertText', 'l');
    expect(onText.mock.calls).toEqual([['l']]);
    expect(typed).toEqual([]);
    expect(ta.value).toBe(ANDROID_IME_FILL);
  });

  it('sends nothing for a composition that is deleted again', () => {
    ime = attachAndroidIme(ta, {onKey, onPaste, onText: text => typed.push(text)}, true);
    ta.focus();
    ta.dispatchEvent(new CompositionEvent('compositionstart'));
    edit('insertCompositionText', 'a', true);
    edit('deleteContentBackward');
    ta.dispatchEvent(new CompositionEvent('compositionend', {data: ''}));
    expect(onKey).not.toHaveBeenCalled();
    expect(typed).toEqual([]);
    expect(ta.value).toBe(ANDROID_IME_FILL);
  });

  it('passes a composed word on at once: the key ends before a timer runs, and more text may follow', () => {
    const onText = vi.fn();
    ime = attachAndroidIme(ta, {onKey, onPaste, onText}, true);
    ta.focus();
    ta.dispatchEvent(new CompositionEvent('compositionstart'));
    edit('insertCompositionText', 'ls', true);
    ta.dispatchEvent(new CompositionEvent('compositionend', {data: 'ls'}));
    edit('insertCompositionText', 'ls'); // Firefox: once more, after the end
    ta.dispatchEvent(new KeyboardEvent('keyup', {key: 'Unidentified'}));
    edit('insertText', ' ');
    expect(onText.mock.calls).toEqual([['ls'], [' ']]);
    expect(ta.value).toBe(ANDROID_IME_FILL);
  });

  it('goes on after a composition that Enter ended without an event', () => {
    const onText = vi.fn();
    ime = attachAndroidIme(ta, {onKey, onPaste, onText}, true);
    ta.focus();
    ta.dispatchEvent(new CompositionEvent('compositionstart'));
    edit('insertCompositionText', 'ls', true);
    ta.value = ''; // the terminal, on Enter
    ta.dispatchEvent(new KeyboardEvent('keyup', {key: 'Enter'}));
    edit('insertText', '1');
    edit('deleteContentBackward');
    expect(onText.mock.calls).toEqual([['1']]);
    expect(onKey.mock.calls).toEqual([['Backspace']]);
  });

  it('pastes several lines in one piece', () => {
    ime = attachAndroidIme(ta, {onKey, onPaste}, true);
    ta.focus();
    const before = (data: string) => ta.dispatchEvent(
      new InputEvent('beforeinput', {inputType: 'insertText', data, bubbles: true, cancelable: true}),
    );
    expect(before('cd /tmp\nls\n')).toBe(false);
    expect(onPaste.mock.calls).toEqual([['cd /tmp\nls\n']]);
    expect(before('ls')).toBe(true);
    expect(before('\n')).toBe(true);
    expect(onPaste).toHaveBeenCalledTimes(1);
  });

  it('does not repeat text that the terminal took from a key event', () => {
    const onText = vi.fn();
    ime = attachAndroidIme(ta, {onKey, onPaste, onText}, true);
    ta.focus();
    ta.dispatchEvent(new KeyboardEvent('keydown', {key: 'A', shiftKey: true}));
    ta.dispatchEvent(new KeyboardEvent('keypress', {key: 'A', shiftKey: true}));
    edit('insertText', 'A');
    expect(onText).not.toHaveBeenCalled();
    expect(typed).toEqual([]);
    edit('insertText', 'b'); // by voice: no key at all
    ta.dispatchEvent(new KeyboardEvent('keydown', {key: 'Unidentified'}));
    edit('insertText', 'c');
    expect(onText.mock.calls).toEqual([['b'], ['c']]);
  });

  it('is ready again after a key for which the terminal empties the field', () => {
    ime = attachAndroidIme(ta, {onKey, onPaste}, true);
    ta.focus();
    ta.value = '';
    ta.dispatchEvent(new KeyboardEvent('keyup', {key: 'Enter'}));
    edit('deleteContentBackward');
    expect(onKey.mock.calls).toEqual([['Backspace']]);
  });

  it('empties the field on blur and when it ends, and does nothing where it is off', () => {
    ime = attachAndroidIme(ta, {onKey, onPaste}, true);
    ta.focus();
    expect(ta.value).toBe(ANDROID_IME_FILL);
    ta.blur();
    expect(ta.value).toBe('');
    ta.focus();
    ime.dispose();
    expect(ta.value).toBe('');
    edit('insertText', 'x');
    expect(ta.value).toBe('');

    ta.blur();
    ime = attachAndroidIme(ta, {onKey, onPaste}, false);
    ta.focus();
    expect(ta.value).toBe('');
  });
});
