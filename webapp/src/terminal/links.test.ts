import {afterEach, describe, expect, it, vi} from 'vitest';
import {findLinks, labelSpans, linkAt, openLink, safeUrl} from './links';

afterEach(() => vi.restoreAllMocks());

describe('links', () => {
  it('leaves the punctuation around an address alone', () => {
    const line = 'Visit (https://violet.dev/os), or www.example.com/path_(1).';
    const links = findLinks([line], 80);
    expect(links.map(link => link.url)).toEqual(['https://violet.dev/os', 'https://www.example.com/path_(1)']);
    const [{from, to}] = links[1].spans;
    expect(line.slice(from, to + 1)).toBe('www.example.com/path_(1)');
  });

  it('follows an address into the next row, only from a full one', () => {
    const wrapped = findLinks(['link: https://violet', '.dev/os?a=1 x', 'next'], 20);
    expect(wrapped).toEqual([
      {
        url: 'https://violet.dev/os?a=1',
        spans: [
          {row: 0, from: 6, to: 19},
          {row: 1, from: 0, to: 10},
        ],
      },
    ]);
    expect(linkAt(wrapped, 10, 1)?.url).toBe('https://violet.dev/os?a=1');
    expect(linkAt(wrapped, 11, 1)).toBeUndefined();
    expect(findLinks(['see http://a.dev', 'b'], 20)[0].url).toBe('http://a.dev/');
  });

  it('counts cells, not characters', () => {
    const [emoji] = findLinks(['📱 é 電話 https://a.dev/x'], 80);
    expect(emoji.spans).toEqual([{row: 0, from: 10, to: 24}]);
    const [text] = findLinks(['⚠\ufe0e https://a.dev'], 80);
    expect(text.spans[0].from).toBe(2);
  });

  it('opens http, https and mailto only', () => {
    expect(safeUrl('http://localhost:8080/')).toBe('http://localhost:8080/');
    expect(safeUrl('mailto:a@b.dev?subject=Hi')).toBe('mailto:a@b.dev?subject=Hi');
    for (const bad of ['', 'javascript:alert(1)', 'mailto:nobody', 'file:///etc/passwd', 'data:text/html,x', 'https://word', 'nothing'])
      expect(safeUrl(bad)).toBeNull();
  });

  it('takes the address a program gives as it is', () => {
    expect(safeUrl('https://a.dev/search?q=what?')).toBe('https://a.dev/search?q=what?');
  });

  it('finds all of a label from any of its cells', async () => {
    const screen = ['  aaaa  b ', '      aaaa', 'aa  a  bbb', '          ', 'aaa       '];
    const spans = (x: number, y: number) =>
      labelSpans(async cell => screen[cell.y][cell.x].trim(), {cols: 10, rows: screen.length}, {x, y}, screen[y][x]);
    const label = [
      {row: 0, from: 2, to: 5},
      {row: 1, from: 6, to: 9},
      {row: 2, from: 0, to: 1},
      {row: 2, from: 4, to: 4},
    ];
    expect(await spans(3, 0)).toEqual(label);
    expect(await spans(0, 2)).toEqual(label);
    expect(await spans(8, 0)).toEqual([{row: 0, from: 8, to: 8}]);
  });

  it('closes the tab of a mail program when it stayed empty', () => {
    const tab = {location: {href: 'about:blank'}, close: vi.fn()};
    vi.spyOn(window, 'open').mockReturnValue(tab as unknown as Window);
    openLink('mailto:a@b.dev');
    expect(tab.close).not.toHaveBeenCalled();
    window.dispatchEvent(new Event('focus'));
    window.dispatchEvent(new Event('focus'));
    expect(tab.close).toHaveBeenCalledOnce();

    openLink('mailto:a@b.dev');
    tab.location.href = 'https://mail.dev/';
    window.dispatchEvent(new Event('focus'));
    expect(tab.close).toHaveBeenCalledOnce();
  });
});
