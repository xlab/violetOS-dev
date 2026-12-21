import type {Machine} from '../machine/types';

export const SCREENSHOT_NAME = 'Violet Preview.png';

function capture(machine: Machine): Promise<Blob> {
  return machine.frames() ? machine.screenshot() : Promise.reject(new Error('No screen available yet.'));
}

/** Call it in the click itself: the browser gives the clipboard only then, so it gets a promise of the picture. */
export async function copyScreenshot(machine: Machine): Promise<void> {
  const picture = capture(machine);
  try {
    await navigator.clipboard.write([new ClipboardItem({'image/png': picture})]);
  } catch {
    await picture;
    throw new Error('Couldn’t copy the screenshot.');
  }
}

export async function saveScreenshot(machine: Machine): Promise<void> {
  const url = URL.createObjectURL(await capture(machine));
  Object.assign(document.createElement('a'), {href: url, download: SCREENSHOT_NAME}).click();
  setTimeout(() => URL.revokeObjectURL(url), 60_000);
}
