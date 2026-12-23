//! One pane's terminal, as the shell and its own commands have it: they are
//! threads of this process, not programs, so this is their line discipline:
//! echo, erasing, ^C, ^D, LF to CR LF, and the limit on output the browser has
//! not drawn yet.
//!
//! While the shell reads a line itself (or a pager does) typed bytes go to it as
//! they are. While a command runs they are "cooked": edited and echoed here, and
//! given to whoever reads a line at a time.
//!
//! Programs have a terminal of the system (pty.rs), which does all that itself.
//! While one of the job in front has it, and no command of the shell reads, typed
//! bytes go there as they are. What was typed and not read is always with the one
//! that gets what is typed next, so nothing is lost and nothing comes twice.

use crate::frame::{DATA, MAX_PAYLOAD, WINDOW};
use crate::job::{Job, Trapped, cancelled};
use crate::link::Outbox;
use crate::pty::{Modes, Pty};
use crate::signals;
use crate::width;
use std::collections::VecDeque;
use std::io;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread;
use std::time::{Duration, Instant};

/// Typed bytes kept for a command that does not read them.
const TYPED_LIMIT: usize = 1 << 20;

/// ^D: what was typed before it can be read, and if that is nothing the input ends there.
const END: u8 = 4;
/// ^L, and Clear in the pane's menu.
const CLEAR: u8 = 0x0c;
const CLEARED: &[u8] = b"\x1b[H\x1b[2J";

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
    front: Option<Front>,
    /// Lines that have ended, but something of a `< <(...)` in them goes on.
    left: Vec<Arc<Job>>,
    /// Between the lines: which signals the shell that is typed into has traps for, and those that came for them.
    traps: Trapped,
    kept: Vec<i32>,
    /// Cooked: the line being typed, then whole lines. An `END` among these is where ^D was typed.
    line: Vec<u8>,
    ready: VecDeque<u8>,
    /// What programs have, from the first one on.
    pty: Option<Arc<Pty>>,
    /// It has what was typed.
    given: bool,
    /// The last byte was ^V: the next one is no key.
    literal: bool,
    /// Typed, and there is no room for it yet.
    waiting: VecDeque<u8>,
}

/// The line that runs. All of this is about its own programs and commands: some may outlive it, and then they count no more.
struct Front {
    job: Arc<Job>,
    /// How many programs have the terminal now, and how many commands of the shell read beside them.
    programs: usize,
    readers: usize,
    /// And how many of its programs may have written there what is not shown yet: one that has ended counts until it is.
    writers: usize,
    /// What the terminal did before the first of these programs came, and whether a signal ended one of them.
    before: Option<Modes>,
    broken: bool,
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
            left: Vec::new(),
            traps: Trapped::default(),
            kept: Vec::new(),
            line: Vec::new(),
            ready: VecDeque::new(),
            pty: None,
            given: false,
            literal: false,
            waiting: VecDeque::new(),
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
        if state.given {
            state.pass_on(bytes, &mut echo);
        } else {
            for &byte in bytes {
                if state.front.is_some() && !state.raw {
                    state.cook(byte, &mut echo);
                } else if state.keys.len() < TYPED_LIMIT {
                    state.keys.push_back(byte);
                }
            }
            // `stty -echo` is for the shell's own commands too.
            if !echo.is_empty() && state.pty.as_ref().is_some_and(|pty| !pty.modes().has(libc::ECHO)) {
                echo.clear();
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
        if let Some(pty) = &state.pty {
            let is_new = pty.resize(state.cols, state.rows);
            if let Some(front) = &state.front {
                front.job.has_size(is_new);
            }
        }
        self.changed.notify_all();
    }

    pub fn drawn(&self, bytes: usize) {
        let mut state = self.lock();
        state.undrawn = state.undrawn.saturating_sub(bytes);
        self.changed.notify_all();
    }

    pub fn signal(&self, signal: i32) {
        let state = self.lock();
        match state.front.as_ref().map(|front| &front.job) {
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
        let front = state.front.as_ref().map(|front| front.job.clone());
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
        let left = std::mem::take(&mut state.left);
        state.front.iter().map(|front| &front.job).chain(&left).for_each(|job| job.hang_up());
        if let Some(pty) = &state.pty {
            pty.wake();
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
        state.front = Some(Front { job: job.clone(), programs: 0, readers: 0, writers: 0, before: None, broken: false });
        state.kept.drain(..).for_each(|signal| job.tell(signal, false));
        state.uncooked_to_cooked();
    }

    /// The shell reads again: what the command left unread was typed for it.
    pub fn end(&self) {
        let mut state = self.lock();
        state.left.retain(|job| job.is_busy());
        if let Some(Front { job, .. }) = state.front.take() {
            state.traps = job.trapped();
            job.line_is_over();
            if job.is_busy() {
                state.left.push(job);
            }
        }
        (state.raw, state.hidden) = (false, false);
        // Also from a program that goes on.
        state.hand_over();
        self.changed.notify_all();
        let unread: Vec<u8> = state.ready.drain(..).filter(|&byte| byte != END).map(|byte| if byte == b'\n' { b'\r' } else { byte }).collect();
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
        state.hand_over();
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

    // ---------------------------------------------------------------- programs

    /// Their terminal: the first who asks makes it. None: the system has none.
    pub fn terminal(self: &Arc<Tty>) -> Option<Arc<Pty>> {
        let mut state = self.lock();
        // Tests say what a system without any does.
        if state.pty.is_none() && !self.unattended && !state.closed && !(cfg!(test) && self.term == "pipes") {
            let pty = Arc::new(Pty::open(state.cols, state.rows).ok()?);
            let (tty, pty_) = (self.clone(), pty.clone());
            thread::Builder::new().spawn(move || tty.show_all(&pty_)).ok()?;
            state.pty = Some(pty);
        }
        state.pty.clone()
    }

    /// For a program of `job` that is about to start.
    pub fn lend(self: &Arc<Tty>, job: &Arc<Job>) -> Option<Loan> {
        let pty = self.terminal()?;
        let mut state = self.lock();
        let front = state.front_of(job);
        let in_front = front.is_some();
        if let Some(front) = front {
            front.before.get_or_insert_with(|| pty.modes());
            front.programs += 1;
            front.writers += 1;
            state.hand_over();
        }
        Some(Loan { tty: self.clone(), pty, job: job.clone(), in_front })
    }

    /// What programs write goes to the page as it is, until the pane closes.
    fn show_all(&self, pty: &Pty) {
        let mut buffer = [0; 8192];
        loop {
            let (closed, waits) = {
                let state = self.lock();
                (state.closed, !state.waiting.is_empty())
            };
            let Some(count) = (!closed).then(|| pty.read(&mut buffer, waits).ok()).flatten() else { break };
            if waits && !self.lock().feed() && count == 0 {
                thread::sleep(Duration::from_millis(10));
            }
            if self.show(&buffer[..count], false, None).is_err() {
                break;
            }
            pty.is_shown();
        }
        pty.hang_up();
    }

    // ---------------------------------------------------------------- commands

    /// A command of the shell in `job` reads what is typed from now on: no program gets that until this is dropped.
    pub fn reading(self: &Arc<Tty>, job: &Arc<Job>) -> Option<Reading> {
        let mut state = self.lock();
        state.front_of(job)?.readers += 1;
        state.hand_over();
        Some(Reading(self.clone(), job.clone()))
    }

    /// At most one cooked line, as a tty gives it; 0 at ^D, and for what is left of a line that has ended. Err when `stop`
    /// says so, or at `until`.
    pub fn read(&self, out: &mut [u8], job: &Job, until: Option<Instant>, stop: impl Fn() -> bool) -> io::Result<usize> {
        let mut state = self.lock();
        loop {
            if job.is_over() {
                return Ok(0);
            }
            if !state.ready.is_empty() {
                let line = state.ready.iter().position(|&byte| matches!(byte, b'\n' | END)).unwrap_or(state.ready.len());
                let count = (line + (state.ready.get(line) == Some(&b'\n')) as usize).min(out.len());
                for (to, byte) in out.iter_mut().zip(state.ready.drain(..count)) {
                    *to = byte;
                }
                // It ends this line, or is all there is to it.
                if !out[..count].ends_with(b"\n") && state.ready.front() == Some(&END) {
                    state.ready.pop_front();
                }
                return Ok(count);
            }
            if state.closed {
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
        !state.ready.is_empty() || state.closed
    }

    /// Lines a program was given and did not read.
    pub fn unread(&self, bytes: &[u8]) {
        let mut state = self.lock();
        if bytes.last().is_some_and(|&byte| byte != b'\n') {
            state.ready.push_front(END);
        }
        for &byte in bytes.iter().rev() {
            state.ready.push_front(byte);
        }
    }

    /// Shows `bytes`; waits while the browser is too far behind. With a job, ^C ends the wait.
    ///
    /// What the programs of the line have written to their terminal by now comes first, and the echo of what they have
    /// read: it goes another way, through `show_all`.
    pub fn write(&self, bytes: &[u8], job: Option<&Job>) -> io::Result<()> {
        let pty = {
            let state = self.lock();
            if state.front.as_ref().is_some_and(|front| front.writers > 0) { state.pty.clone() } else { None }
        };
        if let Some(pty) = pty {
            pty.drain(|| job.is_some_and(Job::is_cancelled));
        }
        self.show(bytes, true, job)
    }

    fn show(&self, bytes: &[u8], needs_returns: bool, job: Option<&Job>) -> io::Result<()> {
        for piece in bytes.chunks(MAX_PAYLOAD / 2) {
            let mut state = self.lock();
            let shown = if needs_returns { with_returns(piece, state.last) } else { piece.to_vec() };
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

    pub fn is_in_front(&self, job: &Job) -> bool {
        self.lock().front_of(job).is_some()
    }

    /// After a program of `job` that a signal ended: it had no chance to tidy up.
    pub fn reset_modes(&self, job: &Job) {
        if self.is_in_front(job) && !self.unattended {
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

/// A program has the terminal, until this is dropped.
pub struct Loan {
    tty: Arc<Tty>,
    pub pty: Arc<Pty>,
    job: Arc<Job>,
    /// It is of the job in front: it gets what is typed, and may have the terminal for its own.
    pub in_front: bool,
}

impl Loan {
    /// A signal ended the program: it had no chance to tidy up.
    pub fn is_broken(&self) {
        if let Some(front) = self.tty.lock().front_of(&self.job) {
            front.broken = true;
        }
    }
}

impl Drop for Loan {
    /// All that the program wrote is shown then, and what it did not read is the shell's again.
    fn drop(&mut self) {
        let mut state = self.tty.lock();
        let mut broken = None;
        if let Some(front) = state.front_of(&self.job).filter(|_| self.in_front) {
            front.programs -= 1;
            // As bash does it: what a program leaves that ends by itself stays, as after `stty`.
            if front.programs == 0 {
                broken = front.before.take().filter(|_| std::mem::take(&mut front.broken));
            }
        }
        state.hand_over();
        if let Some(before) = &broken {
            self.pty.set_modes(before);
        }
        drop(state);
        self.pty.drain(|| false);
        if let Some(front) = self.tty.lock().front_of(&self.job).filter(|_| self.in_front) {
            front.writers -= 1;
        }
        if broken.is_some() {
            let _ = self.tty.write(RESET_MODES.as_bytes(), None);
        }
    }
}

/// See `Tty::reading`.
pub struct Reading(Arc<Tty>, Arc<Job>);

impl Drop for Reading {
    fn drop(&mut self) {
        let mut state = self.0.lock();
        if let Some(front) = state.front_of(&self.1) {
            front.readers -= 1;
        }
        state.hand_over();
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
    /// None: the job is in the background, or was in a line that has ended.
    fn front_of(&mut self, job: &Job) -> Option<&mut Front> {
        self.front.as_mut().filter(|front| std::ptr::eq(&*front.job, job.root()))
    }

    /// What was typed and not read goes to the program in front, or comes back from there.
    fn hand_over(&mut self) {
        let given = !self.raw && self.front.as_ref().is_some_and(|front| front.programs > 0 && front.readers == 0);
        let Some(pty) = self.pty.clone().filter(|_| given != self.given) else { return };
        self.given = given;
        self.literal = false;
        if given {
            // As it was typed: a program may want the key itself.
            let mut typed: Vec<u8> = self.ready.drain(..).map(|byte| if byte == b'\n' { b'\r' } else { byte }).collect();
            typed.append(&mut self.line);
            if !typed.is_empty() {
                let count = pty.write_unseen(&typed);
                self.waiting.extend(&typed[count..]);
                if count < typed.len() {
                    pty.wake();
                }
            }
        } else {
            let typed = pty.take_unread();
            // It is shown already, or was never to be. A ^C among it was for a program that has ended.
            for byte in typed.into_iter().chain(std::mem::take(&mut self.waiting)).filter(|byte| !matches!(byte, 3 | 0x1c)) {
                self.cook(byte, &mut Vec::new());
            }
        }
    }

    /// Typed for a program: its terminal sees to it, but for the keys that send a signal. The shell needs to know of these,
    /// and there may be programs beside the one that the terminal knows of. Each gets it once. And as `cook` does it, ^L
    /// clears the screen where a program reads whole lines, and is not for that.
    fn pass_on(&mut self, bytes: &[u8], echo: &mut Vec<u8>) {
        let Some(pty) = self.pty.clone() else { return };
        let modes = pty.modes();
        let in_lines = modes.has(libc::ICANON);
        let mut rest = bytes;
        while !rest.is_empty() {
            let key = rest.iter().position(|&byte| {
                let is_literal = std::mem::take(&mut self.literal);
                self.literal = !is_literal && in_lines && modes.has(libc::IEXTEN) && modes.is(byte, libc::VLNEXT);
                !is_literal && (modes.signal(byte).is_some() || (byte == CLEAR && in_lines))
            });
            let (text, after) = rest.split_at(key.unwrap_or(rest.len()));
            self.waiting.extend(&text[..text.len().min(TYPED_LIMIT - self.waiting.len().min(TYPED_LIMIT))]);
            self.feed();
            let Some((&byte, after)) = after.split_first() else { break };
            rest = after;
            let Some(signal) = modes.signal(byte) else {
                echo.extend_from_slice(CLEARED);
                continue;
            };
            if !modes.has(libc::NOFLSH) {
                self.waiting.clear();
                pty.flush(&modes);
            }
            if modes.has(libc::ECHO) {
                if modes.has(libc::ECHOCTL) { show(byte, echo) } else { echo.push(byte) }
            }
            if let Some(Front { job, .. }) = &self.front {
                if signal == libc::SIGINT { job.interrupt() } else { job.signal(libc::SIGQUIT) }
            }
        }
        if !self.waiting.is_empty() {
            pty.wake();
        }
    }

    /// False: there is still no room for what waits.
    fn feed(&mut self) -> bool {
        let Some(pty) = &self.pty else { return true };
        let count = if self.waiting.is_empty() { 0 } else { pty.write(self.waiting.make_contiguous()) };
        self.waiting.drain(..count);
        count > 0
    }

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
                if let Some(Front { job, .. }) = &self.front {
                    if byte == 3 { job.interrupt() } else { job.signal(libc::SIGQUIT) }
                }
            }
            END => {
                self.ready.extend(self.line.drain(..));
                self.ready.push_back(END);
            }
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
            CLEAR => {
                echo.extend_from_slice(CLEARED);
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
                        b'\r' => self.start = true,
                        // Also LF: without a CR before it, as from a program that left raw mode on, it only goes down.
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
    use std::io::Write;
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
        let count = tty.read(&mut buffer, &Job::new(), None, || true).unwrap();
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
        assert!(tty.read(&mut [0; 9], &Job::new(), None, || true).is_err(), "a line not ended yet is not readable");
        tty.typed(b"\x04");
        assert_eq!(line(&tty), "third");
        tty.typed(b"\x04");
        assert_eq!(line(&tty), "", "^D on an empty line is the end");
        assert!(!tty.is_ready());
        tty.typed(b"more\r");
        assert!(tty.is_ready());
        assert_eq!(line(&tty), "more\n", "but not for ever");
        tty.typed(b"one\r\x04two\x04\x04\x04three\r\x04");
        assert_eq!([(); 7].map(|()| line(&tty)), ["one\n", "", "two", "", "", "three\n", ""], "each where it was typed");
        assert!(!tty.is_ready());
        tty.typed(b"four\x04five\r");
        assert_eq!(tty.read(&mut [0; 4], &Job::new(), None, || true).unwrap(), 4);
        assert_eq!(line(&tty), "five\n", "it was the end of a full piece");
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
        tty.typed(b"b\r\x04ls\rp");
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
        assert!(tty.read(&mut [0; 9], &Job::new(), None, || job.is_cancelled()).is_err());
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
    fn a_command_waits_for_what_programs_have_written() {
        let ends: [fn(&Tty); 3] = [|tty| tty.drawn(WINDOW), |tty| tty.typed(b"\x03"), Tty::close];
        for (end, is_shown) in ends.into_iter().zip([true, false, false]) {
            let (tty, outbox) = tty();
            let (tty, job) = (Arc::new(tty), Job::new());
            tty.begin(&job);
            let loan = tty.lend(&job).unwrap();
            // The browser draws nothing more.
            tty.write(&vec![b'x'; WINDOW], None).unwrap();
            loan.pty.file().write_all(b"a").unwrap();
            let writer = thread::spawn({
                let tty = tty.clone();
                move || tty.write(b"b", Some(&job))
            });
            thread::sleep(Duration::from_millis(30));
            assert!(!writer.is_finished());
            end(&tty);
            assert_eq!(writer.join().unwrap().is_ok(), is_shown);
            assert_eq!(shown(&outbox).ends_with("xab"), is_shown);
            tty.close();
        }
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
        assert_eq!(tty.read(&mut [0; 4], &Job::new(), None, || false).unwrap(), 0);
        assert!(matches!(tty.keys(None), Keys::Closed));
    }
}
