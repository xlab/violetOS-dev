//! Real programs in a pane, which find a terminal of the system there.

use crate::frame::*;
use crate::link::tests::{PROMPT, Page};
use crate::testing::folder;
use crate::tty::RESET_MODES;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::thread;
use std::time::{Duration, Instant};

/// A pane in a folder with these Python programs.
fn pane(name: &str, programs: &[(&str, &str)]) -> (Page, PathBuf) {
    let folder = folder(name);
    for (name, text) in programs {
        let imports = "import os, sys, time, signal, termios, tty, struct\nsay = lambda text: os.write(1, text.encode())\n";
        std::fs::write(folder.join(name), format!("#!/usr/bin/env python3\n{imports}{text}")).unwrap();
        std::fs::set_permissions(folder.join(name), PermissionsExt::from_mode(0o755)).unwrap();
    }
    let mut page = Page::typed_into("xterm");
    page.run(&format!("cd {}", folder.display()));
    (page, folder)
}

impl Page {
    fn types(&mut self, text: &str) {
        self.send(DATA, 1, text.as_bytes());
    }

    /// Runs a line that goes on, until it shows `last`.
    fn starts(&mut self, line: &str, last: &str) -> String {
        self.types(&format!("{line}\r"));
        let mut seen = String::new();
        loop {
            seen += &self.until(1, last);
            let shown = seen.split_once("\x1b]133;C;").and_then(|(_, line)| line.split_once('\x07'));
            if let Some((_, shown)) = shown.filter(|(_, shown)| !shown.is_empty() || last == "\x07") {
                return shown.to_string();
            }
        }
    }

    /// Reads until all of these have come, each once, and nothing else has.
    fn shows_only(&mut self, parts: &[&str]) {
        let (mut seen, length) = (String::new(), parts.iter().map(|part| part.len()).sum());
        while seen.len() < length {
            seen += &String::from_utf8(self.next(DATA, 1)).unwrap();
        }
        let rest = parts.iter().fold(seen.clone(), |rest, part| rest.replacen(part, "", 1));
        assert_eq!(rest, "", "{seen:?}");
    }

    fn resize(&mut self, cols: u16, rows: u16) {
        self.send(RESIZE, 1, &[cols.to_le_bytes(), rows.to_le_bytes()].concat());
    }
}

/// Whether something is so within ten seconds.
fn soon(is_so: impl Fn() -> bool) -> bool {
    let started = Instant::now();
    while !is_so() && started.elapsed() < Duration::from_secs(10) {
        thread::sleep(Duration::from_millis(10));
    }
    is_so()
}

fn runs(pid: i32) -> bool {
    unsafe { libc::kill(pid, 0) == 0 }
}

/// Takes every key itself, and shows it.
const KEYS: &str = "
before = termios.tcgetattr(0)
tty.setraw(0)
say('on.')
while (keys := os.read(0, 99)) != b'q': say(repr(keys) + '.')
termios.tcsetattr(0, termios.TCSANOW, before)
";

/// Counts the signals that it gets.
const COUNTS: &str = "
count = 0
def heard(number, _):
    global count
    count += 1
    os.write(2, b'%s has %d.' % (sys.argv[1].encode(), count))
signal.signal(signal.SIGINT, heard)
signal.signal(signal.SIGWINCH, heard)
os.write(2, b'%s is on.' % sys.argv[1].encode())
while True: time.sleep(9)
";

#[test]
fn programs_have_a_terminal() {
    let (mut page, _) = pane("pty-terminal", &[(
        "ask",
        "
is_terminal = [os.isatty(end) for end in range(3)]
end = is_terminal.index(True)
print(*is_terminal, os.ttyname(end), *os.get_terminal_size(end), os.getenv('COLUMNS'), os.getenv('LINES'), os.getenv('COLORTERM'), os.getsid(0) == os.getpid())
if sys.platform == 'linux':
    own = os.open('/dev/tty', os.O_RDWR)
    assert os.tcgetpgrp(own) == os.getpid()
",
    )]);
    let name = page.run("tty");
    assert!(name.starts_with("/dev/") && name != "/dev/tty\r\n", "{name:?}");
    let name = name.trim_end();
    assert_eq!(page.run("./ask"), format!("True True True {name} 80 24 None None truecolor True\r\n"));
    // Nothing has no columns.
    page.resize(100, 0);
    assert_eq!(page.run("./ask | cat"), format!("True False True {name} 100 1 None None truecolor True\r\n"));
    assert_eq!(page.run("./ask < ask; test -t 0 && stty size"), format!("False True True {name} 100 1 None None truecolor True\r\n1 100\r\n"));
    assert_eq!(page.run("/bin/echo $'a\\n\\tb'; echo c; /usr/bin/printf d; echo e"), "a\r\n\tb\r\nc\r\nde\r\n");
}

/// Of those that run at the same time, as a pager needs it. On Linux only: elsewhere the first who opens it has it as well.
#[cfg(target_os = "linux")]
#[test]
fn the_last_program_has_the_terminal_for_its_own() {
    let (mut page, folder) = pane("pty-own", &[
        ("first", "say('a')\nos.write(2, b'')\ntime.sleep(0.4)"),
        ("own", "os.read(0, 1)\nos.close(os.open('/dev/tty', os.O_RDWR))\nsay('own.\\n')\nwhile os.read(0, 9): pass"),
    ]);
    page.run("own() { if false; then own; fi; ./own; }; empty() { empty; }; OWN=./own");
    std::fs::write(folder.join("with"), "./own").unwrap();
    for line in [
        "./first | ./own",
        "./first | command ./own",
        "./first | command -p env X=1 ./own",
        "./first | $OWN",
        "./first | own",
        "./first | { :; ./own; }",
        "./first | (./own)",
        "./first | while :; do ./own; break; done",
        "./first | if ./own; then :; fi",
        "./first | case a in a) ./own;; esac",
        "./first | eval ./own",
        "./first | . ./with",
        "./first | sh -c ./own",
        "./first | (exec ./own)",
        "./first | ./own | cat",
        "./first | ./own | { read x; echo $x; }",
        "./own < <(./first)",
        "$OWN < <(./first)",
        "while :; do ./own; break; done < <(./first)",
        "exec 3< <(./first); ./own <&3",
        // And these leave it to the only one.
        "cat < <(./first | ./own)",
        "echo a | ./own | while read x; do echo $x; false && empty; done",
    ] {
        assert_eq!(page.run(line), "own.\r\n", "{line}");
    }
}

#[test]
fn keys_go_to_a_program_that_wants_them() {
    let (mut page, _) = pane("pty-keys", &[("keys", KEYS)]);
    assert_eq!(page.starts("./keys", "on."), "on.");
    for (keys, seen) in [("\x03", "b'\\x03'."), ("\x1b[A", "b'\\x1b[A'."), ("\r", "b'\\r'."), ("\x1a\x04\x1c\x16", "b'\\x1a\\x04\\x1c\\x16'."), ("\x1b[24;80R", "b'\\x1b[24;80R'.")] {
        page.types(keys);
        assert_eq!(page.until(1, "."), seen);
    }
    page.types("q");
    assert_eq!(page.shows(), "\r\n");
    assert_eq!(page.run("cat << . | cat - /dev/null; echo $?\rx\r."), "x\r\n0\r\n");
}

#[test]
fn a_new_size_is_told() {
    let (mut page, _) = pane("pty-size", &[(
        "size",
        "
signal.signal(signal.SIGWINCH, lambda *_: say('%d %d.' % os.get_terminal_size()))
say('on.')
while True: time.sleep(9)
",
    ), ("counts", COUNTS)]);
    page.starts("./size", "on.");
    // Also when it is the same: the page has connected again.
    for (cols, rows, seen) in [(90, 30, "90 30."), (90, 30, "90 30."), (0, 0, "1 1."), (80, 24, "80 24.")] {
        page.resize(cols, rows);
        assert_eq!(page.until(1, "."), seen);
    }
    page.types("\x1c");
    assert!(page.shows().starts_with(&format!("^\\{RESET_MODES}")));
    // To those whose terminal it is not too.
    page.starts("./counts a | ./counts b", "\x07");
    page.shows_only(&["a is on.", "b is on."]);
    page.resize(80, 25);
    let mut seen = String::new();
    while !seen.contains("a has ") || !seen.contains("b has ") {
        seen += &page.until(1, ".");
    }
    page.types("\x1c");
    page.shows();
}

#[test]
fn an_interrupt_comes_once() {
    let (mut page, _) = pane("pty-interrupt", &[("counts", COUNTS)]);
    page.starts("./counts a | ./counts b", "\x07");
    page.shows_only(&["a is on.", "b is on."]);
    for count in 1..5 {
        page.types("\x03");
        page.shows_only(&["^C", &format!("a has {count}."), &format!("b has {count}.")]);
        // Nor is a second one soon after it the end of them.
        thread::sleep(Duration::from_millis([20, 700][count % 2]));
    }
    page.types("\x1c");
    page.shows();
    // One that a signal ends, ends the line.
    page.starts("./counts a; echo no", "on.");
    page.types("\x1c");
    assert!(!page.shows().contains("no"));
    page.starts("/bin/cat; echo no", "\x07");
    page.types("what\r");
    page.until(1, "what\r\nwhat\r\n");
    page.types("\x03");
    assert_eq!(page.shows(), format!("^C{RESET_MODES}\r\n"));
    assert_eq!(page.run("echo $?"), "130\r\n");
}

/// A program that takes ^C or ^\ does not end the line that it is in.
#[test]
fn a_key_that_a_program_takes_is_not_for_the_line() {
    let (mut page, _) = pane("pty-takes", &[(
        "takes",
        "
say = lambda text: os.write(2, text.encode())
for number in (signal.SIGINT, signal.SIGQUIT): signal.signal(number, lambda number, _: say('%d.' % number))
say('on.')
input()
sys.exit(7)
",
    )]);
    for line in ["./takes; echo $?", "(./takes); echo $?", "echo $(./takes; echo $?)", "trap : QUIT; ./takes; echo $?; trap - QUIT"] {
        for (key, shows) in [("\x03", "^C2."), ("\x1c", "^\\3.")] {
            page.starts(line, "on.");
            page.types(key);
            page.until(1, shows);
            page.types("\r");
            assert_eq!(page.shows(), "\r\n7\r\n", "{line}");
        }
    }
    // But one that comes after it does.
    page.starts("./takes; echo two; sleep 60; echo no", "on.");
    page.types("\r");
    page.until(1, "two\r\n");
    page.types("\x1c");
    assert_eq!(page.shows(), "^\\\r\n");
    assert_eq!(page.run("echo $?"), "131\r\n");
}

/// ^Z does not hold up a pane, whose shell could not continue a program, and is no end of it. Nor is another stop.
#[test]
fn a_program_in_front_does_not_stop() {
    let (mut page, _) = pane("pty-stops", &[
        ("line", "say('on.')\nsay('<%s>' % input())"),
        ("stops", "say('on.')\nos.kill(os.getpid(), signal.SIGSTOP)\nsay('and on.')"),
        ("group", "pid = os.fork()\nif pid: os.waitpid(pid, 0)\nelse:\n os.kill(0, signal.SIGSTOP)\n say('and on.')"),
    ]);
    for line in ["./line", "./line | cat", "(./line)", "sh -c ./line", "/bin/bash -c './line; :'"] {
        // macOS takes the terminal away for good when that shell ends.
        if cfg!(target_os = "macos") && line.contains("bash") {
            continue;
        }
        page.starts(line, "on.");
        page.types("\x1a");
        page.until(1, "^Z");
        page.types("a\r");
        assert_eq!(page.shows(), "a\r\n<a>\r\n", "{line}");
    }
    page.starts("sleep 0.3; echo $?", "\x07");
    page.types("\x1a");
    assert!(page.shows().ends_with("0\r\n"));
    for (line, shows) in [("./stops; echo $?", "on.and on.0\r\n"), ("./stops | cat; ./group", "on.and on.and on.\r\n")] {
        assert_eq!(page.run(line), shows, "{line}");
    }
    // What is in the background stays as it is.
    page.run("./stops > shown & until grep -q on shown; do sleep 0.1; done; sleep 0.3");
    assert!(page.run("jobs").contains("running"));
    // More than once: it may come to its stop only now.
    let goes_on = "while kill -CONT $!; do sleep 0.1; done 2> /dev/null; wait $!";
    assert_eq!(page.run(&format!("cat shown; {goes_on}; cat shown; echo")), "on.on.and on.\r\n");
}

/// GNU bash, or another shell with job control, has that in a pane.
#[test]
fn a_shell_in_a_pane_stops_and_continues_its_jobs() {
    let (mut page, _) = pane("pty-jobs", &[("line", "say('on.')\nsay('<%s>.' % input())\ntime.sleep(60)")]);
    page.starts("PS1='% ' bash --norc -i; echo $?", "% ");
    for (keys, shows, last) in [
        ("./line\r", "", "on."),
        ("\x1a", "Stopped", "% "),
        ("jobs\r", "Stopped", "% "),
        ("fg\r", "", "./line\r\n"),
        ("a\r", "", "<a>."),
        ("\x1a", "Stopped", "% "),
        ("bg\r", "./line &", "% "),
        ("jobs\r", "Running", "% "),
        ("fg\r", "", "./line\r\n"),
        ("\x03", "^C", "% "),
        ("echo $?\r", "130\r\n", "% "),
        // The whole shell: the one of the pane lets it go on.
        ("suspend\r", "", "% "),
        ("echo on\r", "on\r\n", "% "),
        // Its echo ends with 7 and a new line too.
        ("exit 7\r", "exit\r\n", "exit\r\n7\r\n"),
    ] {
        page.types(keys);
        let shown = page.until(1, last);
        assert!(shown.contains(shows), "{keys:?}: {shown:?}");
    }
    page.until(1, PROMPT);
}

#[test]
fn what_is_typed_is_neither_lost_nor_doubled() {
    let (mut page, _) = pane("pty-typed", &[
        ("line", "say('<%s>' % input())"),
        ("wait", "say('on.')\ntime.sleep(0.5)"),
        ("lines", "lines = [input() for _ in range(1000)]\nprint([line for at, line in enumerate(lines) if line != '%090d' % at] or 'all')"),
        ("late", "before = termios.tcgetattr(0)\ntty.setraw(0)\nsay('on.')\ntime.sleep(0.5)\nsay(repr(os.read(0, 3)))\ntermios.tcsetattr(0, termios.TCSANOW, before)"),
    ]);
    // Ahead of the program: shown once, and read by it.
    page.starts("echo on.; sleep 0.5; ./line; ./line", "on.\r\n");
    page.types("one\rtw");
    page.until(1, "tw");
    assert_eq!(page.until(1, ">"), "<one>");
    page.types("o\x7fO\r");
    assert_eq!(page.shows(), "o\x08 \x08O\r\n<twO>\r\n");
    // ^L clears the screen where lines are read, and ^V makes a letter of a key.
    page.starts("echo on.; ./line", "on.\r\n");
    page.types("a");
    page.until(1, "a");
    page.types("\x0cb\x16\x03\x16\x0c\r");
    let shown = page.shows();
    assert!(shown.starts_with("\x1b[H\x1b[2J") && shown.ends_with("\r\n<ab\x03\x0c>\r\n"), "{shown:?}");
    // Not read by one program, nor by any: then it is typed for the shell.
    page.starts("./wait; ./line", "on.");
    page.types("a\recho b\rech");
    assert_eq!(page.until(1, "ech"), "a\r\necho b\r\nech");
    assert_eq!(page.until(1, ">"), "<a>");
    page.shows();
    assert_eq!(page.shows(), "b\r\n");
    assert_eq!(page.run("o c"), "c\r\n");
    // By a command of the shell after a program, and beside one.
    page.starts("./wait; read x; echo \"<$x>\"", "on.");
    page.types("d e\r");
    assert_eq!(page.shows(), "d e\r\n<d e>\r\n");
    page.starts("./wait | { read x; read y; echo \"<$x $y>\"; cat; }", "\x07");
    page.types("f\r");
    assert_eq!(page.shows(), "f\r\n<on. >\r\n");
    assert!(page.shows().contains("not found"), "nobody has read this");
    page.starts("cat | ./line", "\x07");
    page.types("g\x7fh\r\x04");
    assert_eq!(page.shows(), "g\x08 \x08h\r\n<h>\r\n");
    // Each ^D ends the input of one, whoever reads.
    for reads in ["cat", "/bin/cat", "cat | cat", "/bin/cat | cat"] {
        page.starts(&format!("sleep 0.3; {reads}; echo one; {reads}; echo two; /bin/cat"), "\x07");
        page.types("a\r\x04b\r\x04c\x04\x04");
        assert_eq!(page.shows(), "a\r\nb\r\nca\r\none\r\nb\r\ntwo\r\nc\r\n", "{reads}");
    }
    // Keys, which were not shown.
    page.starts("./late", "on.");
    page.types("\x1b[Aecho i\r");
    assert_eq!(page.shows(), "'b\\x1b[A'".replace("'b", "b'") + "\r\n");
    assert_eq!(page.shows(), "i\r\n");
    // More than a terminal keeps.
    page.starts("./wait; ./lines", "on.");
    for line in 0..1000 {
        page.types(&format!("{line:090}\r"));
    }
    let shown = page.shows();
    // Linux may show the end of what is typed later than what the program says to it.
    assert!(shown.contains("all"), "{:?}", &shown[shown.len().saturating_sub(2000)..]);
    // The same where the terminal says nothing to it.
    page.run("stty -echo");
    page.starts("sleep 0.5; ./lines", "\x07");
    for line in 0..1000 {
        page.types(&format!("{line:090}\r"));
    }
    assert_eq!(page.shows(), "all\r\n");
}

/// The prompt works, and what is started next gets the keys, though something of a line before goes on.
#[test]
fn what_is_left_of_a_line_gets_no_keys() {
    let (mut page, folder) = pane("pty-left", &[
        ("on", "open('pids', 'a').write('%d\\n' % os.getpid())\nprint('one', flush=True)\nwhile True: time.sleep(9)"),
        ("line", "say('<%s>' % input())"),
        ("keys", KEYS),
    ]);
    for (line, shows) in [
        ("read x < <(./on); echo $x", "one\r\n"),
        ("exec 3< <(./on); read x <&3; echo $x", "one\r\n"),
        ("while read x; do echo $x; break; done < <(./on)", "one\r\n"),
        ("read x < <(./on | cat); echo $x", "one\r\n"),
        // The commands of the shell as well.
        ("read x < <(echo two; read y; echo $y); echo $x", "two\r\n"),
        ("read x < <(echo two; read -s y); echo $x", "two\r\n"),
        ("read x < <(echo two; sleep 0.3; ./line 2> /dev/null); echo $x; sleep 0.1", "two\r\n"),
    ] {
        assert_eq!(page.run(line), shows, "{line}");
        assert_eq!(page.run("echo here"), "here\r\n", "{line}");
        page.starts("./keys", "on.");
        for key in ["a", "\x03"] {
            page.types(key);
            assert_eq!(page.until(1, "."), format!("b'{}'.", key.escape_default().to_string().replace("\\u{3}", "\\x03")), "{line}");
        }
        page.types("q");
        page.shows();
        page.starts("read z; echo \"<$z>\"", "\x07");
        page.types("b\r");
        assert_eq!(page.shows(), "b\r\n<b>\r\n", "{line}");
        page.starts("sleep 60", "\x07");
        page.types("\x03");
        assert_eq!(page.shows(), "^C\r\n", "{line}");
        page.types("no\x03");
        page.until(1, PROMPT);
    }
    // Typed ahead of the end of such a line: it is for the next one.
    page.starts("read x < <(./on); sleep 0.5", "\x07");
    page.types("echo a\recho");
    assert_eq!(page.shows(), "echo a\r\necho\r\n");
    assert_eq!(page.shows(), "a\r\n");
    assert_eq!(page.run(" b"), "b\r\n");
    let left = || std::fs::read_to_string(folder.join("pids")).unwrap().lines().map(|pid| pid.parse().unwrap()).filter(|&pid| runs(pid)).count();
    assert_eq!(left(), 5);
    page.send(CLOSE, 1, &[]);
    page.next(EXIT, 1);
    assert!(soon(|| left() == 0), "they end with the pane");
}

/// Something goes on writing into the pipe that the shell reads, and is no program of the shell.
#[test]
fn what_a_program_leaves_behind_does_not_keep_the_prompt() {
    let folder = folder("pty-writes");
    std::fs::write(folder.join("writes"), "import os\nif os.fork() == 0:\n while True: os.write(1, b'x' * 8192)").unwrap();
    let mut page = Page::typed_into("pipes");
    page.types(&format!("python3 {}/writes; echo no\r", folder.display()));
    page.until(1, "x");
    thread::sleep(Duration::from_millis(100));
    page.types("\x03");
    let mut shown = String::new();
    while !shown.contains("\x1b]133;D;") {
        shown += &page.until(1, "\x07");
    }
    assert!(!shown.contains("no\r\n"));
    page.send(CLOSE, 1, &[]);
    page.next(EXIT, 1);
}

#[test]
fn what_a_shell_does_at_its_end_is_in_front() {
    for (trap, end, keys, shows) in [
        ("read x; echo \"<$x>\"", "exit 3\r", "a\r", "a\r\n<a>\r\n"),
        ("./line; echo $?", "exit 3\r", "a\r", "a\r\n<a>0\r\n"),
        ("sleep 60; echo no", "exit 3\r", "\x03", "^C"),
        ("sleep 60; echo no", "\x04", "\x03", "^C"),
        ("./line < /dev/tty", "\x04", "a\r", "a\r\n<a>"),
    ] {
        let (mut page, _) = pane("pty-end", &[("line", "say('<%s>' % input())")]);
        page.run(&format!("trap '{trap}' EXIT"));
        page.types(end);
        page.until(1, if end == "\x04" { "exit\r\n\x1b[?2004l" } else { "\x1b]133;D;3\x07" });
        thread::sleep(Duration::from_millis(200));
        page.types(keys);
        let shown = page.until(1, shows);
        assert!(!shown.contains("no\r\n"), "{shown:?}");
        page.next(EXIT, 1);
    }
}

#[test]
fn a_program_that_a_signal_ends_leaves_the_terminal_in_order() {
    let (mut page, _) = pane("pty-modes", &[
        ("raw", "tty.setraw(0)\nsay('\\x1b[?25l')\nif len(sys.argv) > 1: os.kill(os.getpid(), int(sys.argv[1]))"),
        ("ask", "print(*[bool(termios.tcgetattr(0)[3] & flag) for flag in (termios.ICANON, termios.ECHO, termios.ISIG)])"),
    ]);
    let in_order = "True True True\r\n";
    assert_eq!(page.run("./ask"), in_order);
    let shown = page.run("./raw 9; ./ask");
    assert!(shown.starts_with(&format!("\x1b[?25l{RESET_MODES}./raw: closed by the phone")) && shown.ends_with(in_order), "{shown:?}");
    assert_eq!(page.run("./raw 15; ./ask"), format!("\x1b[?25l{RESET_MODES}{in_order}"));
    // What one leaves that ends by itself is meant, and the prompt works all the same.
    assert_eq!(page.run("./raw; ./ask"), "\x1b[?25lFalse False False\n\r\n");
    assert_eq!(page.run("echo a\x7fb"), "b\r\n");
    assert_eq!(page.run("./raw 15; ./ask"), format!("\x1b[?25l{RESET_MODES}False False False\n\r\n"));
    page.run("reset");
    assert_eq!(page.run("./ask"), in_order);
    assert_eq!(page.run("stty -echo; ./ask; read x; echo $x; stty sane\r y"), "True False True\r\ny\r\n");
    assert_eq!(page.run("./ask"), in_order);
}

#[test]
fn output_is_all_there_when_the_next_command_runs() {
    let (mut page, _) = pane("pty-output", &[
        ("many", "print('\\n'.join('%06d' % line for line in range(40000)))\nsay('last')"),
        ("dots", "signal.alarm(20)\nwhile True: say('.')"),
    ]);
    let shown = page.run("./many; echo ' line'");
    assert!(shown.ends_with("039999\r\nlast line\r\n") && shown.len() == 40_000 * 8 + 11, "{}", shown.len());
    // Something else writes for ever.
    let shown = page.run("./dots & /bin/echo here; echo there");
    assert!(shown.find("here").unwrap() < shown.find("there").unwrap());
    let shown = page.run("/bin/echo again; kill %1; wait; echo end");
    assert!(shown.contains("again\r\n") && shown.contains("end\r\n"));
    assert_eq!(page.run("echo quiet"), "quiet\r\n");
}

/// What a program writes to its terminal, and the echo of what it reads, goes another way to the pane than what a command of
/// the shell makes of its output.
#[test]
fn a_command_writes_after_what_the_terminal_has() {
    let (mut page, _) = pane("pty-order", &[
        ("lines", "say('on.\\n')\nfor line in iter(input, 'end'): say('<%s>\\n' % line)"),
        ("both", "for at in range(300):\n os.write(2, b'a%d.' % at)\n say('b%d.\\n' % at)\n time.sleep(0.001)"),
    ]);
    for line in ["./lines | cat", "./lines | while read x; do echo \"$x\"; done"] {
        page.starts(line, "on.\r\n");
        // Some with a line behind them that is there to be read.
        for at in 0..60 {
            let ahead = if at % 4 == 0 { "\r" } else { "" };
            page.types(&format!("{at}\r{ahead}"));
            let shown = page.until(1, &if ahead.is_empty() { format!("<{at}>\r\n") } else { "<>\r\n".into() });
            assert!(shown.find(&format!("{at}\r\n")) < shown.find(&format!("<{at}>")), "{line}: {shown:?}");
        }
        page.types("end\r");
        assert_eq!(page.shows(), "end\r\n");
    }
    let shown = page.run("./both | cat");
    assert!((0..300).all(|at| shown.find(&format!("a{at}.")).unwrap() < shown.find(&format!("b{at}.")).unwrap()), "{shown:?}");
}

#[test]
fn the_background_writes_while_a_line_is_edited() {
    let (mut page, folder) = pane("pty-background", &[("later", "time.sleep(0.3)\nprint(os.isatty(0), os.isatty(1))\nopen('done', 'w')\nprint('here')")]);
    page.run("./later &");
    page.types("echo ty");
    assert!(page.until(1, "here\r\n").contains("False True\r\n"));
    assert!(soon(|| folder.join("done").exists()));
    page.types("ped\r");
    assert_eq!(page.shows(), "typed\r\n");
}

#[test]
fn closing_a_pane_hangs_up() {
    let programs = [
        ("polite", "
def heard(number, _):
    open('heard', 'a').write('%d ' % number)
    time.sleep(0.2)
    open('heard', 'a').write('end')
    sys.exit()
signal.signal(signal.SIGHUP, heard)
say('%d.' % os.getpid())
while True: time.sleep(9)
"),
        ("deaf", "signal.signal(signal.SIGHUP, signal.SIG_IGN)\nsay('%d.' % os.getpid())\nwhile True: time.sleep(9)"),
        ("endless", "say('%d.' % os.getpid())\nwhile True: say('x' * 1000)"),
    ];
    let pid = |shown: String| shown.trim_end_matches('.').parse::<i32>().unwrap();
    let (mut page, folder) = pane("pty-closing", &programs);
    let polite = pid(page.starts("./polite", "."));
    page.send(CLOSE, 1, &[]);
    page.next(EXIT, 1);
    assert!(!runs(polite));
    assert_eq!(std::fs::read_to_string(folder.join("heard")).unwrap(), "1 end");

    // One in the background, which the end of the shell reaches too.
    let (mut page, folder) = pane("pty-closing", &programs);
    page.starts("./polite & sleep 60", ".");
    page.send(CLOSE, 1, &[]);
    page.next(EXIT, 1);
    assert!(soon(|| std::fs::read_to_string(folder.join("heard")).is_ok_and(|heard| heard == "1 end")));

    // One that takes no notice, and one that writes what nobody shows.
    let (mut page, _) = pane("pty-closing", &programs);
    let (started, deaf) = (Instant::now(), pid(page.starts("./deaf", ".")));
    page.send(CLOSE, 1, &[]);
    page.next(EXIT, 1);
    assert!(!runs(deaf) && started.elapsed() >= Duration::from_secs(3));
    let (mut page, _) = pane("pty-closing", &programs);
    let started = Instant::now();
    page.types("./endless\r");
    let mut shown = 0;
    while shown + 2 * MAX_PAYLOAD < WINDOW {
        shown += page.next(DATA, 1).len();
    }
    thread::sleep(Duration::from_millis(100));
    page.send(CLOSE, 1, &[]);
    page.next(EXIT, 1);
    assert!(started.elapsed() < Duration::from_secs(3), "the hangup ends it");
}

/// Where the system does not take a terminal away from everybody once the program ends whose it is.
#[cfg(target_os = "linux")]
#[test]
fn one_program_of_a_pipeline_owns_the_terminal() {
    let (mut page, _) = pane("pty-owner", &[(
        "own",
        "
time.sleep(float(sys.argv[2]))
try: end = os.open('/dev/tty', os.O_RDWR)
except OSError: end = -1
os.write(2, ('%s %s\\n' % (sys.argv[1], end >= 0)).encode())
sys.stdin.read()
",
    )]);
    for line in ["./own a 0 < /dev/null | ./own b 0.2", "./own a 0 < /dev/null | cat | ./own b 0.2 | cat"] {
        for _ in 0..3 {
            let shown = page.run(line);
            // Whoever is first.
            assert!(["a False\r\nb True\r\n", "b True\r\na False\r\n"].contains(&shown.as_str()), "{line}: {shown:?}");
        }
    }
    assert_eq!(page.run("./own a 0 < /dev/null; ./own b 0 < /dev/null | cat"), "a True\r\nb True\r\n");
    assert_eq!(page.run("./own a 0 & wait 2> /dev/null"), "a False\r\n");
}

#[test]
fn stty_changes_what_programs_find() {
    let (mut page, _) = pane("pty-stty", &[(
        "ask",
        "
modes = termios.tcgetattr(0)
print(*[name for name in ('ICANON', 'ECHO', 'ISIG') if modes[3] & getattr(termios, name)], modes[6][termios.VINTR], *os.get_terminal_size(0))
",
    )]);
    for (line, shows) in [
        ("stty", "speed 38400 baud;\r\n"),
        ("stty size", "24 80\r\n"),
        ("stty rows 5 cols 6; ./ask; stty size", "ICANON ECHO ISIG b'\\x03' 6 5\r\n5 6\r\n"),
        ("stty -icanon -echo; ./ask; stty", "ISIG b'\\x03' 6 5\r\nspeed 38400 baud;\r\nmin = 1; time = 0;\r\n-icanon -echo\r\n"),
        ("x=$(stty -g < /dev/tty); stty sane intr ^X; ./ask; stty $x; ./ask", "ICANON ECHO ISIG b'\\x18' 6 5\r\nISIG b'\\x03' 6 5\r\n"),
        ("stty raw; ./ask | tr -d '\\r'; stty cooked echo; ./ask", "b'\\x03' 6 5\r\nICANON ECHO ISIG b'\\x03' 6 5\r\n"),
        ("stty size < /dev/null", "stty: the input is no terminal\r\n"),
    ] {
        assert_eq!(page.run(line), shows, "{line}");
    }
    let all = page.run("stty -a");
    assert!(all.starts_with("speed 38400 baud; rows 5; columns 6;\r\nintr = ^C; quit = ^\\; erase = ^?;") && all.contains(" icanon iexten echo "), "{all:?}");
}
