/** Without the VM: a picture of the phone (machine/create.ts). */
export const isMock = new URLSearchParams(location.search).has('mock');

export const isMac = /Mac/.test(navigator.platform) && navigator.maxTouchPoints === 0;

/** What keeps the VM from running in this page, for people, or null. */
export function missingForVm(): string | null {
  if (isMock || crossOriginIsolated) return null;
  if (!isSecureContext) return 'VioletOS needs shared memory. Browsers give it only to pages from HTTPS or localhost.';
  return 'VioletOS needs shared memory. This server must send Cross-Origin-Opener-Policy: same-origin and Cross-Origin-Embedder-Policy: require-corp.';
}
