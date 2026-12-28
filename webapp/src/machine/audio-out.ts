import {passOn} from '../vm/collect';
import workletUrl from './audio-worklet?worker&url';
import {createSoundRing, openSoundRing, SOUND_MUTED, SOUND_RATE} from './host/audio-feed';

export interface AudioOut {
  /** Given to the host worker's audio feed. */
  ring: SharedArrayBuffer;
  setMuted(muted: boolean): void;
  close(): void;
}

/** A browser lets sound start in a click or a key press. A touch counts when it ends. */
const GESTURES = ['pointerdown', 'pointerup', 'keydown'];

/** Page side of the sound. Starts at the first user gesture, as browsers demand. */
export function createAudioOut(): AudioOut {
  const ring = createSoundRing();
  const {words} = openSoundRing(ring);
  let context: AudioContext | null = null;

  // Listens for good: a phone call or a lost device can stop the sound again.
  const start = () => {
    context ??= play(ring);
    if (context.state !== 'running') context.resume().catch(() => {});
  };
  for (const gesture of GESTURES) addEventListener(gesture, start, {capture: true, passive: true});

  return {
    ring,
    setMuted(muted) {
      Atomics.store(words, SOUND_MUTED, muted ? 1 : 0);
    },
    close() {
      for (const gesture of GESTURES) removeEventListener(gesture, start, {capture: true});
      void context?.close();
    },
  };
}

function play(ring: SharedArrayBuffer): AudioContext {
  const context = new AudioContext({sampleRate: SOUND_RATE, latencyHint: 'interactive'});
  context.audioWorklet
    .addModule(workletUrl)
    .then(() => {
      const options = {numberOfInputs: 0, outputChannelCount: [2], processorOptions: {ring}};
      const node = new AudioWorkletNode(context, 'violetos-sound', options);
      node.connect(context.destination);
      passOn(node);
    })
    .catch((error: unknown) => {
      if (context.state !== 'closed') console.error('The phone has no sound:', error);
    });
  return context;
}
