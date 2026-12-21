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

export class ChatStore {
  #chats: readonly Chat[];
  #listeners = new Set<() => void>();
  #saving: ReturnType<typeof setTimeout> | undefined;

  constructor(private readonly storage: Kept) {
    this.#chats = read(storage);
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
    const run: Run = {id: crypto.randomUUID(), command, output: '', cut: false, state: 'waiting', code: null, problem: ''};
    const old = chatId === null ? undefined : this.get(chatId);
    const chat: Chat = old
      ? {...old, at: now, runs: [...old.runs, run]}
      : {id: crypto.randomUUID(), title: titleOf(command), at: now, runs: [run]};
    this.#set([chat, ...this.#chats.filter(other => other.id !== chat.id)].slice(0, CHATS));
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
    this.#set(this.#chats.filter(chat => chat.id !== id));
  }

  /** Writes now what is waiting to be written. */
  save = () => {
    clearTimeout(this.#saving);
    this.#saving = undefined;
    for (const limit of [OUTPUT, OUTPUT_TIGHT]) {
      try {
        this.storage.setItem(KEY, JSON.stringify(this.#chats.map(chat => ({...chat, runs: chat.runs.map(run => shortened(run, limit))}))));
        return;
      } catch {
        // over the quota: once more with less, else this change is not kept
      }
    }
  };

  #change(id: string, change: (chat: Chat) => Chat) {
    if (this.get(id)) this.#set(this.#chats.map(chat => (chat.id === id ? change(chat) : chat)));
  }

  #set(chats: readonly Chat[]) {
    this.#chats = chats;
    this.#saving ??= setTimeout(this.save, 500);
    for (const listener of this.#listeners) listener();
  }
}

function titleOf(command: string): string {
  const line = command.trim().split('\n')[0].replace(/\s+/g, ' ');
  return line.length > 60 ? `${line.slice(0, 59)}…` : line;
}

function shortened(run: Run, limit: number): Run {
  const {text, cut} = lastPart(run.output, limit);
  return cut ? {...run, output: text, cut} : run;
}

function read(storage: Kept): Chat[] {
  try {
    const saved: unknown = JSON.parse(storage.getItem(KEY) ?? '[]');
    return Array.isArray(saved) ? saved.filter(isChat).map(settled) : [];
  } catch {
    return [];
  }
}

function isChat(value: Partial<Chat> | null): value is Chat {
  return typeof value?.id === 'string' && typeof value.title === 'string' && Number.isFinite(value.at) && Array.isArray(value.runs);
}

/** A command that ran when the page went away did not end: its pane is gone. */
function settled(chat: Chat): Chat {
  const open = (run: Run) => run.state === 'waiting' || run.state === 'running';
  if (!chat.runs.some(open)) return chat;
  return {...chat, runs: chat.runs.map(run => (open(run) ? {...run, state: 'failed', problem: 'The page was closed before this ended.'} : run))};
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
