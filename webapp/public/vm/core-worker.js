/*
 * A core after the first: TinyARM's own worker for it, with a line to the page.
 * The worker that started it is inside _start() and hears nothing, so a core
 * that fails while the phone runs would only leave a frozen picture.
 */
const toStarter = self.postMessage.bind(self);
let page;

self.postMessage = message => {
  if (message.type !== 'stderr') toStarter(message);
  page.postMessage(message);
};
self.addEventListener('message', ({ports}) => (page = ports[0]), {once: true});
self.addEventListener('error', ({message}) => page?.postMessage({type: 'cpu-error', detail: message}));

importScripts('./tinyarm-cpu-worker.js' + self.location.search);
