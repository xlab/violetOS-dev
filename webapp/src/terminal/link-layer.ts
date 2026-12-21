import {findLinks, linkAt, openLink, safeUrl, type Link} from './links';
import type {Cell, Geometry, Renderer} from './renderer';
import {IS_MAC, opensLinks} from './shortcuts';

const FRESH_MS = 250;

function cellAt({left, top, cols, rows, cellWidth, cellHeight}: Geometry, x: number, y: number): Cell | null {
  const cell = {x: Math.floor((x - left) / cellWidth), y: Math.floor((y - top) / cellHeight)};
  return cell.x >= 0 && cell.x < cols && cell.y >= 0 && cell.y < rows ? cell : null;
}

/** Links on a terminal's screen: shown and opened with Cmd or Ctrl held, opened by a tap on touch screens. */
export class LinkLayer {
  readonly el = document.createElement('div');
  private readonly tip = document.createElement('div');
  private readonly off = new AbortController();
  private links: Link[] = [];
  private readAt = -Infinity;
  private pointer: {x: number; y: number} | null = null;
  private armed = false;
  private hovers = false;
  private timer: ReturnType<typeof setTimeout> | undefined;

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
    // Not a selection, and not a click for the program in the terminal.
    surface.addEventListener('pointerdown', event => {
      if (event.button !== 0 || !opensLinks(event) || !this.hovers) return;
      event.preventDefault();
      event.stopImmediatePropagation();
    }, {signal, capture: true});
    surface.addEventListener('click', event => {
      if (event.button !== 0 || !opensLinks(event)) return;
      event.preventDefault();
      event.stopImmediatePropagation();
      void this.find(event.clientX, event.clientY).then(found => {
        if (found) openLink(found.url);
      });
    }, {signal, capture: true});
    const onKey = (event: KeyboardEvent) => {
      if (this.pointer) this.arm(opensLinks(event));
    };
    window.addEventListener('keydown', onKey, {signal});
    window.addEventListener('keyup', onKey, {signal});
    window.addEventListener('blur', () => this.arm(false), {signal});
  }

  /** Opens the link under a finger. At once, or a browser takes the new tab for an unwanted one. */
  tap(x: number, y: number): boolean {
    const geometry = this.renderer()?.geometry();
    const cell = geometry && cellAt(geometry, x, y);
    const link = cell && linkAt(this.links, cell.x, cell.y);
    return link ? openLink(link.url) : false;
  }

  /** Keeps the links ready for tap(). Call when the screen changed. */
  screenChanged(): void {
    this.timer ??= setTimeout(() => {
      this.timer = undefined;
      void this.read();
    }, FRESH_MS);
  }

  dispose(): void {
    clearTimeout(this.timer);
    this.off.abort();
    this.el.remove();
  }

  private arm(on: boolean): void {
    if (!on && !this.armed) return;
    this.armed = on;
    if (on) void this.hover();
    else this.clear();
  }

  private clear(): void {
    this.hovers = false;
    this.surface.classList.remove('is-over-link');
    this.el.replaceChildren();
  }

  private async read(): Promise<void> {
    const renderer = this.renderer();
    if (!renderer) return;
    this.readAt = performance.now();
    const lines = await renderer.lines().catch((): string[] => []);
    this.links = findLinks(lines, renderer.grid.cols);
  }

  private async find(x: number, y: number): Promise<Link | null> {
    const renderer = this.renderer();
    const geometry = renderer?.geometry();
    const cell = geometry && cellAt(geometry, x, y);
    if (!renderer || !cell) return null;
    if (performance.now() - this.readAt > FRESH_MS) await this.read();
    const written = linkAt(this.links, cell.x, cell.y);
    if (written) return written;
    const url = safeUrl((await renderer.hyperlink?.(cell).catch(() => '')) ?? '');
    return url ? {url, spans: [{row: cell.y, from: cell.x, to: cell.x}]} : null;
  }

  private async hover(): Promise<void> {
    if (!this.pointer) return;
    const {x, y} = this.pointer;
    const link = await this.find(x, y);
    // The pointer went on, or the key was let go, while the screen was read.
    if (!this.armed || this.pointer?.x !== x || this.pointer.y !== y) return;
    const geometry = this.renderer()?.geometry();
    if (!link || !geometry) return this.clear();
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
    this.hovers = true;
    this.surface.classList.add('is-over-link');
  }
}
