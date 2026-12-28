import {createVoiceRing} from './host/mic-feed';
import {passOn} from '../vm/collect';
import workletUrl from './mic-worklet?worker&url';

export interface Microphone {
  /** Given to the host worker's mic feed. */
  ring: SharedArrayBuffer;
  /** Takes the computer's microphone, or lets go of it: the browser shows which. */
  listen(on: boolean): void;
}

/**
 * A voice, spoken at a laptop from an arm's length: without the fan, and loud enough. No echo
 * canceller: the phone is silent while it records, and the canceller spoils the voice and
 * turns down what else the computer plays.
 */
const VOICE: MediaTrackConstraints = {
  channelCount: 1,
  noiseSuppression: true,
  autoGainControl: true,
  echoCancellation: false,
};

/** The browser answers sooner when it does not have to ask. */
const ASKING_MS = 1000;
const ASKING = 'Your browser asks whether this page may use the microphone. The phone hears you once you allow it.';

/**
 * Page side of the microphone. `onProblem` gets what to tell the user while the phone listens
 * and hears nothing, and '' when that is over.
 */
export function createMicrophone(onProblem: (text: string) => void, log: (line: string) => void): Microphone {
  const ring = createVoiceRing();
  let wanted = false;
  let asking = false;
  let letGo: (() => void) | null = null;

  function fail(error: unknown): void {
    letGo?.();
    letGo = null;
    log(`microphone: ${error}`);
    if (wanted) onProblem(whatToDo(error));
  }

  async function open(): Promise<void> {
    // A question that is still on the screen is answered for this time too.
    if (asking || letGo) return;
    asking = true;
    const slow = setTimeout(() => wanted && onProblem(ASKING), ASKING_MS);
    try {
      if (!navigator.mediaDevices) throw new DOMException('no mediaDevices', 'NotSupportedError');
      const stream = await navigator.mediaDevices.getUserMedia({audio: VOICE});
      try {
        if (wanted) letGo = record(stream, ring, fail);
      } finally {
        if (!letGo) stop(stream);
      }
      onProblem('');
    } catch (error) {
      fail(error);
    } finally {
      clearTimeout(slow);
      asking = false;
    }
  }

  return {
    ring,
    listen(on) {
      if (on === wanted) return;
      wanted = on;
      if (on) return void open();
      letGo?.();
      letGo = null;
      onProblem('');
    },
  };
}

/** Starts to fill `ring`. Returns what ends it. */
function record(stream: MediaStream, ring: SharedArrayBuffer, onError: (error: unknown) => void): () => void {
  // At the rate the browser likes: Firefox connects a microphone to no other.
  const context = new AudioContext();
  let over = false;
  for (const track of stream.getTracks()) track.onended = () => onError(new DOMException('it went away', 'AbortError'));
  context.audioWorklet
    .addModule(workletUrl)
    .then(() => {
      if (over) return;
      const options = {channelCount: 1, channelCountMode: 'explicit', processorOptions: {ring}} as const;
      const node = new AudioWorkletNode(context, 'violetos-microphone', options);
      // Its output is silence. Nodes that lead nowhere may not run.
      context.createMediaStreamSource(stream).connect(node).connect(context.destination);
      passOn(node);
      return context.resume();
    })
    .catch(error => {
      if (!over) onError(error);
    });
  return () => {
    over = true;
    stop(stream);
    void context.close();
  };
}

function stop(stream: MediaStream): void {
  for (const track of stream.getTracks()) track.stop();
}

function whatToDo(error: unknown): string {
  const {name, message} = error as Error;
  switch (name) {
    case 'NotAllowedError':
      return /system/i.test(message)
        ? 'The phone can’t hear you. Allow your browser to use the microphone in the system’s settings, then try again.'
        : 'The phone can’t hear you. Allow the microphone for this page in your browser, then try again.';
    case 'NotFoundError':
      return 'The phone can’t hear you: there is no microphone. Connect one, then try again.';
    case 'NotReadableError':
      return 'The microphone doesn’t answer. Close other programs that use it, then try again.';
    case 'AbortError':
      return 'The microphone went away. Check it, then try again.';
    case 'NotSupportedError':
      return 'This browser gives the page no microphone. Try a current Chrome or Edge over HTTPS.';
    default:
      return `The microphone didn’t start: ${message}`;
  }
}
