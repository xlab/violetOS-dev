import {describe, expect, it} from 'vitest';
import {lastPart, plainText} from './output';

describe('plainText', () => {
  it('drops colours, titles and cursor moves', () => {
    expect(plainText('\x1b[1;34mapps\x1b[0m  \x1b[34mbin\x1b[m\r\n')).toBe('apps  bin\n');
    expect(plainText('\x1b]0;a title\x07ok\x1b]8;;https://x\x1b\\link\x1b]8;;\x1b\\')).toBe('oklink');
    expect(plainText('\x1b(B\x1b=\x1b[?2004htext\x1b[?2004l')).toBe('text');
  });

  it('shows a rewritten line as it ended', () => {
    expect(plainText('10%\r50%\r100%\r\ndone')).toBe('100%\ndone');
    expect(plainText('a long line\rshort')).toBe('shortg line');
    expect(plainText('ab\b \bc')).toBe('ac');
  });

  it('keeps a sequence cut by the end of a chunk out of sight', () => {
    expect(plainText('red \x1b[3')).toBe('red ');
    expect(plainText('red \x1b')).toBe('red ');
  });

  it('keeps tabs and other scripts', () => {
    expect(plainText('a\tb\nпривет 👋\r\n')).toBe('a\tb\nпривет 👋\n');
  });
});

describe('lastPart', () => {
  it('keeps short text whole', () => {
    expect(lastPart('abc', 3)).toEqual({text: 'abc', cut: false});
  });

  it('starts at a line', () => {
    expect(lastPart('first\nsecond\nthird', 9)).toEqual({text: 'third', cut: true});
    expect(lastPart('first\nsecond', 6)).toEqual({text: 'second', cut: true});
  });

  it('cuts inside a line longer than the limit', () => {
    expect(lastPart('xxxxxxxxxx\n', 4)).toEqual({text: 'xxx\n', cut: true});
  });
});
