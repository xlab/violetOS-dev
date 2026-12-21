# Phone controller: host contract, byte level

What a host (the browser page around TinyARM) must read, write and signal so that VioletOS's AArch64 QEMU image shows its
screen and takes input. Written from the guest sources, the reference SDL viewer (`tools/emulator/viewer.c`), the launcher
(`tools/run.py`) and the Mac app's emulator code.

## 0. Conventions, sources, versions

- Every integer is **little-endian**; `u32[n]` means word n (byte offset 4n) of the page named.
- PA = guest physical address. RAM is PA `0x40000000..0x7fffffff` (1 GiB). **RAM offset = PA - 0x40000000.** In TinyARM the
  RAM itself sits at some byte offset inside the wasm memory; add that too.
- "Host" = the page or its workers. "Guest" = VioletOS. Each field has exactly one writer, given in the tables. The two
  exceptions are power `u32[13]` (host ORs, guest swaps to 0) and power `u32[1]` (guest writes, host clears on reboot).
- Citations: no prefix = `/Users/xlab/Developer/VioletOS/`; `mac/` = `companion/mac/VioletAgent/` below it; `tinyarm/` =
  `/Users/xlab/dev/xlab/violetos-dev/vendor/tinyarm/`. `INFERRED` = reasoned, not confirmed in code or by a run.

**Which sources match the prebuilt image.** `packs/source/app-bundle/{qemu64.bin,initfs.cpio,qemu64.json}` have the sha256 values
in the installed app's manifest, `imageVersion` = `v1-3d09775d`. That commit is in the upstream history (2026-12-20), and the guest
sources in `/Users/xlab/Developer/VioletOS` (services, system, runtime, targets, image/packages) are identical to it (`diff -rq`).
So the line numbers below are exact for the image. Upstream HEAD (3ffe268b, 38 commits later) keeps every protocol here; the only
difference in this area is where "the VSHM ring owns touch" is tested (`touch_ring_authoritative`, same effect).

**Correction to the brief.** The word at `0x4900003C` is **`0x44424C31`** ("DBL1" when read as a big-endian number; bytes in memory
`31 4C 42 44`; decimal 1145195569), not `0x44424331`. Confirmed in `targets/qemu/fixture.c:22`, `mac/EmulatorShmRing.swift:94` and in
the arguments of the live QEMU process (`loader,addr=0x4900003c,data=1145195569`). With the wrong value the guest silently falls
back to 6-byte serial touch.

### 0.1 Address map used by the controller

| PA | RAM offset | Size | Writer | Content | Section |
|---|---|---|---|---|---|
| 0x79450000 | 0x39450000 | 4,608,000 | guest | framebuffer | 2 |
| 0x798B5000 | 0x398B5000 | 128 | guest, `u32[4]` host | dirty record "DIRT", frame stats | 2.2 |
| 0x49000000 | 0x09000000 | 4 KiB | host at boot | touch fixture page: `u32[0]` watchdog, `u32[4]` scenario, `u32[15]` DBL1 | 1 |
| 0x49001000 | 0x09001000 | 4 KiB | host at boot | radio fixture: `u32[0]` bit 0 = Wi-Fi present | 1 |
| 0x49002000 | 0x09002000 | 76 B used | both | power page | 5 |
| 0x49005000 | 0x09005000 | 4 B used | host at boot | frame doorbell parameter "BEL1" | 2.4 |
| 0x49100F00 | 0x09100F00 | 64 | host, `u32[13]` guest | "RSM1" clock and entropy block | 8 |
| 0x49120000 | 0x09120000 | 4 KiB | host | VSHM touch header | 3.3 |
| 0x49121000 | 0x09121000 | 4 KiB | host | VSHM touch ring, 64 x 64 B | 3.3 |
| 0x49122000 | 0x09122000 | 4 KiB | guest (Display) | VSHM Display acknowledge page | 3.3 |
| 0x49124000 | 0x09124000 | 4 KiB | host | VSHM command header | 4 |
| 0x49128000 | 0x09128000 | 4 KiB | guest (Open Runtime) | VSHM guest header and telemetry | 4 |
| 0x49129000 | 0x09129000 | 16 KiB | guest | event ring, 64 x 256 B | 4 |
| 0x49130000 | 0x09130000 | 32 KiB | guest | log ring | 9.1 |
| 0x49138000 | 0x09138000 | 32 KiB | guest | large response | 4 |
| 0x49140000 | 0x09140000 | 64 KiB | host | command ring, 128 x 512 B | 4 |
| 0x49150000 | 0x09150000 | 256 KiB | host | bulk ring | 4.5 |
| 0x49204000 | 0x09204000 | 4 KiB | both | "AUD1": volume keys, jack, level | 6 |
| 0x49220000 | 0x09220000 | 4 KiB | guest | "OLOG" log ring (older, always present) | 9.2 |

(`system/supervisor/supervisor.c:1083-1189`, scanout `:2984-2987`.)
Devices: UART0 PL011 `0x09000000`, INTID 33 level; RTC PL031 `0x09010000`; UART1 PL011 `0x09040000`.

## 1. Words the host writes before the first instruction

Load the images first, then these, then start core 0. The same again on every machine reset (QEMU's loader devices do that).

| PA | Value | Meaning | Required |
|---|---|---|---|
| 0x49001000 | 1 | Wi-Fi fixture present | yes, as both hosts do |
| 0x49002000 | 85 | battery percent | yes, else the phone reads 0 % |
| 0x49000000 | 0 | watchdog off | yes |
| 0x49000010 | 0 | touch fixture scenario NORMAL | yes; other values inject touch faults |
| 0x4900003C | 0x44424C31 or 0 | touch mode B or A (section 3) | yes, one or the other |
| 0x49005000 | 0x314C4542 ("BEL1") or 0 | frame doorbell armed | yes; see the warning in 2.4 |

(`tools/run.py:228-232`, `mac/BundledEmulator.swift:1013-1025`.) `run.py` never writes `0x4900003C`: RAM is zero there, so it uses mode A.
Also clear power `u32[1..18]` and audio `u32[0..1]`: a volume bit set at boot counts as an already held key
(`services/audio/process.rs:560-561`). Images, `/data` disk and root key are another spec's subject.

## 2. Screen

### 2.1 Framebuffer

- PA `0x79450000`, **720 x 1600**, 32 bits per pixel, **stride 2880 bytes**, 4,608,000 bytes, top row first.
- Pixel = u32 `0xXXRRGGBB`; **bytes in memory: B, G, R, X**. Ignore X and force alpha to 255. Treat the colours as sRGB.
  (viewer: `SDL_PIXELFORMAT_ARGB8888`, `tools/emulator/viewer.c:128`; DRM name XR24; WebGPU `bgra8unorm` with `alphaMode: 'opaque'`.)
- **One buffer, never flipped** on this board (`FLIPS` is false, `services/display/process.rs:155,167`). Only the Display service writes
  it, and the record after it; apps draw into other surfaces which Display then copies in.
- Orientation never changes. The panel has rounded corners only in the host's drawing (section 10).

### 2.2 Dirty record, PA 0x798B5000 (straight after the last pixel)

| Word | PA | Writer | Meaning |
|---|---|---|---|
| 0 | 0x798B5000 | guest | `0x54524944` "DIRT" once the first frame was committed |
| 1 | 0x798B5004 | guest | y0, first changed row |
| 2 | 0x798B5008 | guest | y1, row after the last changed one, at most 1600 |
| 3 | 0x798B500C | guest | `seq`: +1 per commit, wraps, **written last** after a release fence |
| 4 | 0x798B5010 | **host** | `seen`: the last seq the host has taken |
| 5 | 0x798B5014 | guest | `0x314C4542` while the doorbell is armed, else 0 |
| 6 | 0x798B5018 | guest | doorbell protocol, 1 (0 if not armed) |
| 16..23 | 0x798B5040 | guest | statistics: "CMPS" 0x53504D43, ticks per ms, frames, frames over budget, last, max, total ticks, kilopixels |

(`system/compositor/display.rs:28-43, 820-847, 887-937`.) Rows only; there is no x range.

What the guest does per commit (`mark_dirty`, `host_caught_up`): pixels are already in place; it reads `seq` and `seen`; **if `seen != seq`
the new range becomes the union with the old one**; writes y0, y1, magic, fence, `seq+1`; then a full fence, and if `seen` still equals the
old `seq` and the doorbell is armed, it rings once. So nothing is lost if the host is slow: ranges accumulate until `seen` catches up.

### 2.3 Host reading, without the doorbell

Per animation frame: `s = seq` (load-acquire); if `s` equals the last one taken, done. Read y0, y1; **then** store `seen = s`; copy rows
`[y0, y1)`; read `seq` again and repeat if it moved (bounded, 3 rounds is enough). `seen` must not be stored before y0/y1 were read. Storing
it before or after the pixel copy are both safe: a later commit marks its own rows again.
- First frame, after a reset, or `y0 >= y1`: take the whole frame.
- Before "DIRT" is there: take the whole frame at most twice a second (the Mac also waits until some pixel is non-zero).
- `viewer.c:195-211` also takes a full frame every 250 ms and the Mac's fallback every 500 ms, for writers that do not report. On this image
  every writer reports; keep a slow full refresh (0.5-1 s) as a safety net in the first version, then drop it (INFERRED).

**Tearing.** There is no lock around the pixels: Display may be writing rows while the host copies them. Such a tear is repaired by the commit
that follows, normally one frame later, and re-reading `seq` after the copy catches most. For exact frames use 2.4.

### 2.4 Doorbell (UART1), and tear-free frames

Arming: word `0x49005000` = "BEL1" at boot. Display reads it once at start and then writes UART1 CR(0x30)=0, IMSC(0x38)=0, LCR_H(0x2C)=0x70,
CR=0x101 (`services/display/process.rs:515-525`). A ring is `dmb oshst` and **one 32-bit store of 0x46 'F' to 0x09040000** (`:1284-1293`). It never
reads UART1 and never waits; a lost byte is harmless. No interrupt is used.
**Warning:** if the word is "BEL1" and nothing answers at 0x09040000, Display takes an external abort. With no UART1, write 0.
At most one ring is outstanding: after a ring the guest stays quiet until the host has stored `seen`. The host must therefore, after storing
`seen`, issue a full fence and read `seq` again (every `Atomics` call is sequentially consistent, so `Atomics.store` then `Atomics.load` does it).

**Best use inside TinyARM (INFERRED from the code, sound by construction):** the emulator's handler for the store to 0x09040000 runs while
Display is stopped in that very store, and Display is the only writer of the pixels. If the handler itself copies rows y0..y1 into a host-side
shadow frame and stores `seen = seq` before returning, every shadow frame is complete and untorn, and every commit rings (since
`seen == seq` always holds). The presenter then reads only the shadow. Cost: up to 4.6 MB of memcpy per full-screen commit, and only the dirty
rows otherwise. Guard the shadow with one lock word: the handler waits for it (`Atomics.wait` is allowed in a worker), the presenter only
tries it and skips to the next animation frame if it is taken.
Note: a UART model that queues transmitted bytes and hands them over in batches (as `tinyarm/src/tinyarm/virt.zig`, uncommitted, does now)
still works as a wake-up, but then falls under 2.3 as regards tearing. The synchronous hook has to be added for UART1.

### 2.5 Screen off

When the screen sleeps the guest itself fills the frame with black and commits it (`runtime/open/power.rs` `screen_off`, `runtime/open/shm.rs:800`).
The host keeps presenting. To show a "sleeping" hint use the telemetry or acknowledge flags (3.3, 4.4), not the pixels.

## 3. Touch

Two exclusive ways. Both are in the prebuilt image and in upstream HEAD.

| | Mode A: serial reports | Mode B: VSHM ring + doorbell |
|---|---|---|
| Chosen by | `0x4900003C` is not DBL1 **and** the touch header `0x49120000` has no valid magic | `0x4900003C` = DBL1 **and** a valid touch header |
| Channel | 6-byte reports into UART0 RX | frames in RAM, then 2 wake bytes into UART0 RX |
| UART0 needs | FR and DR only, no interrupt | the receive interrupt, INTID 33 |
| Fingers | 1 | up to 6 |
| Used by | `run.py`, `viewer.c`, all guest tests | the Mac app |
| Guest cost | Touch and runtime poll every 4-16 ms, each poll traps on FR | nothing until a wake byte |

If the touch header is valid, Display ignores serial reports altogether (`services/display/process.rs:1914-1918`). If DBL1 is set, the Touch
service ignores them too (`targets/qemu/fixture.c:26-30`). A valid header **without** DBL1 (or without a working INTID 33) is a trap:
touches are then only noticed on slow safety polls, 200-500 ms apart (`runtime/open/mod.rs:2454-2462`, `system/compositor/server.rs:55-56, 1423-1425`).
Set both or neither. If touch feels half a second late, the interrupt is missing.
The command ring (section 4) has its own header and works in both modes: **mode A plus the command ring is a valid combination**
(`runtime/open/shm.rs:286-292` reads only `0x49124000`).

### 3.1 UART0 registers used (PL011, base 0x09000000)

DR 0x00 (RX data, TX is the serial console), FR 0x18 (bit 4 RXFE = nothing to read), LCR_H 0x2C, CR 0x30, IFLS 0x34, IMSC 0x38, MIS 0x40, ICR 0x44.
Mode A reads FR and DR. Mode B at start (`fixture.c:174-186`): drains DR, LCR_H low byte = 0x70, CR |= 0x301, IFLS = 0, ICR = 0x7FF,
IMSC = 0x50 (RXIM bit 4, RTIM bit 6). On each interrupt (`:187-200`): reads at most 64 bytes, looks at MIS & 0x50, writes ICR = 0x50,
acknowledges the interrupt.
- INTID 33 = SPI 1, **level** triggered (`supervisor.c:309, 1829-1832`).
- The line must be high while bytes wait and IMSC allows it, whatever ICR said, and low once the FIFO is empty. More than 2000 interrupts in
  a row with nothing to read switch touch interrupts off for good (`services/touch/events.c:146-157`).
- `Pl011` in `tinyarm/src/tinyarm/virt.zig` (work in progress) does exactly this: RX and RT raised while input is queued, 4096-byte input queue.
- Do not gate receive on CR/RXE: in mode A nobody enables it (INFERRED; QEMU delivers there).

### 3.2 Mode A: the 6-byte report

| Byte | Finger down or moving | Finger up |
|---|---|---|
| 0 | 9 | 0 |
| 1 | x >> 4 | 0 |
| 2 | y >> 4 | 0 |
| 3 | ((x & 15) << 4) \| (y & 15) | 0 |
| 4, 5 | 1, 1 | 0, 0 |

x 0..719, y 0..1599. (`viewer.c:65-75`, `mac/Emulator.swift:1974-1977`; decoder `services/touch/touch.rs:221-234`: down when `b0>>3` is 1..10 and
`b0&7` is 1 or 2.) Down and move are the same report; the guest tells them apart itself. Up carries no position.
- **No framing byte.** The guest just counts six (`fixture.c:31-41`). A lost, extra or split-and-dropped byte shifts every later report until the
  Touch service restarts. Always queue all six; never drop from the middle; empty the queue on a machine reset.
- The guest takes **at most one report per poll** and repeats the last one until the next arrives. Polls: every 4 ms while touching, 8 ms with an
  app in front, 16 ms with the lock screen or a prompt up, 50 ms when idle (`runtime/open/mod.rs:2526-2554`). So a down and an up queued
  together are still two events. Keep the host queue short: when more than 2 reports wait, replace the newest move instead of adding one.

### 3.3 Mode B: VSHM touch ring

**Touch header, PA 0x49120000, host writes, 4 KiB**

| Offset | Type | Field |
|---|---|---|
| 0x00 | u32 | magic `0x4D485356` "VSHM", written last at start |
| 0x04 | u32 | version 1 |
| 0x08 | u32 | session, not 0, new for every boot or reset |
| 0x10 | u32 | **head** = seq of the newest frame (0 = none yet) |
| 0x14 | u32 | copy of head (not read by the guest) |
| 0x18 | u64 | host time, ns (not read) |

**Frame, PA 0x49121000 + ((seq-1) & 63) * 64**

| Offset | Type | Field |
|---|---|---|
| 0x00 | u32 | seq, 1, 2, 3 ... (must not be 0 to be reported back) |
| 0x04 | u16 | count, 0..6 |
| 0x06 | u16 | flags: bit 0 all fingers up, bit 1 more than one (written by the Mac, not read by the guest) |
| 0x08 | u64 | host time, ns (not read) |
| 0x10 + 8i | u16, u16 | x, y in pixels. **Not checked by the guest: clamp to 0..719, 0..1599** |
| 0x14 + 8i | u8 | slot 0..15, one per finger, stable while it is down |
| 0x15 + 8i | u8 | state: 1 down, 2 move, 3 up |
| 0x16 + 8i | u16 | 0 |

**Display's acknowledge page, PA 0x49122000, guest writes**

| Offset | Type | Field |
|---|---|---|
| 0x00 / 0x04 / 0x08 | u32 | "VSHM" / 1 / session it has adopted |
| 0x0C / 0x10 | u32 | ring position reached (equals head when all is read) / last frame seq |
| 0x14 | u32 | what is on screen: 0 apps, 1 lock screen, 2 passcode entry, 3 prompt |
| 0x18 | u32 | bit 0 locked, 1 opened since boot, 2 passcode set, 3 something covers the apps, 4 screen asleep, 5 keyboard up |
| 0x1C | u32 | counter, +1 at each publish |
| 0x20 / 0x28 | u64 | guest ns of the last touch / now |

(`services/display/shm_touch.rs:15-42, 83-153, 296-320`; writer `mac/EmulatorShmRing.swift:482-520`.)

Sending: write the frame, barrier, `head = seq`, barrier, then push **two bytes `5A 5A`** to UART0 RX (two, because IFLS 0 fires at two bytes in a
real 16-byte FIFO; one suffices in a model that raises RX for any byte, but send two). `5A` wakes Display, `A5 A5` wakes the Open Runtime for
commands (`fixture.c:190-195`, `events.c:158-164`). Any other byte is ignored in this mode.
- Wait for **displayReady** (acknowledge magic is VSHM and its session is yours) before the first touch: when Display first sees a session it jumps
  to the current head, so earlier frames are dropped (`shm_touch.rs:132-142`).
- List **every** finger that is down in every frame, plus those lifting now with state 3 (this is what the Mac sends; INFERRED as a requirement for
  multi-touch). The primary finger is the tracked slot while it stays down, else the first with state != 3; a frame with no down finger lifts it.
- More than 64 unread frames: the oldest are dropped, which is safe since frames carry full state.
- One finger: slot 0, states 1, 2, 2, ..., 3, the last with the last x, y.

### 3.4 Gestures that matter

- Tap: down, 60 ms, up (`mac/Emulator.swift:2053-2064`; the tests use 120 ms). The app decides on slop 28 px.
- Swipe: down, then `n = clamp(ms/25, 4, 24)` evenly spaced moves over `ms`, 25 ms rest, up (`:2066-2089`).
- **Home by finger** (needs no command ring): down (359,1586); wait 100 ms; moves to y = 1520, 1450, 1350, 1200, 1000, 840 at x 359, 35 ms apart; up
  (`:2105-2119`, `targets/qemu/faceplate_viewer.py:55-65`). It must start in the bottom 112 px (`runtime/open/app_motion.rs:38`, 56 logical px at
  scale 2), rise at once (a contact that rests over 120 ms undecided is the app's, `:65-68`), and be more upward than sideways.
  In a slow emulator these are guest milliseconds: use the command where possible.
- Two fingers from one mouse: Option-drag = slot 0 at (x, y) and slot 1 at (719-x, 1599-y); trackpad pinch = slots 0 and 1 at (360, 800-d) and
  (360, 800+d), d = clamp(220 * magnification, 60, 680) (`mac/Emulator.swift:6075-6116`).

## 4. Command ring (VSHM, Open Runtime side)

Works in both touch modes. Without DBL1 the runtime still looks at the ring on every loop pass (at most 50 ms apart).

### 4.1 Headers

**Command header, PA 0x49124000, host writes:** 0x00 magic "VSHM" (last at start), 0x04 version 1, 0x08 session (the touch header's), 0x0C flags 0,
**0x10 cmd_head u32** (commands ever queued), 0x14 doorbell seq = cmd_head, 0x18 bulk_head u64 (bytes ever written), 0x20 large_ack (unused).

**Guest header, PA 0x49128000, guest writes:** 0x00 magic, 0x04 version, **0x08 session_ack**, 0x0C state (1 early boot, 2 ready, 3 asleep, 4 locked),
0x10 capabilities (0x1FF), 0x14 boot epoch, **0x18 cmd_tail**, **0x1C ev_head**, 0x20 bulk_tail u64, 0x28 log_head u64, 0x30 touches delivered,
**0x34 large_resp_seq**, 0x38 last touch ns u64, 0x80.. telemetry (4.4).

guestReady = magic is VSHM and session_ack is your session. (`runtime/open/shm_ring.rs:101-135`, `mac/EmulatorShmRing.swift:445-450`.)

### 4.2 Command, 512 bytes at PA 0x49140000 + (cmd_head & 127) * 512

0x00 req_id u32 (not 0, unique), 0x04 op u16, 0x06 flags u16, 0x08 arg0 u32, 0x0C arg1 u32, 0x10 arg2 u64, 0x18 payload_len u16 (at most 484), 0x1A 0,
0x1C payload. Fill it, barrier, `cmd_head += 1` at header +0x10 and +0x14, barrier, wake with `A5 A5` in mode B. Only while
`cmd_head - cmd_tail < 127`. Commands run in order, one after another.

### 4.3 Answer: event, 256 bytes at PA 0x49129000 + (i & 63) * 256 for i = your tail .. ev_head-1

0x00 seq u32 (i+1), 0x04 kind u16 (1 = command done), 0x06 flags u16 (bit 0: large), 0x08 req_id, 0x0C **status i32** (0 or more = ok), 0x10 arg0, 0x14 arg1,
0x18 guest ns u64, 0x20 payload_len u16, 0x24 payload (at most 220).
Large: the body is at PA 0x49138000, `arg0` bytes, and is valid only while guest header +0x34 equals `arg1`: check before and after copying. There is
**one** large buffer, so do not have two large answers in flight. **No interrupt tells the host**: poll `ev_head` while commands wait.
The list of apps is always large. A timed-out command may still run later: never resend blindly.

| Op | Name | Arguments | Notes |
|---|---|---|---|
| 1 | PING | | `{"ok":true,"pong":true,...}` |
| 2 | STATUS | | JSON |
| 3 | TEXT | payload UTF-8 | whole characters; `\n` `\r` Enter, `\b` 0x7F Backspace, `\t` Tab, others as text. -13 locked or covered, -19 no app |
| 4 | KEY | arg0 code, arg1 0 up / 1 down / 2 tap | see section 7 |
| 5 | LAUNCH | payload `chess` or `/apps/chess`; flag bit 0 = do not wake the screen | brings a running one to the front. -2 cannot launch, -5 failed, -22 bad name |
| 6 | HOME | flag bit 0 as above | wakes the screen first. Nothing happens when Home is in front already, also when its Search covers it: only a touch closes that (`webapp/src/machine/host/home-swipe.ts`) |
| 7 | LIST_APPS | | section 9.4 |
| 8 | UNINSTALL | payload name | |
| 9-12 | INSTALL begin, chunk, commit, abort | section 4.5 | |
| 13 / 14 | DATA_WRITE / DATA_READ | section 4.5 | -13 while locked and never opened |
| 15 | POWER | arg0 0 on, 1 off, 2 toggle, 3 power off, 4 reboot | 3 and 4 save `/data`, blank the screen, then set the power word (section 5) |
| 16, 17 | reserved | | answer -38 |
| 18 | SET_SETTING | payload `key value` | value at most 64 bytes, no spaces; -22 refused |
| 19 | SHELL_SYS | payload `installed`, `running`, `device`, `frames`, `get KEY`, `memory`, `ui-tree` | plain text; ui-tree is JSON |

(`runtime/open/shm.rs:448-545, 604-1024`.) Unknown op: -38.

### 4.4 Telemetry, guest header +0x80 (sequence lock)

0x80 seq (odd = being written: read it before and after), 0x84 flags (1 locked, 2 opened, 4 passcode set, 8 covered, 16 asleep, 32 focused, 64 agent paired,
128 agent on, **256 Home is running**), 0x88 front pid, 0x8C apps running, 0x90 app limit, 0x94 frames presented, 0x98 guest ns u64, 0xA0 front app char[32],
0xC0 mode char[32]: "asleep", "lock", "prompt", "home" or "app". Refreshed at least every 50 ms while the runtime's loop runs (`shm.rs:321-401`).

### 4.5 Bulk transfers (optional)

Bulk ring, PA 0x49150000, 262,144 bytes, positions are free-running u64. Write `len` bytes at `offset & 0x3FFFF` (wrapping), set bulk_head = offset + len,
then queue the command with `arg2 = offset`. Room: `bulk_head + len - bulk_tail <= 262144`. Offsets below bulk_tail or past bulk_head give -22.
INSTALL begin: payload `name\0title`, arg0 total bytes, flags bit 1 replace, bit 2 raw ELF (else a `.vbdl` bundle). Chunk: arg0 offset in the file, arg1 length,
arg2 ring offset. Commit: arg0 total, payload 32-byte SHA-256 (optional). DATA_WRITE: payload path below `/data`, arg0 offset, arg1 length, arg2 ring offset, flag
bit 3 append. DATA_READ: payload path, arg0 offset, arg1 maximum (0 = 32768); the answer body is the raw bytes. (`shm.rs:605-787`, `shm_ring.rs:211-240`.)

### 4.6 Starting and resetting VSHM

Before boot (`mac/EmulatorShmRing.swift:217-270`): zero 0x49120000..0x49122FFF, 0x49124000, 0x49128000, 0x49129000 (16 KiB), 0x49130000 (64 KiB); write version, session and
zero heads in both host headers; barrier; both magics; DBL1. For mode A write only the command header and leave the touch header zero.
On **every guest restart** do it again with a **new session** and heads 0 (`:348-374`). This is not optional: a fresh runtime that finds
an old cmd_head runs the last 128 commands again (`shm.rs:302-304`, `prev == 0`).

## 5. Power page, PA 0x49002000

| Word | Offset | Writer | Meaning |
|---|---|---|---|
| 0 | 0x00 | host | battery percent, values over 100 read as 100. Change it at any time |
| **1** | 0x04 | guest (host clears 3) | 0 awake, 1 suspend, **2 power off, 3 reboot** |
| 2 | 0x08 | host | temperature in m°C; 0 no sensor, 0xFFFFFFFF sensor failed. Leave 0 |
| 3 | 0x0C | host | CPU load percent + 1; 0 not given. Leave 0 |
| 4..7 | 0x10 | guest | thermal level, operating point, its kHz, its microvolts (no effect on speed) |
| 8 | 0x20 | guest | bit 0 screen parts off, 1 sleep deferred, 2 sensor failed |
| 9..11 | 0x24 | guest | wake locks, their kinds, governor runs |
| 12 | 0x30 | guest | 1 while suspended to idle; **the machine must keep running** |
| 13 | 0x34 | host ORs atomically, guest swaps to 0 | wake lines: bit 0 power key, 1 touch, 3 network |
| 14 | 0x38 | host, guest clears | wake in this many ms |
| 15, 16 | 0x3C | guest | last wake sources and suspend count << 8; wish for the screen: 0, 1 wake, 2 sleep |
| 17 | 0x44 | host | 1 while the power key is held |
| 18 | 0x48 | host | power key presses, +1 per press |

(`targets/qemu/power.rs:6-30, 38-92, 149-181`.)

**Power key.** Down: `u32[17]=1`, `u32[18]+=1`, and only while the screen is off atomic OR `u32[13] |= 1`. Up: `u32[17]=0`. (`viewer.c:149-153`
always sets the wake line. While awake, Power takes that line as the wish to sleep, `services/power/policy.rs:1013-1015`: seen in a run, a long press then opened
the agent on a screen that went off.) What it means (`runtime/open/lock.rs:17-110`,
polled every 40 ms): with the screen off, a press wakes it at once. With it on: a short press turns it off **320 ms after release**; two presses within
320 ms open Home's power sheet, whose red key must be held 3 s to power off (`apps/open/home/src/sheet.rs:1-12`); holding **420 ms** starts the agent's voice call; a press while the agent is on closes the agent.
`POWER` 2 toggles the screen at once with none of these rules. The Mac sends `POWER` 2 for a press under 400 ms and the words for a longer one
(`mac/Emulator.swift:2124-2137`); its Power button always uses 120 ms (`:5414-5418`).

**Sleep.** Screen off normally becomes suspend to idle inside the guest: word 12 = 1, timers released about twice a second, wake lines looked at every
100 ms (`services/power/policy.rs:328`). The host does nothing. Word 1 = 1 appears only without the guest's timekeeper; `run.py:330-333` then pauses
QEMU until word 18 changes. In the browser just keep running (INFERRED: the guest then sees the key itself and writes word 1 = 0).
**Touches do not wake the screen**, and `run.py:338-340` drops them. Offer the power key, or `POWER` 0. Wake may take up to about 0.5 s of guest time.

**What the host must do** (watch word 1 at 10-60 Hz; `run.py:307-325`):
- **2 = power off:** stop the machine, keep the `/data` disk, show "powered off" with a start button. `/data` was saved before the word was set.
- **3 = reboot:** write 0 to word 1, then reset the machine: stop all cores, load every image and all boot words again, prepare VSHM with a new session, empty the
  UART queues, forget `lastSeq`, restart core 0 at its entry with the other cores off. Starting from zeroed RAM is the same as a cold boot; the disk stays.
- The Mac app only displays word 1 and never acts on it (`mac/EmulatorRAMInspector.swift:537`), so follow `run.py`.

## 6. Volume and headphones, page 0x49204000 ("AUD1")

| Word | Writer | Meaning |
|---|---|---|
| 0 | host | bit 0 volume up **held**, bit 1 volume down held |
| 1 | host | bit 0 headphones plugged in |
| 2 | guest | `0x31445541` once Audio runs |
| 3 | guest | output: bit 0 on, bit 1 through headphones |
| 4 | guest | volume level 0..15, starts at 8: show this next to the buttons |

(`targets/qemu/audio.rs:4-23, 114-119`.) Words 5-14 and the sample rings belong to the audio spec.
The bits are levels, not pulses. Audio looks every 4 ms, needs 20 ms steady, changes one step at the press, then after 500 ms one step every 150 ms while
held; both together do nothing; the jack needs 100 ms (`services/audio/process.rs:44-47, 86-112, 437-460, 624`). So set the bit on pointerdown, clear it on
pointerup, and keep it set **at least 60 ms** for a click (longer if the guest runs slower than real time: wait until word 4 moved or 300 ms passed).
`KEY` 1 and 2 on the command ring only tell the app in front and do **not** change the level.

## 7. Keys and text

There is no keyboard device; the phone's own on-screen keyboard is worked by touch. A host keyboard goes through the command ring:
`TEXT` for characters, `KEY` (action 2) for the rest. Codes (`runtime/open/abi.rs:134-161`): 3 Home (same as `HOME`), 4 power toggle, 1 / 2 volume (see above),
`0x100 | HID usage`: Enter 0x128, Escape 0x129, Backspace 0x12A, Tab 0x12B, Right 0x14F, Left 0x150, Down 0x151, Up 0x152.
Rules from the Mac (`mac/Emulator.swift:6139-6183`): only while the phone view has focus and guestReady; events with Command or Control go to the browser; forward
Delete also sends Backspace; anything printable goes as `TEXT`; one queue keeps text and keys in order.
Refused with -13 while locked or while a prompt covers the app: a passcode can only be typed by touch.
Without the command ring there is no text input except tapping letters. Their centres on the portrait keyboard are in `faceplate_viewer.py:41-52`:
rows y 1204, 1308, 1412 from x 36, 72, 144, 72 px apart; space (325, 1516).

## 8. Clock and time zone

- At boot the wall clock is the image's build time plus the time since boot (`runtime/open/timesync.rs:6-32`; the source commit's time, 1797808263 =
  2026-12-20T23:11:03Z, unless the builder set another, `image/packages/build.py:331-334`). SNTP corrects it once the net relay carries UDP to
  time.cloudflare.com, time.google.com or pool.ntp.org. Without that it stays wrong.
- **Host path: the RSM1 block, PA 0x49100F00**, taken by the runtime on each loop pass (`runtime/open/resume.rs:1-64`, `runtime/open/mod.rs:2307-2334`):

| Offset | Type | Field |
|---|---|---|
| 0x00 | u32 | `0x314D5352` "RSM1" |
| 0x04 | u32 | generation, not 0 and different from the last: max(old, ack) + 1. **Written last** |
| 0x08 | u64 | Unix time in ns, UTC |
| 0x10 | 32 B | fresh random bytes (reseeds the guest's generator) |
| 0x30 | u32 | CRC-32 (IEEE, 0xEDB88320, zlib's) over bytes 0..47 |
| 0x34 | u32 | guest: generation applied |

  Order: bytes 8..47, CRC, barrier, magic, generation (`mac/EmulatorSnapshot.swift:409-485`). The Mac writes it only after a snapshot; writing it once
  Home is up, and again when a hidden page returns, uses the same code but is INFERRED, not seen in a run. Check that `u32[13]` becomes your generation.
- PL031 at 0x09010000 (`u32[0]` = Unix seconds): read only by the Radio service for TLS certificates. Provide it from `Date.now()`. It does not set the shown clock.
- Monotonic time is the architected counter; nothing for the controller to do.
- **Time zone:** one of 20 cities, setting `time.city` 0..19, default 0; `time.24h` 1 or 0. `SET_SETTING "time.city 13"`; stored in `/data`.
  0 San Francisco, 1 Oakland, 2 Los Angeles, 3 Seattle, 4 New York, 5 Chicago, 6 Austin, 7 Miami, 8 Denver, 9 Boston, 10 Honolulu, 11 Anchorage, 12 Mexico City,
  13 London, 14 Paris, 15 Berlin, 16 Tokyo, 17 Sydney, 18 Mumbai, 19 Cairo (`runtime/open/tz.rs:7-28`, POSIX rules with summer time). Other zones: choose the city with
  the same current offset. Where there is none (UTC+3, +4, +8, -3 ...) the page takes the closest city and shifts the time it gives in RSM1 by the
  difference: the phone then shows the right local time, and its UTC is wrong by as much (`webapp/src/machine/host/phone.ts`). Set it only if the user did not choose one (`SHELL_SYS "get time.city"` answers an empty line).

## 9. Logs, screenshot, apps

### 9.1 Runtime log, VSHM
Ring PA 0x49130000, 32768 bytes, head u64 at 0x49128028 (bytes ever written; byte n is at n & 32767). Read from your tail to head; if more than 32768 behind, start at
head - 32768; read head again after copying. Text lines, `[open] ...` for the runtime itself (`shm.rs:96-105`, `mac/EmulatorShmRing.swift:1032-1063`). Zeroed at guest start.
### 9.2 Runtime log, OLOG (no session needed)
PA 0x49220000: `u32[0]` = 0x474F4C4F, `u32[1]` head (bytes ever written), data from +8, capacity **4088** (not a power of two: use `head % 4088`)
(`runtime/open/mod.rs:155-185`). Same text as 9.1, smaller window.
### 9.3 Serial log
What the guest writes to UART0 DR: kernel, supervisor and services. Show it in a terminal pane; it is output only, UART0 RX is touch, not a shell.
### 9.4 Apps
`LIST_APPS` answers `{ok, locked, opened, asleep, paired, pythonReady, fg, apps:[{name, path, title, running, pid, fg}]}`, Home first, then the order of the titles file
(`shm.rs:903-964`). Offline, the same list is `apps/.home` in `initfs.cpio` (lines `name<TAB>title`): abi64, agent, arcade, bitchat, c64, calculator, chess, community, compass,
health, hypernova, ladybird, maps, meld, missions, moonlander, music, myviolet, notes, pixels, recorder, settings, store.
`SHELL_SYS "ui-tree"` returns the front app's elements with pixel rectangles (`violet.ui_tree.v1`), useful for tests: tap the centre of `rect: [x, y, w, h]`.
### 9.5 Screenshot
Copy the 4,608,000 bytes (from the shadow frame if there is one), swap B and R, alpha 255, encode PNG, 720 x 1600. No command to the guest.

## 10. View mapping

- Aspect 720/1600 = 0.45, fit inside the panel and centred. Guest x = `min(719, trunc(clamp(vx / viewWidth, 0, 1) * 720))`, y likewise with 1600
  (`mac/Emulator.swift:1939-1943`). A press must begin inside; once down it is captured and clamps at the edges.
- The Mac's frame around it: 6 px bezel on each side, `h = clamp((panelWidth - 12) / 0.45 + 12, 13, panelHeight)`, `w = (h - 12) * 0.45 + 12`, outer corner radius `0.13 w`,
  screen corner radius `0.11 w`, bezel grey 6 % (`:6046-6134`).
- Every pointer move while down is a move report; one per animation frame is enough. Lift the finger on pointerup, pointercancel, window blur and page hide.
- Linear filtering when scaled; at exactly 1x or 2x use nearest.

## 11. Scroll wheel to finger drag

`mac/ScrollTouch.swift:17-232`, checked by `companion/mac/Tests/ScrollTouchHost.swift`. The phone knows only fingers, so a wheel gesture becomes one:
1. Work in guest pixels. Finger movement = the way the content should move. DOM: `dx = -deltaX * 720 / viewWidth`, `dy = -deltaY * 720 / viewWidth`. Line deltas:
   `sign * max(|lines| * 16 * scale, 48)`.
2. Collect until 30 px on one axis (the phone's tap slop is 28), then put the finger down **alone** at the pointer, but at least 120 px from the edge it is moving to.
3. The first move follows 8 ms or more later, to `clamp(grip + travel)`. Move and down in one instant would read as a huge speed.
4. More than 30 px past the screen's edge: move to the edge, up, down again at the pointer (rule 2) with the excess as new travel. Turning back at the edge forgets the excess.
5. A wheel without gesture phases ends 150 ms after its last event: up. (Longer than the phone's 80 ms "finger stopped", so no fling.) An unfinished one below the
   threshold is kept for 1 s. A finger that went down always moves before it lifts, so a scroll is never a tap.
6. A press, the pointer leaving, blur: lift at once.
With phases (native apps) the finger lifts when the fingers leave the trackpad, momentum is dropped and the phone flings itself. **Browsers give no phases**: use the "none"
branch for all wheel events; the macOS glide then drives the finger and it lifts at rest (INFERRED mapping). `ctrlKey` wheel events are pinches: ignore them or feed 3.4.
Suggested change (INFERRED): keep a wheel's grip above y 1431 and it can never start the Home gesture (bottom 112 px strip plus its 56 px margin).

## 12. Order of events in a session

1. Load images, `prepareBoot`, start core 0.
2. Frames: poll "DIRT", or wait for the first ring. The first commit is the boot screen, not Home.
3. Mode B: displayReady comes first (Display service up), touch may start. guestReady comes later, commands may start. A command queued earlier is kept and run.
4. Home is up when telemetry flag 256 is set and mode is "home". Then set clock and time zone.
5. Run: animation frame loop (frames, moves, scroll tick, event drain), power word at 10 Hz or more, logs at 2 Hz.
6. Word 1 = 2 or 3: section 5.
Timers and `requestAnimationFrame` stop or slow down in hidden tabs: let go of all fingers and keys on hide, and drain events from a worker or a timer if commands must complete there.
All times here are the **guest's**. If TinyARM runs slower than real time, short presses (60 ms) and gesture gaps shrink in guest time and can be missed by polls: scale holds, or
hold until the guest answered (acknowledge page 0x0C, telemetry).

## 13. Reference controller

JavaScript, not pseudo-code: it parses, and it passed a test in Node against a small model of the guest side written from the lines cited here (ring decoding, dirty record, 6-byte
decoder, large answers, log wrap, CRC, scroll cases of `ScrollTouchHost.swift`). It has **not** run against the real guest. Browser notes: views over a
`SharedArrayBuffer` cannot go to `TextDecoder.decode`, `crypto.getRandomValues` or `ImageData` in all browsers, hence the copies; WebGL and WebGPU uploads accept them (INFERRED).

```js
const PA0 = 0x40000000, W = 720, H = 1600, STRIDE = W * 4;
const FB = 0x79450000, TAIL = 0x798b5000;            // TAIL = FB + 4608000
const DIRT = 0x54524944, VSHM = 0x4d485356, DBL1 = 0x44424c31, BEL1 = 0x314c4542, RSM1 = 0x314d5352;
const T_HDR = 0x49120000, T_RING = 0x49121000, D_ACK = 0x49122000;                // Display side
const C_HDR = 0x49124000, G_HDR = 0x49128000, E_RING = 0x49129000, L_RING = 0x49130000,
      BIG = 0x49138000, C_RING = 0x49140000;                                      // Open Runtime side
const POWER = 0x49002000, AUDIO = 0x49204000, RSM = 0x49100f00;
const clamp = (v, lo, hi) => Math.min(Math.max(v, lo), hi);

export class Ram {                                    // guest RAM inside the shared wasm memory
  constructor(buffer, base, size) {                   // base: byte offset of PA 0x40000000 (page aligned)
    this.u8 = new Uint8Array(buffer, base, size);
    this.u16 = new Uint16Array(buffer, base, size >> 1);
    this.i32 = new Int32Array(buffer, base, size >> 2);
  }
  ld(pa) { return Atomics.load(this.i32, (pa - PA0) >>> 2) >>> 0; }
  st(pa, v) { Atomics.store(this.i32, (pa - PA0) >>> 2, v | 0); }
  or(pa, v) { return Atomics.or(this.i32, (pa - PA0) >>> 2, v) >>> 0; }
  st16(pa, v) { this.u16[(pa - PA0) >>> 1] = v; }
  ld16(pa) { return this.u16[(pa - PA0) >>> 1]; }
  st64(pa, big) { this.st(pa, Number(big & 0xffffffffn)); this.st(pa + 4, Number((big >> 32n) & 0xffffffffn)); }
  copyOut(pa, n) { return this.u8.slice(pa - PA0, pa - PA0 + n); }   // private copy, safe for TextDecoder
  copyIn(pa, bytes) { this.u8.set(bytes, pa - PA0); }
  zero(pa, n) { this.u8.fill(0, pa - PA0, pa - PA0 + n); }
}

// ---------------------------------------------------------------- boot words, VSHM session
export function newSession() { let s = 0; while (!s) s = crypto.getRandomValues(new Uint32Array(1))[0]; return s; }

/** After the images are in RAM, before core 0 runs. Again on every reset. */
export function prepareBoot(ram, { vshmTouch, bell, battery = 85 }) {
  const session = newSession();
  ram.st(0x49001000, 1); ram.st(0x49000000, 0); ram.st(0x49000010, 0);
  ram.zero(POWER, 19 * 4); ram.st(POWER, battery);
  ram.st(AUDIO, 0); ram.st(AUDIO + 4, 0);
  ram.st(0x4900003c, vshmTouch ? DBL1 : 0);           // needs UART0 receive interrupt, INTID 33
  ram.st(0x49005000, bell ? BEL1 : 0);                // needs a device at 0x09040000
  for (const [pa, n] of [[T_HDR, 0x3000], [C_HDR, 0x1000], [G_HDR, 0x1000], [E_RING, 0x4000], [L_RING, 0x10000]]) ram.zero(pa, n);
  for (const h of vshmTouch ? [T_HDR, C_HDR] : [C_HDR]) { ram.st(h + 4, 1); ram.st(h + 8, session); ram.st(h + 16, 0); }
  ram.st(C_HDR + 0x18, 0); ram.st(C_HDR + 0x1c, 0);
  if (vshmTouch) ram.st(T_HDR, VSHM);
  ram.st(C_HDR, VSHM);
  return session;
}

// ---------------------------------------------------------------- frames
export class FrameReader {
  constructor(ram) { this.ram = ram; this.last = null; this.fullAt = -Infinity; }
  /** copyRows(y0, y1) copies rows out of guest RAM. Returns [y0, y1] or null. */
  poll(nowMs, copyRows) {
    const r = this.ram;
    if (r.ld(TAIL) !== DIRT) {                        // no commit yet: look twice a second
      if (nowMs - this.fullAt < 500) return null;
      this.fullAt = nowMs; copyRows(0, H); return [0, H];
    }
    let out = null;
    for (let i = 0; i < 3; i++) {                     // bounded: the guest may commit without end
      const seq = r.ld(TAIL + 12);
      if (seq === this.last) break;
      let y0 = Math.min(r.ld(TAIL + 4), H), y1 = Math.min(r.ld(TAIL + 8), H);
      if (this.last === null || y0 >= y1) { y0 = 0; y1 = H; }
      r.st(TAIL + 16, seq);                           // seen: only after y0/y1 were read
      this.last = seq;
      copyRows(y0, y1);
      out = out ? [Math.min(out[0], y0), Math.max(out[1], y1)] : [y0, y1];
    }
    return out;
  }
}

// ---------------------------------------------------------------- touch
export class Touch {
  /** uart0: { push(Uint8Array), pending(): number } — the host side of UART0 RX */
  constructor(ram, uart0, session, vshmTouch) {
    Object.assign(this, { ram, uart0, session, vshm: vshmTouch, seq: 0, down: new Map(), held: null });
  }
  get ready() {
    return !this.vshm || (this.ram.ld(D_ACK) === VSHM && this.ram.ld(D_ACK + 8) === this.session);
  }
  /** state: 1 down, 2 move, 3 up. slot 0..5. Guest pixels. */
  contact(slot, x, y, state) {
    if (!this.ready) return false;
    x = clamp(Math.trunc(x), 0, W - 1); y = clamp(Math.trunc(y), 0, H - 1);
    if (state === 2 && !this.down.has(slot)) return false;
    if (state === 3 && !this.down.delete(slot)) return false;
    const others = [...this.down].filter(([s]) => s !== slot).map(([s, p]) => [s, ...p, 2]);
    if (state !== 3) this.down.set(slot, [x, y]);
    if (this.vshm) this.frame([[slot, x, y, state], ...others]);
    else if (slot === 0) this.report(x, y, state);
    return true;
  }
  report(x, y, state) {                               // mode A: exactly six bytes, never split or dropped
    if (state === 2 && this.uart0.pending() >= 12) { this.held = [x, y]; return; }   // guest is behind
    if (this.held && state === 3) { const [hx, hy] = this.held; this.held = null; this.report6(hx, hy, true); }
    this.held = null;
    this.report6(x, y, state !== 3);
  }
  report6(x, y, down) {
    this.uart0.push(down ? Uint8Array.of(9, x >> 4, y >> 4, ((x & 15) << 4) | (y & 15), 1, 1) : new Uint8Array(6));
  }
  tick() { if (this.held && this.uart0.pending() < 12) { const [x, y] = this.held; this.held = null; this.report6(x, y, true); } }
  frame(contacts) {                                   // mode B
    const r = this.ram, seq = this.seq = (this.seq + 1) >>> 0;
    const f = T_RING + ((seq - 1) & 63) * 64, n = Math.min(contacts.length, 6);
    r.zero(f, 64);
    r.st16(f + 4, n); r.st16(f + 6, (this.down.size ? 0 : 1) | (n > 1 ? 2 : 0));
    contacts.slice(0, n).forEach(([slot, x, y, state], i) => {
      const c = f + 16 + i * 8;
      r.st16(c, x); r.st16(c + 2, y); r.st16(c + 4, slot | (state << 8));   // u8 slot, u8 state
    });
    r.st(f, seq);
    r.st(T_HDR + 0x14, seq); r.st(T_HDR + 0x10, seq); // head last; Atomics.store orders it after the frame
    this.uart0.push(Uint8Array.of(0x5a, 0x5a));       // DBL1 doorbell: wakes Display
  }
  liftAll() { for (const [slot, [x, y]] of [...this.down]) this.contact(slot, x, y, 3); }
}

// ---------------------------------------------------------------- commands to the Open Runtime
export const OP = { PING: 1, STATUS: 2, TEXT: 3, KEY: 4, LAUNCH: 5, HOME: 6, LIST: 7, POWER: 15, SET: 18, SHELL: 19 };
export class Commands {
  constructor(ram, uart0, session, vshmTouch) {
    Object.assign(this, { ram, uart0, session, bell: vshmTouch, head: 0, evTail: 0, req: 0, logTail: 0 });
    this.waiting = new Map(); this.chain = Promise.resolve();
  }
  get ready() { return this.ram.ld(G_HDR) === VSHM && this.ram.ld(G_HDR + 8) === this.session; }
  /** One at a time: keeps text and keys in order and the single large answer unambiguous. */
  send(op, opts = {}) { const p = this.chain.then(() => this.submit(op, opts)); this.chain = p.catch(() => {}); return p; }
  submit(op, { flags = 0, arg0 = 0, arg1 = 0, text = '', timeoutMs = 15000 }) {
    const r = this.ram, body = new TextEncoder().encode(text);
    if (!this.ready) return Promise.reject(new Error('guest not ready'));
    if (body.length > 484) return Promise.reject(new Error('payload over 484 bytes'));
    if (((this.head - r.ld(G_HDR + 0x18)) >>> 0) >= 127) return Promise.reject(new Error('command ring full'));
    const id = (this.req = (this.req + 1) >>> 0) || (this.req = 1), c = C_RING + (this.head & 127) * 512;
    r.st(c, id); r.st16(c + 4, op); r.st16(c + 6, flags); r.st(c + 8, arg0); r.st(c + 12, arg1);
    r.st(c + 16, 0); r.st(c + 20, 0); r.st16(c + 24, body.length); r.st16(c + 26, 0); r.copyIn(c + 28, body);
    this.head = (this.head + 1) >>> 0;
    r.st(C_HDR + 0x10, this.head); r.st(C_HDR + 0x14, this.head);
    if (this.bell) this.uart0.push(Uint8Array.of(0xa5, 0xa5));   // else the runtime polls (at most ~50 ms)
    return new Promise((resolve, reject) => {
      this.waiting.set(id, resolve);
      setTimeout(() => { if (this.waiting.delete(id)) reject(new Error('timeout; do not resend, it may still run')); }, timeoutMs);
    });
  }
  /** Call every frame (or every 4-16 ms while a command waits): there is no guest-to-host interrupt. */
  drain() {
    const r = this.ram; if (!this.ready) return;
    const head = r.ld(G_HDR + 0x1c);
    if (((head - this.evTail) >>> 0) > 64) this.evTail = (head - 64) >>> 0;
    while (this.evTail !== head) {
      const e = E_RING + (this.evTail & 63) * 256, kind = r.ld16(e + 4), flags = r.ld16(e + 6), id = r.ld(e + 8);
      const status = r.ld(e + 12) | 0, arg0 = r.ld(e + 16), arg1 = r.ld(e + 20);
      let body;
      if (flags & 1) {                                // large answer: valid only while its number stands
        body = r.copyOut(BIG, Math.min(arg0, 32768));
        if (r.ld(G_HDR + 0x34) !== arg1) body = null;
      } else body = r.copyOut(e + 36, Math.min(r.ld16(e + 32), 220));
      this.evTail = (this.evTail + 1) >>> 0;
      const done = kind === 1 && this.waiting.get(id);
      if (done) { this.waiting.delete(id); done({ ok: status >= 0, status, arg0, arg1, text: body && new TextDecoder().decode(body) }); }
    }
  }
  async type(text) {                                  // at most 484 UTF-8 bytes each, whole characters
    let part = '', n = 0;
    for (const ch of text) {
      const k = new TextEncoder().encode(ch).length;
      if (n + k > 484) { await this.send(OP.TEXT, { text: part }); part = ''; n = 0; }
      part += ch; n += k;
    }
    if (part) return this.send(OP.TEXT, { text: part });
  }
  key(code, action = 2) { return this.send(OP.KEY, { arg0: code, arg1: action }); }
  home() { return this.send(OP.HOME); }
  launch(name) { return this.send(OP.LAUNCH, { text: name }); }
  async apps() { return JSON.parse((await this.send(OP.LIST)).text).apps; }
  power(what) { return this.send(OP.POWER, { arg0: what }); }    // 0 on, 1 off, 2 toggle, 3 power off, 4 reboot
  set(key, value) { return this.send(OP.SET, { text: `${key} ${value}` }); }
  query(line) { return this.send(OP.SHELL, { text: line }); }
  logs() {                                            // new bytes of the runtime's log
    const r = this.ram; if (!this.ready) return new Uint8Array();
    const head = r.ld(G_HDR + 0x28);                  // low word of the u64 is enough: 2^32 is a multiple of 32768
    let n = (head - this.logTail) >>> 0; if (n > 32768) n = 32768;
    const at = (head - n) & 32767, first = Math.min(n, 32768 - at), out = new Uint8Array(n);
    out.set(r.copyOut(L_RING + at, first)); out.set(r.copyOut(L_RING, n - first), first);
    this.logTail = head; return out;
  }
  telemetry() {
    const r = this.ram; if (!this.ready) return null;
    const text = (pa) => { const b = r.copyOut(pa, 32), z = b.indexOf(0); return new TextDecoder().decode(z < 0 ? b : b.subarray(0, z)); };
    for (let i = 0; i < 3; i++) {
      const s = r.ld(G_HDR + 0x80); if (s & 1) continue;
      const flags = r.ld(G_HDR + 0x84), pid = r.ld(G_HDR + 0x88), app = text(G_HDR + 0xa0), mode = text(G_HDR + 0xc0);
      if (r.ld(G_HDR + 0x80) === s) return { state: r.ld(G_HDR + 12), locked: !!(flags & 1), covers: !!(flags & 8), asleep: !!(flags & 16), homeReady: !!(flags & 256), pid, app, mode };
    }
    return null;
  }
}

// ---------------------------------------------------------------- side keys, battery, clock, power requests
export const Keys = {
  power(ram, down) {
    if (down) { ram.st(POWER + 68, 1); ram.st(POWER + 72, ram.ld(POWER + 72) + 1); ram.or(POWER + 52, 1); }
    else ram.st(POWER + 68, 0);
  },
  volume(ram, up, down) { ram.st(AUDIO, (up ? 1 : 0) | (down ? 2 : 0)); },        // held state, not a pulse
  headphones(ram, plugged) { ram.st(AUDIO + 4, plugged ? 1 : 0); },
  battery(ram, percent) { ram.st(POWER, clamp(Math.round(percent), 0, 100)); },
};
export function crc32(bytes) {
  let c = 0xffffffff;
  for (const b of bytes) { c ^= b; for (let k = 0; k < 8; k++) c = c & 1 ? (c >>> 1) ^ 0xedb88320 : c >>> 1; }
  return ~c >>> 0;
}
export function setClock(ram, unixMs) {               // RSM1; the runtime takes it within one loop pass
  const b = new Uint8Array(48), v = new DataView(b.buffer), old = ram.ld(RSM) === RSM1;
  const gen = (Math.max(old ? ram.ld(RSM + 4) : 0, old ? ram.ld(RSM + 52) : 0) + 1) >>> 0 || 1;
  v.setUint32(0, RSM1, true); v.setUint32(4, gen, true); v.setBigUint64(8, BigInt(Math.trunc(unixMs)) * 1000000n, true);
  crypto.getRandomValues(b.subarray(16));
  ram.copyIn(RSM + 8, b.subarray(8)); ram.st(RSM + 48, crc32(b));
  ram.st(RSM, RSM1); ram.st(RSM + 4, gen);            // generation last
  return gen;
}
/** Poll at 10-60 Hz. Returns 'off', 'reboot' or null. */
export function powerRequest(ram) {
  const w = ram.ld(POWER + 4);
  if (w === 2) return 'off';
  if (w === 3) { ram.st(POWER + 4, 0); return 'reboot'; }
  return null;                                        // 1: keep the machine running, the power key ends it
}

// ---------------------------------------------------------------- scroll wheel to one finger (port of ScrollTouch.swift)
export class ScrollTouch {
  constructor(send) { Object.assign(this, { send, state: 'idle', phased: false, sx: 0, sy: 0, gx: 0, gy: 0, tx: 0, ty: 0, px: 0, py: 0, downAt: 0, last: 0 }); }
  static THRESHOLD = 30; static QUIET = 150; static PATIENCE = 1000; static SETTLE = 8; static ROOM = 120;
  get engaged() { return this.state === 'pending' || this.state === 'down'; }
  /** dx, dy: guest pixels the finger should move (DOM wheel deltas negated and scaled). phase: 'none' for a DOM wheel. */
  scroll(px, py, inside, dx, dy, phase, mouseDown, now) {
    this.quiet(now);
    if (mouseDown) return this.stop(phase === 'began' || phase === 'changed');
    if (phase === 'began') { this.lift(); if (!inside) { this.state = 'ignored'; return; } this.begin(px, py, true); }
    else if (phase === 'changed') { if (!this.engaged || !this.phased) return; if (!inside) return this.stop(true); }
    else if (phase === 'ended') { if (!this.engaged || !this.phased) { this.state = 'idle'; return; } this.advance(dx, dy, now, true); return this.lift(); }
    else {
      if (this.state === 'ignored') this.state = 'idle';
      if (this.engaged && this.phased) this.lift();
      if (!inside) return this.lift();
      if (!this.engaged) this.begin(px, py, false);
      if (this.state === 'pending') this.point(px, py);
      this.last = now;
    }
    this.advance(dx, dy, now, false);
  }
  tick(now) { this.follow(now, false); this.quiet(now); }          // every animation frame, or at deadline
  interrupt() { this.stop(this.engaged && this.phased); }          // pointerdown, pointerleave, blur, hidden
  quiet(now) { if (this.engaged && !this.phased && now >= this.last + (this.state === 'down' ? ScrollTouch.QUIET : ScrollTouch.PATIENCE)) this.lift(); }
  begin(x, y, phased) { this.phased = phased; this.point(x, y); this.tx = this.ty = 0; this.state = 'pending'; }
  point(x, y) { this.sx = clamp(x, 0, W - 1); this.sy = clamp(y, 0, H - 1); }
  target() { return [Math.round(clamp(this.gx + this.tx, 0, W - 1)), Math.round(clamp(this.gy + this.ty, 0, H - 1))]; }
  over() { const x = this.gx + this.tx, y = this.gy + this.ty; return [x - clamp(x, 0, W - 1), y - clamp(y, 0, H - 1)]; }
  advance(dx, dy, now, last) {
    if (!this.engaged) return;
    const T = ScrollTouch.THRESHOLD;
    if (this.state === 'down') {                       // turned round at the edge: forget what went past it
      const [ox, oy] = this.over();
      if (ox && dx && dx > 0 !== ox > 0) this.tx -= ox;
      if (oy && dy && dy > 0 !== oy > 0) this.ty -= oy;
    }
    this.tx += dx; this.ty += dy;
    if (this.state === 'pending') { if (!last && (Math.abs(this.tx) > T || Math.abs(this.ty) > T)) this.grip(now); return; }
    const [ox, oy] = this.over();
    if (!last && (Math.abs(ox) > T || Math.abs(oy) > T)) {            // out of screen: let go, take hold again
      this.follow(now, true); this.send(3, this.px, this.py); this.tx = ox; this.ty = oy; this.grip(now); return;
    }
    this.follow(now, false);
  }
  grip(now) {
    const T = ScrollTouch.THRESHOLD, R = ScrollTouch.ROOM;
    this.gx = this.sx; this.gy = this.sy;
    if (this.tx > T) this.gx = Math.min(this.gx, W - 1 - R); if (this.tx < -T) this.gx = Math.max(this.gx, R);
    if (this.ty > T) this.gy = Math.min(this.gy, H - 1 - R); if (this.ty < -T) this.gy = Math.max(this.gy, R);
    this.state = 'down'; this.downAt = now; this.px = Math.round(this.gx); this.py = Math.round(this.gy);
    this.send(1, this.px, this.py);
  }
  follow(now, force) {
    if (this.state !== 'down' || !(force || now >= this.downAt + ScrollTouch.SETTLE)) return;
    const [x, y] = this.target(); if (x === this.px && y === this.py) return;
    this.px = x; this.py = y; this.send(2, x, y);
  }
  lift() { this.follow(0, true); if (this.state === 'down') this.send(3, this.px, this.py); this.state = 'idle'; }
  stop(ignoreRest) { this.lift(); if (ignoreRest) this.state = 'ignored'; }
}

// ---------------------------------------------------------------- DOM wiring
export const HID = { Enter: 0x28, Escape: 0x29, Backspace: 0x2a, Delete: 0x2a, Tab: 0x2b, ArrowRight: 0x4f, ArrowLeft: 0x50, ArrowDown: 0x51, ArrowUp: 0x52 };
/** View point (CSS px in the element's content box) to guest pixels. */
export const toGuest = (vx, vy, vw, vh) => [Math.min(W - 1, Math.trunc(clamp(vx / vw, 0, 1) * W)), Math.min(H - 1, Math.trunc(clamp(vy / vh, 0, 1) * H))];

export function attach(el, touch, commands, scroll) {  // el: the canvas, CSS aspect-ratio 720/1600, touch-action none, tabindex 0
  const at = (e) => { const b = el.getBoundingClientRect(); return [...toGuest(e.clientX - b.left, e.clientY - b.top, b.width, b.height), b]; };
  const slots = new Map(), moves = new Map();
  const free = () => { for (let s = 0; s < 6; s++) if (![...slots.values()].includes(s)) return s; return -1; };
  el.addEventListener('pointerdown', (e) => {
    if (e.pointerType === 'mouse' && e.button !== 0) return;
    scroll.interrupt(); el.focus(); const s = free(); if (s < 0) return;
    const [x, y] = at(e); if (touch.contact(s, x, y, 1)) { slots.set(e.pointerId, s); el.setPointerCapture(e.pointerId); }
  });
  el.addEventListener('pointermove', (e) => { if (slots.has(e.pointerId)) moves.set(e.pointerId, at(e)); });
  const flush = (id) => { const m = moves.get(id); if (m) { moves.delete(id); touch.contact(slots.get(id), m[0], m[1], 2); } };
  const end = (e) => { if (!slots.has(e.pointerId)) return; flush(e.pointerId); const s = slots.get(e.pointerId); slots.delete(e.pointerId); const p = touch.down.get(s); if (p) touch.contact(s, p[0], p[1], 3); };
  el.addEventListener('pointerup', end); el.addEventListener('pointercancel', end); el.addEventListener('lostpointercapture', end);
  el.addEventListener('pointerleave', () => { if (!slots.size) scroll.interrupt(); });
  el.addEventListener('wheel', (e) => {
    e.preventDefault(); const [x, y, b] = at(e), k = W / b.width;
    const px = (d) => e.deltaMode === 0 ? d * k : !d ? 0 : Math.sign(d) * Math.max(Math.abs(d) * (e.deltaMode === 1 ? 16 : b.height) * k, 48);
    scroll.scroll(x, y, true, -px(e.deltaX), -px(e.deltaY), 'none', e.buttons !== 0, performance.now());
  }, { passive: false });
  el.addEventListener('keydown', (e) => {
    if (e.metaKey || e.ctrlKey || e.isComposing || !commands.ready) return;
    if (HID[e.key]) commands.key(0x100 | HID[e.key]).catch(() => {});
    else if ([...e.key].length === 1) commands.type(e.key).catch(() => {});
    else return;
    e.preventDefault();
  });
  el.addEventListener('paste', (e) => { commands.type(e.clipboardData.getData('text/plain')).catch(() => {}); e.preventDefault(); });
  const letGo = () => { scroll.interrupt(); slots.clear(); moves.clear(); touch.liftAll(); };
  addEventListener('blur', letGo); document.addEventListener('visibilitychange', () => { if (document.hidden) letGo(); });
  return (now) => { for (const id of [...moves.keys()]) flush(id); scroll.tick(now); touch.tick(); commands.drain(); };   // once per animation frame
}
```

Frames with the synchronous doorbell (2.4), in the worker that runs the core, called by the UART1 DR store:

```js
// ctl: Int32Array in shared memory: [0] lock, [1] y0, [2] y1 (rows waiting for the presenter), [3] frame count
function onUart1Store() {                                         // Display is stopped in this store
  const seq = ram.ld(TAIL + 12);
  let y0 = Math.min(ram.ld(TAIL + 4), 1600), y1 = Math.min(ram.ld(TAIL + 8), 1600);
  if (ctl[3] === 0 || y0 >= y1) { y0 = 0; y1 = 1600; }
  while (Atomics.compareExchange(ctl, 0, 0, 1) !== 0) Atomics.wait(ctl, 0, 1);
  shadow.set(ram.u8.subarray(FB - PA0 + y0 * 2880, FB - PA0 + y1 * 2880), y0 * 2880);
  const empty = ctl[1] >= ctl[2];
  ctl[1] = empty ? y0 : Math.min(ctl[1], y0); ctl[2] = empty ? y1 : Math.max(ctl[2], y1); ctl[3]++;
  ram.st(TAIL + 16, seq);                                          // seen: the next commit rings again
  Atomics.store(ctl, 0, 0); Atomics.notify(ctl, 0);
}
function present() {                                               // main thread, once per animation frame
  if (Atomics.compareExchange(ctl, 0, 0, 1) !== 0) return;         // being written: next frame
  const y0 = ctl[1], y1 = ctl[2]; ctl[1] = ctl[2] = 0;
  if (y0 < y1) uploadRows(shadow, y0, y1);                         // texSubImage2D(0, y0, 720, y1-y0, RGBA) and .bgr in the shader, or writeTexture bgra8unorm
  Atomics.store(ctl, 0, 0); Atomics.notify(ctl, 0);
}
```
Zero `ctl` on a machine reset. The upload must have copied the data before the lock is released; `texSubImage2D` and `queue.writeTexture` do.

Putting it together:

```js
const vshmTouch = true;                                            // false until UART0 raises INTID 33
function boot() {
  machine.loadImages();                                            // qemu64.bin, initfs.cpio, root key: another spec
  const session = prepareBoot(ram, { vshmTouch, bell: machine.hasUart1, battery: 85 });
  touch = new Touch(ram, uart0, session, vshmTouch);
  commands = new Commands(ram, uart0, session, vshmTouch);
  scroll = new ScrollTouch((state, x, y) => touch.contact(0, x, y, state));
  reader = new FrameReader(ram);
  clockSet = false; machine.start();
}
function frame(now) {
  machine.hasUart1Hook ? present() : reader.poll(now, copyRowsToTexture);
  inputTick(now);                                                  // what attach() returned
  const t = commands.telemetry();
  if (!clockSet && t?.homeReady) { clockSet = true; setClock(ram, Date.now()); }
  const want = powerRequest(ram);
  if (want === 'off') return machine.stop();
  if (want === 'reboot') { machine.stop(); boot(); }
  requestAnimationFrame(frame);
}
async function pressHome() { return commands.ready ? commands.home() : homeGesture(); }
async function homeGesture() {                                     // needs no command ring
  const wait = (ms) => new Promise((r) => setTimeout(r, ms));
  touch.contact(0, 359, 1586, 1); await wait(100);
  for (const y of [1520, 1450, 1350, 1200, 1000, 840]) { touch.contact(0, 359, y, 2); await wait(35); }
  touch.contact(0, 359, 840, 3);
}
```
`touch`, `commands` and `scroll` are replaced on reset, so give `attach` an object that looks them up, or attach again.

## 14. What a first version needs

Mandatory:
1. Boot words of section 1.
2. Framebuffer read as B,G,R,X with the "DIRT" record: poll, copy rows, store `seen`. Word 0x49005000 = 0 if UART1 is missing.
3. One touch path. **Mode A** needs only UART0 FR and DR: right for the first light. **Mode B** needs INTID 33 and the VSHM headers: right for the product (less guest polling, fewer traps, several fingers).
4. Clamping, capture, and a lift on up, cancel, blur, hide and reset.
5. Home: the `HOME` command (command header only, no interrupt needed) or the finger gesture.
6. Watch power word 1 for 2 and 3.

Strongly advised next: power key, volume keys, `RSM1` clock, scroll wheel, typed text, telemetry for "starting / asleep / locked".
Later: UART1 hook for exact frames, app list and launch, logs, screenshot, time zone, battery and headphone controls, pinch, installs.

TinyARM must provide: PL011 at 0x09000000 with level INTID 33 and a host input queue; PL011 at 0x09040000 if BEL1 is set, ideally with a synchronous store hook; PL031 at
0x09010000; a stable address of guest RAM in shared memory; machine reset. The uncommitted `virt` machine in `tinyarm/src/tinyarm/{config,virt}.zig` already has models of the
three devices plus `words` and `displays`; for `displays[].frame_addr` give **0x798B500C** (`seq`).

## 15. Open points and risks

1. Nothing here ran against TinyARM. The protocol facts are from code and from the live QEMU process's arguments; the JavaScript only ran against a model.
2. **Memory order.** The page reads RAM while guest cores run in other workers. The guest relies on `dmb`/release stores (`mark_dirty`, VSHM). TinyARM must turn those into wasm atomics or
   `atomic.fence`, or an ARM host may see `seq` before the rows. The same holds for the guest's load-acquire of heads that the page writes.
3. Slow guest: see the end of section 12. Watch the power key's 320/420 ms windows, taps, and the Home gesture.
4. Reset semantics are taken from `run.py` and QEMU; no host reloads zeroed RAM on word 1 = 3 today. The A/B rollback record at 0x49300008 (`run.py:342-350`) must be handled by whoever owns the catalogs.
5. RSM1 at cold boot is INFERRED (section 8).
6. Multi-touch reaches the guest's routing code (`system/compositor/server.rs:1821-1824`) and goes only to apps that ask for it
   (`runtime/open/mod.rs:2586-2587`); not tried.
7. Word 0x49005000 = "BEL1" without a UART1 crashes Display; a wrong DBL1 value or a stale session makes touch dead with no message. Check displayReady within a few seconds of the first frame and say so in the UI.
