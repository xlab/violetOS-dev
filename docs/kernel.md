# Kernel, system and image

## What boots

| Part | What it is |
| --- | --- |
| Loader | VioletOS's. Checks an ECDSA P-256 signature over the kernel and the supervisor, turns the MMU on, starts the other cores through PSCI |
| Kernel | seL4 17.0.0 for AArch64, four cores, in EL1. The release archive is pinned by SHA-256; VioletOS's patches are listed in `VioletOS/kernel/sel4/aarch64` and checked by its build |
| Supervisor | The first program. Starts every service in its own address space with only the capabilities it needs, and restarts them |
| Services | Display, touch, storage, radio, audio, power and others: one process per device |
| Open Runtime | Runs programs in the Linux AArch64 format, by answering Linux's system calls. All apps use it |
| Apps | `/apps`: Home, Settings, Recorder, games, a browser, Python, and the shell and Synth added here |

It is seL4's code, not a verified seL4: VioletOS's configuration and patches are outside of what seL4's proofs cover. Its
kernel README says so in detail.

## The machine

TinyARM's `virt` machine is described in `vendor/tinyarm/docs/VIRT.md`. What VioletOS asks of it, found by reading its
sources and disassembling its loader, is in [specs/sel4-machine.md](specs/sel4-machine.md). The points that decided
most of the work:

- The kernel's boot core waits for all four cores, and the cores wait for each other in spinlocks. Each needs its own
  worker thread.
- Memory isolation depends on interrupts between cores: seL4 flushes only its own TLB and asks the others with an SGI.
- Every time limit in the system counts ticks of the virtual counter. It advances with the host's clock at 62.5 MHz.
- FPU registers are switched lazily, by trapping the first use after a thread switch.
- The disk driver retires a disk whose answer takes half a second, and asks for each 512-byte sector on its own.

## The image

| File | Loaded at | Content | Size (Brotli) |
| --- | --- | --- | --- |
| `tinyarm64.bin` | `0x48000000` | loader, kernel, supervisor and services | 8.5 MB (0.8 MB) |
| `initfs.cpio` | `0x4a000000` | apps, Python, fonts, certificates, the shell and its programs | 70 MB (17 MB) |

VioletOS calls this target `qemu64`, after the emulator it was made for. Nothing in it is specific to QEMU, and the files
are renamed where the build leaves VioletOS (`image/finish.py`).

```
VioletOS (submodule) ──► builder image: clang, CMake, Rust ──► make image ──► packs/source/built
phone/vsh ──► make vsh ──────────────────────────────────────────────────┐              │
                                                                         └► make pack ◄─┘
                                                                               │
                         R2 ◄── scripts/publish-pack.mjs ◄── packs/violetos ◄──┘ ──► make dev
```

- **Builder image** (`image/builder/Dockerfile`): every tool at a pinned version. Its tag is a hash of its folder, so it
  is built once per change and pulled everywhere else, in CI and on a developer's machine.
- **Build** (`scripts/build-image.sh`, `image/build.sh`): VioletOS's own `make qemu-image`, native on arm64. It stops when
  an app listed in `image/apps.txt` is missing.
- **Pack** (`scripts/pack.mjs`): appends the shell, the tools ([tools.md](tools.md)) and their permissions to the archive.
  The loader's signature does not cover the archive, so nothing else changes.
- **Publish** (`scripts/publish-pack.mjs`): each file goes under its hash and is cached for good; the manifest goes last.

## Common changes

| To | Do |
| --- | --- |
| Take a newer VioletOS | Move the `VioletOS` submodule, `make image pack`, `make test-shell`. Then read `docs/specs` against its changes under `services` and `targets/qemu*` |
| Change the kernel | In VioletOS (`kernel/sel4/aarch64`), then as above. `VIOLETOS_TREE=... make image` builds another checkout |
| Change the emulator | In TinyARM, by pull request to `master`. The pin here is a release tag. `make tinyarm` builds it from `TINYARM_DIR` |
| Change the shell | `phone/vsh`, then `make vsh pack` |
| Add a program | A folder in `phone/tools`, then `make tools pack` ([tools.md](tools.md)) |
| See the boot | `make native ARGS='--shot home.png'` runs it outside of the browser and keeps the logs |
