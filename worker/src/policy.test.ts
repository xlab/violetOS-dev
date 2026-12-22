import {describe, expect, it} from 'vitest';
import {clientOf, originAllowed, regionOf} from './policy';

describe('originAllowed', () => {
  const allowed = 'https://example.com https://www.example.com  https://*.preview.example.net http://127.0.0.1:7780';

  it.each([
    'https://example.com',
    'https://www.example.com',
    'https://a1b2c3.preview.example.net',
    'https://my-branch.preview.example.net',
    'http://127.0.0.1:7780',
  ])('takes %s', origin => expect(originAllowed(origin, allowed)).toBe(true));

  it.each([
    null,
    '',
    'null',
    'http://example.com',
    'https://example.com:8443',
    'https://example.com.evil.example',
    'https://evil-example.com',
    'https://a.example.com',
    'https://preview.example.net',
    'https://.preview.example.net',
    'https://a.b.preview.example.net',
    'https://evil.example/.preview.example.net',
    'https://evil.example#.preview.example.net',
    'https://a.preview.example.net.evil.example',
    'https://a.preview.example.net:444',
    'https://*.preview.example.net',
    'http://127.0.0.1:7781',
    'http://localhost:7780',
  ])('refuses %s', origin => expect(originAllowed(origin, allowed)).toBe(false));

  it('takes nobody without a list', () => {
    expect(originAllowed('', '')).toBe(false);
    expect(originAllowed(null, '')).toBe(false);
  });
});

describe('clientOf', () => {
  it.each([
    ['192.0.2.7', '192.0.2.7'],
    ['2001:db8:1:2:3:4:5:6', '2001:db8:1:2::/64'],
    ['2001:db8:1:2::9', '2001:db8:1:2::/64'],
    ['2001:0DB8:0001:0002:0000:0000:0000:0001', '2001:db8:1:2::/64'],
    ['2001:db8::1', '2001:db8:0:0::/64'],
    ['2001:db8:0:1::', '2001:db8:0:1::/64'],
    ['::1', '0:0:0:0::/64'],
    ['::ffff:192.0.2.7', '192.0.2.7'],
    ['::ffff:c000:207', '192.0.2.7'],
  ])('counts %s as %s', (address, client) => expect(clientOf(address)).toBe(client));

  it.each([null, '', 'example.com', '192.0.2', '1.2.3.4, 5.6.7.8', '2001:db8::1]/@[', 'x'])('takes %s for no address', address =>
    expect(clientOf(address)).toBeNull(),
  );
});

it('sends every continent, and none, to one of three containers', () => {
  const names = ['EU', 'AF', 'AS', 'OC', 'NA', 'SA', 'AN', 'T1', undefined].map(continent => regionOf(continent).name);
  expect(names).toEqual(['europe', 'europe', 'asia', 'asia', 'america', 'america', 'america', 'america', 'america']);
});
