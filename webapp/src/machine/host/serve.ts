import {Host} from './host';
import type {FromHost, ToHost} from './messages';

/** The worker's global scope, or one end of a MessageChannel. */
export interface PagePort {
  postMessage(message: FromHost): void;
  onmessage: ((event: MessageEvent<ToHost>) => void) | null;
}

/**
 * Runs the host on this thread. While a phone is attached the thread sleeps in
 * Atomics.wait, which the page can end by ringing the bell. Between sleeps it lets the
 * browser deliver messages. While the page is hidden macOS lets every timed sleep,
 * these and the VM's, take about 100 ms.
 */
export function serveHost(page: PagePort): void {
  let host: Host | null = null;
  let bell = new Int32Array(new SharedArrayBuffer(4));
  let looping = false;
  const turn = createTurn();

  async function loop(host: Host): Promise<void> {
    looping = true;
    while (host.running) {
      // Read before the messages: a ring after this point makes the wait return at once.
      const rung = Atomics.load(bell, 0);
      await turn();
      Atomics.wait(bell, 0, rung, host.pass(performance.now()));
    }
    looping = false;
  }

  page.onmessage = ({data: message}) => {
    try {
      if (message.type === 'init') {
        bell = new Int32Array(message.bell);
        host = new Host(message, answer => page.postMessage(answer));
        return;
      }
      if (!host) throw new Error('no init message');
      host.handle(message);
      if (host.running && !looping) loop(host).catch(broken);
    } catch (error) {
      broken(error);
    }
  };

  function broken(error: unknown): void {
    page.postMessage({type: 'broken', message: error instanceof Error ? error.message : String(error)});
  }
}

/** One trip through the event loop, without the delay of setTimeout. */
function createTurn(): () => Promise<void> {
  const {port1, port2} = new MessageChannel();
  let done = () => {};
  port1.onmessage = () => done();
  return () =>
    new Promise(resolve => {
      done = resolve;
      port2.postMessage(null);
    });
}
