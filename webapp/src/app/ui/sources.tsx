/** Where the code is. */
export const TINYARM = 'https://trylle.com/xlab/tinyarm';
export const THIS_SITE = 'https://github.com/xlab/violetOS-dev';

export const WHAT_TINYARM_IS = 'the fastest and most correct AArch64 WebAssembly JIT emulator';

/** Its name, as a link in a sentence. */
export function TinyArm() {
  return (
    <a className="app-text-link" href={TINYARM} target="_blank" rel="noreferrer">
      TinyARM
    </a>
  );
}

/** Trylle's logo: white in the dark theme, black in the light one. */
export function TrylleLogo() {
  return (
    <svg viewBox="0 0 478 476" fill="var(--key)" aria-hidden="true">
      <path d="M190.269 0C262.847 0.0001 325.931 40.6389 358.015 100.4009C227.436 124.3779 124.616 227.7049 101.393 358.5449C41.0882 326.6289 0.0001 263.2479 0 190.2689C0 85.1862 85.1862 0 190.269 0Z" />
      <path d="M416.12 95.1349C449.746 95.1349 477.006 122.3939 477.006 156.0209V320.8569C477.006 375.0469 477.006 402.1429 466.46 422.8409C457.183 441.0469 442.381 455.8489 424.175 465.1259C403.477 475.6719 376.381 475.6719 322.191 475.6719H157.354C123.728 475.6719 96.469 448.4119 96.4688 414.7859C96.4688 395.5969 98.1596 376.8029 101.4 358.5449C127.928 372.5849 158.173 380.5369 190.276 380.5369C295.359 380.5369 380.545 295.3509 380.545 190.2689C380.545 157.7649 372.391 127.1659 358.022 100.4009C376.862 96.9419 396.28 95.1349 416.12 95.1349Z" />
    </svg>
  );
}
