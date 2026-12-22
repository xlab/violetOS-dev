//! One pane's terminal. The phone has no tty devices, so this is the line
//! discipline: echo, erasing, ^C, ^D, LF to CR LF, and the limit on output the
//! browser has not drawn yet.
//!
//! While the shell reads a line itself (or a pager does) typed bytes go to it as
//! they are. While a command runs they are "cooked": edited and echoed here, and
//! given to whoever reads a line at a time.

use crate::frame::{DATA, MAX_PAYLOAD, WINDOW};
use crate::job::{Job, Trapped, cancelled};
use crate::link::Outbox;
use crate::signals;
use crate::width;
use std::collections::VecDeque;
use std::io;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Typed bytes kept for a command that does not read them.
const TYPED_LIMIT: usize = 1 << 20;

/// Undoes what a program may leave on: the other screen, margins, reports of the
/// mouse and of focus, its own kinds of keys, a hidden cursor, colours. The page
/// writes the same when a pane connects again (webapp/src/terminal/pane-session.ts).
pub const RESET_MODES: &str = "\x1b7\x1b[?1049l\x1b7\x1b[r\x1b8\x1b[?7h\
    \x1b[?1000l\x1b[?1002l\x1b[?1003l\x1b[?1004l\x1b[?1006l\x1b[?2004l\x1b[?1l\x1b>\x1b[=0u\x1b[?25h\x1b[0m";

pub struct Tty {
    pane: u16,
    outbox: Arc<Outbox>,
    pub term: String,
    /// A pane for one command: nobody types, so nothing is echoed, and its output is plain.
    pub unattended: bool,
    state: Mutex<State>,
    changed: Condvar,
}

struct State {
    cols: usize,
    rows: usize,
    resized: bool,
    closed: bool,
    /// Bytes sent and not yet drawn.
    undrawn: usize,
    last: u8,
    column: Column,
    /// Typed, for the line editor and the pager.
    keys: VecDeque<u8>,
    raw: bool,
    /// What is typed is not shown: a password.
    hidden: bool,
    front: Option<Arc<Job>>,
    /// Between the lines: which signals the shell that is typed into has traps for, and those that came for them.
    traps: Trapped,
    kept: Vec<i32>,
    /// Cooked: the line being typed, then whole lines.
    line: Vec<u8>,
    ready: VecDeque<u8>,
    end: bool,
}

pub enum Keys {
    Typed(Vec<u8>),
    Resized,
    Closed,
    Nothing,
}

impl Tty {
    pub fn new(pane: u16, outbox: Arc<Outbox>, cols: u16, rows: u16, term: &str, unattended: bool) -> Tty {
        let state = State {
            cols: cols.max(1) as usize,
            rows: rows.max(1) as usize,
            resized: false,
            closed: false,
            undrawn: 0,
            last: 0,
            column: Column::default(),
            keys: VecDeque::new(),
            raw: false,
            hidden: false,
            front: None,
            traps: Trapped::default(),
            kept: Vec::new(),
            line: Vec::new(),
            ready: VecDeque::new(),
            end: false,
        };
        Tty { pane, outbox, term: term.to_string(), unattended, state: Mutex::new(state), changed: Condvar::new() }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }

    /// (columns, rows)
    pub fn size(&self) -> (usize, usize) {
        let state = self.lock();
        (state.cols, state.rows)
    }

    pub fn pane(&self) -> u16 {
        self.pane
    }

    pub fn outbox(&self) -> &Outbox {
        &self.outbox
    }

    /// Whoever waits here looks again at what it waits for.
    pub fn wake(&self) {
        let _state = self.lock();
        self.changed.notify_all();
    }

    /// Waits until `done` says so. Whatever may change that calls `wake`, if only after 100 ms.
    pub fn wait(&self, done: impl Fn() -> bool) {
        let mut state = self.lock();
        while !done() {
            state = self.changed.wait_timeout(state, Duration::from_millis(100)).unwrap().0;
        }
    }

    // ---------------------------------------------------------------- from the browser

    pub fn typed(&self, bytes: &[u8]) {
        let mut state = self.lock();
        let mut echo = Vec::new();
        for &byte in bytes {
            if state.front.is_some() && !state.raw {
                state.cook(byte, &mut echo);
            } else if state.keys.len() < TYPED_LIMIT {
                state.keys.push_back(byte);
            }
        }
        if !self.unattended && !state.hidden {
            self.send(&mut state, &echo);
        }
        self.changed.notify_all();
    }

    pub fn resize(&self, cols: u16, rows: u16) {
        let mut state = self.lock();
        (state.cols, state.rows) = (cols.max(1) as usize, rows.max(1) as usize);
        state.resized = true;
        self.changed.notify_all();
    }

    pub fn drawn(&self, bytes: usize) {
        let mut state = self.lock();
        state.undrawn = state.undrawn.saturating_sub(bytes);
        self.changed.notify_all();
    }

    pub fn signal(&self, signal: i32) {
        let state = self.lock();
        match &state.front {
            Some(job) if signal == libc::SIGINT => job.interrupt(),
            Some(job) => job.signal(signal),
            None if signal == libc::SIGINT => {
                drop(state);
                return self.typed(b"\x03");
            }
            None => {}
        }
        self.changed.notify_all();
    }

    /// The signal is for the shell that is typed into. False: it has no trap for it. Between the lines the trap runs with
    /// the next one.
    pub fn tell(self: &Arc<Tty>, signal: i32) -> bool {
        let mut state = self.lock();
        let front = state.front.clone();
        let traps = front.as_ref().map_or(state.traps, |job| job.trapped());
        if traps.handles(signal) {
            match front {
                Some(job) => {
                    drop(state);
                    signals::tell(&job, self, signal);
                }
                None => state.kept.push(signal),
            }
        }
        traps.takes(signal)
    }

    pub fn close(&self) {
        let mut state = self.lock();
        state.closed = true;
        if let Some(job) = &state.front {
            job.signal(libc::SIGKILL);
        }
        self.changed.notify_all();
    }

    // ---------------------------------------------------------------- the pane's own thread

    /// `job` gets the ^C, and what was typed ahead.
    pub fn begin(&self, job: &Arc<Job>) {
        let mut state = self.lock();
        if state.closed {
            job.signal(libc::SIGKILL);
        }
        state.front = Some(job.clone());
        state.kept.drain(..).for_each(|signal| job.tell(signal, false));
        state.uncooked_to_cooked();
    }

    /// The shell reads again: what the command left unread was typed for it.
    pub fn end(&self) {
        let mut state = self.lock();
        if let Some(job) = state.front.take() {
            state.traps = job.trapped();
        }
        state.raw = false;
        state.end = false;
        let unread: Vec<u8> = state.ready.drain(..).map(|byte| if byte == b'\n' { b'\r' } else { byte }).collect();
        let line = std::mem::take(&mut state.line);
        state.keys = unread.into_iter().chain(line).chain(std::mem::take(&mut state.keys)).collect();
    }

    /// A pager takes keys as they are typed, ^C included.
    pub fn set_raw(&self, raw: bool) {
        let mut state = self.lock();
        state.raw = raw;
        if !raw {
            state.uncooked_to_cooked();
        }
    }

    pub fn set_echo(&self, echo: bool) {
        self.lock().hidden = !echo;
    }

    /// Waits for keys, at most until `limit`.
    pub fn keys(&self, limit: Option<Duration>) -> Keys {
        let end = limit.map(|limit| Instant::now() + limit);
        let mut state = self.lock();
        loop {
            if state.closed {
                return Keys::Closed;
            }
            if std::mem::take(&mut state.resized) {
                return Keys::Resized;
            }
            if !state.keys.is_empty() {
                return Keys::Typed(state.keys.drain(..).collect());
            }
            state = match end {
                None => self.changed.wait(state).unwrap(),
                Some(end) => {
                    let left = end.saturating_duration_since(Instant::now());
                    if left.is_zero() {
                        return Keys::Nothing;
                    }
                    self.changed.wait_timeout(state, left).unwrap().0
                }
            };
        }
    }

    /// Keys the reader did not use: they come first the next time.
    pub fn put_back(&self, keys: &[u8]) {
        let mut state = self.lock();
        for &key in keys.iter().rev() {
            state.keys.push_front(key);
        }
    }

    // ---------------------------------------------------------------- commands

    /// At most one cooked line, as a tty gives it; 0 at ^D. Err when `stop` says so, or at `until`.
    pub fn read(&self, out: &mut [u8], until: Option<Instant>, stop: impl Fn() -> bool) -> io::Result<usize> {
        let mut state = self.lock();
        loop {
            if !state.ready.is_empty() {
                let line = state.ready.iter().position(|&byte| byte == b'\n').map_or(state.ready.len(), |at| at + 1);
                let count = line.min(out.len());
                for (to, byte) in out.iter_mut().zip(state.ready.drain(..count)) {
                    *to = byte;
                }
                return Ok(count);
            }
            if std::mem::take(&mut state.end) || state.closed {
                return Ok(0);
            }
            if stop() {
                return Err(cancelled());
            }
            state = match until.map(|until| until.saturating_duration_since(Instant::now())) {
                None => self.changed.wait(state).unwrap(),
                Some(Duration::ZERO) => return Err(io::ErrorKind::TimedOut.into()),
                Some(time) => self.changed.wait_timeout(state, time).unwrap().0,
            };
        }
    }

    /// Whether there is a line to read, or the end.
    pub fn is_ready(&self) -> bool {
        let state = self.lock();
        !state.ready.is_empty() || state.end || state.closed
    }

    /// Lines a program was given and did not read.
    pub fn unread(&self, bytes: &[u8]) {
        let mut state = self.lock();
        for &byte in bytes.iter().rev() {
            state.ready.push_front(byte);
        }
    }

    /// Shows `bytes`; waits while the browser is too far behind. With a job, ^C ends the wait.
    pub fn write(&self, bytes: &[u8], job: Option<&Job>) -> io::Result<()> {
        for piece in bytes.chunks(MAX_PAYLOAD / 2) {
            let mut state = self.lock();
            let shown = with_returns(piece, state.last);
            while state.undrawn > 0 && state.undrawn + shown.len() > WINDOW && !state.closed {
                if let Some(job) = job {
                    job.check()?;
                }
                state = self.changed.wait(state).unwrap();
            }
            if state.closed {
                return Err(io::ErrorKind::BrokenPipe.into());
            }
            self.send(&mut state, &shown);
        }
        Ok(())
    }

    /// After a program of `job` that a signal ended: it had no chance to tidy up.
    pub fn reset_modes(&self, job: &Job) {
        let in_front = self.lock().front.as_ref().is_some_and(|front| std::ptr::eq(&**front, job.root()));
        if in_front && !self.unattended {
            let _ = self.write(RESET_MODES.as_bytes(), None);
        }
    }

    /// Whether the next character comes at the left edge.
    pub fn at_line_start(&self) -> bool {
        self.lock().column.start
    }

    fn send(&self, state: &mut State, bytes: &[u8]) {
        for piece in bytes.chunks(MAX_PAYLOAD) {
            self.outbox.send(DATA, self.pane, piece);
        }
        state.undrawn += bytes.len();
        state.last = bytes.last().copied().unwrap_or(state.last);
        state.column.follow(bytes);
    }
}

fn with_returns(bytes: &[u8], mut last: u8) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len() + bytes.len() / 16);
    for &byte in bytes {
        if byte == b'\n' && last != b'\r' {
            out.push(b'\r');
        }
        out.push(byte);
        last = byte;
    }
    out
}

impl State {
    /// Typed before the command began, so already echoed or never to be.
    fn uncooked_to_cooked(&mut self) {
        for byte in std::mem::take(&mut self.keys) {
            self.cook(byte, &mut Vec::new());
        }
    }

    fn cook(&mut self, byte: u8, echo: &mut Vec<u8>) {
        match byte {
            3 | 0x1c => {
                echo.extend_from_slice(if byte == 3 { b"^C" } else { b"^\\" });
                self.line.clear();
                self.ready.clear();
                if let Some(job) = &self.front {
                    if byte == 3 { job.interrupt() } else { job.signal(libc::SIGQUIT) }
                }
            }
            4 if self.line.is_empty() => self.end = true,
            4 => self.ready.extend(self.line.drain(..)),
            b'\r' | b'\n' => {
                echo.extend_from_slice(b"\r\n");
                self.line.push(b'\n');
                self.ready.extend(self.line.drain(..));
            }
            8 | 0x7f => self.erase(echo, |_| true, 1),
            0x15 => self.erase(echo, |_| true, usize::MAX),
            0x17 => {
                self.erase(echo, |c| c == ' ', usize::MAX);
                self.erase(echo, |c| c != ' ', usize::MAX);
            }
            // ^L, and Clear in the pane's menu: not for the program.
            0x0c => {
                echo.extend_from_slice(b"\x1b[H\x1b[2J");
                self.line.iter().for_each(|&byte| show(byte, echo));
            }
            _ if self.line.len() + self.ready.len() >= TYPED_LIMIT => echo.push(7),
            _ => {
                show(byte, echo);
                self.line.push(byte);
            }
        }
    }

    /// Takes up to `count` characters off the end of the line while they are `of` a kind.
    fn erase(&mut self, echo: &mut Vec<u8>, of: impl Fn(char) -> bool, count: usize) {
        for _ in 0..count {
            let start = self.line.iter().rposition(|&byte| byte & 0xc0 != 0x80);
            let Some(start) = start else { return };
            let c = String::from_utf8_lossy(&self.line[start..]).chars().next().unwrap_or('?');
            if !of(c) {
                return;
            }
            self.line.truncate(start);
            for _ in 0..if c < ' ' && c != '\t' { 2 } else { width::of(c) } {
                echo.extend_from_slice(b"\x08 \x08");
            }
        }
    }
}

/// A typed byte as it is echoed.
fn show(byte: u8, echo: &mut Vec<u8>) {
    if byte < b' ' && byte != b'\t' {
        echo.extend_from_slice(&[b'^', byte + b'@']);
    } else {
        echo.push(byte);
    }
}

/// Follows output only as far as to know whether a line has been begun.
struct Column {
    start: bool,
    escape: Escape,
}

#[derive(PartialEq)]
enum Escape {
    No,
    Began,
    Sequence,
    Text,
}

impl Default for Column {
    fn default() -> Column {
        Column { start: true, escape: Escape::No }
    }
}

impl Column {
    fn follow(&mut self, bytes: &[u8]) {
        for &byte in bytes {
            self.escape = match self.escape {
                Escape::No if byte == 0x1b => Escape::Began,
                Escape::No => {
                    match byte {
                        b'\n' | b'\r' => self.start = true,
                        0..b' ' => {}
                        _ => self.start = false,
                    }
                    Escape::No
                }
                Escape::Began if byte == b'[' => Escape::Sequence,
                Escape::Began if matches!(byte, b']' | b'P' | b'_') => Escape::Text,
                Escape::Began => Escape::No,
                Escape::Sequence if (0x40..0x7f).contains(&byte) => Escape::No,
                Escape::Sequence => Escape::Sequence,
                Escape::Text if byte == 7 => Escape::No,
                // ESC \ ends it.
                Escape::Text if byte == 0x1b => Escape::Began,
                Escape::Text => Escape::Text,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frame::Decoder;
    use std::thread;

    fn tty() -> (Tty, Arc<Outbox>) {
        let outbox = Arc::new(Outbox::default());
        (Tty::new(1, outbox.clone(), 80, 24, "xterm", false), outbox)
    }

    fn shown(outbox: &Outbox) -> String {
        let bytes = outbox.take_now();
        let data: Vec<u8> = Decoder::default().push(&bytes).unwrap().into_iter().flat_map(|frame| frame.payload).collect();
        String::from_utf8(data).unwrap()
    }

    fn line(tty: &Tty) -> String {
        let mut buffer = [0; 100];
        let count = tty.read(&mut buffer, None, || true).unwrap();
        String::from_utf8(buffer[..count].to_vec()).unwrap()
    }

    #[test]
    fn a_running_command_gets_edited_lines() {
        let (tty, outbox) = tty();
        tty.begin(&Job::new());
        tty.typed("ab\u{65e5}\x7f\x7fc one two\x17\r".as_bytes());
        assert_eq!(shown(&outbox), "ab\u{65e5}\x08 \x08\x08 \x08\x08 \x08c one two\x08 \x08\x08 \x08\x08 \x08\r\n");
        tty.typed(b"second\rthird");
        assert_eq!(line(&tty), "ac one \n");
        assert_eq!(line(&tty), "second\n");
        assert!(tty.read(&mut [0; 9], None, || true).is_err(), "a line not ended yet is not readable");
        tty.typed(b"\x04");
        assert_eq!(line(&tty), "third");
        tty.typed(b"\x04");
        assert_eq!(line(&tty), "", "^D on an empty line is the end");
        assert!(!tty.is_ready());
        tty.typed(b"more\r");
        assert!(tty.is_ready());
        assert_eq!(line(&tty), "more\n", "but not for ever");
        shown(&outbox);
        tty.set_echo(false);
        tty.typed(b"secret\r");
        assert_eq!((shown(&outbox).as_str(), line(&tty).as_str()), ("", "secret\n"));
    }

    #[test]
    fn what_a_command_leaves_unread_is_typed_for_the_shell() {
        let (tty, _outbox) = tty();
        tty.typed(b"a");
        tty.begin(&Job::new());
        tty.typed(b"b\rls\rp");
        assert_eq!(line(&tty), "ab\n");
        tty.unread(b"ab\n");
        tty.end();
        tty.typed(b"wd");
        assert!(matches!(tty.keys(None), Keys::Typed(keys) if keys == b"ab\rls\rpwd"));
    }

    #[test]
    fn interrupting_drops_what_was_typed() {
        let (tty, outbox) = tty();
        let job = Job::new();
        tty.begin(&job);
        tty.typed(b"yes\rno\x03");
        assert!(job.is_cancelled());
        assert_eq!(shown(&outbox), "yes\r\nno^C");
        assert!(tty.read(&mut [0; 9], None, || job.is_cancelled()).is_err());
    }

    #[test]
    fn clearing_the_screen_keeps_the_line() {
        let (tty, outbox) = tty();
        tty.begin(&Job::new());
        tty.typed(b"he\x01l\x0clo\r");
        assert_eq!(shown(&outbox), "he^Al\x1b[H\x1b[2Jhe^Allo\r\n");
        assert_eq!(line(&tty), "he\x01llo\n");
    }

    #[test]
    fn output_waits_for_the_browser() {
        let (tty, outbox) = tty();
        let tty = Arc::new(tty);
        let writer = thread::spawn({
            let tty = tty.clone();
            move || tty.write(&vec![b'x'; WINDOW + 5000], None)
        });
        while outbox.queued() < WINDOW {
            thread::yield_now();
        }
        thread::sleep(Duration::from_millis(30));
        assert!(!writer.is_finished());
        assert!(shown(&outbox).len() <= WINDOW);
        tty.typed(b"");
        tty.drawn(WINDOW);
        writer.join().unwrap().unwrap();
        assert!(shown(&outbox).len() >= 5000);
    }

    #[test]
    fn interrupting_ends_a_wait_for_the_browser() {
        let (tty, outbox) = tty();
        let tty = Arc::new(tty);
        let job = Job::new();
        tty.begin(&job);
        let writer = thread::spawn({
            let (tty, job) = (tty.clone(), job.clone());
            move || tty.write(&vec![b'x'; WINDOW * 2], Some(&job))
        });
        while outbox.queued() < WINDOW {
            thread::yield_now();
        }
        tty.typed(b"\x03");
        assert!(writer.join().unwrap().is_err());
    }

    #[test]
    fn line_ends_and_the_left_edge() {
        let (tty, outbox) = tty();
        for (bytes, seen, start) in [
            ("a\n", "a\r\n", true),
            ("b\r", "b\r", true),
            ("\nc", "\nc", false),
            ("\n\x1b[0m\x1b]2;title\x07", "\r\n\x1b[0m\x1b]2;title\x07", true),
            ("\x1b]2;title\x1b\\x", "\x1b]2;title\x1b\\x", false),
        ] {
            tty.write(bytes.as_bytes(), None).unwrap();
            assert_eq!((shown(&outbox).as_str(), tty.at_line_start()), (seen, start));
        }
    }

    #[test]
    fn a_closed_pane_ends_everything() {
        let (tty, _outbox) = tty();
        let job = Job::new();
        tty.begin(&job);
        tty.close();
        assert!(job.is_cancelled());
        assert!(tty.write(b"x", None).is_err());
        assert_eq!(tty.read(&mut [0; 4], None, || false).unwrap(), 0);
        assert!(matches!(tty.keys(None), Keys::Closed));
    }
}
