import type {Grid} from './pane-session';
import type {TermTheme} from './themes';

/** Keys of the touch bar, named as KeyboardEvent.code names them. */
export type BarKey =
  | 'Escape'
  | 'Tab'
  | 'Enter'
  | 'Backspace'
  | 'Delete'
  | 'ArrowLeft'
  | 'ArrowRight'
  | 'ArrowUp'
  | 'ArrowDown'
  | 'Home'
  | 'End'
  | 'PageUp'
  | 'PageDown';

export interface Modifiers {
  ctrl: boolean;
  alt: boolean;
  shift: boolean;
}

export interface Cell {
  x: number;
  y: number;
}

/** Where the cells are, in client pixels. */
export interface Geometry extends Grid {
  left: number;
  top: number;
  cellWidth: number;
  cellHeight: number;
}

export interface Look {
  theme: TermTheme;
  fontSize: number;
}

export interface FindResult {
  total: number;
  /** 0 is the newest match; -1 when there is none. */
  index: number;
}

export interface RendererEvents {
  /** What the terminal sends: keys, paste, mouse, answers to queries. */
  onData(text: string): void;
  onResize(grid: Grid): void;
  onFocus(focused: boolean): void;
  onTitle(title: string): void;
  /** False keeps the key from the terminal. */
  onKey(event: KeyboardEvent): boolean;
  /** It will not draw again. */
  onBroken(error: Error): void;
}

/** A terminal emulator with its screen, in either of two makes. It fits itself to its parent. */
export interface Renderer {
  readonly grid: Grid;
  readonly input: HTMLElement;
  /** Resolves once the bytes are taken in. */
  write(data: string | Uint8Array): Promise<void>;
  /** Off: goes on taking in output, and draws nothing. */
  setPainting(on: boolean): void;
  setLook(look: Look): void;
  pressKey(key: BarKey, modifiers: Modifiers): void;
  paste(text: string): void;
  /** As the wheel does: the history, or the program that asked for the wheel. */
  scroll(rows: number, x: number, y: number): void;
  scrollToEnd(): void;
  geometry(): Geometry | null;
  /** The rows on the screen now. */
  lines(): Promise<string[]>;
  /** At least their text, and rows that the terminal made of one line are one line again. Null: it cannot say now. */
  unwrapped(): Promise<string | null>;
  selection(): Promise<string>;
  selectAll(): void;
  /** Whole words from one cell to another. Not on the fallback. */
  selectWords?(from: Cell, to: Cell): void;
  clearSelection(): void;
  /** The address that a program hid behind a cell (OSC 8), or ''. */
  hyperlink(cell: Cell): Promise<string>;
  /** Not on the fallback. An empty text ends the search. */
  find?(text: string, older: boolean): Promise<FindResult>;
  dispose(): void;
}

export const SCROLLBACK = 10_000;
