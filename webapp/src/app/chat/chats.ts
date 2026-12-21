import {useSyncExternalStore} from 'react';
import {lastPart} from './output';

/** A command and what the phone answered. */
export interface Run {
  id: string;
  command: string;
  output: string;
  /** Only the end of the output was kept. */
  cut: boolean;
  /** waiting: for the phone's shell. stopped: by its Stop key. failed: the phone could not, `problem` says why. */
  state: 'waiting' | 'running' | 'done' | 'stopped' | 'failed';
  code: number | null;
  problem: string;
}

export interface Chat {
  id: string;
  title: string;
  /** When something was last asked, in ms since 1970. */
  at: number;
  runs: readonly Run[];
}

const KEY = 'violet.chats';
const CHATS = 60;
/** Characters of one output kept on disk, and what is left when that does not fit. */
const OUTPUT = 20_000;
const OUTPUT_TIGHT = 500;

type Kept = Pick<Storage, 'getItem' | 'setItem'>;

/** The chats, kept in the browser's storage, which every tab of this page shares. */
export class ChatStore {
  #chats: readonly Chat[];
  #listeners = new Set<() => void>();
  #saving: ReturnType<typeof setTimeout> | undefined;
  /** What the storage held when this tab last read or wrote it. */
  #seen: string | null;
  /** Chats this tab changed or deleted since then. */
  #changed = new Set<string>();

  constructor(private readonly storage: Kept) {
    this.#seen = stored(storage);
    this.#chats = (parsed(this.#seen) ?? []).map(chat => settled(chat, 'The page was closed before this ended.'));
  }

  /** Newest first. */
  list = () => this.#chats;

  subscribe = (listener: () => void) => {
    this.#listeners.add(listener);
    return () => void this.#listeners.delete(listener);
  };

  get(id: string): Chat | undefined {
    return this.#chats.find(chat => chat.id === id);
  }

  /** Adds a command to a chat, or to a new one named after it. */
  ask(chatId: string | null, command: string, now = Date.now()): {chatId: string; runId: string} {
    const run: Run = {id: newId(), command, output: '', cut: false, state: 'waiting', code: null, problem: ''};
    const old = chatId === null ? undefined : this.get(chatId);
    const chat: Chat = old
      ? {...old, at: now, runs: [...old.runs, run]}
      : {id: newId(), title: titleOf(command), at: now, runs: [run]};
    this.#set(chat.id, [chat, ...this.#chats.filter(other => other.id !== chat.id)].slice(0, CHATS));
    return {chatId: chat.id, runId: run.id};
  }

  /** Changes a run; nothing when its chat is gone. */
  update(chatId: string, runId: string, change: Partial<Run>) {
    this.#change(chatId, chat => ({...chat, runs: chat.runs.map(run => (run.id === runId ? {...run, ...change} : run))}));
  }

  rename(id: string, title: string) {
    const name = title.trim();
    if (name) this.#change(id, chat => ({...chat, title: name}));
  }

  remove(id: string) {
    this.#set(id, this.#chats.filter(chat => chat.id !== id));
  }

  /** Writes now what is waiting to be written, if anything is. */
  save = () => {
    if (this.#saving === undefined) return;
    clearTimeout(this.#saving);
    this.#saving = undefined;
    this.sync();
    for (const limit of [OUTPUT, OUTPUT_TIGHT]) {
      try {
        const text = JSON.stringify(this.#chats.map(chat => shortened(chat, limit)));
        this.storage.setItem(KEY, text);
        this.#seen = text;
        this.#changed.clear();
        return;
      } catch {
        // over the quota: once more with less, else this change is not kept
      }
    }
  };

  /** Takes over what another tab wrote. This tab's unsaved changes and running commands stay. */
  sync = () => {
    const text = stored(this.storage);
    const theirs = text === this.#seen ? null : parsed(text);
    if (!theirs) return;
    this.#seen = text;
    const ours = new Map(this.#chats.map(chat => [chat.id, chat]));
    const isOurs = (chat: Chat) => this.#changed.has(chat.id) || chat.runs.some(isOpen);
    const merged = theirs
      .filter(({id}) => !this.#changed.has(id) && !ours.get(id)?.runs.some(isOpen))
      .map(chat => {
        const known = ours.get(chat.id);
        // the storage has less of a long output than this tab
        if (known && JSON.stringify(shortened(known, OUTPUT)) === JSON.stringify(chat)) return known;
        return settled(chat, 'This ran in another tab, which has not said how it ended.');
      });
    this.#chats = [...this.#chats.filter(isOurs), ...merged].sort((a, b) => b.at - a.at).slice(0, CHATS);
    this.#tell();
  };

  #change(id: string, change: (chat: Chat) => Chat) {
    if (this.get(id)) this.#set(id, this.#chats.map(chat => (chat.id === id ? change(chat) : chat)));
  }

  #set(changed: string, chats: readonly Chat[]) {
    this.#chats = chats;
    this.#changed.add(changed);
    this.#saving ??= setTimeout(this.save, 500);
    this.#tell();
  }

  #tell() {
    for (const listener of this.#listeners) listener();
  }
}

export const isOpen = (run: Run) => run.state === 'waiting' || run.state === 'running';

/** crypto.randomUUID() is missing on a page that is not from HTTPS or localhost. */
function newId(): string {
  return Array.from(crypto.getRandomValues(new Uint8Array(16)), byte => byte.toString(16).padStart(2, '0')).join('');
}

function titleOf(command: string): string {
  const line = command.trim().split('\n')[0].replace(/\s+/g, ' ');
  return line.length > 60 ? `${line.slice(0, 59)}…` : line;
}

function shortened(chat: Chat, limit: number): Chat {
  const runs = chat.runs.map(run => {
    const {text, cut} = lastPart(run.output, limit);
    return cut ? {...run, output: text, cut} : run;
  });
  return {...chat, runs};
}

function stored(storage: Kept): string | null {
  try {
    return storage.getItem(KEY);
  } catch {
    return null;
  }
}

/** Null when it is not a list of chats. */
function parsed(text: string | null): Chat[] | null {
  try {
    const saved: unknown = JSON.parse(text ?? 'null');
    return Array.isArray(saved) ? saved.filter(isChat) : null;
  } catch {
    return null;
  }
}

function isChat(value: Partial<Chat> | null): value is Chat {
  return typeof value?.id === 'string' && typeof value.title === 'string' && Number.isFinite(value.at) && Array.isArray(value.runs);
}

/** A command that this tab does not run cannot end here. */
function settled(chat: Chat, problem: string): Chat {
  if (!chat.runs.some(isOpen)) return chat;
  return {...chat, runs: chat.runs.map(run => (isOpen(run) ? {...run, state: 'failed', problem} : run))};
}

export const chats = new ChatStore({
  getItem: key => localStorage.getItem(key),
  setItem: (key, value) => localStorage.setItem(key, value),
});

export const useChats = () => useSyncExternalStore(chats.subscribe, chats.list);

const relative = new Intl.RelativeTimeFormat('en', {numeric: 'auto'});
const UNITS = [
  ['year', 365 * 86400],
  ['month', 30 * 86400],
  ['week', 7 * 86400],
  ['day', 86400],
  ['hour', 3600],
  ['minute', 60],
] as const;

/** "Now", "5 minutes ago", "yesterday". */
export function ago(at: number, now: number): string {
  const seconds = Math.max(0, (now - at) / 1000);
  for (const [unit, size] of UNITS) if (seconds >= size) return relative.format(-Math.floor(seconds / size), unit);
  return 'Now';
}
