import {Wraith, type WraithPool, type WraithTheme} from 'wraithterm';
import {attachAndroidIme, codeOfKeyEvent} from './android-ime';
import {SCROLLBACK, type Look, type Renderer, type RendererEvents} from './renderer';
import type {TermTheme} from './themes';

const CLICK_SLOP = 4;

let pool: WraithPool | undefined;

function wraithTheme({foreground, background, cursor, palette}: TermTheme): WraithTheme {
  return {foreground, background, cursor, palette: [...palette]};
}

/** WebGPU, in a worker. Its default font is JetBrains Mono. Rejects where the browser has no WebGPU. */
export async function mountWraith(
  host: HTMLElement,
  look: Look,
  painting: boolean,
  events: RendererEvents,
): Promise<Renderer> {
  pool ??= Wraith.pool({workers: 2});
  const term = await Wraith.mount(host, {
    fontSize: look.fontSize,
    lineHeight: 1.25,
    scrollback: SCROLLBACK,
    theme: wraithTheme(look.theme),
    paused: !painting,
    commandBlocks: false,
    accessibility: {inputLabel: 'Terminal input'},
    pool,
  });
  // The mount asks for its real size last; the answer to a later question comes after it.
  await term.readText();

  let current = look;
  const attempt = (work: () => unknown) => {
    try {
      Promise.resolve(work()).catch(error => console.warn('terminal:', error));
    } catch (error) {
      console.warn('terminal:', error);
    }
  };

  term.input.setAttribute('autocorrect', 'off');
  term.input.addEventListener('focus', () => events.onFocus(true));
  term.input.addEventListener('blur', () => events.onFocus(false));
  // Wraith selects the cell under every press; a plain click does not mean that.
  let pressed = {x: 0, y: 0};
  term.canvas.addEventListener('pointerdown', ({clientX: x, clientY: y}) => (pressed = {x, y}));
  term.canvas.addEventListener('click', ({detail, clientX, clientY}) => {
    if (detail === 1 && Math.hypot(clientX - pressed.x, clientY - pressed.y) < CLICK_SLOP) attempt(() => term.clearSelection());
  });
  term.attachCustomKeyEventHandler(event => {
    if (!events.onKey(event)) return false;
    const code = event.type === 'keydown' && codeOfKeyEvent(event);
    if (!code) return true;
    event.preventDefault();
    const {ctrlKey: ctrl, altKey: alt, shiftKey: shift, key} = event;
    attempt(() => term.pressKey(code, {ctrl, alt, shift, text: key.length === 1 ? key : ''}));
    return false;
  });
  const ime = attachAndroidIme(term.input, {
    onKey: key => attempt(() => term.pressKey(key)),
    onPaste: text => attempt(() => term.paste(text)),
  });
  term.onData(text => events.onData(text));
  term.onResize(grid => events.onResize(grid));
  term.onTitleChange(title => events.onTitle(title));
  term.onError(error => {
    try {
      term.scroll(0); // throws only when the terminal is dead
      console.warn('terminal:', error);
    } catch {
      events.onBroken(error);
    }
  });

  return {
    input: term.input,
    get grid() {
      return {cols: term.cols, rows: term.rows};
    },
    write: data => term.write(data),
    setPainting: on => attempt(() => (on ? term.resume() : term.pause())),
    setLook(next) {
      if (next.theme !== current.theme) attempt(() => term.setTheme(wraithTheme(next.theme)));
      if (next.fontSize !== current.fontSize) attempt(() => term.setFontSize(next.fontSize));
      current = next;
    },
    pressKey: (key, modifiers) => attempt(() => term.pressKey(key, modifiers)),
    paste: text => attempt(() => term.paste(text)),
    scroll(rows, x, y) {
      const wheel = {deltaY: rows, deltaMode: WheelEvent.DOM_DELTA_LINE, clientX: x, clientY: y};
      term.canvas.dispatchEvent(new WheelEvent('wheel', {...wheel, bubbles: true, cancelable: true}));
    },
    scrollToEnd: () => attempt(() => term.scroll(1_000_000)),
    geometry() {
      const {left, top, width, height} = term.canvas.getBoundingClientRect();
      if (!width || !height) return null;
      const {cols, rows} = term;
      return {left, top, cols, rows, cellWidth: width / cols, cellHeight: height / rows};
    },
    lines: async () => (await term.readText()).split('\n').map(line => line.replace(/\r$/, '')),
    async unwrapped() {
      // Only its text of everything tells, and to read that ends a selection.
      return (await term.getText(true)) ? null : term.readText({scope: 'all'});
    },
    selection: () => term.getText(true).catch(() => ''),
    selectAll: () => attempt(() => term.selectAll()),
    selectWords: (from, to) => attempt(() => term.selectWords(from, to)),
    clearSelection: () => attempt(() => term.clearSelection()),
    async hyperlink({x, y}) {
      // Not public: Wraith asks its worker this for its own Ctrl+click.
      const {request} = term as unknown as {request?(command: {type: 'link'; x: number; y: number}): Promise<string>};
      return (await request?.call(term, {type: 'link', x, y})) ?? '';
    },
    async find(text, older) {
      if (!text) {
        await term.clearSearch();
        return {total: 0, index: -1};
      }
      return older ? term.findNext(text) : term.findPrevious(text);
    },
    dispose() {
      ime.dispose();
      void term.dispose();
    },
  };
}
