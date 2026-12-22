//! The shell as a program: `bash -c COMMAND`, a script, or commands on its
//! input, for programs that start one. /bin/sh and /bin/bash are scripts whose
//! interpreter is this program (scripts/pack.mjs), so their name comes first.

use crate::builtins::ALWAYS;
use crate::history::History;
use crate::job::{Job, Process, know};
use crate::link::Outbox;
use crate::phone;
use crate::shell::{Options, Shell, why};
use crate::streams::{Input, Output, Streams, pipe};
use crate::tty::Tty;
use std::fs::File;
use std::io::Read;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::path::PathBuf;
use std::sync::atomic::{AtomicI32, Ordering::SeqCst};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

pub fn run(arguments: Vec<String>) -> i32 {
    let request = match Request::read(&arguments) {
        Ok(request) => request,
        Err(what) => {
            eprintln!("{}: {what}", arguments[0]);
            return 2;
        }
    };
    let variable = |name| std::env::var(name).ok();
    let size = |name, usual| variable(name).and_then(|text| text.parse().ok()).unwrap_or(usual);
    let term = variable("TERM").unwrap_or("dumb".into());
    let tty = Arc::new(Tty::new(0, Arc::new(Outbox::default()), size("COLUMNS", 80), size("LINES", 24), &term, true));
    let home = variable("HOME").unwrap_or_else(phone::home);
    let mut shell = Shell::new(tty, Arc::new(History::new(PathBuf::new())), &home, std::env::vars());
    if let Ok(folder) = std::env::current_dir() {
        shell.cwd = folder.to_string_lossy().into_owned();
        shell.export("PWD", shell.cwd.clone());
    }
    let job = Job::new();
    pass_signals_on(&job);
    // `kill $$` ends the shell now, not when the signal comes.
    let _known = know(shell.process(), Process::Job(job.clone(), shell.tty.clone()));
    let file = |fd| Arc::new(File::from(unsafe { OwnedFd::from_raw_fd(fd) }));
    let mut io = Streams::new(Input::File(file(0)), Output::File(file(1)), Output::File(file(2)), job.clone());
    let status = request.run(&mut shell, &mut io);
    // What it left in the background goes on without it, as far as that is programs. The rest needs this process.
    drop(io);
    while !job.is_cancelled() && shell.background.lock().unwrap().iter().any(|background| background.job.is_busy()) {
        std::thread::sleep(Duration::from_millis(5));
    }
    status
}

/// Where the commands are.
pub enum Source {
    Command(String),
    File(String),
    Input,
}

/// What a shell is asked for: by a program, by a script's first line, or as `sh`.
pub struct Request {
    pub from: Source,
    /// `$0`, `$1` ...
    arguments: Vec<String>,
    options: Options,
}

impl Request {
    /// What bash is asked. What only matters to a terminal, or names files that
    /// the phone does not have, is accepted and does nothing.
    pub fn read(arguments: &[String]) -> Result<Request, String> {
        let (name, mut rest) = arguments.split_first().ok_or("started without a name")?;
        let mut options = Options::default();
        let (mut command, mut input) = (false, false);
        while let Some((word, after)) = rest.split_first() {
            if matches!(word.as_str(), "--login" | "--noprofile" | "--norc" | "--posix" | "--noediting") {
                rest = after;
                continue;
            }
            if matches!(word.as_str(), "--rcfile" | "--init-file") {
                rest = after.get(1..).ok_or(format!("{word} needs a file"))?;
                continue;
            }
            let on = word.starts_with('-');
            let Some(letters) = word.strip_prefix(['-', '+']) else { break };
            rest = after;
            if matches!(letters, "-" | "") {
                break;
            }
            for letter in letters.chars() {
                match letter {
                    'c' => command = true,
                    's' => input = true,
                    'l' | 'i' => {}
                    // Of `shopt` and `set -o`: the name is the next word.
                    'O' | 'o' => {
                        let (named, after) = rest.split_first().ok_or(format!("{word} needs a name"))?;
                        rest = after;
                        if letter == 'o' {
                            options.name(named, on)?;
                        } else if let Some(option) = options.extra(named) {
                            *option = on;
                        } else if !ALWAYS.contains(&named.as_str()) {
                            return Err(format!("no option {named}"));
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
            Some((file, _)) if !input => Source::File(file.clone()),
            _ => Source::Input,
        };
        let mut arguments = rest.to_vec();
        // Otherwise `$0` is among them.
        if arguments.is_empty() || matches!(from, Source::Input) {
            arguments.insert(0, name.clone());
        }
        Ok(Request { from, arguments, options })
    }

    /// Runs it in a shell that then ends.
    pub fn run(self, shell: &mut Shell, io: &mut Streams) -> i32 {
        (shell.arguments, shell.options) = (self.arguments, self.options);
        match self.from {
            Source::Command(text) => shell.include(&text, io),
            Source::Input => shell.run_input(io),
            Source::File(name) => match std::fs::read(shell.path(&name)) {
                // Of a script it is the first line that has no such byte. More may follow it than commands.
                Ok(text) if !text.split(|&byte| byte == b'\n').next().unwrap_or_default().contains(&0) => shell.include(&String::from_utf8_lossy(&text), io),
                result => {
                    let what = result.map_or_else(|error| why(&error), |_| "is no script".into());
                    shell.complain(io, &format!("{name}: {what}"));
                    return if shell.path(&name).exists() { 126 } else { 127 };
                }
            },
        };
        shell.finish(io)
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
