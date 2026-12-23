//! Programs outside the shell: finding them, starting them, and joining them to
//! the pane: by its terminal (pty.rs), or by pipes where there is none. Each
//! takes one of the phone's few app slots.

use crate::bytes::{decode, from_os, to_os};
use crate::job::Job;
use crate::shell::{PATH, Shell, is_usual, stands_in, why};
use crate::signals;
use crate::standalone::Request;
use crate::streams::{Input, Output, STARTING, Streams, arrives, pipe, set_nonblocking};
use crate::tty::Tty;
use std::fs::File;
use std::io::{ErrorKind, Read, Write};
use std::os::unix::fs::MetadataExt;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::SeqCst};
use std::sync::mpsc::{Receiver, RecvTimeoutError, channel};
use std::sync::{Arc, Mutex, Weak};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

pub const NOT_FOUND: i32 = 127;
pub const NOT_RUNNABLE: i32 = 126;

enum Found {
    /// A program, and arguments that go before the user's.
    Program(PathBuf, Vec<String>),
    /// A shell script: this shell reads it. The phone has no /bin/sh. With the shell that its first line names, and
    /// what it gives that.
    Script(PathBuf, Vec<String>),
}

impl Shell {
    pub fn external(&mut self, words: &[String], io: &Streams) -> i32 {
        let name = &words[0];
        let called = self.called.take();
        match self.find(name) {
            Ok(Found::Script(path, options)) => {
                // As written if that is where it is, so that `dirname "$0"` finds its folder.
                let file = if self.path(name) == path { name.clone() } else { from_os(&path) };
                match Request::read(&[&options[..], &[file], &words[1..]].concat()) {
                    Ok(request) => self.fresh().run_apart(request, io),
                    Err(what) => {
                        self.complain(io, &format!("{name}: {what}"));
                        NOT_RUNNABLE
                    }
                }
            }
            Ok(Found::Program(path, before)) => {
                let mut arguments = before;
                arguments.extend_from_slice(&words[1..]);
                self.start(name, called.as_deref(), &path, arguments, io).unwrap_or_else(|error| {
                    let what = match error.raw_os_error() {
                        Some(libc::EAGAIN) => "the phone has no free app slot".into(),
                        _ => why(&error),
                    };
                    self.complain(io, &format!("{name}: {what}"));
                    NOT_RUNNABLE
                })
            }
            Err((status, what)) => {
                self.complain(io, &format!("{name}: {what}"));
                status
            }
        }
    }

    /// Where a bare name is found, for `which` too.
    pub fn search(&self, name: &str) -> Option<PathBuf> {
        let folders = self.get("PATH").unwrap_or(PATH).split(':');
        folders.map(|folder| self.path(if folder.is_empty() { "." } else { folder }).join(to_os(name))).find(|path| path.is_file())
    }

    /// The file that a command is, for a bare name or one with folders.
    pub fn executable(&self, name: &str) -> Option<PathBuf> {
        let runs = |path: &Path| path.metadata().is_ok_and(|file| file.is_file() && file.mode() & 0o111 != 0);
        if name.contains('/') { runs(&self.path(name)).then(|| to_os(name).into()) } else { self.search(name) }
    }

    /// A script is none: it may ask this shell for what it does not know.
    pub fn has_program(&self, name: &str) -> bool {
        matches!(self.find(name), Ok(Found::Program(..)))
    }

    fn find(&self, name: &str) -> Result<Found, (i32, String)> {
        let name = match stands_in(name) {
            // By a path that is not there it is the phone's own shell, whatever `bash` alone is.
            "bash" if name != "bash" => "/bin/bash",
            name => name,
        };
        let path = if name.contains('/') {
            self.path(name)
        } else {
            self.search(name).ok_or((NOT_FOUND, "not found".into()))?
        };
        if path.is_dir() {
            return Err((NOT_RUNNABLE, "is a folder".into()));
        }
        let mut head = Vec::new();
        let opened = File::open(&path).and_then(|file| file.take(256).read_to_end(&mut head));
        opened.map_err(|error| (if error.kind() == ErrorKind::NotFound { NOT_FOUND } else { NOT_RUNNABLE }, why(&error)))?;
        if head.contains(&0) {
            return if path.starts_with("/data") {
                Err((NOT_RUNNABLE, "the phone runs no programs from /data; copy it to /tmp".into()))
            } else {
                Ok(Found::Program(path, Vec::new()))
            };
        }
        let Some(line) = head.strip_prefix(b"#!") else {
            return Ok(Found::Script(path, vec!["bash".into()]));
        };
        // The phone would read this line itself, but not for a file in /data, and it has neither sh nor env.
        let line = decode(line.split(|&byte| byte == b'\n').next().unwrap_or(line));
        let mut words = line.split_whitespace().skip_while(|word| word.ends_with("/env") || *word == "-S").map(String::from);
        let interpreter = words.next().unwrap_or_default();
        let base = interpreter.rsplit('/').next().unwrap_or_default();
        if matches!(base, "sh" | "bash" | "ash" | "dash" | "vsh") && self.is_this_shell(&interpreter) {
            return Ok(Found::Script(path, [base.to_string()].into_iter().chain(words).collect()));
        }
        let Some(program) = Some(PathBuf::from(&interpreter)).filter(|path| path.is_file()).or_else(|| self.search(base)) else {
            return Err((NOT_RUNNABLE, format!("the phone has no {interpreter}")));
        };
        Ok(Found::Program(program, words.chain([from_os(path)]).collect()))
    }

    /// Whether the name of a shell in a script's first line means this one: by the path that shells have elsewhere, or when
    /// the phone has no such file. Any other is that program, as GNU bash is.
    fn is_this_shell(&self, name: &str) -> bool {
        let path = if name.contains('/') { Some(self.path(name)) } else { self.search(name) };
        let path = path.filter(|path| path.is_file());
        path.is_none_or(|path| path.parent().is_some_and(|folder| is_usual(&from_os(folder))))
    }

    fn start(&self, name: &str, called: Option<&str>, path: &Path, mut arguments: Vec<String>, io: &Streams) -> std::io::Result<i32> {
        let shows = |to: &Output| matches!(to, Output::Tty(_));
        // What starts after its line has ended is not for the one who types now.
        let from = if matches!(io.input, Input::Tty(_)) && io.job.is_over() { Input::Empty } else { io.input.clone() };
        // Until the program has ended.
        let loan = if matches!(from, Input::Tty(_)) || shows(&io.out) || shows(&io.err) { self.tty.lend(&io.job) } else { None };
        let console = loan.is_none() && arguments.is_empty() && name.ends_with("python3") && matches!(from, Input::Tty(_));
        if console {
            // Its input is a pipe, so it would not greet or prompt by itself.
            arguments = vec!["-i".into(), "-u".into()];
        }
        let mut command = self.command_of(path, called, &arguments);
        // A terminal says its size itself, also when it changes. Only a pane is known to have the one that the shell has.
        if loan.is_none() && !signals::is_on() {
            let (cols, rows) = self.tty.size();
            command.env("COLUMNS", cols.to_string()).env("LINES", rows.to_string());
        }
        let mut typing = None;
        let input = match &from {
            Input::Tty(_) if loan.is_some() => None,
            Input::Empty => Some(File::open("/dev/null")?),
            Input::File(file) => Some(file.try_clone()?),
            Input::Tty(tty) => {
                let (reader, writer) = pipe()?;
                let theirs = reader.try_clone()?;
                typing = Some((tty.clone(), reader, writer));
                Some(theirs)
            }
        };
        let (out, out_pipe) = sink(&io.out, loan.is_some())?;
        let (err, err_pipe) = match &out {
            Some(out) if io.err.is(&io.out) => (Some(out.try_clone()?), None),
            _ => sink(&io.err, loan.is_some())?,
        };

        // Their threads come first: without room for one there is no program that nobody listens to.
        let mut pumps = Vec::new();
        for (pipe, to) in [(out_pipe, &io.out), (err_pipe, &io.err)] {
            if let Some(pipe) = pipe {
                pumps.push(Pump::start(pipe, to.clone(), &io.job)?);
            }
        }
        let typing = typing.map(|(tty, reader, writer)| Typing::start(name, console, tty, &io.job, reader, writer)).transpose()?;
        signals::settle();
        if let Some(status) = io.job.ended_status() {
            typing.into_iter().for_each(Typing::stop);
            return Ok(status);
        }
        let started = in_folder(&self.cwd, || match &loan {
            Some(loan) => loan.pty.spawn(&command, called, [&input, &out, &err].map(Option::as_ref), loan.in_front && !io.job.leaves_terminal()),
            None => {
                let files = [input, out, err].map(|file| file.expect("without a terminal all are files"));
                let [input, out, err] = files;
                Ok(command.stdin(input).stdout(out).stderr(err).spawn()?.id() as i32)
            }
        });
        // Our ends of the pipes go with it: the program's must be the last.
        drop(command);
        let pid = match started {
            Ok(pid) => pid,
            Err(error) => {
                typing.into_iter().for_each(Typing::stop);
                return Err(error);
            }
        };
        signals::settle();
        let was_interrupted = io.job.add(pid, loan.as_ref().map(|loan| loan.pty.clone()));
        // From here on it needs this process no more, unless something comes after it.
        let free = self.is_last().then(|| io.job.busy(-1));
        match free {
            Some(_) => io.job.is_program(Some(pid)),
            None => self.is_more_than_a_program(io),
        }

        // Nobody could tell one in front to go on: its line has not ended, so there is no prompt. A shell that is a program
        // itself may have stopped with what it runs, and whoever runs that sees to it.
        let goes_on = || match &loan {
            _ if signals::is_on() || !self.tty.is_in_front(&io.job) => {}
            Some(loan) => loan.pty.signal(pid, libc::SIGCONT),
            None => drop(signals::kill(pid, libc::SIGCONT)),
        };
        let status = wait(pid, goes_on);
        // Only what came while it ran can be something that it took.
        let keys = |job: &Job| (signals::interrupts(), if signals::is_on() { 0 } else { job.keys() });
        let taken = keys(&io.job);
        io.job.remove(pid);
        signals::after(pid, status.as_ref().ok().and_then(ExitStatus::signal), &io.job);
        if let Some(typing) = typing {
            typing.stop();
        }
        for pump in pumps {
            pump.drain();
        }
        let status = status?;
        let code = status.code().unwrap_or_else(|| 128 + status.signal().unwrap_or(0));
        match (&loan, status.signal()) {
            // `yes | head`: a usual end.
            (_, None) | (Some(_), Some(libc::SIGPIPE)) => {}
            (Some(loan), _) => loan.is_broken(),
            (None, _) => self.tty.reset_modes(&io.job),
        }
        drop(loan);
        if status.signal() == Some(libc::SIGKILL) && !io.job.is_cancelled() {
            self.complain(io, &format!("{name}: closed by the phone, which needed its app slot or its memory"));
        }
        if status.code().is_some() {
            if was_interrupted || keys(&io.job) != taken { io.job.answer() } else { io.job.resume() }
        }
        Ok(code)
    }
}

impl Shell {
    fn command_of(&self, path: &Path, called: Option<&str>, arguments: &[String]) -> Command {
        let mut command = Command::new(path);
        command.args(arguments.iter().map(|word| to_os(word))).env_clear();
        if let Some(called) = called {
            command.arg0(to_os(called));
        }
        command.envs(self.environment().map(|(name, value)| (to_os(&name), to_os(&value))));
        command.env("_", path);
        command
    }

    /// Whether nothing but the command that ends this shell needs this process. In a pane it is not of the shell alone.
    pub fn is_free(&self, io: &Streams) -> bool {
        let is_needed = || self.background.lock().unwrap().iter().any(|background| background.job.is_busy());
        signals::is_on() && self.is_the_process() && self.files.is_empty() && !io.job.root().is_busy() && !is_needed()
    }

    /// `exec`: puts a program in the place of this process, so that signals and whoever waits for it find that. Only
    /// comes back when it cannot be done.
    pub fn become_program(&self, words: &[String], io: &Streams) {
        let (Ok(Found::Program(path, before)), Input::File(input), Output::File(out), Output::File(err)) = (self.find(&words[0]), &io.input, &io.out, &io.err) else {
            return;
        };
        let copies = (input.try_clone(), out.try_clone(), err.try_clone());
        if let (Ok(input), Ok(out), Ok(err)) = copies
            && std::env::set_current_dir(&self.cwd).is_ok()
        {
            let mut command = self.command_of(&path, self.called.as_deref(), &[&before[..], &words[1..]].concat());
            command.stdin(input).stdout(out).stderr(err);
            // By then the program's descriptors are in the place of the shell's.
            let own = [0, 1, 2].map(|fd| (fd, unsafe { libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, 3) }));
            signals::give_up(&io.job, || command.exec());
            for (fd, copy) in own.into_iter().filter(|(_, copy)| *copy >= 0) {
                unsafe { (libc::dup2(copy, fd), libc::close(copy)) };
            }
            let _ = std::env::set_current_dir("/");
        }
    }
}

/// What a program writes to, and our end when it is not a file by itself. None for its terminal, if it has one.
fn sink(to: &Output, has_terminal: bool) -> std::io::Result<(Option<File>, Option<File>)> {
    match to {
        Output::File(file) => Ok((Some(file.try_clone()?), None)),
        Output::Tty(_) if has_terminal => Ok((None, None)),
        _ => {
            let (reader, writer) = pipe()?;
            Ok((Some(writer), Some(reader)))
        }
    }
}

/// Nothing that would make std fork instead of posix_spawn (`current_dir`,
/// `pre_exec`): a fork needs a free app slot, a spawn may take one from an app
/// in the background. So the folder is set for the whole process meanwhile.
fn in_folder<T>(folder: &str, spawn: impl FnOnce() -> std::io::Result<T>) -> std::io::Result<T> {
    let _lock = STARTING.lock().unwrap();
    std::env::set_current_dir(folder)?;
    let started = spawn();
    let _ = std::env::set_current_dir("/");
    started
}

/// Until a program has ended. `stopped` is told when it only has stopped.
fn wait(pid: i32, stopped: impl Fn()) -> std::io::Result<ExitStatus> {
    let mut status = 0;
    loop {
        if unsafe { libc::waitpid(pid, &mut status, libc::WUNTRACED) } < 0 {
            let error = std::io::Error::last_os_error();
            if error.kind() != ErrorKind::Interrupted {
                return Err(error);
            }
        } else if libc::WIFSTOPPED(status) {
            stopped();
        } else {
            return Ok(ExitStatus::from_raw(status));
        }
    }
}

/// A thread beside a program. The system's own error would read as one about the program.
fn beside<T: Send + 'static>(run: impl FnOnce() -> T + Send + 'static) -> std::io::Result<JoinHandle<T>> {
    thread::Builder::new().spawn(run).map_err(|_| std::io::Error::other("no room for another thread"))
}

/// More than a pipe holds of what a program had written when it ended.
const PIPE_HOLDS: usize = 1 << 17;

/// Copies a program's output to the pane.
struct Pump {
    done: Receiver<()>,
    /// Waiting for the program to write.
    idle: Arc<AtomicBool>,
    /// How many bytes it has copied.
    copied: Arc<AtomicUsize>,
    pipe: Arc<File>,
    job: Arc<Job>,
}

impl Pump {
    fn start(pipe: File, to: Output, job: &Arc<Job>) -> std::io::Result<Pump> {
        let (finished, done) = channel();
        let pump = Pump { done, idle: Arc::default(), copied: Arc::default(), pipe: Arc::new(pipe), job: job.clone() };
        let (idle, copied, pipe, job) = (pump.idle.clone(), pump.copied.clone(), pump.pipe.clone(), job.clone());
        beside(move || {
            // It may outlive the program, and `$(...)` waits for whoever can still write into it: this is not enough for that.
            let text = if let Output::Text(text) = &to { Some(Arc::downgrade(text)) } else { None };
            let to = if text.is_some() { None } else { Some(to) };
            let write = |bytes: &[u8]| match (&to, text.as_ref().and_then(Weak::upgrade)) {
                (Some(to), _) => to.write(bytes, None).is_ok(),
                (None, Some(text)) => Output::Text(text).write(bytes, None).is_ok(),
                (None, None) => false,
            };
            let mut buffer = [0; 8192];
            loop {
                idle.store(true, SeqCst);
                let count = (&*pipe).read(&mut buffer).unwrap_or(0);
                idle.store(false, SeqCst);
                job.answer();
                if count == 0 || !write(&buffer[..count]) {
                    break;
                }
                copied.fetch_add(count, SeqCst);
            }
            let _ = finished.send(());
        })?;
        Ok(pump)
    }

    /// The program ended: waits for the rest of its output. A process it left
    /// behind may hold the pipe open for ever, so an empty pipe is enough. One
    /// that nobody holds is not quiet: the end of it is still to be read. And if
    /// that process does not stop writing, ^C ends this.
    fn drain(self) {
        let (mut quiet, enough) = (0, self.copied.load(SeqCst) + PIPE_HOLDS);
        while quiet < 3 && !(self.job.is_cancelled() && (quiet > 0 || self.copied.load(SeqCst) >= enough)) {
            if self.done.recv_timeout(Duration::from_millis(10)) != Err(RecvTimeoutError::Timeout) {
                return;
            }
            quiet = if self.idle.load(SeqCst) && !arrives(&self.pipe, Instant::now()) { quiet + 1 } else { 0 };
        }
    }
}

/// The phone does not end a program's wait in the system for a signal that the
/// program handles itself, as python3 does with ^C. After this long without an
/// answer an empty line wakes Python's prompt.
const NUDGE_AFTER: Duration = Duration::from_millis(300);
/// And after this long the user is told what to do about the others.
const TELL_AFTER: Duration = Duration::from_millis(1500);

/// Gives a program the lines typed while it runs, and sees to it that ^C works.
struct Typing {
    tty: Arc<Tty>,
    job: Arc<Job>,
    pipe: Arc<StdinPipe>,
    feeder: JoinHandle<Vec<u8>>,
    minder: JoinHandle<()>,
}

/// Our side of a program's standard input.
struct StdinPipe {
    /// The program is Python's prompt, where an empty line does nothing. Another
    /// program could take one for an answer.
    console: bool,
    /// Kept to take back what the program did not read.
    reader: File,
    /// None after ^D.
    writer: Mutex<Option<File>>,
    nudged: AtomicBool,
    ended: AtomicBool,
}

impl Typing {
    fn start(name: &str, console: bool, tty: Arc<Tty>, job: &Arc<Job>, reader: File, writer: File) -> std::io::Result<Typing> {
        // The reading end stays open here, so a full pipe would never fail.
        set_nonblocking(&writer);
        let pipe = Arc::new(StdinPipe { console, reader, writer: Mutex::new(Some(writer)), nudged: false.into(), ended: false.into() });
        let minder = beside({
            let (tty, pipe, job, name) = (tty.clone(), pipe.clone(), job.clone(), name.to_string());
            move || pipe.mind(&name, &tty, &job)
        })?;
        let feeder = beside({
            let (tty, pipe, job) = (tty.clone(), pipe.clone(), job.clone());
            move || pipe.feed(&tty, &job)
        });
        if feeder.is_err() {
            pipe.ended.store(true, SeqCst);
            job.wake();
        }
        Ok(Typing { tty, job: job.clone(), pipe, feeder: feeder?, minder })
    }

    fn stop(self) {
        self.pipe.ended.store(true, SeqCst);
        self.tty.wake();
        self.job.wake();
        let unsent = self.feeder.join().unwrap_or_default();
        let _ = self.minder.join();
        let mut unread = self.pipe.unread();
        unread.extend(unsent);
        self.tty.unread(&unread);
    }
}

impl StdinPipe {
    fn has_ended(&self) -> bool {
        self.ended.load(SeqCst)
    }

    fn write(&self, bytes: &[u8]) -> std::io::Result<usize> {
        self.writer.lock().unwrap().as_mut().map_or(Ok(bytes.len()), |file| file.write(bytes))
    }

    /// Returns what could not be written before the program ended.
    fn feed(&self, tty: &Tty, job: &Job) -> Vec<u8> {
        let mut buffer = [0; 4096];
        loop {
            let Ok(count @ 1..) = tty.read(&mut buffer, job, None, || self.has_ended()) else {
                *self.writer.lock().unwrap() = None;
                return Vec::new();
            };
            let mut rest = &buffer[..count];
            while !rest.is_empty() {
                match self.write(rest) {
                    Ok(count) => rest = &rest[count..],
                    Err(_) if self.has_ended() => return rest.to_vec(),
                    Err(_) => thread::sleep(Duration::from_millis(10)),
                }
            }
        }
    }

    fn mind(&self, name: &str, tty: &Tty, job: &Job) {
        let stop = || self.has_ended();
        while let Some(since) = job.next_interrupt(stop) {
            if self.console && job.is_unanswered(since, NUDGE_AFTER, stop) && !arrives(&self.reader, Instant::now()) {
                self.nudged.store(true, SeqCst);
                let _ = self.write(b"\n");
            }
            if job.is_unanswered(since, TELL_AFTER, stop) {
                let _ = tty.write(format!("\n{name} still runs; ^C again ends it\n").as_bytes(), Some(job));
            }
            while job.is_unanswered(since, since.elapsed() + Duration::from_secs(60), stop) {}
        }
    }

    /// What the program left, without the line that was never typed.
    fn unread(&self) -> Vec<u8> {
        set_nonblocking(&self.reader);
        let mut left = Vec::new();
        let _ = (&self.reader).read_to_end(&mut left);
        if self.nudged.load(SeqCst)
            && let Some(at) = (0..left.len()).find(|&at| left[at] == b'\n' && (at == 0 || left[at - 1] == b'\n'))
        {
            left.remove(at);
        }
        left
    }
}
