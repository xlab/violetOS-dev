//! Where a command reads and writes.

use crate::job::Job;
use crate::parse::Redirect;
use crate::tty::Tty;
use std::collections::BTreeMap;
use std::fs::File;
use std::io::{self, ErrorKind, Read, Write};
use std::os::fd::AsRawFd;
use std::sync::{Arc, Mutex};
use std::time::Instant;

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

    /// Goes on with what a command left whose `redirects` were its own. Only these end with it: `exec` in it may have
    /// changed others.
    pub fn follow(&mut self, left: Streams, redirects: &[Redirect]) {
        let before = std::mem::replace(self, left);
        for Redirect { fd, .. } in redirects {
            let _ = self.set(*fd, before.get(*fd).ok());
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

impl Output {
    /// Someone looks at it: colours, columns and pages make sense.
    pub fn terminal(&self) -> Option<&Arc<Tty>> {
        if let Output::Tty(tty) = self { Some(tty).filter(|tty| !tty.unattended) } else { None }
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

/// A built-in's input: reading ends with an error once the job is cancelled.
pub struct Reader {
    pub from: Input,
    pub job: Arc<Job>,
    /// When to give up waiting, with an error.
    pub until: Option<Instant>,
}

impl Reader {
    pub fn new(from: Input, job: &Arc<Job>) -> Reader {
        Reader { from, job: job.clone(), until: None }
    }

    fn is_late(&self) -> bool {
        self.until.is_some_and(|until| Instant::now() >= until)
    }
}

/// Whether there is something to read, or an end, before `until`.
pub fn arrives(file: &File, until: Instant) -> bool {
    let time = until.saturating_duration_since(Instant::now()).as_millis() as i32;
    let mut wanted = libc::pollfd { fd: file.as_raw_fd(), events: libc::POLLIN, revents: 0 };
    unsafe { libc::poll(&mut wanted, 1, time) > 0 }
}

impl Read for Reader {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.job.check()?;
        match &self.from {
            Input::Empty => Ok(0),
            Input::Tty(tty) => match tty.read(buffer, || self.job.is_cancelled() || self.is_late()) {
                Ok(0) if self.is_late() => Err(ErrorKind::TimedOut.into()),
                result => result,
            },
            Input::File(file) if self.until.is_some_and(|until| !arrives(file, until)) => Err(ErrorKind::TimedOut.into()),
            Input::File(file) => (&**file).read(buffer),
        }
    }
}

/// A built-in's output, likewise.
pub struct Writer {
    pub to: Output,
    pub job: Arc<Job>,
}

impl Write for Writer {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.job.check()?;
        self.to.write(bytes, Some(&self.job))?;
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub fn pipe() -> io::Result<(File, File)> {
    let (reader, writer) = io::pipe()?;
    Ok((File::from(std::os::fd::OwnedFd::from(reader)), File::from(std::os::fd::OwnedFd::from(writer))))
}
