export type SplitDirection = 'right' | 'down';

export type Layout = {pane: string} | {split: SplitDirection; ratio: number; a: Layout; b: Layout};

export interface Box {
  left: number;
  top: number;
  width: number;
  height: number;
}

export interface Divider {
  /** The split it belongs to, as steps from the root: 'ab' is the second half of the first half. */
  path: string;
  split: SplitDirection;
  ratio: number;
  /** The line itself, one pixel wide. */
  line: Box;
  /** What the split shares out. */
  area: Box;
}

export const MAX_PANES = 8;
export const MIN_WIDTH = 140;
export const MIN_HEIGHT = 90;
const LINE = 1;

export function paneIds(layout: Layout | null): string[] {
  if (!layout) return [];
  if ('pane' in layout) return [layout.pane];
  return [...paneIds(layout.a), ...paneIds(layout.b)];
}

/** The smallest free number, so that names stay short: 1, 2, 3. */
export function newPaneId(layout: Layout | null): string {
  const taken = new Set(paneIds(layout));
  let n = 1;
  while (taken.has(String(n))) n++;
  return String(n);
}

export function splitPane(layout: Layout, target: string, added: string, split: SplitDirection): Layout {
  if ('pane' in layout) return layout.pane === target ? {split, ratio: 0.5, a: layout, b: {pane: added}} : layout;
  return {...layout, a: splitPane(layout.a, target, added, split), b: splitPane(layout.b, target, added, split)};
}

export function removePane(layout: Layout, target: string): Layout | null {
  if ('pane' in layout) return layout.pane === target ? null : layout;
  const a = removePane(layout.a, target);
  const b = removePane(layout.b, target);
  return a && b ? {...layout, a, b} : (a ?? b);
}

export function setRatio(layout: Layout, path: string, ratio: number): Layout {
  if ('pane' in layout) return layout;
  if (!path) return {...layout, ratio};
  return path[0] === 'a'
    ? {...layout, a: setRatio(layout.a, path.slice(1), ratio)}
    : {...layout, b: setRatio(layout.b, path.slice(1), ratio)};
}

/** Whole pixels, so that text and lines stay sharp. */
export function boxes(layout: Layout, area: Box): {panes: Map<string, Box>; dividers: Divider[]} {
  const panes = new Map<string, Box>();
  const dividers: Divider[] = [];
  const place = (node: Layout, box: Box, path: string) => {
    if ('pane' in node) return void panes.set(node.pane, box);
    const {split, ratio} = node;
    const {left, top, width, height} = box;
    if (split === 'right') {
      const first = share(width, ratio);
      place(node.a, {left, top, width: first, height}, `${path}a`);
      dividers.push({path, split, ratio, area: box, line: {left: left + first, top, width: LINE, height}});
      place(node.b, {left: left + first + LINE, top, width: Math.max(0, width - first - LINE), height}, `${path}b`);
    } else {
      const first = share(height, ratio);
      place(node.a, {left, top, width, height: first}, `${path}a`);
      dividers.push({path, split, ratio, area: box, line: {left, top: top + first, width, height: LINE}});
      place(node.b, {left, top: top + first + LINE, width, height: Math.max(0, height - first - LINE)}, `${path}b`);
    }
  };
  place(layout, area, '');
  return {panes, dividers};
}

function share(length: number, ratio: number): number {
  return Math.max(0, Math.round((length - LINE) * ratio));
}

/** The ratio for a pointer at x, y, with room left for both sides. */
export function ratioAt({split, area}: Divider, x: number, y: number): number {
  const [at, start, length, least] =
    split === 'right' ? [x, area.left, area.width, MIN_WIDTH] : [y, area.top, area.height, MIN_HEIGHT];
  const margin = Math.min(0.5, least / Math.max(1, length));
  return Math.min(1 - margin, Math.max(margin, (at - start) / Math.max(1, length)));
}

export function hasRoom(box: Box, split: SplitDirection): boolean {
  return split === 'right' ? box.width >= 2 * MIN_WIDTH + LINE : box.height >= 2 * MIN_HEIGHT + LINE;
}

/** A layout read back from storage, or null when it is not one. */
export function parseLayout(value: unknown): Layout | null {
  const seen = new Set<string>();
  const read = (node: unknown): Layout | null => {
    if (typeof node !== 'object' || node === null) return null;
    const {pane, split, ratio, a, b} = node as Record<string, unknown>;
    if (typeof pane === 'string') {
      if (!/^[1-9]\d?$/.test(pane) || seen.has(pane) || seen.size === MAX_PANES) return null;
      seen.add(pane);
      return {pane};
    }
    if ((split !== 'right' && split !== 'down') || typeof ratio !== 'number' || !(ratio > 0 && ratio < 1)) return null;
    const first = read(a);
    const second = first && read(b);
    return second && {split, ratio, a: first, b: second};
  };
  return read(value);
}
