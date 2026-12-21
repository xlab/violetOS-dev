# VioletOS AArch64 (qemu64) image: what the virtual machine must provide

For: TinyARM (`/Users/xlab/dev/xlab/violetos-dev/vendor/tinyarm`, branch `violetos/sel4-virt`, base `9dfd173`) replacing QEMU `virt`.

Marks: [S] read in source, [D] read in a disassembly of the shipped binary, [I] INFERRED, not confirmed.
Nothing here was tested by booting the image; it is all from reading sources and binaries.

Path short names used below:
- `P/` = `/Users/xlab/Developer/VioletOS/` (private branch, matches the prebuilt image; preferred)
- `U/` = `/Users/xlab/dev/xlab/violetos-dev/VioletOS/` (upstream 3ffe268b)
- `T/` = `/Users/xlab/dev/xlab/violetos-dev/vendor/tinyarm/src/tinyarm/`
- `K:0x..` = offset in the kernel image (file offset 0x1000+x; VA 0xffffffffc0000000+x; PA 0x40000000+x)
- PA = guest physical, VA = guest virtual. All words are little-endian u32 unless stated.

Related specs in this folder: `host-services.md` (NET2 relay, install mailbox, VSHM, hot-swap, initfs), `tinyarm.md` (emulator inventory).

## 0. Image identity

| File (`/Users/xlab/dev/xlab/violetos-dev/packs/source/app-bundle/`) | Bytes | SHA-256 |
|---|---|---|
| qemu64.bin | 8,474,352 (0x814ef0) | 242e3bac108e2f1025f3f213b8dad9b45df348f06df329c12556ef0707067c83 |
| initfs.cpio | 57,614,992 | 5bdff2dcb33e697723fdc600273eaccf62f9bda89a86a35ecc64345261adcb47 |
| qemu64.json | 245 | 95bf1eca896f7481cd0a1b029656dfcd71a164d344d0c63daa6b246af477e3de |

These are byte-identical to the files in the installed Mac app (hashes compared), so all [D] facts apply to the packs copy.
qemu64.json: load = entry = 1207959552 (0x48000000), cores 4.
App manifest: `virt,gic-version=3`, `cortex-a53`, 4 cores, 1G.

Upstream vs private [S, `diff -rq`]: `boot/`, `kernel/`, `platform/`, `targets/qemu64/` are identical, and `targets/qemu/` differs only in a test. In `system/` only compositor and sentinel files differ on this target.
`services/` (display/process.rs, net/{proto,server}.rs, storage/violetfs/seal.rs) and about 17 files of `runtime/open/` differ. None of these is the machine contract as far as I read, but the bodies of those diffs were not reviewed; re-check net/display before booting an upstream build.

## 1. Machine summary

| Item | Requirement |
|---|---|
| CPU | 4 cores (exactly; the kernel's boot core waits for all four), ARMv8.0-A (Cortex-A53), start at **EL1h**, MMU off, IRQs masked. No EL2/EL3 needed. MIDR 0x410fd034 is right |
| RAM | **1 GiB at 0x40000000-0x7fffffff**, zero at reset except what section 7 loads |
| GIC | v3, GICD 0x08000000, GICR 0x080a0000 stride 0x20000, system-register CPU interface, affinity 0.0.0.N |
| Timers | CNTV PPI 27, CNTP PPI 30, CNTVCT; CNTFRQ 62,500,000 |
| PSCI | `hvc #0`, only CPU_ON (0xc4000003) |
| UART0 | PL011 at 0x09000000, SPI 1 = **INTID 33** |
| UART1 | PL011 at 0x09040000, output only, no IRQ; untouched if PA 0x49005000 = 0 |
| RTC | PL031 at 0x09010000, RTCDR read only |
| virtio-mmio v2 | blk 0x0a000000, net 0x0a001000, rng 0x0a002000, blk (packages) 0x0a003000; **all polled, no IRQ** |
| DTB | none used (kernel gets x4 = x5 = 0) |

QEMU reference command: `P/companion/mac/VioletAgent/BundledEmulator.swift:942-1040`, `P/tools/run.py:128-240`.

## 2. Boot sequence

### 2.1 Reset state for core 0
PC = 0x48000000, EL1h, SCTLR.M/C/I = 0, DAIF masked. x0-x30 are not read before being written [D].
SCTLR_EL1 reset value matters, because the kernel only does read-modify-write (2.4). QEMU's cortex-a53 value is 0x00C50838 [I, from memory of QEMU source]. See checklist item C3.

### 2.2 Stage stub (first 4096 bytes of the file) [D; `P/targets/qemu64/stage.S`]
Words at 0x48000000: `10008000 d2a80001 58000142 f8408403 f8008423 f1002042 54ffffac d5033f9f d5033fdf d2a81009 d61f0120`:
`adr x0,.+0x1000; movz x1,#0x4000,lsl 16; ldr x2,=0x813ef0; 1: ldr x3,[x0],#8; str x3,[x1],#8; subs x2,x2,#8; b.gt 1b; dsb sy; isb; movz x9,#0x4080,lsl 16; br x9`.
So file offset = PA - 0x40000000 + 0x1000. Equivalent shortcut: load file[0x1000..] at 0x40000000 and start at 0x40800000.

### 2.3 Loader at 0x40800000 [D; `P/targets/qemu64/entry.S:46-131`]
1. `msr DAIFSet,#0xf`; `isb`; CurrentEL must be 4 (EL1), else `wfi` loop at 0x40800184.
2. 32-bit writes: GICR_IGROUPR0 of core 0 (PA 0x080b0080) = 0xffffffff; read GICD_TYPER (0x08000004) & 0x1f = N; GICD_IGROUPR1..N (0x08000084 + 4*(n-1)) = 0xffffffff.
3. MMU: MAIR_EL1 = 0x0000aaff440c0400; TCR_EL1 = 0xb5103510 | (ID_AA64MMFR0_EL1[2:0] << 32); TTBR0_EL1 = 0x40801000; TTBR1_EL1 = 0x40803000; `isb`; `ic iallu`; `tlbi vmalle1`; `dsb`; `isb`; SCTLR_EL1 |= 0x1005 (M, C, I).
   - TCR: T0SZ = T1SZ = 16 (48-bit VA), 4 KiB granules in both halves, 8-bit ASID, no TBI, no HA/HD.
   - MAIR index: 0 nGnRnE, 1 nGnRE, 2 GRE, 3 NC, 4 WB, 5 WT.
   - Tables: L0[0] = 0x40802003; L1[0] = 0x60000000000601 (**1 GiB block**, PA 0, device, UXN+PXN); L1[1..3] = (n<<30)|0x711 (1 GiB blocks); L0[511] = 0x40804003; L1[511] = 0x40805003; L2[0] = 0x40000711, L2[1] = 0x40200711 (2 MiB blocks for the kernel at VA 0xffffffffc0000000). The walker needs level 1 and level 2 block descriptors.
4. CPACR_EL1 = 0x300000; sp = 0x40813ef0; call `verify64` (0x40808000); CPACR_EL1 = 0. x0 = 0 means refused: stop.
5. PSCI: for core 1..3: x0 = 0xc4000003, x1 = core, x2 = 0x408000f4, x3 = core, `hvc #0`.
6. TPIDR_EL1 = 0; x0 = 0x40400000 (root image start), x1 = 0x40580000 (end), x2 = 0x40300000 (PA-VA offset), x3 = 0x100000 (root entry), x4 = x5 = 0; `br 0xffffffffc0000000`.

Secondary cores enter 0x408000f4 at EL1h, MMU off, **x0 = context = core number**. They write GICR_IGROUPR0 at 0x080b0080 + (core<<17), build the same MMU state, set TPIDR_EL1 = core, and jump to the kernel with the same arguments.

### 2.4 Verified boot [S `P/boot/`, `P/targets/qemu64/verify.c:36-53`; D]
- Manifest at PA 0x4080b4a8: "VBM1", key 2, version 1, "QEMU", kernel_len 0x25e000, root_len 0x180000, apps_len 0, flags 0. ECDSA P-256 over SHA-256, in software (BearSSL); it hashes 4,055,040 bytes. **initfs.cpio is not bound**, so it may be changed freely.
- Rollback floor at PA 0x47870000, 3 words: all zero = no floor. Otherwise 0x4C464256 ("VBFL"), floor, ~floor. Leave it zero; garbage there refuses the boot (reason 5).
- Output: 32-bit stores of each byte to 0x09000000 with **no FR check and no UART initialisation**. The model must print even while CR.UARTEN = 0.
  - Success: `VioletOS loader: verified boot, system version 1\n`
  - Refusal: `VioletOS loader: boot refused, reason N\n` (1 Format, 2 Target, 3 Key, 4 Signature, 5 Version, 6 Unbound, 7 Kernel, 8 Root, 9 Apps)
- This line is the only serial output of a normal boot I found; later progress is in RAM (section 9).

### 2.5 Kernel head and init [D]
- `msr SPSel,#1`; SCTLR_EL1 |= 0x4009005 (M, C, I, UCT bit 15, UCI bit 26) and &= ~0x3000012 (A, SA0, E0E, EE). **DZE (bit 14), UMA, nTWI, nTWE, SA keep their reset values.**
- TPIDR_EL1 = stack | core (12 low bits = core). VBAR_EL1 = 0xffffffffc0010000.
- ID_AA64PFR0.FP must not be 0xf. ID_AA64DFR0.PMUVer of 0 or 0xf skips the PMUSERENR_EL0 write. TinyARM's 0x...0006 is fine.
- CNTKCTL_EL1 = 2; timer and GIC set-up (sections 4 and 5).
- Kernel spinlock (CLH) with SMP remote calls over SGIs. Cores spin while waiting, so all four vCPUs need to make progress concurrently.

## 3. CPU features

### 3.1 System registers used by the kernel [D, complete list]
CCSIDR_EL1, CLIDR_EL1, CSSELR_EL1, CNTFRQ_EL0, CNTKCTL_EL1, CNTP_CTL_EL0, CNTP_CVAL_EL0, CNTV_CTL_EL0, CNTV_CVAL_EL0, CNTV_TVAL_EL0, CNTVCT_EL0, CPACR_EL1, DAIF, DAIFSet/Clr, ELR/ESR/FAR/SPSR_EL1, FPCR, FPSR, ICC_{BPR1,CTLR,DIR,EOIR1,HPPIR1,IAR1,IGRPEN1,PMR,SGI1R,SRE}_EL1, ID_AA64DFR0_EL1, ID_AA64PFR0_EL1, MPIDR_EL1, PMUSERENR_EL0, SCTLR_EL1, SP_EL0, SPSel, TPIDR_EL0, TPIDR_EL1, TPIDRRO_EL0, TTBR0_EL1, TTBR1_EL1, VBAR_EL1. The loader adds CurrentEL, ID_AA64MMFR0_EL1, MAIR_EL1, TCR_EL1.

CLIDR = 0 is acceptable: the set/way loops test LoC and skip (K:0x904). With CCSIDR = 0 the one unconditional loop (K:0x15e5c) runs once.

### 3.2 System registers used at EL0
| Register | Who | Needed behaviour |
|---|---|---|
| CNTVCT_EL0, CNTFRQ_EL0 (read) | everything | allowed (EL0VCTEN is always 1) |
| CNTP_TVAL_EL0, CNTP_CTL_EL0 (write; CTL also read by supervisor) | supervisor timekeeper and Open Runtime | allowed only while CNTKCTL_EL1.EL0PTEN (bit 9) = 1, else EC 0x18 |
| CTR_EL0 (read) | supervisor, Display, Open Runtime, python3 | allowed (UCT = 1); 0x9444c004 is fine |
| DCZID_EL0 (read) | every app (musl memset) | **DZP (bit 4) must be 1 while SCTLR.DZE = 0** |
| TPIDR_EL0 (r/w) | apps | normal |
| FPCR, FPSR | process manager, c64, python3 | normal, and subject to CPACR.FPEN |
| `dc cvac/cvau/civac`, `ic ivau` | supervisor, Display, Open Runtime, python3 | allowed (UCI = 1) |

### 3.3 Instructions
- Built for ARMv8.0 cortex-a53 with outline-atomics off (`P/tools/build_initfs.py:52-54`). Kernel atomics are ldaxr/stlxr, ldar/stlr.
- LSE, AES, SHA, SHA512, PMULL and CRC32 encodings exist in apps (ring, zlib, compiler-rt) behind run-time detection. The Open Runtime passes no AT_HWCAP (aux entries: PHDR, PHENT, PHNUM, PAGESZ, ENTRY, RANDOM; `P/runtime/arch/mod.rs:518-530`), so they should not run [I]. TinyARM implements them anyway.
- NEON/FP is used heavily by apps and by musl memset/memcpy.
- Kernel cache/TLB operations [D]: `dc cisw, csw, civac, cvac, cvau, ivac`; `ic ialluis, ivau`; `tlbi aside1, vae1, vmalle1`. **The TLBIs are local, not inner-shareable**: remote cores are flushed through an SGI remote call, so SGI delivery is a correctness requirement for memory isolation.
- Idle loop: K:0x114d8 `wfi; b .-4`, SPSR 0x145 (EL1h, IRQ unmasked). WFI must wake on any pending enabled interrupt.
- No SMC on this target.

### 3.4 Exceptions
Vectors in use: 0x200 (EL1 sync = kernel panic path), 0x280 (EL1 IRQ, only from idle), 0x400 (EL0 sync), 0x480 (EL0 IRQ). 0x380 and 0x580 are plain `eret`; everything else halts.

| EC | Meaning here |
|---|---|
| 0x15 | `svc #0` = Linux syscall, number in x8, delivered to the Open Runtime; `svc #1` = native seL4, number in x7 (-1 Call and -2 ReplyRecv take fastpaths). **ESR.ISS[15:0] must hold the immediate** (K:0x108a4). ELR is after the svc |
| 0x07 | EL0 FP/SIMD use while CPACR.FPEN != 3 → lazy FPU switch, instruction is retried |
| 0x20, 0x24 | EL0 instruction/data abort; FAR, DFSC, WnR are used for demand paging and copy-on-write |
| 0x18 | EL0 CNTP access without the grant → user exception |
| other | user exception → fault handler (Open Runtime delivers a signal, or the supervisor restarts the service) |

**Lazy FPU:** the kernel writes CPACR_EL1.FPEN = 0b01 (EL0 traps, EL1 allowed) whenever the thread being resumed does not own the FPU on that core, and 0b11 when it does. EL0 code therefore runs for long stretches with FPEN = 0b01.

**CNTKCTL_EL1** is read-modify-written at each thread switch: `was = mrs; want = was with bit 9 = thread flag; if (want != was) msr` (`P/kernel/sel4/aarch64/ellis_timer.h:28-40`; K:0x10ee8, 0x113a4, 0x12a44, 0x19160, 0x1dfb0). Reads must return the written value. The test app abi64 (in this initfs) checks that an ordinary app cannot use CNTP.

## 4. Timers

| Timer | INTID | User | Programming |
|---|---|---|---|
| Virtual (CNTV) | 27, level | kernel tick, each core | CNTV_TVAL = CNTFRQ*2/1000, CNTV_CTL = 1: **2 ms, 500 Hz per core** (K:0x1ad0-0x1b1c) |
| Physical (CNTP) | 30, level | EL0 timekeeper | CNTP_TVAL = ticks (max 0x7fffffff), CNTP_CTL = 1; CNTP_CTL = 0 stops; isb |

- Users of CNTP: `P/platform/sel4/include/vm.h:70-71` (supervisor timekeeper thread on core 0 at the top priority, `P/system/supervisor/timekeeper_thread.h`) and `P/runtime/open/sel4.c:288-299`. The kernel delivers PPI 30 through an IRQ-handler notification.
- **Self-tests:** the Open Runtime arms 1 ms and requires the notification within **50 ms of guest time** (`P/runtime/open/sys.rs:90-114`). On success it logs `event-driven: the timer works; ...`; on failure `no timer: polling at priority ...`, and then it polls forever at 100% CPU. The supervisor's timekeeper has the same kind of test and fallback. **Treat the "no timer" line as a machine bug.**
- CNTFRQ is read once at boot. Constraints: >= 1000, and `freq*20` must fit a signed 32-bit int (`P/system/supervisor/supervisor.c:3741, 3118-3147`), so **CNTFRQ < 107 MHz**. Use 62,500,000 (QEMU TCG, and TinyARM's present value). Do not report 1 GHz.
- **Every guest timeout is measured in CNTVCT ticks.** Nothing calibrates the counter against another clock at boot. So the rate at which CNTVCT advances relative to host time is the global speed knob (section 10).
- The counter must be monotonic and common to all cores.

## 5. GICv3

Kernel mappings: GICD VA 0xffffffffffe00000, GICR VA 0xffffffffffe10000 (four frames of 0x20000).

### 5.1 Access sequence [D, K:0x1580-0x1a00; S `P/kernel/sel4/aarch64/gic-v3-mmio.py`]
1. Distributor (boot core): waits RWP (bit 31) of GICD_CTLR clear; reads GICD_TYPER; for SPIs writes ICFGR 0xc08+ = 0 (level), IPRIORITYR 0x420+ = 0xa0a0a0a0, ICENABLER 0x184+ = ~0, ICPENDR 0x284+ = ~0 (all 32-bit); **GICD_CTLR = 0x12** (ARE_NS | EnableGrp1NS); polls bit 31 for up to 125,000 counter ticks; then **64-bit stores** to GICD_IROUTER(32..) at 0x6100 + 8*n, value = boot core's MPIDR & 0xff00ffffff, for (TYPER & 0x1f)*32 entries.
2. Redistributor (each core): **64-bit read of GICR_TYPER (+8)** of frames 0..3; [63:32] must equal Aff3.Aff2.Aff1.Aff0 of MPIDR_EL1. No match in four frames is fatal.
3. GICR_WAKER (+0x14): if ChildrenAsleep (bit 2) is set, clears bit 1 and polls until bit 2 clears (125,000 ticks).
4. SGI frame (+0x10000): ICACTIVER0 (0x380) = ffffffff; IPRIORITYR 0x400-0x41c = a0a0a0a0; ICENABLER0 (0x180) = ffff0000; ISENABLER0 (0x100) = 0000ffff; ICFGR1 (0xc04) = 0; waits for GICR_CTLR bit 31 clear.
5. CPU interface: ICC_SRE_EL1 = 7, BPR1 = 0, PMR = 0xff, CTLR |= 2 (**EOImode = 1**), IGRPEN1 = 1.

At run time: IAR1 → handle → EOIR1 (priority drop) → DIR (deactivate). Preemption points read HPPIR1; INTID >= 1020 (tested as `(x & 0xfffc) >= 0x3fc`) means none. IPIs use ICC_SGI1R_EL1 with affinity routing and a target list.

IGROUPR is written only by the loader. Requiring group 1 is optional for the model; ignoring groups works.

### 5.2 Interrupts in use
| INTID | Source | Trigger | Core |
|---|---|---|---|
| 0-15 | SGIs, kernel remote call and reschedule | edge | all |
| 27 | CNTV | level | each |
| 30 | CNTP | level | the core that armed it (supervisor and Open Runtime are on core 0) |
| 33 | UART0 (SPI 1) | level | core 0; only in DBL1 mode |

**No virtio (48+n), RTC (34) or UART1 interrupt is ever enabled.** Driving those lines is harmless.

## 6. Devices

Access is by EL0 services through device mappings made from the table in `P/system/supervisor/supervisor.c:1083-1189`. Each device page is mapped whole (4 KiB), and all accesses are 32-bit unless noted. An absent device must read without a fault.

### 6.1 UART0, PL011 at 0x09000000 → Touch service (VA 0x09003000) [S `P/targets/qemu/fixture.c`]
Host to guest it is a byte doorbell (or legacy touch input); guest to host it carries the loader line.

DBL1 mode is on when PA 0x4900003c (word 15 of 0x49000000) is **0x44424C31**.
(The task text for this spec said 0x44424331. The source says 0x44424c31, `fixture.c:22`, and `BundledEmulator.swift:1021` writes `EmulatorShmRing.dblMagic`, the same value.)

Start-up sequence in DBL1 mode: read DR while FR bit 4 (RXFE) is clear; LCR_H (0x2c) = 0x70; CR (0x30) |= 0x301; IFLS (0x34) = 0; ICR (0x44) = 0x7ff; IMSC (0x38) = 0x50 (RXIM | RTIM).
On IRQ 33: read FR/DR for up to 64 bytes; byte **0x5a** = touch frame waiting in the VSHM touch ring, **0xa5** = VSHM command or bulk data waiting; read MIS (0x40); ICR = 0x50.
**More than 2000 IRQs that carry no byte make the guest disable the IRQ for good**, so the line must fall when the FIFO is empty.

Registers to model: DR 0x00, FR 0x18 (RXFE bit 4, TXFF bit 5 = 0, TXFE bit 7 = 1), LCR_H 0x2c, CR 0x30, IFLS 0x34, IMSC 0x38, RIS 0x3c, MIS 0x40, ICR 0x44. A sufficient receive model: RIS bits 4 and 6 = FIFO not empty; line = (RIS & IMSC) != 0; ICR has no effect while the FIFO is not empty. FIFO of at least 32 bytes (host coalesces: one 0x5a covers any number of frames).

Without DBL1 the service polls DR for 6-byte contact packets (word 15 = 0). Prefer DBL1.

### 6.2 UART1, PL011 at 0x09040000 → Display (VA 0x09840000)
Touched only if PA 0x49005000 word 0 = 0x314C4542 ("BEL1"). Then CR = 0, IMSC = 0, LCR_H = 0x70, CR = 0x101, and one 32-bit store of 'F' (0x46) to DR per frame ring, no FR read (`P/services/display/process.rs:515-525, 1284-1295`). A ring is sent only when the host had caught up; the handshake is in section 8. In TinyARM a DR store can directly notify the UI thread. With the word 0 the host polls the tail instead.

### 6.3 PL031 RTC at 0x09010000 → Radio (VA 0x09004000)
RTCDR (+0x00) = Unix seconds, u32. Used for the TLS clock only.

### 6.4 virtio-mmio, common
Registers read or written: 0x000 Magic 0x74726976, 0x004 Version **2**, 0x008 DeviceID, 0x010 DeviceFeatures, 0x014 DeviceFeaturesSel, 0x020 DriverFeatures, 0x024 DriverFeaturesSel, 0x030 QueueSel, 0x034 QueueNumMax, 0x038 QueueNum, 0x044 QueueReady, 0x050 QueueNotify, 0x060 InterruptStatus, 0x064 InterruptACK, 0x070 Status, 0x080/084 Desc, 0x090/094 Driver (avail), 0x0a0/0a4 Device (used), 0x100+ config.
On QEMU the transports have a 0x200 stride; VioletOS uses slots 0, 8, 16 and 24, whose addresses 0x0a000000 + 0x1000*k (k = 0..3) equal TinyARM's own 0x1000-stride slots 0..3.
Absent transport: reads must return DeviceID 0 (or a wrong magic), not an abort.

| Addr | DeviceID | Driver | DMA page | When |
|---|---|---|---|---|
| 0x0a000000 | 2 blk | Storage | 0x49200000 | boot, /data and installed apps |
| 0x0a001000 | 1 net | Radio | 0x49201000 | only Settings "Test Radio" |
| 0x0a002000 | 4 rng | Radio | 0x49202000 | only the TLS test |
| 0x0a003000 | 2 blk | supervisor (package catalog) | 0x49203000 | once at boot (`volume_load`), and on package commit |

### 6.5 virtio-blk [S `P/services/storage/block.rs:53-168`; the package volume uses the same driver shape]
- Init: Status = 0 and must read back 0; 1; 3. DeviceFeaturesSel = 1: **bit 0 (VERSION_1) required**. Sel = 0: **bit 9 (FLUSH) required, bit 5 (RO) must be clear**. Driver features: FLUSH in word 0, VERSION_1 in word 1. Status = 11 must keep bit 3. Capacity = config 0x100 (lo), 0x104 (hi), in sectors, >= 2.
- Queue 0: QueueNumMax >= 8; QueueReady must read 0; QueueNum = 8; descriptors at page+0, avail +128, used +160; QueueReady = 1; Status = 15.
- One request at a time, 3 descriptors: 16-byte header at +256, 512 bytes of data at +512, 1 status byte at +272. Types 0 read, 1 write, 4 flush (header → status only). QueueNotify = 0, then **spin on used.idx**; used.id must be 0 and status 0; ACK = InterruptStatus.
- **A request that takes longer than 500 ms of guest time retires the disk for the life of that process.**
- Every 512-byte sector is a separate request and notify. Disk throughput is therefore 512 B per (notify + device turnaround), so do not round-trip through another worker on each sector if avoidable; keep the disk in shared memory.
- Disk sizes: Mac app 1 GiB main + 4 MiB packages, sparse zeros (`BundledEmulator.swift:652-654`); run.py 16 MiB main. Layouts by size (`P/services/storage/extent.rs:81-130`): >= 2^21 sectors (1 GiB): apps at sector 2^19 (2^20 sectors), data at 2^19+2^20 (2^18 sectors). Otherwise apps at 4096 (up to 24576 sectors), data at 28672 (4096 sectors) if the disk reaches sector 32768; a disk of 2048 to 32767 sectors uses the small data layout, sectors 1120-2047 (`extent.rs:75-77, 114-115`). An all-zero disk is formatted on first boot. **16 MiB is the smallest size with the normal layout; 1 GiB sparse is needed for large app bundles.**

### 6.6 virtio-net and virtio-rng
- net [S `P/services/radio/gateway.rs`]: only VERSION_1, 12-byte header, queue size 2. RX q0 desc +0, avail +32, used +48, buffer +512 (1600 B). TX q1 the same at +128, buffer +2304. MAC 52:54:00:56:00:01, guest 10.0.2.15, gateway 10.0.2.2, test ethertype 0x88b5. ARP probe 500 ms, tunnel 5500 ms.
- rng [S `P/targets/qemu/tls_platform.c`]: one 32-byte device-writable buffer at +256, used.len must be 32, 1000 ms.
- **Apps' networking does not use virtio-net.** It uses the NET2 pages (see `host-services.md`).

## 7. What the host must place in RAM before starting core 0

| PA | Value |
|---|---|
| 0x48000000 | qemu64.bin |
| 0x4a000000 | initfs.cpio (cpio newc; window 96 MiB, mapped read-only) |
| 0x49003000 | root key blob, 64 B: "VRK1", u32 1, key[32] not all zero, SHA-256(first 40 bytes)[0..24]. Keep it with the disk: a different key makes the encrypted volume unreadable. Missing or invalid = volume CLOSED (`P/tools/root_key.py:49-62`, `P/services/storage/mount.rs:44-46`) |
| 0x49001000 | 1 (Wi-Fi on) |
| 0x49001100 + i*20, i < 8 | network record {u32 id = crc32(name) or 2 if 0, u8 name[16]} |
| 0x49001200 + i*36 | {u32 flags bit 0 WPA2, bit 1 "stalls"; u8 pmk[32] = PBKDF2-HMAC-SHA1(password, ssid, 4096)} (optional) |
| 0x49001400 | GPS fix {u32 0x47505331, f64 lat, f64 lon} (optional; 20 bytes, unaligned doubles) |
| 0x49002000 | battery percent, e.g. 85 |
| 0x49000000 | 0 (watchdog off) |
| 0x49000010 | 0 (scenario NORMAL) |
| 0x4900003c | 0x44424C31 (DBL1) |
| 0x49005000 | 0x314C4542 if a bell is modelled on UART1, else 0 |

Everything else zero. In particular 0x47870000 (floor), 0x49300014 (report word 5; 1 shortens the stall limit to 2 s), 0x49400000/0x49600000/0x49800000 (catalogs; zero = the built-in one).
Writes must be complete before core 0 starts.

## 8. Physical memory map

| PA | Size | Owner | Use |
|---|---|---|---|
| 0x40000000 | 16 MiB | kernel | kernel 0x40000000 (4 MiB), root task 0x40400000 (0x180000), loader 0x40800000 (0x40000) |
| 0x41300000 | 0xd00000 | kernel | kernel-managed memory |
| 0x42700000 | 0x1500000 | kernel | kernel-managed memory |
| 0x47870000 | 12 B | host | rollback floor |
| 0x48000000 | 0x814ef0 | host | staged image |
| 0x49000000 | 4K | both | Touch fixture: w0 watchdog enable, w2 kick (guest writes 0x1971 if w0 = 1), w4 scenario, w5-9 guest counters, w15 DBL1 |
| 0x49001000 | 4K | both | Radio: w0 bit 0 online; w1 guest: 1 = radio off; records as above |
| 0x49002000 | 4K | both | Power [S `P/targets/qemu/power.rs:1-30`]. Host writes: w0 battery %; w2 temperature in milli-degrees C (0 no sensor, 0xffffffff sensor failed); w3 CPU load % + 1 (**0 = not supplied, assumed full load**); w13 wake lines, cleared by the guest (bit 0 power key, 1 touch, 3 network); w14 wake alarm in ms; w17 power key held; w18 power key press count. Guest writes: **w1 0 awake, 1 suspend, 2 power off, 3 reboot**; w4 thermal level; w5-w7 operating point; w8 flags; w9, w10 wake locks; w11 governor runs; w12 1 while suspended to idle (machine keeps running); w15 last wake; w16 screen request (0 none, 1 wake, 2 sleep) |
| 0x49003000 | 4K | host | root key (Storage; Sentinel read-only) |
| 0x49005000 | 4K | host | BEL1 word (Display, read-only) |
| 0x49100000 | 0x11000 | both | install mailbox |
| 0x49120000 | 0x60000 | both | VSHM (touch ring, commands, events, log) |
| 0x491a0000 | 4K | host | VAUD host header "VAUH" 0x48554156 |
| 0x491a4000 | 4K | guest | VAUD guest header "VAUD" 0x44554156 |
| 0x491b0000 | 128K | guest | VAUD ring, 32,768 stereo S16LE frames at 48 kHz |
| 0x49200000 | 4 x 4K | guest | virtio DMA pages, in transport order |
| 0x49204000 | 0xb000 | guest | legacy audio |
| 0x49220000 | 4K | guest | Open Runtime log ring "OLOG" |
| 0x49230000 | 0xd0000 | both | NET2 sockets (0x49272000 is not mapped) |
| 0x49300000 | 4K | both | supervisor report: w0/w1 test nonce/echo, **w2 generation (+1 on each system rewire)**, w3 catalog source, w4 last failed component, w5 test knob |
| 0x49400000 | 2M | host | staged catalog |
| 0x49600000 | 2M | host | previous catalog |
| 0x49800000 | 1M | host | catalog inbox |
| 0x49a00000, 0x49c00000 | 2M each | supervisor | local and new catalog |
| 0x4a000000 | 96M | host | initfs (Open Runtime VA 0x10000000, read-only) |
| 0x50000000 | 128M | guest | app memory pool |
| 0x58000000, 0x58800000 | 0x466000 each | guest | app surfaces 0 and 1 |
| 0x59000000 | 16M | host | hot-swap window "VHSP" (Open Runtime VA 0x18000000) |
| 0x60000000 | 256M | guest | app memory pool |
| 0x70000000 | 128M | kernel | kernel objects for apps |
| 0x78000000 | 4M | guest | camera frames (drawn by the guest itself) |
| **0x79450000** | 0x465000 | guest | **scanout 720 x 1600, 4 bytes per pixel, stride 2880** |
| 0x798b5000 | 4K | both | framebuffer tail |

Framebuffer tail, 32 words at 0x798b5000 [S `P/system/compositor/display.rs:27-43, 818-836, 885-937`]:

| Word | Writer | Meaning |
|---|---|---|
| 0 | guest | "DIRT" = 0x54524944 |
| 1, 2 | guest | first changed row and end row (exclusive), merged with rows the host has not taken yet |
| 3 | guest | sequence, +1 per change, written last after a release fence |
| 4 | **host** | sequence the host has finished copying |
| 5, 6 | guest | 0x314C4542 and 1 while the bell is armed, else 0 and 0. The host only reads them; it arms the bell with PA 0x49005000 before boot |
| 16+ | guest | statistics |

Handshake: the guest bumps word 3, does a full barrier, and rings UART1 only if word 4 equals the sequence from before the bump. So at most one ring is outstanding. The host must, in this order: read word 3 (= n) and the rows, copy the rows, store word 4 = n, full barrier, read word 3 again; if it is not n, go round again before sleeping. Use sequentially consistent Atomics for both words. **A host that never writes word 4 gets one ring and then none.** The Open Runtime writes the same record (`runtime/open/scanout.rs`).

VSHM touch ring (host → Display) [S `P/services/display/shm_touch.rs`]:
- Header PA 0x49120000 (host writes): +0 magic 0x4d485356, +4 version 1, +8 session (non-zero), +0x10 head (free-running u32).
- Ring PA 0x49121000: 64 slots of 64 bytes, slot = index & 63: +0 u32 seq, +4 u16 count (max 6), contacts at +0x10 + 8*i: u16 x, u16 y (screen pixels), u8 slot, u8 state (1 down, 2 move, 3 up).
- Ack PA 0x49122000 (guest writes): +0 magic, +4 version, +8 session, +0xc tail, +0x10 last seq, +0x14 UI mode, +0x18 UI flags, +0x1c frame count, +0x20 u64 last touch ns, +0x28 u64 now ns.
- Order: write the slot, then a release store of head, then send byte 0x5a on UART0 RX.

SMP placement [S `P/system/supervisor/service_core.h`]: Storage on core 2, Radio on core 3, all other services on core 0; apps may run on the other cores.

## 9. Following the boot from the host

OLOG ring, PA 0x49220000: word 0 = 0x474F4C4F, word 1 = total bytes written (free-running), data from byte 8, 4088 bytes, position = total % 4088. The same text goes to the VSHM log ring (32 KiB at PA 0x49130000) once a session exists.

Expected order (`P/targets/qemu/test_system.py`, AARCH64_LAYERS). Note the deliberate fault probes: the image faults the network bridge, Bluetooth service and file bridge once each on purpose; those restarts are normal.
1. Serial: `VioletOS loader: verified boot, system version 1`
2. `[open] memory: the process manager holds the pool`
3. `[open] net: the network bridge (component 28) answers (online 3)`, then its probe fault and restart
4. `[open] bluetooth: the Bluetooth service (component 23) answers (controller off)`, then its probe
5. `[open] /data: ` and `[open] /data: integrity record made`
6. `[open] files: the file bridge (component 29) answers (start 1); ...`, then its probe
7. `[open] installed apps: `, `[open] policy: `, `[open] ready: N files in /apps image, M MiB for apps`
8. `[open] event-driven: the timer works; waiting for events at priority ...`
9. `[open] scheduling: static priorities, 4 cores online`
10. `[open] started /apps/home as pid `, `home: ready`, `home: shown`

## 10. Time-outs that a 5-50x slower machine can trip

All in guest time (CNTVCT), so all scale with the counter rate.

| Limit | Where | Effect | Risk when slow |
|---|---|---|---|
| **20 s stall** per service lane, Runtime heartbeat, focused app | `supervisor.c:3118-3152`, `limit = freq*20` | whole-system rewire (report w2 increments); **5 faults without a healthy 20 s between them → supervisor stops** (`supervisor.c:3791, 3907`) | high from about 10x [I] |
| 50 ms for a 1 ms timer | `runtime/open/sys.rs:90` and the supervisor timekeeper | permanent polling, 100% CPU | medium: scheduling latency of core 0 |
| 500 ms per block request | `services/storage/block.rs` | disk dead for that process | low if the disk is in memory; high with async storage per sector |
| 500 ms timekeeper freeze, 100 ms root check | `timekeeper_thread.h:44-54` | timekeeper turned off | medium |
| 125,000 ticks (2 ms) for GIC RWP and WAKER | kernel | fatal or ignored | none if the bits clear at once |
| 3.5 s first frame, 5 s / 10 s probation | `hotswap.rs:67-68`, `overlay.rs:35-36` | app hot-swap or overlay rolled back | medium, only for hot-swap |
| 3 warm restarts in a row, count reset after 10 s quiet, 8 per boot | `open_recover.h:18` | Open Runtime or bridge not restarted | low |
| 5 s after leaving the front, then 10 s cached | `lifecycle.rs:49-51` | app frozen | cosmetic |
| 40 ms present wait, 16.67 ms frame period | `scanout.rs:72-74` | frame pacing | cosmetic |
| ARP 500 ms, tunnel 5.5 s, rng 1 s | Radio | tests fail | low |
| 5 s DNS/connect class limits | `sockets.rs`, `net.rs`, `voice_header.rs` | connection errors | depends on the host relay |

The Mac app's own watchdog (45 s of host time to "started /apps/home" plus frames, `Emulator.swift:310, 2685-2790`) is host code; do not port that limit.

Knobs, in order of usefulness:
1. **Slow the guest counter.** CNTVCT = base + host_elapsed * 62.5 MHz / k, with CNTFRQ still reading 62,500,000. Change k only by re-basing, so the counter stays monotonic. Suggested: k = 8..16 until `home: shown`, then ramp to 1. It also divides the tick interrupt load by k. Cost: guest time of day, animations and audio run k times slow while k > 1.
2. Keep the disk and packages images in shared memory.
3. Snapshot after `home: shown` and ship or cache it (TinyARM has SMP snapshot code, `T/snapshot.zig`, `T/smp.zig:554-590`; the README still says single-core only; the browser path is not checked).
4. PA 0x49000000 w0 = 0 keeps the SoC watchdog off; report word 5 = 0 keeps 20 s.
There is no guest-side setting for the 20 s limit, and the supervisor is inside the signed root image, so it cannot be patched without re-signing.

## 11. Minimum device set to reach Home

Required: 4 cores + PSCI CPU_ON, GICv3, CNTV/CNTP/CNTVCT, 1 GiB RAM, UART0 (loader output; RX and INTID 33 for touch), readable virtio slots 0 and 3.
Should be real: blk at 0x0a000000 (>= 16 MiB) and at 0x0a003000 (4 MiB), with FLUSH, plus the root key. Without a main disk Storage answers OFFLINE, which the runtime reads as "nothing was ever kept", so Home should still come up [I].
May be stubs: net, rng (DeviceID 0), RTC (any plausible time), UART1 (0x49005000 = 0).
Not needed: PCI, flash, fw_cfg, GPIO, SMMU, ITS, DTB.

## 12. TinyARM mismatch checklist (checked against `T/` at 9dfd173)

A = boot or core function fails; B = wrong behaviour or very slow; C = already fine, listed so nobody re-checks.
Line numbers are those of 9dfd173 unless noted.

**Status at 2026-12-22 00:37 (local).** Someone is editing `T/` while this is written: uncommitted changes add a `virt` machine (`virt.zig`, `machine_info.zig`, plus config, devices, boot, main, smp, runtime). I read that diff; I did not build it, run its tests or boot it. Re-check with `git diff` before relying on this table.

| Item | State in the working tree |
|---|---|
| A1 CNTKCTL | code present (EL0PCTEN, EL0VTEN, EL0PTEN checked; CNTVCT always allowed, harmless here) |
| **A2 DCZID** | **still open** |
| A3 raw boot | code present (`images`, `words`, `entry`) |
| A4 PL011, A5 PL031 | code present (`virt.zig`); receive interrupt follows the FIFO, as section 6.1 needs |
| A6 FLUSH | code present, **only for writable drives**; see the warning on `readonly` below |
| A7 slots | code present: 32 transports, stride 0x200; use slots 0, 8, 16, 24; empty ones read DeviceID 0 |
| A8 4 cores | set `cpus: 4` or `-smp 4`; the `virt` machine needs a threaded build |
| B6 TVAL reads, B9 virtio-rng | code present |
| **B1, B2, B3, B4, B5, B7, B8, B10, B11** | **still open** (B7: the new `loadVirtImages` has the same memset) |

Config for this image in the new format (keys read in `config.zig`; not run). `memory_size` is in MiB; `root-key.bin` stands for the 64-byte blob of section 7:
```
{ version: 1, machine: "virt", memory_size: 1024, cpus: 4, entry: 0x48000000, uarts: 2,
  images: [ { file: "qemu64.bin", addr: 0x48000000 }, { file: "initfs.cpio", addr: 0x4a000000 },
            { file: "root-key.bin", addr: 0x49003000 } ],
  words: [ { addr: 0x49001000, value: 1 }, { addr: 0x49002000, value: 85 },
           { addr: 0x4900003c, value: 0x44424c31 }, { addr: 0x49005000, value: 0x314c4542 } ],
  drive0: { file: "disk.img", slot: 0, readonly: false },
  drive1: { file: "packages.img", slot: 24, readonly: false },
  displays: [ { addr: 0x79450000, width: 720, height: 1600, stride: 2880, frame_addr: 0x798b500c } ] }
```
Warnings:
- **`drive0` defaults to read-only** (`Drive.isReadOnly`: index 0). It then offers RO and no FLUSH, and VioletOS refuses the disk. Set `readonly: false`.
- The UART passes no byte to the guest unless the host's console channel 0 delivers raw 0x5a / 0xa5; make sure no terminal framing or line editing sits in between.
- Something on the host must still write tail word 4 ("seen", section 8), or UART1 rings once only. TinyARM does not do it.

### A. Must fix
- [ ] **A1 CNTKCTL_EL1 (0xc708) is not modelled.** Reads give 0 and writes are dropped (`aarch64_cpu.zig` readSysReg/writeSysReg `else`), and EL0 access to CNTP_*/CNTV_* always traps (`checkEl0SysregAccess`, 15952-15963). The supervisor's timekeeper and the Open Runtime would fault on their first `msr cntp_tval_el0`. Store the register; at EL0 allow CNTP_{TVAL,CTL,CVAL} if bit 9, CNTV_* if bit 8, CNTVCT if bit 1, CNTPCT if bit 0, CNTFRQ if bit 0 or 1; else EC 0x18.
- [ ] **A2 DCZID_EL0 reads 4 in two engines** while DC ZVA at EL0 traps when SCTLR.DZE = 0 (`aarch64_cpu.zig:15988`). VioletOS never sets DZE, and TinyARM's SCTLR resets to 0. musl memset (`home` at 0x271f58: `mrs x5,dczid_el0; and x5,x5,#0x1f; cmp x5,#4`) then runs `dc zva` for any zero fill of 160 bytes or more, and the app is killed.
  - Wrong: `aarch64_cpu.zig:16073` (`sys_dczid_el0 => 4` in readSysReg) and `wasm_jit/compiler.zig:2472` (`b.u64Const(4)`). Right already: `aarch64_fast.S:1382` (`Lmrs_dczid`) returns 0x14 at EL0 when DZE = 0, so the engines also disagree with each other.
  - Fix 1: return 0x14 when EL = 0 and DZE = 0 in both places. The JIT must read SCTLR at run time or have DZE in the block key.
  - Fix 2, simpler and faster for the guest: reset SCTLR with bit 14 = 1 on **every** core for this machine (the `Cpu` default is 0, and `powerOnReset` starts from that default for cores 1-3). Legal because the bit is unknown at reset; the kernel preserves it [D].
- [ ] **A3 No raw boot path.** `boot.zig` loads a Linux Image at 0x40080000 with an FDT and passes it in x0. Needed: load blobs at arbitrary PAs (section 7), PC = 0x48000000, no FDT in RAM (its default place, RAM + 128 MiB = 0x48000000, is exactly the image address).
- [ ] **A4 No PL011** at 0x09000000. An access there returns UnmappedAddress, i.e. a synchronous external abort. The loader's first print would fault with no vectors. Add UART0 with RX FIFO, IMSC/RIS/MIS/ICR and INTID 33 (`gic3.setSpiLevel(33, ...)`), and UART1 TX.
- [ ] **A5 No PL031** at 0x09010000. Add RTCDR.
- [ ] **A6 virtio-blk does not offer FLUSH** (`devices.zig` `block()`: device_features = 0, plus DISCARD/WRITE_ZEROES if writable). The driver refuses the disk. Set bit 9; request type 4 is already served (`virtio_runtime.zig:673`). Extra bits 13 and 14 are harmless.
- [ ] **A7 virtio slot order.** `DeviceBus.initWithConsoles` puts consoles first and three 9p devices last. This machine needs slot 0 blk, 1 net or absent, 2 rng or absent, 3 blk. The 0x1000 stride happens to fit. `virtioIndex` returns null past the last device, which aborts; absent slots up to 0x0a003fff must read as magic with DeviceID 0.
- [ ] **A8 Must run as SMP with 4 cores** (GICv3, ICC registers, MPIDR and CPU_ON exist only when `smpShared() != null`). In the browser this needs cross-origin isolation and shared memory.

### B. Should fix
- [ ] **B1 The JIT and fast engine are off whenever EL0 runs with FPEN != 3** (`aarch64_cpu.zig:2177` wasm JIT, 2215 and 2254 others; `arm64_jit/runtime.zig:581`). Linux grants FP once and stays there; seL4 resumes every non-owner thread with FPEN = 0b01, so integer code in services and in freshly switched apps would run in the slow interpreter. **Probably the largest performance item.** Compile EL0 blocks with FP-trap awareness instead: make "FP trapped" part of the block key, or check it before the first FP/SIMD instruction of a block and leave with FpAccessTrap.
- [ ] **B2 Every TTBR0_EL1 change flushes all user TLB entries** (`flushUserTlb`, linear scans over 3 x 256 + 1024 entries and the JIT soft TLB) and bumps `user_block_generation`. seL4 switches address space on most IPCs, thousands of times a second here. Tag entries and blocks with the ASID (8-bit, TTBR0[63:48]) and honour `tlbi aside1/vae1/vmalle1`. Until then the behaviour is correct, only slow.
- [ ] **B3 MRS/MSR FPCR and FPSR at EL0 do not trap when FPEN != 3** (`isFpSimdInstruction`, 18356, matches only SIMD/FP data-processing and load/store encodings; `checkEl0SysregAccess` returns at once). They must raise EC 0x07, or a thread reads or loses another thread's FP control state.
- [ ] **B4 No counter scaling.** `genericTimerCounter()` maps host time 1:1 to 62.5 MHz. Add the factor of section 10 there and in `timerSleepNanos` (10194), which converts back for WFI; the JIT reads the counter through a helper (`compiler.zig:2413`).
- [ ] **B5 Timer polling interval on wasm.** `smpTryTakeIrq` (17707) looks at the timers only every 262,144 instructions when none is pending. At 100 MIPS that is 2.6 ms, longer than the 2 ms tick. Lower it, or derive it from the measured speed. WFI sleep must also keep about 1 ms resolution.
- [ ] **B6 CNTP_TVAL/CNTV_TVAL reads** return the last written value instead of CVAL - counter. The guest does not read them; fix for correctness.
- [ ] **B7 Guest RAM is cleared on wasm** (`boot.zig`, `guest_ram_starts_zeroed = !isWasm`): a 1 GiB memset commits every page. Fresh wasm memory is already zero; skip the clear on first use.
- [ ] **B8 Device service runs on core 0's step hook** (`kickBootCpu`). Storage spins on core 2 for each sector while core 0 may be inside a 131,072-instruction chunk. Serve block requests synchronously in the QueueNotify write when the image is in memory.
- [ ] **B9 No virtio-rng device kind.** Needed only by the TLS test.
- [ ] **B10 ICC_HPPIR1/IAR1 reads do not refresh timer levels**, so a timer that fires during a long kernel operation is seen late. Latency only.
- [ ] **B11 FP trap ISS is 0** (hardware: CV = 1, COND = 0xe). I found no VioletOS code that reads it.

### C. Already fine
- [x] C1 EL1h start with DAIF masked; `msr SPSel,#1` is a no-op with the right effect.
- [x] C2 CPACR trap itself: EC 0x07, ELR at the instruction, for data-processing and load/store FP in the interpreters.
- [x] C3 SCTLR reset 0 is otherwise compatible (SA, nTWI, nTWE are not modelled as traps), given A2.
- [x] C4 64-bit MMIO is split into two 32-bit accesses (`memory.zig` readInt/writeInt), so GICR_TYPER and GICD_IROUTER work.
- [x] C5 GICv3: base addresses, stride, TYPER affinity, WAKER, EOImode/DIR, SGI1R with target list, HPPIR 1023, IROUTER; 128 INTIDs cover 33 and 48-79. GICD_CTLR = 0x12 enables group 1. Interrupt groups are ignored, which is harmless.
- [x] C6 PSCI CPU_ON 0xc4000003 over HVC, context in x0, MMU off, common clock.
- [x] C7 `svc` immediate in ISS, IL set, FAR/DFSC/WnR for aborts, CM for cache operations.
- [x] C8 CLIDR/CCSIDR read as 0 (section 3.1); PMUVer 0; FP and AdvSIMD present; GIC field 1; PARange 5; CTR_EL0 0x9444c004; CNTFRQ 62.5 MHz; MIDR cortex-a53.
- [x] C9 Level 1 and level 2 block descriptors, AP/UXN/PXN checks, AF set by the walker.
- [x] C10 EL0 `dc`/`ic` by VA with UCI, CTR_EL0 with UCT, CNTVCT and CNTFRQ.
- [x] C11 virtio-mmio version 2, QueueNumMax 16 for blk, VERSION_1 in feature word 1, status read-back.
- [x] C12 WFI wakes on a pending interrupt; exclusives, barriers and local TLBI exist for SMP.
- Emulator devices at 0x0f000000-0x0f20ffff (HTIF, CLINT, PLIC) do not collide with anything the guest touches.

## 13. Suggested bring-up order
1. Raw boot, 1 core: expect the loader's serial line. This needs A3, A4 and SHA/P-256 working with FP on.
2. SMP: the kernel passes the redistributor match and all cores enter idle (`wfi` at VA 0xffffffffc00114d8).
3. Supervisor: PA 0x49300000 w2 (generation) becomes non-zero and stays put; w4 names the failing component otherwise.
4. OLOG appears at 0x49220000; `event-driven: the timer works`.
5. `home: shown`; the DIRT sequence at 0x798b500c advances.
Debug aid: a trap on K:0x12950 (kernel halt), and logging EL0 exceptions with EC other than 0x15, 0x07, 0x20 and 0x24, will show most model errors at once. An EC 0x18 from EL0 means A1 or A2.

## 14. Open questions and risks
1. I have not booted this image in TinyARM or seen it boot there; ordering problems beyond the static checklist are possible.
2. The 20 s stall limit against real browser speed is unmeasured. Measure guest MIPS first, then choose k.
3. QEMU's SCTLR reset value (0x00C50838) is from memory; the A2 conclusion does not depend on it, only on the kernel not setting DZE [D].
4. Four vCPU workers plus UI, network and audio need about 6 host threads. The kernel lock and Storage's polling spin, so on a 4-thread device a preempted vCPU can stall the others.
5. HWCAP-gated crypto and LSE code should stay unused [I]; python3 and Ladybird were only scanned statically.
6. Behaviour with no main disk is inferred. Prefer to ship a zeroed 16 MiB image.
7. After a guest power-off or reboot (0x49002000 w1 = 2 or 3) the guest makes no PSCI call; the host must act on the word. For a restart, reload every blob, zero the rest of RAM and reset all cores.
8. Upstream `services/net`, `services/display` and `runtime/open` differ from the private tree; review those diffs before switching to an upstream-built image.
