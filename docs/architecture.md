# Architecture

A web page boots VioletOS, an operating system for phones on the seL4 microkernel, and puts its screen, buttons, sound and
shell in a window. Everything runs in the browser. Servers only deliver files and, because a page cannot open TCP
connections, forward the phone's network traffic.

```
┌─────────────────────────────────────────────────────────────────────────────┐
│ Browser tab, cross-origin isolated (COOP + COEP)                            │
│                                                                             │
│  Page (React)                          Host worker                          │
│   ├── phone panel: WebGPU screen,       ├── commands, touch, power, clock   │
│   │   touch, keys, sound, microphone    ├── log, telemetry                  │
│   └── chat and terminal panes ─────────►├── shell hub: one link, many panes │
│        (WraithTerm)                     └── network relay ──────────┐       │
│            │                                   │                    │       │
│            └──── shared WebAssembly memory ────┤ = the phone's RAM  │       │
│                                                │                    │       │
│  4 CPU workers: TinyARM (Wasm) translates the phone's AArch64 code  │       │
│   to WebAssembly while it runs; GICv3, timers, UART, virtio         │       │
│            │                                                        │       │
│            └── the phone's disk ──► OPFS, the browser's file store  │       │
└────────────┬────────────────────────────────────────────────────────┼───────┘
             │ HTTPS                                                  │ WebSocket
             ▼                                                        ▼
   Pages: the site    R2: the phone's image              Worker + Container: TCP
```

## The phone

[TinyARM](https://trylle.com/xlab/tinyarm), the fastest and most correct AArch64 WebAssembly JIT emulator, runs the phone.
The machine is QEMU's `virt` board as TinyARM implements it: four Cortex-A53 cores, 1 GiB of RAM, a GICv3, a UART, a
clock and virtio disks. The operating system is VioletOS's own emulator target, built from its sources. A shell with its
programs and one app, Synth, are added ([tools.md](tools.md)). [kernel.md](kernel.md) describes both.

## The host's half

An emulator for VioletOS has to do more than run it. The phone expects a *host* that shares memory with it, as the Mac app
and QEMU do: the framebuffer, touch reports, commands ("open this app", "set the volume"), battery and power key, sound,
wall clock and all network sockets are rings and words at fixed physical addresses. The phone's RAM is one
`SharedArrayBuffer`, so the page reads and writes them directly, with no copies between processes and no protocol on top.

- **Screen.** The phone draws 720 × 1600 pixels into its RAM and changes a word when it has drawn. The panel uploads the
  changed rows to a texture (WebGPU, else WebGL, else a 2D canvas).
- **Sound.** Playback and the microphone are sample rings between the phone and audio worklets.
- **Host worker.** Everything that must go on while the page is busy: `webapp/src/machine/host`.
- **Safari.** It frees code that TinyARM has replaced only when every thread of the page has collected its garbage since.
  So each thread that runs no core calls `collectWithCores` (`webapp/src/vm/collect.ts`). A new worker needs that too.
- **Network.** VioletOS's apps have no virtio network card. They hand sockets, not packets, to the host. The relay
  answers names under `.violet` itself and sends the rest through a WebSocket tunnel, one per connection.

`docs/specs` has these protocols down to the byte, with where each fact was found.

## On a real phone

On a small touch screen (`pointer: coarse`, the shorter side under 700 px) a tab on the right edge gives VioletOS the whole
display. A second tap on it, or a swipe from the right edge, opens a drawer with the phone's controls and the way out.
`hover` is not asked: many browsers on Samsung's phones say that a finger can hover.

- **Picture.** Real displays have about the shape of the phone's, so the picture is stretched over all of it. Where that
  would widen it by over 45% or narrow it by over 25% (unfolded, lying down) it keeps its shape on black. "Fill the
  Screen" in the drawer overrules this when upright. The device's keyboard covers the picture and does not resize it.
- **Turning.** From the Home Screen, iOS leaves a page that was turned over and back scrolled by the clock's bar: drawn
  right, but touched too far down. The page scrolls itself back (`webapp/src/app/state/viewport.ts`).
- **The edge.** A finger that goes down in the last 14 px is held back until it is clear whose it is: 10 px to the left,
  and it pulls the drawer; anything else, or 120 ms, and the phone gets it from the start (`webapp/src/phone/edge-swipe.ts`).
  In Android's full screen that swipe reaches the page and shows the system's bars for a moment. A second one while they
  show is Back, which ends full screen. The tab works in every case.
- **Browser.** The state is the page's own, and the browser's full screen comes on top. iPhones have none for pages. There
  the bars go only when the page is opened from the Home Screen (`site.webmanifest`); iOS keeps the bar with the clock.
  When the browser ends its full screen, ours ends too. Chrome on Android does that when one goes to another app: only a
  tap can bring it back, and the tab outside full screen is that tap.

The PNG icons are `icon.svg` at their sizes, with square corners where the system rounds them itself.

## The shell

VioletOS has no terminal app and no shell. `phone/vsh`, one static Rust program, is both: line editing, completion, pipes, jobs
and over a hundred commands. What it starts in a pane runs on a pseudo-terminal of VioletOS. It is added to the image as `/apps/vsh/main`, and
answers as `/bin/sh` and `/bin/bash` to programs that start one. GNU bash is a program beside it ([tools.md](tools.md)). The page starts it, and it dials `shell.violet:7681`, a
name that only the page's relay answers. That one connection carries every pane.

## Storage

The phone sees a 1 GiB disk. The page stores only the 64 KiB blocks the phone wrote, in OPFS, with a random root key
made on the first start; VioletOS encrypts its files with keys that need it. One tab at a time holds the disk; a page
that Safari keeps for its Back button lets go of it, and starts the phone anew when it comes back. Clearing the site's
data erases the phone. A phone that cannot open its disk never starts, so the page then offers to erase it.

## Other projects

| Path | Project | Pinned to |
| --- | --- | --- |
| `VioletOS` | [VioletOS](https://github.com/Immortal-Protocols/VioletOS), the operating system | a commit of [our fork](https://github.com/xlab/VioletOS), branch `violetos-dev` |
| `vendor/tinyarm` | [TinyARM](https://trylle.com/xlab/tinyarm), the emulator, in Zig | a release tag |
| `vendor/wraithterm` | [WraithTerm](https://wraithterm.com), the terminal, on Ghostty's engine | a release tag of the VibeDuo fork |

Our branch of VioletOS has two parts:

- `unix-tools`, which runs more ordinary Unix programs ([tools.md](tools.md)). It is offered to VioletOS in
  [pull request 377](https://github.com/Immortal-Protocols/VioletOS/pull/377).
- What is not offered there, on `violetos-dev`:
  - Home has a tile for Synth.
  - The phone has no Mac beside it, and some apps in the Store are only a screen for an application on a Mac: the first Synth
    since its version 2.0.0, for example. The Store passes over such a release, takes the newest one that runs on the phone
    itself, and says so.
  - Settings has a page Keyboard with a second keyboard, Synth, which plays what is typed. VioletOS's keyboard is a part of
    each app, not a service, so an app has Synth only when it draws it: Notes does. Its crate, `apps/lib/synth-keyboard`, is a
    copy from [xlab/keyboard-synth](https://trylle.com/xlab/keyboard-synth), branch `native`. The standard keyboard is dark
    where the phone is.

The page began as Microterm, which boots Linux with the same emulator and terminal.
