//! The shell as a program, as other programs start it.

use std::ffi::OsStr;
use std::io::{Read, Write};
use std::os::unix::ffi::OsStrExt;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

fn shell(arguments: &[&str]) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_vsh"));
    // The phone puts the script's name first: /bin/bash is `#!/apps/vsh/main`.
    command.arg("/bin/bash").args(arguments).current_dir("/").env("HOME", "/tmp").env("PATH", "/bin:/usr/bin");
    command
}

/// (status, what it wrote to 1, what it wrote to 2)
fn run(arguments: &[&str], input: &str) -> (i32, String, String) {
    let mut child = shell(arguments).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().unwrap();
    let _ = child.stdin.take().unwrap().write_all(input.as_bytes());
    let output = child.wait_with_output().unwrap();
    let text = |bytes| String::from_utf8(bytes).unwrap();
    (output.status.code().unwrap_or(-1), text(output.stdout), text(output.stderr))
}

#[test]
fn a_command_with_its_arguments() {
    let line = "echo $0 $1 $#; pwd; exit 3";
    let expected = (3, "name a 2\n/\n".into(), String::new());
    assert_eq!(run(&["--login", "-O", "expand_aliases", "-c", line, "name", "a", "b"], ""), expected);
    assert_eq!(run(&["--noprofile", "--norc", "-lc", line, "name", "a", "b"], ""), expected);
    assert_eq!(run(&["-c", "echo $0; tr a-z A-Z | cat; nosuch"], "in"), (127, "/bin/bash\nIN".into(), "nosuch: not found\n".into()));
}

#[test]
fn a_script_from_a_file_or_from_the_input() {
    let file = std::env::temp_dir().join(format!("vsh-standalone-{}", std::process::id()));
    std::fs::write(&file, "#!/bin/bash\ncat\necho $1; exit 4\n").unwrap();
    assert_eq!(run(&[file.to_str().unwrap(), "x"], "in "), (4, "in x\n".into(), String::new()));
    std::fs::remove_file(&file).unwrap();
    assert_eq!(run(&[], "echo a; cat; false"), (1, "a\n".into(), String::new()));
    assert_eq!(run(&["/no/file"], "").0, 127);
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
    assert_eq!(run(&["-o", "wrong", "-c", "echo no"], "").1, "");
}

#[test]
fn ending_it_ends_what_it_runs() {
    for line in ["sleep 61", "/bin/sleep 61", "/bin/sleep 61 | cat"] {
        let mut child = shell(&["-c", &format!("echo; {line}; echo no")]).stdout(Stdio::piped()).spawn().unwrap();
        let mut output = child.stdout.take().unwrap();
        output.read_exact(&mut [0]).unwrap();
        std::thread::sleep(Duration::from_millis(100));
        let started = Instant::now();
        unsafe { libc::kill(child.id() as i32, libc::SIGTERM) };
        // The output ends only when nothing holds it any more.
        let mut rest = String::new();
        output.read_to_string(&mut rest).unwrap();
        assert_eq!((child.wait().unwrap().code(), rest.as_str()), (Some(143), ""), "{line}");
        assert!(started.elapsed() < Duration::from_secs(5), "{line}");
    }
}
