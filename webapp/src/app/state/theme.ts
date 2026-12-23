import {appearance} from './prefs';

const GROUND = {light: '#ffffff', dark: '#0b0b0b'};
const osDark = matchMedia('(prefers-color-scheme: dark)');
let blackBars = false;

function apply() {
  const choice = appearance.get();
  const theme = choice === 'system' ? (osDark.matches ? 'dark' : 'light') : choice;
  document.documentElement.dataset.theme = theme;
  const bars = blackBars ? '#000000' : GROUND[theme];
  document.querySelector('meta[name="theme-color"]')?.setAttribute('content', bars);
  if ('standalone' in navigator && navigator.standalone) colourClock(bars);
}

/** Opened from an iPhone's Home Screen, the page has only the clock over it. What is behind the
 *  clock gets the colour of what is fixed at the top, and iOS looks when something new is there. */
function colourClock(colour: string) {
  const strip = document.createElement('div');
  strip.style.cssText = `position: fixed; inset: 0 0 auto; height: 12px; background: ${colour}`;
  document.body.append(strip);
  setTimeout(() => strip.remove(), 100);
}

/** In full screen the browser's own bars are black like the rest of it. */
export function setBlackBars(on: boolean) {
  blackBars = on;
  apply();
}

/** Keeps <html data-theme> right from here on; index.html set it for the first paint. */
export function followAppearance() {
  apply();
  appearance.subscribe(apply);
  osDark.addEventListener('change', apply);
}
