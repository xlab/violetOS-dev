import type {FromPane, ToPane} from './host/shell-hub';
import type {PaneTransport} from './types';

type Callbacks = Parameters<PaneTransport['connect']>[0];
type Send = (message: FromPane, transfer?: Transferable[]) => void;

/** It travels in one frame of 4096 bytes. */
const MAX_COMMAND_BYTES = 4000;

/** Page side of a shell pane; the other end of `port` is ShellHub.attach. */
export function createPaneTransport(port: MessagePort): PaneTransport {
  const pane = openPort(port);
  let size = {cols: 80, rows: 24};
  const sendBytes = (bytes: Uint8Array) => {
    // A copy of its own: cloning a view would send everything behind it.
    const input = bytes.slice();
    pane.send({type: 'input', bytes: input}, [input.buffer]);
  };
  return {
    connect(callbacks, wanted) {
      size = wanted ?? size;
      pane.connect({...size, term: 'xterm-256color', command: ''}, callbacks);
    },
    disconnect: pane.disconnect,
    sendInput: text => sendBytes(new TextEncoder().encode(text)),
    sendBytes,
    resize(cols, rows) {
      size = {cols, rows};
      pane.send({type: 'resize', cols, rows});
    },
  };
}

/**
 * One command line in a pane of its own, without a prompt or echo. `code` is the
 * command's own status; rejects when it could not run to its end, and then only
 * onOutput has what it printed. Takes the port for itself.
 */
export function runCommand(
  port: MessagePort,
  command: string,
  onOutput?: (text: string) => void,
  signal?: AbortSignal,
): Promise<{code: number | null; output: string}> {
  if (signal?.aborted) return Promise.reject(signal.reason);
  if (!command.trim()) return Promise.resolve({code: 0, output: ''});
  if (new TextEncoder().encode(command).length > MAX_COMMAND_BYTES)
    return Promise.reject(new Error('This command is too long for the phone.'));
  const pane = openPort(port);
  const decoder = new TextDecoder();
  let output = '';
  let heldReturn = '';
  const add = (text: string) => {
    if (!text) return;
    output += text;
    onOutput?.(text);
  };
  return new Promise((resolve, reject) => {
    const abort = () => {
      pane.disconnect();
      port.close();
      reject(signal?.reason);
    };
    signal?.addEventListener('abort', abort, {once: true});
    pane.connect(
      {cols: 80, rows: 24, term: 'dumb', command},
      {
        onData(bytes) {
          const text = heldReturn + decoder.decode(bytes, {stream: true});
          heldReturn = text.endsWith('\r') ? '\r' : '';
          add(text.slice(0, text.length - heldReturn.length).replaceAll('\r\n', '\n'));
        },
        onExit({code, message}) {
          signal?.removeEventListener('abort', abort);
          add(heldReturn + decoder.decode());
          port.close();
          if (code === null) reject(new Error(message));
          else resolve({code, output});
        },
      },
    );
  });
}

function openPort(port: MessagePort) {
  let callbacks: Callbacks | null = null;
  let use = 0;

  const send: Send = (message, transfer = []) => {
    if (callbacks) port.postMessage(message, transfer);
  };

  async function show(from: number, bytes: Uint8Array) {
    const count = bytes.length;
    try {
      // WraithTerm's write() gives a promise, and the bytes count as drawn when it settles.
      await callbacks?.onData(bytes);
    } finally {
      send({type: 'drawn', use: from, count});
    }
  }

  port.onmessage = ({data: message}: MessageEvent<ToPane>) => {
    if (!callbacks || message.use !== use) return;
    if (message.type === 'data') void show(use, message.bytes);
    else if (message.type === 'problem') callbacks.onError?.(message.message);
    else {
      const {onExit} = callbacks;
      callbacks = null;
      onExit?.({code: message.code, message: message.message});
    }
  };

  return {
    send,
    connect(request: Omit<Extract<FromPane, {type: 'open'}>, 'type' | 'use'>, next: Callbacks) {
      callbacks = next;
      send({type: 'open', use: ++use, ...request});
    },
    disconnect() {
      send({type: 'close'});
      callbacks = null;
    },
  };
}
