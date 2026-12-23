# Host-side services of the VioletOS emulator, for a JavaScript re-implementation

Status: all sections written, from reading the sources. Only 6.3 was run against a booting guest. Checked by running: the root key snippet (4.2) against
tools/root_key.py, the offline app recipe (3) against a copy of the runtime's parser rules, the DBL1 value and the VBM1 record in the prebuilt qemu64.bin. The JS in 1.8 is untested. Paths without a prefix are in
VioletOS at commit 0b23070 (branch `codex/dead-west-121`), which matches the PREBUILT image; `up:` = upstream,
`main` at 3ffe268b, then the checkout in `VioletOS/`; `mac/` = `companion/mac/VioletAgent/`.

Conventions
- Guest RAM is `0x40000000 .. 0x7fffffff` (1 GiB). File/ArrayBuffer offset = PA - 0x40000000.
- Every integer in shared memory is **little-endian**, every "word" is u32, unless stated.
- IPv4 addresses are u32 values with the first octet in the top byte (`10.0.2.15` = 0x0a00020f), stored little-endian
  (net.rs:211-213, 414, 544). So bytes in memory are reversed relative to network order.
- Ring positions are free-running u32 counters (wrap mod 2^32), index = pos mod size. Do all differences as `(a - b) >>> 0`.
- Memory ordering: publish data, then the counter/serial. In JS use `Atomics.store/load` on an Int32Array over the
  SharedArrayBuffer for every word named "serial", "seq", "head", "tail", "state"; plain writes for payload before it.
- VA in brackets is where the guest process maps the page (supervisor.c:1071-1189); useful only for reading guest code.

## 1. Net relay ("NET2") at PA 0x49230000

**OPTIONAL for Home.** With no relay the guest sees no network and nothing blocks (section 1.9).
Sources: guest `runtime/open/net.rs` (run by the network bridge, component 28, on AArch64: net.rs:31-34), python host
`tools/net_relay.py`, Mac host `mac/EmulatorNetRelay.swift`. `net_relay.py`, `test_net_layout.py` are identical upstream; upstream
`net.rs` only adds a VPN mailbox module (Fogona Radio only, not served in QEMU).

### 1.1 Page map (0xd0000 bytes, 0x49230000..0x492fffff)

| Offset | PA | Contents |
|---|---|---|
| 0x0000 | 0x49230000 | control page: word0 magic `0x3254454E` ("NET2"), word1 online=3, word2 slots=32, word3 TX=8192, word4 RX=16384 |
| 0x1000 + s*512 | 0x49231000 + s*0x200 | slot header s = 0..31 (ends 0x5000) |
| 0x5000 + s*0x6000 | 0x49235000 + s*0x6000 | rings of slots 0..8 (ends 0x3b000) |
| 0x40000..0x41fff | 0x49270000, 0x49271000 | Bluetooth HCI pages, NOT part of the relay: never touch |
| 0x43000 + (s-9)*0x6000 | 0x49273000 + (s-9)*0x6000 | rings of slots 9..31 (ends 0xcd000) |

Per slot: TX ring (guest -> host) 8192 B at the ring base, RX ring (host -> guest) 16384 B at base + 0x2000.
(net_relay.py:58-67, 100-102; net.rs:92-125, 165-171.)

The guest treats the server as absent unless word0 == magic AND word3 == 8192 AND word4 == 16384; it serves min(word2, 32) slots
(net.rs:317-328). `online` (word1): 0 offline, 1 joined network, 2 phone relay (no UDP, no listen), 3 emulator host (net.rs:329-335).
**Write words 1..4 first, then the magic.** All these pages are read back by the guest at run time, so they can be published before
or after boot. Both hosts publish before starting the CPU; nothing in the guest zeroes them (INFERRED from both hosts working that way).

### 1.2 Slot header (512 bytes)

| Word | Byte | Name | Writer | Meaning |
|---|---|---|---|---|
| 0 | 0x00 | seq | guest | command serial, +1 per command (release) |
| 1 | 0x04 | cmd | guest | 1 CONNECT, 2 CLOSE, 3 UDP, 4 LISTEN, 5 ACCEPT |
| 2 | 0x08 | ack | HOST | last seq taken. Write it LAST when taking a command |
| 3 | 0x0c | state | both | 0 IDLE, 1 CONNECTING, 2 OPEN, 3 PEER_CLOSED, 4 FAILED. Guest sets CONNECTING before a command; host owns it after |
| 4 | 0x10 | errno | both | guest writes 0; host writes a POSITIVE Linux errno with FAILED |
| 5 | 0x14 | ip/arg | guest | CONNECT: IPv4 (0 bytes used when a name is given); LISTEN: backlog; ACCEPT: listener slot index; UDP: 0 |
| 6 | 0x18 | port | guest | CONNECT: destination; UDP: bound port or 0; LISTEN: port (never 0) |
| 7 | 0x1c | tx_head | guest | bytes queued to send (guest zeroes at each command) |
| 8 | 0x20 | tx_tail | HOST | bytes taken from the TX ring |
| 9 | 0x24 | rx_head | HOST | bytes put in the RX ring |
| 10 | 0x28 | rx_tail | guest | bytes read (guest zeroes at each command) |
| 11 | 0x2c | tx_shut | guest | 1: shutdown(SHUT_WR) once the TX ring is empty |
| 12 | 0x30 | port out | HOST | UDP/LISTEN: local port; ACCEPT: peer port |
| 13 | 0x34 | addr out | HOST | UDP/LISTEN: the phone's LAN address; ACCEPT: peer address |
| 14 | 0x38 | owner | guest | pid (0 = the runtime itself) |
| 15 | 0x3c | waiting | HOST | LISTEN: connections waiting to be accepted |
| 16.. | 0x40..0x13f | name | guest | host name, NUL-terminated, at most 253 bytes (256-byte field fully rewritten each command) |
| 80 | 0x140 | tx_pending | host (Radio only) | handset only; in QEMU **leave it 0**, else a closed stream lingers up to 5 s (net.rs:115-116, 231, 293) |

(net.rs:396-430, 126-151; net_relay.py:530-561.)
The guest looks at 3,4,8,9,12,13,15 only when `ack == seq` ("taken", net.rs:173-175, 433-448, 493-495), so the host must zero its five
words (8, 9, 12, 13, 15), set state/errno, and only then store ack = seq.

### 1.3 Commands

- **CONNECT (1)**: name field non-empty -> connect by name (DNS is never sent out: the guest answers apps' queries itself with stand-in
  addresses in 198.18.0.0/15 and hands the host the name: net.rs:26-29). Name empty -> connect to word 5. A name that parses as an
  IPv4 address (any `inet_aton` form) is refused with ENOENT(2) (net_relay.py:200-201). Take at once: errno=0, state=CONNECTING,
  ack=seq; later OPEN or FAILED+errno.
- **CLOSE (2)** (and any unknown command): drop the connection, state=IDLE, ack=seq.
- **UDP (3)**: open a datagram socket; word 12 = word 6 if non-zero else a chosen port; word 13 = LAN address (python) or 127.0.0.1
  (Swift: Swift:457-458); state=OPEN.
- **LISTEN (4)**: only for apps whose manifest says `serve: lan` binding the wildcard address (sockets.rs:505-535). Python: a loopback
  listener; word 12 = port, word 13 = LAN address, word 15 = 0, state OPEN; errors 22 (port 0), 98 (port in use), 95 (through a SOCKS
  relay). **The Mac app answers FAILED 95 (EOPNOTSUPP)** (Swift:292-293).
- **ACCEPT (5)**: word 5 = listener slot, must have the same owner (word 14) else 22; none waiting -> 11 (EAGAIN); else pop the oldest,
  decrement the listener's word 15, word 12/13 = peer port/address, OPEN. **The Mac app answers 22** (Swift:294-295).

### 1.4 errno values (Linux numbers, positive)

EPERM 1, ENOENT 2 (name did not resolve, or an address given as a name), EIO 5, EAGAIN 11, EACCES 13, EINVAL 22, EOPNOTSUPP 95,
EAFNOSUPPORT 97, EADDRINUSE 98, EADDRNOTAVAIL 99, ENETDOWN 100, ENETUNREACH 101, ECONNABORTED 103, ECONNRESET 104, ETIMEDOUT 110,
ECONNREFUSED 111 (also the default), EHOSTDOWN 112, EHOSTUNREACH 113 (net_relay.py:77-88, Swift:809-829).
SOCKS5 reply code -> errno: 1:5, 2:13, 3:101, 4:113, 5:111, 6:110, 7:95, 8:97 (net_relay.py:268).
A send/recv error on an open stream -> errno 104, state FAILED.

### 1.5 Streams

- Send: bytes TX[tail..head). Advance word 8 by what was accepted. When word 11 == 1 and head == tail and not yet shut: half-close.
- Receive: at most `16384 - (rx_head - rx_tail)` bytes free. Copy into RX ring, then advance word 9.
- Peer's end of stream: store word 9, then state = PEER_CLOSED. The guest still reads what is buffered and may still send
  (the host keeps pumping TX in PEER_CLOSED: net_relay.py:479-509).
- Guest close with bytes still queued: guest sets word 11 = 1 and keeps the slot until `word7 == word8` and state is PEER_CLOSED/FAILED,
  or 5 s, then sends CLOSE (net.rs:216-298). So the host should report PEER_CLOSED promptly after its half-close completes.

### 1.6 UDP framing (same frame both ways)

```
off 0  u16  body = number of bytes after this field = 7 + nameLen + payloadLen
off 2  u32  IPv4 (0 when a name is given)
off 6  u16  port            (host order value, little-endian)
off 8  u8   nameLen         (host -> guest: always 0)
off 9  name[nameLen], payload
```
All little-endian; frames are packed back to back and wrap byte-wise. Guest payload <= 1472 (net.rs:145-146). Guest -> host: `body < 7`
or `head - tail > 8192` = corrupt: set tail = head. `7 + nameLen > body`: skip the frame. A name that is an address literal: drop.
Host -> guest: if `16384 - used < body + 2` drop the datagram, never write a partial one. **Never write body < 7**: the guest returns
None without advancing and the socket is stuck (net.rs:539-542). Frames to a name wait at the head of the ring for the lookup, at
most 5 s (python); Swift resolves synchronously.

### 1.7 Names ending in ".violet" (the companion's own endpoints)

| Name:port | Served by | Bytes |
|---|---|---|
| `agent-relay.violet:80` | plain TCP to the Mac's LocalRelayServer (Swift:400-404); HTTP, see 1.10 | HTTP/1.1 |
| `agent-pair.violet` | SOCKS relay: sends a pairing invitation text + "\n", then closes (companion/ios/App/Socks5Server.swift:405-407, 519-528) | text |
| `time.violet` | iOS SOCKS server: 4 bytes big-endian Unix time, then close (same:396, 573-580). NOT in the Mac relay's allowed names, and nothing in runtime/open asks for it | u32 BE |
| `sentinel.violet` | the Mac's Shield (same:397-404) | not needed |
| `shield-flows.violet:7001` | the Shield's evidence stream (same:391-395) | not needed |

Allowed set: agent-pair, agent-relay, sentinel, shield-flows (Swift:36-41). Any other `*.violet` name, or any of these with no
companion, fails at once with ECONNREFUSED 111 (net_relay.py:233-234, Swift:417-419). `agent-relay.violet` is dialled as TCP port 80.

### 1.8 Per-pass algorithm (JS, single thread, cooperative)

```js
const NET = 0x49230000 - 0x40000000, SLOTS = 32, TX = 8192, RX = 16384;
const hdr   = s => NET + 0x1000 + s*512;
const rings = s => NET + (s < 9 ? 0x5000 + s*0x6000 : 0x43000 + (s-9)*0x6000);
const W = (s,i) => Atomics.load(i32, (hdr(s) >> 2) + i) >>> 0;
const P = (s,i,v) => Atomics.store(i32, (hdr(s) >> 2) + i, v | 0);
// start: words 1,2,3,4 of the control page = 3,32,8192,16384; then word 0 = 0x3254454E
function pass() {
  takeFinishedDials();                       // each {slot, use, conn | errno}; ignore if use != uses[slot] (close conn)
                                             //   ok: errno=0 then state=OPEN;  failed: errno=e then state=FAILED
  for (let s = 0; s < SLOTS; s++) {
    const seq = W(s,0);
    if (seq !== W(s,2)) {
      const cmd = W(s,1);
      drop(s);                               // close transport, uses[s]++, clear udp/shut/listen state
      for (const i of [8,9,12,13,15]) P(s,i,0);
      if (cmd === 1)      { P(s,4,0); P(s,3,1); startDial(s, uses[s], cstr(hdr(s)+64,256), W(s,5), W(s,6)&0xffff); }
      else if (cmd === 3) udpOpen(s);        // words 12,13; errno=0; state=OPEN   (or fail 101)
      else if (cmd === 4) fail(s,95);        // or a real listener
      else if (cmd === 5) fail(s,22);        // or accept
      else                P(s,3,0);
      P(s,2,seq);                            // ack LAST
    }
    pump(s);
  }
}
function pump(s) {
  const c = conn[s], st = W(s,3);
  if (!c || (st !== 2 && st !== 3)) return;
  if (c.udp) return pumpUdp(s);
  const head = W(s,7); let tail = W(s,8);
  if (W(s,0) !== W(s,2)) return;             // superseded: the ring may already hold the next use's bytes. Test AFTER reading head
  while (head !== tail) {                    // send contiguous pieces: min(head-tail, TX - tail%TX)
    const n = c.write(u8, rings(s) + tail % TX, Math.min((head-tail)>>>0, TX - tail%TX));   // <0: P4=104, P3=4, return
    tail = (tail + n) >>> 0; if (!n) break;
  }
  P(s,8,tail);
  if (W(s,11) === 1 && head === tail && !shut[s]) { c.end(); shut[s] = true; }
  if (W(s,3) !== 2) return;
  let rin = W(s,9); const rout = W(s,10);
  // copy from c's inbound queue while ((rin-rout)>>>0) < RX, in pieces min(free, RX - rin%RX), at rings(s)+TX+rin%RX
  P(s,9,rin);
  if (c.inboundEmpty && c.ended) P(s,3,3);   // AFTER word 9
}
```
`P(s,3,..)` for a dial result must be written only while the slot is still the same use. Everything that can wait (dial, name lookup)
must be off this pass. Cadence: python sleeps 2 ms; Swift 2 ms while active, 25 ms after 250 ms idle (Swift:306-313). In JS a 4 ms timer
plus "run a pass whenever a transport has data" is enough; the guest itself polls (section 5.6), there is **no doorbell or interrupt**.
On a snapshot restore set every slot whose state is CONNECTING or OPEN to PEER_CLOSED before starting (Swift:161-171).

### 1.9 No host answer / what to serve in a browser

- Magic absent: `online()` = 0, every connect returns ENETUNREACH at once (net.rs:396-399); Home runs, clock stays at build time.
- Magic present but the relay stops: a command never acked reads as CONNECTING forever (net.rs:433-438); apps see a hanging connect.
  So publish the magic only if the relay really runs, and always ack.
- A browser has no raw sockets. Behind `startDial` are (a) in-page servers for the `.violet` names; (b) a WebSocket to a tunnel for
  everything else (`docs/network.md`, with its errnos); (c) without a tunnel, FAILED 101. TLS runs in the guest, so `fetch()` cannot
  stand in for port 443.
- **Clock**: the guest sets its clock by SNTP over UDP slots to `time.cloudflare.com`, `time.google.com`, `pool.ntp.org` port 123
  (runtime/open/sntp.rs:32), when `online` is 1 or 3 (timesync.rs:102). A round starts 5 s after the network is up and lasts at most 8 s; each
  server is asked twice (by name, to learn its address, then at that address). The clock is set when **two of the three** agree within 2 s.
  An answer must echo the 64 random bits of the request's transmit timestamp, come from port 123 of the address asked (one address
  counts for one server only), have a valid stratum/leap, arrive within 1 s, and lie between the image build time and +20 years. Next
  round after 6 h; after a failure 2 min growing to 1 h (runtime/open/README.md:103). So an in-page SNTP responder works if it
  gives each of the three names its own address. Simpler: the RSM1 block (section 8.2) sets the clock with one write.

### 1.10 `agent-relay.violet:80` (only for pairing the Agent; OPTIONAL)

Plain HTTP/1.1, one request per connection (`Connection: close`), header block <= 16384 bytes (mac/LocalRelayServer.swift:241-500; same protocol in
`tools/chariot-relay/relay.py`). ROOM = 32 lowercase hex digits, role = `phone` or `mac`, ID = 8..32 lowercase hex digits.
- `GET /health` or `/` -> 200, JSON `{"ok":true,"rooms":N}`. Anything unknown -> 404, empty body.
- `GET /v1/pipe/ROOM?role=ROLE` + `Upgrade: websocket` + `Sec-WebSocket-Key` -> 101, `Sec-WebSocket-Accept` = base64(SHA1(key + "258EAFA5-E914-47DA-95CA-C5AB0DC85B11")).
  The query must be exactly `role=phone` or `role=mac`. Binary messages (opcode 2) go to the other role of the room as one binary message; text is dropped; ping
  is answered with pong; a message over 1 MiB closes the connection. A second peer with the same role replaces the first.
- `/v1/send/ROOM?role=ROLE&id=ID` (the method is not checked), body of Content-Length <= 2 MiB = records {u8 opcode, u32 **big-endian** length, bytes}; records with opcode 2 are forwarded. -> 200, empty.
- `/v1/recv/ROOM?role=ROLE&id=ID` -> waits up to 8 s, then 200 `application/octet-stream` with the queued records in the same form (possibly empty), or 410 when this id was replaced or closed. An id not seen for 60 s is dropped.
- Both roles present: each gets a text message (opcode 1) `{"peer":"up"}`; when one leaves the other gets `{"peer":"down"}`.
The content is end-to-end encrypted between phone and Mac; the relay only forwards. Without it the Agent app stays unpaired and everything else works.

## 2. Installing and launching apps, pushing files

Three independent channels exist. **OPTIONAL for Home.** Recommended for the web app: VSHM commands (2.2) for `violet push`-style installs,
VHSP (2.4) only for replacing a built-in app live, and the initfs (section 3) for anything that must be there at boot.

### 2.1 Install mailbox ("USB window"), PA 0x49100000, 17 pages

Guest: runtime/open/mod.rs:2222-2298 (VA 0x09500000). Host: tools/emulator_push.py; mac/BundledEmulator.swift:1194-1290.

| Byte | Writer | Field |
|---|---|---|
| 0 | host | u32 `commit` serial |
| 4 | guest | u32 `done` serial |
| 8 | guest | u32 result: 0 ok, 1 failed, 2 not allowed (handsets only) |
| 16 | host | u32 file offset of this block |
| 20 | host | u32 block length 0..65536 |
| 24 | host | name, NUL-terminated, < 192 bytes |
| 0xf00 | both | RSM1 block (section 8.2). Not part of the mailbox; keep it intact |
| 0x1000 | host | data, up to 65536 bytes (PA 0x49101000..0x49110fff) |

Per block, host: wait until word0 == word1; write the data; zero bytes 16..215; write offset, length, name; then store word0 = word0+1; wait
until word1 == word0; word2 must be 0. The transfer ends with one empty block (length 0, offset = total size) = **commit**. Blocks go in
order. Guest acts when word0 != word1, stores word2, then word1. Fresh zero RAM is the correct initial state.

Name forms:
- `bundle/NAME` or `bundle/NAME\tTITLE`: a VBDL1 bundle (2.3), stored on the disk (survives a reboot).
- `data/REL`: a file `/data/REL`. Offset 0 creates or truncates it and makes parent folders. REL: non-empty, no leading `/` or `.`, no empty,
  `.` or `..` part. Exceptions `.publish-code`, `.publish-key` (65 bytes `hex32.hex32`). An empty `home.layout` at offset 0 deletes that file;
  `twin_prefs.blob` merges `key=value` lines into `/data/.settings` (mod.rs:1907-2100).
- `NAME`: raw program (ELF, script, `VZ1`, `VGZ1`). Staged in RAM as `/apps/.NAME.part`; the commit's offset must equal the staged size
  (mod.rs:2104-2220). A new name is kept on disk when Storage can, else only in RAM. A built-in app's name replaces that app **in RAM until
  the restart**. `.home` and `.manifests` are allowed names (title list and manifest list).

Time-outs used by the hosts: first block 30 s (Mac) / 600 s (python, covers boot), later 10 s / 60 s. While blocks flow the guest looks every
1 ms, otherwise every 8-50 ms (section 5.6).
If the host never writes: nothing happens. If the guest is not up yet, word1 does not move.

### 2.2 Through VSHM (preferred; section 5)

`INSTALL_BEGIN` (arg0 = total bytes, payload = `name\0title`, flags 2 REPLACE | 4 RAW_ELF) -> `INSTALL_CHUNK` x n (arg0 file offset, arg1 length, arg2 =
monotonic bulk offset; 64 KiB each, at most 256 KiB) -> `INSTALL_COMMIT` (arg0 total, payload = 32-byte SHA-256 of the whole file, same flags).
`INSTALL_ABORT` cancels. `DATA_WRITE`/`DATA_READ` for /data files. Without RAW_ELF the file is a VBDL1 bundle. Each command is answered by one
CMD_DONE event with status 0 or -errno and a JSON or text body. (runtime/open/shm.rs:605-820; mac/EmulatorShmRing.swift:733-900.)

Launch: `LAUNCH_APP` payload `name` (or `/path`), flag 1 = do not wake; reply JSON `{path,pid,already_running,locked,asleep,paired}`; status -22 bad
name, -2 cannot launch, -5 failed. There is no other host-side launch channel (the user's tap on Home is the other way).

### 2.3 File forms of an app

1. **Bare program**: AArch64 ELF64 (musl static or static-pie), or a script starting `#!`; optional **manifest trailer** at the end of the file:
   manifest text, u16 little-endian text length, `VMF1`. Text lines `caps: ..`, `data: ..`, `tmp: ..`, `serve: lan`, `why: ..`.
2. `VZ1\0` + u32 LE unpacked length + raw deflate (at most 8 MiB unpacked): a compressed bare program.
3. `VGZ1` + u32 LE gzip length + gzip of a cpio newc package (unpacks to /bin, /lib).
4. **VBDL1 bundle** (runtime/open/bundle.rs; tools/vbundle.py; packer to copy: mac/EmulatorCPIO.swift:641-735). 64-byte header, all u32 LE:

| Byte | Field |
|---|---|
| 0 | `VBDL1\0\0\0` |
| 8 | version 1 |
| 12 | flags, bit 0 = has the per-chunk digest table (always set it) |
| 16 | entry_count (1..16384) |
| 20, 24 | index offset, length |
| 28, 32 | manifest offset, length |
| 36, 40 | entry path offset, length (the program to run, e.g. `bin/NAME`) |
| 44 | total_size (multiple of 65536, at most 512 MiB) |
| 48, 52 | digest table offset, length = 32 * number of 64 KiB payload chunks |
| 56 | chunk shift = 16 |
| 60 | 0 |

   Index record: u16 path length (<= 512), u16 flags (0 file, 1 executable, 2 symlink), u32 mode (0o100755), u32 offset from the file start, u32
   length, path, zero padding to 4. Order: header, entry path at 64, manifest text (4-aligned), index, digest table, zero padding to
   the next 65536, payload. The SHA-256 of each 64 KiB payload chunk (last one zero-padded) is one table entry. The metadata (everything before the payload) is
   at most 4 MiB. The table length depends on the payload start only through rounding: loop until it stops changing.
   Store rules (appstore.rs:660-673, 960-1040): name `[a-z0-9_-]`, at most 12 characters for a new app; not a built-in app's name; at most 31
   installed; blocks in order, each a multiple of 512 bytes except the last. Error "no app storage" when the disk has no app extent or /data
   is not open.

The store's on-disk directory (`VAPPS1`) is sealed with the volume key: **never write apps into the disk image from the host.**

### 2.4 Live hot-swap "VHSP", PA 0x59000000, 16 MiB

For replacing a running **built-in** `/apps/NAME` (PIE ELF, ET_DYN, EM_AARCH64, W^X segments; not a system service). Guest: runtime/open/hotswap.rs.

| Byte | Writer | Field |
|---|---|---|
| 0x00 | guest | magic 0x50534856 ("VHSP") |
| 0x04 | guest | version 1 |
| 0x08 | guest | flags: 1 ready, 2 shadow launch supported |
| 0x0c | guest | max payload 16,773,120 |
| 0x10 | host, LAST | req_seq |
| 0x14 | guest, last | ack_seq |
| 0x18 | host | op 1 swap, 2 roll back, 3 remove the shadow, 4 query |
| 0x1c | guest | status 0 ok, 1 rolled back, 2 bad ELF, 3 SHA mismatch, 4 unsupported app, 5 hang, 6 internal, 7 busy |
| 0x20 / 0x24 | guest | rollback_seq / new pid |
| 0x28 / 0x30 | guest | u64 swap ns / u64 first-frame ns |
| 0x38 | host | payload length |
| 0x3c | host | flags 1 launch, 2 prefer shadow, 4 allow probation |
| 0x40 | host | sha256[32] of the payload |
| 0x60 | host | app name[64], NUL-padded |
| 0xa0 / 0xe0 | guest | name[64] of a rolled back app / detail text[128] |
| 0x1000 | host | payload |

Host: wait for magic and flag 1; write payload, fields; bump req_seq; wait ack_seq == req_seq. The guest gives the new program 3.5 s to draw its first
frame and watches it for 5 s, then goes back to the old one on a crash (rollback_seq moves). The change lives in RAM only: to keep it, also
put the ELF in the initfs used for the next boot (mac/EmulatorOSStore.swift:353-453 does exactly that).
Fresh RAM must be zero at +0 and +8 before a boot; on a reset without clearing RAM, zero these two words (`clearVHSPForReset`).

## 3. initfs.cpio

**REQUIRED**: 57,614,992 bytes loaded at PA 0x4a000000 before the CPU starts. Read-only for the guest: the supervisor maps the 96 MiB window
0x4a000000..0x4fffffff into the Open Runtime at VA 0x10000000 (supervisor.c:1899-1910), so the file may be at most 100,663,296 bytes, and the rest of the
window must be zero or anything after a `TRAILER!!!`. Missing or bad: the Open Runtime does not start, the supervisor falls back to the closed
SDK screen (INFERRED); with no `apps/home` in it `start_home` returns silently (device.rs:1335) and only the plain list is drawn; no Home.

- **Format**: cpio newc. Header 110 ASCII bytes: magic `070701`, then 13 fields of 8 hex digits: ino, mode, uid, gid, nlink, mtime, filesize,
  devmajor, devminor, rdevmajor, rdevminor, namesize (with NUL), check. Then name + NUL padded so header+name is a multiple of 4, then data padded
  to 4. Ends with the entry `TRAILER!!!`. A first word `VGZ1` instead means the gzip form (handset only; works here too but costs pool memory:
  mod.rs:540-560).
- **Runtime parser** (fs.rs:157-200): stops at the trailer or a bad magic; a **later entry with the same path replaces the earlier one**; parent
  folders are made as needed; mode type bits 0100000 file, 0120000 symlink, 0040000 folder.
- **Contents of the prebuilt**: 627 entries. `apps/*` (home + 23 titled apps: abi64 agent arcade bitchat c64 calculator chess community
  compass health hypernova ladybird maps meld missions moonlander music myviolet notes pixels recorder settings store), `apps/.home`,
  `apps/.manifests`, `bin/` (only python3, 11 MB), `lib/python3.12`, `etc/` (fonts, marks/*.bin icons, CA certificates,
  map, `resolv.conf` = nameserver 10.0.0.53, `violet-commit` = fcea1256d139b3f330c15e472c7512f4f596230a).
- **Verified boot does not cover it.** The VBM1 record at file offset 0x80c4a8 of qemu64.bin has apps_len 0 and flags 0 (target "QEMU", kernel_len
  2,482,176, root_len 1,572,864), so any initfs is accepted. The kernel and root task in qemu64.bin ARE signed: do not patch that file.
  VBM1 layout (192 bytes, 128 signed + 64 ECDSA P-256 signature): magic, u32 key_id, u32 version, target[4], u32 kernel_len, root_len, apps_len, flags (1 = apps
  bound), sha256 of kernel @32, root task @64, apps @96.

**Add an app offline** (pure JS, no rebuild): the trailer header starts at offset 57,614,868. Overwrite from there with:
1. entry `apps/NAME`, mode 0100755, the ELF;
2. entry `apps/.home`, mode 0100644: the full old text plus the line `NAME\tTitle\n` (this is what makes a tile);
3. entry `apps/.manifests`, mode 0100644: the full old text plus `@NAME\n` and the manifest lines;
4. a new `TRAILER!!!` entry (padding the archive end to 512 is customary, not needed).
Whole-file replacement of 2 and 3 works because a later entry wins. `apps/.manifests` is a FILE. (The Mac's own offline install writes
`apps/.manifests/NAME`, which the runtime does not read: INFERRED Mac bug; do not copy it.) Unknown apps get a letter tile:
pictures come from `/etc/marks/*.bin` by built-in name (home/src/tile.rs:311; INFERRED fallback).

**Boot cost worth knowing**: at start the Open Runtime takes one SHA-256 of the image slice (mod.rs:574). For a raw cpio that slice is the **whole
96 MiB window**, not the file (mod.rs:543, sys.rs:219), with BearSSL's portable C code (`sha2_instructions` is only set for another
board: image/packages/build.py:462). That is about 1.6 million SHA-256 blocks of guest code on every boot. The digest is only compared
with overlays' metadata (overlay.rs), so its value does not matter. Way around it without touching signed code (INFERRED, not
tried): load the image in the `VGZ1` form (`VGZ1`, u32 LE gzip length, gzip member). Then the slice is the unpacked size only
(mod.rs:540-571). Use a trimmed cpio and *stored* deflate blocks (inflate.rs:136-142) so that unpacking is a copy. Price: the
unpacked size is taken from the apps' memory pool.

## 4. Disks

### 4.1 Main disk: virtio-blk on virtio-mmio slot 0 (0x0a000000)

**OPTIONAL in one precise sense: either no device at all, or a working device plus a valid root key. Nothing in between.**

| Host gives | Guest does |
|---|---|
| No device (slot answers DeviceID 0, magic may be valid) | Storage answers OFFLINE; Display treats it as "nothing was ever kept" and opens (trusted.rs:493-497). **Home starts**, /data lives in RAM, installs fail with "no app storage", every boot is a first boot |
| Device + root key, zero-filled disk | First boot formats: `/data: volume made`, Home starts, everything persists |
| Device, **no or bad root key** | `/data: volume closed (DATA NO ROOT KEY)`; Display locks for good with "STORAGE UNREADABLE - RESTART" (trusted.rs:499-504). **Home never starts** (mod.rs `!home_tried && trusted_ui::opened()`) |
| Device with an old volume, another root key | same, closed; never reformatted |
| First boot but too little timer jitter (section 4.4) | `volume closed (DATA NO ENTROPY)`; same dead end |
| Disk smaller than at the first boot, or grown past a layout limit | `DATA PLACE GONE`; same dead end. Delete the disk instead of resizing it |
| A request takes more than 500 ms of guest time | the driver retires the device for this boot (block.rs:148-153): EIO from then on |

Driver facts (services/storage/block.rs:44-170), for the device model:
- MagicValue 0x74726976, Version 2 (modern; not legacy), DeviceID 2. Needs features VERSION_1 (bit 32) and FLUSH (bit 9); must not offer RO (bit 5).
  It accepts exactly those two. After FEATURES_OK it re-reads status bit 3. Capacity (config 0x100/0x104) >= 2 sectors.
- Queue 0 only, QueueNumMax >= 8, QueueReady must read 0 before set-up (so a reset must clear it). Queue memory in the page 0x49200000: descriptors +0,
  available +128, used +160, request header +256 (16 B: type, 0, sector u32, 0), status +272, data +512. Eight entries.
- One request at a time, 512 bytes each: type 0 read (chain 0->1->2, data descriptor flags WRITE|NEXT), type 1 write, type 4 flush (chain 0->2). `used.idx` at
  +162 is **polled in a tight loop**; no interrupt is used (interrupt status is read and acked by hand). used.id must be 0, status byte 0.
- So the best device completes the request synchronously inside the QueueNotify write (offset 0x50). Back it with a sparse block map in memory and
  save dirty blocks to IndexedDB/OPFS in the background; treat type 4 (flush) as the point where a consistent copy may be cut.

Size and layout (extent.rs:75-125; sectors of 512 bytes):

| Disk size | Installed apps | /data volume | Notes |
|---|---|---|---|
| >= 1 GiB (2^21 sectors), **what the Mac uses** | 524288 + 1048576 (512 MiB) | 1572864 + 262144 (128 MiB) | sparse: only touched blocks need memory |
| 16 MiB .. < 1 GiB (run.py: 16 MiB) | 4096 + 24576 (12 MiB) | 28672 + 4096 (2 MiB) | smallest with useful storage |
| 1 MiB .. < 16 MiB | what fits from 4096 | 1120 + 928 (464 KiB) | |

The first megabyte holds the old flat files, the root-key place (handset only) and two copies of the "data place" record. OTA slots exist on a
disk >= 296960 sectors: misc at 32768, slots at 34816 and 165888, 131072 sectors each; unused unless an update is installed.
Contents are encrypted (XTS-AES-256 with a key wrapped by the root key): **the host cannot read or prepare files in it**. Seed files through the
mailbox/VSHM after boot, or ship a disk image that was formatted by a real boot together with its root key.

### 4.2 Root key, 64 bytes at PA 0x49003000 (REQUIRED with a disk)

`VRK1`, u32 1, key[32] random and not all zero, then the first 24 bytes of SHA-256(bytes 0..39) (services/storage/crypt/provision.rs:14-45;
tools/root_key.py:34-47). Host writes it before the CPU starts, once. The guest maps it read-only into Storage and the Sentinel. **Keep it with the
disk image for ever**: losing it loses the disk; "reset the phone" = delete both and make a new key.

```js
const blob = new Uint8Array(64); blob.set([0x56,0x52,0x4b,0x31, 1,0,0,0]);
crypto.getRandomValues(blob.subarray(8,40));
blob.set(new Uint8Array(await crypto.subtle.digest('SHA-256', blob.slice(0,40))).subarray(0,24), 40);
```

### 4.3 Packages disk (virtio-mmio slot 24, 0x0a003000) and catalogs: OPTIONAL

4 MiB, zero-filled, DMA page 0x49203000, same driver, read by the supervisor at boot (`volume_load`). Two banks of 2945 sectors: descriptor sector `VOL1`, u32
generation, u32 length, u32 CRC-32 of the data, u32 CRC-32 of the first 16 bytes; then the data. Blank or missing -> the factory catalog inside
qemu64.bin. Only system package updates write it. For the browser: leave the device out.

Catalog windows the supervisor reads at boot (supervisor.c:2232-2262): report page 0x49300000 (word 2 generation, word 3 source), staged 0x49400000 (2 MiB), previous
0x49600000 (2 MiB), inbox 0x49800000 (1 MiB), local 0x49a00000 (2 MiB), new 0x49c00000 (2 MiB). **They must be zero in fresh RAM** (= factory).

Rollback floor PA 0x47870000 (3 words `VBFL` 0x4C464256, floor, ~floor): all zero = floor 0, which is what the Mac leaves (no rollback-floor file in the
bundle). Any other broken value makes the loader refuse to boot with reason 5 (boot/loader/verified.rs:73-82).

### 4.4 Entropy (a boot risk specific to a new emulator)

The runtime has **no hardware random source at boot**: the RNG device on slot 16 (0x0a002000) is used by the Radio's TLS test only. It seeds itself from timer
jitter (sys.rs:670-696, entropy.rs:132-191): read CNTVCT after each yield; a sample counts when its step differs **by more than 1 tick from each of the
last 8 steps**; two such samples give one bit; 256 bits are needed within 32768 samples (so 512 counting samples). Fail -> log `entropy: too little timer
jitter`, first-boot format refused, and "no entropy to start an app" for every app (tried again at each start).
Consequences for TinyARM:
- CNTVCT must advance with fine steps. `performance.now()` clamped to 5-100 us gives steps of 0 or one large quantum and few counting samples; a pure
  "N ticks per instruction" clock gives nearly equal steps for equal yields. Mix them: interpolate by instruction count between host clock
  samples, and add a few random low bits (monotonic) per timer read or per scheduling slice.
- Workaround that needs no jitter for *apps*: write RSM1 (8.2) before boot; its 32 bytes seed the generator at the first runtime poll. It does not
  help the first-boot format, which happens earlier (mod.rs:579-583). A disk already formatted opens without entropy.
- Success line: `[open] entropy: seeded from timer jitter (N bits credited to M samples)`.

## 5. VSHM, the shared-memory rings, PA 0x49120000 (448 KiB)

**OPTIONAL for boot and Home; REQUIRED in practice for a good app** (multi-touch, keys, text, launch, install, status, log). Without it the guest runs the same
and touch must use the serial fallback (5.5). Host: mac/EmulatorShmRing.swift; guest: runtime/open/shm.rs, shm_ring.rs, services/display/shm_touch.rs.

### 5.1 Map (H = host writes, G = guest writes)

| Offset | PA | Who | Contents |
|---|---|---|---|
| 0x00000 | 0x49120000 | H | touch header |
| 0x01000 | 0x49121000 | H | touch ring, 64 x 64 B |
| 0x02000 | 0x49122000 | G (Display) | touch ack page |
| 0x04000 | 0x49124000 | H | command header |
| 0x08000 | 0x49128000 | G (Open Runtime) | guest header; telemetry at +0x80 |
| 0x09000 | 0x49129000 | G | event ring, 64 x 256 B |
| 0x10000 | 0x49130000 | G | log ring, 32 KiB |
| 0x18000 | 0x49138000 | G | large response, 32 KiB |
| 0x20000 | 0x49140000 | H | command ring, 128 x 512 B |
| 0x30000 | 0x49150000 | H | bulk ring, 256 KiB (ends 0x49190000) |

Pages between (0x03000, 0x05000-0x07fff, 0x0d000-0x0ffff) are unused.

Touch header (H): +0 magic 0x4d485356 ("VSHM"), +4 version 1, +8 session, +0x10 head seq, +0x14 doorbell seq, +0x18 u64 host ns.
Touch slot `(seq-1) & 63` at 0x01000: +0 u32 seq (written last), +4 u16 count 1..6, +6 u16 flags (1 = lift all, 2 = multi), +8 u64 host ns, +0x10 six contacts of 8 bytes:
u16 x (0..719), u16 y (0..1599), u8 slot 0..5, u8 state (1 down, 2 move, 3 up), u16 0. Then header head seq = seq, doorbell seq + 1.
Touch ack (G): +0 magic, +8 session, +0x0c tail, +0x10 last seq, +0x14 ui mode, +0x18 ui flags, +0x20 u64 guest ns.

Command header (H): +0 magic, +4 version 1, +8 session (non-zero), +0x0c flags 0, +0x10 cmd_head, +0x14 doorbell seq, +0x18 u64 bulk_head, +0x20 large_ack (unused).
Guest header (G): +0 magic, +4 version, +8 session_ack, +0x0c state (1 early boot, 2 ready, 3 asleep, 4 locked), +0x10 caps 0x1ff, +0x14 boot_epoch, +0x18 cmd_tail,
+0x1c ev_head, +0x20 u64 bulk_tail, +0x28 u64 log_head, +0x30 last touch seq, +0x34 large_resp_seq, +0x38 u64 last touch ns.
Telemetry (G, seqlock) at guest header +0x80: seq (odd = being written; read, copy, re-read), +0x84 flags (bit 0 locked, 1 opened, 2 passcode set, 3 system covers the app,
4 asleep, 5 open apps focused, 6 Agent paired, 7 Agent on, **8 Home is running**), +0x88 foreground pid, +0x8c running apps, +0x90 app limit, +0x94 present count, +0x98
u64 guest ns, +0xa0 char[32] foreground app, +0xc0 char[32] mode ("asleep", "lock", "prompt", "home", "app").

Command slot `cmd_head & 127`: +0 u32 req_id, +4 u16 op, +6 u16 flags, +8 u32 arg0, +0xc u32 arg1, +0x10 u64 arg2, +0x18 u16 payload length (<= 484), +0x1a u16 0, +0x1c payload.
Event slot `ev & 63`: +0 u32 seq, +4 u16 kind (1 CMD_DONE), +6 u16 flags (1 LARGE_RESP), +8 u32 req_id, +0xc i32 status, +0x10 u32 arg0, +0x14 u32 arg1, +0x18 u64 guest ns, +0x20 u16 payload length,
+0x22 u16 0, +0x24 payload (<= 220). With LARGE_RESP: arg0 = length, arg1 = sequence, body at 0x18000; check guest header +0x34 == arg1 before and after copying.

### 5.2 Negotiation

Host, **before boot**: zero the six header/ring areas listed in 8.1, write version 1 / session S (random, non-zero) / heads 0 into both host headers, then both magics last.
Guest `early_init` (first thing the Open Runtime does) clears its own pages and writes session_ack = S with state 1; Display does the same on its ack page.
Ready for commands: guest magic valid and session_ack == S. Commands queued earlier are kept and run when the loop starts (shm.rs:286-325).
Changing S at run time makes the guest snap its cursors to the host's heads and forget a running install: use it after a snapshot restore or a page reload.
Note: if only the Open Runtime restarts (boot_epoch changes), it re-reads up to the last 128 command slots (shm.rs: `prev == 0`), so rotate S when boot_epoch changes (INFERRED hazard).

### 5.3 Send a command

Require `cmd_head - cmd_tail < 127`. (Bulk: need `bulk_head + len - bulk_tail <= 262144`; copy at `bulk_head % 262144` with wrap; then store bulk_head += len.) Write the slot, store cmd_head+1, doorbell seq+1,
then the UART doorbell (5.4). Wait for the event with the same req_id; keep your own event tail (start at 0), and if ev_head - tail > 64 skip to ev_head - 64. Nothing is acked to the guest.

| Op | Name | Arguments -> answer |
|---|---|---|
| 1 | PING | -> 0 |
| 2 | STATUS | -> JSON |
| 3 | TEXT | payload UTF-8 to the app in front; -13 locked/covered, -19 no app |
| 4 | KEY | arg0: 1 volume up, 2 volume down, 3 Home, 4 power, 0x100+HID usage; arg1: 0 up, 1 down, 2 tap |
| 5 | LAUNCH_APP | section 2.2 |
| 6 | HOME | go Home |
| 7 | LIST_APPS | -> JSON |
| 8 | UNINSTALL | payload name |
| 9-12 | INSTALL_BEGIN / CHUNK / COMMIT / ABORT | section 2.2 |
| 13 | DATA_WRITE | arg0 offset, arg1 length, arg2 bulk offset, payload path under /data, flag 8 append; -13 while /data is closed |
| 14 | DATA_READ | arg0 offset, arg1 max <= 32768, payload path |
| 15 | POWER | arg0 0 on, 1 off, 2 toggle, 3 power off, 4 reboot |
| 18 | SET_SETTING | payload "key value" |
| 19 | SHELL_SYS | payload one of installed, running, device, frames, get KEY, memory, ui-tree -> text |
| other | | -38 |

This is not a shell: SHELL_SYS answers only those fixed queries.

### 5.4 Doorbell

Two bytes into UART0's receive FIFO: `0xA5 0xA5` for commands, `0x5A 0x5A` for touch. They raise PL011 interrupt INTID 33 only when word 0x4900003c == **0x44424C31** ("DBL1", bytes 31 4C 42 44) at the time the Touch
service starts (targets/qemu/fixture.c:22, 176-190). **The task's command line quotes 0x44424331; every source says 0x44424c31** (fixture.c:22, EmulatorShmRing.swift:94,
BundledEmulator.swift:1021), and the prebuilt qemu64.bin builds the constant 0x44424c31 in code twice and 0x44424331 never (checked). With a wrong value the guest silently uses the serial touch protocol and takes no interrupt.
With DBL1 set, the serial protocol is off (fixture.c:26-30): then touch comes from the VSHM ring only, so DBL1 without the VSHM headers means no touch at all.
PL011 needs of this path: LCR_H.FEN with 16-byte FIFO, IFLS 0 (interrupt at >= 2 bytes), RXIM (bit 4) and RTIM (bit 6, receive time-out, for a lone byte), MIS at 0x40, ICR at 0x44, FR.RXFE (bit 4).
Commands also work without a doorbell (5.6); it only cuts latency.

### 5.5 Touch without VSHM

With 0x4900003c != DBL1 the Touch service polls UART0 and takes 6-byte packets (fixture.c:26-43): the raw controller report bytes tools/run.py's viewer sends. Prefer VSHM: single
contact only here, and each packet needs its own poll.

### 5.6 How often the guest looks at shared memory

- VSHM commands: on every pass of the runtime loop; a pending command also stops the loop from sleeping (mod.rs:2798, 2935).
- Mailbox, RSM1, clock, hot-swap: `poll_interval` (mod.rs:2526-2553): 1 ms for a second after an install block or while hot-swap is hot; 50 ms with nothing running; with the touch interrupt ring
  live 8 ms (focused) or 16 ms; polled touch 4 ms while touching, 8 ms focused, 16 ms otherwise. RSM1 is also looked at on **every** Linux system call.
- Relay slots: whenever an app is waiting on a socket, at the loop's cadence.
So a host that writes shared memory without any interrupt is seen within 50 ms at worst.

## 6. Audio

**OPTIONAL.** The guest paces itself by its own clock and never waits for a host that is not there. Two outputs are written at the same time, always:

### 6.1 VAUD (use this one). targets/qemu/vaud.rs; mac/EmulatorAudioEngine.swift

Ring: PA 0x491B0000, 32768 frames x 4 bytes (128 KiB), 48 kHz, stereo interleaved s16 LE. Frame n is at `(n & 32767) * 4`. Samples already include the phone's volume.

Host header PA 0x491A0000 (guest read-only): +0 u32 magic 0x48554156 ("VAUH"), +4 version 1, +8 u64 host session, +0x10 u64 **read_frame**, +0x18 u64 guest session ack, +0x20 u32 flags, +0x24 u32 volume Q15 (0..32768, information only), +0x28
underruns, +0x2c overruns. Flags: 1 READY, 2 PLAYING, 4 MUTED, 8 SLEEPING, 16 PAUSED.

Guest header PA 0x491A4000: +0 magic 0x44554156 ("VAUD"), +4 version 1, +8 u64 guest session, +0x10 u64 **write_frame**, +0x18 u64 last_nonzero_frame, +0x20 rate, +0x24 channels, +0x28 format 1, +0x2c ring frames, +0x30 flags (1 output on, 2 stream active, 4 headphones, 8
silent), +0x34 volume level 0..15, +0x38 sound id, +0x3c serial, +0x40 nonzero_epoch, +0x44 target lead 1440, +0x48 u64 ticks of the last write.

Guest rules (vaud.rs:300-400): it writes at real time + 1440 frames (30 ms). If READY, not SLEEPING and ack == its session, it also never overruns `read_frame` (room = 32768 - unread). If READY and SLEEPING and the ring is
empty and the samples are all zero, it writes nothing (sets flag 8). Without READY it writes freely over the ring.

Host algorithm:
1. Before boot: zero 0x491A0000..0x491CFFFF, write session, read_frame 0, ack 0, flags READY|SLEEPING, volume; magic last.
2. Every 20 ms, or faster while playing: guest magic valid? If guest session != acked: read_frame = (write_frame > 32768 ? write_frame - lead : 0), store read_frame, then the ack.
3. unread = write - read. If unread > 32768: read = write - 1440 (overrun). If last_nonzero_frame <= read: read = write (all zeros), SLEEPING.
4. With at least 512 unread frames (or 8 ms after the first sound): clear SLEEPING, set PLAYING, feed an AudioWorklet from a Float32 ring; advance read_frame as frames are taken. After 250 ms of zeros go back to SLEEPING.
5. While SLEEPING is set, re-read write_frame once after setting it (the guest may have written in between).
6. Muted, or no user gesture yet for the AudioContext: either keep advancing read_frame at 48 kHz, or set flags = 0 so that the guest does not block on a full ring. **Never leave READY without SLEEPING while not reading.**

### 6.2 AUD1 (legacy, simpler), PA 0x49204000. targets/qemu/audio.rs:1-15

Words: 0 host: volume keys (bit 0 up, bit 1 down); 1 host: headphones plugged (bit 0); 2 magic 0x31445541; 3 output on (bit 0), headphones (bit 1); 4 volume 0..15; 5 **frames written in total**; 6 rate 48000; 7 ring frames 8192; 8 serial; 9 sound id;
10 peak; 11 frames since start; 12 guest: capture on; 13 **host: microphone samples in total**; 14 4096; 15, 16 microphone state and level.
Playback ring 0x49205000..0x4920cfff (8192 stereo frames, index = total % 8192). No flow control: read behind word 5.

### 6.3 Microphone

Only through AUD1: while word 12 bit 0 is set, write **16 kHz mono s16 LE** into 0x4920d000..0x4920efff (4096 samples, index = total % 4096), then word 13 = new total. The Mac app does not feed it (no code for 0x4920d000 found).
Run against the phone with Recorder, except where a source is named:

- Word 12 is 1 only while an app has `/dev/violet/mic` open in front: Recorder sets it with Record and Resume and clears it with Pause and Done. Home and the power key clear it too, and Recorder keeps what it had. An app of the image is not asked for a permission on the phone.
- The guest starts to read at the value that word 13 has when word 12 rises (audio.rs `mic_start`). Never set word 13 back; it may stay 0 until the first sample.
- It drops the first 2400 samples (150 ms) after each start, as the settling of a real codec.
- It has no pace of its own: it looks every millisecond and takes all there is, so the host's clock is the clock of the recording. It does not say how far it has read. When more than 4096 samples wait it skips to the newest 2048 (audio.rs `mic_read`): write at most 2048 at once, and leave it time to read.
- Word 15: bits 0..7 the mode (0 off, 1 an app listens, 2 Audio's own 4 s recording), bit 8 a recording of Audio's own exists, bits 16.. its length in 1/100 s. Word 16: loudest sample of the last 100 ms, 0..100 for -60..0 dBFS. Audio takes the DC offset out of the samples (services/audio/mic.rs, process.rs; mode 1 and the level seen).
- Without samples Recorder stands at 0:00.0, its keys work, and Done says "Nothing was saved". So a host without a microphone writes nothing: silence would become a recording of silence.

Camera: painted by the guest itself (colour bars, targets/qemu/camera.rs); no host part. Bluetooth HCI pages 0x49270000/0x49271000: leave zero ("no controller").

## 7. Logs

| Source | Where | Contents |
|---|---|---|
| Serial | UART0 transmit (0x09000000) | Only the loader: `VioletOS loader: verified boot, system version N` or `VioletOS loader: boot refused, reason N`. The kernel and the supervisor print nothing in this build (INFERRED from the sources: no other writer) |
| OLOG | PA 0x49220000 | the Open Runtime's log |
| VSHM log ring | PA 0x49130000 + log_head | the same bytes, 32 KiB; **prefer it** |

Refusal reasons: 1 no manifest, 2 other target, 3 unknown key, 4 bad signature, 5 version/floor, 6 apps not bound (release loader), 7 kernel, 8 root task, 9 apps image do not match.

OLOG (mod.rs:157-185): word 0 0x474F4C4F, word 1 u32 total bytes written, data ring of **4088** bytes from byte 8: byte k of the stream is at 8 + k % 4088. Guest writes data, then word 1. The host only reads: keep your own `seen`; if total - seen > 4088, bytes are lost, start at total - 4088; if
total < seen, the runtime restarted. Note that the index is `(head + i) % 4088` on a u32 that can wrap after 4 GiB.
VSHM log ring: `log_head` (u64 at 0x49128028) total bytes, byte k at 0x49130000 + k % 32768.

Lines worth matching (all prefixed `[open] `): `entropy: seeded from timer jitter`, `/data: volume made`, `/data: volume closed (WHY)`, `/data: N saved files, status 0`, `apps: up to N at once`, `in front: true`, **`started /apps/home as pid `** (= Home is up; what the Mac
waits for: Emulator.swift:2694), `could not start Home: `, `PANIC`. Boot is good for the Mac when this line was seen, frames > 5 and 4 s have passed (Emulator.swift:2720-2740). The telemetry bit 8 says the same.
If the host never reads: nothing happens; rings overwrite.

## 8. RAM before launch, provisioning, power, snapshots

### 8.1 Everything the host writes before the CPU starts

Start from 1 GiB of **zeros**. Then (R = required for Home, O = optional):

| PA | Value | |
|---|---|---|
| 0x48000000 | qemu64.bin, cpu0 PC = 0x48000000, EL1, MMU off | R |
| 0x4a000000 | initfs.cpio | R |
| 0x49003000 | root key blob, 64 B | R with a disk |
| 0x4900003c | 0x44424C31 "DBL1" (see the warning in 5.4) | R for VSHM touch |
| 0x49120000.. | VSHM host headers (5.2) | R for VSHM touch |
| 0x49005000 | 0 = no frame doorbell; 0x314C4542 "BEL1" only if a second PL011 exists | O |
| 0x49002000 | battery percent, e.g. 85. 0 shows an empty battery, nothing more (no low-battery power-off found) | O |
| 0x49000000, 0x49000010 | 0 watchdog off, 0 touch-fault scenario "normal" | leave 0 |
| 0x49001000 | 1 = Wi-Fi radio exists and is on. 0x49001004 is the guest's flight-mode word | O |
| 0x49001100 + i*20 | network i < 8: u32 CRC-32(name) (2 if 0; never 1), name[16] zero-padded | O |
| 0x49001200 + i*36 | u32 flags (1 WPA2, 2 handshake times out), PMK[32] = PBKDF2-HMAC-SHA1(password, name, 4096) | O |
| 0x49001400 | u32 0x47505331, f64 latitude, f64 longitude: a fixed GPS position | O |
| 0x49230000.. | relay control page (1.1), only if the relay runs | O |
| 0x491A0000 | VAUD host header (6.1) | O |
| 0x49100f00 | RSM1 with the current time (8.2); accepted at the runtime's first poll | O, recommended |

The Mac's `prepareGuestRAMBeforeLaunch` (EmulatorShmRing.swift:210-272) writes DBL1; zeroes 4 KiB each at VSHM +0, +0x1000, +0x2000, +0x4000, +0x8000, the event ring 0x09000..0x0cfff, and +0x10000..0x1ffff; writes version, session, heads; magics last. EmulatorAudioEngine does the
same for VAUD. The Mac joins Wi-Fi by pushing `data/networks` = hex(SSID) + " open\n" for "VIOLET LAB" after the first boot (BundledEmulator.swift:1086-1190); default networks: VIOLET LAB and GUEST WIFI (open), VIOLET HOME (password "violet-home").
Sockets do not depend on the joined Wi-Fi: with relay `online` = 3 the network is up (net.rs:329-335).

**Restart without a new RAM**: QEMU's `system_reset` re-applies all of the above from its loader list. In JS: rewrite every row, new VSHM session, zero words 0 and 2 of 0x59000000, zero VAUD, zero the relay slots, reset virtio devices, restart the CPUs. Simplest and safest: zero all RAM and start over; the disk keeps the state.

### 8.2 RSM1, PA 0x49100f00, 64 bytes: wall clock and entropy

| Byte | Writer | Field |
|---|---|---|
| 0 | host | u32 0x314D5352 |
| 4 | host | u32 generation, non-zero, different from the last one: max(old generation, ack) + 1 |
| 8 | host | u64 Unix time in ns |
| 16 | host | 32 random bytes |
| 48 | host | u32 CRC-32 (IEEE, reflected 0xEDB88320, init and final ~0) of bytes 0..47 (magic and generation included) |
| 52 | guest | u32 last applied generation |
| 56 | | zero |

Write bytes 8..51 first, then magic, then generation. The guest reseeds its generator, sets CLOCK_REALTIME and publishes it to running apps (mod.rs:2300-2333), then writes the ack. Works at any time: before boot (INFERRED; resume_gen starts at 0), and again whenever the tab was
suspended and the guest clock fell behind. If never written: the clock starts at the image's build time.
`Date.now()` in ns: `BigInt(Date.now()) * 1000000n`.

### 8.3 Power page 0x49002000 (targets/qemu/power.rs:1-34)

Word 1 (0x49002004), guest: 0 awake, 1 suspend (only without the in-guest timekeeper: host pauses until the power key), **2 power off** (stop the machine), **3 reboot** (host zeroes it and resets). Word 2 temperature in milli-degrees (0 none), word 3 CPU load + 1 (0 none). Word 12 guest: 1 while asleep (the
machine keeps running). Word 13 host: wake lines (bit 0 power key, 1 touch, 3 network), taken by the guest. Word 17 host: 1 while the power key is held. Word 18 host: count of presses. VSHM `KEY 4` / `POWER` does the same more simply.
Poll word 1 at a few Hz: if nobody answers 3, "restart" in the phone hangs on a black screen.

### 8.4 Snapshots: OPTIONAL, but the cheap way to a fast start

The Mac saves QEMU device state with RAM left out, clones the RAM file, and keys the pair by a hash of QEMU, qemu64.bin, initfs, manifest, floor, CPU, cores, memory, networks and root key; it also stores the SHA-256 of both disks and refuses a snapshot when a disk changed (EmulatorSnapshot.swift:315-400).
It captures once, after a healthy boot, with the CPU stopped.

For TinyARM:
- State: all RAM pages that are not zero (skip 0x48000000.. and 0x4a000000.. if they can be reloaded; the frame buffers too, but then force a full redraw), CPU registers of the 4 cores with system registers, GIC, generic timer **offset**, PL011 (both), virtio device state, and the main disk's blocks at the same instant. A RAM
  snapshot with a disk that moved on corrupts /data: the guest has it all in memory.
- Counter: continue CNTVCT from the saved value; never jump it by the time spent stored.
- Restore order (Emulator.swift:1640-1690): load the state; relay slots in CONNECTING or OPEN -> PEER_CLOSED; new VSHM session (Mac keeps the old one and re-reads the heads); VAUD ack 0 or read_frame = write_frame; **write RSM1 before the CPUs run**; start.
- One snapshot shared by many visitors shares its root key, passcode state and secrets: ship only one taken before any personal use. RSM1's fresh entropy separates later random numbers, not those already drawn.

## 9. Required or optional, and what silence does

| Service | For Home | If the host never answers |
|---|---|---|
| qemu64.bin, initfs | REQUIRED | no boot / no Home |
| Main disk | OPTIONAL (leave it out completely) | absent: RAM-only phone. Present but slow (> 500 ms) or without root key: **locked for good** |
| Root key | REQUIRED when a disk is present | "STORAGE UNREADABLE - RESTART" |
| Timer with real jitter | REQUIRED | "no entropy to start an app"; Home does not start |
| Packages disk, catalog windows, floor | OPTIONAL; must be absent/zero | factory catalog |
| Net relay | OPTIONAL | no magic: apps get ENETUNREACH at once. Magic but no acks: connects hang |
| virtio-net (slot 8), virtio-rng (slot 16) | OPTIONAL | used only by the Radio's gateway test; a failed probe answers 0 |
| Install mailbox, hot-swap, VSHM commands | OPTIONAL | nothing |
| VSHM touch or serial touch | needed to use the phone, not to boot | no input |
| VAUD / AUD1 | OPTIONAL | sound is generated and lost. READY but never read: the app's audio stalls after 683 ms |
| Microphone | OPTIONAL | recorder stands at 0:00.0 and saves nothing |
| OLOG / log ring / serial | OPTIONAL | overwritten |
| RSM1 | OPTIONAL | clock = image build time; TLS certificates may read as not yet valid |
| Power words | OPTIONAL | battery 0 %; "restart" and "power off" do not finish |
| Agent relay, provisioning | OPTIONAL | Agent not paired |
| Snapshots | OPTIONAL | cold boot every time |

Smallest set that should reach Home: qemu64.bin + initfs + zeroed RAM + DBL1 + VSHM headers + a timer with jitter; slots 0, 8, 16, 24 answering DeviceID 0.

## 10. 0b23070 against upstream (this topic)

Same bytes: net_relay.py, test_net_layout.py, emulator_push.py, root_key.py, boot_manifest.py, supervisor.c, shm.rs, shm_ring.rs, appstore.rs, bundle.rs, hotswap.rs, resume.rs, audio.rs, vaud.rs, camera.rs and the Swift files EmulatorNetRelay, EmulatorAudioEngine, EmulatorShmRing, EmulatorCPIO, EmulatorOSStore, EmulatorSnapshot,
BundledEmulator, LocalRelayServer. Different: tools/build_initfs.py (upstream adds wireguard and an optional cell meter for the play board), runtime/open/{device,lifecycle,manifest,mod,net,netlink,overlay,syscall,sysui,timesync,trusted_ui,vfs,wifi}.rs (upstream adds a VPN mailbox, `usb-serial` capability; 0b23070 adds keep_agent).
None of these changes a layout in this document.

## 11. Open questions and risks

1. The task's command line says `0x44424331` at 0x4900003c; sources and the prebuilt binary say `0x44424C31`. Use the latter.
2. Timer jitter (4.4) is the likeliest reason for a boot that draws the lock screen or no Home in a new emulator. Look for the `entropy:` line first.
3. The 96 MiB start-up hash (section 3) may cost many seconds in a JIT; measure it, then consider the VGZ1 stored form with a trimmed image (untested).
4. RSM1 before boot, the last-entry-wins offline app install, and Home without any disk are read from the sources, not run.
5. The guest maps most shared pages as cacheable normal memory and relies on DMB: in Wasm threads the JIT must turn guest barriers and acquire/release accesses into real atomics/fences, or ring counters can be seen before the data.
6. The Mac writes built-in manifests to `apps/.manifests/NAME`, which the runtime does not read; use the single file.
