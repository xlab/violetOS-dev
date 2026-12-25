# Programs in the phone's image

The phone runs programs built for Linux on AArch64. Its kernel is seL4, but the Open Runtime, a process of VioletOS,
answers Linux's system calls, so no port is needed: a static program either finds the calls it makes or says what is
missing. `phone/tools` holds the recipes of the programs that go into the image beside the shell, and of Synth, an app on Home.

| Tool | What it is | Size (Brotli) |
| --- | --- | --- |
| `fx` | [A coding agent](https://github.com/vercel-labs/fx): files, search, shell, skills, web pages, subagents | 9.0 MB (5.3 MB) |
| `toybox` | [Small commands](https://github.com/landley/toybox) the shell does not have itself: `awk`, `sed`, `bc`, `diff`, `tar` ... | 0.8 MB (0.5 MB) |
| `bash` | [GNU bash](https://www.gnu.org/software/bash/) 5.3 with its own line editing and job control. `/bin/bash` is another shell, see [below](#gnu-bash-and-htop) | 1.1 MB (0.5 MB) |
| `htop` | [The processes and what they use](https://github.com/htop-dev/htop) | 0.4 MB (0.2 MB) |
| `synth` | [An instrument to play](https://github.com/xlab/violetos-synth): an app on Home, not a command | 2.4 MB (0.7 MB) |

## Add one

Make a folder `phone/tools/NAME` with

- `tool.json`: the version, the git repository, the commit, the licence files to pass on, and `"publish_source": true` for the GPL,
- `build.sh`: builds the sources in the current folder and puts the programs in `$OUT`; they end up in `/apps/vsh`. A
  `#!` script may be there too,
- `*.patch`, if the phone needs any,

then `make tools pack test-shell`. The builder image has Zig 0.17.0 (`zig`) and 0.17.1 (`/opt/zig-0.17.1`), Rust with the
musl target, clang, CMake and Ninja. `zig cc -target aarch64-linux-musl` is a C compiler for the phone.

An app is a recipe too. With `"app": {"title": "Synth", "caps": "audio-out"}` in its `tool.json`, the program with the recipe's
name goes to `/apps/NAME/main`. It has the permissions in `caps`, not those of the shell and the tools. `scripts/pack.mjs`
refuses a name that the image already has. Home shows an app of the image only if it knows the name, so a new one needs its
place and its picture in VioletOS too (`apps/open/home`, `tools/own_pictures.py` on our branch). An app with the same name
that a visitor has from the Store makes way for the image's, which finds its files in `/data`.

A library is a recipe too, with an `$OUT` that stays empty: `phone/tools/ncurses` puts its `lib` and `include` beside it. A tool names
it in `tool.json`, `"needs": ["ncurses"]`, and finds it in `$TOOLS/ncurses`. It is built first, and a change of it builds
the tool again. The terminals that ncurses knows are part of the programs, as the phone has no terminfo files; the list is in
its `build.sh`.

`THIRD_PARTY_NOTICES.txt` gets the address, the commit and the licence of each recipe, says whether it has patches, and where the
recipe is. Under the GPL whoever gets a program can also get its exact source. So a recipe with `"publish_source": true`, as
those of bash, htop and ncurses, which is part of both, also makes an archive: the source as it was fetched, the patches and the scripts that build it.
`scripts/pack.mjs` refuses a GPL program without one. The archives go to R2 with the image
([deploy-cloudflare.md](deploy-cloudflare.md#sources-under-the-gpl)), and `THIRD_PARTY_NOTICES.txt` begins with their addresses.

A program must be

- static, or a static position-independent executable: the phone has no dynamic linker,
- without memory that is both writable and executable, with code and data at least 64 KiB apart
  (`-z max-page-size=65536`), and under 16 MB. `scripts/pack.mjs` checks this.

The archive may grow to 96 MB. Every visitor downloads all of it, so the size with Brotli matters more.

## What a program finds

- **Shell**: `/bin/sh` and `/bin/bash` are the phone's own shell, `phone/vsh`. It takes bash's options and most of its
  language: functions, arrays with numbers or names, `[[ ]]`, `$(( ))`, `${...}`, here documents, `<(...)`, descriptors
  above 2, traps, `declare -n`, `export -f`, `BASH_SOURCE`, `wait -n`, `set -euo pipefail`. It does not know `>(...)`, `<>`,
  `select`, `coproc`, `fg`, `bg` and extended patterns, and says so; [GNU bash](#gnu-bash-and-htop) knows most of these. Only commands of the shell itself get descriptors above 2, not
  programs. `ulimit` says `unlimited`, and `complete` and `bind` do nothing.
  Of 77 scripts written to compare the two, 75 print the same as with bash 3.2. The other two ask which system they are on, and
  write `\u00E9`, which only a later bash knows. Some messages, `declare -p` and `type` have other words.
- **Signals** end the shell's own work at once, and the command after it does not start. `trap` works for them, in each
  subshell and job by itself. The shell cannot know whether whoever ends it has told its programs too, as `^C` and fx do, or only
  the shell, as `Popen.terminate` does. So it passes a signal on to a program that still runs 0.3 s later, or 1 s if there is a
  trap: bash would leave it running. `^C` it never passes on. A program that takes longer to tidy up may get TERM twice.
  `bash -c` gives its process to its last command if that is a program by itself, as bash does, so for `bash -c 'python3 x.py'`
  there is no shell in between.
  With a trap `sleep` ends at once for TERM; for HUP and USR1 the trap runs and the rest of the time passes.
- **Text**: the shell takes text as UTF-8, whatever `LC_ALL` says: a character is never a byte, as it is with `LC_ALL=C`. Scripts,
  names, variables and data may hold any other bytes and keep them. Each of these counts as one character, and is in no
  class such as `[:alpha:]`. Two bytes that make a character only once they are joined (`$x$y`) count as two until a
  program or a file has them.
- **Commands**: `PATH` is `/apps/vsh:/bin`. Each command of toybox has a file in `/apps/vsh`, which any program can start. The
  shell has `ls`, `grep`, `find`, `xargs` and others built in, as that saves a process; with an option that they do not
  know, the file of the same name runs. `command -v less` gives `/bin/less`, which the shell runs though there is no such file.
- **Names** mean what the path says. `bash`, `env bash`, `#!/usr/bin/env bash` and `#!/apps/vsh/bash` are GNU bash. `sh`, `/bin/sh`,
  `/bin/bash` and paths where the phone has nothing, such as `/usr/bin/bash`, are the phone's own shell, and so is the shell of a pane.
  There is no `/usr/bin/env` either: only the phone's shell knows what `#!/usr/bin/env` means. Python cannot start such a script, nor one
  with `#!/bin/bash`, which is a script itself; GNU bash refuses the first and runs the second by itself. `#!/apps/vsh/bash` and
  `bash SCRIPT` work from everywhere.
- **Network**: programs in `/apps/vsh` have it, with TLS if they bring their own. Programs elsewhere, Python among
  them, do not: VioletOS gives permissions to an app's folder. Names resolve to stand-ins in 198.18.0.0/15; the real
  address is chosen beyond the phone ([network.md](network.md)).
- **Web pages**: `xdg-open https://...` opens the address in a new tab of the visitor's browser, and a pane has `BROWSER=xdg-open`. A browser allows
  that only within a few seconds after a key or a click. Later, or for a second address, a note over the page shows where it leads, with a link to open it. Status 0
  means that the tab or the note is there, 1 that the page refused: it takes only http and https, and no address with a name or a password in it. In the shell
  `open` does the same. A shell that another program starts as `/bin/sh` or `/bin/bash` has no network: there `open` and `home` say `Permission denied`, and `xdg-open` works.
- **Files**: `/data/vsh` is home and stays. `/tmp` does not. Programs run from `/apps`, `/bin` and `/tmp`, not from `/data`.
- **Processes**: twelve for the whole phone, and VioletOS fills eleven with apps it starts in advance. These make room for
  any program that starts, and so do apps that the user has open behind the one in front: **a program may close them**, as if memory were short.
  When there is nothing left to close, the next program gets `EAGAIN`.
- **Who sees and signals whom**: a process can signal itself and what it has started, its children's children too; everything else gives
  `EPERM`, also another program of the same pane. Only a stop (SIGTSTP) reaches the whole group of the one that sends it, as job control needs that. So `kill $$` fails in a subshell of GNU bash, which is a process of its own, and `htop` can show a program but not
  end it. `/proc` has what `ps`, `top`, `free` and `uptime` read: `stat`, `meminfo`, `loadavg` and others, and for each process `stat`, `status`,
  `cmdline`, `task` ... Programs in `/apps/vsh` find all apps of the phone there; programs elsewhere, Python among them, only their own tree.
  The kernel does not measure processor time, so the times are the runtime's estimate. What it does not know is 0.
- **Scripts, subshells and background jobs** are threads of the shell that runs them, not processes. `$$` of a script or
  pane and `$!` of anything but a single program are therefore numbers from 1,000,000,000 on, which only `kill` and
  `wait` of the same app know: the first stands for that script or pane alone, the second for the whole job. `$BASHPID` is such a
  number too. A shell that
  a program has started ends when nothing but programs is left in its background; before that `(sleep 5; echo late) &`
  keeps it, where bash would leave a process behind. `umask` holds for all panes until the subshell or script that set it ends.
- **Depth**: a function, script, `eval`, `( )` or `$(...)` within itself ends with `too many commands within commands` when 6
  of the 8 MiB of a thread's stack are used, which is after 800 to 1800 levels. Pipelines, `<(...)` and background jobs
  within each other, each of which is a thread more, end after 120. Commands and words may be written 200 deep.
- **Terminal**: what is started in a pane has a terminal, `/dev/pts/N` and `/dev/tty`, as on Linux: `isatty` is true, raw mode, the
  size and a new one (SIGWINCH), `^C`, `^\`, `^D`, `^S`. So `vi`, `watch`, Python's console and the interactive `fx` work. `stty` shows and
  changes it. This needs an image with `/dev/ptmx`; without that a program gets pipes, and full-screen programs do not start.
  A command that the page runs by itself, for Violet, gets pipes too: nobody types there.
  - Each program that the pane's shell starts leads a session of its own. `^Z` does nothing to it, as this shell has no `fg` to bring it
    back, and one that stops itself goes on at once. For `^Z`, `jobs`, `bg` and `fg` start `bash`.
  - What a program leaves behind in its own process group ends with it (SIGHUP), as on Linux when the leader of a session ends. That often hits a program
    that makes a daemon of itself (`fork`, then `setsid`) before it has come to `setsid`. Start those with `&` or `nohup`. A job of the
    shell, `COMMAND &`, goes on.
  - In a pipeline `/dev/tty` is there only for the last part that may run a program, as it is the one that asks for keys: a pager, an editor.
  - When the pane closes, its programs get SIGHUP, and SIGKILL 3 s later if they are still there.

## GNU bash and htop

`bash` in a pane starts GNU bash, with line editing, completion and job control: `^Z`, `jobs`, `bg`, `fg`. `exit` or `^D` leads back. The pane's own
shell, `/bin/bash` and `/bin/sh` stay the phone's, because GNU bash has its price:

| In ms, with TinyARM v1.7.2 built for a Mac, not for the page | GNU bash | The phone's shell |
| --- | --- | --- |
| `( : )`, `$(:)` | 50 to 60 | 4 |
| Pipeline of three built-in commands | 140 | 17 |
| A program, or `$(program)` | 150 | 110 to 120 |
| Pipeline of three programs | 340 | 250 |
| `while read` over a pipe of 1000 lines, 4 KB | 2000 | 1500 |

A subshell of GNU bash is a process, with a copy of its memory, and takes one of the twelve. Home, the panes' shell and bash
itself have three of them. So a pipeline of nine programs runs, after every other app has been closed for it. With one more bash says
`fork: retry` and tries again after 1, 2, 4 and 8 seconds, and whenever one of its children has ended. Then it gives up; a script ends with status 254.

16 scripts (functions, arrays, pipelines, subshells, traps, `wait`, `coproc`, `set -e`, here documents, `select`, `set -m`
with `jobs` and `fg` ...) were compared with the same bash on Linux. What differs comes from the phone:

- `ln`, `ln -s` and `mkfifo` fail: the phone's files have no links and no names for pipes yet.
- `tty` and `stty` are commands of the phone's own shell and no programs, so GNU bash does not find them.
- `kill $$` in a subshell gives `Operation not permitted`, see above.

`htop` shows every app of the phone, its memory and its share of the processors. It needs a terminal and `/proc`, so an image built with this repository's
VioletOS. Ending or stopping a process from there (`F9`) gives `EPERM`.

Two patches in `phone/tools/bash`: `path.patch` makes `/apps/vsh:/bin` the `PATH` of a bash that is given none, and the one that `command -p` uses;
`fork.patch` keeps bash waiting for a place when a child ends meanwhile. bash has no translations. htop is
built without sensors, hwloc, libcap and libnl, for which there is nothing on the phone. The builder image has no autoconf, so
`phone/tools/htop/config.h` is written by hand.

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
| Draws its own screen and reads single keys, unless it is `fx ask` | Pseudo-terminals: *VioletOS* |
| Needs up to three processes for a command: the supervisor, the shell, a program that is not its last | Apps started in advance make room for any new process: *VioletOS* |
| Runs commands with the login shell, which must be bash, zsh or sh, and first asks it for its functions, aliases and options | `/etc/passwd`, `/bin/bash`, and a shell that speaks bash: *this repository* |
| Opens the page to sign in at with `xdg-open` | `/apps/vsh/xdg-open`, which asks the page around the phone: *this repository* |
| Refuses pages at addresses that are not public | One line less in its list, 198.18.0.0/15: `phone/tools/fx/stand-in-addresses.patch` |

The changes to VioletOS are on the branch `unix-tools` of [our fork](https://github.com/xlab/VioletOS), offered to
VioletOS in [pull request 377](https://github.com/Immortal-Protocols/VioletOS/pull/377). This repository pins the branch
`violetos-dev`, which contains it ([architecture.md](architecture.md#other-projects)).

Not possible on the phone yet: links (`ln`) and named pipes (`mkfifo`), and a command that a model asks `fx` to run in a terminal of its own (`tty`):
`fx` answers `pty_unavailable`, and commands without that run.
