# Local development

## What you need

- Node 26 with pnpm, Zig 0.17, Python 3
- Rust with the musl target: `rustup target add aarch64-unknown-linux-musl --toolchain stable`
- Docker, for the phone's image
- Chrome or Edge

Without the tools but with Docker, `scripts/builder-image.sh --run make ...` runs a target in the image CI uses. That
installs Linux packages into `webapp/node_modules`: run `make install` before going back.

## First time

```sh
git clone --recurse-submodules https://trylle.com/xlab/violetOS-dev.git && cd violetOS-dev
make init      # builds WraithTerm, installs packages
make image     # builds the phone's image from VioletOS: minutes the first time, seconds after
make tools     # builds the programs that go beside the shell: minutes the first time
make all       # TinyARM for the browser, the phone's shell, and the pack that holds both
make dev       # http://127.0.0.1:7780
```

The dev server sets the headers a page needs to share memory (COOP, COEP) and serves `packs/` beside the site. The page
updates as you save; the phone keeps running unless the change is in the code that starts it.

## What to run after a change

| Changed | Run |
| --- | --- |
| `webapp/` | Nothing: the page updates |
| `phone/vsh` | `make vsh pack`, then restart the phone |
| `phone/tools` | `make tools pack`, then restart the phone |
| `vendor/tinyarm`, or another checkout with `TINYARM_DIR=...` | `make tinyarm`, then reload |
| `VioletOS`, or another checkout with `VIOLETOS_TREE=...` | `make image pack`, then restart the phone |
| `tunnel/`, `worker/` | See [network.md](network.md) |

## Without a browser

`scripts/native.py` boots the same image in the native TinyARM, several times faster to start and with its log in the
terminal:

```sh
make native ARGS='--shot home.png'
make native ARGS='--script "launch settings; wait 2; shot settings.png"'
make native ARGS='--shell 0 --shell-run "uname -a"'
```

## Switches in the page's address

| Switch | Effect |
| --- | --- |
| `?mock` | A picture of a phone and a pretended shell, for work on the window alone |
| `?image=NAME` | Boots `packs/NAME` |
| `?no-jit` | Interprets the phone's code: slow, but tells a fault of the translator from any other |
| `?vm-env=A=1,B=2` | Sets TinyARM's environment variables |

## Tests

```sh
make test
```

| Part | What it checks |
| --- | --- |
| `typecheck`, `test-web` | The page: types and unit tests, with the host's half against a model of the phone |
| `test-vsh` | The shell, on this computer |
| `test-pack` | The image: its archive, permissions and checksums |
| `test-shell` | A real boot in the native TinyARM, using the shell as a terminal does |

A browser test should be muted, since the phone makes sound (`agent-browser --args "--mute-audio"`). For Recorder, start
Chrome with `--use-fake-device-for-media-stream --use-fake-ui-for-media-stream`: its microphone beeps.
