/** Whether a page of this origin may use the tunnel. `allowed` is a list with spaces; "*." in it stands for one label. */
export function originAllowed(origin: string | null, allowed: string): boolean {
  return allowed.split(/\s+/).some(pattern => {
    if (!origin || !pattern) return false;
    const [before, after] = pattern.split('*.');
    if (after === undefined) return origin === pattern;
    const label = origin.slice(before.length, -after.length - 1);
    return origin === `${before}${label}.${after}` && /^[a-z\d-]+$/.test(label);
  });
}

/**
 * Who is counted: an IPv4 address, or the /64 of an IPv6 address, since one household has all of that. Null when it is
 * no address.
 */
export function clientOf(address: string | null): string | null {
  if (!address || !/^[\da-f:.]+$/i.test(address)) return null;
  if (/^\d{1,3}(\.\d{1,3}){3}$/.test(address)) return address;
  let host: string;
  try {
    host = new URL(`http://[${address}]/`).hostname.slice(1, -1);
  } catch {
    return null;
  }
  // The URL's form is the short one: "::" at most once, no leading zeros, an IPv4 tail written as two groups.
  const [head, tail] = host.split('::').map(half => (half ? half.split(':') : []));
  const groups = tail ? [...head, ...Array<string>(8 - head.length - tail.length).fill('0'), ...tail] : head;
  if (groups.slice(0, 5).every(group => group === '0') && groups[5] === 'ffff') {
    const [high, low] = groups.slice(6).map(group => parseInt(group, 16));
    return [high >> 8, high & 255, low >> 8, low & 255].join('.');
  }
  return `${groups.slice(0, 4).join(':')}::/64`;
}

/**
 * One container for each part of the world, so that nobody's traffic crosses an ocean to reach it. All connections of
 * an address meet in one container, which can then count them.
 */
export function regionOf(continent: string | undefined): {name: string; locationHint: DurableObjectLocationHint} {
  switch (continent) {
    case 'EU':
    case 'AF':
      return {name: 'europe', locationHint: 'weur'};
    case 'AS':
    case 'OC':
      return {name: 'asia', locationHint: 'apac'};
    default:
      return {name: 'america', locationHint: 'enam'};
  }
}
