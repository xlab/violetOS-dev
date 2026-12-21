/** The phone's time zones: its setting `time.city` is an index into this list (runtime/open/tz.rs). */
const CITIES = [
  'America/Los_Angeles', // San Francisco
  'America/Los_Angeles', // Oakland
  'America/Los_Angeles',
  'America/Los_Angeles', // Seattle
  'America/New_York',
  'America/Chicago',
  'America/Chicago', // Austin
  'America/New_York', // Miami
  'America/Denver',
  'America/New_York', // Boston
  'Pacific/Honolulu',
  'America/Anchorage',
  'America/Mexico_City',
  'Europe/London',
  'Europe/Paris',
  'Europe/Berlin',
  'Asia/Tokyo',
  'Australia/Sydney',
  'Asia/Kolkata', // Mumbai
  'Africa/Cairo',
];
const HALF_A_YEAR_MS = 182 * 86_400_000;

/** The city whose clock is closest to `zone`'s now, and then in half a year (summer time). */
export function cityFor(zone: string, now: number): number {
  const exact = CITIES.indexOf(zone);
  if (exact >= 0) return exact;
  const off = (city: string, at: number) => Math.abs(offsetMinutes(city, at) - offsetMinutes(zone, at));
  const distance = CITIES.map(city => off(city, now) * 10_000 + off(city, now + HALF_A_YEAR_MS));
  return distance.indexOf(Math.min(...distance));
}

/** How far `zone`'s clock is ahead of the city's: 0 for most people. */
export function aheadOfCity(zone: string, city: number, at: number): number {
  return (offsetMinutes(zone, at) - offsetMinutes(CITIES[city], at)) * 60_000;
}

function offsetMinutes(zone: string, at: number): number {
  const parts = new Intl.DateTimeFormat('en-US', {timeZone: zone, timeZoneName: 'longOffset'}).formatToParts(at);
  const name = parts.find(part => part.type === 'timeZoneName')?.value ?? '';
  const [, sign, hours, minutes] = /GMT([+-])(\d\d):(\d\d)/.exec(name) ?? [];
  return sign ? Number(`${sign}1`) * (Number(hours) * 60 + Number(minutes)) : 0;
}
