import type {Machine} from './types';

/** `?mock` gives a phone that is a picture and a shell that is a few lines of
 *  JavaScript: for working on the page without booting. VITE_TUNNEL_URL, when the page is built, is the
 *  phone's way to the internet (docs/network.md). */
export async function createPageMachine(search = location.search): Promise<Machine> {
  if (new URLSearchParams(search).has('mock')) {
    const {createMockMachine} = await import('./mock/mock-machine');
    return createMockMachine();
  }
  const [{createMachine}, {startVm, eraseDisk}] = await Promise.all([import('./machine'), import('../vm/vm')]);
  return createMachine(startVm, {eraseDisk, tunnelUrl: import.meta.env.VITE_TUNNEL_URL || undefined});
}
