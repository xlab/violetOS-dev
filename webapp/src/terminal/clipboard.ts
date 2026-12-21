const NOTHING = Symbol('nothing selected');

/**
 * Copies text that is still on its way. Safari allows the clipboard only within
 * the key or click itself, so it gets a promise of the text, not the text.
 */
export async function copyText(text: Promise<string>): Promise<'copied' | 'empty' | 'blocked'> {
  if (typeof ClipboardItem !== 'undefined' && navigator.clipboard?.write) {
    try {
      const blob = text.then(value => {
        if (!value) throw NOTHING;
        return new Blob([value], {type: 'text/plain'});
      });
      await navigator.clipboard.write([new ClipboardItem({'text/plain': blob})]);
      return 'copied';
    } catch (error) {
      if (error === NOTHING) return 'empty';
    }
  }
  const value = await text;
  if (!value) return 'empty';
  try {
    await navigator.clipboard.writeText(value);
    return 'copied';
  } catch {
    return 'blocked';
  }
}

/** Null when the browser refuses. */
export async function readClipboard(): Promise<string | null> {
  try {
    return await navigator.clipboard.readText();
  } catch {
    return null;
  }
}
