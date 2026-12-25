import {findLinks, labelSpans, linkAt, mayEndSooner, openLink, safeUrl, type Link} from './links';
import type {Cell, Renderer} from './renderer';
import {IS_MAC, opensLinks} from './shortcuts';

/** How long a finger that was lifted waits for a busy terminal to say what is under it. */
const LATE_MS = 300;

/** Links on a terminal's screen: shown and opened with Cmd or Ctrl held, opened by a tap on touch screens. */
export class LinkLayer {
  readonly el = document.createElement('div');
  private readonly tip = document.createElement('div');
  private readonly off = new AbortController();
  private pointer: {x: number; y: number} | null = null;
  /** The cell under the pointer while the key is held. */
  private at: Cell | null = null;
  /** The link shown. */
  private hovered: Link | null = null;
  /** The terminal is asked what is at `at`, and has to be asked again. */
  private looking = false;
  private stale = false;
  /** What the last finger landed on; no `url` until the terminal answers. */
  private pressed: {url?: string | null} = {};
  private late?: ReturnType<typeof setTimeout>;

  constructor(
    private readonly surface: HTMLElement,
    private readonly renderer: () => Renderer | null,
  ) {
    this.el.className = 'term-links';
    this.tip.className = 'term-link-tip';
    const {signal} = this.off;
    surface.addEventListener('pointermove', event => {
      if (event.pointerType === 'touch') return;
      this.pointer = {x: event.clientX, y: event.clientY};
      this.arm(opensLinks(event));
    }, {signal});
    surface.addEventListener('pointerleave', () => {
      this.pointer = null;
      this.arm(false);
    }, {signal});
    surface.addEventListener('wheel', event => {
      this.arm(false);
      this.arm(opensLinks(event));
    }, {signal, passive: true});
    // Not a selection, and not a click for the program in the terminal.
    let ours = false;
    surface.addEventListener('pointerdown', event => {
      ours = event.button === 0 && opensLinks(event) && this.hovered !== null;
      if (!ours) return;
      event.preventDefault();
      event.stopImmediatePropagation();
    }, {signal, capture: true});
    surface.addEventListener('pointerup', event => {
      if (ours) event.stopImmediatePropagation();
    }, {signal, capture: true});
    surface.addEventListener('click', event => {
      if (event.button !== 0 || !(event.ctrlKey || event.metaKey)) return;
      // Wraith would open a label itself, and with either key.
      event.preventDefault();
      event.stopImmediatePropagation();
      if (!opensLinks(event)) return;
      if (this.hovered) return openLink(this.hovered.url);
      void this.find(this.cellAt(event.clientX, event.clientY)).then(link => {
        if (link) openLink(link.url);
      });
    }, {signal, capture: true});
    const onKey = (event: KeyboardEvent) => {
      if (this.pointer) this.arm(opensLinks(event));
    };
    window.addEventListener('keydown', onKey, {signal});
    window.addEventListener('keyup', onKey, {signal});
    window.addEventListener('blur', () => this.arm(false), {signal});
    // A tap that still waits has lost to the next one, wherever that is.
    window.addEventListener('pointerdown', () => clearTimeout(this.late), {signal, capture: true});
  }

  /** A finger landed: asks what is under it now, so that tap() knows. */
  press(x: number, y: number): void {
    const pressed: typeof this.pressed = {};
    this.pressed = pressed;
    void this.find(this.cellAt(x, y)).then(link => {
      pressed.url = link?.url ?? null;
    });
  }

  /**
   * The finger was lifted: opens the link it landed on, or does `otherwise`. At once, or browsers take the tab for an
   * unwanted one and keep the keyboard down. A late answer waits for a timer: Safari counts that as part of the touch,
   * and the message of a worker not.
   */
  tap(otherwise: () => void): void {
    const {pressed} = this;
    const act = () => (pressed.url ? openLink(pressed.url) : otherwise());
    if (pressed.url === undefined) this.late = setTimeout(act, LATE_MS);
    else act();
  }

  /** The screen changed: another link may be under the pointer now. */
  changed(): void {
    if (this.at) void this.look();
  }

  dispose(): void {
    this.off.abort();
    clearTimeout(this.late);
    this.at = null;
    this.el.remove();
  }

  private arm(on: boolean): void {
    const cell = on && this.pointer ? this.cellAt(this.pointer.x, this.pointer.y) : null;
    if (cell?.x === this.at?.x && cell?.y === this.at?.y) return;
    this.at = cell;
    if (cell && this.hovered && linkAt([this.hovered], cell.x, cell.y)) return;
    this.hide();
    void this.look();
  }

  private hide(): void {
    this.hovered = null;
    this.surface.classList.remove('is-over-link');
    this.el.replaceChildren();
  }

  private cellAt(x: number, y: number): Cell | null {
    const geometry = this.renderer()?.geometry();
    if (!geometry) return null;
    const {left, top, cols, rows, cellWidth, cellHeight} = geometry;
    const cell = {x: Math.floor((x - left) / cellWidth), y: Math.floor((y - top) / cellHeight)};
    return cell.x >= 0 && cell.x < cols && cell.y >= 0 && cell.y < rows ? cell : null;
  }

  /** The link at a cell. `spans` asks the terminal for the rest of a label, while `wanted` says that somebody waits for it. */
  private async find(cell: Cell | null): Promise<{url: string; spans: (wanted: () => boolean) => Promise<Link['spans']>} | null> {
    const renderer = this.renderer();
    if (!renderer || !cell) return null;
    // A terminal that breaks or closes meanwhile has no links.
    const addressAt = (at: Cell) => renderer.hyperlink(at).catch(() => '');
    const [hidden, lines] = await Promise.all([addressAt(cell), renderer.lines().catch((): string[] => [])]);
    const url = safeUrl(hidden);
    const {grid} = renderer;
    if (url) return {url, spans: wanted => labelSpans(addressAt, grid, cell, hidden, wanted)};
    let written = linkAt(findLinks(lines, grid.cols), cell.x, cell.y);
    if (written && mayEndSooner(written, lines)) {
      const unwrapped = await renderer.unwrapped().catch(() => null);
      written = linkAt(findLinks(lines, grid.cols, unwrapped), cell.x, cell.y);
    }
    if (!written) return null;
    const {spans} = written;
    return {url: written.url, spans: async () => spans};
  }

  /** Asks the terminal what is under the pointer, one time after the other, until that does not change meanwhile. */
  private async look(): Promise<void> {
    this.stale = true;
    if (this.looking) return;
    this.looking = true;
    while (this.at && this.stale) {
      this.stale = false;
      const cell = this.at;
      const here = () => this.at === cell;
      const link = await this.find(cell);
      const spans = await link?.spans(here);
      if (!here()) this.stale = true;
      else if (link && spans?.length) this.show({url: link.url, spans});
      else this.hide();
    }
    this.looking = false;
  }

  private show(link: Link): void {
    const geometry = this.renderer()?.geometry();
    if (!geometry) return;
    const box = this.surface.getBoundingClientRect();
    const place = (col: number, row: number) => ({
      left: geometry.left - box.left + col * geometry.cellWidth,
      top: geometry.top - box.top + row * geometry.cellHeight,
    });
    const lines = link.spans.map(({row, from, to}) => {
      const line = document.createElement('div');
      const {left, top} = place(from, row + 1);
      line.className = 'term-link-line';
      line.style.cssText = `left:${left}px;top:${top - 2}px;width:${(to - from + 1) * geometry.cellWidth}px`;
      return line;
    });
    this.tip.textContent = `${link.url}  ${IS_MAC ? '⌘' : 'Ctrl+'}click`;
    this.el.replaceChildren(...lines, this.tip);
    const {left, top} = place(link.spans[0].from, link.spans[0].row);
    const above = top - this.tip.offsetHeight - 6;
    const right = box.width - this.tip.offsetWidth - 8;
    this.tip.style.left = `${Math.max(8, Math.min(left, right))}px`;
    this.tip.style.top = `${above >= 0 ? above : top + geometry.cellHeight + 6}px`;
    this.hovered = link;
    this.surface.classList.add('is-over-link');
  }
}
