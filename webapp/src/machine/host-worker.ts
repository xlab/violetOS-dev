import {collectWithCores} from '../vm/collect';
import type {ToHost} from './host/messages';
import {serveHost, type PagePort} from './host/serve';

const page = self as unknown as PagePort;

// An error in one pane's or socket's event must not take the phone down.
const report = (what: string) => page.postMessage({type: 'log', stream: 'host', text: `host: ${what}\n`});
addEventListener('error', event => {
  event.preventDefault();
  report(event.message);
});
addEventListener('unhandledrejection', event => {
  event.preventDefault();
  report(String(event.reason?.stack ?? event.reason));
});

collectWithCores();
addEventListener('message', ({data}: MessageEvent<ToHost>) => {
  if (data.type === 'attach') collectWithCores(data.ram.buffer.byteLength);
  else if (data.type === 'detach') collectWithCores();
});

serveHost(page);
