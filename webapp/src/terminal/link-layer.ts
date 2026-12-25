import {findLinks, labelSpans, linkAt, openLink, safeUrl, type Link} from './links';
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
  /** The cell the terminal was last asked about, while the key is held over it. */
  private asked: Cell | null = null;
  /** The link shown. */
  private hovered: Link | null = null;
  /** What the last finger landed on; no `url` until the terminal answers. */
  private pressed: {url?: string | null} = {};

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
    if (pressed.url === undefined) setTimeout(act, LATE_MS);
    else act();
  }

  dispose(): void {
    this.off.abort();
    this.el.remove();
  }

  private arm(on: boolean): void {
    if (on) void this.hover();
    else if (this.asked) this.clear();
  }

  private clear(): void {
    this.asked = null;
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

  /** The link at a cell. `spans` asks the terminal for the rest of a label. */
  private async find(cell: Cell | null): Promise<{url: string; spans: () => Promise<Link['spans']>} | null> {
    const renderer = this.renderer();
    if (!renderer || !cell) return null;
    // A terminal that breaks or closes meanwhile has no links.
    const addressAt = (at: Cell) => renderer.hyperlink(at).catch(() => '');
    const [hidden, lines] = await Promise.all([addressAt(cell), renderer.lines().catch((): string[] => [])]);
    const url = safeUrl(hidden);
    if (url) return {url, spans: () => labelSpans(addressAt, renderer.grid, cell, hidden)};
    const written = linkAt(findLinks(lines, renderer.grid.cols), cell.x, cell.y);
    return written ? {url: written.url, spans: async () => written.spans} : null;
  }

  private async hover(): Promise<void> {
    const cell = this.pointer && this.cellAt(this.pointer.x, this.pointer.y);
    if (cell && cell.x === this.asked?.x && cell.y === this.asked.y) return;
    if (cell && this.hovered && linkAt([this.hovered], cell.x, cell.y)) return;
    this.clear();
    this.asked = cell;
    const link = await this.find(cell);
    const spans = await link?.spans();
    // The pointer went on, or the key was let go, while the terminal was asked.
    if (link && spans?.length && this.asked === cell) this.show({url: link.url, spans});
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
