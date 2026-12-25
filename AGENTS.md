# AGENTS.md

VioletOS (seL4) booted by TinyARM in a web page that looks like Violet Agent for Mac. `README.md` says what is where.

## Rules

1. `VioletOS/` and `vendor/*` are submodules: a change goes to their own repository first, then the pin moves here. TinyARM
   changes go to its `master` by pull request, and the pin is a release tag; `docs/VIRT.md` there describes the machine.
   WraithTerm is pinned to a release tag of the VibeDuo fork. VioletOS is pinned to a commit of the branch
   `violetos-dev` of the fork `xlab/VioletOS`. That is the fork's `unix-tools`, which pull request 377 offers to VioletOS,
   and the changes that only a phone in a web page needs: these stay out of the pull request. To take in VioletOS's `main`,
   merge it into `unix-tools`, then `unix-tools` into `violetos-dev`. VioletOS's `AGENTS.md` forbids editing the primary
   checkout: use a worktree.
2. Nothing in the phone's image is changed. `scripts/pack.mjs` only adds: `/apps/vsh`, with the shell and the programs of
   `phone/tools`, `/bin/sh`, `/bin/bash` and `/etc/passwd`, which lead to that shell, and `/apps/synth`, an app whose recipe
   is there too, with its title for Home and its own permissions. Fix the host's half, TinyARM or VioletOS itself, not its
   files.
3. A protocol's facts are in `docs/specs`. When the phone disagrees with a spec, the phone is right: fix the spec too.
4. Every page that boots the phone needs cross-origin isolation (COOP `same-origin`, COEP `require-corp`). Assets from
   other origins do not load.
5. Try it on the real phone, not only the mock. `scripts/native.py` boots it without a browser, but the page runs the
   WebAssembly build: finish there.
6. The page makes sound. Start test browsers muted (`agent-browser --args "--mute-audio"`).
7. Never use browser `SpeechRecognition`.
8. `packs/` is never committed. Only `scripts/publish-pack.mjs` uploads it, and only an image built from source.

## Checks

`make test`. Single parts: `make typecheck test-web test-vsh test-pack test-tunnel test-worker test-shell`.

| After a change in | Run |
| --- | --- |
| `phone/vsh` | `make vsh pack` |
| `phone/tools` | `make tools pack test-shell` |
| the `VioletOS` pin | `make image pack test-shell` |
| `vendor/tinyarm` | `make tinyarm test-shell`, and that repository's own tests |
| `tunnel`, `worker` | `make test-tunnel test-worker` |
