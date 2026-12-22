import {DurableObject} from 'cloudflare:workers';
import {clientOf, originAllowed, regionOf} from './policy';

const PORT = 8080;
/** How long an unused container stays up. The next connection after that waits for a start, 1 to 3 seconds. */
const SLEEP_AFTER_MS = 5 * 60_000;
const CHECK_EVERY_MS = 60_000;
const START_TIMEOUT_MS = 20_000;

/** The container's GET /status. */
interface Status {
  open: number;
  day: string;
  bytes: number;
}

/** Holds one container. The container has all limits, and nothing of it is kept here but the day's bytes. */
export class Tunnel extends DurableObject<Env> {
  /** Settled while the container answers, as far as this object knows. */
  #ready: Promise<void> | null = null;

  async fetch(outer: Request): Promise<Response> {
    const container = this.#container;
    const url = new URL(outer.url);
    // Cloudflare refuses https to a container; the way there is private anyway.
    url.protocol = 'http:';
    const request = new Request(url, outer);
    for (let attempt = 1; ; attempt++) {
      if (!container.running) this.#ready = null;
      this.#ready ??= this.#start(url.hostname);
      try {
        await this.#ready;
        // The socket is passed on as it is. Taking it with accept() would read it as fast as it comes, whether the
        // other side takes it or not, and hold all that in memory.
        const response = await container.getTcpPort(PORT).fetch(request);
        if ((await this.ctx.storage.getAlarm()) === null) await this.ctx.storage.setAlarm(Date.now() + CHECK_EVERY_MS);
        return response;
      } catch (error) {
        // The container may have stopped a moment ago. An upgrade has no body, so it can be sent again.
        this.#ready = null;
        if (attempt === 2) {
          console.error('the container does not answer', error instanceof Error ? error.message : error);
          return new Response('the tunnel does not start', {status: 503});
        }
      }
    }
  }

  /**
   * Runs every minute while there are connections. That keeps this object awake, and the container with it: whether a
   * socket that only passes through would do so is not promised anywhere.
   */
  async alarm(): Promise<void> {
    if (!this.#container.running) return;
    // A busy container may answer late, and has connections then.
    const status = await this.#status().catch(() => null);
    if (status) this.ctx.storage.kv.put('carried', {day: status.day, bytes: status.bytes});
    if (status?.open !== 0) await this.ctx.storage.setAlarm(Date.now() + CHECK_EVERY_MS);
  }

  async #start(ownName: string): Promise<void> {
    const container = this.#container;
    const image = container.images.tunnel;
    // A deployment restarts this object but not the container. The restart has cut every connection, so nothing is lost
    // by going to the new image now.
    if (container.running) {
      const running = await container.inspect();
      if (running?.image && running.image !== image) await container.destroy();
    }
    if (!container.running) {
      const carried = this.ctx.storage.kv.get<{day: string; bytes: number}>('carried');
      container.start({
        image,
        instance: 'lite',
        enableInternet: true,
        env: {
          OWN_NAME: ownName,
          DAY_GIB: this.env.DAY_GIB,
          DAY: carried?.day ?? '',
          DAY_BYTES: String(carried?.bytes ?? 0),
        },
      });
    }
    await container.setInactivityTimeout(SLEEP_AFTER_MS);
    const deadline = Date.now() + START_TIMEOUT_MS;
    for (;;) {
      try {
        await this.#status();
        return;
      } catch (error) {
        if (Date.now() > deadline) {
          await container.destroy();
          throw error;
        }
        await new Promise(resolve => setTimeout(resolve, 100));
      }
    }
  }

  async #status(): Promise<Status> {
    const response = await this.#container.getTcpPort(PORT).fetch('http://tunnel/status', {signal: AbortSignal.timeout(2000)});
    if (!response.ok) throw new Error(`status ${response.status}`);
    return response.json();
  }

  get #container(): Container {
    if (!this.ctx.container) throw new Error('this Durable Object has no container');
    return this.ctx.container;
  }
}

export default {
  async fetch(request: Request, env: Env): Promise<Response> {
    const url = new URL(request.url);
    switch (url.pathname) {
      case '/':
        return Response.redirect(env.SITE, 302);
      case '/health':
        // The Worker alone: a monitor must not keep a container awake.
        return Response.json({ok: true, service: 'violetos-net'}, {headers: {'Cache-Control': 'no-store'}});
      case '/tcp':
        return connect(request, url, env);
      default:
        return new Response('not found', {status: 404});
    }
  },
} satisfies ExportedHandler<Env>;

async function connect(request: Request, url: URL, env: Env): Promise<Response> {
  if (request.headers.get('Upgrade')?.toLowerCase() !== 'websocket') {
    return new Response('this is for WebSockets', {status: 426, headers: {Upgrade: 'websocket'}});
  }
  if (!originAllowed(request.headers.get('Origin'), env.ALLOWED_ORIGINS)) {
    return new Response('not from this page', {status: 403});
  }
  const client = clientOf(request.headers.get('CF-Connecting-IP'));
  if (!client) return new Response('who is asking?', {status: 400});
  const {success} = await env.CONNECTS.limit({key: client});
  if (!success) return new Response('busy', {status: 429});

  // Nothing of what the client sent goes on but this, so it cannot pass for another client.
  const headers = new Headers({Upgrade: 'websocket', 'X-Client': client});
  const protocol = request.headers.get('Sec-WebSocket-Protocol');
  if (protocol) headers.set('Sec-WebSocket-Protocol', protocol);
  const {name, locationHint} = regionOf(request.cf?.continent as string | undefined);
  return env.TUNNEL.getByName(name, {locationHint}).fetch(new Request(url, {headers}));
}
