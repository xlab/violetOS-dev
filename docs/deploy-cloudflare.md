# Deploying on Cloudflare

| Part | Where | Address | Workflow |
| --- | --- | --- | --- |
| The site, `webapp/dist` | Pages, project `violetos` | `violetos.dev` | `deploy.yml` |
| The phone's image, `packs/violetos` | R2, bucket `violetos-images` | `cdn.violetos.dev` | `os-image.yml` |
| The network, `worker/` and `tunnel/` | Worker `violetos-net` with a container | `net.violetos.dev` | `deploy.yml` |

Another host works too. It has to send these headers with every response of the site, because browsers give shared memory
only to isolated pages:

```
Cross-Origin-Opener-Policy: same-origin
Cross-Origin-Embedder-Policy: require-corp
```

`webapp/public/_headers` does that on Pages. The image's host has to allow the site's origin (CORS).

## Setting it up once

With a zone on Cloudflare, Workers Paid and R2, and `wrangler` logged in to the right account. `example.com` stands for
the zone:

```sh
wrangler r2 bucket create violetos-images
wrangler r2 bucket domain add violetos-images --domain cdn.example.com --zone-id ZONE_ID
wrangler r2 bucket cors set violetos-images --file cors.json     # GET and HEAD, from the site or from *
wrangler pages project create violetos --production-branch main
```

Then add `example.com` as a custom domain of the Pages project. The Worker makes its own address when it is deployed;
its name, the zone and the pages it serves are in `worker/wrangler.jsonc`.

### Secrets for CI

| Secret | What it is |
| --- | --- |
| `CLOUDFLARE_ACCOUNT_ID` | The account |
| `CLOUDFLARE_API_TOKEN` | An account token with: Pages write, Workers Scripts write, Containers write, Account Settings read; Workers Routes write and Zone read for the zone; object read and write for the one bucket |

| `VIOLET_DEV_KEY_SEED` | Any long random text. The key that signs the phone's kernel is made from it, so the same sources give the same file and browsers keep it. Without it, every build has a new key |

The builder image lives in `container.cloud`. No secret is needed for that: the jobs name a bot (`bot: violetos-ci`), and
Trylle gives each of them a token of that bot that ends with the job. In another account, make a bot, install it and let
it write to the registry (`try bot create`, or the account's settings), and change its name in the workflows and
`IMAGE_REGISTRY`.

## Workflows

| Workflow | Runs on | Does |
| --- | --- | --- |
| `test.yml` | every push to main and pull request | Types, unit tests of the page, the shell and the network service |
| `builder-image.yml` | a change in `image/builder` | Builds and pushes the image with every build tool |
| `os-image.yml` | a change in VioletOS's pin, the shell, the emulator or the image's build | Builds VioletOS from source on arm64, packs it, boots it, tries the shell, uploads it to R2 |
| `deploy.yml` | a tag `v*`, or by hand | Builds and tests the site, deploys it and the network service, checks what is served |

## By hand

```sh
make image pack                         # the phone's image, from source
node scripts/publish-pack.mjs --upload  # to R2; takes the two variables above

VITE_PACKS_BASE_URL=https://cdn.example.com/packs VITE_TUNNEL_URL=wss://net.example.com/tcp make build
make deploy-site
scripts/check-site.sh https://example.com https://cdn.example.com/packs
scripts/check-net.sh https://net.example.com https://example.com
```

Only an image built from source is published, never the one out of the Mac app.

`publish-pack.mjs` stores each file under its hash, compressed, to be cached for good, and the manifest last. A phone that is
loading during an update gets the old image or the new one, never a mix. To go back, upload the older pack again.

## Costs to know

- R2 has no fee for downloads. A first visit reads about 17 MB; later ones only the manifest.
- The container sleeps when nobody uses the network, and has daily and per-visitor limits ([network.md](network.md)).

## Sources under the GPL

The phone's kernel, GNU bash and htop are under the GPL, so their exact sources are offered beside the image, at
`https://cdn.violetos.dev/sources/NAME.tar.gz`. The image's `THIRD_PARTY_NOTICES.txt` begins with the addresses; the page links to
it in Settings, About, "Licences of the phone’s image". `os-image.yml` makes the archives in the same run as the programs and uploads them
first. Do not delete one as long as somebody may still have an image that names it. For a bucket of your own set `SOURCES_URL` when you pack.
