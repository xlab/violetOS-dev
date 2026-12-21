/** What a program printed, as plain text: no colours or cursor moves, and a line
 *  rewritten with CR or BS as it looked in the end. */
export function plainText(raw: string): string {
  const text = raw
    // OSC, DCS, APC, PM: up to BEL or ST
    .replace(/\x1b[\]PX^_][^\x07\x1b]*(?:\x07|\x1b\\|$)/g, '')
    // CSI, also one cut off at the end
    .replace(/\x1b\[[0-?]*[ -/]*(?:[@-~]|$)/g, '')
    .replace(/\x1b(?:[ -/]+[0-~]?|[0-~]|$)/g, '')
    .replace(/\r+\n/g, '\n');
  if (!/[\x00-\x08\x0b-\x1f\x7f]/.test(text)) return text;
  return text.split('\n').map(settled).join('\n');
}

function settled(line: string): string {
  if (!/[\x00-\x08\x0b-\x1f\x7f]/.test(line)) return line;
  const cells: string[] = [];
  let at = 0;
  for (const ch of line) {
    if (ch === '\r') at = 0;
    else if (ch === '\b') at = Math.max(0, at - 1);
    else if (ch >= ' ' && ch !== '\x7f' || ch === '\t') cells[at++] = ch;
  }
  return cells.join('');
}

/** The end of a long text, from the start of a line. */
export function lastPart(text: string, limit: number): {text: string; cut: boolean} {
  if (text.length <= limit) return {text, cut: false};
  const from = text.length - limit;
  const line = text.indexOf('\n', from - 1);
  return {text: text.slice(line < 0 || line === text.length - 1 ? from : line + 1), cut: true};
}
