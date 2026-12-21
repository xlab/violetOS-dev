import {useCallback, useEffect, useRef, useState} from 'react';

/** Copies text and says so for a moment. `copied` is null until it is known. */
export function useCopy(shownMs = 1500): {copied: boolean | null; copy(text: string): Promise<boolean>} {
  const [copied, setCopied] = useState<boolean | null>(null);
  const timer = useRef<ReturnType<typeof setTimeout>>(undefined);
  useEffect(() => () => clearTimeout(timer.current), []);
  const copy = useCallback(
    async (text: string) => {
      let done = true;
      try {
        await navigator.clipboard.writeText(text); // no clipboard on a page that is not from HTTPS or localhost
      } catch {
        done = false;
      }
      setCopied(done);
      clearTimeout(timer.current);
      timer.current = setTimeout(() => setCopied(null), shownMs);
      return done;
    },
    [shownMs],
  );
  return {copied, copy};
}
