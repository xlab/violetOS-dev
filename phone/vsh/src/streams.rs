//! Where a command reads and writes.

use crate::job::{Job, cancelled};
use crate::tty::{Reading, Tty};
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{self, ErrorKind, IsTerminal, Read, Seek, SeekFrom, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::FileTypeExt;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone)]
pub enum Input {
    Empty,
    Tty(Arc<Tty>),
    File(Arc<File>),
}

#[derive(Clone)]
pub enum Output {
    Tty(Arc<Tty>),
    File(Arc<File>),
    /// `$(...)`
    Text(Arc<Mutex<Vec<u8>>>),
}

/// What a descriptor stands for.
#[derive(Clone)]
pub enum End {
    Input(Input),
    Output(Output),
}

#[derive(Clone)]
pub struct Streams {
    pub input: Input,
    pub out: Output,
    pub err: Output,
    /// Descriptors from 3 on. Only commands in the shell have them, not programs.
    pub more: BTreeMap<u8, End>,
    pub job: Arc<Job>,
}

impl Streams {
    pub fn new(input: Input, out: Output, err: Output, job: Arc<Job>) -> Streams {
        Streams { input, out, err, more: BTreeMap::new(), job }
    }

    pub fn get(&self, descriptor: u8) -> Result<End, String> {
        match descriptor {
            0 => Ok(End::Input(self.input.clone())),
            1 => Ok(End::Output(self.out.clone())),
            2 => Ok(End::Output(self.err.clone())),
            _ => self.more.get(&descriptor).cloned().ok_or_else(|| format!("{descriptor}: no such descriptor")),
        }
    }

    /// Goes on with what a command left whose own `redirected` ones end with it. `exec` in it may have changed others.
    pub fn follow(&mut self, left: Streams, redirected: &[u8]) {
        let before = std::mem::replace(self, left);
        for descriptor in redirected {
            let _ = self.set(*descriptor, before.get(*descriptor).ok());
        }
    }

    /// None closes it.
    pub fn set(&mut self, descriptor: u8, end: Option<End>) -> Result<(), String> {
        match (descriptor, end) {
            (0, None) => self.input = Input::Empty,
            (0, Some(End::Input(input))) => self.input = input,
            (1, None) => self.out = Output::Text(Arc::default()),
            (1, Some(End::Output(output))) => self.out = output,
            (2, None) => self.err = Output::Text(Arc::default()),
            (2, Some(End::Output(output))) => self.err = output,
            (0, _) => return Err("0 cannot be written to".into()),
            (1 | 2, _) => return Err(format!("{descriptor} cannot be read")),
            (_, None) => drop(self.more.remove(&descriptor)),
            (_, Some(end)) => drop(self.more.insert(descriptor, end)),
        }
        Ok(())
    }
}

/// `/dev/stdin`, `/dev/fd/3`: those of the whole process would be somewhere else.
pub fn descriptor(name: &str) -> Option<u8> {
    match name {
        "/dev/stdin" => Some(0),
        "/dev/stdout" => Some(1),
        "/dev/stderr" => Some(2),
        _ => name.strip_prefix("/dev/fd/")?.parse().ok(),
    }
}

impl Input {
    /// Somebody types it. A shell that is a program has its terminal as a file.
    pub fn is_terminal(&self) -> bool {
        matches!(self, Input::Tty(_)) || matches!(self, Input::File(file) if file.is_terminal())
    }
}

impl Output {
    /// Someone looks at it: colours, columns and pages make sense.
    pub fn terminal(&self) -> Option<&Arc<Tty>> {
        if let Output::Tty(tty) = self { Some(tty).filter(|tty| !tty.unattended) } else { None }
    }

    /// Likewise, also where that is a file.
    pub fn is_terminal(&self) -> bool {
        self.terminal().is_some() || matches!(self, Output::File(file) if file.is_terminal())
    }

    pub fn write(&self, bytes: &[u8], job: Option<&Job>) -> io::Result<()> {
        match self {
            Output::Tty(tty) => tty.write(bytes, job),
            Output::File(file) => (&**file).write_all(bytes),
            Output::Text(text) => {
                text.lock().unwrap().extend_from_slice(bytes);
                Ok(())
            }
        }
    }

    /// Whether what is written to one appears between what is written to the other.
    pub fn is(&self, other: &Output) -> bool {
        match (self, other) {
            (Output::Tty(a), Output::Tty(b)) => Arc::ptr_eq(a, b),
            (Output::File(a), Output::File(b)) => Arc::ptr_eq(a, b),
            (Output::Text(a), Output::Text(b)) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }
}

/// How long the shell waits for a pipe or a terminal before it looks whether it still has to.
pub const LOOK_AGAIN: Duration = Duration::from_millis(100);

/// Whether a built-in that has more to do goes on. One that waits always looks at `Job::check` too.
type Check = fn(&Job) -> io::Result<()>;

/// A built-in's input: reading ends with an error once the job is cancelled.
pub struct Reader {
    pub from: Input,
    pub job: Arc<Job>,
    check: Check,
    /// Waiting ends with any signal, though its trap may let it go on.
    pub at_once: bool,
    /// When to give up waiting, with an error.
    pub until: Option<Instant>,
    /// Bytes that are there: reading them does not wait, so nothing has to be asked before.
    there: usize,
    /// From its first read on: what is typed is not for a program meanwhile.
    reading: Option<Reading>,
}

impl Reader {
    pub fn new(from: Input, job: &Arc<Job>) -> Reader {
        Reader { from, job: job.clone(), check: Job::check, at_once: false, until: None, there: 0, reading: None }
    }

    /// For a command that is part of the shell: a trap runs after it, and what is there to be read is not lost.
    pub fn of_the_shell(self) -> Reader {
        Reader { check: Job::check_ended, ..self }
    }

    fn is_late(&self) -> bool {
        self.until.is_some_and(|until| Instant::now() >= until)
    }

    /// Until a read returns at once, with bytes or the end.
    fn wait(&mut self, file: &File) -> io::Result<()> {
        while self.there == 0 {
            let look = Instant::now() + LOOK_AGAIN;
            if arrives(file, self.until.map_or(look, |until| until.min(look))) {
                let mut count: libc::c_int = 0;
                unsafe { libc::ioctl(file.as_raw_fd(), libc::FIONREAD, &mut count) };
                self.there = count.max(0) as usize;
                break;
            }
            if self.at_once && self.job.is_cancelled() {
                return Err(cancelled());
            }
            self.job.check()?;
            // Whoever wants to know what the job is does not wait for what this waits for.
            self.job.is_program(None);
            if self.is_late() {
                return Err(ErrorKind::TimedOut.into());
            }
        }
        Ok(())
    }
}

/// Reads the rest of a line, with its end. What comes after it is still there for whoever reads next.
pub fn read_line(input: &Input, job: &Arc<Job>, line: &mut Vec<u8>) -> io::Result<()> {
    if let Input::File(file) = input
        && file.metadata()?.is_file()
    {
        let mut block = [0; 4096];
        while !line.ends_with(b"\n") {
            let count = (&**file).read(&mut block)?;
            let end = block[..count].iter().position(|&byte| byte == b'\n').map_or(count, |at| at + 1);
            line.extend_from_slice(&block[..end]);
            if count == 0 {
                break;
            }
            (&**file).seek(SeekFrom::Current(end as i64 - count as i64))?;
        }
        return Ok(());
    }
    let (mut reader, mut byte) = (Reader { at_once: true, ..Reader::new(input.clone(), job) }, [0]);
    while !line.ends_with(b"\n") && reader.read(&mut byte)? > 0 {
        line.push(byte[0]);
    }
    Ok(())
}

/// Whether there is something to read, or an end, before `until`.
pub fn arrives(file: &File, until: Instant) -> bool {
    is_ready(file, libc::POLLIN, until)
}

fn is_ready(file: &File, events: libc::c_short, until: Instant) -> bool {
    let time = until.saturating_duration_since(Instant::now()).as_millis() as i32;
    let mut wanted = libc::pollfd { fd: file.as_raw_fd(), events, revents: 0 };
    unsafe { libc::poll(&mut wanted, 1, time) > 0 }
}

impl Read for Reader {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        (self.check)(&self.job)?;
        match &self.from {
            Input::Empty => Ok(0),
            Input::File(file) => {
                let file = file.clone();
                self.wait(&file)?;
                let count = (&*file).read(buffer)?;
                self.there = self.there.saturating_sub(count);
                Ok(count)
            }
            Input::Tty(tty) => {
                if self.reading.is_none() {
                    self.reading = tty.reading(&self.job);
                }
                tty.read(buffer, &self.job, self.until, || self.job.is_cancelled())
            }
        }
    }
}

pub fn set_nonblocking(file: &File) {
    unsafe { libc::fcntl(file.as_raw_fd(), libc::F_SETFL, libc::O_NONBLOCK) };
}

/// What a pipe takes at once when it takes something.
const PIECE: usize = 4096;

/// A built-in's output, likewise.
pub struct Writer {
    to: Output,
    job: Arc<Job>,
    check: Check,
    /// It takes any number of bytes at once, as a file does. Asked only when there are more than a pipe takes.
    whole: Option<bool>,
}

impl Writer {
    pub fn new(to: Output, job: &Arc<Job>) -> Writer {
        Writer { to, job: job.clone(), check: Job::check, whole: None }
    }

    /// As that of a reader: what `echo` says comes in one piece.
    pub fn of_the_shell(self) -> Writer {
        Writer { check: Job::check_ended, ..self }
    }

    /// How many of `count` bytes can be written now without waiting for a reader.
    fn wait(&mut self, count: usize) -> io::Result<usize> {
        let Output::File(file) = &self.to else { return Ok(count) };
        if count > PIECE && *self.whole.get_or_insert_with(|| file.metadata().is_ok_and(|about| !about.file_type().is_fifo() && !about.file_type().is_socket())) {
            return Ok(count);
        }
        while !is_ready(file, libc::POLLOUT, Instant::now() + LOOK_AGAIN) {
            self.job.check()?;
        }
        Ok(count.min(PIECE))
    }
}

impl Write for Writer {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        (self.check)(&self.job)?;
        let count = self.wait(bytes.len())?;
        self.to.write(&bytes[..count], Some(&self.job))?;
        Ok(count)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// One at a time: the process has one working directory. And without `pipe2`, as on macOS, a program that starts just
/// after a pipe was made would keep its ends open.
pub static STARTING: Mutex<()> = Mutex::new(());

pub fn pipe() -> io::Result<(File, File)> {
    let _lock = cfg!(not(target_os = "linux")).then(|| STARTING.lock().unwrap());
    let (reader, writer) = io::pipe()?;
    Ok((File::from(std::os::fd::OwnedFd::from(reader)), File::from(std::os::fd::OwnedFd::from(writer))))
}
