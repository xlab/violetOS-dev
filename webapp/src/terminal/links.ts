import type {Grid} from './pane-session';
import type {Cell} from './renderer';

export interface LinkSpan {
  row: number;
  /** First and last cell, both part of the link. */
  from: number;
  to: number;
}

export interface Link {
  url: string;
  /** More than one when it wraps. */
  spans: LinkSpan[];
}

const URL_PATTERN = /(?:https?:\/\/|www\.)[^\s<>"'`\u0000-\u001f\u007f]+/gi;
const BRACKETS = [
  ['(', ')'],
  ['[', ']'],
  ['{', '}'],
] as const;

/** Without the punctuation of the sentence around it: "(see https://a.b/c_(d))." */
function trimUrl(raw: string): string {
  let url = raw;
  for (;;) {
    const before = url;
    url = url.replace(/[.,;:!?'"]+$/, '');
    for (const [open, close] of BRACKETS)
      while (url.endsWith(close) && url.split(close).length > url.split(open).length) url = url.slice(0, -1);
    if (url === before) return url;
  }
}

/** The address to open, or null for anything but http, https and mailto. A name before the host would look like the host. */
export function safeUrl(raw: string): string | null {
  try {
    const url = new URL(/^www\./i.test(raw) ? `https://${raw}` : raw);
    if (url.protocol === 'mailto:') return url.pathname.includes('@') ? url.href : null;
    if (url.username || url.password) return null;
    const web = url.protocol === 'http:' || url.protocol === 'https:';
    return web && (url.hostname.includes('.') || url.hostname === 'localhost') ? url.href : null;
  } catch {
    return null;
  }
}

/** Opens what safeUrl() gave. */
export function openLink(url: string): void {
  if (!url.startsWith('mailto:')) return void window.open(url, '_blank', 'noopener,noreferrer');
  // In a tab too: from this one it would raise the question about leaving the page, or put a mail site in its place.
  const tab = window.open(url, '_blank');
  // With a mail program the tab may stay empty. Not closed sooner: the browser may still ask there which program to use.
  window.addEventListener('focus', () => {
    try {
      if (tab?.location.href === 'about:blank') tab.close();
    } catch {
      // A mail site.
    }
  }, {once: true});
}

/** Cells a character takes: 0 for marks that join the one before, 2 for wide ones. */
function cellWidth(char: string): number {
  if (/^[\p{M}\p{Cf}]/u.test(char)) return 0;
  const code = char.codePointAt(0)!;
  const wide =
    (code >= 0x1100 && code <= 0x115f) ||
    (code >= 0x2e80 && code <= 0xa4cf && code !== 0x303f) ||
    (code >= 0xac00 && code <= 0xd7a3) ||
    (code >= 0xf900 && code <= 0xfaff) ||
    (code >= 0xfe30 && code <= 0xfe6f) ||
    (code >= 0xff00 && code <= 0xff60) ||
    (code >= 0xffe0 && code <= 0xffe6) ||
    (code >= 0x1f300 && code <= 0x1f64f) ||
    (code >= 0x1f680 && code <= 0x1f6ff) ||
    (code >= 0x1f900 && code <= 0x1faff) ||
    (code >= 0x20000 && code <= 0x3fffd);
  return wide ? 2 : 1;
}

function cells(text: string): number {
  let count = 0;
  let last = 0;
  for (const char of text) {
    // U+FE0F turns a narrow symbol before it into a wide picture.
    const width = char === '\ufe0f' && last === 1 ? 1 : cellWidth(char);
    count += width;
    last = width;
  }
  return count;
}

/** More likely a line of its own than the rest of an address: several words, a prompt or the next address. */
const OWN_LINE = /\s|[$#%>]$|^(?:https?:\/\/|www\.)/i;

/** Whether a link that findLinks() found without `unwrapped` may be too long. */
export function mayEndSooner({spans}: Link, lines: readonly string[]): boolean {
  return spans.slice(1).some(({row}) => OWN_LINE.test(lines[row]));
}

/**
 * The addresses on a screen; `lines` are its rows, `cols` its width. A full row may go on in the next one or end there.
 * `unwrapped` is the terminal's text without the line ends that only its width makes. It decides about the rows that
 * look like lines of their own. The others go on with the address: some programs break long lines themselves.
 */
export function findLinks(lines: readonly string[], cols: number, unwrapped: string | null = null): Link[] {
  const goesOn = (row: number) => unwrapped === null || !OWN_LINE.test(lines[row]) || unwrapped.includes(lines[row - 1] + lines[row]);
  const links: Link[] = [];
  for (let row = 0; row < lines.length; ) {
    const group = [{row, start: 0, width: cells(lines[row])}];
    let text = lines[row++];
    while (group.at(-1)!.width >= cols && lines[row] && !/^\s/.test(lines[row]) && goesOn(row)) {
      const {start, width} = group.at(-1)!;
      group.push({row, start: start + width, width: cells(lines[row])});
      text += lines[row++];
    }
    for (const match of text.matchAll(URL_PATTERN)) {
      const raw = trimUrl(match[0]);
      const url = safeUrl(raw);
      if (!url) continue;
      const first = cells(text.slice(0, match.index));
      const last = first + cells(raw) - 1;
      const spans = group
        .filter(part => first < part.start + part.width && last >= part.start)
        .map(part => ({
          row: part.row,
          from: Math.max(0, first - part.start),
          to: Math.min(part.width - 1, last - part.start),
        }));
      links.push({url, spans});
    }
  }
  return links;
}

/**
 * All cells of a link whose address a program hides behind a label (OSC 8): in the row of `cell`, and in
 * the rows next to it while they have some. The terminal only knows the address of one cell, so this asks it often:
 * no longer than `wanted`.
 */
export async function labelSpans(
  addressAt: (cell: Cell) => Promise<string>,
  {cols, rows}: Grid,
  cell: Cell,
  address: string,
  wanted: () => boolean,
): Promise<LinkSpan[]> {
  const inRow = async (row: number): Promise<LinkSpan[]> => {
    if (!wanted()) return [];
    const addresses = await Promise.all(Array.from({length: cols}, (_, x) => addressAt({x, y: row})));
    const spans: LinkSpan[] = [];
    for (const [col, other] of addresses.entries()) {
      if (other !== address) continue;
      const last = spans.at(-1);
      if (last?.to === col - 1) last.to = col;
      else spans.push({row, from: col, to: col});
    }
    return spans;
  };
  const spans = await inRow(cell.y);
  for (const step of [-1, 1])
    for (let row = cell.y + step; row >= 0 && row < rows; row += step) {
      const more = await inRow(row);
      if (!more.length) break;
      spans.push(...more);
    }
  return spans.sort((a, b) => a.row - b.row);
}

export function linkAt(links: readonly Link[], col: number, row: number): Link | undefined {
  return links.find(link => link.spans.some(span => span.row === row && col >= span.from && col <= span.to));
}
