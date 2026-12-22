import {beforeEach, describe, expect, it, vi} from 'vitest';

vi.mock('cloudflare:workers', () => ({
  DurableObject: class {
    ctx: unknown;
    env: unknown;
    constructor(ctx: unknown, env: unknown) {
      this.ctx = ctx;
      this.env = env;
    }
  },
}));

const {default: worker, Tunnel} = await import('./index');

const upgrade = (headers: Record<string, string> = {}, path = '/tcp?host=example.com&port=443') =>
  new Request(`https://net.example.com${path}`, {
    headers: {Upgrade: 'websocket', Origin: 'https://example.com', 'CF-Connecting-IP': '192.0.2.7', ...headers},
  });

describe('the Worker', () => {
  const forwarded: {name: string; request: Request}[] = [];
  const limit = vi.fn(async (_: {key: string}) => ({success: true}));
  const env = {
    ALLOWED_ORIGINS: 'https://example.com',
    SITE: 'https://example.com',
    CONNECTS: {limit},
    TUNNEL: {
      getByName: (name: string) => ({
        fetch: async (request: Request) => {
          forwarded.push({name, request});
          return new Response('from the container');
        },
      }),
    },
  } as unknown as Env;
  const ask = (request: Request) => worker.fetch(request, env);

  beforeEach(() => {
    forwarded.length = 0;
    limit.mockClear();
  });

  it('passes on an upgrade, with the address that Cloudflare saw and nothing else of the client', async () => {
    const request = upgrade({
      'X-Client': '198.51.100.1',
      'X-Forwarded-For': '198.51.100.1',
      Cookie: 'a=b',
      'Sec-WebSocket-Protocol': 'violet-tcp',
      'Sec-WebSocket-Extensions': 'permessage-deflate',
    });
    expect(await (await ask(request)).text()).toBe('from the container');
    const [{name, request: sent}] = forwarded;
    expect(name).toBe('america');
    expect(sent.url).toBe('https://net.example.com/tcp?host=example.com&port=443');
    expect(Object.fromEntries(sent.headers)).toEqual({
      upgrade: 'websocket',
      'x-client': '192.0.2.7',
      'sec-websocket-protocol': 'violet-tcp',
    });
    expect(limit).toHaveBeenCalledWith({key: '192.0.2.7'});
  });

  it('refuses before a container wakes up', async () => {
    const status = async (request: Request) => (await ask(request)).status;
    expect(await status(new Request('https://net.example.com/tcp?host=example.com&port=443'))).toBe(426);
    expect(await status(upgrade({Origin: 'https://evil.example'}))).toBe(403);
    expect(await status(new Request('https://net.example.com/tcp', {headers: {Upgrade: 'websocket'}}))).toBe(403);
    expect(await status(upgrade({'CF-Connecting-IP': ''}))).toBe(400);
    expect(limit).not.toHaveBeenCalled();
    limit.mockResolvedValueOnce({success: false});
    expect(await status(upgrade())).toBe(429);
    expect(await status(upgrade({}, '/status'))).toBe(404);
    expect(forwarded).toEqual([]);
  });

  it('answers a monitor, and sends a visitor to the site', async () => {
    expect(await (await ask(new Request('https://net.example.com/health'))).json()).toMatchObject({ok: true});
    const home = await ask(new Request('https://net.example.com/'));
    expect([home.status, home.headers.get('Location')]).toEqual([302, 'https://example.com/']);
    expect(forwarded).toEqual([]);
  });
});

describe('the Durable Object', () => {
  /** A container that a test plays, with what was done to it. */
  function rig() {
    const did: string[] = [];
    const kept = new Map<string, unknown>();
    let alarm: number | null = null;
    const container = {
      running: false,
      images: {tunnel: 'registry/tunnel@new'},
      image: '',
      answers: true,
      status: {open: 1, day: '2026-12-22', bytes: 5},
      env: {} as Record<string, string>,
      start({image, env}: {image: string; env: Record<string, string>}) {
        did.push('start');
        Object.assign(container, {running: true, image, env});
      },
      async destroy() {
        did.push('destroy');
        container.running = false;
      },
      inspect: async () => ({image: container.image, labels: {}}),
      setInactivityTimeout: async () => {},
      getTcpPort: () => ({
        async fetch(to: string | Request) {
          if (new URL(typeof to === 'string' ? to : to.url).protocol !== 'http:') throw new Error('Connecting to a container using HTTPS is not currently supported');
          if (!container.running || !container.answers) throw new Error('connection refused');
          if (to === 'http://tunnel/status') return Response.json(container.status);
          did.push('connect');
          return new Response('tunnel');
        },
      }),
    };
    const ctx = {
      container,
      storage: {
        kv: {get: (key: string) => kept.get(key), put: (key: string, value: unknown) => void kept.set(key, value)},
        getAlarm: async () => alarm,
        setAlarm: async (at: number) => void (alarm = at),
      },
    };
    const tunnel = () => new Tunnel(ctx as unknown as DurableObjectState, {DAY_GIB: '20'} as Env);
    const ring = (object: InstanceType<typeof Tunnel>) => {
      alarm = null;
      return object.alarm();
    };
    return {container, did, tunnel, ring, alarm: () => alarm};
  }

  it('starts the container for the first connections and uses it for the next', async () => {
    const {container, did, tunnel, alarm} = rig();
    const object = tunnel();
    const answers = await Promise.all([object.fetch(upgrade()), object.fetch(upgrade())]);
    expect(answers.map(answer => answer.status)).toEqual([200, 200]);
    await object.fetch(upgrade());
    expect(did).toEqual(['start', 'connect', 'connect', 'connect']);
    expect(container.env).toEqual({OWN_NAME: 'net.example.com', DAY_GIB: '20', DAY: '', DAY_BYTES: '0'});
    expect(alarm()).toBeGreaterThan(Date.now());
  });

  it('starts it again when it has gone', async () => {
    const {container, did, tunnel} = rig();
    const object = tunnel();
    await object.fetch(upgrade());
    container.running = false;
    expect((await object.fetch(upgrade())).status).toBe(200);
    expect(did).toEqual(['start', 'connect', 'start', 'connect']);
  });

  it('sends the upgrade again when the container went away under it', async () => {
    const {container, did, tunnel} = rig();
    const object = tunnel();
    await object.fetch(upgrade());
    const {getTcpPort} = container;
    container.getTcpPort = () => {
      container.getTcpPort = getTcpPort;
      container.running = false;
      return getTcpPort();
    };
    expect((await object.fetch(upgrade())).status).toBe(200);
    expect(did).toEqual(['start', 'connect', 'start', 'connect']);
  });

  it('replaces a container of another image, and keeps one of the same', async () => {
    const {container, did, tunnel} = rig();
    await tunnel().fetch(upgrade());
    await tunnel().fetch(upgrade());
    expect(did).toEqual(['start', 'connect', 'connect']);
    container.images.tunnel = 'registry/tunnel@newer';
    await tunnel().fetch(upgrade());
    expect(did.slice(3)).toEqual(['destroy', 'start', 'connect']);
    expect(container.image).toBe('registry/tunnel@newer');
  });

  it('looks after the container while it has connections, and hands on the bytes of the day', async () => {
    const {container, tunnel, ring, alarm} = rig();
    const object = tunnel();
    await object.fetch(upgrade());
    await ring(object);
    expect(alarm()).not.toBeNull();
    container.answers = false;
    await ring(object);
    expect(alarm()).not.toBeNull();
    container.answers = true;
    container.status = {open: 0, day: '2026-12-22', bytes: 77};
    await ring(object);
    expect(alarm()).toBeNull();
    container.running = false;
    await ring(object);
    expect(alarm()).toBeNull();
    await object.fetch(upgrade());
    expect(container.env).toMatchObject({DAY: '2026-12-22', DAY_BYTES: '77'});
  });

  it('gives up on a container that does not answer', async () => {
    vi.useFakeTimers();
    vi.spyOn(console, 'error').mockImplementation(() => {});
    const {container, did, tunnel} = rig();
    container.answers = false;
    const answer = tunnel().fetch(upgrade());
    await vi.advanceTimersByTimeAsync(60_000);
    expect((await answer).status).toBe(503);
    expect(did).toEqual(['start', 'destroy', 'start', 'destroy']);
    vi.useRealTimers();
  });
});
