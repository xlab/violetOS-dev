import {useSyncExternalStore} from 'react';

export const PAGES = ['missions', 'apps', 'games', 'violet', 'shop', 'settings'] as const;
export type Page = (typeof PAGES)[number];
export type Place = {page: 'home'} | {page: 'chat'; id: string} | {page: Page};

export const HOME: Place = {page: 'home'};

/** Where the window is stands in the address, so that Back and reload work. */
export function placeOf(hash: string): Place {
  const [page, id] = hash.replace(/^#\/?/, '').split('/');
  if (page === 'chat' && id) return {page, id};
  if ((PAGES as readonly string[]).includes(page)) return {page: page as Page};
  return HOME;
}

export function hashOf(place: Place): string {
  if (place.page === 'home') return '#/';
  return place.page === 'chat' ? `#/chat/${place.id}` : `#/${place.page}`;
}

/** The new chat and the saved ones: what "Hide chat" hides. */
export const isChat = (place: Place) => place.page === 'home' || place.page === 'chat';

export function go(place: Place) {
  location.hash = hashOf(place);
}

function follow(listener: () => void) {
  addEventListener('hashchange', listener);
  return () => removeEventListener('hashchange', listener);
}

export function usePlace(): Place {
  const hash = useSyncExternalStore(follow, () => location.hash);
  return placeOf(hash);
}
