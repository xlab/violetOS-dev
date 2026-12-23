# Programs in the phone's image

The phone runs programs built for Linux on AArch64. Its kernel is seL4, but the Open Runtime, a process of VioletOS,
answers Linux's system calls, so no port is needed: a static program either finds the calls it makes or says what is
missing. `phone/tools` holds the recipes of the programs that go into the image beside the shell.

| Tool | What it is | Size (Brotli) |
| --- | --- | --- |
| `fx` | [A coding agent](https://github.com/vercel-labs/fx): files, search, shell, skills, web pages, subagents | 9.0 MB (5.3 MB) |
| `toybox` | [Small commands](https://github.com/landley/toybox) the shell does not have itself: `awk`, `sed`, `bc`, `diff`, `tar` ... | 0.8 MB (0.5 MB) |
| `bash` | [GNU bash](https://www.gnu.org/software/bash/) 5.3 with its own line editing and job control. `/bin/bash` is another shell, see [below](#bash-and-htop) | 1.1 MB (0.5 MB) |
| `htop` | [The processes and what they use](https://github.com/htop-dev/htop) | 0.4 MB (0.2 MB) |

## Add one

Make a folder `phone/tools/NAME` with

- `tool.json`: the version, the git repository, the commit, and the licence files to pass on,
- `build.sh`: builds the sources in the current folder and puts the programs in `$OUT`; they end up in `/apps/vsh`. A
  `#!` script may be there too,
- `*.patch`, if the phone needs any,

then `make tools pack test-shell`. The builder image has Zig 0.17.0 (`zig`) and 0.17.1 (`/opt/zig-0.17.1`), Rust with the
musl target, clang, CMake and Ninja. `zig cc -target aarch64-linux-musl` is a C compiler for the phone.

A library is a recipe too, with an `$OUT` that stays empty: `phone/tools/ncurses` puts its `lib` and `include` beside it. A tool names
it in `tool.json`, `"needs": ["ncurses"]`, and finds it in `$TOOLS/ncurses`. It is built first, and a change of it builds
the tool again. The terminals that ncurses knows are part of the programs, as the phone has no terminfo files; the list is in
its `build.sh`.

`THIRD_PARTY_NOTICES.txt` gets the address, the commit and the licence of each recipe, says whether it has patches, and where the
recipe is. For bash and htop the GPL asks that whoever gets the program can also get its exact source, so they go into the image
only by their recipes.

A program must be

- static, or a static position-independent executable: the phone has no dynamic linker,
- without memory that is both writable and executable, with code and data at least 64 KiB apart
  (`-z max-page-size=65536`), and under 16 MB. `scripts/pack.mjs` checks this.

The archive may grow to 96 MB. Every visitor downloads all of it, so the size with Brotli matters more.

## What a program finds

- **Shell**: `/bin/sh` and `/bin/bash` are the phone's own shell, `phone/vsh`. It takes bash's options and most of its
  language: functions, arrays with numbers or names, `[[ ]]`, `$(( ))`, `${...}`, here documents, `<(...)`, descriptors
  above 2, traps, `declare -n`, `export -f`, `BASH_SOURCE`, `wait -n`, `set -euo pipefail`. It does not know `>(...)`, `<>`,
  `select`, `coproc`, `fg` and extended patterns, and says so. Only commands of the shell itself get descriptors above 2, not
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
- **Commands**: `PATH` is `/bin:/apps/vsh`. Each command of toybox has a file there, which any program can start. The
  shell has `ls`, `grep`, `find`, `xargs` and others built in, as that saves a process; with an option that they do not
  know, the file of the same name runs. `command -v less` gives `/bin/less`, which the shell runs though there is no such file.
- **Network**: programs in `/apps/vsh` have it, with TLS if they bring their own. Programs elsewhere, Python among
  them, do not: VioletOS gives permissions to an app's folder. Names resolve to stand-ins in 198.18.0.0/15; the real
  address is chosen beyond the phone ([network.md](network.md)).
- **Files**: `/data/vsh` is home and stays. `/tmp` does not. Programs run from `/apps`, `/bin` and `/tmp`, not from `/data`.
- **Processes**: twelve for the whole phone, and VioletOS fills eleven with apps it starts in advance. These make room for
  any program that starts. When all twelve are in use, the next one gets `EAGAIN`.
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
  - Each program leads a session of its own, as there is no `fg`, `bg` or `^Z`: nothing on the phone can be stopped and go on later.
    So what a program leaves behind in its own process group ends with it (SIGHUP), unless it was started with `nohup`. A job of the shell itself,
    `COMMAND &`, goes on.
  - In a pipeline `/dev/tty` is there for the last program only, as it is the one that asks for keys: a pager, an editor.
  - When the pane closes, its programs get SIGHUP, and SIGKILL 3 s later if they are still there.

## bash and htop

```sh
/apps/vsh/bash script.sh
```

`/bin/bash`, `/bin/sh` and the panes stay with the phone's own shell, and as `/bin` comes first in `PATH`, `bash` alone means
that one too. GNU bash is there for what the other one does not know, and has its price:

| In ms, with TinyARM built for a Mac, not for the page | GNU bash | The phone's shell |
| --- | --- | --- |
| `( : )`, `$(:)` | 50 to 60 | 4 |
| Pipeline of three built-in commands | 140 | 17 |
| A program, or `$(program)` | 150 | 110 to 120 |
| Pipeline of three programs | 340 | 250 |
| `while read` over a pipe of 1000 lines, 4 KB | 2000 | 1500 |

A subshell of GNU bash is a process, with a copy of its memory, and takes one of the twelve. Home, the panes' shell and bash
itself have three of them. So a pipeline of nine programs runs, after every other app has been closed for it. With one more bash says
`fork: retry`, waits 1, 2, 4 and 8 seconds for a place, and then gives up; a script ends with status 254.

Of 16 scripts (functions, arrays, pipelines, subshells, traps, `wait`, `coproc`, `set -e`, here documents, `select`, `set -m`
with `jobs` and `fg` ...) nine print the same on the phone as on Linux. The other seven differ because of the phone:

- `<(...)` and `>(...)` do not work, as there is no `/dev/fd`. Nor do programs find `/dev/stdin`. bash itself knows
  `/dev/stdin`, `/dev/stdout` and `/dev/stderr` after `<` and `>`.
- `umask` changes nothing, and `mkfifo` and `ln -s` fail. `touch`, which is toybox's here, makes no new file and does not say so.
- Nothing stops a process: `kill -STOP` and `bg` have no effect.

Of `htop` only `--version` and `--help` work: it needs `/proc/stat`, `/proc/meminfo` and the list of processes in `/proc`. Both need a
terminal for the rest. Line editing, completion, `^Z` and htop's screens have been tried on Linux, with the same files.

`phone/tools/bash/path.patch` makes `/bin:/apps/vsh` the `PATH` of a bash that is given none. bash has no translations. htop is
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
| Needs up to three processes for a command: the supervisor, the shell, a program that is not its last | Apps started in advance make room for any new process: *VioletOS* |
| Runs commands with the login shell, which must be bash, zsh or sh, and first asks it for its functions, aliases and options | `/etc/passwd`, `/bin/bash`, and a shell that speaks bash: *this repository* |
| Refuses pages at addresses that are not public | One line less in its list, 198.18.0.0/15: `phone/tools/fx/stand-in-addresses.patch` |

The changes to VioletOS are on the branch `unix-tools` of [our fork](https://github.com/xlab/VioletOS), which this repository
pins until [pull request 377](https://github.com/Immortal-Protocols/VioletOS/pull/377) is in VioletOS itself.

The interactive `fx` needs an image with `/dev/ptmx` too. Not possible on the phone yet: links (`ln`), and seeing other apps' processes.
