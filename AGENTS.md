# AGENTS.md

VioletOS (seL4) booted by TinyARM in a web page that looks like Violet Agent for Mac. `README.md` says what is where.

## Rules

1. `VioletOS/` and `vendor/*` are separate git checkouts, ignored here. Never commit their files to this repository.
   TinyARM changes go to its `f/virt` branch; `docs/VIRT.md` there describes the machine. VioletOS's `AGENTS.md` forbids editing the
   primary checkout: use a worktree.
2. The phone's image stays unmodified except for `/apps/vsh`. Fix the host's half or TinyARM, not the image.
3. A protocol's facts are in `docs/specs`. When the phone disagrees with a spec, the phone is right: fix the spec too.
4. Every page that boots the phone needs cross-origin isolation (COOP `same-origin`, COEP `require-corp`). Assets from
   other origins do not load.
5. Try it on the real phone, not only the mock. `scripts/native.py` boots it without a browser, but the page runs the
   WebAssembly build: finish there.
6. The page makes sound. Start test browsers muted (`agent-browser --args "--mute-audio"`).
7. Never use browser `SpeechRecognition`.
8. `packs/` is never committed or uploaded: the image is not public.

## Checks

`make test`. Single parts: `make typecheck test-web test-vsh test-pack test-shell`. After a change in `phone/vsh`: `make pack`.
After a change in `vendor/tinyarm`: `make tinyarm`, and that repository's own tests.
