/** Where the phone's image is. A site takes it from a store beside it, because hosts
 *  of static sites limit the size of a file. */
const PACKS = import.meta.env.VITE_PACKS_BASE_URL || '/packs';

export function manifestUrl(pack = 'violetos'): string {
  return new URL(`${PACKS}/${pack}/manifest.json`, location.href).href;
}
