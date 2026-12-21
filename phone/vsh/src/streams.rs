//! Where a command reads and writes.

use crate::job::Job;
use crate::tty::Tty;
use std::fs::File;
use std::io::{self, Read, Write};
use std::sync::{Arc, Mutex};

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

#[derive(Clone)]
pub struct Streams {
    pub input: Input,
    pub out: Output,
    pub err: Output,
    pub job: Arc<Job>,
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
}

impl Read for Reader {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.job.check()?;
        match &self.from {
            Input::Empty => Ok(0),
            Input::Tty(tty) => tty.read(buffer, || self.job.is_cancelled()),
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
