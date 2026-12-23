import {useSyncExternalStore} from 'react';

/** A choice kept in localStorage under `violet.<name>`, as JSON. Where storage is
 *  refused (some private windows) it lasts as long as the page. */
export interface Pref<T> {
  get(): T;
  set(value: T): void;
  subscribe(listener: () => void): () => void;
}

export function pref<T>(name: string, fallback: T, accepts: (value: unknown) => boolean): Pref<T> {
  const key = `violet.${name}`;
  const listeners = new Set<() => void>();
  let value = fallback;
  try {
    const saved: unknown = JSON.parse(localStorage.getItem(key) ?? 'null');
    if (saved !== null && accepts(saved)) value = saved as T;
  } catch {
    // unreadable: the fallback stands
  }
  return {
    get: () => value,
    set(next) {
      if (Object.is(next, value)) return;
      value = next;
      try {
        localStorage.setItem(key, JSON.stringify(next));
      } catch {
        // not kept
      }
      for (const listener of listeners) listener();
    },
    subscribe(listener) {
      listeners.add(listener);
      return () => void listeners.delete(listener);
    },
  };
}

export function usePref<T>(source: Pref<T>): T {
  return useSyncExternalStore(source.subscribe, source.get);
}

const isBoolean = (value: unknown) => typeof value === 'boolean';
const oneOf = (...choices: string[]) => (value: unknown) => choices.includes(value as string);

export type Appearance = 'system' | 'light' | 'dark';
export type RingPlace = 'above' | 'named';

/** index.html reads this one too, before the first paint. */
export const appearance = pref<Appearance>('appearance', 'system', oneOf('system', 'light', 'dark'));
export const ringPlace = pref<RingPlace>('ring', 'above', oneOf('above', 'named'));
export const autostart = pref('autostart', true, isBoolean);
export const bannerClosed = pref('bannerClosed', false, isBoolean);
export const sidebarOpen = pref('sidebar', true, isBoolean);
export const chatHidden = pref('chatHidden', false, isBoolean);
/** Full screen on a real phone: stretch the picture, or keep its shape. Null: what suits the display. */
export const fillScreen = pref<boolean | null>('fillScreen', null, isBoolean);
/** Null until the edge was dragged. */
export const dockHeight = pref<number | null>('dockHeight', null, Number.isFinite);
