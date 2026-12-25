import {LinkLayer} from './link-layer';
import type {Grid} from './pane-session';
import type {BarKey, FindResult, Look, Modifiers, Renderer, RendererEvents} from './renderer';
import {IS_MAC, paneAction, type PaneAction} from './shortcuts';
import {unfocused} from './themes';
import {bindGestures} from './touch-gestures';
import type {TouchModifiers} from './touch-modifiers';

export interface TerminalHost {
  /** Bytes for the shell, as text. */
  onInput(text: string): void;
  /** Also once at the start, when the terminal can draw. */
  onResize(grid: Grid): void;
  onFocus(focused: boolean): void;
  onTitle(title: string): void;
  onAction(action: PaneAction): void;
  onMenu(x: number, y: number): void;
}

export const COARSE_POINTER = typeof matchMedia === 'function' && matchMedia('(pointer: coarse)').matches;

/** After a key of the touch bar the terminal answers with the finished bytes; nothing is added to those. */
const BAR_KEY_MS = 120;

function hasWebGpu(): boolean {
  return 'gpu' in navigator && 'transferControlToOffscreen' in HTMLCanvasElement.prototype;
}

/** One terminal on the page: a renderer with links, touch and the panes' keys. Usable before it can draw. */
export class TerminalView {
  readonly el = document.createElement('div');
  private renderer: Renderer | null = null;
  private ready: Promise<void>;
  private disposed = false;
  private visible: boolean;
  private written: {data: string | Uint8Array; read: () => void}[] = [];
  private writing = false;
  private finishedUntil = 0;
  private selected = false;
  /** Set while focus() waits for the renderer: what had the focus then. */
  private wantsFocus: {from: Element | null} | null = null;
  private readonly links: LinkLayer;
  private readonly unbindGestures: () => void;

  constructor(
    private look: Look,
    visible: boolean,
    private readonly modifiers: TouchModifiers,
    private readonly host: TerminalHost,
  ) {
    this.visible = visible;
    this.el.className = 'term-view';
    this.links = new LinkLayer(this.el, () => this.renderer);
    this.el.append(this.links.el);
    this.el.addEventListener('contextmenu', event => {
      event.preventDefault();
      host.onMenu(event.clientX, event.clientY);
    });
    // On a Mac a click with Ctrl is a right click. The terminal would take it for the start of a selection.
    for (const type of ['pointerdown', 'mousedown'] as const)
      this.el.addEventListener(type, event => {
        if (!IS_MAC || event.button !== 0 || !event.ctrlKey) return;
        event.preventDefault();
        event.stopPropagation();
        this.focus();
      }, {capture: true});
    // A browser takes the focus away from the input again when the press lands on a canvas or the rim.
    this.el.addEventListener('mousedown', event => {
      event.preventDefault();
      this.focus();
    });
    this.unbindGestures = bindGestures(this.el, {
      geometry: () => this.renderer?.geometry() ?? null,
      scroll: (rows, x, y) => this.renderer?.scroll(rows, x, y),
      select: (from, to) => {
        this.renderer?.selectWords?.(from, to);
        this.selected = true;
      },
      press: (x, y) => this.links.press(x, y),
      tap: stopped => this.tap(stopped),
      menu: (x, y) => host.onMenu(x, y),
    });
    this.ready = this.mount(hasWebGpu());
  }

  private async mount(gpu: boolean): Promise<void> {
    const look = this.drawn(false);
    const visible = this.visible;
    const renderer = await this.createRenderer(gpu, look, visible).catch(error => {
      this.el.textContent = `The terminal could not start: ${error instanceof Error ? error.message : error}`;
      return null;
    });
    if (!renderer) return;
    if (this.disposed) return renderer.dispose();
    this.renderer = renderer;
    renderer.setLook(this.drawn(false));
    if (visible !== this.visible) renderer.setPainting(this.visible);
    this.host.onResize(renderer.grid);
    const wanted = this.wantsFocus;
    this.wantsFocus = null;
    if (wanted && (document.activeElement === wanted.from || document.activeElement === document.body)) this.focus();
  }

  private async createRenderer(gpu: boolean, look: Look, visible: boolean): Promise<Renderer> {
    if (gpu) {
      try {
        const {mountWraith} = await import('./wraith-renderer');
        return await mountWraith(this.el, look, visible, this.events());
      } catch (error) {
        console.warn('terminal: no WebGPU, using the page instead:', error);
      }
    }
    const {mountXterm} = await import('./xterm-renderer');
    return mountXterm(this.el, look, this.events());
  }

  private events(): RendererEvents {
    return {
      onData: text =>
        this.host.onInput(performance.now() < this.finishedUntil ? text : this.modifiers.apply(text)),
      onResize: grid => {
        if (this.renderer) this.host.onResize(grid);
      },
      onFocus: focused => {
        this.renderer?.setLook(this.drawn(focused));
        this.host.onFocus(focused);
      },
      onTitle: title => this.host.onTitle(title),
      onKey: event => this.key(event),
      onBroken: error => {
        console.warn('terminal: the renderer broke, using the page instead:', error);
        const focused = this.hasFocus();
        this.renderer?.dispose();
        this.renderer = null;
        this.el.querySelector('.wraith-terminal')?.remove();
        this.ready = this.mount(false);
        if (focused) this.focus();
        void this.write('\x1b[2mThe graphics were reset and the text here is gone.\x1b[0m\r\n');
      },
    };
  }

  private key(event: KeyboardEvent): boolean {
    if (event.type !== 'keydown') return true;
    // The browser pastes on these; the renderer only has to stay out of the way.
    if (event.key === 'Insert' && event.shiftKey && !event.ctrlKey) return false;
    const action = paneAction(event);
    if (!action) return true;
    event.stopPropagation();
    if (action === 'paste' && event.metaKey && event.key.toLowerCase() === 'v') return false;
    event.preventDefault();
    if (action === 'select-all') this.selectAll();
    else this.host.onAction(action);
    return false;
  }

  private tap(stopped: boolean): void {
    if (this.selected) {
      this.selected = false;
      this.renderer?.clearSelection();
      return;
    }
    if (stopped) this.focus();
    else this.links.tap(() => this.focus());
  }

  /** Settles when the renderer has read the data, drawn or not. */
  write(data: string | Uint8Array): Promise<void> {
    return new Promise(read => {
      this.written.push({data, read});
      if (!this.writing) void this.drain();
    });
  }

  /** One batch at a time: the renderer refuses more than a few megabytes it has not read yet. */
  private async drain(): Promise<void> {
    this.writing = true;
    while (this.written.length && !this.disposed) {
      await this.ready;
      const {renderer} = this;
      if (!renderer) break;
      const write = ({data, read}: (typeof this.written)[number]) =>
        renderer
          .write(data)
          .catch(error => {
            if (!this.disposed) console.warn('terminal:', error);
          })
          .then(read);
      await Promise.all(this.written.splice(0).map(write));
      this.links.changed();
    }
    this.writing = false;
  }

  setVisible(visible: boolean): void {
    if (visible === this.visible) return;
    this.visible = visible;
    if (!visible) this.blur();
    this.renderer?.setPainting(visible);
  }

  setLook(look: Look): void {
    this.look = look;
    this.renderer?.setLook(this.drawn(this.hasFocus()));
  }

  private drawn(focused: boolean): Look {
    return focused ? this.look : {...this.look, theme: unfocused(this.look.theme)};
  }

  focus(): void {
    if (this.renderer) this.renderer.input.focus({preventScroll: true});
    else this.wantsFocus = {from: document.activeElement};
  }

  blur(): void {
    this.wantsFocus = null;
    this.renderer?.input.blur();
  }

  hasFocus(): boolean {
    return this.renderer !== null && document.activeElement === this.renderer.input;
  }

  pressKey(key: BarKey, modifiers: Modifiers): void {
    this.finishedUntil = performance.now() + BAR_KEY_MS;
    this.renderer?.pressKey(key, modifiers);
  }

  typeText(text: string): void {
    this.host.onInput(this.modifiers.apply(text));
    this.renderer?.scrollToEnd();
  }

  paste(text: string): void {
    this.finishedUntil = performance.now() + BAR_KEY_MS;
    this.renderer?.paste(text);
  }

  selection(): Promise<string> {
    return this.renderer?.selection() ?? Promise.resolve('');
  }

  selectAll(): void {
    this.selected = true;
    this.renderer?.selectAll();
  }

  /** The history goes here, the screen by the shell, which knows its prompt. */
  clear(): void {
    void this.write('\x1b[3J');
    this.host.onInput('\f');
  }

  canFind(): boolean {
    return this.renderer?.find !== undefined;
  }

  find(text: string, older: boolean): Promise<FindResult> {
    return this.renderer?.find?.(text, older) ?? Promise.resolve({total: 0, index: -1});
  }

  dispose(): void {
    this.disposed = true;
    this.links.dispose();
    this.unbindGestures();
    this.renderer?.dispose();
    this.renderer = null;
    this.el.remove();
  }
}
