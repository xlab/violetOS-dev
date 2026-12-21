import type {Machine} from '../../machine/types';
import type {ChatStore} from './chats';
import {lastPart, plainText} from './output';

/** Characters of one command's output kept while the page is open. */
const KEEP = 200_000;
/** The thread is drawn again at most this often while a command prints. */
const EVERY_MS = 60;

/** The commands that have not ended, by the id of their run. */
const open = new Map<string, AbortController>();

/** Whether a command has not ended. */
export const isRunning = () => open.size > 0;

/** Ends a command and the programs it started. Nothing when it has ended. */
export function stopRun(runId: string) {
  open.get(runId)?.abort();
}

/** Resolves when the phone's shell answers, which it does once a pane asks for it. Starts a phone that is off. */
export function shellReady(machine: Machine, signal?: AbortSignal): Promise<void> {
  return new Promise((resolve, reject) => {
    let starting = false;
    const settle = (end: () => void) => {
      unsubscribe();
      signal?.removeEventListener('abort', aborted);
      end();
    };
    const aborted = () => settle(() => reject(signal?.reason));
    const look = () => {
      const {phase, detail, shell} = machine.getState();
      if (shell === 'connected') return settle(resolve);
      if (shell === 'missing') return settle(() => reject(new Error('This phone has no shell.')));
      const down = phase === 'off' || phase === 'failed';
      if (!down) starting = false;
      else if (!starting) settle(() => reject(new Error(detail || 'The phone is off.')));
    };
    const unsubscribe = machine.subscribe(look);
    signal?.addEventListener('abort', aborted);
    const {phase} = machine.getState();
    if (phase === 'off' || phase === 'failed') {
      starting = true;
      machine.start().then(
        () => {
          starting = false;
          look(); // it may have come to nothing
        },
        (error: unknown) => settle(() => reject(error)),
      );
    }
    look();
  });
}

/** Runs `command` on the phone and writes what happens into the chat. */
export async function runInChat(machine: Machine, chats: ChatStore, chatId: string, runId: string, command: string) {
  const controller = new AbortController();
  const {signal} = controller;
  open.set(runId, controller);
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
    // Its pane waits for the shell, and that is what has the phone start one.
    const run = machine.run(
      command,
      text => {
        add(text);
        timer ??= setTimeout(show, EVERY_MS);
      },
      signal,
    );
    await Promise.race([shellReady(machine, signal), run]);
    chats.update(chatId, runId, {state: 'running'});
    const {code, output} = await run;
    clearTimeout(timer);
    raw = '';
    cut = false;
    add(output);
    chats.update(chatId, runId, {state: 'done', code, output: plainText(raw).replace(/\n$/, ''), cut});
  } catch (error) {
    clearTimeout(timer);
    chats.update(chatId, runId, {
      ...(signal.aborted
        ? {state: 'stopped'}
        : {state: 'failed', problem: error instanceof Error ? error.message : String(error)}),
      output: plainText(raw).replace(/\n$/, ''),
      cut,
    });
  } finally {
    open.delete(runId);
    controller.abort(); // the pane may still wait for a shell
  }
}
