import {describe, expect, it} from 'vitest';
import {findLinks, linkAt, safeUrl} from './links';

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

  it('opens http and https only', () => {
    expect(safeUrl('http://localhost:8080/')).toBe('http://localhost:8080/');
    for (const bad of ['javascript:alert(1)', 'mailto:a@b.dev', 'file:///etc/passwd', 'data:text/html,x', 'https://word', 'nothing'])
      expect(safeUrl(bad)).toBeNull();
  });
});
