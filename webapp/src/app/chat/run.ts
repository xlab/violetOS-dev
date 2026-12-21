import type {Machine} from '../../machine/types';
import type {ChatStore} from './chats';
import {lastPart, plainText} from './output';

/** Characters of one command's output kept while the page is open. */
const KEEP = 200_000;
/** The thread is drawn again at most this often while a command prints. */
const EVERY_MS = 60;

/** Resolves when the phone's shell answers. Starts a phone that is off. */
export function shellReady(machine: Machine): Promise<void> {
  return new Promise((resolve, reject) => {
    let starting = false;
    const settle = (end: () => void) => {
      unsubscribe();
      end();
    };
    const look = () => {
      const {phase, detail, shell} = machine.getState();
      if (shell === 'connected') return settle(resolve);
      if (shell === 'missing') return settle(() => reject(new Error('This phone has no shell.')));
      const down = phase === 'off' || phase === 'failed';
      if (!down) starting = false;
      else if (!starting) settle(() => reject(new Error(detail || 'The phone is off.')));
    };
    const unsubscribe = machine.subscribe(look);
    const {phase} = machine.getState();
    if (phase === 'off' || phase === 'failed') {
      starting = true;
      machine.start().catch((error: unknown) => settle(() => reject(error)));
    }
    look();
  });
}

/** Runs `command` on the phone and writes what happens into the chat. */
export async function runInChat(machine: Machine, chats: ChatStore, chatId: string, runId: string, command: string) {
  let raw = '';
  let cut = false;
  let timer: ReturnType<typeof setTimeout> | undefined;
  const add = (text: string) => {
    const kept = lastPart(raw + text, KEEP);
    raw = kept.text;
    cut ||= kept.cut;
  };
  const show = () => {
    timer = undefined;
    chats.update(chatId, runId, {output: plainText(raw), cut});
  };
  try {
    await shellReady(machine);
    chats.update(chatId, runId, {state: 'running'});
    const {code, output} = await machine.run(command, text => {
      add(text);
      timer ??= setTimeout(show, EVERY_MS);
    });
    clearTimeout(timer);
    raw = '';
    cut = false;
    add(output);
    chats.update(chatId, runId, {state: 'done', code, output: plainText(raw).replace(/\n$/, ''), cut});
  } catch (error) {
    clearTimeout(timer);
    chats.update(chatId, runId, {
      state: 'failed',
      output: plainText(raw).replace(/\n$/, ''),
      cut,
      problem: error instanceof Error ? error.message : String(error),
    });
  }
}
