# microterm webapp architecture: spec for reusing it as the VioletOS web app base

Scope: `/Users/xlab/dev/xlab/microterm` at HEAD `29ca231`, plus the vendored `vendor/tinyarm` (`3e36191`) and `vendor/wraithterm` (`0fd4617`).

Evidence labels:
- **[V]** means I read it in the code or checked it by running something.
- **[I]** means I inferred it.

Every experiment ran in a copy at `/private/tmp/claude-501/violetos-understand/microterm-webapp/`. Nothing in microterm, VioletOS or the Mac app was modified; I checked that the original `node_modules/.modules.yaml` timestamp did not change.

---

## 0. State of the built artifacts

| Item | State |
|---|---|
| TinyARM Wasm | **[V]** `webapp/public/tinyarm/tinyarm.wasm` is present, 2,399,433 bytes. `tinyarm-build.json` = `{"commit":"3e36191","builtAt":"2026-12-20T19:17:38Z"}`. That matches the `vendor/tinyarm` HEAD `3e36191` ("snapshot: add packed sparse TASNAP02…", `v1.5.1-18-g3e36191`), and that tree is clean. `/Users/xlab/dev/xlab/violetos-dev/vendor/tinyarm` is also at `3e36191`. |
| tinyarm.wasm interface | **[V]** (`WebAssembly.Module.exports/imports`). Exports: `_start`, `wasi_thread_start`, `tinyarm_wasm_cpu_entry`, `__stack_pointer`, `__indirect_function_table`. Imports: `env.memory` (shared memory supplied by JS), `wasi_snapshot_preview1.*`, `tinyarm_host.{tinyarm_jit_caps, tinyarm_jit_init_slots, tinyarm_jit_compile, tinyarm_jit_free, tinyarm_wasm_spawn_cpu}`. **There is no export that tells JS where guest RAM sits inside linear memory.** |
| Staged TinyARM JS | **[V]** `browser_wasi_shim/{index.js,wasi_defs.js}`, `tinyarm-jit.js`, `tinyarm-cpu-worker.js` and `tinyarm-io-worker.js` are copied by `scripts/build-tinyarm-wasm.sh:46-52` and gitignored (`.gitignore:17-23`). microterm actually loads only `browser_wasi_shim/index.js`, `tinyarm-jit.js` and its own tracked `microterm-cpu-worker.js` (`microterm-worker.js:4-5,1984`). `microterm-cpu-worker.js` is byte-identical to `tinyarm-cpu-worker.js` (empty diff). `tinyarm-io-worker.js` is unused. |
| Tracked microterm worker files | **[V]** `microterm-worker.js` (2411 lines), `microterm-cpu-worker.js`, `opfs-disk-worker.js`, `microterm-ext4-template.mtsparse.gz` (`git ls-files`). |
| WraithTerm SDK | **[V]** `vendor/wraithterm/packages/wraith/dist/*` is built (Dec 20 16:48) and gitignored (`.gitignore:7`). The Ghostty engine `wasm/wraith_engine_bg.wasm` (2.9 MB) is checked in, so `build:sdk` only needs Node: it runs `sync-xterm.mjs` and `tsc` (`scripts/build-wraithterm.sh`). `vendor/wraithterm/node_modules` is present and the tree is clean. `upstream.json`: ghostty `246f702`, xterm 6.0.0. The violetos-dev vendored wraithterm is also at `0fd4617`, with `dist` present. |
| webapp/node_modules | **[V]** Present. pnpm 12.11.2, `nodeLinker: isolated` (`node_modules/.modules.yaml`). `wraithterm` is installed from `file:../vendor/wraithterm/packages/wraith` as a **hard-linked copy**, not a symlink: `dist/index.js` has the same inode 380235207 in both places. After rebuilding the SDK, run `pnpm install`, otherwise new files will not appear. |
| webapp/dist | **[V]** Present (built Dec 21 22:57). Its `dist/tinyarm/tinyarm-build.json` also says `3e36191`. |
| Local packs | **[V]** `/Users/xlab/dev/xlab/microterm/packs/{alpine,debian}-arm64[-ios]/` exist, with versioned subdirs and `manifest.json`. |

---

## 1. Module map and data flow

### 1.1 Files and what they do

| File | Responsibility | Key exports / entry points |
|---|---|---|
| `webapp/index.html` | SPA shell, PWA/OG meta, `#root`, loads `/src/main.tsx` | — |
| `src/main.tsx` | Registers `/sw.js` **only in PROD** (`main.tsx:6-10`) and renders `<App/>` inside `React.StrictMode` (`:14-18`) | — |
| `src/app.tsx` (936 lines) | The whole UI and orchestration. Holds state (theme, font, distro/pack, advanced settings, sheets, toasts, keyboard state, voice), the pane registry `enginesRef: Map<paneId, TerminalEngine>` (`:166`), `runtimeRef` (`:167`), and a parking div (`:170-190`). Boots the VM in an effect keyed on `[packId, bootNonce]` (`:346-416`). Also: global paste and shortcut listeners (`:538-644`), key panel and voice | `App` |
| `src/runtime/vm-runtime.ts` (1347 lines) | Main-thread VM controller. Creates the SABs, the workspace FS worker, the network delegate and the OPFS disk worker; spawns `/tinyarm/microterm-worker.js`; runs the MTMUX mux/demux and the microterm-ctl JSON control protocol; snapshot watcher; pane transports | `MicrotermVmRuntime`, `PaneTransport`, `PackLoadingProgress`, `VmDebugEvent`, `VmRuntimeOptions`, `resetPersistentDisk()` |
| `src/runtime/pack-catalog.ts` | Distro and pack IDs, iPhone and touch detection, base-URL resolution, manifest fetch | `PACK_OPTIONS`, `PackManifest`, `isIPhoneDevice`, `isMobileTouchDevice`, `resolvePacksBaseUrl` (`:224`), `resolveDefaultWsUrl` (`:238`), `fetchPackManifest` (`:248`) |
| `src/runtime/net-ws-delegate.ts` | Main-thread side of TinyARM's socket-backed virtio-net. Bridges `accept/send/recv` requests from the worker to a WebSocket to wsproxy `/join/<mac>`, replying through a SAB. Reconnects with backoff | `netWsDelegate(sab, wsUrl, onDebug)` |
| `src/runtime/workspace-fs-worker.ts`, `workspace-rpc.ts`, `workspace-path.ts` | OPFS `/workspace` bridge (a synchronous SAB RPC used by the VM worker's WASI preopen), plus async file-manager operations | `WORKSPACE_*` constants, types |
| `src/runtime/prefs.ts` | Cookie-backed preferences (`mt_*` cookies) with localStorage migration; SMP core defaults (`min(4, hw)`) | `PREF_KEYS`, `read*/writePref`, `resolveDefaultSmpCores` |
| `src/runtime/themes.ts` + `themes.json` | 462 terminal themes, including `violet-dark` and `violet-light`. Default `noir-glass` (`:16`) | `THEMES`, `themeById`, `isLight`, `hex6`, `withAlpha`, `indicatorGreen` |
| `src/runtime/boot-script.ts` | `#run=` URL boot scripts | — |
| `src/runtime/voice.ts` | Workers AI voice dictation through `/v1/transcriptions` | `CloudVoiceRecorder` |
| `src/runtime/wasi-defs.ts` | WASI constants for the workspace worker | — |
| `src/terminal/terminal-engine.ts` (1369 lines) | One terminal pane. Mounts Wraith with WebGPU, or falls back to `wraithterm/xterm`. Handles fonts, themes, links, touch scroll and selection, key encoding | `TerminalEngine`, `TerminalEngineHost`, `PanelKey`, `RendererMode`, `isWebGpuSupported`, `toWraithTheme` |
| `src/terminal/split-view.tsx` | Recursive split layout tree, draggable dividers, pane context menu | `SplitLayout`, `splitPaneInLayout`, `removePaneFromLayout`, `listLayoutPaneIds`, `updateRatioInLayout`, `SplitTerminalView` |
| `src/terminal/clipboard.ts` | Clipboard shortcut matching (Cmd on Mac, Ctrl+Shift elsewhere, works across keyboard layouts); copy that preserves Safari's user gesture | `matchClipboardShortcut`, `isLinkOpenModifier`, `copySelectionPreservingGesture`, `readClipboardPlainText` |
| `src/terminal/url-links.ts` | URL regex, cell-width math, OSC 8 stream tracker | `findLinksInScreen`, `findOsc8CandidatesInScreen`, `Osc8StreamTracker`, `normalizeAllowedUrl` |
| `src/terminal/key-panel.tsx`, `keyboard-state.ts` | Mobile two-row key panel (ESC/CTRL/ALT/TAB…, latching modifiers, key repeat) and soft-keyboard state reducers | `KeyPanel`, `useKeyPanelModifiers`, `reduceKeyboard*` |
| `src/ui/*.tsx` | `Sheet` (bottom sheet on mobile, right drawer on desktop), `MenuSheet`, `AdvancedSheet` (SMP, JIT, network, WebSocket override), `DebugSheet`, `WorkspaceSheet`, `BootScriptSheet`, `LoadingOverlay` (progress bar, status codes `booting`/`running`/`ctl-ready`) | — |
| `src/styles/app.css` (1881 lines), `fonts.css` | `.mt-shell/.mt-stage/.mt-surface/.mt-split/.mt-divider/.mt-pane/.mt-pane-term/...` layout, sheets, toasts, key panel. Imports `wraithterm/css/xterm.css` (`app.css:2`) | — |
| `public/tinyarm/microterm-worker.js` | **The VM worker** (a classic worker using `importScripts`). Fetches and compiles Wasm, allocates shared memory, loads the pack into OPFS, builds the WASI FS (`/pack`, `/snap`, `/workspace`), spawns CPU workers, installs the JIT host, starts `_start` synchronously | handles `self.onmessage` `boot` and `stdin-bytes` |
| `public/tinyarm/microterm-cpu-worker.js` | Secondary vCPU worker: instantiates the same module on the shared memory, then waits on its mailbox | handles `init` |
| `public/tinyarm/opfs-disk-worker.js` | Lazy sparse disk built from 8 MiB OPFS extent files (`/dev/vdb`); seeds an ext4 template; counts write generations | handles `init`, `op`, `close`, `wipe` |
| `public/sw.js` | App-shell service worker (network-first for navigations only) | — |
| `public/_headers` | Cloudflare Pages headers: COOP/COEP/CORP and cache rules | — |
| `vite.config.ts` | COOP/COEP headers for dev and preview; a local `/packs/*` middleware; proxies `/join` (WebSocket, to wsproxy) and `/v1/transcriptions`; `optimizeDeps.exclude: ['wraithterm']`; builds three pages (main, about, news); vitest uses jsdom | — |
| `wsproxy/` | Go and gvisor-tap-vsock v0.8.8. `/join/:mac` WebSocket carrying QEMU-protocol L2 frames. Per-MAC `VirtualNetwork` lease, DHCP/DNS/NAT, `Forwards: {}` (`service/vnet/service.go:164`) | — |
| `worker/` | Cloudflare Worker and Durable Object container for wsproxy, `/v1/transcriptions`, and an R2 fallback for `/packs/*` (`worker/src/index.ts:242-251`) | — |
| `images/ctl/main.go` | Guest-side `microterm-ctl` (Linux, Go) | — |

### 1.2 Data flow from boot to a terminal pane [V]

```
app.tsx effect [packId,bootNonce] (app.tsx:346)
 ├─ new MicrotermVmRuntime({...}) ; createPaneEngine('pane-1', rt)   (app.tsx:363-400)
 │    └─ TerminalEngine(...)  +  rt.getPaneTransport(id).connect({onData: b=>engine.write(b)}, engine.getSize())  (app.tsx:264-303)
 └─ rt.start()                                                         (vm-runtime.ts:290)
     1. require window.crossOriginIsolated && SharedArrayBuffer        (:291-295)
     2. fetchPackManifest(packId)  -> <base>/<packId>/manifest.json    (pack-catalog.ts:248; :308-321)
        manifest.vmPorts>0 => multiport mode (channels 64..127)
     3. stdin SAB ring = SAB(8 + 64 KiB)                               (:323-327)
     4. workspace-fs-worker (module worker) + 3 SABs + MessageChannel  (:329-385)
     5. socket SAB(16+128 KiB) + netWsDelegate(wsUrl=/join/<mac>)      (:387-396)
     6. env WORKSPACE_QUOTA_BYTES..., MICROTERM_BOOT_SCRIPT_B64        (:398-421)
     7. new Worker('/tinyarm/microterm-worker.js')  (classic)          (:424)
     8. opfs-disk-worker (main-thread owned) -> 'ready'{sizeBytes}     (:505-598)
     9. args ['-config','/pack/config','-console-channel','1', '-smp',N, '-no-jit'?]  (:600-608)
    10. worker.postMessage({type:'boot', ...}, [syncPort, opPort])     (:618-638)

microterm-worker.js boot() (:2056)
  compileWasmWithTag(wasmUrl) ‖ tryOpenSnapshotHandles(packId) ‖ prefetch config  (:2065-2089)
  allocateSharedWasmMemory(isIOS)  (:2016)  -> WebAssembly.Memory{initial 512, max 65536|…|16384|8192 pages, shared}
  guestRamMiB = iOS ? 384|320 : 2048|1024|512  (:1959-1974)  ; snapshot eligibility (:2123-2158)
  loadPackFromManifest() (:1213): config + bzImage.br (in-memory) ; rootfs chunks streamed
      into OPFS 'microterm-pack-cache/<id>-<ver>.rootfs.bin' (+ '.ready' marker), 2 (iOS) / 4 parallel
      (fetchStreamToOpfs :1124 — ~64 KiB slices, SAB views copied for Safari) ; fallback: ChunkedMemoryInode
  patchVmConfig(): rewrite memory_size, append drive1 "data.img"   (:1945-1957)
  runOnce(): WASI fds 0=StdinFd(SAB ring) 1=stdout 2=stderr 3=Preopen('/',{pack,snap,workspace}) 4/5=socket (:2194-2245)
             installPollOneoff (:1618) ; installSocketHooks (:1498)
             preSpawnCpuWorkers(module, memory, smp) (:1976) -> microterm-cpu-worker.js x (smp-1)
             importObj.tinyarm_host.tinyarm_wasm_spawn_cpu -> mailbox (:2275)
             postMessage vm-boot-mode ; status 'running' ; wasiInstance.start()  (SYNCHRONOUS, blocks this worker) (:2339)

Guest Linux: hvc0 = kernel console (channel 0), hvc1 = control (channel 1), virtio-console ports -> channels 64..127
TinyARM writes every console write as  "\x1eMTMUX1|D|<ch>|<hex>\n" to WASI stdout (virtio_runtime.zig:1388-1405)
  -> ConsoleStdout -> postMessage{type:'stdout'} (worker :2229-2233, :2400)
  -> vm-runtime.consumeStdout -> handleMuxLine (:893-949)
       ch==1 -> consumeControlBytes -> JSON lines from microterm-ctl (:951-1036)
       ch>=64 -> deliverToChannel -> PaneSlotState.onData (or buffered, at most 256 KiB/channel) (:1248-1270)
  -> TerminalEngine.write(bytes) -> Wraith.write / xterm.write (terminal-engine.ts:964-973)

Input: Wraith onData(string) -> TerminalEngine.handleTyped (key-panel mods) -> host.onData
  -> transport.sendInput -> UTF-8 -> 16 KiB slices -> "\x1eMTMUX1|I|<ch>|<hex>\n"
  -> writeStdinFrame: SAB ring + Atomics.notify(ctrl,1)  (:1284-1331)
  -> worker StdinFd.fd_read (:158-221) -> TinyARM consumeStdinMuxFrame -> port_input_queues[port] (virtio_runtime.zig:1208-1267)
```

---

## 2. Message protocols

### 2.1 Main thread to the VM worker (`microterm-worker.js`) [V]

| Direction | `type` | Payload | Where |
|---|---|---|---|
| main → VM | `boot` | `wasmUrl, packBaseUrl, manifest, args[], env[], bootScript, mac, enableNet, jitEnabled, wasiDebug, isIOS, stdinBuffer:SAB, socketBuffer:SAB, workspaceSync:{control,json,data:SAB, syncPort:MessagePort}\|null, dataDisk:{ctrlSab,payloadSab,sizeBytes,opPort}\|null`. Transfers the ports. The worker **also reads** `bypassHttpCache`, `snapshotsEnabled`, `maxMemoryPages` (`:2060,2072,2101`), which vm-runtime **never sends**. | vm-runtime.ts:618-638 |
| main → VM | `stdin-bytes` | `{buffer}` (transferred). Fallback used only when the SAB ring is full. | vm-runtime.ts:1329-1330; worker :2384-2387 |
| VM → main | `stdout` / `stderr` | `{buffer}` (also forwarded from CPU workers) | worker :2400-2403, :1992-1993 |
| VM → main | `status` | `{status, detail, code}`. Values: `loading-wasm`, `mounting`, `spawning`, `booting`, `running`, `exit`, `error` | worker :2062, 2195, 2265, 2289, 2337, 2379, 2405 |
| VM → main | `pack-progress` | `{status:'start'\|'progress'\|'complete', loadedChunks, totalChunks, loadedBytes, totalBytes (wire bytes), isLocal, detail}`, throttled to 80 ms | worker :1238-1253 |
| VM → main | `vm-boot-mode` | `{resumedFromSnapshot, openChannels[], diskWriteGen, snapshotsAvailable}` | worker :2328-2334 |
| VM → main | `snapshot-saved` | `{ok, diskWriteGen, openChannels, snapshotBytes}` or `{ok:false,status}` | worker :1884-1900 |
| VM → main | `worker-debug` | `{level, event, details}`. `vm-start` carries `dataDiskMiB`, `guestRamMiB`, `grantedWasmMiB`, timings | worker :2409, :2299-2325 |
| VM → main | `accept` / `send{buf}` / `recv{len}` | Network requests; the worker blocks on `Atomics.wait` until main fills the socket SAB (ctrl, status, len, readable, data@16) | worker :112-150; delegate |

**Shared-memory side channels** [V]:
- **Stdin ring** (`Int32 ctrl[0]=read, ctrl[1]=write`, data at offset 8, capacity 64 KiB). Main writes and calls `Atomics.notify(ctrl,1)`. `poll_oneoff` waits on `ctrl[1]` for at most 15 ms (`worker :1688-1692`).
- **Disk ctrl SAB** (64 B = 16 × i32): `[0]` state (0 idle, 1 pending, 2 ok, 3 err), `[1]` op (1 read, 2 write, 3 flush, 4 close), `[2,3]` offset lo/hi, `[4]` len, `[5]` done, `[6,7]` writeGen lo/hi, `[8,9]` open-channel bitmask (written by main, `vm-runtime.ts:1060-1075`). Payload SAB is 2 MiB. The VM worker sets `ctrl` and posts `{type:'op'}` on `opPort`, then `Atomics.wait`s (`worker :483-516`, `opfs-disk-worker.js:11-25`).

**Critical constraint [V→I]:** `wasiInstance.start()` (`worker :2339`) runs synchronously. While the VM runs, the VM worker's event loop never turns, so a `postMessage` to it (including `stdin-bytes`) is not processed. All live input to the VM must go through SAB plus Atomics. The phone controller (touch and buttons) must follow the same rule.

### 2.2 VM worker to CPU workers [V]

| Direction | Message | Where |
|---|---|---|
| VM → CPU | `{type:'init', module, memory (shared), cpuIndex, mailboxSab, jitEnabled, jitStats, bootTimeOriginMs}` | worker :1999-2008 |
| CPU → VM | `{type:'ready',cpuIndex}`, `{type:'stdout'\|'stderr',buffer}`, `{type:'cpu-error',cpuIndex,detail}`, `{type:'cpu-exit',cpuIndex}` | cpu-worker :223, 208, 246, 244 |

- **Mailbox:** `Int32Array(SAB(64*16))`. Slot `cpu*4` is `[flag, arg, stackTop, -]`; flag values are 0 idle, 1 go, 2 shutdown.
- `tinyarm_wasm_spawn_cpu` stores `arg` and `stackTop`, sets the flag to 1, then notifies (`worker :2275-2282`). The CPU worker sets `__stack_pointer` and calls `tinyarm_wasm_cpu_entry(arg)` (`cpu-worker :226-239`).
- `stopCpuWorkers` does a CAS from 0 to 2 and then terminates (`worker :1740-1753`).
- Each CPU worker has its own `TinyArmJitHost` and a minimal WASI. Its monotonic clock is aligned through `bootTimeOriginMs` (`cpu-worker :21-36`).

### 2.3 MTMUX1 wire format: host stdin and stdout [V]

From TinyARM `src/tinyarm/virtio_runtime.zig:1208-1267, 1388-1405`:

| Frame | Direction | Meaning |
|---|---|---|
| `\x1eMTMUX1\|D\|<ch>\|<hex>\n` | guest → host | Console or port output |
| `\x1eMTMUX1\|I\|<ch>\|<hex>\n` | host → guest | Input to the channel's queue (port if `ch` is 64..127) |
| `\x1eMTMUX1\|O\|<ch>\|<name>\n` / `C\|<ch>\|` | host → guest | Open or close a virtio-console multiport |
| `\x1eMTMUX1\|R\|<ch>\|<cols>\|<rows>\n` | host → guest | Accepted but a **no-op** in TinyARM (`:1264-1266`) |
| `\x1eMTMUX1\|S\|<stop>\|<path>\n` → `\x1eMTMUX1\|S\|<status>\n` | both | Live snapshot (`vm-runtime.ts:1186`; worker `processStdoutForSnapshotAck :1904`) |
| Raw bytes without RS | host → guest | Go to `console.input_channel` (set to 1 by `-console-channel 1`) |

### 2.4 Pane open, close and resize through the microterm-ctl control channel [V]

The control channel is channel 1 (`/dev/hvc1`), carrying JSON lines (`images/ctl/main.go:842-918`; `vm-runtime.ts:965-1246`).

- Host → guest:
  - `{"t":"open","ch":64..127,"cols","rows","bootScript"?}`
  - `{"t":"resize","ch","cols","rows"}` (debounced 30 ms; becomes `TIOCSWINSZ` plus `SIGWINCH`)
  - `{"t":"close","ch"}`
  - `{"t":"resume","unixMs"}`
  - `{"t":"ping"}`
- Guest → host:
  - `{"t":"ready","portBase":64,"ports":64,"safeMode"?}`, re-sent every 400 ms until the first command
  - `{"t":"opened",ch,cols,rows}`, `{"t":"closed",ch}`, `{"t":"exit",ch,code}`, `{"t":"error",ch,error}`, `{"t":"resumed"}`

Pane lifecycle:
- **Open:** `allocateChannel` picks the first free channel from 64 to 127 (`vm-runtime.ts:846-855`). On `ready` it runs `ensureGuestPaneOpen`, which sends the `O` frame (`term<ch>`) and then the `open` JSON (`:1195-1213`). Bytes that arrive before a pane attaches are buffered (at most 256 KiB).
- **Close:** sends `close` JSON plus a `C` frame and frees the channel (`:676-698`).
- **Snapshot resume:** sends `resume` and `ping`, waits for `closed` on each stale channel, then reopens (`:1077-1140`).

None of this exists in seL4/VioletOS.

---

## 3. WraithTerm in microterm

### 3.1 Mounting [V] (`terminal-engine.ts:292-336`)

```ts
if (isWebGpuSupported()) {            // 'gpu' in navigator && transferControlToOffscreen (:70-77)
  const fonts = await loadFontBytes(); // fetch 6 font files once, cached promise (:45-60)
  const term = await Wraith.mount(this.el, {
    font: fonts.regular, fontFaces: {bold, italic, boldItalic},
    fallbackFonts: [fonts.emoji, fonts.cjk],
    fontSize, lineHeight: 1.15, scrollback, theme: toWraithTheme(theme),
    commandBlocks: false, pool: getPool(),          // Wraith.pool({workers: min(2, hw/2)}) (:62-68)
    accessibility: {inputLabel:'Terminal input', keyboardExit:false, focusRing:false},
  });
  wireWraith(term); uncoverAfterRender(term); host.onRendererReady('webgpu', term.adapter);
} // on throw: remove .wraith-terminal and mountFallback()
```

Byte paths:
- **Output in:** `write(data)` updates the OSC 8 tracker, then queues `wraith.write(data)`. All engine operations are serialized through a promise queue, `run()` (`:933-939, 964-973`).
- **Input out:** `term.onData(string)` → `handleTyped()`, which applies key-panel Shift/Ctrl/Alt unless within 120 ms of a programmatic key → `host.onData` (`:949-962`). The host encodes UTF-8 (`vm-runtime.ts:702`).
- **Programmatic input:** `pressKey(code,{ctrl,alt,shift})` uses Wraith's mode-aware encoder (`:1046-1055`); `paste()`; `sendText()`, which goes straight to `host.onData`.
- **Resize:** `term.onResize` → `emitResize` (deduplicated) → `host.onResize` → `transport.resize` (`:529-533, 941-947`). `fit()` is called from the visualViewport and resize listeners (`app.tsx:219-243`) and when a pane is attached (`split-view.tsx:77-87`).

Wraith public API (from `packages/wraith/dist/index.d.ts`):
- Methods: `Wraith.mount(host, WraithOptions)`, `Wraith.pool()`, `write/flush/resize/fit/setFontSize/setFont/setTheme/pressKey/focus/paste/scroll/getText/readText/select*/clearSelection/pause/resume/dispose`.
- Events: `onData/onBytes/onResize/onRender/onTitleChange/onBell/onError`.
- Fields: `attachCustomKeyEventHandler`, `canvas`, `input`, `cols`, `rows`, `adapter`.
- **`connect(url, {protocols, stream})`** opens a WebSocket *inside the terminal worker* (`index.js:1114-1141`; `worker.js:260-373`). In that mode the engine's output (keys, paste, replies) is sent to the socket from the worker **and** still emitted as `data` on the main thread (`worker.js:227-231`, `index.js:519-521`).
- `connect(socket: WebSocket)` bridges a page-owned socket (`index.js:1142-1170`).
- The worker and assets resolve relative to `import.meta.url`: `pool.js:5` `new URL('./worker.js', import.meta.url)`, plus the JetBrains Mono default font. That is why `optimizeDeps.exclude: ['wraithterm']` is set (`vite.config.ts:109-112`), and why the package ships a `wraithterm/vite` plugin.

### 3.2 Fallback [V] (`terminal-engine.ts:338-456`)

`new XtermFallback(...)` comes from `wraithterm/xterm`: the full xterm.js 6 API, which tries WebGPU asynchronously and otherwise renders to the DOM (`dist/xterm.d.ts`). It uses:
- `fontFamily '"VibeMono", ui-monospace…'`
- `FitAddon` from `@xterm/addon-fit`
- `registerLinkProvider` with `findUrlsInLine`
- a `ResizeObserver` that calls `fit()`
- `onData` going to the same `handleTyped`

It reports `'dom-fallback'`.

### 3.3 Theming [V]

- `TermTheme {id,label,bg,fg,cursor?,cursorText?,selBg?,selFg?,palette[16]}` (`themes.ts:3-13`).
- `toWraithTheme` maps foreground, background, cursor and palette (`terminal-engine.ts:79-86`). The xterm mapping covers ANSI 0-15 and selection (`:88-114`).
- `app.tsx:246-255` sets the CSS variables `--term-bg`/`--term-fg`, the `is-light` class and `meta[theme-color]`, and calls `engine.setTheme`.
- `themes.json` already includes `violet-dark` (bg `#1c1d1f`) and `violet-light`.

### 3.4 Fonts [V]

- Wraith loads font bytes from `public/assets/fonts/` (`terminal-engine.ts:33-40`):
  - `nerd/BerkeleyMonoVibeDuo-{Medium,Bold}.otf?v=2` (3.9 MB each)
  - `Lilex-{MediumItalic,SemiBoldItalic}.otf`
  - `emoji/Twemoji.Mozilla.ttf` (1.5 MB)
  - `cjk/NotoSansCJKsc-Medium-VibeDuo.otf` (3.9 MB)
  - That is about 13.5 MB on the first mount.
- The DOM fallback and the UI use `fonts.css` (`VibeMono`, IBM Plex Sans in `plex/*.woff2`, Barlow Condensed).
- `public/assets/fonts` totals 23 MB.

### 3.5 Clipboard [V]

- `TerminalEngine.handleCustomKeyEvent` (`:458-511`) intercepts:
  - Cmd/Ctrl+Shift+O and E for splits
  - copy and select-all
  - Ctrl+Shift+V, and Cmd+V on non-Latin layouts, read the clipboard
  - Latin Cmd+V is left to the native `paste` event
- `app.tsx`:
  - `handleCopy` uses `copySelectionPreservingGesture(() => engine.getSelection())`, a `ClipboardItem` with a Promise for Safari (`clipboard.ts:77-116`).
  - A capture `paste` listener (`:538-566`) and a `keydown` router (`:570-644`) refocus the terminal and forward keys when focus is on `body`. That router affects a phone panel (see the risks).

### 3.6 URL links [V]

- `url-links.ts` provides the regex and OSC 8 tracking.
- For Wraith, `refreshScreenLinks` calls `term.readText({scope:'screen'})` and verifies OSC 8 links through the **private** `term.request({type:'link',x,y})` (`terminal-engine.ts:632-724`).
- Desktop opens links with Cmd/Ctrl+Click (`:551-563`). Touch uses an overlay of `<a>` elements (`:800-829`). Only http(s) and mailto are allowed.

### 3.7 Split view [V]

- `SplitLayout = {pane} | {split:'right'|'down', ratio, a, b}` (`split-view.tsx:5-7`). Dividers clamp to 0.15–0.85 (`:140-163`).
- The engines' DOM nodes are moved between slots and a hidden `.mt-parking` div, so terminals survive re-layout (`split-view.tsx:74-96`, `app.tsx:170-190`).
- At most 16 panes (`app.tsx:309-313, 751`). Each new pane gets its own engine and transport (`:305-320`).
- The context menu offers Copy, Paste, Select All, Split, Close and Clear (`:213-367`).

---

## 4. Build and dev without Tailscale

| Question | Answer |
|---|---|
| Does plain `http://localhost` work? | **Yes [V].** I started Vite from the scratch copy under Node 24 (`DEV_PORT=7799 vite`). Headless Chromium (agent-browser) reported `crossOriginIsolated:true, isSecureContext:true, SharedArrayBuffer:function, 'gpu' in navigator:true, navigator.storage.getDirectory:function` at both `http://127.0.0.1:7799/` and `http://localhost:7799/`. The headers come from `vite.config.ts:15-19` (COOP `same-origin`, COEP `require-corp`, CORP `same-origin`), and `server.headers` and `preview.headers` apply them to `public/` too. I checked with curl that `/tinyarm/tinyarm.wasm` gets them. |
| When is HTTPS needed? | **[I]** Only for other devices (iPhone or a LAN IP): a non-localhost http origin is not a secure context. `scripts/dev-https.sh` uses `tailscale serve`; mkcert plus Vite `server.https` would also work. |
| Plain local command | `cd webapp && pnpm exec vite` (127.0.0.1:7777, strictPort, `vite.config.ts:99-104`). Optionally set `PACKS_DIR`, `DEV_WSPROXY_TARGET` (default `http://127.0.0.1:8888`) and `VITE_*` env vars (`.env.example`). |
| Node version | `package.json` says `"engines":{"node":">=26"}`; `.nvmrc` is `26`; CI uses Node 26 and pnpm 12. The installed default is v24.23.0, and nvm also has v26.15.1. Dependency engine ranges all accept 24: vite 8.4.4 `^20.19\|\|>=22.12`, vitest 5.1.2 `^22.12\|\|^24\|\|>=26`, TypeScript 7.1.2 (the native `tsc`) `>=16.20`, @vitejs/plugin-react 6.3.1 `^20.19\|\|>=22.12`, jsdom 31.3.0 `^22.22.2\|\|^24.15\|\|>=26`. |
| Does it work on Node 24? | **Yes [V].** `tsc --noEmit` exits 0 (original and copy); `vitest run` passes 7 files and 25 tests; `vite build` succeeds (main 989 kB, wraith engine wasm 2.9 MB). `pnpm install --offline` succeeds on Node 24 (no engine-strict failure). |
| pnpm details | pnpm 12.11.2, lockfile v9, `pnpm-workspace.yaml: allowBuilds: {esbuild: true}`. **[V]** pnpm 12 runs `verifyDepsBeforeRun`: `pnpm exec` first attempts an install when deps look out of sync (seen in the copy). `node_modules/.bin/<tool>` avoids that. |
| Versions | React 19.3.1, lucide-react 1.94, `@xterm/addon-fit` 0.11, TypeScript 7.1.2, Vite 8.4.4 (rolldown), vitest 5.1.2 with jsdom, `tsconfig` `moduleResolution: Bundler`, `types: ["vite/client"]`, lib includes WebWorker. |
| Tests | `vitest` `environment:'jsdom'`, `include: src/**/*.test.ts(x)` (`vite.config.ts:153-156`). Covered: boot-script, pack-catalog, prefs, workspace-path, keyboard-state, split-view, url-links. |
| Toolchain for TinyARM | Zig 0.17.0 (`/opt/zig-0.17.0/zig` or `zig` on PATH): `zig build web -Dwasm-jit=true`, then copy from `zig-out/web` (`scripts/build-tinyarm-wasm.sh`). |

---

## 5. Copy, adapt or drop for VioletOS

The target: a raw seL4 image with no Linux, no rootfs pack, no 9p and no microterm-ctl. Terminals reach the shell through a host-side TCP relay, and the phone screen is read from guest RAM.

### 5.1 Copy as-is (rename prefixes only)

| From | Notes |
|---|---|
| `src/terminal/terminal-engine.ts` | Keep the `TerminalEngineHost` interface. Reword the `[microterm]` log prefixes. |
| `src/terminal/split-view.tsx` (+ test), `clipboard.ts`, `url-links.ts` (+ test), `keyboard-state.ts` (+ test), `key-panel.tsx` | `key-panel.tsx` is only needed for mobile. |
| `src/runtime/themes.ts` + `themes.json` | Default to `violet-dark` or a custom Violet theme. |
| `src/runtime/prefs.ts` | **Rename the cookies** (`mt_*` → e.g. `vo_*`): cookies are scoped by host and ignore the port, so on the same 127.0.0.1 they would collide with microterm. |
| `src/ui/sheet.tsx`, `debug-sheet.tsx` | — |
| `src/styles/fonts.css`, and from `app.css` the `.mt-surface/.mt-split/.mt-divider/.mt-pane*/.mt-link*/.mt-ctx*/.mt-sheet*/.mt-toast` blocks | — |
| `public/tinyarm/microterm-cpu-worker.js`, plus `tinyarm-jit.js` and `browser_wasi_shim/*` staged by `scripts/build-tinyarm-wasm.sh` | — |
| `scripts/build-tinyarm-wasm.sh`, `scripts/build-wraithterm.sh` | Point them at `violetos-dev/vendor/*`, which is already at the same commits. |
| `vite.config.ts` | Keep: COOP/COEP headers, `optimizeDeps.exclude:['wraithterm']`, `worker.format:'es'`, test config. Drop the about/news inputs and the voice proxy. Turn the `/packs` middleware into an `/images` middleware (or serve from `public/`). |
| `tsconfig.json`, `package.json` deps, `pnpm-workspace.yaml`, `public/_headers` | — |

### 5.2 Adapt

| Area | Change |
|---|---|
| **VM worker** (`microterm-worker.js` → e.g. `violet-vm-worker.js`) | **Keep:** `compileWasmWithTag`, `allocateSharedWasmMemory`, `preSpawnCpuWorkers` and the mailbox, the JIT host wiring, `installPollOneoff`, `StdinFd` (SAB ring), `OpfsSparseDiskInode`, `postStatus/Debug/Bytes`, `createSyncAccessHandleWithRetry`, `fetchStreamToOpfs` (useful for caching the 57 MB `initfs.cpio`). **Replace** `loadPackFromManifest` and `patchVmConfig` with a loader for `qemu64.bin` (load and entry at 0x48000000), `initfs.cpio` (0x4a000000), the rootkey blob (0x49003000) and the data words at 0x49000000.., 0x49001000.., 0x49001100/0x49001200.., 0x4900003c, 0x49005000 (from the QEMU command line). **Pin guest RAM to what the image expects (1 GiB):** `resolveDesktopGuestRamMiB` would otherwise set 2048 (`:1959-1966`). **Add** a message that posts the shared `memory` plus the guest-RAM base offset to main, for the framebuffer. **Add** SAB rings for phone-controller input (touch, keys, power, volume). |
| **TinyARM itself (dependency) [V gaps]** | The `3e36191` build has no export or host import giving the guest-RAM base in linear memory (only `_start`, `wasi_thread_start`, `tinyarm_wasm_cpu_entry`). Its config keys are only `version, machine, memory_size, kernel, initrd, cmdline, bios, drive*, consoles, ports, fs, eth, wsproxy, rtc_local_time…`: there is no "load blob at physical address" key. It boots Linux-style (RAM base 0x40000000, kernel at base + text_offset, `boot.zig:6-8`). No PL011 or UART references turned up in the config, boot, device, FDT or main sources. Raw seL4 boot, the QEMU-virt memory map (GICv3 and the virtio-mmio slots .0/.8/.16/.24), serial, and a RAM-base export must all come from TinyARM work. Coordinate with the TinyARM topic. |
| **vm-runtime.ts** → `VioletVmRuntime` | **Keep:** the `start()` skeleton (COI check, worker spawn, `onmessage` status/progress/debug plumbing, disk-worker init, `netWsDelegate` if virtio-net goes to wsproxy, the `BroadcastChannel` OPFS lease at `:268-288`, dispose and pagehide). **Drop:** manifest multiport, MTMUX pane channels, ctl JSON, resume handshake, snapshot watcher, workspace RPC. **New transports:** (a) a serial-console transport, reading whatever channel the UART maps to as MTMUX `D` frames and writing through the stdin ring; (b) a TCP relay transport (below); (c) a `FramebufferSource` holding `{memory, base, width, height, stride, format}`. |
| **Terminal transport** | **Option A (recommended) [I]:** add `GET /tcp/:mac/:port` (WebSocket) to wsproxy. It looks up the per-MAC `VirtualNetwork` (`service.go:486 getLeaseVNAndIP`) and calls `vn.DialContextTCP(ctx, vmIP:port)`, which exists in gvisor-tap-vsock v0.8.8 (`pkg/virtualnetwork/conn.go:26`) **[V]**, then pipes bytes both ways. In the browser, use `Wraith.connect('ws(s)://…/tcp/<mac>/<port>')` so output never touches the main thread. **Then do not also forward `onData` to the socket**, or input is sent twice (`worker.js:227-231`). Key-panel `sendText` would call `connection.send()`, and the `handleTyped` modifier rewriting is bypassed. **Option B:** keep the main-thread path (`TerminalEngine.write` / `host.onData`) over a page-owned WebSocket, which keeps all TerminalEngine semantics. **Resize:** a raw TCP stream has no window-size channel, so you need telnet NAWS or a small control prefix that the VioletOS shell understands. Without one, `onResize` has nowhere to go. |
| **app.tsx** | Rebuild the layout: left `SplitTerminalView` (keep `createPaneEngine/handleSplitPane/handleClosePane`, the parking element, theme and font effects, toasts, the copy/paste listeners); right phone panel (canvas blit on rAF from the guest-RAM view, plus touch, home, power, volume and screenshot controls); a toolbar styled like Violet Agent. Remove voice, distro switching, boot script, workspace, safe mode and disk-reset UI. **Scope the global keydown router** (`:625-640`) and the paste capture (`:549-562`) so focus on the phone panel is not stolen. |
| `pack-catalog.ts` | Replace with an image manifest: `qemu64.json` `{load, entry, cores}`, file sizes and hashes, `manifest.json` from the app bundle. |
| `opfs-disk-worker.js` | Reuse for `emulator.disk` (1 GiB sparse; lazy 8 MiB extents fit well) and the 4 MiB `packages` disk. Run one instance per disk, or extend it. **Remove** the ext4-template seeding (`:219, 414-417`) and the `microterm-snapshots` wipe (`:463`). **Rename** the `microterm-disks` OPFS directory. |
| `loading-overlay.tsx`, `menu-sheet.tsx`, `advanced-sheet.tsx` | Rework the statuses (download image → load blobs → boot seL4 → shell reachable). Keep the SMP and JIT toggles. |
| `public/sw.js` | Rename `microterm-pwa-*`. Exclude the new endpoints (`/tcp`, `/images`). Consider not registering a service worker at first; it is PROD-only already (`main.tsx:6`). |
| `scripts/dev-https.sh` | Replace with plain `vite` on a **different port** from microterm's 7777. Make Tailscale or mkcert HTTPS optional, for phones. |

### 5.3 Drop

- `workspace-fs-worker.ts`, `workspace-rpc.ts`, `workspace-path.ts` (+ test), `wasi-defs.ts`, `WorkspaceSheet`, and the worker's `WorkspaceRemoteFd` and `MicrotermRootPreopen` workspace parts (`:744-1050`).
- `boot-script.ts` (+ test), `BootScriptSheet`, `MICROTERM_BOOT_SCRIPT_B64`.
- `voice.ts`, the mic FAB and key-panel mic, the `/v1/transcriptions` and `/api/voice` proxies.
- microterm-ctl (`images/ctl`), all MTMUX `O/C`, the ctl JSON, resume and ping logic, and the snapshot watcher and `/snap` FS. The worker already supports `snapshotsEnabled:false`, which vm-runtime never sends; pass it explicitly.
- Rootfs chunking, the `microterm-pack-cache` rootfs logic, `ChunkedMemoryInode`, `microterm-ext4-template.mtsparse.gz`.
- `about/`, `news/`, `wrangler.jsonc` (Pages), `worker/` (keep only if wsproxy hosting or an R2 fallback is wanted), and `tinyarm-io-worker.js` (unused).

### 5.4 Risks

1. **Memory and iOS.**
   - iOS caps shared Wasm memory at 16384 pages (1 GiB) or 8192 (`worker :2020-2021`), and microterm gives the guest only 384 or 320 MiB (`:1968-1974`).
   - VioletOS runs `-m 1G` with blobs placed up to about 0x4d6xxxxx. A fixed seL4 memory layout is unlikely to fit on iPhone, so treat iOS as unsupported at first **[I]**.
   - Desktop gets up to 4 GiB of shared memory (65536 pages), so 1 GiB of guest RAM fits.
2. **Guest-RAM framebuffer.**
   - Shared memory can be posted to main the same way it is posted to the CPU workers (`worker :1999-2008`), but there is no base offset (see 5.2).
   - **[I]** Views must be recreated after `memory.grow` (the buffer length changes).
   - **[I]** Reads race with vCPU writes, so expect tearing. That is acceptable for display, or add a guest "frame ready" signal.
3. **Synchronous VM worker:** controller input must go through SAB, not postMessage (§2.1).
4. **Service-worker caching.**
   - `/assets/*` is cached `immutable` for a year (`_headers`), which is why the fonts carry `?v=2` (commit `29ca231`).
   - `/tinyarm/*` workers are unhashed, and `.wasm` has `max-age=3600`.
   - Version the image URLs and worker URLs.
   - A service worker on the same origin and port as a previous microterm run would hold a stale app shell.
5. **OPFS.**
   - OPFS is per origin, so running on 127.0.0.1:7777 would share microterm's `microterm-*` directories, cookies and service worker. Use another port and rename everything.
   - `SyncAccessHandle` is exclusive across tabs; the lease logic is at `vm-runtime.ts:268-288`, with retries in `createSyncAccessHandleWithRetry`.
   - Safari rejects SAB-backed views in SyncAccessHandle I/O; keep the scratch-copy pattern (`opfs-disk-worker.js:29-31`, `worker :1132-1146`).
   - Quota: `computeDataDiskTargetBytes` (`vm-runtime.ts:165-205`) must not shrink below the 1 GiB disk the image expects.
6. **COEP `require-corp`:** any cross-origin image CDN must send CORS or CORP headers (packs are fetched with `mode:'cors'`). **[I]** WebSocket relays are not subject to COEP.
7. **React StrictMode in dev** mounts the boot effect twice (create, dispose, create), which causes OPFS lock contention on the first boot **[I]**.
8. **Font licensing:** BerkeleyMono "VibeDuo" is a commercial font. Check the license before redistributing it in a new app; JetBrains Mono ships with wraith as a fallback. The first terminal mount also costs about 13.5 MB of fonts.
9. **Wraith private API:** link verification uses the non-public `request({type:'link'})`, which can break on a wraith update.
10. **Rebuilding wraith:** because of the pnpm `file:` hard-linked copy, re-run `pnpm install` after `build:sdk`. pnpm 12's `verifyDepsBeforeRun` may auto-install on `pnpm exec`.
11. **TinyARM device model versus QEMU virt:** seL4 drivers compiled for the QEMU virt layout (GICv3, PL011, virtio-mmio slot indices, the fw-cfg-free loader protocol) must be matched by TinyARM. That belongs to the TinyARM topic, but it gates everything above.