# TinyARM machine inventory and extension points (for a QEMU-virt raw-boot machine)

Written before the `virt` machine was built: TODO and WIP are from then. The machine as it is: `docs/VIRT.md` in
`vendor/tinyarm`.

Tree: V = vendor/tinyarm, branch f/virt, base = origin/f/jit = **9dfd173**.
Zig paths are V/src/tinyarm/<file>. **All line numbers are at commit 9dfd173** (`git show 9dfd173:src/tinyarm/X.zig`), because the
working tree is being edited in parallel and its lines move.

Marks
- (no mark) read in source, or in the shipped binaries where stated.
- RUN: seen in a probe run of a scratch native build by the previous reader.
- INFERRED: not confirmed. Everything said about QEMU's own behaviour is INFERRED unless a VioletOS file is cited (no QEMU here to compare).
- WIP: exists in the uncommitted working tree when this was written (read, not built or run by me).
- TODO: needed, and not in the working tree when this was written.

Sibling specs in this folder: sel4-machine.md (what the guest needs), host-services.md (NET2, VSHM, install mailbox), microterm-web.md
(web harness, OPFS disk), phone-controller.md, shell.md.
One correction to sel4-machine.md is in section 4.5 (lazy FPU).

## 0. What an implementer must not miss

1. EL0 use of CNTP needs CNTKCTL_EL1 (section 4.2). WIP done.
2. DCZID_EL0 must report DZP=1 at EL0 while SCTLR.DZE=0, or every app takes a fault in memset (4.3). **TODO**
3. An undefined instruction, BRK or trapped SYS taken **from EL1** is not delivered; under a JIT the VM exits with code 0 and no message (4.4). **TODO**
4. Secondary web workers run CNTVCT from their own time origin (4.6). Fix is commit 3dea18b on origin/fix/wasm-smp-monotonic-clock, not in f/jit. **TODO: port**
5. The web worker learns the core count only from a `-smp N` argument, never from the config (9.2). Pass `-smp 4`, or cores 1-3 never start. 
6. The page never receives the shared WebAssembly.Memory today; it must be posted to it (9.4). **TODO**
7. Input to an idle machine is seen within 5 ms, or at once if JS bumps the boot core's wake word (6.3).
8. The first web boot writes zeros over all 1 GiB of guest RAM (8.2). **TODO: avoid**
9. File I/O works only on core 0's worker (9.3), so virtio-blk service must stay in the core 0 hook (it does today).

## 1. Memory map of the existing ("aarch64", Linux) machine

boot.zig:5-26.

| Guest-physical | What |
|---|---|
| 0x0000_0000 - 0x0000_FFFF | low RAM, 64 KiB, zeroed |
| 0x0800_0000 | GICD (GICv2 on 1 core, GICv3 with >= 2 cores) |
| 0x0801_0000 | GICC, GICv2 only |
| 0x080A_0000 + n*0x2_0000 | GICR frame of core n (GICv3 only) |
| 0x0A00_0000 + i*0x1000 | virtio-mmio device i, SPI 16+i = INTID 48+i. **Stride 0x1000, not QEMU's 0x200** |
| 0x0F00_0000, 16 B | HTIF |
| 0x0F10_0000, 64 KiB | CLINT |
| 0x0F20_0000, 64 KiB | PLIC |
| 0x4000_0000 ... | RAM. Kernel at +0x80000, then initrd, FDT |

Generic timer frequency 62,500,000 Hz (`arch_timer_freq`). There is no PL011, PL031, PL061, fw_cfg or virtio-rng at the base.

## 2. The "virt" machine (target layout; WIP in virt.zig and devices.zig)

| Guest-physical | Device | Interrupt |
|---|---|---|
| 0x0800_0000 | GICD v3 | |
| 0x080A_0000 + n*0x2_0000 | GICR of core n | |
| 0x0900_0000, 4 KiB | PL011 UART 0 = console channel 0 | SPI 1 = INTID 33, level |
| 0x0901_0000, 4 KiB | PL031 RTC (no alarm) | SPI 2 = INTID 34, never raised |
| 0x0904_0000, 4 KiB | PL011 UART 1 = console channel 1, only if `uarts: 2` | SPI 8 = INTID 40, level |
| 0x0A00_0000 + n*0x200, n = 0..31 | virtio-mmio transport n | SPI 16+n = INTID 48+n, level |
| 0x4000_0000 ... | RAM | |

Everything else aborts (section 3.3). Not present: flash, fw_cfg, GPIO, PCIe, ITS, DTB.
VioletOS uses transports 0, 8, 16, 24 = 0x0A00_0000, 0x0A00_1000, 0x0A00_2000, 0x0A00_3000 = INTID 48, 56, 64, 72.
(With the old 0x1000 stride these addresses would be devices 0..3 with INTID 48..51: addresses match by luck, interrupts do not.
VioletOS polls virtio, so it would not notice; other guests would.)

Second UART: QEMU 11 has it at 0x0904_0000 (VioletOS maps it there; SPI 8 INFERRED). VioletOS touches it only when the word at
0x4900_5000 is 0x314C_4542. An absent UART 1 is an external abort, so if that word is set, `uarts` must be 2.

### PL011 registers the model must have (32-bit; WIP virt.zig `Pl011`)

| Off | Reg | Reset | Behaviour |
|---|---|---|---|
| 0x000 | DR | | read: next input byte (0 if none); write: transmit low 8 bits. Must work with CR = 0: the loader prints with no FR check and no init |
| 0x018 | FR | 0x91 | bit 0 CTS, 4 RXFE, 5 TXFF, 6 RXFF, 7 TXFE. BUSY (3) reads 0 |
| 0x024, 0x028, 0x02C | IBRD, FBRD, LCR_H | 0 | stored |
| 0x030 | CR | 0x300 | stored |
| 0x034 | IFLS | 0x12 | stored |
| 0x038 | IMSC | 0 | mask, 11 bits |
| 0x03C | RIS | | bits 4 (RX) and 6 (RT) = input not empty; bit 5 (TX) set by a DR write until cleared |
| 0x040 | MIS | | RIS & IMSC |
| 0x044 | ICR | | clears TX only. RX and RT follow the FIFO, so clearing before reading loses nothing |
| 0x048 | DMACR | 0 | stored |
| 0xFE0-0xFFC | ID | | 11 10 14 00 0D F0 05 B1, one byte per word |

Line = (RIS & IMSC) != 0, a level. It must fall when the input is empty: the VioletOS touch driver disables its IRQ for good after
2000 interrupts with no byte (sel4-machine.md 6.1).

## 3. MMIO dispatch

### 3.1 From an instruction to a device
1. Cpu.load/store translates VA to PA, then `MachineMemory.readInt` / `writeIntWithDeviceClear` (memory.zig:22-46, 74-99).
2. `slice()` (memory.zig:107-128): PA < low RAM size → low RAM; PA >= 0x4000_0000 → RAM (past its end: AccessCrossesRange);
   anything else → error.UnmappedAddress → `DeviceBus.read/write`.
3. A 64-bit access becomes two 32-bit ones: low half at addr first, then high half at addr+4. Devices never see 64 bits.
4. A device returning null → UnmappedAddress → synchronous external abort in the guest (DFSC 0x10 + level; RUN: ESR 0x9600_0010,
   FAR = the address). An access past the end of RAM gives DFSC 0x21 + level.

### 3.2 From the JITs
- Both JITs keep a per-core SoftTLB that maps VA pages to host pages. It holds only RAM: `physicalPagePtr` (memory.zig:53-68) returns
  null for anything else, so an MMIO page is never cached. Wasm: 32768 entries for each of read and write (wasm_jit/runtime.zig:38-40).
- A miss calls `helperFillTlb` (wasm_jit/runtime.zig:1940). It returns 0 for MMIO, the region exits with a tlb_miss reason, and the one
  instruction is executed by the interpreter through path 3.1.
- So **each MMIO access costs one region exit plus one interpreted instruction**. New devices need no JIT work. A polled register is slow
  relative to RAM; prefer shared-memory words for anything frequent.

### 3.3 Locks (devices.zig:828-860)
- `gic3.claims(addr)` is tested first. GICD and GICR accesses take only the GIC's own mutex.
- Everything else runs under `device_mutex` (`lockDevices`), from whichever core did the access. Register side effects are immediate.
- Queue work is not done by the accessing core. QueueNotify pushes into a 64-entry ring (`pushPendingNotify`, 980); after unlocking,
  the writer kicks core 0 (`notify_kick`). Core 0 services it in its next hook (section 6).
- WIP adds `host_work`, an atomic flag with the same kick, for UART output and for "input ring has room again".
- Rule for new devices: change state in readDevice/writeDevice under the lock; do host I/O only in the runtime hook.

## 4. CPU

### 4.1 Reset and power-on
- Boot core: `initWithAllocator(alloc, entry, fdt)` (aarch64_cpu.zig:1930-1946): PC = entry, **x0 = FDT address** (0 on virt), all else 0,
  EL1h, DAIF = 0x3C0, all system registers 0, ICC_PMR = 0xFF. RUN confirmed.
- PSCI CPU_ON target: `powerOnReset` (17515-17575): same reset, PC = entry, x0 = context id, clock shared with the boot core.
- SCTLR_EL1 resets to 0. QEMU's cortex-a53 resets to 0x00C5_0838 (INFERRED). VioletOS only read-modify-writes it: loader sets 0x1005,
  kernel sets 0x0400_9005 and clears 0x0300_0012. The difference that matters is DZE, zero in both (4.3). Others that differ:
  nTWI (16), nTWE (18), SA (3), SA0 (4, cleared by the kernel). With 0, WFI at EL0 would trap on hardware; TinyARM does not model
  nTWI/nTWE (INFERRED: no code tests those bits).
- MPIDR_EL1 = 0x8000_0000 | Aff0 = i%16 | Aff1 = i/16 on SMP; 0 with one core and no Shared.
- MIDR 0x410F_D034 (Cortex-A53).
- SPSel writes are ignored (EL1 always uses SP_EL1). ERET with SPSR[3:0] = 0 goes to EL0, anything else to EL1. seL4 is fine with both.

### 4.2 Timers
- One counter: CNTPCT == CNTVCT (`genericTimerCounter` 16187-16200), 62.5 MHz, from the host monotonic clock.
- Lines: CNTP → PPI 30, CNTV → PPI 27, both levels, updated by `smpRefreshTimers` (17734-17748).
- On wasm the comparison is made at most every 262,144 instructions while running (17707-17731), at once in WFI. Expect up to ~1 ms of
  lateness on a busy core; the kernel tick is 2 ms.
- Base commit: CNTKCTL_EL1 (S3_0_C14_C1_0, code 0xC708) is RAZ/WI, and at EL0 every CNTP_*, CNTV_* and CNTPCT access traps
  (`checkEl0SysregAccess` 15952-15965). VioletOS then polls forever: its root thread and Open Runtime program CNTP_TVAL/CTL at EL0,
  and the kernel sets CNTKCTL bit 9 only for threads that may.
- Required, and WIP: CNTKCTL_EL1 stored and read back; EL0 rules: CNTPCT if bit 0, CNTV_* if bit 8, CNTP_* if bit 9, else EC 0x18.
  CNTVCT and CNTFRQ stay always readable at EL0 (the JITs inline them; VioletOS always sets bit 1, Linux too).
- WIP also makes CNTx_TVAL reads return CVAL - counter (32 bits). At the base they return the last value written.
- EL0 timer writes are not inlined by any engine; they reach execMsr, so the one check covers interpreter and JITs.

### 4.3 DC ZVA and DCZID_EL0. TODO, highest risk
Facts
- seL4 never sets SCTLR_EL1.DZE (bit 14), and it resets to 0 here and on QEMU (INFERRED for QEMU).
- Every one of the 25 ELF files in the shipped initfs.cpio contains `mrs x, DCZID_EL0` and `dc zva` (counted in the binaries): musl memset uses DC ZVA
  when (DCZID & 0x1F) == 4, and skips it when bit 4 (DZP) is set.
- TinyARM always returns 4 and then traps the DC ZVA: aarch64_cpu.zig:16073 and 15988 (EC 0x18 → the kernel raises a user fault).

Per engine, at EL0 with DZE = 0

| Engine | MRS DCZID | DC ZVA |
|---|---|---|
| interpreter | 4 (aarch64_cpu.zig:16073) | traps, EC 0x18 (15988) |
| aarch64_fast (native only) | 4 (aarch64_fast.zig:4014) | not fused (2602) |
| wasm JIT | constant 4 (wasm_jit/compiler.zig:2472) | **executes, no DZE test** (compiler.zig:1411, emit_mem.zig:1947) |
| arm64 JIT | constant 4 (arm64_jit/compiler.zig:1806) | inlined only if DZE and UCI (runtime.zig:422), else interpreter → traps |

So on wasm the same memset works when hot and kills the app when cold.
Fix: return `4 | 0x10` when current_el == 0 and SCTLR.DZE == 0, else 4, in all four places. In the two JITs keep the constant only when EL != 0
or DZE is set, otherwise fall back to the step-one path (the existing `el0_sys_ok` shows how the arm64 JIT keys blocks on SCTLR).
Also gate the wasm JIT's DC ZVA on EL != 0 or DZE. Linux sets DZE, so it is unaffected; test aarch64_cpu.zig:23540 still holds.
Cheap fallback if this is late: allow DC ZVA at EL0 regardless of DZE (one line, 15988). Not architectural, but correct for this guest and faster.

### 4.4 Exceptions
- `tryTakeSyncException` (10424-10551) covers SVC, aborts, alignment, FP trap; for **SystemAccessTrap, BRK and UNDEFINED it returns false when taken
  from EL1**, and always when VBAR_EL1 == 0.
- Not delivered means: interpreter → the error ends the VM, exit code 78. JIT → `cpu.power_down = true` with no message, **exit code 0**
  (wasm_jit/runtime.zig:1912-1917, arm64_jit/runtime.zig:695-697). RUN: confirmed for UDF at EL1.
- For debugging a new guest this is costly. TODO: deliver EC 0 / 0x18 / 0x3C from EL1 to VBAR + 0x200, and when VBAR is 0 log PC and instruction and exit 78
  in every engine.
- HVC and SMC both reach the PSCI handler.
- ESR.ISS for SVC holds the immediate (seL4 uses svc #0 and #1).

### 4.5 FP access. Correction to sel4-machine.md
sel4-machine.md 3.4 says EL0 runs "for long stretches with FPEN = 0b01". The shipped kernel does not do that:
- All three return paths (kernel image offsets 0x10F14, 0x113D0, 0x19190) test TCB flag bit 0 (`fpuDisabled`). Only if it is set do they write FPEN = 01.
- Otherwise, if the thread is not the FPU owner, they call 0x16F44 (or its inline copy), which sets FPEN = 11, saves the old owner's registers, loads
  the new owner's, and returns with FPEN still 11.
- Nothing in the VioletOS sources sets that flag (grep of `fpuDisabled` and `TCBFlag`: only ellisTimer is used).
This matters because TinyARM runs EL0 code **only in the slow interpreter while FPEN != 3** (gates at aarch64_cpu.zig:2177, 2215, 2254). With this kernel
the JIT is always eligible. If an app thread is ever seen stuck in the interpreter, check CPACR first.

### 4.6 Clock on secondary web workers. TODO
`performance.now()` counts from each worker's own start. V/web/tinyarm-cpu-worker.js:25 returns it directly, so cores 1-3 have a counter
behind core 0's. The guest then sees time go backwards when a thread moves between cores.
Port commit 3dea18b (branch origin/fix/wasm-smp-monotonic-clock, 2 files, 22 lines): core 0's worker sends `bootTimeOriginMs: performance.timeOrigin`
in `init`; the CPU worker adds `performance.timeOrigin - bootTimeOriginMs`.

### 4.7 System registers
- Unimplemented at EL1: MRS reads 0, MSR is ignored, nothing is logged. At EL0: UNDEFINED (EC 0). Code: readSysReg 16032-16106, writeSysReg 16108-16177.
- Every register the VioletOS kernel uses (list in sel4-machine.md 3.1) exists, except CNTKCTL_EL1 (4.2), PMUSERENR_EL0
  (ignored, and the kernel skips it because PMUVer reads 0), and CCSIDR/CLIDR (read 0; the kernel's cache loops then do nothing).
- ID values: PFR0 0x0001_0000_0100_0011 on SMP (GIC sysreg interface), DFR0 6, ISAR0 0x0020_1001_1021_2120, ISAR1 0x0000_0011_0021_1002,
  MMFR0 5, MMFR2 0x1_0000_0000, CTR_EL0 0x9444_C004.
- To log unknown registers while bringing up a guest, add it at the `else => 0` arms of those two functions.

### 4.8 TLB and context switches
- Since v1.7.7 each core of the web build keeps the translations of 16 address spaces, by TTBR0_EL1 and ASID (`switchUserSpace`), and a space
  gets them back when the guest returns to it. Before, a TTBR0_EL1 write dropped all user entries, and every switch cost a refill: VioletOS's
  launcher went from 36 to 50 frames a second in slow drags with Chrome on a Snapdragon 8 Elite Gen 5.
- The kernel issues only local TLBIs and uses SGIs for other cores, which TinyARM handles.

## 5. GICv3 (gicv3.zig) and PSCI

- The GICv3 lives in `smp.Shared`. Base commit: created only for >= 2 cores (smp.zig:262); one core gets a GICv2, and GICR reads then abort (RUN).
  The virt machine needs Shared for one core too (WIP: check relaxed to >= 1).
- 128 INTIDs: SGI 0-15, PPI 16-31, SPI 32-127. Up to 64 cores.
- GICD_CTLR keeps only bit 1 and reads it back with ARE_NS (4) and DS (6) set; RWP always 0. TYPER = 3 | (cores-1)<<5 | 9<<19. PIDR2 0x3B.
- GICD registers other than IPRIORITYR accept 32-bit accesses only; 64-bit IROUTER writes arrive as two halves and work.
- GICR: CTLR 0, TYPER (affinity<<32 | cpu<<8 | Last<<4), WAKER, and the SGI frame at +0x1_0000. WAKER resets to ProcessorSleep|ChildrenAsleep (line 80), and a core gets **no
  interrupt until ProcessorSleep is cleared** (551-573). The kernel clears it.
- ICC_*_EL1: PMR, IAR1, EOIR1, HPPIR1, BPR1, CTLR (EOImode, PRIbits), SRE = 7, IGRPEN1, DIR, RPR, SGI1R. EOImode 1 with DIR works.
- Limits: no Group 0, LPI, ITS, extended SPI. IGROUPR is stored and unused.
- Checked against the kernel's whole GIC sequence (sel4-machine.md 5.1): compatible, no change needed.
- Device side: `setSpiLevel(intid, level)` (183), `setPpiLevel` (200). Both kick the target core. All SPIs are level inputs.

PSCI (aarch64_cpu.zig:17890-17916, smp.zig:463-476), HVC or SMC, 32-bit function id in w0:
VERSION → 0x1_0000; FEATURES; CPU_OFF; CPU_ON 0x8400_0003 / 0xC400_0003 → 0, -2 bad target, -4 already on, -5 on pending; AFFINITY_INFO;
MIGRATE_INFO_TYPE → 2; SYSTEM_OFF; SYSTEM_RESET; all else, including CPU_SUSPEND, → -1.
**SYSTEM_RESET powers off** and cannot be told apart by the host. VioletOS uses neither (its power state is a RAM word), so this is only a PR nicety.

## 6. Run loop, hooks, sleeping, waking

### 6.1 Hooks (virtio_runtime.zig:362-386, main.zig:225)
Core 0 runs `stepHook` every 10,000 instructions, in practice every ~131,072 under the wasm JIT because a compiled chunk must end first
(wasm_jit/runtime.zig:1445), and once for each WFI wait. Order: stop request, clock, (WIP: UART output), virtqueue notifies, ready queues, network,
ports, console input, snapshot. It runs under `device_mutex` with the core marked not running.
There is no early exit for a pending notify: block latency while core 0 is busy is up to one chunk.

### 6.2 WFI (smp.zig:598-629, aarch64_cpu.zig:10187-10201)
Sleep = min(next CNTP, next CNTV, 1 s), on the futex word `per_cpu[i].wake` (smp.zig:170, a u32). On wasm this is a futex wait in linear memory.
On wasm the boot core's wait is **capped at 5 ms**, since it has no other way to notice host input. `kick(i)` (423-442) adds 1 to the word and wakes it.

### 6.3 Waking the guest from JavaScript
The page or any worker holding the memory:
```js
// wake = info.wake_host (byte address in linear memory, see 9.5)
const w = new Int32Array(memory.buffer);
Atomics.add(w, wake >>> 2, 1);
Atomics.notify(w, wake >>> 2, 1);
```
Do this after writing the input to the stdin ring. A sleeping core 0 returns, runs its hook, reads stdin, fills the PL011, raises INTID 33.
Without it the delay is at most 5 ms. If core 0 is busy, the input is taken at the next hook either way.
Do not write the wake word before `state` is `running` (9.5).

## 7. Devices, consoles, backends

### 7.1 virtio-mmio (devices.zig:14-310)
- Modern only: Magic 0x7472_6976, Version 2, VendorID 0xFFFF. DeviceFeatures word 1 = 1 (VERSION_1). DriverFeatures are ignored. Status reads back as written
  (FEATURES_OK stays set). Registers below 0x100 are 32-bit only; config space at 0x100 any size; ConfigGeneration 0.
- QueueNumMax: 16 for console, block, rng; 256 for net and 9p.
- IRQ line = InterruptStatus != 0.
- Base: SPI = 16 + position in the device list; order consoles, ports, net, drives, 9p shares. On virt: SPI = 16 + slot.
- An empty transport must read Magic, Version 2, DeviceID 0, and must not abort (WIP).

### 7.2 Block
- Requests handled: IN, OUT, FLUSH, DISCARD, WRITE_ZEROES (virtio_runtime.zig:621-681); others UNSUPP. Synchronous, in the core 0 hook.
- **VioletOS needs feature bit 9 (FLUSH) offered and bit 5 (RO) clear.** The base offers neither bit. WIP: virt drives offer FLUSH if writable (and fsync on it), RO if not.
- `drive0` is read-only by default, so the main disk needs `readonly: false`.
- The driver sends one 512-byte sector per request, gives up on a disk whose request takes over 500 ms of guest time, and never sleeps while waiting (it spins on used.idx on core 2; sel4-machine.md 6.5 and 8).
  Keep the disk in memory reachable synchronously from core 0's worker; persist it in the background.

### 7.3 Net (network.zig:44-160)
- Backends: `none`, `wsproxy[=host]` (native only), `socket[=listenfd=N]` (WASI only: each frame is a u32 big-endian length plus the packet, max 64 KiB).
  V/web provides no socket hooks; microterm's worker does.
- `-net` replaces the config's NICs. `-mac` sets the address; default 02:00:00:00:00:01. WIP: `mac` and `driver: "none"` in the config.
- VioletOS's radio test wants an ARP reply for 10.0.2.2 within 500 ms, asked from 10.0.2.15 / 52:54:00:56:00:01. QEMU's user network answers even with restrict=on (INFERRED).
  With `none` the packet is dropped and only Settings "Test Radio" fails; real networking uses the NET2 page (host-services.md). Optional TODO: a tiny ARP responder.

### 7.4 Entropy (WIP)
DeviceID 4, one queue, fills device-writable buffers with host random bytes, up to 64 KiB per request, used.len = bytes written. VioletOS asks for 32 bytes.

### 7.5 Console channels and stdio framing
- Output: frames on stdout, one line each: byte 0x1E, then `MTMUX1|D|<channel>|<lower-case hex>` and `\n` (virtio_runtime.zig:1363-1383).
  With the C API's output callback set, raw bytes go there instead.
- Input: frame 0x1E `MTMUX1|I|<channel>|<hex>\n`. Bytes outside a frame go to the default channel (`-console-channel`, 0). Other kinds: O open, C close, for ports.
  Channels 0-15 consoles, 64-127 ports. A frame is at most 64 KiB; a channel queues at most 256 KiB and drops the oldest.
- At the base, input is held until init prints ten `=` (1068-1097), and output is scanned for that marker (1385). **Both must be off on virt** (WIP: `openConsoles`).
- Acceptance markers (1435-1450) power the VM off after a TINYARM boot line, an `aarch64` line and an Alpine version line. VioletOS prints none, but a shell session on UART 0 could.
  Suggest skipping them on virt.
- WIP mapping: UART 0 = channel 0 (whole lines at once, partial after 2 ms), UART 1 = channel 1 (never held). So a touch bell from the host is the frame
  `\x1eMTMUX1|I|0|5a\n`, and a frame bell from the guest arrives as `\x1eMTMUX1|D|1|46\n`.

## 8. Config, images, RAM

### 8.1 Config keys (config.zig:252-428; JS-like object, comments and 0x integers allowed, unknown keys skipped)
Base: version, machine ("aarch64"), memory_size (MiB), bios, kernel, initrd, cmdline, drive0..3 {file, readonly}, eth0 {driver, ifname}, consoles 1-16, ports 0-64,
fsN {...}, rtc_local_time (ignored).
WIP for "virt": machine "virt"; `cpus` (overridden by -smp); `images` [{file, addr}] up to 16; `words` [{addr, value}] u32 little-endian, up to 256, stored after the images;
`entry`; `uarts` 0-2; `rng` {slot}; `slot` 0-31 in driveN/ethN (absent: first free); `mac` in ethN; `displays` [{addr, width, height, stride, format, frame_addr}] up to 2.
kernel, initrd and cmdline are refused on virt.

The VioletOS machine in that syntax (addresses from the QEMU command line in the task and sel4-machine.md 7):
```js
{
  version: 1, machine: "virt", memory_size: 1024, cpus: 4, uarts: 2,
  images: [
    { file: "tinyarm64.bin", addr: 0x48000000 },
    { file: "initfs.cpio", addr: 0x4a000000 },
    { file: "rootkey",     addr: 0x49003000 },   // 64 bytes, keep with the disk
    { file: "wifi-ssid",   addr: 0x49001100 },   // 20-byte records
    { file: "wifi-wpa2",   addr: 0x49001200 },   // 36-byte records
  ],
  words: [
    { addr: 0x49001000, value: 1 },  { addr: 0x49002000, value: 85 },
    { addr: 0x49000000, value: 0 },  { addr: 0x49000010, value: 0 },
    { addr: 0x4900003c, value: 0x44424c31 },     // "1LBD" in memory; see 11.1
    { addr: 0x49005000, value: 0 },              // frame bell off; see 9.6
  ],
  entry: 0x48000000,
  drive0: { file: "emulator.disk", readonly: false, slot: 0 },
  drive1: { file: "emulator.disk.packages", readonly: false, slot: 24 },
  eth0: { driver: "none", slot: 8 },
  rng: { slot: 16 },
  displays: [ { addr: 0x79450000, width: 720, height: 1600, stride: 2880, format: "XR24", frame_addr: 0x798b500c } ],
}
```
`mac` for eth0 can stay unset: the guest sends and expects its own constant 52:54:00:56:00:01 (services/radio/gateway.rs:8, 105-134) whatever the device's address is.

### 8.2 Loading and guest RAM
- `loadRawImages` (boot.zig:135-186) lays out bios/kernel/initrd/FDT; `LoadedImage` = {ram, low_ram, layout, ram_mapped, ram_source}. WIP `loadVirtImages` reads files straight into RAM.
- Native RAM is anonymous mmap, zero on demand. On wasm it comes from wasm_allocator and is **memset to 0 in full** (boot.zig:104-109, 151; WIP keeps this for virt), which commits 1 GiB at boot.
  Pages fresh from memory.grow are already zero. TODO: zero only reused pages, or allocate the RAM with memory.grow directly.
- Native, WIP: `--ram-file <path>` creates, truncates and maps the file shared, like QEMU's memory-backend-file. Offset in the file = PA - 0x4000_0000. This lets the existing Mac host code read the framebuffer and rings.

### 8.3 Snapshots (snapshot.zig)
Magic TASNAP01, machine_format 4 (56), key = hash over the layout of CPU, GIC, virtio and console structs. **Not supported on wasm** (41); microterm's tree and origin/feat/wasm32-snapshots have a web version.
WIP refuses snapshots on virt. To support them later: save Pl011, Pl031, transport map and host_work, add their sizes to the hash, raise machine_format, drop the init-handshake stop condition.
New Cpu fields (cntkctl_el1) already change the hash, so old snapshot files are rejected cleanly.

## 9. Wasm build and the JavaScript interface

### 9.1 Build (build.zig:183-265)
`/opt/zig-0.17.0/zig build web -Dwasm-jit=true` → zig-out/web/{tinyarm.wasm, index.html, *.js}. RUN by the previous reader: 17.9 s, 2,399,433 bytes.
wasm32-wasi with threads. Memory is imported and shared: initial 512 pages (32 MiB), maximum 65536 (4 GiB). Table exported and growable.
- Exports: `_start`, `wasi_thread_start`, `tinyarm_wasm_cpu_entry(arg)`, `__stack_pointer`, `__indirect_function_table`; WIP `tinyarm_machine_info() -> i32`.
- Imports: `env.memory`; `wasi_snapshot_preview1.*`; `tinyarm_host.tinyarm_wasm_spawn_cpu(cpu, arg, stack_top) -> i32`, `tinyarm_jit_caps() -> u32`,
  `tinyarm_jit_init_slots(n) -> i32`, `tinyarm_jit_compile(ptr, len, slot) -> i32`, `tinyarm_jit_free(slot)`, and since v1.7.11
  `tinyarm_jit_collect()`.
- tinyarm.wasm only starts with the scripts of its own version. Browsers may keep scripts for four hours, because Cloudflare
  replaces the `no-cache` of `_headers`. So the page asks for `/vm/vm-worker.js?v=<hash>`, and each worker hands the query on.
- The page must be cross-origin isolated: COOP same-origin and COEP require-corp (V/web/serve.py does it).

### 9.2 Workers
- Core 0: web/tinyarm-worker.js. Page → worker: one `{type: "boot", wasmUrl, packFiles: [{path, buffer} | {path, url, size}], stdinBuffer, initialStdin, args, env, jitEnabled, maxMemoryPages, programName}`.
  Worker → page: `{type: "stdout" | "stderr", buffer}` (transferred), `{type: "status", status, detail, code}`.
- `_start` runs synchronously until power-off, so **the core 0 worker handles no message after boot**; `stdin` messages sent later are never seen. Live input must use shared memory.
- Cores 1..N-1: tinyarm-cpu-worker.js, spawned before boot, waiting on a mailbox SharedArrayBuffer (64 * 16 bytes; slot = cpu*4: [0 state, 1 arg, 2 stackTop]).
- Since v1.7.8 `TinyArmJitHost` and the `init` message of tinyarm-cpu-worker.js take `maxTouchPoints`, and the page has to pass its
  `navigator.maxTouchPoints` on: Safari on an iPad says that it is a Mac, and its workers cannot see the touch points. The JIT keeps
  to smaller limits there.
- What the JIT does depends on the browser's engine, which `detectFeatureBits` of tinyarm-jit.js tells the emulator. Safari compiles
  only a fixed number of regions with its optimizing compiler, those that prove hot. v1.7.8 left out regions without a loop on iPhones
  and iPads, which made interpreters such as Python almost three times slower there; since v1.7.9 they get a quarter of that number.
  Since v1.7.10 the cores share one pool of compiled regions, and an idle core gives back what others need. The pool has 12,288 regions
  on Chrome, where regions with equal code count once: V8 shares their machine code. Regions on Chrome are smaller and optimized
  before their first use. Every region costs the browser's process a few memory mappings, also after it was replaced, until V8
  collects garbage. Android allows 65,530 of them and ends a page that needs more. v1.7.10 reached that after minutes of heavy work
  on eight cores; since v1.7.11 the emulator has V8 collect in time, and stays below 40,000.
- The apps have no GPU: games draw every pixel on the emulated CPU, and copying a finished picture to the page takes about 1 ms.
  So a 3D game is as fast as the JIT's floats and V registers. Since v1.7.13 a picture of Arrakis takes a
  fifth to a third less time, and fused multiply-add is compiled for Safari before 27.3 too, which has no relaxed SIMD: before,
  the interpreter ran every FMADD and FMLA there.
- N comes from `parseSmpCount(args)` only (tinyarm-worker.js:116-127, 223, 267). With `cpus: 4` in the config but no `-smp 4` in args, spawn returns -1.
  TODO: pass `-smp 4`, or have the worker read `cpus`.
- `args` for the config: `["-smp", "4", "--config", "/pack/config"]` (the default config path is /pack/config, main.zig).

### 9.3 Files
- `packFiles` become a browser_wasi_shim tree. `buffer` files are read-only in-memory inodes; `url` files are fetched lazily by HTTP range.
- A writable disk needs a new inode class with synchronous read/write/size/sync. microterm does it with an OPFS worker (microterm-web.md 2.1). 1 GiB sparse: store only written chunks.
- CPU workers have a minimal WASI: fd_write to 1 and 2 only, path_* → ENOSYS, other fds → EBADF.

### 9.4 Shared memory
- The WebAssembly.Memory is made in the core 0 worker (tinyarm-worker.js:244-253) and is not sent to the page. TODO: post `{type: "memory", memory, info}` after instantiation and before `_start`.
  A shared Memory can be structured-cloned to the page and to other workers of the same agent cluster.
- After any memory.grow, old `memory.buffer` views keep working for their old length but do not cover new pages. Re-read `memory.buffer` when building views, at the latest when `state` becomes running.
- Guest RAM is one contiguous range of linear memory: byte offset of guest PA = ram_host + (PA - 0x4000_0000). It does not move while the machine runs.

### 9.5 Machine info (WIP machine_info.zig; little-endian C layout)

| Off | Type | Field |
|---|---|---|
| 0 | u32 | magic 0x4D52_4154 ("TARM") |
| 4 | u32 | version 1 |
| 8 | u32 | state: 0 none, 1 running (stored last, seq-cst) |
| 12 | u32 | display_count |
| 16 | u64 | ram_addr, guest-physical, 0x4000_0000 |
| 24 | u64 | ram_size, bytes |
| 32 | u64 | ram_host, address in linear memory |
| 40 | u64 | wake_host, address of the boot core's wake word (0 on native) |
| 48 | u64 | stop_host, address of a byte: 1 asks the machine to stop (0 on native) |
| 56 + 32*i | u64, u64, u32, u32, u32, u32 | addr, frame_addr, width, height, stride, format (fourcc) |

Call `tinyarm_machine_info()` on the core 0 instance before `_start`; the address is static. Read `state` with Atomics.load; the rest only when it is 1.
Gap: `publish()` stores `state` but does **not** notify, so an Atomics.wait/waitAsync on it would only end by timeout. Add a futex wake after the store, or poll from JS.

### 9.6 Drawing the screen
- Pixels: PA 0x7945_0000, 720 x 1600, stride 2880, u32 0xXXRRGGBB little-endian, so memory order B, G, R, X. Canvas ImageData wants R, G, B, A:
  swap in a WebGL/WebGPU shader (upload as RGBA, swizzle .bgr, alpha 1) rather than per pixel in JS. putImageData and texSubImage2D may refuse views on shared memory: copy the dirty rows to a private array first.
- Tail words at PA 0x798B_5000 (guest = G, host = H writes): [0] G 0x5452_4944 valid, [1] G first dirty row, [2] G end row (exclusive), [3] G sequence, [4] **H** sequence copied, [5],[6] G bell armed.
- Recommended for the web: bell off (word 0x4900_5000 = 0) and compare word [3] once per requestAnimationFrame. It costs one Atomics.load per frame, no MMIO, no stdout frame.
  Still store [4] after copying: the guest merges dirty rows with those not yet taken, so if [4] never follows [3], [1]..[2] only grow, up to the whole screen.
- Order for the host: n = load([3]); read [1], [2]; copy the rows; store([4], n); if load([3]) != n, repeat. Use Atomics for [3] and [4].
- With the bell on, the guest rings UART 1 (one 'F') only when [4] equalled the sequence before its bump, so at most one ring is outstanding.

### 9.7 Stdin ring (tinyarm-worker.js:13-92; page side index.html:640-660)
SharedArrayBuffer: Int32 [0] read index, [1] write index, data from byte 8, capacity = byteLength - 8. Indices are already reduced modulo capacity; equal = empty, so capacity - 1 bytes fit.
The page writes data, then Atomics.store(ctrl, 1, write), then does 6.3. Use one writer, or a lock: two writers can corrupt a frame.

## 10. File-by-file change list

"Native" says what the native command line gets.

| File | Change | State | Native |
|---|---|---|---|
| config.zig | keys of 8.1, limits, errors | WIP | same config file works |
| virt.zig (new) | Pl011, Pl031, slot assignment, words, display checks, unit tests | WIP | same |
| machine_info.zig (new) | struct of 9.5, publish/withdraw | WIP; add a notify on `state` | reachable through the C API |
| boot.zig | loadVirtImages; no FDT; skip the 1 GiB memset on wasm | WIP; memset TODO | `--ram-file` |
| memory.zig | none | | |
| devices.zig | VirtioKind.rng, FLUSH/RO bits, initVirt, readVirt/writeVirt, uartInput, host_work, setSpi | WIP | same |
| virtio_runtime.zig | UART output and input through channels 0 and 1, serviceEntropy, real flush, openConsoles | WIP | UART 0 on stdio in MTMUX1 frames, not raw like QEMU `-serial stdio` |
| | skip acceptance markers on virt | TODO, small | |
| aarch64_cpu.zig | CNTKCTL_EL1 and EL0 timers, live TVAL | WIP | also fixes native |
| | DCZID.DZP (4.3) | **TODO** | also needed natively |
| | EL1 undefined/BRK/SYS trap delivery, loud exit (4.4) | TODO | exit 78 instead of 0 |
| wasm_jit/compiler.zig, emit_mem.zig | DCZID constant and DC ZVA gate (4.3) | **TODO** | |
| arm64_jit/compiler.zig, aarch64_fast.zig | DCZID constant | **TODO** | needed on Apple Silicon hosts |
| wasm_jit/runtime.zig, arm64_jit/runtime.zig | do not turn an undelivered exception into a silent power-off | TODO | |
| smp.zig | Shared for one core; idle checks host_work | WIP | |
| | SYSTEM_RESET distinct from OFF | optional | |
| gicv3.zig | none | | |
| network.zig | `mac`, driver "none" | WIP | |
| | ARP reply for 10.0.2.2 | optional | |
| main.zig | machine kinds, virt loading, `cpus`, `--ram-file`, inspection output, export tinyarm_machine_info, refuse snapshots on virt | WIP | `tinyarm --config violet.cfg -smp 4 --ram-file ram.bin` |
| lib.zig, include/tinyarm.h | export tinyarm_machine_info with the C struct | TODO (header unchanged) | embedders read the framebuffer; tinyarm_console_input(0, bytes) rings the touch bell |
| snapshot.zig | none while refused | | |
| tests.zig | register the new files | WIP | `zig build test` |
| web/tinyarm-worker.js | bootTimeOriginMs; core count from `-smp`; post memory and info; writable inode | **TODO** | |
| web/tinyarm-cpu-worker.js | clock offset (3dea18b) | **TODO** | |
| web/tinyarm-display.js (new) | view of 9.5, dirty-row copy of 9.6, wake helper of 6.3 | TODO (named by machine_info.zig, not present yet) | |
| docs/VIRT.md (new) | machine map, config keys, JS interface | TODO (named by virt.zig, not present yet) | |

Suggested tests: a small bare-metal image on virt that checks (a) UART output with CR = 0, (b) UART input → INTID 33 → line falls after the read, (c) EL0 CNTP with and without CNTKCTL bit 9,
(d) DCZID at EL0 with DZE 0 and 1 in interpreter and JIT, (e) CPU_ON for cores 1-3 with context, (f) empty transport reads, (g) rng and block round trip on slots 16, 0 and 24.

## 11. Open questions and risks

1. **DBL1 value.** The task text gives `0x44424331` for word 0x4900_003C. The guest compares with **0x4442_4C31** (targets/qemu/fixture.c:22), and the Mac app
   writes that constant (companion/mac/VioletAgent/EmulatorShmRing.swift:94). With 0x44424331 the guest falls back to 6-byte polled contacts, so touch bells would be read as contact bytes. Use 0x44424C31.
2. DCZID/DC ZVA (4.3) not fixed in the working tree when read: expect random app faults until it is.
3. Speed. Unknown until measured: 2 ms ticks on four cores, spinning cores (block driver, kernel lock) on machines with fewer than four free cores. Guest watchdogs use CNTVCT, which is host
   time, so a slow boot can hit the 20 s supervisor stall limit (sel4-machine.md 10). A scaled counter would be the lever; none exists today.
4. A browser may refuse a 4 GiB shared memory; the worker then tries down to 512 MiB (8192 pages), too small for 1 GiB of guest RAM plus JIT and disk. Fail with a clear message below ~24576 pages (1.5 GiB, estimate).
5. No QEMU was available, so nothing here was compared with it at run time, and I did not boot the VioletOS image on TinyARM.
6. WIP items were read once in a moving tree and neither built nor run by me. Re-check them against the final commit.
