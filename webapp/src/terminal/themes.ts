export interface TermTheme {
  background: string;
  foreground: string;
  cursor: string;
  /** ANSI 0-15, #rrggbb. */
  palette: readonly string[];
}

/**
 * Violet Dark and Violet Light of microterm's theme list. The ground is the page's own; on it
 * the dark theme's bright black (#45484b) could not be read, so that one is lighter here.
 */
const VIOLET_DARK = {
  foreground: '#708284',
  palette: ['#56595c', '#c94c22', '#85981c', '#b4881d', '#2e8bce', '#d13a82', '#32a198', '#c9c6bd', '#6c7073', '#bd3613', '#738a04', '#a57705', '#2176c7', '#c61c6f', '#259286', '#c9c6bd'],
};
const VIOLET_LIGHT = {
  foreground: '#536870',
  palette: ['#56595c', '#c94c22', '#85981c', '#b4881d', '#2e8bce', '#d13a82', '#32a198', '#b9b6af', '#45484b', '#bd3613', '#738a04', '#a57705', '#2176c7', '#c61c6f', '#259286', '#c9c6bd'],
};

function hex(color: string, otherwise: string): string {
  const digits = /^#([\da-f]{3}|[\da-f]{6})$/i.exec(color.trim())?.[1];
  if (!digits) return otherwise;
  return `#${digits.length === 3 ? [...digits].map(digit => digit + digit).join('') : digits}`.toLowerCase();
}

/** The colours for the page as it looks now: data-theme and --ground on <html>. */
export function pageTheme(): TermTheme {
  const root = document.documentElement;
  const dark = root.dataset.theme === 'dark';
  const {foreground, palette} = dark ? VIOLET_DARK : VIOLET_LIGHT;
  const ground = getComputedStyle(root).getPropertyValue('--ground');
  return {foreground, palette, cursor: foreground, background: hex(ground, dark ? '#0b0b0b' : '#ffffff')};
}

/** The same colours where the keyboard is not: only one cursor stands out. */
export function unfocused(theme: TermTheme): TermTheme {
  const mix = [1, 3, 5].map(at => {
    const [ground, ink] = [theme.background, theme.cursor].map(color => parseInt(color.slice(at, at + 2), 16));
    return Math.round(ground + (ink - ground) * 0.35).toString(16).padStart(2, '0');
  });
  return {...theme, cursor: `#${mix.join('')}`};
}

/** Calls back after every change of the page's theme. Returns the end of it. */
export function followTheme(listener: (theme: TermTheme) => void): () => void {
  const observer = new MutationObserver(() => listener(pageTheme()));
  observer.observe(document.documentElement, {attributes: true, attributeFilter: ['data-theme']});
  return () => observer.disconnect();
}
