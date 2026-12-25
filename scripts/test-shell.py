#!/usr/bin/env python3
"""Boots the packed image in the native tinyarm and uses the phone's shell as a
terminal would: what each step expects was printed by the phone itself.

  scripts/test-shell.py --state DIR [--tinyarm FILE] [--idle SECONDS] [--only NAME]...

Needs packs/violetos (scripts/pack.mjs). Every step runs in the same boot.
"""
import sys, time

sys.dont_write_bytecode = True
import native  # noqa: E402

PROMPT = "$ \x1b]133;B\x07"
STEPS = []


def step(function):
    STEPS.append(function)
    return function


def equal(seen, wanted):
    if seen != wanted:
        raise AssertionError(f"wanted {wanted!r}\n  got {seen!r}")


def contains(text, *parts):
    for part in parts:
        if part not in text:
            raise AssertionError(f"no {part!r} in {text!r}")


def run(machine, line, seconds=60):
    status, output = machine.shell.run(line, seconds)
    return status, output.decode(errors="replace")


def session(machine, cols=80, rows=24):
    pane = machine.shell.open(cols=cols, rows=rows)
    pane.expect(PROMPT)
    return pane


def command(pane, line, seconds=60):
    """What a typed command printed, without its echo, and its status."""
    pane.type(line + "\r")
    pane.expect("\x1b]133;C;", seconds)
    pane.expect("\x07")
    output = pane.expect("\x1b]133;D;", seconds).removesuffix("\x1b]133;D;")
    status = int(pane.expect("\x07")[:-1])
    pane.expect(PROMPT)
    return status, output


@step
def built_ins(machine):
    equal(run(machine, "echo hello; echo $((6 * 7"), (2, "the line is not complete\n"))
    equal(run(machine, "echo hello  'from  the' phone"), (0, "hello from  the phone\n"))
    contains(run(machine, "uname -a")[1], "Linux violet", "aarch64")
    contains(run(machine, "ls /apps")[1], "chess\n", "home\n", "vsh\n")
    equal(run(machine, "cat /etc/resolv.conf | head -1"), (0, "nameserver 10.0.0.53\n"))
    equal(run(machine, "ls /apps | grep -E '^(chess|maps|home)$' | sort -r | tr '\\n' ' '"), (0, "maps home chess "))
    equal(run(machine, "false; echo $?; exit 7"), (7, "1\n"))
    equal(run(machine, "nosuch"), (127, "nosuch: not found\n"))
    # VioletOS takes an empty path for the folder of the process, which is / after a program.
    equal(run(machine, "python3 -c 1; cd /tmp; [ -e '' ] || echo none; mkdir '' 2>/dev/null || echo nor made; ls ''"),
          (1, "none\nnor made\nls: : No such file or directory\n"))


@step
def the_phone(machine):
    status, memory = run(machine, "sys memory")
    equal(status, 0)
    contains(memory, "vsh")
    contains(run(machine, "ps")[1], "/apps/home", "/apps/vsh")
    contains(run(machine, "date '+%Y %Z'")[1], str(time.gmtime().tm_year), "P")
    machine.note(f"memory: {memory!r}")


@step
def the_phones_city(machine):
    machine.ask("set", "time.city 0")
    pane = session(machine)
    contains(command(pane, "date +%Z")[1], "P")
    machine.ask("set", "time.city 16")
    equal(command(pane, "date +%Z"), (0, "JST\r\n"))
    equal(command(pane, "TZ=UTC0; date +%Z"), (0, "UTC\r\n"))
    machine.ask("set", "time.city 0")
    pane.close()


@step
def files(machine):
    equal(run(machine, "cd /data/vsh && mkdir -p t && echo one > t/a && cp t/a t/b && mv t/b t/c && cat t/a t/c && ls t && rm -r t && ls -d t"),
          (1, "one\none\na\nc\nls: t: No such file or directory\n"))
    equal(run(machine, "echo x > /tmp/vsh-t && mv /tmp/vsh-t ~/t && cat ~/t; rm ~/t; touch /etc/x"),
          (1, "x\ntouch: /etc/x: Read-only file system\n"))
    equal(run(machine, "sha256sum /apps/chess | wc -c; find /apps -name 'ches*'"), (0, "78\n/apps/chess\n"))


@step
def programs(machine):
    equal(run(machine, "python3 -c 'print(6*7)'"), (0, "42\n"))
    equal(run(machine, "seq 1000 | python3 -c 'import sys; print(sum(map(int, sys.stdin)))' | tr 5 five"), (0, "f00f00\n"))
    equal(run(machine, "python3 -c 'import sys; print(1); sys.stdout.flush(); print(2, file=sys.stderr); sys.exit(3)'"), (3, "1\n2\n"))
    equal(run(machine, "cd /tmp; python3 -c 'import os; print(os.getcwd(), os.environ[\"HOME\"], os.environ[\"COLUMNS\"])'"), (0, "/tmp /data/vsh 80\n"))
    equal(run(machine, "printf '#!/usr/bin/env python3\\nimport sys\\nprint(sys.argv[1:])\\n' > ~/s; ~/s a 'b c'; rm ~/s"), (0, "['a', 'b c']\n"))
    status, output = run(machine, "cp /apps/calculator ~/calculator; ~/calculator; rm ~/calculator")
    contains(output, "no programs from /data")


def from_python(machine, command):
    """What python3 gets from a command that it starts: VioletOS makes room for that process too."""
    return run(machine, f"python3 -c 'import os; os._exit(os.system(\"{command}\") >> 8)'")


@step
def scripts(machine):
    """The shell as programs find it, and the language they expect."""
    equal(run(machine, "/bin/bash --noprofile --norc -c 'echo $0 $1; exit 3' name one"), (3, "name one\n"))
    equal(from_python(machine, "set -u; declare -A m=([a]=1); echo ${m[a]} $((6 * 7)); exit 5"), (5, "1 42\n"))
    equal(run(machine, "set -euo pipefail; f() { local x=${1^^}; echo $x; }; f a | cat; false | true; echo no"), (1, "A\n"))
    equal(run(machine, "exec 3>&1; for i in {1..3}; do [[ $i == 2 ]] || echo $i >&3; done; cat <(echo a) - <<< b"), (0, "1\n3\na\nb\n"))
    equal(run(machine, "f() { f; }; f"), (1, "too many commands within commands\n"))
    # Signals: to a script, to the shell as a process of its own, and to a program.
    equal(run(machine, "sh -c 'trap \"echo ended; exit 3\" TERM; (sleep 0.3; kill $$) & sleep 60; echo no'"), (3, "ended\n"))
    equal(from_python(machine, "trap \\\"echo again\\\" USR1; kill -USR1 $$; echo on; exit 6"), (6, "again\non\n"))
    equal(run(machine, "python3 -c 'import time; time.sleep(60)' & sleep 0.5; kill $!; wait $!; echo $?"), (0, "143\n"))
    equal(run(machine, "[[ é =~ ^.$ ]] && echo aéb | sed 's/a.b/one/' | grep -E '^[[:alpha:]]{3}$'; cd /tmp; mkdir -p d; touch d d/ && rmdir d"), (0, "one\n"))


@step
def tools(machine):
    """The programs of phone/tools, those that are in the image."""
    if run(machine, "which toybox")[0] == 0:
        equal(run(machine, "echo a:b | awk -F: '{print $2}' | sed s/b/c/; seq 2 | xargs -I{} echo n{}"), (0, "c\nn1\nn2\n"))
        # Another program finds them, and an option that the shell's own command does not know goes there.
        equal(from_python(machine, "env ls /apps/vsh/toybox"), (0, "/apps/vsh/toybox\n"))
        equal(run(machine, "date -u -d @0 +%Y"), (0, "1970\n"))
    if run(machine, "which fx")[0] == 0:
        contains(run(machine, "fx --version")[1], "0.")
    if run(machine, "which htop")[0] == 0:
        contains(run(machine, "htop --version")[1], "htop 3.")
    if run(machine, "which bash") == (0, "/apps/vsh/bash\n"):
        equal(run(machine, "bash -c 'x=$(echo 1 | cat); (exit 3); echo $x $? ${BASH_VERSION%%.*}; command -p date -u -d @0 +%Y'"), (0, "1 3 5\n1970\n"))
        # Names mean what the path says.
        equal(run(machine, "for by in '/usr/bin/env bash' /apps/vsh/bash /bin/bash /usr/bin/bash; do printf \"#!$by\\necho \\${BASH_VERSION#*-}\" > /tmp/s; "
                           "chmod +x /tmp/s; /tmp/s; done; rm /tmp/s"), (0, "release\nrelease\nvsh\nvsh\n"))
        # More jobs than the phone has places: a job waits for one.
        output = run(machine, "bash -c 'for i in {1..12}; do (sleep 1; echo $i) & done; wait; echo all'")[1]
        equal(sorted(line for line in output.splitlines() if line.isalnum()), sorted([*map(str, range(1, 13)), "all"]))


@step
def typing(machine):
    pane = session(machine)
    equal(command(pane, "echo ab\x7fc\x1b[D\x1b[D'\x05 d'"), (0, "ac d\r\n"))
    equal(command(pane, "\x1b[A\x01\x1b[1;5C -n\x05"), (0, "ac d\r\n"))
    equal(command(pane, "cat /etc/res\t"), (0, "nameserver 10.0.0.53\r\noptions attempts:2 timeout:2\r\n"))
    pane.type("for i in 1 2; do\r")
    pane.expect("\x1b[?2004h> ")
    equal(command(pane, "echo $i; done"), (0, "1\r\n2\r\n"))
    pane.type("abc\x03")
    pane.expect("^C\r\n")
    pane.expect(PROMPT)
    pane.resize(40, 10)
    pane.expect(PROMPT)
    contains(command(pane, "env | grep TERM; python3 -c 'import shutil; print(*shutil.get_terminal_size())'")[1], "=xterm-256color", "=truecolor", "40 10")
    pane.type("\x04")
    if not pane.wait(lambda pane: pane.status is not None, 10):
        raise AssertionError("^D did not end the pane")


@step
def interrupting(machine):
    pane = session(machine)
    for line, status in (
        ("sleep 60", 130),
        ("python3 -c 'print(\"on\", flush=True)\nwhile 1: pass'", 130),
        # A phone where a signal does not end the call that a program waits in needs a second ^C for these.
        ("python3 -c 'print(\"on\", flush=True); input()'", None),
        ("python3 -c 'import time; print(\"on\", flush=True); time.sleep(60)'", None),
    ):
        pane.type(f"\x1b[200~{line}\x1b[201~\r")
        pane.expect("\x1b]133;C;")
        if "python3" in line:
            pane.expect("on\r\n", 60)
        time.sleep(1)
        started = time.monotonic()
        pane.type("\x03")
        pane.expect("^C")
        if status is None:
            told = b"python3 still runs; ^C again ends it\r\n"
            pane.wait(lambda pane: told in pane.output or b"\x1b]133;D;" in pane.output, 30)
            status = 130
            if told in pane.output:
                pane.type("\x03")
                status = 137
        pane.expect(f"\x1b]133;D;{status}\x07", 30)
        machine.note(f"^C on {line!r}: {time.monotonic() - started:.2f} s")
    pane.type("yes\r")
    pane.wait(lambda pane: len(pane.output) > 300_000, 60)
    pane.type("\x03")
    pane.expect("\x1b]133;D;130\x07", 30)
    pane.expect(PROMPT)
    equal(command(pane, "echo still here"), (0, "still here\r\n"))
    pane.close()
    pane.wait(lambda pane: pane.status is not None, 10)


@step
def terminal_modes(machine):
    pane = session(machine)
    pane.type("python3 -c 'import os; print(\"\\33[?1049h\\33[?25lon\", flush=True); print([input()]); os.kill(os.getpid(), 9)'\r")
    pane.expect("on\r\n", 60)
    pane.type("ha\x0clf\r")
    pane.expect("\x1b[H\x1b[2J")
    pane.expect("lf\r\n['half']\r\n")
    contains(pane.expect(PROMPT), "\x1b[?1049l", "\x1b[?25h", "closed by the phone", "\x1b]133;D;137\x07")
    pane.close()


# The phone's python3 has no termios: stty does that.
KEYS = """import os, signal
signal.signal(signal.SIGWINCH, lambda *_: print(*os.get_terminal_size(), end='.', flush=True))
print(os.ttyname(0), os.ttyname(os.open('/dev/tty', os.O_RDWR)), end='.', flush=True)
while (keys := os.read(0, 99)) != b'q':
    print(keys, end='.', flush=True)
"""


@step
def real_terminals(machine):
    """What programs find in a pane where the phone has /dev/ptmx. Else they have pipes, which the other steps try."""
    pane = session(machine)
    if command(pane, "python3 -c 'import os; print(os.isatty(0), os.isatty(1), os.isatty(2))'")[1] != "True True True\r\n":
        machine.note("programs have no terminal")
        return pane.close()
    name = command(pane, "tty")[1].strip()
    contains(name, "/dev/pts/")
    command(pane, "cat > /tmp/keys << 'END'\r" + KEYS.replace("\n", "\r") + "END")
    pane.type("stty raw -echo; python3 /tmp/keys; echo $?; stty sane\r")
    pane.expect(f"{name} /dev/tty.", 60)
    for keys in ("a", "\x1b[A", "\x03", "\r", "\x1b[1;1R"):
        pane.type(keys)
        pane.expect(f"{keys.encode()}.", 10)
    for cols, rows in ((100, 30), (100, 30), (80, 24)):
        pane.resize(cols, rows)
        pane.expect(f"{cols} {rows}.", 10)
    pane.type("q")
    pane.expect("0\r\n", 10)
    pane.expect(PROMPT)
    # Typed ahead: shown once, and read by whoever reads next.
    pane.type("sleep 2; python3 -c 'print([input()])'\r")
    pane.expect("\x1b]133;C;")
    pane.type("one\recho two\r")
    contains(pane.expect(PROMPT, 60), "one\r\necho two\r\n['one']\r\n")
    contains(pane.expect(PROMPT, 10), "\x07two\r\n")
    pane.type("sleep 2; toybox cat; echo two; cat; echo four\r")
    pane.expect("\x1b]133;C;")
    pane.type("one\r\x04three\r\x04")
    contains(pane.expect(PROMPT, 60), "one\r\nthree\r\none\r\ntwo\r\nthree\r\nfour\r\n")
    # What a line leaves behind gets no keys.
    equal(command(pane, "read x < <(python3 -c 'import time; print(1, flush=True); time.sleep(600)'); echo $x"), (0, "1\r\n"))
    equal(command(pane, "echo here; python3 -c 'print([input()])' <<< there"), (0, "here\r\n['there']\r\n"))
    equal(command(pane, "stty size; stty -echo; stty | tail -1; stty sane; rm /tmp/keys"), (0, "24 80\r\n-echo\r\n"))
    equal(command(pane, "python3 -c 'print(\"a\\nb\")' | cat; python3 -c 'import sys; sys.stdout.write(\"x\" * 5000)' | wc -c"), (0, "a\r\nb\r\n5000\r\n"))
    pane.close()


@step
def job_control(machine):
    """GNU bash in a pane, where the phone has terminals and a signal can stop a program."""
    pane = session(machine)
    probe = "bash -c 'set -m; sleep 9 & kill -STOP $!; sleep 1; jobs; kill -KILL $!' 2>&1"
    if command(pane, "tty")[1] == "not a tty\r\n" or "Stopped" not in command(pane, probe)[1]:
        machine.note("no job control")
        return pane.close()
    # A script of the phone's own shell stops and goes on with what it runs.
    command(pane, "printf '#!/bin/bash\\necho on; /apps/vsh/sleep 2 | cat; echo end\\n' > /tmp/job; chmod +x /tmp/job")
    pane.type("PS1='job% ' bash --norc\r")
    pane.expect("\x07")
    pane.expect("job% ", 60)
    for keys, *shows in (
        ("cat\r", "cat\r\n"),
        ("\x1a", "Stopped", "job% "),
        ("jobs\r", "Stopped", "job% "),
        ("fg\r", "fg\r\n", "cat\r\n"),
        ("a\r", "a\r\n", "a\r\n"),
        ("\x03", "^C", "job% "),
        ("echo $?\r", "130\r\n", "job% "),
        ("/tmp/job\r", "on\r\n"),
        ("\x1a", "Stopped", "job% "),
        ("bg\r", "/tmp/job &", "job% "),
        ("jobs\r", "Running", "job% "),
        ("wait\r", "end\r\n", "job% "),
        ("rm /tmp/job; exit 5\r", "exit\r\n", "\x1b]133;D;5\x07"),
    ):
        pane.type(keys)
        for text in shows:
            pane.expect(text, 20)
        # bash gives a program the terminal a little later than it shows the line.
        time.sleep(0.5)
    pane.expect(PROMPT)
    # A program that the pane's own shell has started does not stop: nothing would continue it.
    pane.type("python3 -c 'print(\"on\", flush=True); print([input()])'\r")
    pane.expect("on\r\n", 60)
    pane.type("\x1aa\r")
    pane.expect("['a']\r\n", 20)
    pane.expect("\x1b]133;D;0\x07", 20)
    pane.close()


@step
def processes(machine):
    """A screen of htop, where the phone has a terminal and /proc."""
    pane = session(machine)
    if command(pane, "tty; [ -e /proc/stat ] && which htop")[0] != 0:
        machine.note("htop has nothing to show")
        return pane.close()
    pane.type("htop\r")
    pane.expect("PID", 60)
    pane.expect("vsh", 20)
    pane.type("q")
    pane.expect("\x1b]133;D;0\x07", 20)
    pane.close()


@step
def python_console(machine):
    pane = session(machine)
    pane.type("python3\r")
    pane.expect(">>> ", 60)
    pane.type("6*7\r")
    pane.expect("42\r\n", 30)
    pane.type("while 1: pass\r\r")
    time.sleep(1)
    pane.type("\x03")
    pane.expect("KeyboardInterrupt", 30)
    pane.expect(">>> ")
    pane.type("7*7\r")
    pane.expect("49\r\n", 30)
    pane.expect(">>> ")
    pane.type("half a li\x03")
    pane.expect("KeyboardInterrupt", 30)
    pane.type("8*8\r")
    pane.expect("64\r\n", 30)
    pane.type("\x04")
    pane.expect("\x1b]133;D;0\x07", 30)
    pane.close()


@step
def two_panes(machine):
    panes = [session(machine) for _ in range(2)]
    loop = "python3 -c 'import time\rfor i in range(20): print(\"{}\", i, flush=True); time.sleep(0.1)'\r"
    for name, pane in zip("ab", panes):
        pane.type(loop.format(name))
    for name, pane in zip("ab", panes):
        pane.expect(f"{name} 3\r\n", 60)
    contains(run(machine, "ps")[1], "python3")
    for name, pane in zip("ab", panes):
        output = pane.expect("\x1b]133;D;0\x07", 60)
        contains(output, f"{name} 19\r\n")
        pane.close()


@step
def closing(machine):
    pane = session(machine)
    pane.type("python3 -c 'import time; time.sleep(60)' & python3 -c 'print(\"on\", flush=True); input()'\r")
    pane.expect("on\r\n", 60)
    contains(run(machine, "ps")[1], "python3")
    pane.close()
    if not pane.wait(lambda pane: pane.status is not None, 10):
        raise AssertionError("no EXIT after CLOSE")
    machine.wait_for("end of its programs", lambda: "python3" not in run(machine, "ps")[1], 10)


@step
def much_output(machine):
    started = time.monotonic()
    status, output = run(machine, "seq 40000", 120)
    equal((status, output.count("\n"), output.endswith("\n39999\n40000\n")), (0, 40000, True))
    machine.note(f"{len(output)} bytes in {time.monotonic() - started:.1f} s")
    equal(run(machine, "cat /etc/lastbook-map.vmap | sha256sum; sha256sum /etc/lastbook-map.vmap", 120)[1].split()[::3][0],
          run(machine, "sha256sum /etc/lastbook-map.vmap")[1].split()[0])


@step
def background(machine):
    pane = session(machine)
    pane.type("python3 -c 'import time; time.sleep(100)' &\r")
    pane.expect(PROMPT)
    contains(command(pane, "jobs")[1], "[1] running")
    pane.type("sleep 1; kill %1; wait\r")
    pane.expect("[1] status 143", 30)
    pane.close()


@step
def the_page_around(machine):
    equal(run(machine, "open calculator"), (0, ""))
    machine.wait_for("calculator in front", lambda: machine.telemetry()[1].endswith("calculator"), 30)
    equal(run(machine, "echo behind an app"), (0, "behind an app\n"))
    equal(run(machine, "home"), (0, ""))
    machine.wait_for("Home in front", lambda: machine.telemetry()[1].endswith("home"), 30)


@step
def web_pages(machine):
    """What the page opens in a browser: from a pane, and for programs, which run xdg-open."""
    site = "https://example.com/"
    program = "python3 -c 'import subprocess, sys; sys.exit(subprocess.run([\"xdg-open\", sys.argv[1]]).returncode)'"
    machine.pages.clear()
    equal(run(machine, f"open '{site}?a=1&b=%20'; xdg-open {site}script"), (0, ""))
    equal(run(machine, f"{program} {site}$(yes a | head -4000 | tr -d '\\n')"), (0, ""))
    equal(run(machine, f"echo $BROWSER; python3 -m webbrowser {site}python")[1].split()[0], "xdg-open")
    # The page answers: this is no app.
    for asks in ("open", program):
        equal(run(machine, f"{asks} /etc"), (1, "open: launch /etc: the phone answered -2\n"))
    equal(run(machine, f"{program} nosuch")[0], 1)
    equal(sorted(machine.pages), sorted(site + path for path in ("?a=1&b=%20", "script", "a" * 4000, "python")))


@step
def idle(machine):
    pane = session(machine)
    pings = machine.shell.pings
    machine.note(f"idle for {machine.idle:.0f} s")
    time.sleep(machine.idle)
    started = time.monotonic()
    equal(command(pane, "echo awake"), (0, "awake\r\n"))
    machine.note(f"answered after {time.monotonic() - started:.2f} s; {machine.shell.pings - pings} pings meanwhile")
    contains(run(machine, "ps")[1], "vsh")
    pane.close()


def main():
    parser = native.arguments(__doc__)
    parser.add_argument("--idle", type=float, default=90)
    parser.add_argument("--only", action="append", default=[])
    args = parser.parse_args()
    machine = native.Machine(args.state, args.bundle, args.tinyarm, args.tinyarm_arg, args.quiet, shell_port=0)
    machine.idle = args.idle
    failed = []
    try:
        machine.wait_home()
        machine.start_shell()
        for step in STEPS:
            if args.only and step.__name__ not in args.only:
                continue
            started = time.monotonic()
            try:
                step(machine)
                machine.note(f"ok      {step.__name__} ({time.monotonic() - started:.1f} s)")
            except (AssertionError, TimeoutError, SystemExit) as error:
                failed.append(step.__name__)
                machine.note(f"FAILED  {step.__name__}: {error}")
    finally:
        machine.stop()
    print(f"{len(failed)} failed: {' '.join(failed)}" if failed else "the shell works")
    sys.exit(bool(failed))


if __name__ == "__main__":
    main()
