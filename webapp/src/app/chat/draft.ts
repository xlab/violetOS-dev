import {useSyncExternalStore} from 'react';
import type {Starter} from '../agent/prompts';

/** What stands in the composer. It is one draft for the whole window. */
export interface Draft {
  text: string;
  /** A prompt for a coding agent: to copy, not to run on the phone. */
  forAgent: boolean;
  /** What was typed before a starter filled the composer. */
  before: string;
}

const EMPTY: Draft = {text: '', forAgent: false, before: ''};
let draft = EMPTY;
const listeners = new Set<() => void>();

function set(next: Draft) {
  draft = next;
  for (const listener of listeners) listener();
}

export const typed = (text: string) => set(draft.forAgent && !text ? EMPTY : {...draft, text});

export function fill(starter: Starter) {
  set({text: starter.prompt, forAgent: true, before: draft.forAgent ? draft.before : draft.text});
}

/** Puts the prompt away and brings back what was typed. */
export const putAway = () => set({...EMPTY, text: draft.before});

export const clearDraft = () => set(EMPTY);

export function useDraft(): Draft {
  return useSyncExternalStore(
    listener => {
      listeners.add(listener);
      return () => void listeners.delete(listener);
    },
    () => draft,
  );
}
