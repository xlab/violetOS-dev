import {appearance} from './prefs';

const GROUND = {light: '#ffffff', dark: '#0b0b0b'};
const osDark = matchMedia('(prefers-color-scheme: dark)');

function apply() {
  const choice = appearance.get();
  const theme = choice === 'system' ? (osDark.matches ? 'dark' : 'light') : choice;
  document.documentElement.dataset.theme = theme;
  document.querySelector('meta[name="theme-color"]')?.setAttribute('content', GROUND[theme]);
}

/** Keeps <html data-theme> right from here on; index.html set it for the first paint. */
export function followAppearance() {
  apply();
  appearance.subscribe(apply);
  osDark.addEventListener('change', apply);
}
