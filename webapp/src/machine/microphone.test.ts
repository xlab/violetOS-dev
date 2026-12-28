import {beforeEach, describe, expect, test, vi} from 'vitest';
import {createMicrophone} from './microphone';

vi.mock('./mic-worklet?worker&url', () => ({default: '/mic-worklet.js'}));

const flush = () => vi.advanceTimersByTimeAsync(0);

class Track {
  live = true;
  onended: (() => void) | null = null;
  stop() {
    this.live = false;
  }
}
class Stream {
  readonly track = new Track();
  getTracks = () => [this.track];
}
/** A browser: each request for the microphone waits until the test answers it. */
let requests: {constraints: MediaStreamConstraints; allow(): Stream; refuse(name: string, message?: string): void}[];
let contexts: {close: () => void; state: string; connected: string[]}[];
let moduleError: Error | null;
let problems: string[];
let log: string[];
let microphone: ReturnType<typeof createMicrophone>;

beforeEach(() => {
  vi.useFakeTimers();
  [requests, contexts, problems, log, moduleError] = [[], [], [], [], null];
  const getUserMedia = (constraints: MediaStreamConstraints) =>
    new Promise((resolve, reject) => {
      requests.push({
        constraints,
        allow() {
          const stream = new Stream();
          resolve(stream);
          return stream;
        },
        refuse: (name, message = '') => reject(new DOMException(message, name)),
      });
    });
  vi.stubGlobal('navigator', {mediaDevices: {getUserMedia}});
  vi.stubGlobal(
    'AudioContext',
    class extends EventTarget {
      state = 'running';
      connected: string[] = [];
      destination = 'speaker';
      audioWorklet = {addModule: async () => moduleError && Promise.reject(moduleError)};
      constructor() {
        super();
        contexts.push(this);
      }
      createMediaStreamSource() {
        return {connect: (node: {name: string}) => (this.connected.push(node.name), node)};
      }
      async resume() {}
      async close() {
        this.state = 'closed';
      }
    },
  );
  vi.stubGlobal(
    'AudioWorkletNode',
    class {
      readonly name: string;
      readonly port = {postMessage() {}};
      constructor(readonly context: {connected: string[]}, name: string) {
        this.name = name;
      }
      connect(to: string) {
        this.context.connected.push(to);
      }
    },
  );
  microphone = createMicrophone(
    text => problems.push(text),
    line => log.push(line),
  );
});

describe('microphone', () => {
  test('is taken while the phone listens and not a moment longer', async () => {
    expect(requests).toEqual([]);
    microphone.listen(true);
    const {track} = requests[0].allow();
    await flush();
    expect(track.live).toBe(true);
    expect(contexts[0].connected).toEqual(['violetos-microphone', 'speaker']);
    microphone.listen(false);
    expect(track.live).toBe(false);
    expect(contexts[0].state).toBe('closed');

    microphone.listen(true);
    expect(requests).toHaveLength(2);
    expect(problems.every(text => text === '')).toBe(true);
  });

  test('that comes after the phone gave up is let go at once', async () => {
    microphone.listen(true);
    microphone.listen(false);
    const {track} = requests[0].allow();
    await flush();
    expect(track.live).toBe(false);
    expect(contexts).toEqual([]);
  });

  test('is asked for once, however often the phone changes its mind before the answer', async () => {
    for (const on of [true, false, true, false, true]) microphone.listen(on);
    expect(requests).toHaveLength(1);
    const {track} = requests[0].allow();
    await flush();
    expect(track.live).toBe(true);
    microphone.listen(false);
    expect(track.live).toBe(false);
  });

  test('says so while the browser waits for an answer', async () => {
    microphone.listen(true);
    await vi.advanceTimersByTimeAsync(1000);
    expect(problems).toEqual([expect.stringContaining('Your browser asks')]);
    requests[0].allow();
    await flush();
    expect(problems.at(-1)).toBe('');
  });

  test.each([
    ['NotAllowedError', 'Permission denied', 'Allow the microphone for this page'],
    ['NotAllowedError', 'Permission denied by system', 'in the system’s settings'],
    ['NotFoundError', '', 'there is no microphone'],
    ['NotReadableError', '', 'Close other programs'],
    ['OverconstrainedError', 'odd', 'odd'],
  ])('%s (%s) says what to do, until the phone stops', async (name, message, text) => {
    microphone.listen(true);
    requests[0].refuse(name, message);
    await flush();
    expect(problems).toEqual([expect.stringContaining(text)]);
    expect(log).toEqual([expect.stringContaining(name)]);
    await vi.advanceTimersByTimeAsync(5000);
    expect(problems).toHaveLength(1);
    microphone.listen(false);
    expect(problems.at(-1)).toBe('');
    microphone.listen(true);
    expect(requests).toHaveLength(2);
  });

  test('a browser without microphones is told apart', async () => {
    vi.stubGlobal('navigator', {});
    microphone.listen(true);
    await flush();
    expect(problems).toEqual([expect.stringContaining('This browser gives the page no microphone')]);
  });

  test('one that goes away, or a worklet that does not load, frees everything', async () => {
    microphone.listen(true);
    const first = requests[0].allow().track;
    await flush();
    first.onended!();
    expect(problems.at(-1)).toContain('went away');
    expect(contexts[0].state).toBe('closed');

    microphone.listen(false);
    moduleError = new TypeError('not found');
    microphone.listen(true);
    const second = requests[1].allow().track;
    await flush();
    expect(second.live).toBe(false);
    expect(problems.at(-1)).toContain('didn’t start: not found');
  });
});
