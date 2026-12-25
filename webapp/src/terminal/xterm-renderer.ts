import 'wraithterm/css/xterm.css';
import {Terminal, type ITheme} from 'wraithterm/xterm';
import {attachAndroidIme, hasAndroidKeyboard} from './android-ime';
import {SCROLLBACK, type BarKey, type Look, type Modifiers, type Renderer, type RendererEvents} from './renderer';
import type {TermTheme} from './themes';

const FONT = '"JetBrains Mono Variable"';

function xtermTheme({background, foreground, cursor, palette}: TermTheme): ITheme {
  const [black, red, green, yellow, blue, magenta, cyan, white, ...bright] = palette;
  return {
    background,
    foreground,
    cursor,
    cursorAccent: background,
    selectionBackground: '#595ab7',
    selectionForeground: background,
    black,
    red,
    green,
    yellow,
    blue,
    magenta,
    cyan,
    white,
    brightBlack: bright[0],
    brightRed: bright[1],
    brightGreen: bright[2],
    brightYellow: bright[3],
    brightBlue: bright[4],
    brightMagenta: bright[5],
    brightCyan: bright[6],
    brightWhite: bright[7],
  };
}

/** What xterm sends for a key; it has no call for it. */
export function encodeKey(key: BarKey, {ctrl, alt, shift}: Modifiers, applicationCursor: boolean): string {
  const modifier = 1 + Number(shift) + 2 * Number(alt) + 4 * Number(ctrl);
  const letter = (final: string) =>
    modifier > 1 ? `\x1b[1;${modifier}${final}` : `\x1b${applicationCursor ? 'O' : '['}${final}`;
  const tilde = (number: number) => (modifier > 1 ? `\x1b[${number};${modifier}~` : `\x1b[${number}~`);
  const meta = alt ? '\x1b' : '';
  switch (key) {
    case 'Escape':
      return `${meta}\x1b`;
    case 'Enter':
      return `${meta}\r`;
    case 'Backspace':
      return `${meta}${ctrl ? '\b' : '\x7f'}`;
    case 'Tab':
      return shift ? '\x1b[Z' : `${meta}\t`;
    case 'ArrowUp':
      return letter('A');
    case 'ArrowDown':
      return letter('B');
    case 'ArrowRight':
      return letter('C');
    case 'ArrowLeft':
      return letter('D');
    case 'Home':
      return letter('H');
    case 'End':
      return letter('F');
    case 'Delete':
      return tilde(3);
    case 'PageUp':
      return tilde(5);
    case 'PageDown':
      return tilde(6);
  }
}

/** xterm.js: the page's own elements instead of WebGPU. */
export async function mountXterm(host: HTMLElement, look: Look, events: RendererEvents): Promise<Renderer> {
  // Cells are measured once, so the font has to be there.
  await document.fonts.load(`${look.fontSize}px ${FONT}`).catch(() => []);
  const box = document.createElement('div');
  box.className = 'term-xterm';
  host.append(box);
  const term = new Terminal({
    fontFamily: `${FONT}, ui-monospace, Menlo, monospace`,
    fontSize: look.fontSize,
    scrollback: SCROLLBACK,
    theme: xtermTheme(look.theme),
    cursorBlink: true,
    // It does on a Mac, and the word stays selected behind the menu.
    rightClickSelectsWord: false,
    // LinkLayer opens them, for both renderers.
    linkHandler: {activate() {}},
  });
  term.open(box);

  const geometry = () => {
    const rect = box.querySelector('.xterm-screen')?.getBoundingClientRect();
    if (!rect?.width || !rect.height) return null;
    const {cols, rows} = term;
    return {left: rect.left, top: rect.top, cols, rows, cellWidth: rect.width / cols, cellHeight: rect.height / rows};
  };
  let fitted = false;
  const fit = () => {
    const cells = geometry();
    if (!cells || !box.clientWidth || !box.clientHeight) return;
    fitted = true;
    const cols = Math.max(2, Math.floor(box.clientWidth / cells.cellWidth));
    const rows = Math.max(1, Math.floor(box.clientHeight / cells.cellHeight));
    if (cols !== term.cols || rows !== term.rows) term.resize(cols, rows);
  };
  fit();
  const observer = new ResizeObserver(fit);
  observer.observe(host);

  const input = term.textarea!;
  input.addEventListener('focus', () => events.onFocus(true));
  input.addEventListener('blur', () => events.onFocus(false));
  const android = hasAndroidKeyboard();
  term.attachCustomKeyEventHandler(event => {
    // xterm would compare the field's value before and after this key; the text comes through `ime` instead.
    if (android && event.type === 'keydown' && event.keyCode === 229) return false;
    return events.onKey(event);
  });
  const pressKey = (key: BarKey, modifiers: Modifiers) =>
    term.input(encodeKey(key, modifiers, term.modes.applicationCursorKeysMode));
  const ime = attachAndroidIme(input, {
    onKey: key => pressKey(key, {ctrl: false, alt: false, shift: false}),
    onPaste: text => term.paste(text),
    onText: text => term.input(text),
  });
  term.onData(text => events.onData(text));
  term.onResize(grid => events.onResize(grid));
  term.onTitleChange(title => events.onTitle(title));
  term.onRender(() => {
    // Opened while hidden: it knows the size of a cell only now.
    if (!fitted) fit();
  });
  /** On the screen now. */
  const rows = () => {
    const {active} = term.buffer;
    return Array.from({length: term.rows}, (_, row) => active.getLine(active.viewportY + row));
  };

  return {
    input,
    geometry,
    get grid() {
      return {cols: term.cols, rows: term.rows};
    },
    write: data => new Promise(resolve => term.write(data, resolve)),
    setPainting() {
      // xterm stops by itself while its element is not shown.
    },
    setLook({theme, fontSize}) {
      term.options.theme = xtermTheme(theme);
      if (term.options.fontSize === fontSize) return;
      term.options.fontSize = fontSize;
      requestAnimationFrame(fit);
    },
    pressKey,
    paste: text => term.paste(text),
    scroll: rows => term.scrollLines(rows),
    scrollToEnd: () => term.scrollToBottom(),
    lines: async () => rows().map(line => line?.translateToString(true) ?? ''),
    unwrapped: async () => rows().map(line => (line?.isWrapped ? '' : '\n') + (line?.translateToString(true) ?? '')).join(''),
    selection: async () => term.getSelection(),
    selectAll: () => term.selectAll(),
    clearSelection: () => term.clearSelection(),
    async hyperlink({x, y}) {
      // Not public: a cell has the number of its link, and a service of xterm the addresses.
      const cell = term.buffer.active.getLine(term.buffer.active.viewportY + y)?.getCell(x);
      const id = (cell as {extended?: {urlId: number}} | undefined)?.extended?.urlId ?? 0;
      const {_core} = term as unknown as {_core: {_oscLinkService: {getLinkData(id: number): {uri: string} | undefined}}};
      return _core._oscLinkService.getLinkData(id)?.uri ?? '';
    },
    dispose() {
      ime.dispose();
      observer.disconnect();
      term.dispose();
      box.remove();
    },
  };
}
