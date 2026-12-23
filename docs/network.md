# The phone's network

A page in a browser cannot open TCP connections. The phone's go through a small service: each connection is one WebSocket
from the page, and the service opens the TCP connection behind it.

```
 phone ── page ── WebSocket ── Worker (worker/) ── container (tunnel/) ── TCP ── the internet
```

The Worker on Cloudflare checks which page is asking, finds the visitor's address and passes the WebSocket on. The Go
program in the container looks the name up, decides whether to connect, and carries the bytes. TLS runs in the phone, so the
service sees where an HTTPS connection goes but not what is in it. Plain HTTP it could read, as any network on the way could.

The page uses the service whose address it was built with, `VITE_TUNNEL_URL`. Without one, the phone reaches only what the
page answers itself: names under `.violet`, and the time. There is no UDP but the clock's, and nothing can connect *to* the
phone. Of the programs started in the shell only those in `/apps/vsh` have the network ([tools.md](tools.md)): the phone
gives that permission to an app's folder, so Python has none.

## Protocol

```
wss://net.example.com/tcp?host=NAME_OR_ADDRESS&port=PORT
```

A binary message is data. An empty one says that its sender has no more to send; the other direction stays open. The
service closes the WebSocket when both have ended.

With the subprotocol `violet-tcp`, which the page uses, text messages are about the connection:

- The WebSocket opens at once, and the service's first message says what became of the TCP connection: `open`, or one of the
  words below, and then the WebSocket closes. A browser opens one WebSocket to a server at a time, so otherwise a host that
  does not answer would hold up all others.
- The page sends how many bytes the phone has read since it last said so, as a decimal number. The service sends at most
  1 MiB beyond that. A browser takes in whatever comes, so without this a slow reader would fill its memory.
- After 45 seconds of silence the service sends an empty text, because proxies cut connections that seem dead.

Without the subprotocol the WebSocket opens when the TCP connection does. If that fails, the upgrade fails with the HTTP
status, and there are no text messages.

| Word | HTTP | Meaning | What the phone's program gets |
| --- | --- | --- | --- |
| `no-name` | 502 | There is no such name | `ENOENT` |
| `refused` | 502 | The other side refused | `ECONNREFUSED` |
| `timeout` | 504 | No answer in 10 seconds | `ETIMEDOUT` |
| `unreachable` | 502 | Any other failure | `EHOSTUNREACH` |
| `forbidden` | 403 | The service does not connect there | `EACCES` |
| `busy` | 429 | A limit is reached | `ECONNREFUSED` |

Close codes: 1000 when both sides ended, 1001 when the service restarts, 1008 when a limit ended the connection, 1009 for a
message that is too large, 1011 when the connection broke. The reason is in words. A connection that was cut is an error
for both ends (`ECONNRESET` in the phone, a reset for the other side), never an end that looks complete.

## What it refuses

- **Addresses** that are not public: private, loopback, link-local (with the metadata services of clouds), carrier-grade NAT,
  multicast, documentation, benchmark and reserved ones, and the container's own. The same in IPv6, where only `2000::/3` is
  allowed, without Teredo, 6to4 and documentation; IPv4 written as IPv6 counts as IPv4. The check is on the address that the
  socket connects to, after the name was looked up, so a name that points inside does not help.
- **Names** of local networks (`.local`, `.internal`, `.lan`, `.home.arpa` and the like), names of one word, the service's
  own name, and addresses in old spellings such as `127.1`.
- **Ports** of mail (25, 465, 587, 2525), telnet, Windows shares and RPC, databases, printers, remote desktops, remote
  control of Docker, Android and routers, BitTorrent, and the amplifiers of old (echo, chargen). The list is in
  `tunnel/guard.go`.
- **Pages** other than those in `ALLOWED_ORIGINS`. This keeps other sites from using the service through their visitors.
  A program can send any `Origin` it likes: against that there are only the limits.

## Limits

| | One visitor | Everybody, in one container |
| --- | --- | --- |
| Open connections | 40 | 400 |
| New connections | 120 at once, then 2 a second | 300 at once, then 50 a second |
| Bytes, both ways together | 4 MiB a second; after 1 GiB, 64 KiB a second | 20 GiB a day (UTC) |

A visitor is an IPv4 address or an IPv6 /64. An SSH connection counts as 12 new ones and a failed connection as 4, which
makes guessing passwords and looking for open ports slow. A connection ends after 10 minutes without a byte, and after
6 hours in any case. A message from the page may have 64 KiB. Each direction is read only as fast as the other side takes
it, with about 128 KiB of socket buffers.

Before all that, the Worker lets one visitor open about 240 connections a minute, so that a flood does not wake the
container.

There is one container for each of three regions: Europe with Africa, Asia with Oceania, the Americas. It is the smallest
size (`lite`), starts with the first connection, which waits for it a few seconds, and stops 5 minutes after the last. The
counts per visitor are in its memory and go with it; the bytes of the day are handed on.

A deployment, or a container that stops, cuts the open connections. A TCP connection cannot move, so the phone's programs get
an error and connect again.

## What it logs

- Once a minute, if there was anything: how many visitors, open, new and refused connections, and the bytes of the day.
- A visitor who runs into a limit or asks for something forbidden: the address, the reason and, if forbidden, the port.
  At most once a minute for each reason.
- Failures of the service itself.

No name or address that somebody connected to, and nothing that was sent. The Worker's request logs are off, because the
destination is in the URL. Whoever runs the service can still watch requests live with `wrangler tail`.

## Run it here

With Go 1.27, in two terminals:

```sh
make tunnel                                            # the Go program alone, on 127.0.0.1:7781
make dev VITE_TUNNEL_URL=ws://127.0.0.1:7781/tcp
```

`DEV_ORIGINS`, which `make tunnel` sets, makes the program check the page itself and count by the address of the peer.
Without that it trusts the header `X-Client`, so only the Worker, or a proxy that sets the header, may be able to reach it.

The whole way, with Docker for the container and no account:

```sh
cd worker && pnpm install --frozen-lockfile
npx wrangler dev --ip 127.0.0.1 --port 7781 --var ALLOWED_ORIGINS:http://127.0.0.1:7780
```

There every address accepts connections, so a refused one looks like one that closes at once.

`make test-tunnel test-worker` runs the tests. `pnpm types` in `worker/` writes `worker-configuration.d.ts` again after a
change in `wrangler.jsonc`.

## Run your own

You need a zone on Cloudflare, the Workers Paid plan, and Docker. In `worker/wrangler.jsonc` change:

- `routes`: `pattern` to `net.example.com` and `zone_name` to `example.com`. The deployment makes the DNS record.
- `ALLOWED_ORIGINS`: your pages, with spaces between them, such as `https://example.com https://*.example.pages.dev`.
- `SITE`: where a visitor of `https://net.example.com/` is sent.
- `DAY_GIB`: what each of the three containers may carry in a day. It bounds what the traffic can cost, and a new value
  counts from the container's next start.

Then:

```sh
cd worker
pnpm install --frozen-lockfile
npx wrangler deploy          # builds the image, too; `wrangler login` first, or CLOUDFLARE_API_TOKEN
curl https://net.example.com/health
```

and build the page with `VITE_TUNNEL_URL=wss://net.example.com/tcp`. `/health` answers without waking a container.
