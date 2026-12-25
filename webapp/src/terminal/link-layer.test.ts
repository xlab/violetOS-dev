import {afterEach, beforeEach, describe, expect, it, vi} from 'vitest';
import {LinkLayer} from './link-layer';
import type {Renderer} from './renderer';

const HIDDEN = 'https://hidden.dev/device?code=1';
const LINES = ['  Sign in  ', 'https://a.dev/', '  in again '];

/** A label, an address written out, and a label that must not open. Cells are 10 by 10 pixels. */
function hiddenAt({x, y}: {x: number; y: number}): string {
  if (y === 0 && x >= 2 && x <= 8) return HIDDEN;
  return y === 2 && x < 5 ? 'javascript:alert(1)' : '';
}

describe('links on the screen', () => {
  let surface: HTMLElement;
  let layer: LinkLayer;
  let renderer: Pick<Renderer, 'grid' | 'geometry' | 'hyperlink' | 'lines' | 'unwrapped'>;
  let open: ReturnType<typeof vi.spyOn>;
  const otherwise = vi.fn();
  const settled = () => vi.advanceTimersByTimeAsync(0);

  beforeEach(() => {
    vi.useFakeTimers();
    open = vi.spyOn(window, 'open').mockReturnValue(null);
    surface = document.createElement('div');
    document.body.append(surface);
    const grid = {cols: 20, rows: 3};
    renderer = {
      grid,
      geometry: () => ({...grid, left: 0, top: 0, cellWidth: 10, cellHeight: 10}),
      hyperlink: vi.fn(async cell => hiddenAt(cell)),
      lines: async () => LINES,
      unwrapped: vi.fn(async () => null),
    };
    layer = new LinkLayer(surface, () => renderer as Renderer);
    surface.append(layer.el);
  });

  afterEach(() => {
    layer.dispose();
    surface.remove();
    otherwise.mockReset();
    vi.restoreAllMocks();
    vi.useRealTimers();
  });

  const mouse = (type: string, x: number, y: number, init: MouseEventInit = {}) => {
    const event = new MouseEvent(type, {clientX: x, clientY: y, bubbles: true, cancelable: true, ...init});
    surface.dispatchEvent(event);
    return event;
  };

  it('opens a label under a finger at once', async () => {
    layer.press(35, 5);
    await settled();
    layer.tap(otherwise);
    expect(open).toHaveBeenCalledExactlyOnceWith(HIDDEN, '_blank', 'noopener,noreferrer');
    expect(otherwise).not.toHaveBeenCalled();
  });

  it('opens a written address too, and does the other thing everywhere else', async () => {
    layer.press(35, 15);
    await settled();
    layer.tap(otherwise);
    expect(open).toHaveBeenCalledExactlyOnceWith('https://a.dev/', '_blank', 'noopener,noreferrer');
    for (const [x, y] of [[195, 5], [15, 25], [500, 500]]) {
      otherwise.mockReset();
      layer.press(x, y);
      await settled();
      layer.tap(otherwise);
      expect(otherwise).toHaveBeenCalledOnce();
    }
    expect(open).toHaveBeenCalledOnce();
  });

  it('takes the hidden address of a label that is an address itself', async () => {
    renderer.hyperlink = async () => HIDDEN;
    layer.press(35, 15);
    await settled();
    layer.tap(otherwise);
    expect(open).toHaveBeenCalledExactlyOnceWith(HIDDEN, '_blank', 'noopener,noreferrer');
  });

  it('waits a moment for a late answer', async () => {
    renderer.hyperlink = cell => new Promise(resolve => setTimeout(resolve, 100, hiddenAt(cell)));
    layer.press(35, 5);
    layer.tap(otherwise);
    expect(open).not.toHaveBeenCalled();
    await vi.advanceTimersByTimeAsync(1000);
    expect(open).toHaveBeenCalledOnce();
    expect(otherwise).not.toHaveBeenCalled();

    renderer.hyperlink = () => new Promise(() => {});
    layer.press(35, 5);
    layer.tap(otherwise);
    await vi.advanceTimersByTimeAsync(1000);
    expect(open).toHaveBeenCalledOnce();
    expect(otherwise).toHaveBeenCalledOnce();
  });

  it('forgets a tap that still waits when the next one comes, or the terminal goes', async () => {
    renderer.hyperlink = cell => new Promise(resolve => setTimeout(resolve, 100, hiddenAt(cell)));
    for (const over of [() => void document.body.dispatchEvent(new MouseEvent('pointerdown', {bubbles: true})), () => layer.dispose()]) {
      layer.press(35, 5);
      layer.tap(otherwise);
      over();
      await vi.advanceTimersByTimeAsync(1000);
    }
    expect(open).not.toHaveBeenCalled();
    expect(otherwise).not.toHaveBeenCalled();
  });

  it('asks the terminal where a line ends only when an address may end at its edge', async () => {
    const tap = async () => {
      layer.press(35, 5);
      await settled();
      layer.tap(otherwise);
    };
    const address = 'https://violet.dev/o';
    renderer.hyperlink = async () => '';
    renderer.lines = async () => [address, 's?a=1'];
    await tap();
    expect(renderer.unwrapped).not.toHaveBeenCalled();
    renderer.lines = async () => [address, 'next line'];
    renderer.unwrapped = async () => `${address}\nnext line`;
    await tap();
    expect(open.mock.calls.map(([url]: unknown[]) => url)).toEqual(['https://violet.dev/os?a=1', address]);
  });

  it('finds nothing in a terminal that broke', async () => {
    renderer.hyperlink = renderer.lines = async () => {
      throw new Error('Wraith terminal has been disposed or failed');
    };
    layer.press(35, 5);
    mouse('pointermove', 35, 5, {ctrlKey: true});
    await settled();
    layer.tap(otherwise);
    expect(otherwise).toHaveBeenCalledOnce();
    expect(layer.el.childElementCount).toBe(0);
  });

  it('shows all of a label while the key is held', async () => {
    mouse('pointermove', 35, 5);
    await settled();
    expect(layer.el.childElementCount).toBe(0);
    window.dispatchEvent(new KeyboardEvent('keydown', {key: 'Control', ctrlKey: true}));
    await settled();
    expect(layer.el.querySelector<HTMLElement>('.term-link-line')?.style).toMatchObject({left: '20px', width: '70px'});
    expect(layer.el.textContent).toContain(HIDDEN);

    // The rest of the label is known by now.
    const asked = vi.mocked(renderer.hyperlink).mock.calls.length;
    mouse('pointermove', 75, 5, {ctrlKey: true});
    await settled();
    expect(renderer.hyperlink).toHaveBeenCalledTimes(asked);

    window.dispatchEvent(new KeyboardEvent('keyup', {key: 'Control'}));
    expect(layer.el.childElementCount).toBe(0);
  });

  it('shows and opens what is under the pointer now, not what was there', async () => {
    mouse('pointermove', 35, 5, {ctrlKey: true});
    await settled();
    renderer.hyperlink = async () => '';
    renderer.lines = async () => ['https://new.dev/', '', ''];
    layer.changed();
    await settled();
    expect(layer.el.textContent).toContain('https://new.dev/');
    mouse('click', 35, 5, {ctrlKey: true});
    expect(open).toHaveBeenCalledExactlyOnceWith('https://new.dev/', '_blank', 'noopener,noreferrer');

    renderer.lines = async () => ['', '', ''];
    layer.changed();
    await settled();
    expect(layer.el.childElementCount).toBe(0);
  });

  it('asks a busy terminal only about where the pointer stays', async () => {
    const hyperlink = vi.fn((cell: {x: number; y: number}) => new Promise<string>(resolve => setTimeout(resolve, 100, hiddenAt(cell))));
    renderer.hyperlink = hyperlink;
    for (let x = 25; x < 85; x += 10) mouse('pointermove', x, 5, {ctrlKey: true});
    await vi.advanceTimersByTimeAsync(1000);
    expect(layer.el.textContent).toContain(HIDDEN);
    // The first cell and the last, the row of the label, and the one below.
    expect(hyperlink).toHaveBeenCalledTimes(2 + 2 * renderer.grid.cols);
  });

  it('keeps a click that opens a link from the program in the terminal', async () => {
    const program = vi.fn();
    const screen = document.createElement('canvas');
    surface.append(screen);
    for (const type of ['pointerdown', 'pointerup', 'click']) screen.addEventListener(type, program);
    const click = (init: MouseEventInit) => {
      for (const type of ['pointerdown', 'pointerup', 'click'])
        screen.dispatchEvent(new MouseEvent(type, {clientX: 35, clientY: 5, bubbles: true, cancelable: true, ...init}));
    };
    mouse('pointermove', 35, 5, {ctrlKey: true});
    await settled();
    click({ctrlKey: true});
    expect(open).toHaveBeenCalledExactlyOnceWith(HIDDEN, '_blank', 'noopener,noreferrer');
    expect(program).not.toHaveBeenCalled();

    mouse('pointermove', 35, 5);
    click({});
    await settled();
    expect(open).toHaveBeenCalledOnce();
    expect(program).toHaveBeenCalledTimes(3);
  });
});
