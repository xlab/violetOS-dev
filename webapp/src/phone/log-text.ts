/** Makes a log readable as it comes in: no colours, no cursor moves, plain line ends. */
export function createLogCleaner(): (text: string) => string {
  let unfinished = '';
  return text => {
    text = unfinished + text;
    // A colour can be cut in two by the end of a piece.
    unfinished = /\x1b(\[[0-9;?]*)?$/.exec(text)?.[0] ?? '';
    return text
      .slice(0, text.length - unfinished.length)
      .replace(/\x1b\[[0-9;?]*[@-~]/g, '')
      .replace(/[\0-\x08\x0b-\x1f\x7f]/g, '');
  };
}
