//! The shell as a program: `bash -c COMMAND`, a script, or commands on its
//! input, for programs that start one. /bin/sh and /bin/bash are scripts whose
//! interpreter is this program (scripts/pack.mjs), so their name comes first.

use crate::bytes;
use crate::history::History;
use crate::job::{Job, Process, know};
use crate::link::Outbox;
use crate::phone;
use crate::shell::variables::BASH_VERSION;
use crate::shell::{Frame, Options, Shell, why};
use crate::signals;
use crate::streams::{Input, Output, Streams};
use crate::tty::Tty;
use std::fs::File;
use std::os::fd::{FromRawFd, OwnedFd};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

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
    let job = Job::new();
    let ignored = signals::begin(&job, &shell.tty);
    shell.traps.signals.extend(ignored.into_iter().map(|signal| (signal, String::new())));
    shell.changed_traps(&job);
    // `kill $$` ends the shell now, not when the signal comes.
    let _known = know(shell.process(), Process::Job(job.clone(), shell.tty.clone()));
    let file = |fd| Arc::new(File::from(unsafe { OwnedFd::from_raw_fd(fd) }));
    let mut io = Streams::new(Input::File(file(0)), Output::File(file(1)), Output::File(file(2)), job.clone());
    if matches!(request.from, Source::Command(_)) {
        shell.is_the_end();
    }
    let status = request.run(&mut shell, &mut io);
    // Whoever ended it from outside means what it has left here too, such as `while :; do echo .; sleep 1; done &`.
    if let Some(signal) = shell.ended_for.filter(|&signal| signals::is_from_outside(signal)) {
        for background in shell.background.lock().unwrap().iter().filter(|background| background.job.is_busy()) {
            background.job.hear_all(signal, signals::heard());
        }
    }
    // What it left in the background goes on without it, as far as that is programs. The rest needs this process.
    drop(io);
    while !job.is_cancelled() && shell.background.lock().unwrap().iter().any(|background| background.job.is_busy()) {
        std::thread::sleep(Duration::from_millis(5));
    }
    if let Some(signal) = job.ended_by().filter(|signal| status == 128 + signal) {
        signals::end_by(signal);
    }
    status
}

/// Where the commands are.
pub enum Source {
    Command(String),
    File(String),
    Input,
    /// `--version`
    About,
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
        // As bash does it: only under this name do aliases mean something in a script.
        let expand_aliases = matches!(name.rsplit('/').next(), Some("sh" | "ash" | "dash"));
        let mut options = Options { expand_aliases, ..Options::default() };
        let (mut command, mut input) = (false, false);
        while let Some((word, after)) = rest.split_first() {
            if matches!(word.as_str(), "--login" | "--noprofile" | "--norc" | "--posix" | "--noediting") {
                rest = after;
                continue;
            }
            if matches!(word.as_str(), "--version" | "--help") {
                return Ok(Request { from: Source::About, arguments: vec![name.clone()], options });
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
                        } else {
                            options.turn(named, on)?;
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
        shell.count_level();
        shell.given = matches!(self.from, Source::Command(_));
        // Not another name, or a script would think that somebody reads it with `source`.
        shell.last_word = shell.arguments[0].clone();
        match self.from {
            Source::Command(text) => shell.include(&text, io),
            Source::Input => shell.run_input(io),
            Source::About => {
                let name = &shell.arguments[0];
                let text = format!("vsh, the shell of this phone, version {BASH_VERSION}: it takes the language and the options of bash\n{name} [OPTIONS] [-c COMMAND | FILE] [ARGUMENT]...\n");
                return io.out.write(text.as_bytes(), Some(&io.job)).is_err() as i32;
            }
            Source::File(name) => match std::fs::read(shell.path(&name)).and_then(|text| bytes::script(&text)) {
                Ok(text) => {
                    shell.frames.push(Frame { name: "main".into(), source: name.into(), line: 0 });
                    shell.include(&text, io)
                }
                Err(error) => {
                    shell.complain(io, &format!("{name}: {}", why(&error)));
                    return if shell.path(&name).exists() { 126 } else { 127 };
                }
            },
        };
        shell.finish(io)
    }
}
