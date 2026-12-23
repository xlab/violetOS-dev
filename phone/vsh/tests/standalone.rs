//! The shell as a program, as other programs start it.

use std::ffi::OsStr;
use std::io::{Read, Write};
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::os::unix::ffi::OsStrExt;
use std::process::{Command, ExitStatus, Stdio};
use std::time::{Duration, Instant};

fn shell(arguments: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_vsh"));
    // The phone puts the script's name first: /bin/bash is `#!/apps/vsh/main`.
    command.arg("/bin/bash").args(arguments).current_dir("/").env("HOME", "/tmp").env("PATH", "/bin:/usr/bin");
    command
}

/// `-15` when SIGTERM ended it.
fn status(status: ExitStatus) -> i32 {
    status.code().unwrap_or_else(|| -status.signal().unwrap())
}

/// (status, what it wrote to 1, what it wrote to 2)
fn run(arguments: &[&str], input: &str) -> (i32, String, String) {
    let mut child = shell(arguments).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    let _ = child.stdin.take().unwrap().write_all(input.as_bytes());
    let output = child.wait_with_output().unwrap();
    let text = |bytes| String::from_utf8(bytes).unwrap();
    (status(output.status), text(output.stdout), text(output.stderr))
}

#[test]
fn a_command_with_its_arguments() {
    let line = "echo $0 $1 $#; pwd; exit 3";
    let expected = (3, "name a 2\n/\n".into(), String::new());
    assert_eq!(run(&["--login", "-O", "expand_aliases", "-c", line, "name", "a", "b"], ""), expected);
    assert_eq!(run(&["--noprofile", "--norc", "-lc", line, "name", "a", "b"], ""), expected);
    assert_eq!(run(&["-c", "echo $0; tr a-z A-Z | cat; nosuch"], "in"), (127, "/bin/bash\nIN".into(), "nosuch: not found\n".into()));
    let (status, about, _) = run(&["--version"], "");
    assert!(status == 0 && about.lines().next().is_some_and(|line| line.contains(" version 5.")), "{about}");
}

#[test]
fn a_script_from_a_file_or_from_the_input() {
    let file = std::env::temp_dir().join(format!("vsh-standalone-{}", std::process::id()));
    std::fs::write(&file, "#!/bin/bash\ncat\necho $1; exit 4\n").unwrap();
    assert_eq!(run(&[file.to_str().unwrap(), "x"], "in "), (4, "in x\n".into(), String::new()));
    std::fs::remove_file(&file).unwrap();
    assert_eq!(run(&[], "echo a; cat; false"), (1, "a\n".into(), String::new()));
    assert_eq!(run(&["-es", "x", "y"], "echo $1 $#\n/bin/cat\nin\n"), (0, "x 2\nin\n".into(), String::new()));
    assert_eq!(run(&[], "/usr/bin/true\necho a\nexit 4\nfi"), (4, "a\n".into(), String::new()));
    assert_eq!(run(&["/no/file"], "").0, 127);
}

/// Its threads end with it, so it stays until its subshells are done, but not for programs.
#[test]
fn what_it_leaves_in_the_background() {
    let file = std::env::temp_dir().join(format!("vsh-standalone-{}-left", std::process::id()));
    let name = file.to_str().unwrap();
    for line in ["/usr/bin/touch \"$1\" &", "/bin/sleep 0 && /usr/bin/touch \"$1\" &", "cat > \"$1\" <<< a & exit", "f() { sleep 0.1; > \"$1\"; }; f \"$1\" & exit 0"] {
        assert_eq!(run(&["-c", line, "sh", name], ""), (0, String::new(), String::new()), "{line}");
        let started = Instant::now();
        while std::fs::remove_file(&file).is_err() {
            assert!(started.elapsed() < Duration::from_secs(5), "{line}");
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    assert_eq!(run(&["-c", "(sleep 0.2; echo late) & echo left; exit 3"], ""), (3, "left\nlate\n".into(), String::new()));
    let started = Instant::now();
    for line in ["cd / && /bin/sleep 60 > /dev/null 2>&1 & echo $!", "(cd /; X=$(/bin/echo) exec /bin/sleep 60) > /dev/null 2>&1 & echo $!; sleep 60 2> /dev/null > /dev/null &"] {
        let (status, pid, _) = run(&["-c", line], "");
        assert_eq!((status, unsafe { libc::kill(pid.trim().parse().unwrap(), libc::SIGTERM) }), (0, 0), "{line}");
    }
    assert!(started.elapsed() < Duration::from_secs(30));
}

#[test]
fn it_ends_when_nobody_reads_what_it_writes() {
    let mut child = shell(&["-c", "while true; do echo a; done"]).stdout(Stdio::piped()).spawn().unwrap();
    child.stdout.take().unwrap().read_exact(&mut [0]).unwrap();
    assert_eq!(status(child.wait().unwrap()), -13);
}

#[test]
fn a_script_that_is_not_utf8() {
    let file = std::env::temp_dir().join(format!("vsh-bytes-{}", std::process::id()));
    let name = file.to_str().unwrap();
    // As an installer has it: its payload is no script.
    std::fs::write(&file, b"#!/bin/bash\n# Andr\xe9\necho \"\xe9$X$1\" | xxd\ntail -n +6 $0 | xxd\nexit 3\n\0\xff'`((\n").unwrap();
    let output = shell(&[name]).arg(OsStr::from_bytes(b"\xe7")).env("X", OsStr::from_bytes(b"\xe8")).output().unwrap();
    assert_eq!((output.status.code(), String::from_utf8_lossy(&output.stderr).as_ref()), (Some(3), ""));
    let expected = "00000000: e9e8 e70a                                ....\n00000000: 00ff 2760 2828 0a                        ..'`((.\n";
    assert_eq!(String::from_utf8_lossy(&output.stdout), expected);
    assert_eq!(run(&["-c", &format!("sh {name} | head -n 1; echo $?")], "").1, "00000000: e90a                                     ..\n0\n");
    std::fs::write(&file, b"\x7fELF\0\necho no\n").unwrap();
    assert_eq!(run(&[name], ""), (126, String::new(), format!("{name}: is not a script\n")));
    std::fs::remove_file(&file).unwrap();
}

#[test]
fn what_it_does_not_understand() {
    assert_eq!(run(&["-c"], "").0, 2);
    assert_eq!(run(&["--wrong"], "").0, 2);
    assert_eq!(run(&["-O", "wrong", "-c", "echo no"], "").0, 2);
    assert_eq!(run(&["-o", "wrong", "-c", "echo no"], "").1, "");
}

#[test]
fn it_ends_itself() {
    assert_eq!(run(&["-c", "trap 'echo bye' EXIT; kill $$; echo no"], ""), (-15, "bye\n".into(), String::new()));
    // With all that it has started: `kill 0` is for its process group, so it gets one of its own.
    let mut child = shell(&["-c", "/bin/sh -c 'sleep 61 & sleep 61' & sleep 0.2; kill 0; echo no"]).process_group(0).stdout(Stdio::piped()).spawn().unwrap();
    let mut output = String::new();
    child.stdout.take().unwrap().read_to_string(&mut output).unwrap();
    assert_eq!((status(child.wait().unwrap()), output.as_str()), (-15, ""));
}

#[test]
fn exec_puts_a_program_in_its_place() {
    let (status, text, _) = run(&["-c", "trap 'echo no' EXIT; cd /usr; echo $$; X=1 exec /bin/sh -c 'echo $$; echo $PWD$X; exit 3'"], "");
    let lines: Vec<&str> = text.lines().collect();
    assert!(status == 3 && lines.len() == 3 && lines[0] == lines[1] && lines[2] == "/usr1", "{text}");
    assert_eq!(run(&["-c", "exec cat < <(sleep 0.1; echo a)"], "").1, "a\n");
}

/// As bash does it, the last program of `-c` takes the shell's place: a signal for that PID finds it, and it needs one
/// process less. Not when the shell has something left to do.
#[test]
fn the_last_program_of_a_command() {
    let same = |line: &str| {
        let (status, text, _) = run(&["-c", line], "");
        let lines: Vec<&str> = text.lines().collect();
        assert!(status == 3 && lines.len() == 2, "{line}: {status} {text}");
        lines[0] == lines[1]
    };
    let program = "/bin/sh -c 'echo $$; exit 3'";
    for line in ["{}", "true && {}", "env A=1 {}", "exec env A=1 {}", "A=1 {} 2> /dev/null", "f() { exec {}; }; f"] {
        assert!(same(&format!("echo $$; {}", line.replace("{}", program))), "{line}");
    }
    for line in ["{}; exit $?", "{} || exit 3", "trap : EXIT; {}", "set -o pipefail; {} | cat", "({}); (exit 3)", "/bin/sleep 0.1 | (sleep 0.05; exit 3) & {}; exit 3", "f() { {}; }; f", "if true; then {}; fi", "eval '/bin/sh -c \"echo \\$\\$; exit 3\"'"] {
        assert!(!same(&format!("echo $$; {}", line.replace("{}", program))), "{line}");
    }
}

/// The last command is not the end when its traps come after it, or another arm of its `case`.
#[test]
fn what_comes_after_the_last_command() {
    let log = std::env::temp_dir().join(format!("vsh-standalone-{}-log", std::process::id()));
    for (line, expected) in [
        ("case x in x) /bin/echo a ;;& *) /bin/echo b;; esac", "a\nb\n"),
        ("case x in x) echo a > \"$1\" ;& y) echo b;; esac", "b\n"),
        ("case x in x) echo a > \"$1\" ;;& *) echo b;; esac & wait", "b\n"),
        ("trap 'echo failed' ERR; f() { /usr/bin/false; }; main() { f; }; main", "failed\n"),
        ("trap 'echo failed' ERR; f() { /usr/bin/false > \"$1\"; }; f \"$1\"", "failed\n"),
        ("main() { trap 'echo tidy' EXIT; /bin/echo work; }; main > \"$1\"", "tidy\n"),
        ("{ trap 'echo tidy' EXIT; /bin/echo work; } > \"$1\"", "tidy\n"),
        ("eval 'trap \"echo tidy\" EXIT; /bin/echo work' > \"$1\"", "tidy\n"),
        ("trap 'echo tidy' EXIT > /dev/null", "tidy\n"),
        // The system finds only then that it cannot run it.
        ("printf 'x\\0' > \"$1\"; trap 'echo tidy' EXIT; exec \"$1\" > /dev/null", "tidy\n"),
        // What nobody reads ends the program that `env` stands for, not the shell.
        ("{ { env echo a; sleep 0.1; env echo a; echo $? >&3; } | head -n 1 > /dev/null; } 3>&1", "141\n"),
    ] {
        assert_eq!(run(&["-c", line, "sh", log.to_str().unwrap()], "").1, expected, "{line}");
    }
    std::fs::remove_file(&log).unwrap();
}

/// A shell that calls itself more often than any script does. Whatever is on the stack of each call counts.
#[test]
fn a_function_that_calls_itself() {
    let depth = if cfg!(debug_assertions) { 400 } else { 1500 };
    let line = format!("f() {{ [ $1 -eq 0 ] && {{ echo bottom; return; }}; f $(($1 - 1)); }}; f {depth}");
    assert_eq!(run(&["-c", &line], ""), (0, "bottom\n".into(), String::new()));
}

/// It is one for the whole process, so whoever changes it for itself puts it back.
#[test]
fn a_umask_of_ones_own() {
    let folder = std::env::temp_dir().join(format!("vsh-standalone-{}-umask", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    let line = "cd \"$1\"; umask 022; (umask 077; > a); > b; sh -c 'umask 077; > c'; x=$(umask 077); > d; umask 077; > e; ls -l | grep -o '^-[rwx-]*'; umask u=rwx,g=rx,o=; umask; umask g=u,o+r-x; umask";
    assert_eq!(run(&["-c", line, "sh", folder.to_str().unwrap()], "").1, "-rw-------\n-rw-r--r--\n-rw-------\n-rw-r--r--\n-rw-------\n0027\n0003\n");
    std::fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn ending_it_ends_what_it_runs() {
    for line in ["sleep 61", "/bin/sleep 61", "/bin/sleep 61 | cat", "cat", "read x"] {
        // Its input stays open and says nothing.
        let mut child = shell(&["-c", &format!("echo; {line}; echo no")]).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let mut output = child.stdout.take().unwrap();
        output.read_exact(&mut [0]).unwrap();
        std::thread::sleep(Duration::from_millis(100));
        let started = Instant::now();
        unsafe { libc::kill(child.id() as i32, libc::SIGTERM) };
        // The output ends only when nothing holds it any more.
        let mut rest = String::new();
        output.read_to_string(&mut rest).unwrap();
        assert_eq!((status(child.wait().unwrap()), rest.as_str()), (-15, ""), "{line}");
        assert!(started.elapsed() < Duration::from_secs(5), "{line}");
    }
}

/// As ^C in a terminal does, or whoever ends all that it has started: each gets it once, and nothing follows.
#[test]
fn a_signal_for_the_whole_group() {
    let nested = format!("{} /bin/bash -c 'trap \"sleep 0.2; echo inner\" EXIT; echo; /bin/sleep 61; echo no'; echo no", env!("CARGO_BIN_EXE_vsh"));
    for (line, expected) in [
        ("echo; /bin/sleep 61 || echo no; echo no", (-15, "")),
        ("trap 'echo outer; exit 3' TERM; echo; /bin/sleep 61; echo no", (3, "outer\n")),
        ("set -e; trap 'echo on' TERM; echo; /bin/sleep 61; echo no", (143, "on\n")),
        ("trap 'echo outer; exit 3' TERM; (trap 'echo inner; exit 4' TERM; echo; /bin/sleep 61); echo no", (3, "inner\nouter\n")),
        (&nested, (-15, "inner\n")),
    ] {
        let mut child = shell(&["-c", line]).process_group(0).stdout(Stdio::piped()).spawn().unwrap();
        let mut output = child.stdout.take().unwrap();
        output.read_exact(&mut [0]).unwrap();
        std::thread::sleep(Duration::from_millis(100));
        unsafe { libc::kill(-(child.id() as i32), libc::SIGTERM) };
        let mut rest = String::new();
        output.read_to_string(&mut rest).unwrap();
        assert_eq!((status(child.wait().unwrap()), rest.as_str()), expected, "{line}");
    }
}

/// A ^C in the same way, and TERM for the shell alone, as `Popen.terminate` sends it.
#[test]
fn signals_and_what_goes_on() {
    let own = |line: &str| format!("{line}; echo no");
    // Tidies up for a while, and says how often it was told to end.
    let program = "/bin/sh -c 'trap \"n=x\\$n\" INT TERM; echo; while [ -z \"$n\" ]; do sleep 0.01; done; sleep 1.2; echo $n'";
    for (line, signal, group, expected) in [
        // `trap ''` keeps a ^C from a step, and the script goes on after it.
        ("trap 'echo bye' EXIT; echo; (trap '' INT; sleep 0.3; echo step); echo after".to_string(), libc::SIGINT, true, (0, "step\nafter\nbye\n")),
        (format!("trap 'echo bye' EXIT; {program}; echo after"), libc::SIGINT, true, (0, "x\nafter\nbye\n")),
        // A job that a trap starts can be stopped: `(sleep 10; kill -9 $child) &`
        ("trap '(sleep 60; echo no) & kill $!; wait $!; echo $?; exit' TERM; echo; sleep 61".to_string(), libc::SIGTERM, false, (143, "143\n")),
        // What its trap stops by its PID is not a sign that everything is to stop.
        ("(/bin/sh -c 'echo $$ >&2; exec sleep 61' 2> $TMPDIR/vsh-pid-$PPID; echo over $?) & trap 'sleep 0.1; kill $(cat $TMPDIR/vsh-pid-$PPID); rm $TMPDIR/vsh-pid-$PPID; wait; exit 0' TERM; echo; sleep 61".to_string(), libc::SIGTERM, false, (0, "over 143\n")),
        ("trap 'echo t' TERM; echo; sleep 61 && echo slept || echo cut $?".to_string(), libc::SIGTERM, true, (0, "t\ncut 143\n")),
        // Its own `cat` ends as the program beside it does.
        ("trap 'echo t' TERM; echo; { /bin/sleep 0.4; echo no; } | cat; echo cut $?".to_string(), libc::SIGTERM, true, (0, "t\ncut 143\n")),
        ("trap 'echo t' HUP; echo; sleep 0.4 && echo slept".to_string(), libc::SIGHUP, false, (0, "t\nslept\n")),
        // Nobody stops what the shell has left in this process.
        ("(while :; do sleep 0.1; done) & trap 'exit 2' TERM; echo; sleep 61".to_string(), libc::SIGTERM, true, (2, "")),
        (own("echo; (cat; echo no)"), libc::SIGTERM, false, (-15, "")),
    ] {
        let mut child = shell(&["-c", &line]).env("TMPDIR", std::env::temp_dir()).process_group(0).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let mut output = child.stdout.take().unwrap();
        output.read_exact(&mut [0]).unwrap();
        std::thread::sleep(Duration::from_millis(100));
        let started = Instant::now();
        unsafe { libc::kill(if group { -(child.id() as i32) } else { child.id() as i32 }, signal) };
        let mut rest = String::new();
        output.read_to_string(&mut rest).unwrap();
        assert_eq!((status(child.wait().unwrap()), rest.as_str()), expected, "{line}");
        assert!(started.elapsed() < Duration::from_secs(5), "{line}");
    }
}

/// A trap takes the signal each time it comes. One that is ignored is so by the programs too.
#[test]
fn traps_for_signals_from_outside() {
    let line = "trap 'echo $n; n=$((n + 1)); [ $n -lt 3 ] || exit 7' TERM USR1; n=0; echo; while :; do sleep 61; done";
    for signal in [libc::SIGTERM, libc::SIGUSR1] {
        let mut child = shell(&["-c", line]).stdout(Stdio::piped()).spawn().unwrap();
        let mut output = child.stdout.take().unwrap();
        output.read_exact(&mut [0]).unwrap();
        for n in [b"0\n", b"1\n", b"2\n"] {
            std::thread::sleep(Duration::from_millis(30));
            unsafe { libc::kill(child.id() as i32, signal) };
            let mut shown = [0; 2];
            output.read_exact(&mut shown).unwrap();
            assert_eq!(&shown, n, "{signal}");
        }
        assert_eq!(status(child.wait().unwrap()), 7);
    }
    let line = "trap '' HUP TERM; /bin/sh -c 'kill -HUP $$; kill -TERM $$; echo on'; kill -TERM $$; echo $?; trap - HUP; kill -HUP $$; echo no";
    assert_eq!(run(&["-c", line], ""), (-1, "on\n0\n".into(), String::new()));
}

/// As from another shell, or from itself: `export -f f; xargs bash -c 'f'`.
#[test]
fn functions_from_the_environment() {
    let output = shell(&["-c", "f; g; /usr/bin/env | grep ^BASH_FUNC"]).env("BASH_FUNC_f%%", "() {  echo in $1\n}").env("BASH_FUNC_g%%", "() { :; }; echo no").output().unwrap();
    assert_eq!(String::from_utf8_lossy(&output.stdout), "in\nBASH_FUNC_f%%=() {  echo in $1\n");
}

/// What it shows on a terminal of its own, where `typed` is typed once it has asked for something with "? ".
fn on_a_terminal(line: &str, typed: &str) -> String {
    let around = "
import os, pty, sys
pid, end = pty.fork()
if pid == 0: os.execv(sys.argv[2], sys.argv[2:])
shown, typed = b'', sys.argv[1].encode()
while True:
    try: more = os.read(end, 999)
    except OSError: more = b''
    if not more: break
    shown += more
    if typed and b'? ' in shown: typed = typed[os.write(end, typed):]
sys.stdout.buffer.write(shown)
os.waitpid(pid, 0)
";
    let shell = env!("CARGO_BIN_EXE_vsh");
    let output = Command::new("python3").args(["-c", around, typed, shell, "/bin/bash", "-c", line]).env_remove("COLUMNS").env_remove("LINES").output().unwrap();
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn a_terminal_of_its_own() {
    let seen = on_a_terminal("test -t 0 && test -t 1 && tty; tty < /dev/null; stty rows 7 cols 50; stty size; /usr/bin/env | grep -c COLUMNS", "");
    let (name, rest) = seen.split_once("\r\n").unwrap();
    assert!(name.starts_with("/dev/") && name != "/dev/tty", "{seen:?}");
    assert_eq!(rest, "not a tty\r\n7 50\r\n0\r\n");
    assert_eq!(on_a_terminal("read -p 'Who? ' name; echo \"I am $name\"", "me\r"), "Who? me\r\nI am me\r\n");
    assert_eq!(on_a_terminal("read -s -p 'Password? ' word; echo; echo ${#word}; stty -a | grep -c ' echo '", "secret\r"), "Password? \r\n6\r\n1\r\n");
    assert!(on_a_terminal("cd /; ls -d bin", "").contains("\x1b["), "colours");
}
