import {expect, test} from 'vitest';
import {createLogCleaner} from './log-text';

test('takes out colours and carriage returns, keeps lines and tabs', () => {
  expect(createLogCleaner()('\x1b[1;32mok\x1b[0m\ta\r\nb\r\n')).toBe('ok\ta\nb\n');
});

test('a colour that comes in two pieces does not show', () => {
  for (const text of ['one \x1b[35mtwo\x1b[0m three']) {
    for (let cut = 0; cut <= text.length; cut++) {
      const clean = createLogCleaner();
      expect(clean(text.slice(0, cut)) + clean(text.slice(cut))).toBe('one two three');
    }
  }
});
