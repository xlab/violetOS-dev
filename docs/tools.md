# Programs in the phone's image

The phone runs programs built for Linux on AArch64. Its kernel is seL4, but the Open Runtime, a process of VioletOS,
answers Linux's system calls, so no port is needed: a static program either finds the calls it makes or says what is
missing. `phone/tools` holds the recipes of the programs that go into the image beside the shell.

| Tool | What it is | Size (Brotli) |
| --- | --- | --- |
| `fx` | [A coding agent](https://github.com/vercel-labs/fx): files, search, shell, skills, web pages, subagents | 9.0 MB (5.3 MB) |
| `toybox` | [Small commands](https://github.com/landley/toybox) the shell does not have itself: `awk`, `sed`, `bc`, `diff`, `tar` ... | 0.8 MB (0.5 MB) |

## Add one

Make a folder `phone/tools/NAME` with

- `tool.json`: the version, the git repository, the commit, and the licence files to pass on,
- `build.sh`: builds the sources in the current folder and puts the programs in `$OUT`; they end up in `/apps/vsh`. A
  `#!` script may be there too,
- `*.patch`, if the phone needs any,

then `make tools pack test-shell`. The builder image has Zig 0.17.0 (`zig`) and 0.17.1 (`/opt/zig-0.17.1`), Rust with the
musl target, clang, CMake and Ninja. `zig cc -target aarch64-linux-musl` is a C compiler for the phone.

A program must be

- static, or a static position-independent executable: the phone has no dynamic linker,
- without memory that is both writable and executable, with code and data at least 64 KiB apart
  (`-z max-page-size=65536`), and under 16 MB. `scripts/pack.mjs` checks this.

The archive may grow to 96 MB. Every visitor downloads all of it, so the size with Brotli matters more.

## What a program finds

- **Shell**: `/bin/sh` and `/bin/bash` are the phone's own shell, `phone/vsh`. It takes bash's options and most of its
  language: functions, arrays with numbers or names, `[[ ]]`, `$(( ))`, `${...}`, here documents, `<(...)`, descriptors
  above 2, traps, `set -euo pipefail`. It does not know `>(...)`, `<>`, `select`, `coproc` and extended patterns, and says so.
  Of 77 scripts written to compare the two, 75 print the same as with bash 3.2. The other two ask which system they are on, and
  write `\u00E9`, which only a later bash knows. Some messages, `declare -p` and `type` have other words.
- **Signals**: `trap` works for them. A signal ends whatever the shell runs at that time, a program too; then the commands
  of the trap run, and the script goes on. bash would let the program end by itself first.
- **Text**: the shell takes text as UTF-8, whatever `LC_ALL` says: a character is never a byte, as it is with `LC_ALL=C`. Scripts,
  names, variables and data may hold any other bytes and keep them. Each of these counts as one character, and is in no
  class such as `[:alpha:]`. Two bytes that make a character only once they are joined (`$x$y`) count as two until a
  program or a file has them.
- **Commands**: `PATH` is `/bin:/apps/vsh`. Each command of toybox has a file there, which any program can start. The
  shell has `ls`, `grep`, `find`, `xargs` and others built in, as that saves a process; with an option that they do not
  know, the file of the same name runs.
- **Network**: programs in `/apps/vsh` have it, with TLS if they bring their own. Programs elsewhere, Python among
  them, do not: VioletOS gives permissions to an app's folder. Names resolve to stand-ins in 198.18.0.0/15; the real
  address is chosen beyond the phone ([network.md](network.md)).
- **Files**: `/data/vsh` is home and stays. `/tmp` does not. Programs run from `/apps`, `/bin` and `/tmp`, not from `/data`.
- **Processes**: twelve for the whole phone, and VioletOS fills eleven with apps it starts in advance. These make room for
  a program that the shell starts. In the pinned VioletOS they do not for a program started by that one, which then gets
  `EAGAIN`; a branch changes this (below).
- **Scripts, subshells and background jobs** are threads of the shell that runs them, not processes. `$$` of a script or
  pane and `$!` of anything but a single program are therefore numbers from 1,000,000,000 on, which only `kill` and
  `wait` of the same app know: the first stands for that script or pane alone, the second for the whole job. A shell that
  a program has started ends when nothing but programs is left in its background; before that `(sleep 5; echo late) &`
  keeps it, where bash would leave a process behind. `umask` holds for all panes until the subshell or script that set it ends.
- **Depth**: a function, script, `eval`, `( )` or `$(...)` within itself ends with `too many commands within commands` when 6
  of the 8 MiB of a thread's stack are used, which is after 200 to 1000 levels. Pipelines, `<(...)` and background jobs
  within each other, each of which is a thread more, end after 120. Commands and words may be written 200 deep.
- **No terminal device.** Programs see pipes, so full-screen programs do not start.

## fx

```sh
export AI_GATEWAY_API_KEY=...      # or fx login vercel --api-key, or a provider of your own in ~/.fx/settings.json
fx ask "What is in this folder?"
```

What it took to run, beyond building it:

| fx does | The phone needed |
| --- | --- |
| Reads and writes files with `statx`, `preadv`, `pwritev`; replaces folders by renaming; insists on private modes | The calls, folder renames, and an app's own files shown as private: *VioletOS* |
| Stops its threads with signals | A signal ends the call a thread waits in: *VioletOS* |
| Starts itself again as the supervisor of a command | `/proc/self/exe`: *VioletOS* |
| Finds and ends what a command started | Process groups, sessions, orphans, `/proc/PID` of its own tree: *VioletOS* |
| Needs three processes for a command: the supervisor, the shell, the program | Apps started in advance make room for any new process: *VioletOS* |
| Runs commands with the login shell, which must be bash, zsh or sh, and first asks it for its functions, aliases and options | `/etc/passwd`, `/bin/bash`, and a shell that speaks bash: *this repository* |
| Refuses pages at addresses that are not public | One line less in its list, 198.18.0.0/15: `phone/tools/fx/stand-in-addresses.patch` |

The changes to VioletOS are on its branch `open-runtime-linux-programs`, not yet in the commit this repository pins. With
the pinned one `fx ask` answers, but its shell tool does not work.

Not possible on the phone yet: the interactive `fx` (no terminal device), links (`ln`), and seeing other apps' processes.
