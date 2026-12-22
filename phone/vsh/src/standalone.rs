//! The shell as a program: `bash -c COMMAND`, a script, or commands on its
//! input, for programs that start one. /bin/sh and /bin/bash are scripts whose
//! interpreter is this program (scripts/pack.mjs), so their name comes first.

use crate::bytes;
use crate::history::History;
use crate::job::Job;
use crate::link::Outbox;
use crate::phone;
use crate::shell::{Leave, Options, Shell, why};
use crate::streams::{Input, Output, Streams, pipe};
use crate::tty::Tty;
use std::fs::File;
use std::io::{ErrorKind, Read};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::path::PathBuf;
use std::sync::atomic::{AtomicI32, Ordering::SeqCst};
use std::sync::{Arc, OnceLock};

pub fn run(arguments: Vec<String>) -> i32 {
    let request = match Request::read(&arguments) {
        Ok(request) => request,
        Err(what) => {
            eprintln!("{}: {what}", arguments[0]);
            return 2;
        }
    };
    let variable = |name| std::env::var_os(name).map(bytes::from_os);
    let size = |name, usual| variable(name).and_then(|text| text.parse().ok()).unwrap_or(usual);
    let term = variable("TERM").unwrap_or("dumb".into());
    let tty = Arc::new(Tty::new(0, Arc::new(Outbox::default()), size("COLUMNS", 80), size("LINES", 24), &term, true));
    let home = variable("HOME").unwrap_or_else(phone::home);
    let mut shell = Shell::new(tty, Arc::new(History::new(PathBuf::new())), &home, bytes::environment());
    if let Ok(folder) = std::env::current_dir() {
        shell.cwd = bytes::from_os(folder);
        shell.export("PWD", shell.cwd.clone());
    }
    shell.options = request.options;
    shell.arguments = request.arguments;

    let job = Job::new();
    pass_signals_on(&job);
    let file = |fd| Arc::new(File::from(unsafe { OwnedFd::from_raw_fd(fd) }));
    let mut io = Streams::new(Input::File(file(0)), Output::File(file(1)), Output::File(file(2)), job);
    let text = match request.from {
        Source::Command(text) => text,
        Source::File(name) => match std::fs::read(shell.path(&name)).and_then(|text| bytes::script(&text)) {
            Ok(text) => text,
            Err(error) => {
                shell.complain(&io, &format!("{name}: {}", why(&error)));
                return if error.kind() == ErrorKind::NotFound { 127 } else { 126 };
            }
        },
        Source::Input => {
            // All of it is the script, so its commands find their input empty.
            let mut text = Vec::new();
            if let Input::File(file) = std::mem::replace(&mut io.input, Input::Empty) {
                let _ = (&*file).read_to_end(&mut text);
            }
            bytes::decode(&text)
        }
    };
    let status = shell.run_text(&text, &io);
    if let Some(Leave::Exit(status)) = shell.leave { status } else { status }
}

/// Where the commands are.
enum Source {
    Command(String),
    File(String),
    Input,
}

struct Request {
    from: Source,
    /// `$0`, `$1` ...
    arguments: Vec<String>,
    options: Options,
}

impl Request {
    /// What bash is asked. What only matters to a terminal, or names files that
    /// the phone does not have, is accepted and does nothing.
    fn read(arguments: &[String]) -> Result<Request, String> {
        let (name, mut rest) = arguments.split_first().ok_or("started without a name")?;
        let mut options = Options::default();
        let mut command = false;
        while let Some((word, after)) = rest.split_first() {
            if matches!(word.as_str(), "--login" | "--noprofile" | "--norc" | "--posix" | "--noediting") {
                rest = after;
                continue;
            }
            let on = word.starts_with('-');
            let Some(letters) = word.strip_prefix(['-', '+']).filter(|letters| !letters.is_empty()) else { break };
            rest = after;
            if letters == "-" {
                break;
            }
            for letter in letters.chars() {
                match letter {
                    'c' if on => command = true,
                    'l' | 'i' | 's' if on => {}
                    // Of `shopt` and `set -o`: the name is the next word.
                    'O' | 'o' => {
                        let (named, after) = rest.split_first().ok_or(format!("{word} needs a name"))?;
                        rest = after;
                        if letter == 'o' {
                            options.name(named, on)?;
                        }
                    }
                    letter => options.letter(letter, on)?,
                }
            }
        }
        let from = match rest.split_first() {
            Some((text, after)) if command => {
                rest = after;
                Source::Command(text.clone())
            }
            None if command => return Err("-c needs a command".into()),
            Some((file, _)) => Source::File(file.clone()),
            None => Source::Input,
        };
        Ok(Request { from, arguments: if rest.is_empty() { vec![name.clone()] } else { rest.to_vec() }, options })
    }
}

/// Whoever started this ends what it runs with it: the phone has no process
/// groups for that. The second signal ends the shell itself.
fn pass_signals_on(job: &Arc<Job>) {
    static WRITER: AtomicI32 = AtomicI32::new(-1);
    static KEPT: OnceLock<File> = OnceLock::new();
    extern "C" fn caught(signal: i32) {
        unsafe { libc::write(WRITER.load(SeqCst), [signal as u8].as_ptr().cast(), 1) };
    }
    let Ok((mut reader, writer)) = pipe() else { return };
    WRITER.store(KEPT.get_or_init(|| writer).as_raw_fd(), SeqCst);
    let job = job.clone();
    std::thread::spawn(move || {
        let mut signal = [0];
        while reader.read_exact(&mut signal).is_ok() {
            job.signal(signal[0] as i32);
        }
    });
    for signal in [libc::SIGHUP, libc::SIGINT, libc::SIGTERM] {
        let mut action: libc::sigaction = unsafe { std::mem::zeroed() };
        action.sa_sigaction = caught as extern "C" fn(i32) as usize;
        action.sa_flags = libc::SA_RESTART | libc::SA_RESETHAND;
        unsafe { libc::sigaction(signal, &action, std::ptr::null_mut()) };
    }
}
