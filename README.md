# VioletOS on the web

**Live at [violetos.dev](https://violetos.dev).** Use a current Chrome or Edge. On a phone, open **Phone** at the
bottom and pull the tab on the right edge: VioletOS fills the display.

VioletOS, the seL4 phone OS, booted in a browser tab. The page looks and works like Violet Agent for Mac: the phone
sits on the right with its buttons, touch, sound and microphone, and the middle holds the chat and terminal panes that
run a shell on the phone itself. The phone is a four-core AArch64 machine emulated by
[TinyARM](https://trylle.com/xlab/tinyarm), the fastest and most correct AArch64 WebAssembly JIT emulator, in place of the
QEMU the Mac app starts. It runs in the page: servers only deliver files and forward its connections to the internet.

![The page: chat and terminal panes on the left, the phone on the right](docs/images/preview.webp)

The page is built on Microterm's: the same TinyARM and [WraithTerm](https://wraithterm.com), another machine and
another operating system.

## Run it

Needs Zig 0.17, Node 26 with pnpm, Rust with the musl target, Python 3, and Docker for the phone's image.

```sh
rustup target add aarch64-unknown-linux-musl --toolchain stable
make init      # clones TinyARM, WraithTerm and VioletOS where missing, builds WraithTerm, installs packages
make image     # builds the phone's image from VioletOS in Docker: minutes the first time, seconds after
make tools     # builds the programs that go beside the phone's shell, in Docker: minutes the first time
make all       # TinyARM for the browser, the phone's shell, and the pack that holds both
make dev       # http://127.0.0.1:7780
```

The first load reads 79 MB; the phone reaches Home a few seconds later.

`make image` takes the sources from `VioletOS`, or from `VIOLETOS_TREE=...`. All its tools are in a builder image that
`scripts/builder-image.sh` pulls or, where the registry gives none, builds.

`make source` is the shortcut without Docker: it copies the image out of an installed Violet Agent.app. `make pack` uses
that copy only while there is no `packs/source/built`.

## What is where

| Path | What it is |
| --- | --- |
| `webapp/src/app` | The window: sidebar, home page, chat, pages |
| `webapp/src/phone` | The phone panel: screen (WebGPU, WebGL or 2D canvas), side keys, menus, log |
| `webapp/src/terminal` | Terminal panes on WraithTerm |
| `webapp/src/machine` | The machine as the page sees it (`types.ts`), its controller, sound output, the microphone, and a mock |
| `webapp/src/machine/host` | The host's half of the phone's protocols: touch, commands, power, clock, sound, network, shell |
| `webapp/src/vm`, `webapp/public/vm` | Starting TinyARM: the machine's config, the disk in OPFS, the VM worker |
| `webapp/public/licenses.txt` | The licences of the other projects in the site. The phone's image brings its own |
| `phone/vsh` | The shell that runs on the phone, `/apps/vsh/main`, in Rust |
| `phone/tools` | Recipes for the programs beside it: `fx`, a coding agent, `toybox`, GNU `bash` and `htop`, and for `synth`, an app on Home ([docs/tools.md](docs/tools.md)) |
| `image` | Building the phone's image: the builder image with the tools, the build in it, the apps it must have |
| `scripts/pack.mjs` | Puts the shell, the tools and Synth into the image and writes `packs/violetos` |
| `scripts/native.py` | The same phone in the native TinyARM, for work without a browser |
| `worker`, `tunnel` | The service that opens the phone's TCP connections: a Cloudflare Worker, and the Go program behind it ([docs/network.md](docs/network.md)) |
| `docs/specs` | What the image needs from its machine and its host, read out of the sources and the binary |
| `VioletOS`, `vendor/*` | Checkouts of their own, not part of this repository |

## How it fits together

```
 page ── phone panel ── framebuffer (720x1600), touch ring, command ring ─┐
   │                                                                      ├─ shared WebAssembly memory = the phone's RAM
   ├── host worker ── clock, power, log, network relay, shell hub ────────┤
   │                                                                      │
   └── terminal panes ── shell hub ── TCP in the phone ── /apps/vsh       │
                                                                          │
 VM worker + 3 CPU workers ── TinyARM: GICv3, timers, PSCI, virtio-mmio ──┘
```

The Mac app talks to QEMU through words in guest RAM. The page does the same through the shared memory, so the phone's
image is unchanged but for the shell, the tools and Synth, which are added to it. `/apps/vsh` dials `shell.violet:7681`, a name only the page's own network
relay answers, and one connection carries every pane.

The machine itself is TinyARM's `virt` profile: see
[VIRT.md](https://trylle.com/xlab/tinyarm/blob/master/docs/VIRT.md). TinyARM is compared with Graviton processors instruction
by instruction: [the findings](https://trylle.com/xlab/tinyarm/blob/master/docs/isa-diff/FINDINGS.md).

## Check it

```sh
make test      # types, unit tests, the shell's tests, the pack, and the shell on a native boot
make native ARGS='--shot home.png --script "tap 360 800; shot tapped.png"'
```

A Chrome started with `--use-fake-device-for-media-stream --use-fake-ui-for-media-stream` has a microphone that beeps, for
the phone's Recorder.

`?mock` in the page's address swaps the phone for a fake one, for work on the window alone.

## Hosting

`make build` writes a static site to `webapp/dist`. Serve `packs/violetos` beside it at `/packs/violetos/`, or elsewhere and
build with `VITE_PACKS_BASE_URL`. The page shares memory between threads, so every response needs two headers:
[docs/deploy-cloudflare.md](docs/deploy-cloudflare.md) has them, and how violetos.dev is deployed.

## Documentation

| Document | About |
| --- | --- |
| [architecture.md](docs/architecture.md) | The parts and how they work together |
| [kernel.md](docs/kernel.md) | seL4, VioletOS, the machine, and how the image is built |
| [tools.md](docs/tools.md) | Adding programs to the image, and what a Linux program finds there |
| [local-dev.md](docs/local-dev.md) | Building, running and testing here |
| [network.md](docs/network.md) | How the phone reaches the internet, and its limits |
| [deploy-cloudflare.md](docs/deploy-cloudflare.md) | The deployment and the CI workflows |
| [specs](docs/specs) | Every protocol, down to the byte |

## Limits

- A browser tab cannot open TCP connections. The phone's go through a service of its own, with limits, when the page is built
  with `VITE_TUNNEL_URL` ([docs/network.md](docs/network.md)). Without it the phone reaches only what the page answers: the
  clock and the shell. There is no UDP, nothing can connect to the phone, and of the programs started in the shell only those in
  `/apps/vsh` have the network.
- There is no language model behind the chat. What you type runs in the phone's shell, or goes into a prompt for a coding
  agent of yours.
- The phone's disk lives in the browser (OPFS). Clearing site data erases it.
- Not here from the Mac app: building and installing apps, attachments and voice, syncing with a real phone, downloadable
  games, the leaderboard.

## Licence

[Apache License 2.0](LICENSE). What comes from other projects keeps its own licence: the VioletOS artwork and texts, the
fonts and the libraries are listed in [licenses.txt](webapp/public/licenses.txt), and each submodule brings its own.
