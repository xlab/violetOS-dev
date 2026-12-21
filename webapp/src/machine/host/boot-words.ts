import type {BootWord} from '../types';
import {crc32} from './crc32';
import {
  COMMAND_HEADER,
  DBL1,
  POWER,
  SESSION,
  TOUCH_HEADER,
  TOUCH_MODE,
  VSHM,
  VSHM_VERSION,
  WIFI,
  WIFI_KEYS,
  WIFI_NETWORKS,
} from './layout';

/** The networks the phone's Wi-Fi sees. `key` is PBKDF2-HMAC-SHA1(password, name, 4096 rounds,
 *  32 bytes); the password of VIOLET HOME is "violet-home". */
export const NETWORKS: readonly {name: string; key?: string}[] = [
  {name: 'VIOLET LAB'},
  {name: 'GUEST WIFI'},
  {name: 'VIOLET HOME', key: '7238c72af35b60796bf26517452cc12d6bf9eb4a57dc86a5c825047b610bf84d'},
];
const WPA2 = 1;

/** A phone restart must get a new one: a runtime that finds an old session runs its commands again. */
export function newSession(): number {
  for (;;) {
    const [session] = crypto.getRandomValues(new Uint32Array(1));
    if (session) return session;
  }
}

/**
 * What one boot finds in RAM besides its images. RAM starts as zeros, so these stay
 * unwritten because zero is their value: watchdog and touch faults (0x49000000, +0x10),
 * the frame bell (0x49005000: there is no UART1), held side keys and the headphone jack.
 */
export function bootWords({session, battery}: {session: number; battery: number}): BootWord[] {
  const words: BootWord[] = [
    [TOUCH_MODE, DBL1],
    [WIFI, 1],
    [POWER, battery],
  ];
  for (const header of [TOUCH_HEADER, COMMAND_HEADER])
    words.push([header, VSHM], [header + 4, VSHM_VERSION], [header + SESSION, session]);

  NETWORKS.forEach(({name, key}, i) => {
    const record = new Uint8Array(20);
    const text = new TextEncoder().encode(name);
    record.set(text, 4);
    new DataView(record.buffer).setUint32(0, crc32(text) || 2, true);
    words.push(...asWords(WIFI_NETWORKS + i * 20, record));
    if (key) {
      words.push([WIFI_KEYS + i * 36, WPA2]);
      words.push(...asWords(WIFI_KEYS + i * 36 + 4, Uint8Array.from(key.match(/../g)!, hex => parseInt(hex, 16))));
    }
  });
  return words.filter(([, value]) => value !== 0);
}

function asWords(addr: number, bytes: Uint8Array<ArrayBuffer>): BootWord[] {
  const view = new DataView(bytes.buffer);
  return Array.from({length: bytes.length / 4}, (_, i) => [addr + i * 4, view.getUint32(i * 4, true)] as const);
}
