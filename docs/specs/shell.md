# A shell on the phone for a browser terminal, without rebuilding qemu64.bin

Paths without a prefix are in VioletOS at commit 0b23070 (branch `codex/dead-west-121`), the tree that matches the prebuilt image.
"INFERRED" = not confirmed by reading the code that decides it, or not run. **Sections 8.2 to 8.4 run on the phone**: `make test-shell`
tries them there. The rest was read in source or measured in the image file, not run. All integers in shared memory and in the
protocol are little-endian. PA = guest physical address; RAM offset = PA - 0x40000000. NET2 and VSHM details that are not about the
shell are in `host-services.md` and `phone-controller.md`.

**As built**, where it differs from the text below:

- The app is a folder: the shell is `/apps/vsh/main`, and `/apps/vsh` also holds the programs of `phone/tools`, which so have its
  permissions. `/bin/sh` and `/bin/bash` are scripts that start the shell as a program.
- busybox (section 5) is not used. toybox is, one `#!/apps/vsh/toybox` file for each command: it takes the command's name from the
  path of the script.
- The VioletOS pinned here, which contains the branch `unix-tools` of the fork, changes tables 3.1 and 3.2. It adds statx, preadv, pwritev, getsid,
  process groups, sessions, orphans, renaming of folders, `/proc/self/exe` as a program, and `/proc/PID` for a process's own tree; a
  signal ends the call that a 64-bit thread waits in; an app that was only started in advance makes room for any new process; a read of
  no bytes from a pipe or a socket does not wait ([tools.md](../tools.md)). It also has `select`, stops (SIGSTOP and SIGTSTP until SIGCONT, `wait4` with
  WUNTRACED), and in `/proc` what `htop`, `top` and `ps` read.
- With an image that has pseudo-terminals (`/dev/ptmx`, `/dev/pts/N`, Linux's ioctls for them), a program that is started in a pane gets a
  real terminal: section 8.4. Without them, as in the image that this text was written for, it gets pipes.
- `PATH` is `/apps/vsh:/bin`, so `bash` is GNU bash, a program of `phone/tools`. `/bin/bash`, `/bin/sh` and the panes are this shell.
- `/apps/vsh/xdg-open` is a script of this shell, `open "$@"`, for programs that have a web page to show. It asks the page as a pane does
  (section 8.3).

## 0. The design in one page

1. One static AArch64 Rust program, **`/apps/vsh`**, added to `initfs.cpio` together with an `@vsh` manifest entry. It is then
   an *image* app: `net`, `audio-out` and `system` are granted with **no consent prompt** (section 2). `qemu64.bin` is untouched.
2. The host starts it with VSHM `LAUNCH_APP "vsh"` followed by `HOME` in the same command batch, once Home runs (section 8.6).
3. It **dials out**: TCP connect to the name `shell.violet`, port 7681. The browser's NET2 relay answers that name in the page;
   no real socket, no listener on the phone (section 8.2).
4. One connection carries all panes in 8-byte-header frames (section 8.3).
5. This image has **no tty of any kind**. `vsh` itself is the terminal's line editor, line discipline and shell: prompt editing,
   echo, `^C`, `^D`, NL to CR LF, window size. Common commands are built in; external programs run with pipes on 0/1/2, or on a
   pseudo-terminal where the image has them (section 8.4).
6. It stays alive behind Home by holding `/dev/violet/audio` open and writing nothing to it (section 6.2).

Not possible without an OS rebuild: section 9.

## 1. Is a patched initfs accepted? Yes

- `qemu64.bin` holds a verified-boot manifest at file offset 0x80c4a8: magic 0x314d4256 ("VBM1"), key_id 2, version 1, target
  0x554d4551 ("QEMU"), kernel_len 0x25e000, root_len 0x180000, **apps_len 0, flags 0, apps hash all zero**. Flag bit 0 is
  APPS_BOUND; without it only the kernel (file 0x1000..0x25f000) and the root task (0x401000..0x581000) are checked
  (boot/loader/verified.rs:1-31, 104-136). `require_apps` is set only in RELEASE builds (boot/loader/verified_entry.rs:53).
- `initfs.cpio` (57,614,992 = 0x36f2290 bytes, SHA-256 `5bdff2dc...`) is loaded at PA 0x4a000000. The window is
  0x06000000 bytes (96 MiB: runtime/open/sys.rs:218-219, system/supervisor/supervisor.c:1903-1909).
  **Keep the patched file <= 0x06000000 bytes** (43,048,304 bytes are free).

### 1.1 Archive format

cpio "newc". Header = 110 ASCII bytes: `070701` + 13 fields of 8 lower-case hex digits:

| # | field | value to write |
|---|---|---|
| 0 | ino | 0 |
| 1 | mode | 0o100755 (`000081ed`) programs, 0o100644 (`000081a4`) other files |
| 2,3 | uid, gid | 0 |
| 4 | nlink | 1 |
| 5 | mtime | 0 |
| 6 | filesize | bytes of data |
| 7..10 | dev/rdev | 0 |
| 11 | namesize | bytes of the name **including** its NUL |
| 12 | check | 0 |

Then the name with NUL, zero padding to a multiple of 4 from the start of the header, data, zero padding to 4
(tools/build_initfs.py:773 `entry`). Names have no leading slash (`apps/vsh`). No directory entries are needed: parents are
created (runtime/open/fs.rs:154-195 `add_archive`, `add_dir`).

The parser reads only mode, mtime, filesize and namesize; it stops at `TRAILER!!!` or at the first header that is not `070701`.
**A later entry with the same path replaces the earlier one** (`self.image.insert`, fs.rs:~190), and only the Open Runtime
parses this archive in the guest (no other guest source has the magic). So patching = cut at the trailer and append:

- TRAILER header of the prebuilt file is at offset **0x36f2214** (find it by walking, do not hard-code it).
- Append: new `apps/.manifests`, `apps/vsh`, (optionally `apps/.home`, `bin/busybox`), then a TRAILER entry
  (mode 0, namesize 11, filesize 0).

### 1.2 Patcher (JavaScript, run at pack time or in the page)

```js
const enc = new TextEncoder(), dec = new TextDecoder();
function* cpio(u8) {                                   // yields {name, head, start, end}
  for (let at = 0; at + 110 <= u8.length && dec.decode(u8.subarray(at, at + 6)) === '070701';) {
    const f = i => parseInt(dec.decode(u8.subarray(at + 6 + i*8, at + 14 + i*8)), 16);
    const size = f(6), nlen = f(11), name = dec.decode(u8.subarray(at + 110, at + 110 + nlen - 1));
    const start = (at + 110 + nlen + 3) & ~3, end = start + size;
    yield { name, head: at, start, end };
    if (name === 'TRAILER!!!') return;
    at = (end + 3) & ~3;
  }
}
function entry(name, data, mode) {
  const n = enc.encode(name + '\0');
  const h = [0, mode, 0, 0, 1, 0, data.length, 0, 0, 0, 0, n.length, 0].map(x => x.toString(16).padStart(8, '0')).join('');
  const start = (110 + n.length + 3) & ~3, out = new Uint8Array((start + data.length + 3) & ~3);
  out.set(enc.encode('070701' + h)); out.set(n, 110); out.set(data, start);
  return out;
}
export function addShell(initfs, vsh, extra = []) {    // extra: [{name, data, mode}]
  let manifests, trailer;
  for (const e of cpio(initfs)) {
    if (e.name === 'apps/.manifests') manifests = dec.decode(initfs.subarray(e.start, e.end));
    if (e.name === 'TRAILER!!!') trailer = e.head;
  }
  if (manifests === undefined || trailer === undefined) throw new Error('not a VioletOS initfs');
  if (!manifests.endsWith('\n')) manifests += '\n';
  if (!/^@vsh$/m.test(manifests)) manifests += '@vsh\ncaps: net audio-out system\n';
  const parts = [initfs.subarray(0, trailer), entry('apps/.manifests', enc.encode(manifests), 0o100644),
    entry('apps/vsh', vsh, 0o100755), ...extra.map(e => entry(e.name, e.data, e.mode)), entry('TRAILER!!!', new Uint8Array(0), 0)];
  const out = new Uint8Array(parts.reduce((n, p) => n + p.length, 0));
  if (out.length > 0x06000000) throw new Error('initfs over its 96 MiB window');
  let at = 0; for (const p of parts) { out.set(p, at); at += p.length; }
  return out;
}
```

Checked in memory against the real file with a 12,345-byte dummy program: 628 entries became 630, 57,614,992 bytes became
57,629,332, the last `apps/.manifests` is the patched one, and the added file reads back whole.

The guest is never told the archive's size: the host only places the file at PA 0x4a000000 (tools/run.py:179) and the parser runs to
the trailer. When a page rebuilds RAM for a reboot, clear the old tail or write the whole new file.

## 2. Manifest, permission and identity

- Manifests of image apps come from `/apps/.manifests` **as the archive has it** (`image_contents`, runtime/open/manifest.rs:42), never
  from a file written later. Format: `@NAME` line, then that app's lines. At most 2048 bytes per app.
- Lines: `caps:` (net audio-out mic bluetooth camera hci wifi-admin system install-apps biometrics location llm), `data:` (names under
  /data shared with others), `tmp:` (reserved `.NAME` files in /tmp), `serve:` (`apps`, `lan`), `why:` (<= 96 characters)
  (tools/build_initfs.py:700-748).
- Profile rule (manifest.rs:87-109). A process gets NAME's manifest only if its path is `/apps/NAME` or below `/apps/NAME/`, where NAME is
  its owner:

| Program | Origin | What it may do |
|---|---|---|
| `/apps/NAME` unchanged from the boot archive | Image | every declared cap, **no prompt** (location still asks) |
| installed at run time with a VMF1 manifest | Installed | `net`, `mic`, `camera`, `bluetooth`, `llm`, `install-apps`, `jit`, `location`: a prompt on the trusted UI, only while the app is on screen; answer kept in /data/.grants. `system`, `wifi-admin`, `hci`, `biometrics`: refused. `audio-out`: allowed |
| anything else: no manifest, `/bin/X`, `/tmp/X`, another app's program, an image app overwritten at run time | Other | own /data, screen, touch, unprivileged `/dev/violet/sys`. **No `net`** |

  (system/sentinel/decide.rs:167-186; common.rs:61-150.)
- `socket()` without `net` = EACCES, or it blocks on the consent prompt for an Installed app (runtime/open/syscall.rs:1296-1299).
  `socketpair(AF_UNIX)` needs no cap.
- **Consequence for the shell:** a child started from `/bin` or `/tmp` has no `net` of its own (it can use descriptors it inherits). A helper
  that needs `net` must live below `/apps/vsh/`. That means the folder form: `apps/vsh/main` (what `/apps/vsh` runs: mod.rs:940-956), plus
  `apps/vsh/busybox`, etc. The folder form keeps App::path = `/apps/vsh`, so launch-or-refocus still works (fs.rs:548). Both forms pass the
  profile rule. Use the single file first.

### 2.1 Files, if the app is built inside a VioletOS tree (apps/open/vsh/)

`manifest.txt`
```
caps: net audio-out system
```
`app.txt` (title, one line)
```
Shell
```
`Cargo.toml`
```toml
[package]
name = "vsh"
version = "0.1.0"
edition = "2021"

[dependencies]
libc = "0.2"

[profile.release]
panic = "abort"
opt-level = "s"
strip = "symbols"
```
There is no icon file: Home draws marks itself. What each cap is for:
- `net`: the connection to the host.
- `audio-out`: opening `/dev/violet/audio`, which keeps the process running behind Home (section 6.2). No sound is made.
- `system`: lets a spawn close a background app when all app slots are taken; without it `execve` answers EAGAIN (section 3.2). Also makes
  `memory` in /dev/violet/sys report every app.

`apps/.home` (lines `name<TAB>Title`): **leave it alone.** Home shows only image apps on its own list
(apps/open/home/src/edit.rs:485-560), and `vsh` should not be on the Home screen. If a title is wanted add `vsh<TAB>Shell`, but never without
the `@vsh` manifest: an app in `.home` that is not in `.manifests` counts as user-installed and gets a tile.

### 2.2 Install at run time instead (fallback, not recommended)

VSHM `INSTALL_BEGIN/CHUNK/COMMIT` (ops 9, 10, 11) with flag 4 (RAW_ELF), or the USB window (`tools/emulator_push.py`). The program carries its
manifest at the end: `program | manifest text | u16 LE length of the text | "VMF1"` (common.rs:209-221; tools/build_initfs.py:763 `envelope`).
Names are at most 12 characters. It needs the data disk to survive a reboot, `net` raises a prompt that a person must accept with the app on
screen, and `system` is refused. VBDL1 bundles (`tools/vbundle.py --dir D --entry bin/x --manifest manifest.txt -o x.vbdl`) are the
multi-file form of the same thing, Installed origin too.

## 3. What an AArch64 process can call

Path of a call: runtime/arch/enter64.rs:222 `translate` (AArch64 number to the AArch32 number) by the table runtime/arch/linux.rs, then
runtime/open/syscall.rs:450-1305. **A number not in linux.rs answers ENOSYS (-38).**

### 3.1 Table

| Area | Works | ENOSYS or refused |
|---|---|---|
| Processes | clone as fork (eager copy of all pages), clone(CLONE_VM\|CLONE_VFORK) = posix_spawn, threads, execve, execveat, wait4, waitid (WEXITED only), exit, getpid/getppid | clone3 (callers fall back) |
| Signals | rt_sigaction, sigprocmask, sigaltstack, sigsuspend, sigtimedwait, kill, tkill, tgkill, setitimer, timer_* | signalfd; kill to anything but itself and its descendants = EPERM |
| Groups, ids | setpgid = 0 and does nothing; getpgid and setsid return the own pid; uid/gid = 0 | getsid, setuid, setgid, setgroups, getgroups (not in the table); **no process groups or job control** |
| Pipes | pipe2, dup, dup3, fcntl (F_DUPFD, F_GETFL/F_SETFL O_NONBLOCK, FD_CLOEXEC; locks accepted), FIONREAD, FIONBIO | sendfile, splice, tee |
| Waiting | **ppoll**, epoll_*, eventfd2, futex, nanosleep, clock_nanosleep | **pselect6, so `select()` fails always**; timerfd_*, inotify_* |
| Files | openat, read/write/readv/writev/pread64/pwrite64, lseek, getdents64, newfstatat, fstat, faccessat(2), statfs, getcwd, chdir, fchdir, mkdirat, unlinkat, renameat(2), readlinkat, truncate, ftruncate, fallocate, utimensat, fsync; fchmod and fchown = 0 and do nothing | symlinkat, linkat, mknodat, statx (libc falls back), preadv/pwritev, sync_file_range, mount, chroot |
| Sockets | socket, bind, listen, accept(4), connect, send/recv, sendmsg/recvmsg, shutdown, getsockopt/setsockopt, getsockname, getpeername, socketpair | sendmmsg, recvmmsg; AF_UNIX paths; raw sockets |
| Memory | mmap, munmap, mprotect, mremap, brk, madvise, memfd_create | PROT_EXEC mappings (W^X; `dlopen` of files is out) |
| Other | uname = "Linux violet 6.1.0-violetos ... aarch64", sysinfo, getrandom, prlimit64 (NOFILE 1024/4096), clock_gettime (also vDSO), sched_*, prctl = 0 | clock_settime, settimeofday, times, reboot, syslog |

Exact ENOSYS lines: syscall.rs:506 (clone3), 521, 695, 994 (statx), 1224 (pselect6), 1251 (timerfd, signalfd, inotify), 1301 (sendmmsg), 1305
(everything else, with a log line `NAME: unsupported system call N`).

**ioctl** (syscall.rs:1906-1972): FIONBIO 0x5421, FIONREAD 0x541b, and the screen and audio ioctls. **All others are ENOTTY**, so TCGETS,
TCSETS*, TIOCGWINSZ, TIOCSWINSZ, TIOCSCTTY, TIOCSPGRP and TIOCGPGRP all fail; `isatty()` is false on every descriptor, `/dev/tty` included.
There is no `/dev/ptmx`, no `/dev/pts`. An image with pseudo-terminals has all of these.

### 3.2 Processes, slots and limits

- One process = one **app slot**. At most 12 for the whole phone (`MAX_APPS`, system/procmgr/proto.rs:21), fewer if the pool is small; the
  live value is VSHM telemetry `app_limit` (PA 0x49128090). Home takes one, the agent one if paired, and `warm_tick` (mod.rs:755-800)
  starts Home's apps in the background **until only one slot is free**.
- `fork` never closes anything: EAGAIN if no slot is free. `posix_spawn`/vfork takes no slot until `execve`; there, when all are taken, the
  runtime closes background apps **only if the caller holds `system`** (or is the app in front), else EAGAIN (syscall.rs:4268-4293).
  So: use `posix_spawn` (Rust `Command` without `pre_exec`), and declare `system`.
- Rust `Command::current_dir` may choose fork+exec instead of posix_spawn (INFERRED, depends on the std version). Avoid it: hold a
  mutex, `chdir(session.cwd)`, spawn, `chdir("/")`; elsewhere use absolute paths only.
- A vfork child that would block on a descriptor gets EAGAIN: no blocking work between vfork and exec.
- 64 children per process, running or not yet waited for. About 250 threads per process (CNode of 2^8 slots, mod.rs:1223-1226).
- `kill(-1)`/`kill(0)`/`kill(-ownpid)` = the caller and all its descendants; `kill(-otherpid)` = ESRCH. Send `^C` to each child pid by itself
  (syscall.rs:2826-2876). SIGTSTP, SIGTTIN, SIGTTOU do nothing (signal.rs:141-157): `^Z` cannot work.
- A child of a live app has its parent's life state: it runs as long as `vsh` runs, and is not frozen separately (lifecycle `inherit`, mod.rs:3089-3097).
- Pipes hold 64 KiB (one page each once an app's pipes hold 512 KiB). A write with no reader is EPIPE without SIGPIPE.
- A blocked read on a **pipe** costs nothing; a blocked read, poll or epoll on a **socket** makes the runtime's loop run every 2 ms
  for as long as it waits (mod.rs:2943-2976, 3044-3055). See section 8.5.

### 3.3 Which files can be executed

`execve` reads through the file system view (syscall.rs:4148-4330):
- `/apps/*`, `/bin/*`, `/lib/*`, and files a program wrote in `/tmp` (they run with the minimal profile). **Not `/data`**: EACCES
  (services/files/README.md:51).
- `#!` scripts with one optional argument; the interpreter is checked like any path.
- ELF64 little-endian AArch64, ET_EXEC or ET_DYN, at most 16 load segments, no segment both writable and executable, no code page shared
  with data (runtime/open/elf.rs:166-226, `region`). The gate for image builds, tools/elf_check.py, asks for a 64 KiB separation, static PIE and
  sealed RELRO; the guest itself does not refuse a fixed-address program.
- Interpreter: only `/lib/ld-musl-aarch64.so.1`, and **this image does not contain it**, so every dynamically linked program fails with ENOENT.
  Adding `lib/ld-musl-aarch64.so.1` (and the libraries) to the archive is allowed by the same patch.
- In the image today: `/bin/python3` (static PIE CPython 3.12, 11,389,952 bytes; has subprocess, select, _socket, fcntl; no termios, readline, ssl),
  and the apps. **There is no shell and no /bin/ls.**

Note for Python: `select.select()` fails (pselect6); `subprocess.communicate()` uses poll and works; a TTY REPL is
`/bin/python3 -i -u` on pipes, needing `PYTHONHOME=/` from the start environment.

### 3.4 Start environment

mod.rs:1043-1062, 1112: cwd = the folder of the path (`/apps`), argv = [path], and
`HOME=/data PATH=/bin TMPDIR=/tmp LANG=C.UTF-8 TERM=dumb PYTHONHOME=/ PYTHONDONTWRITEBYTECODE=1 PYTHONUNBUFFERED=1 GODEBUG=asyncpreemptoff=1 VIOLET=1`.
Launch passes no arguments.

**stdin/stdout/stderr** are a log device: reads give end of file at once (device.rs:3121), writes go to the phone's log. `/dev/tty`,
`/dev/console`, `/dev/stdout`, `/dev/stderr` are the same device. The host sees the log at:
- PA 0x49220000 "OLOG": u32 magic 0x474f4c4f, u32 total bytes ever written, then a 4088-byte ring at +8, index = total % 4088 (mod.rs:156-186);
- PA 0x49130000: 32 KiB ring, position = u64 at PA 0x49128028, modulo 32768 (shm.rs:96-105).
Use stderr of `vsh` for diagnostics only; panics land there.

### 3.5 File system an app sees

(decide.rs:245-285, fs.rs:130-150)

| Path | Access |
|---|---|
| `/`, `/apps`, `/bin`, `/lib`, `/etc` | read; writes EROFS |
| `/tmp` | read and write, shared by all apps except names starting with a dot; lost at reboot |
| `/data` | the listing shows, and opens reach, only `/data/vsh` (file or folder) and `/data/vsh.*`; other apps' files are ENOENT. Kept on the data disk |
| `/dev/null, urandom, random, tty, stdout, stderr, console, violet/*` | as devices |
| `/proc/self/{fd,task,status,cgroup,exe}`, `/proc/OWNPID/`, `/proc/sys/vm/overcommit_memory` | read. No list of other processes |

Files are at most 16 MiB. There are no links. Modes are stored for show; chmod/chown succeed and do nothing. (An image of this repository's
VioletOS keeps modes, times and a umask, and has `/dev/fd`, `/dev/stdin` and `/dev/pts`: `runtime/open/README.md` there.) Put history in
`/data/vsh/history`; create `/data/vsh` first. With a passcode, `/data` is an empty folder until the first unlock: reads answer ENOENT, writes
succeed, and the unlock puts the files of the disk in place of what was written (seen on the phone). Home, and so the shell, starts only after
that unlock, unless the host sends HOME before it.

### 3.6 `/dev/violet/sys`

Open read-write, write one line ending in `\n`, read the answer (device.rs:3326; rules runtime/open/sysui.rs:400-480, decide.rs:207-218). Useful to a
background shell: `status`, `running`, `installed`, `get KEY`, `memory`, `frames`, `time`, `power`, `wakelock 0|1`, `wakelocks`, `device`, `wifi`,
`wifi list`, `bluetooth`, `shield`, `log TEXT`, `notify TEXT`, `usb`. Refused from the background whatever the caps, because the rule names the
app in front, Home or the agent: `open`, `launch`, `home`, `apps`, `screenshot`, `gesture`, `brightness`, `power off`. A shell command that must
open an app has to ask the **host**, which sends VSHM LAUNCH_APP (frame type 0x0b below).

## 4. Sockets from an app

(runtime/open/sockets.rs, net.rs, slots.rs; on AArch64 the calls are served by the network bridge process)

- `connect` to a name works: the libc resolver asks 10.0.0.53 from /etc/resolv.conf, the phone answers itself with a stand-in address in
  198.18.0.0/15, and the connect hands the **name** to the host in the NET2 slot (word 1 = 1 CONNECT, word 5 = the stand-in address, word 6 = port,
  name at byte 64). The host must use the name when it is not empty.
- Names refused with EACCES before the host sees them: `sentinel.violet`, `shield-flows.violet`, and for all but the agent
  `agent-pair.violet`, `agent-relay.violet` (sockets.rs:738-744). **`shell.violet` is not refused.**
- `listen`/`accept` work, but reaching the host needs `serve: lan`, a wildcard bind, a port >= 1024 and a relay that serves LISTEN and ACCEPT
  (the Mac app's relay answers 95 and 22). Loopback listeners are visible to the same app only, unless `serve: apps`.
- Blocking connect gives up after 30 s. Errors to expect: 101 (no relay: NET2 magic absent or online word 0), 111 (host refuses), 24 (over its share).
- Share: an app has at most 5 of the 32 slots while 12 apps may run (slots.rs:45-48 `share(32,12)` = 5), counted over its whole process family.
  So **one connection for all panes**.
- Rings: 8 KiB phone to host, 16 KiB host to phone.
- The Shield counts connects by a background app: 30 per minute, burst 30 (shield.rs:845). For an unchanged image app it only records
  (`eligible_in`, shield.rs:385), but keep the reconnect delay at 2 s or more.

## 5. Alpine's static busybox

Measured: `busybox-static-1.37.0-r24.apk` (Alpine v3.22 main aarch64), `bin/busybox.static`, 1,115,944 bytes, SHA-256
`eac0e3eeb1c5b03b70c2d46cb1bdb94477ed2a61d561213722341eda688ce231`:
- ET_EXEC at 0x400000, entry 0x4044c4; R+X 0x400000..0x50aa90, R+W 0x51d2e0..0x522120, no interpreter. `problems()` in the tree's
  tools/elf_check.py finds **nothing wrong**, and `plan64` takes ET_EXEC. **It should load** (INFERRED: not run).
- Its address is fixed, so it has no ASLR. That is accepted by the guest and refused only by the image build's gate, which we do not use.

What works and what breaks:

| | |
|---|---|
| Runs | `busybox APPLET args` for file and text applets; `busybox sh -c '...'`; `busybox ash -i` on pipes: it prints its prompt and reads whole lines, as its editor gives up when TCGETS fails (INFERRED from busybox's source as known) |
| No tty | "can't access tty; job control turned off"; `vi`, `less`, `more`, `top`, `watch`, `stty`, `reset`, `getty`, `login`, `telnetd`, `script` do not work |
| No links | `busybox --install` fails (hard and symbolic links ENOSYS). `#!/bin/busybox ls` does not help either: the script's path becomes an argument. Use shell functions (`ls() { /bin/busybox ls "$@"; }`) in the file named by `ENV`, or let `vsh` map unknown names to `/bin/busybox NAME` |
| select() | applets that use it fail (pselect6 ENOSYS), e.g. parts of `nc`, `telnet` |
| /proc | `ps`, `top`, `pidof`, `killall`, `free`, `uptime`, `mount`, `df` with no argument: nothing or an error |
| Slots | every pipeline stage and every `$(...)` is a **fork** in ash: one of 12 slots each, EAGAIN when full, and `system` does not help fork |
| net | none, unless it is `/apps/vsh/busybox` in the folder form |
| Administration | mount, mknod, chroot, setuid, reboot, syslog: ENOSYS |

License: GPL-2.0; shipping it means offering its source. Recommendation: optional extra at `bin/busybox`, for its applets, not as the shell.

## 6. Life in the background

### 6.1 States (runtime/open/lifecycle.rs; mod.rs:3062-3097)

Foreground; Visible (5 s after leaving the front, or for as long as there is a *reason*); Cached (10 s more); **Frozen** (threads suspended; data
arriving on a socket does not wake it). Reasons that keep an app Visible (`own_facts`, mod.rs:3062-3078): an open `/dev/violet/audio`, `/dev/violet/mic`,
Bluetooth; TCP bytes sent in the last 5 s; a TCP connect in progress; a loopback or network client waiting. **Receiving is not a reason.**

A wake lock (`wakelock 1` in /dev/violet/sys, no cap; lapses 10 minutes after it was last taken with the screen on) only keeps it Cached and running:
frozen below 64 MiB of free pool, closed below 16 MiB (powerctl.rs:20-35).

### 6.2 What to do

`open("/dev/violet/audio", O_WRONLY|O_CLOEXEC)` once at start and keep the descriptor. The open only checks that the Audio service has set up its PCM page (word 0 = 0x314d4350 "PCM1", device.rs:1232), makes no
request to it, and starts no stream until bytes are written (syscall.rs:1520-1526). The process then stays Visible for good and is the **last** app
closed for memory or for a slot (lifecycle.rs `pick_victim`: "Audio goes last within its class"). Errors: ENODEV = no Audio service, EACCES = the cap
is missing. Set FD_CLOEXEC so that children do not hold it.

Second line of defence, and the only one if the open fails: send a PING frame every 2 s. 5 s after the last byte sent the reason is gone; bytes are counted
in 500 ms steps (guard.rs:17, 317-345, 532-541).

### 6.3 It can still die

Closed with exit status 137 when the pool is empty and nothing else is left to close; on a fault; on a runtime fault while serving it (134). Nothing in the
phone restarts it: the **host** must (section 8.6). A restart of Home does not touch it.

### 6.4 Autostart inside the phone

No configuration starts an arbitrary app at boot: the runtime starts Home, the agent if it is paired, and the fixed `WARM` list behind Home
(settings, notes, music, locomo, recorder, store, calculator, compass, maps, health, chess, pixels, missions, myviolet: mod.rs:758).
`locomo` is on that list and **not in this image**, and `app_entries()` accepts names that are not in `.home` (device.rs:1312-1328). So a shell added as
`apps/locomo` with an `@locomo` manifest would be started by the phone itself about 2 s after Home is up and untouched, with no host command (INFERRED: read,
not run). Keep that as plan B if VSHM is not available; the drawbacks: the name, a tile on the
Home screen (`locomo` is on Home's own list, edit.rs:621-642), and that it waits for an idle Home with two free slots.

## 7. Building the program on this Mac

State of this machine: `/opt/homebrew/bin/{cargo,rustc}` 1.99.1 (Homebrew) come first on PATH and have no musl target; rustup's `stable`
(1.99.1) has `rust-lld` but only the targets aarch64-apple-darwin and wasm32-unknown-unknown; there is no `ld.lld` or `llvm-ar` on PATH;
`/opt/zig-0.17.0/zig` exists. So one download is needed: `rustup target add aarch64-unknown-linux-musl --toolchain stable`.
**The commands below were not run.** They are the flags the tree uses for its own apps (tools/build_initfs.py:36-60, 182-215).

`build.sh`
```sh
#!/bin/sh
set -eu
cd "$(dirname "$0")"
T=aarch64-unknown-linux-musl
TC="$HOME/.rustup/toolchains/stable-aarch64-apple-darwin"
CRT="$TC/lib/rustlib/$T/lib/self-contained"
SEP="$(printf '\037')"
flags=""
add() { for a in "$@"; do flags="${flags:+$flags$SEP}$a"; done; }
la()  { for a in "$@"; do add -C "link-arg=$a"; done; }
add -C linker-flavor=ld.lld -C target-cpu=cortex-a53 -C target-feature=-outline-atomics
add -C relocation-model=pic -C link-self-contained=no
la -pie --no-dynamic-linker -static -z text -z relro -z max-page-size=65536
la "$CRT/rcrt1.o" "$CRT/crti.o" "$CRT/crtbeginS.o" "-L$CRT" "$CRT/crtendS.o" "$CRT/crtn.o"
export RUSTC="$TC/bin/rustc" CARGO_ENCODED_RUSTFLAGS="$flags"
export CARGO_TARGET_AARCH64_UNKNOWN_LINUX_MUSL_LINKER="$TC/lib/rustlib/aarch64-apple-darwin/bin/rust-lld"
"$TC/bin/cargo" build --release --target "$T"
```
- Result: `target/aarch64-unknown-linux-musl/release/vsh`. Check it with `python3 -B tools/elf_check.py vsh`. It will report "does not seal its RELRO":
  the guest does not require that. To silence it, compile `tools/relro_seal.rs` with `--crate-type=lib --emit=obj --target $T` and add the object
  between `-L$CRT` and `crtendS.o`.
- Expected layout, as every shipped app has it (measured on apps/abi64): R at 0, R+X at +0x10000 after the end of R, R+W at +0x10000 after the end
  of R+X, all with p_align 0x10000.
- Quick alternative for a first test: drop all `link-arg`s, `link-self-contained=no` and `relocation-model=pic`. A fixed-address static program loads too.
- No `ring`/TLS dependency: it would need clang and llvm-ar. `libc` alone is enough.
- Size guide: apps/abi64 (Rust with std) is 580 KB.
- Zig alternative without a download: `zig build-exe -target aarch64-linux-musl -mcpu cortex_a53 -fPIE -static -z max-page-size=65536` (INFERRED).

A checked-in binary plus its SHA-256 lets the web app build without a Rust target.

## 8. Recommended design

### 8.1 Processes

`vsh` is one process with these threads: **link reader** (socket to panes), **link writer** (one queue to the socket), one **pane** thread per pane (line
editor and interpreter), one **pump** thread per pane from its first program on (what programs write to their terminal, to the page), and one for each
pipe of a program that has no terminal. Pane threads never touch the socket.

### 8.2 Transport

Phone: TCP connect to `("shell.violet", 7681)`. On failure or end of stream: close every pane (kill its children), wait 2 s, then 4 s, then 8 s at most,
connect again. Host: in the NET2 relay's CONNECT handler (`startDial` in `host-services.md` 1.8), if the name is `shell.violet` and the port 7681, attach an
in-page endpoint: errno = 0, state = OPEN. If the relay is not implemented by name yet, any other rule there must not refuse `*.violet` first
(the python relay refuses unknown `.violet` names with 111: tools/net_relay.py:233-234).

There is no authentication: only the page can answer that name, and nothing on the phone listens. Accept one live connection; a new one replaces the old when
it says HELLO. A connection that begins with HOSTREQ replaces nothing (section 8.3).

For tests with tools/run.py under QEMU (needs a QEMU install): `VIOLET_NET_HOSTS='{"shell.violet":"127.0.0.1:7681"}'` makes tools/net_relay.py dial a
listener on the Mac that speaks 8.3. An explicit mapping is looked up before the rule that refuses `.violet` names (net_relay.py:7-8, 149, 218, 227-234).

### 8.3 Frames (both directions, little-endian)

```
off 0  u8   type
off 1  u8   flags      0
off 2  u16  pane       1..65535; 0 = the connection itself
off 4  u32  length     bytes of payload, at most 4096
off 8  payload
```
A length over 4096 is a protocol error: close the connection. Unknown types are skipped.

| Type | Name | From | Payload |
|---|---|---|---|
| 0x01 | HELLO | phone, first frame; host answers with the same | u32 magic 0x31485356 (bytes `VSH1`), u16 version 1, u16 0, u32 pid (host: 0), then UTF-8 text (phone: `uname`-like banner; host: empty) |
| 0x02 | OPEN | host | u16 cols, u16 rows, u16 n, n bytes TERM (UTF-8), and optionally u16 n, n bytes of a command line (UTF-8). With one, the pane runs it without a prompt or input and ends with its status; without one, or with an empty one, the pane is a session |
| 0x03 | OPENED | phone | u32 0, or a Linux errno |
| 0x04 | DATA | both | terminal bytes: host to phone what the user typed (xterm key bytes, CR for Enter, 0x7f for Backspace), phone to host what the terminal shows (CR LF) |
| 0x05 | RESIZE | host | u16 cols, u16 rows |
| 0x06 | SIGNAL | host | u8 Linux signal number, sent to the foreground command (for a "stop" button) |
| 0x07 | CLOSE | host | none. Phone kills the pane's children, sends EXIT |
| 0x08 | EXIT | phone | i32 status (0..255, or 128 + signal). The pane id is free after it |
| 0x09 | PING | phone, every 2 s, pane 0 | u64 counter |
| 0x0a | CREDIT | host | u32 bytes of DATA of this pane the terminal has drawn |
| 0x0b | HOSTREQ | phone, pane 0, first frame of a connection of its own | UTF-8 `open NAME`, `home`: what the phone refuses to a background app; the host does it with VSHM. UTF-8 `open ADDRESS`, where the address begins with `http:` or `https:`: the page opens it in a new tab |
| 0x0b | HOSTREQ | host, pane 0, the answer | UTF-8 `ok`, or why not |

**Requests.** For each `open` and `home` the shell dials the same name once more, sends one HOSTREQ instead of HELLO, and waits up to 20 s for the
answer: for an app the host itself waits up to 15 s for the phone. The host answers and ends the connection; all that comes after the request is skipped. The
connection of the panes stays as it is. The exit status is 0 for `ok`, else 1, with the reason on stderr. A shell that a program has started asks the same way: as
`/apps/vsh/xdg-open` it may use the network; as `/bin/sh` or `/bin/bash` it may not, and `open` and `home` say `Permission denied`.

**Addresses.** The host takes only http and https, no name or password in front of the host, and what fits into the frame (4091 bytes). `ok` means that the page has
opened a tab or shows a note with the address and a link: a browser lets a page open a tab only within a few seconds after a click or a key, and one tab for each. The page
opens at most one a second. The new tab gets no `opener`.

Flow control: the phone keeps at most **131,072 bytes** of DATA per pane beyond what CREDIT has returned; then the pane's writer blocks. This keeps one
pane's `yes` from delaying the others, and keeps `^C` quick. The host sends CREDIT from the terminal's write callback, in steps of 16 KiB or more, or
when its queue is empty. Host to phone needs none: typing is small and the ring holds 16 KiB; cut a paste into frames of 1024 bytes and let the ring's own
free space throttle it.

### 8.4 The phone side as the "tty"

Per pane: `cols, rows, term, cwd, env, history, state`.

| State | Input bytes |
|---|---|
| Prompt | line editor: printable UTF-8 inserts; CR runs; 0x7f and 0x08 erase; ^A ^E ^B ^F ^K ^U ^W ^Y; ^L clears; ^C new prompt; ^D on an empty line closes the pane; Tab completes; `ESC [ A/B/C/D/H/F`, `ESC O A..`, `ESC [ 3 ~`, `ESC [ 1 ; 5 C/D` move; `ESC [ 200 ~ .. 201 ~` bracketed paste |
| External command in front, on a terminal | as they are, to the terminal's master end; but `^C` and `^\` are the shell's while ISIG is on, and `^L` clears the screen while ICANON is on (after `^V` it goes through) |
| External command in front, on pipes, or a built-in that reads | "cooked": echo each character; collect a line; CR sends the line + LF to the child's stdin and echoes CR LF; 0x7f erases (`\b \b`, twice for a wide character); ^U clears the line; ^L clears the screen and shows the line again; ^D sends the pending line, or closes stdin if there is none; ^C echoes `^C`, drops the line and signals; ^\ sends SIGQUIT |
| Built-in in front | ^C sets the pane's cancel flag, which every built-in tests at least once per 64 KiB or per entry; a pager built-in (`less`) reads raw keys |

**Programs on a terminal** (`phone/vsh/src/pty.rs`; its other end speaks Linux's own interface, nothing else). A pane makes one pseudo-terminal with its first
program and keeps it, with one slave descriptor open. Commands that the page gives (OPEN with a command line), `$(...)`, pipes and files stay as they are.

- **Start**: `posix_spawn` with POSIX_SPAWN_SETSID, so each program leads a session and a group of its own. The one that may own the terminal opens
  `/dev/pts/N` itself, by a file action, and has it as its controlling terminal; the others get it open. In a pipeline the last part that may run a program may:
  a program, `command less`, `$PAGER`, `{ }`, a loop. In the background none may. For `< <(PROGRAM)` it is what reads from it.
- **^C and ^\**: the shell echoes them as ECHOCTL says, drops what is on its way (not with NOFLSH), and signals once: the terminal's front group
  (TIOCGPGRP on the master) for the program that owns it, the group of each other program, and its own job. There is no SIGKILL for a second ^C. The terminal itself never sees
  these two, or a program would get two signals for one key. A program that takes the signal and goes on, or ends in its own way, keeps the rest of the line.
- **^Z** goes through. The program leads a session, so its group is orphaned and the terminal's stop does nothing to it. A program in front that stops itself
  (SIGSTOP) gets SIGCONT at once: its line has not ended, so there is no prompt from which anybody could continue it. GNU bash makes groups of its own within its
  session, and its job control works as on Linux.
- **Typed ahead**: what is typed while no program reads is with the shell, and goes to the terminal, without another echo, when a program starts. What that leaves unread the
  shell takes back from the slave end, read raw. While a built-in reads (`{ PROGRAM; read x; }`), it has the keys. Nothing is lost or comes twice;
  only of more than 4 KB typed ahead the rest is echoed again. A `^D` stays where it was typed: it ends the input of one reader, and the lines after it are for the next.
- **Left behind**: when a line has ended, the keys are the prompt's, also if a program of the line goes on, as after `read x < <(PROGRAM)`. One that starts
  then gets `/dev/null`. One that has the terminal and reads from it goes on taking keys, as in bash.
- **Output** goes to the page as it is: the terminal has made CR LF of LF, unless the program turned that off. After a program has ended, the shell goes on when all is
  shown that was there by then. A built-in that writes beside one (`PROGRAM | cat`) waits for the same, as its output does not go through the terminal: the
  echo of what the program has read comes first.
- **Modes** stay as a program leaves them, and are put back if a signal ended it, together with the resets below. `stty sane` and `reset` put them in order.
- **Window size**: RESIZE goes to the terminal, which tells its front group (SIGWINCH); the shell tells the others, and all of them if the size is the
  same: a page that has connected again wants everything drawn again. No `COLUMNS` and `LINES`, which would hide a new size.
- **CLOSE** hangs up: the owner gets SIGHUP from the system, the others from the shell, and after 3 s all that is left SIGKILL.
- **The end of the owner** is the end of a session, so the system sends SIGHUP to what is still in its group.

**Programs on pipes**, where there is no `/dev/ptmx`:

- **^C on a child**: `kill(pid, SIGINT)` for every process of the foreground pipeline. If they wrote nothing for 500 ms after a ^C, the next ^C sends
  SIGKILL; two quick ones are both SIGINT, and output in between starts the count again. There is no group to signal, so a grandchild is not
  reached until its parent dies.
- Output of children: LF not preceded by CR becomes CR LF. Built-ins write CR LF themselves.
- **Window size**: children get `COLUMNS` and `LINES` at start; a running child cannot learn of a change.
- Child descriptors: a pipe for 0; **one** pipe for 1 and 2 together (dup), so their order is kept.
- `python3` typed with no script: run `/bin/python3 -i -u`, so that it prompts on a pipe.

**Both**:

- **A child that a signal ended** had no chance to undo its terminal modes: `vsh` writes the resets (the other screen, margins, mouse, cursor, colours).
- Prompt: bracketed paste on (`ESC [ ? 2004 h`) before reading a line, off before running a command.
- The editor and the pager redraw when the window's size changes.
- Child environment: the start environment (keep `PYTHONHOME=/`) with `TERM` from OPEN, `COLORTERM=truecolor`, `PWD`, `HOME=/data/vsh`, `PATH=/apps/vsh:/bin`,
  `BROWSER=xdg-open`.
- In a pipeline, stage N's 1 goes to stage N+1's 0. All descriptors above 2 are FD_CLOEXEC.
- Unknown command: PATH, then `/apps/NAME` is **not** tried (another app's program would run without its caps and, if it draws, without a screen); if
  `/bin/busybox` is present, `busybox NAME args`; else "not found".
- A script in `/data/vsh`: the kernel answers EACCES. For a `#!` file or `sh FILE`, `vsh` interprets it itself.

**Built-ins** (threads in the process, no app slot): `cd pwd echo printf env export unset alias history help exit clear reset true false test sleep time date uname
uptime id hostname ls cat head tail wc grep find sort uniq cut tr tee xxd stat du df touch mkdir rmdir rm cp mv less which sha256sum kill jobs wait`, plus
`sys LINE` (one /dev/violet/sys line and its answer), `ps` (= `sys running` and the pane's own children), `free` (= `sys memory`), `log`, `notify`, `wifi`, `open NAME`,
`open ADDRESS` and `home` (HOSTREQ). Grammar: words, single and double quotes, `\`, `$VAR`, `${VAR}`, `$?`, `~`, globs, `|`, `<`, `>`, `>>`, `2>&1`, `;`, `&&`, `||`, `&`, `#`. A pipeline of built-ins
uses in-process channels.

### 8.5 Two details that matter

**Waiting on the socket.** A thread blocked in `recv` or `poll` on a TCP socket makes the phone's runtime loop every 2 ms for ever, with a request to the network
bridge in each pass, which costs real host CPU in an emulator. Instead: `recv(fd, buf, n, MSG_DONTWAIT)` (flag 0x40 is honoured: sockets.rs:30, 1022, 1037), and on
EAGAIN `nanosleep` for 4 ms while there was traffic in the last 2 s, 30 ms otherwise. A sleep is an exact deadline for that loop. Sending may use a blocking
`send`: it waits only when the 8 KiB ring is full. Waiting for work inside the process: futexes (Mutex, Condvar, channels) cost nothing.

**Staying alive and spawning.** (Rust, not compiled)
```rust
/// Never close: an open audio output keeps the app running behind Home. Nothing is written to it.
fn keep_alive() -> i32 {
    unsafe { libc::open(b"/dev/violet/audio\0".as_ptr().cast(), libc::O_WRONLY | libc::O_CLOEXEC) } // -1: rely on PING
}

static SPAWN: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// posix_spawn only: no pre_exec, no current_dir, no process_group, no uid (each may fall back to fork, which gets EAGAIN when slots are full).
fn spawn(p: &Pane, argv: &[String], stdin: std::fs::File, out: std::fs::File) -> std::io::Result<std::process::Child> {
    let _one_at_a_time = SPAWN.lock().unwrap();          // chdir is for the whole process
    std::env::set_current_dir(&p.cwd)?;                   // everything else in vsh uses absolute paths
    let r = std::process::Command::new(&argv[0])          // an absolute path found by vsh's own PATH search
        .args(&argv[1..])
        .env_clear().envs(&p.env)
        .env("COLUMNS", p.cols.to_string()).env("LINES", p.rows.to_string())
        .stdin(stdin).stderr(out.try_clone()?).stdout(out)
        .spawn();
    let _ = std::env::set_current_dir("/");
    r                                                     // EAGAIN (11): "no free app slot"; EACCES: /data or refused; ENOENT: also a missing ld-musl
}
```
Reap every child with `wait4(pid)` from its pump thread after its pipe ends; 64 unreaped children stop all spawning. Ignore SIGPIPE in `vsh` (Rust does).

### 8.6 Host side: start, restart, attach

VSHM addresses: H2G header 0x49124000, command ring 0x49140000 (128 slots of 512 bytes), G2H header 0x49128000, events 0x49129000 (64 x 256).
Header fields and session set-up are in `phone-controller.md`; the shell needs:

- Command slot (index = `cmd_head % 128`): u32 req_id @0, u16 op @4, u16 flags @6, u32 arg0 @8, u32 arg1 @0xc, u64 arg2 @0x10, u16 payload_len @0x18, u16 0 @0x1a, payload @0x1c (max 484).
  Write the slots, then store `cmd_head` (u32 at header +0x10) last.
- Telemetry (sequence lock at 0x49128080: read, retry while odd or changed): flags @0x49128084 (bit 0 locked, 3 prompt up, 4 asleep, **8 Home runs**),
  `app_limit` @0x49128090, presents @0x49128094, name of the app in front @0x491280a0 (32 bytes, NUL-padded; `home` for Home).
- Answer events: kind 1, matching req_id, i32 status @0x0c: 0, -2 (no such program), -5 (could not start), -22 (bad name); JSON text in the payload with `pid`,
  `already_running` (shm.rs:851-900).

`ensureShell()`:
1. If the endpoint has a live connection with HELLO done: return.
2. Wait for telemetry flag bit 8 **and** presents > 0, then 1 s more.
3. Read the name of the app in front. Put two commands in the ring and publish both with one `cmd_head` store:
   op 5 LAUNCH_APP, flags 1 (NO_WAKE), payload `vsh`; then op 6 HOME, flags 1, if the name was `home`, `apps` or empty, else op 5 LAUNCH_APP with that name.
   The runtime runs both in one pass (`shm_drain_cmds`, shm.rs:403-430), so the user sees at most a flash: LAUNCH_APP always puts the app in front and fills
   the screen with the launch colour (shm.rs:884-889). A running `vsh` is only brought forward, never started twice.
4. Wait up to 10 s for the connection. Launch once when Home is up and once 5 s after a connection was lost; more often, at most every 15 s, only while a pane wants it. Works locked and asleep too (`launch` does not check; INFERRED).

Do this once at boot if panes are open by default, else at the first pane. Never send it while a finger is down.

```js
export class ShellEndpoint {                       // one per NET2 connection to shell.violet:7681
  constructor() { this.inbound = []; this.ended = false; this.panes = new Map(); this.next = 1; this.buf = new Uint8Array(0); this.ready = this.asked = false; }
  // --- relay side: write(u8, off, len) -> bytes taken; inbound = Uint8Array[] waiting for the RX ring; end() on half-close
  write(u8, off, len) {
    if (this.ended) return len;
    const b = new Uint8Array(this.buf.length + len); b.set(this.buf); b.set(u8.subarray(off, off + len), this.buf.length);
    let at = 0; const v = new DataView(b.buffer);
    while (b.length - at >= 8) {
      const type = b[at], pane = v.getUint16(at + 2, true), n = v.getUint32(at + 4, true);
      if (n > 4096) { this.close(); return len; }
      if (b.length - at < 8 + n) break;
      this.frame(type, pane, b.slice(at + 8, at + 8 + n)); at += 8 + n;
    }
    this.buf = b.slice(at); return len;
  }
  end() { this.close(); }
  close() { this.ended = true; this.ready = false; for (const p of this.panes.values()) p.onExit(-1); this.panes.clear(); }
  send(type, pane, payload = new Uint8Array(0)) {
    const f = new Uint8Array(8 + payload.length), v = new DataView(f.buffer);
    f[0] = type; v.setUint16(2, pane, true); v.setUint32(4, payload.length, true); f.set(payload, 8); this.inbound.push(f);
  }
  async answer(request) { this.asked = true; this.send(0x0b, 0, new TextEncoder().encode(await this.onHostRequest(new TextDecoder().decode(request)))); this.close(); }
  frame(type, pane, d) {
    if (this.asked) return;                        // one request, and nothing after it
    if (type === 0x0b && !this.ready) return void this.answer(d);
    const v = new DataView(d.buffer), p = this.panes.get(pane);
    if (type === 1) {
      if (d.length < 12 || v.getUint32(0, true) !== 0x31485356 || v.getUint16(4, true) !== 1) return this.close();
      const h = new Uint8Array(12), w = new DataView(h.buffer); w.setUint32(0, 0x31485356, true); w.setUint16(4, 1, true);
      this.send(1, 0, h); this.ready = true; this.onReady?.(new TextDecoder().decode(d.subarray(12)));
    } else if (type === 3 && p) { const e = v.getUint32(0, true); if (e) { this.panes.delete(pane); p.onExit(e); } }
    else if (type === 4 && p) {
      p.pending++;
      p.onData(d, () => { p.pending--; p.owed += d.length; if (p.owed >= 16384 || p.pending === 0) this.credit(pane, p); });
    }
    else if (type === 8 && p) { this.panes.delete(pane); p.onExit(v.getInt32(0, true)); }
  }
  credit(id, p) { const c = new Uint8Array(4); new DataView(c.buffer).setUint32(0, p.owed, true); p.owed = 0; this.send(0x0a, id, c); }
  // --- terminal side
  open(cols, rows, term, onData, onExit) {         // onData(bytes, drawn): call drawn() when the terminal has parsed them
    let id = this.next; while (this.panes.has(id)) id = id % 65535 + 1; this.next = id % 65535 + 1;
    const t = new TextEncoder().encode(term), b = new Uint8Array(6 + t.length), v = new DataView(b.buffer);
    v.setUint16(0, cols, true); v.setUint16(2, rows, true); v.setUint16(4, t.length, true); b.set(t, 6);
    this.panes.set(id, { onData, onExit, owed: 0, pending: 0 }); this.send(2, id, b);
    return {
      write: bytes => { for (let i = 0; i < bytes.length; i += 1024) this.send(4, id, bytes.subarray(i, i + 1024)); },
      resize: (c, r) => { const x = new Uint8Array(4), y = new DataView(x.buffer); y.setUint16(0, c, true); y.setUint16(2, r, true); this.send(5, id, x); },
      signal: n => this.send(6, id, Uint8Array.of(n)),
      close: () => this.send(7, id),
    };
  }
}
```
The class was run in Node against hand-made frames (split header, 24 KiB of DATA fully credited, EXIT, oversize frame refused, a request answered).

Relay glue: in `takeCommand` for CONNECT with name `shell.violet` and port 7681 use `conn[s] = new ShellEndpoint()`; in `pump` move `inbound` into the RX ring
(keep the rest of a chunk that does not fit), and report PEER_CLOSED when `ended` and `inbound` is empty. Run a relay pass at once after any
`send()`, do not wait for its timer.

WraithTerm glue: `PaneTransport` (microterm `webapp/src/runtime/vm-runtime.ts:90-99`) maps one to one: `connect(cb, size)` = `ensureShell()` then `open(size.cols, size.rows,
'xterm-256color', ...)`; `sendBytes`/`sendInput` = `write`; `resize` = `resize`; `disconnect` = `close`. Until OPENED arrives, show "starting the shell". This replaces the
TCP relay suggested in `microterm-web.md` (no gateway, no WebSocket, and RESIZE has a home).

### 8.7 Several panes

- One OPEN per pane, up to 16 (WraithTerm's own limit). An idle pane costs one phone thread and no app slot.
- Each running external command costs an app slot, for all panes together. When a spawn answers EAGAIN print `NAME: the phone has no free app slot`.
- **A command can be closed by the phone**: a child counts as a running background app without an audio stream, so when the user opens apps and every slot
  is taken by live ones, the least recently used is closed with status 137 (mod.rs:3111-3137). `vsh` itself goes after them.
- `cwd`, environment, history cursor and aliases are per pane; the history file is shared (append, one writer).

### 8.8 Install and start, step by step

1. Build `vsh` (section 7), check it with elf_check.
2. Pack: `addShell(initfs, vsh)` (section 1.2). Do it in the packer, and record the new SHA-256; or in the page before the file is copied to PA 0x4a000000.
3. Boot as usual. Expect the log line `policy: N app manifests in the image` with N one higher than before.
4. Publish NET2 with online = 3 and answer `shell.violet:7681`.
5. `ensureShell()` when Home is ready. Expect a CMD_DONE event with status 0 and a pid, then CONNECT with the name, then HELLO.
6. First checks in a pane, in this order: `echo`, `uname -a`, `ls /apps`, `sys memory` (is `vsh` "visible"?), wait 60 s behind Home and type again (keep-alive),
   `python3 -c 'print(1)'` (spawn), `python3` then ^C and ^D, two panes with `python3` at once, `sys running`.

### 8.9 Development without the emulator

`vsh` uses only std and libc, so it also builds for the Mac: connect to 127.0.0.1:7681 when `VIOLET` is not in the environment, and skip `/dev/violet/*`. The line
editor, the parser, the built-ins and the framing can then be tested with `cargo test` and a small Node server.

## 9. What cannot work without rebuilding the OS

This is about the image that this text was written for. The one that is built from the pinned VioletOS has terminals, window sizes, `^Z` with `fg` and `bg` (in GNU
bash), process groups, sessions, `select()`, and a `/proc` for `ps`, `top` and `htop`: see "As built" above.

| Wanted | Why not |
|---|---|
| A real tty or pty for programs: `vi`, `less`, `top`, `tmux`, `ssh`, readline in Python, coloured output by default | no /dev/ptmx; TCGETS, TIOCGWINSZ and the rest are ENOTTY in the runtime (inside qemu64.bin). `vsh` uses them where they are |
| Window size changes seen by a running program | the same: no TIOCGWINSZ; SIGWINCH could be sent but there is nothing to read |
| ^Z, fg/bg, process groups, sessions | setpgid does nothing, stop signals are dropped |
| `select()` | pselect6 = ENOSYS (use poll) |
| Symbolic and hard links, device files, mounts, real permissions, users | ENOSYS or no-ops |
| A real `ps`/`top` for the phone, signals to other apps | /proc shows only the caller; kill = EPERM. `sys running` and `sys memory` give names, pages and states |
| Reading other apps' /data | hidden by the path rule. The host can read files with VSHM DATA_READ |
| Running programs stored in /data; keeping installed tools over a reboot by copying | EACCES; use the archive, or `/tmp` for this boot |
| Programs that make code at run time, `dlopen` | W^X: PROT_EXEC refused |
| More than 12 processes on the phone | MAX_APPS is compiled in |
| Starting the shell from the phone's own configuration | only the fixed list (6.4), or a changed Home |
| Opening apps, screenshots or power control from the shell process itself | rules by path in the runtime; ask the host (HOSTREQ, VSHM) |
| Writing to /apps, /bin, /etc | EROFS |

Possible with only an archive patch, not proposed now: dynamically linked programs (add `lib/ld-musl-aarch64.so.1` and libraries), busybox, more Python modules,
CA files.

The smallest useful change to the OS was a pty pair in runtime/open and the terminal ioctls. `vsh` stays the shell with it: its panes, pipelines and `$(...)` are threads and take no app slot.

## 10. Alternatives rejected

- **busybox ash as the shell**: every pane and pipeline stage takes one of 12 slots by fork, which `system` does not help; no line editing on pipes. Fine as an extra.
- **`/bin/python3` as the shell program** (no build needed): it can be done with `apps/vsh` = `#!/bin/python3` script (the profile follows the script's path; launch and execve
  both accept it), and is the **quickest way to prove the transport**, before any Rust build. The caps apply: for a script App::path stays `/apps/vsh` and new_hash is computed from the
  script's own path (mod.rs:935-1003, 1066-1083). Costs: 11 MB program, slow start in an emulator, no advantage later.
- **Phone listens, host connects**: needs `serve: lan`, LISTEN and ACCEPT in the relay, and more states. No gain.
- **No network at all** (`log` for output, VSHM DATA_WRITE to /data/vsh/in for input): works without NET2, but a 32 KiB log shared with the whole system, polling
  files, and escaping. Keep as a debugging aid only.
- **USB/VHSP hot swap of a built-in app**: works for replacing `/apps/*`, but the new program loses its manifest or must pose as a shipped app.

## 11. Open questions and risks, most important first

1. Nothing has been run. The first things to prove are: the patched archive boots, `net` is given without a prompt, and the process is still running after 60 s behind Home.
2. Keep-alive. The Audio service in the guest publishes its PCM page itself as it starts (services/audio/process.rs:584), so the open should succeed even if the web emulator offers no
   sound device (INFERRED: not run). If it fails (ENODEV), only PING keeps `vsh` alive: enough by the code (own_facts), but if 5 s of guest time pass without a send, and 10 s more, the
   process is frozen and a frozen app never sends again. The host then launches it again, which thaws it (a running app is brought to the front, shm.rs:867-878).
3. `LAUNCH_APP` takes the screen for a moment. If that is visible, launch while the boot screen or the lock screen still covers it, or use plan B (6.4).
4. A pane's external commands compete with the user's apps for 12 slots; `system` makes `vsh` close background apps, which the user may notice as a cold start.
5. The Rust std on musl must choose posix_spawn; if a log shows EAGAIN on every spawn with full slots, call `libc::posix_spawn` directly.
6. Which commit the image was built from is stated differently in the notes (`/etc/violet-commit` in the archive says fcea1256...). The strings found in qemu64.bin agree with 0b23070;
   sockets.rs, shm*.rs, loopback.rs, elf.rs, fs.rs, linux.rs and enter64.rs are the same in both trees, so this file does not depend on it.
7. Latency: a key goes page, relay pass, up to 4 ms of sleep (30 ms when idle), bridge, `vsh`, bridge, relay pass. If typing feels slow, lower 4 to 2 ms first.
