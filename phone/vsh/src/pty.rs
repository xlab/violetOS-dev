//! A terminal that programs take for one: a pseudo-terminal of the system. `isatty` is true on it, and a program may
//! turn off echo and line editing, ask for the size and hear of a new one. A pane has one from its first program on
//! (tty.rs), and shows what comes out of it as it is.
//!
//! A system without /dev/ptmx has none, and programs get pipes there (program.rs).

use crate::bytes::to_os;
use crate::signals::kill;
use crate::streams::{LOOK_AGAIN, arrives, pipe, set_nonblocking};
use std::ffi::{CStr, CString, OsStr};
use std::fs::{File, OpenOptions};
use std::io::{self, ErrorKind, Read, Write};
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::process::Command;
use std::sync::{Condvar, Mutex, RwLock};
use std::thread;
use std::time::{Duration, Instant};

#[cfg(test)]
mod tests;

/// More than a pty holds of what was written to it: 64 KiB on the phone.
const HOLDS: usize = 1 << 17;
/// How long Linux may take to pass on what was written into a pty: it leaves that to another thread.
const PASSING: Duration = Duration::from_millis(100);
/// What Linux keeps of the typed text that nobody reads.
const UNREAD: usize = 4095;

/// Stands for a key that there is not.
pub const NO_KEY: libc::cc_t = if cfg!(target_os = "linux") { 0 } else { 0xff };
/// The libc crate has it only for Linux.
const POSIX_SPAWN_SETSID: libc::c_int = if cfg!(target_os = "linux") { 0x80 } else { 0x400 };

pub struct Pty {
    /// None once it has hung up.
    master: RwLock<Option<File>>,
    /// What programs have. This one stays open: without any the other end is at its end too.
    slave: File,
    /// `/dev/pts/3`
    pub name: String,
    waker: File,
    woken: File,
    output: Mutex<Output>,
    changed: Condvar,
}

/// How many bytes programs have written, as far as the shell knows.
#[derive(Default)]
struct Output {
    taken: usize,
    shown: usize,
    over: bool,
}

impl Pty {
    pub fn open(cols: usize, rows: usize) -> io::Result<Pty> {
        let master = open("/dev/ptmx")?;
        let name = name_of(&master)?;
        let slave = open(&name)?;
        if let Some(mut modes) = Modes::of(&slave) {
            modes.make_sane();
            modes.set(&slave)?;
        }
        set_size(&slave, cols, rows)?;
        let (woken, waker) = pipe()?;
        set_nonblocking(&waker);
        Ok(Pty { master: RwLock::new(Some(master)), slave, name, waker, woken, output: Mutex::default(), changed: Condvar::new() })
    }

    /// What `stty` works on.
    pub fn file(&self) -> &File {
        &self.slave
    }

    pub fn modes(&self) -> Modes {
        Modes::of(&self.slave).unwrap_or(Modes(unsafe { std::mem::zeroed() }))
    }

    pub fn set_modes(&self, modes: &Modes) {
        let _ = modes.set(&self.slave);
    }

    /// False: it had that size.
    pub fn resize(&self, cols: usize, rows: usize) -> bool {
        let before = size(&self.slave);
        let _ = set_size(&self.slave, cols, rows);
        size(&self.slave) != before
    }

    fn with_master<T>(&self, run: impl FnOnce(&File) -> T) -> Option<T> {
        self.master.read().unwrap().as_ref().map(run)
    }

    // ---------------------------------------------------------------- what is typed

    /// Types into it, and says how much of that it took. Never waits.
    pub fn write(&self, bytes: &[u8]) -> usize {
        match self.with_master(|mut master| master.write(bytes)) {
            Some(Ok(count)) => count,
            Some(Err(error)) if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) => 0,
            // Nobody will ever read it.
            _ => bytes.len(),
        }
    }

    /// The same for text that was typed and shown before, so that it is not shown again. For when no program has it yet.
    pub fn write_unseen(&self, typed: &[u8]) -> usize {
        let before = self.modes();
        let mut quiet = before;
        // Nor is anything in it a key for the terminal any more, but for those that end or change a line.
        quiet.0.c_lflag &= !(libc::ECHO | libc::ECHONL | libc::ISIG | libc::IEXTEN);
        quiet.0.c_iflag &= !libc::IXON;
        self.set_modes(&quiet);
        let count = self.write(typed);
        // Until all of it has arrived. A line that is not ended yet cannot be seen, and arrives with the one before it.
        let there = &typed[..count.min(UNREAD)];
        let whole = match there.iter().rposition(|byte| matches!(byte, b'\r' | 4)) {
            _ if !before.has(libc::ICANON) => there.len(),
            // A ^D is not counted.
            Some(last) => there[..=last].iter().filter(|&&byte| byte != 4).count(),
            None => 0,
        };
        let until = Instant::now() + PASSING;
        // Linux passes everything on before it says that there is nothing.
        arrives(&self.slave, Instant::now());
        while readable(&self.slave) < whole && Instant::now() < until {
            thread::sleep(Duration::from_micros(200));
        }
        self.set_modes(&before);
        count
    }

    /// What was typed and not read, also of a line that is not ended yet. The key that ends the input is ^D in it.
    pub fn take_unread(&self) -> Vec<u8> {
        // What was typed just now is still to be shown. Linux passes it on before it says that there is no line; macOS has done
        // so, and would show again what is there.
        if cfg!(target_os = "linux") {
            arrives(&self.slave, Instant::now());
        }
        let before = self.modes();
        let mut raw = before;
        raw.make_raw();
        // Another program may be writing.
        raw.0.c_oflag = before.0.c_oflag;
        self.set_modes(&raw);
        let mut typed = Vec::new();
        let _ = (&self.slave).read_to_end(&mut typed);
        self.set_modes(&before);
        if before.has(libc::ICANON) {
            // ^D is there as 0 on Linux, and elsewhere as itself.
            typed.iter_mut().filter(|byte| **byte == 0 || before.is(**byte, libc::VEOF)).for_each(|byte| *byte = 4);
        }
        typed
    }

    /// ^C: what is on its way in and out is dropped, and output that ^S has stopped goes on.
    pub fn flush(&self, modes: &Modes) {
        unsafe { libc::tcflush(self.slave.as_raw_fd(), libc::TCIOFLUSH) };
        if modes.0.c_iflag & libc::IXON != 0 {
            self.write(&modes.0.c_cc[libc::VSTART..=libc::VSTART]);
        }
    }

    // ---------------------------------------------------------------- what programs write

    /// Waits for some of it; or for `wake`; or, when more `waits` to be typed, for room. 0: not for output.
    pub fn read(&self, buffer: &mut [u8], waits: bool) -> io::Result<usize> {
        let over = || io::Error::from(ErrorKind::BrokenPipe);
        self.with_master(|mut master| {
            let events = libc::POLLIN | if waits { libc::POLLOUT } else { 0 };
            let mut ends = [libc::pollfd { fd: master.as_raw_fd(), events, revents: 0 }, libc::pollfd { fd: self.woken.as_raw_fd(), events: libc::POLLIN, revents: 0 }];
            unsafe { libc::poll(ends.as_mut_ptr(), 2, -1) };
            if ends[1].revents != 0 {
                let _ = (&self.woken).read(&mut [0; 64]);
            }
            if ends[0].revents & !libc::POLLOUT == 0 {
                return Ok(0);
            }
            let mut output = self.output.lock().unwrap();
            match master.read(buffer) {
                Ok(0) => Err(over()),
                Ok(count) => {
                    output.taken += count;
                    Ok(count)
                }
                Err(error) if matches!(error.kind(), ErrorKind::WouldBlock | ErrorKind::Interrupted) => Ok(0),
                Err(error) => Err(error),
            }
        })
        .unwrap_or_else(|| Err(over()))
    }

    /// The page has what `read` gave.
    pub fn is_shown(&self) {
        let mut output = self.output.lock().unwrap();
        output.shown = output.taken;
        self.changed.notify_all();
    }

    pub fn wake(&self) {
        let _ = (&self.waker).write(&[0]);
    }

    /// Waits until everything is shown that was written until now, and the echo of all that a program has read; or until
    /// `stop` says so. What a program in the background goes on writing does not count, so this ends after as much as can
    /// have been there.
    pub fn drain(&self, stop: impl Fn() -> bool) {
        // A program has a line before Linux has passed on the echo of it. Any write does that first, also one of nothing.
        let _ = (&self.slave).write(&[]);
        let mut output = self.output.lock().unwrap();
        let enough = output.shown + HOLDS;
        let has_more = || self.with_master(|master| arrives(master, Instant::now())).unwrap_or(false);
        while !output.over && output.shown < enough && (output.shown < output.taken || has_more()) && !stop() {
            output = self.changed.wait_timeout(output, LOOK_AGAIN).unwrap().0;
        }
    }

    // ---------------------------------------------------------------- programs

    /// Starts a program that has this terminal wherever `ends` names no file. It leads a session of its own. The terminal
    /// belongs to the first of them that `owns` it: that one finds it as /dev/tty.
    ///
    /// std has no way to do this without a fork, which the phone may have no app slot for.
    pub fn spawn(&self, command: &Command, called: Option<&str>, ends: [Option<&File>; 3], owns: bool) -> io::Result<i32> {
        let text = |parts: &[&OsStr]| CString::new(parts.iter().map(|part| part.as_bytes()).collect::<Vec<_>>().concat()).map_err(io::Error::from);
        let program = text(&[command.get_program()])?;
        let called = called.map(to_os);
        let name = called.as_deref().unwrap_or(command.get_program());
        let arguments = [name].into_iter().chain(command.get_args()).map(|word| text(&[word])).collect::<io::Result<Vec<_>>>()?;
        let variables = command.get_envs().filter_map(|(name, value)| Some([name, OsStr::new("="), value?]));
        let variables = variables.map(|parts| text(&parts)).collect::<io::Result<Vec<_>>>()?;
        let list = |texts: &[CString]| texts.iter().map(|text| text.as_ptr().cast_mut()).chain([std::ptr::null_mut()]).collect::<Vec<_>>();
        let (arguments_, variables_, terminal) = (list(&arguments), list(&variables), text(&[OsStr::new(&self.name)])?);
        // Only a program that opens it itself can own it. The others get it open: macOS would let that wait for ever when the
        // pane closes meanwhile.
        let theirs = if owns { None } else { Some(open(&self.name)?) };
        if let Some(theirs) = &theirs {
            unsafe { libc::fcntl(theirs.as_raw_fd(), libc::F_SETFL, 0) };
        }

        let done = |error: libc::c_int| if error == 0 { Ok(()) } else { Err(io::Error::from_raw_os_error(error)) };
        let mut pid = 0;
        unsafe {
            let (mut how, mut actions, mut signals) = (std::mem::zeroed(), std::mem::zeroed(), std::mem::zeroed());
            done(libc::posix_spawnattr_init(&mut how))?;
            done(libc::posix_spawn_file_actions_init(&mut actions))?;
            let mut start = || {
                // As std does it: Rust itself takes no notice of SIGPIPE.
                libc::sigemptyset(&mut signals);
                done(libc::posix_spawnattr_setsigmask(&mut how, &signals))?;
                libc::sigaddset(&mut signals, libc::SIGPIPE);
                done(libc::posix_spawnattr_setsigdefault(&mut how, &signals))?;
                let flags = POSIX_SPAWN_SETSID | libc::POSIX_SPAWN_SETSIGDEF as libc::c_int | libc::POSIX_SPAWN_SETSIGMASK as libc::c_int;
                done(libc::posix_spawnattr_setflags(&mut how, flags as libc::c_short))?;
                let mut opened = theirs.as_ref().map(File::as_raw_fd);
                for (to, end) in (0..).zip(ends) {
                    done(match end.map(File::as_raw_fd).or(opened) {
                        Some(from) => libc::posix_spawn_file_actions_adddup2(&mut actions, from, to),
                        None => {
                            opened = Some(to);
                            libc::posix_spawn_file_actions_addopen(&mut actions, to, terminal.as_ptr(), libc::O_RDWR, 0)
                        }
                    })?;
                }
                done(libc::posix_spawn(&mut pid, program.as_ptr(), &actions, &how, arguments_.as_ptr(), variables_.as_ptr()))
            };
            let started = start();
            libc::posix_spawn_file_actions_destroy(&mut actions);
            libc::posix_spawnattr_destroy(&mut how);
            started.map(|()| pid)
        }
    }

    /// Whether it belongs to the session of that program.
    pub fn is_owned_by(&self, pid: i32) -> bool {
        self.with_master(|master| unsafe { libc::tcgetsid(master.as_raw_fd()) }) == Some(pid)
    }

    /// Signals a program that was started here, and its group. What a key says is for whatever it runs in front of itself:
    /// a shell or a debugger puts that in a group of its own. KILL is for all that it has started.
    pub fn signal(&self, pid: i32, signal: i32) {
        let front = || self.with_master(|master| unsafe { libc::tcgetpgrp(master.as_raw_fd()) }).filter(|&group| group > 0);
        let group = match signal {
            libc::SIGINT | libc::SIGQUIT | libc::SIGWINCH if self.is_owned_by(pid) => front().unwrap_or(pid),
            _ => pid,
        };
        if signal == libc::SIGKILL {
            members(pid).for_each(|member| drop(kill(member, signal)));
        }
        if kill(-group, signal).is_err() {
            let _ = kill(pid, signal);
        }
    }

    /// The pane has closed. The system tells those whose terminal it is (SIGHUP), and nobody can read or write any more.
    pub fn hang_up(&self) {
        *self.master.write().unwrap() = None;
        self.output.lock().unwrap().over = true;
        self.changed.notify_all();
    }
}

/// All processes of a session. Those that the system does not show are not among them.
fn members(session: i32) -> impl Iterator<Item = i32> {
    let processes = std::fs::read_dir("/proc").into_iter().flatten().flatten();
    let pids = processes.filter_map(|process| process.file_name().to_str()?.parse().ok());
    pids.filter(move |&pid| unsafe { libc::getsid(pid) } == session)
}

/// Not for the shell's own session, which would get it as its terminal.
fn open(name: &str) -> io::Result<File> {
    OpenOptions::new().read(true).write(true).custom_flags(libc::O_NOCTTY | libc::O_NONBLOCK).open(name)
}

/// Makes the other end usable, and says what it is called.
fn name_of(master: &File) -> io::Result<String> {
    unsafe extern "C" {
        fn ptsname_r(fd: libc::c_int, name: *mut libc::c_char, size: libc::size_t) -> libc::c_int;
    }
    let (fd, mut name) = (master.as_raw_fd(), [0; 128]);
    unsafe {
        if libc::grantpt(fd) != 0 || libc::unlockpt(fd) != 0 || ptsname_r(fd, name.as_mut_ptr(), name.len()) != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(CStr::from_ptr(name.as_ptr()).to_string_lossy().into_owned())
    }
}

/// What a terminal is called.
pub fn name(terminal: &File) -> Option<String> {
    let mut name = [0; 128];
    let result = unsafe { libc::ttyname_r(terminal.as_raw_fd(), name.as_mut_ptr(), name.len()) };
    (result == 0).then(|| unsafe { CStr::from_ptr(name.as_ptr()) }.to_string_lossy().into_owned())
}

fn readable(file: &File) -> usize {
    let mut count: libc::c_int = 0;
    unsafe { libc::ioctl(file.as_raw_fd(), libc::FIONREAD, &mut count) };
    count.max(0) as usize
}

/// (columns, rows) of a terminal. None: it is not one.
pub fn size(file: &File) -> Option<(usize, usize)> {
    let mut size: libc::winsize = unsafe { std::mem::zeroed() };
    let result = unsafe { libc::ioctl(file.as_raw_fd(), libc::TIOCGWINSZ, &mut size) };
    (result == 0).then_some((size.ws_col as usize, size.ws_row as usize))
}

pub fn set_size(file: &File, cols: usize, rows: usize) -> io::Result<()> {
    let limited = |count: usize| count.clamp(1, u16::MAX as usize) as u16;
    let size = libc::winsize { ws_col: limited(cols), ws_row: limited(rows), ws_xpixel: 0, ws_ypixel: 0 };
    if unsafe { libc::ioctl(file.as_raw_fd(), libc::TIOCSWINSZ, &size) } == 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
}

/// What a terminal does with what goes through it: echo, line editing, ^C, line ends.
#[derive(Clone, Copy)]
pub struct Modes(pub libc::termios);

impl Modes {
    pub fn of(file: &File) -> Option<Modes> {
        let mut modes: libc::termios = unsafe { std::mem::zeroed() };
        let result = unsafe { libc::tcgetattr(file.as_raw_fd(), &mut modes) };
        // macOS would show again what it has.
        modes.c_lflag &= !libc::PENDIN;
        (result == 0).then_some(Modes(modes))
    }

    pub fn set(&self, file: &File) -> io::Result<()> {
        if unsafe { libc::tcsetattr(file.as_raw_fd(), libc::TCSANOW, &self.0) } == 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
    }

    /// ECHO, ICANON and the like.
    pub fn has(&self, flag: libc::tcflag_t) -> bool {
        self.0.c_lflag & flag != 0
    }

    /// Whether a typed byte is that key.
    pub fn is(&self, byte: u8, key: usize) -> bool {
        byte != NO_KEY && self.0.c_cc[key] == byte
    }

    /// The signal that a typed byte stands for, of those that the shell sees to itself.
    pub fn signal(&self, byte: u8) -> Option<i32> {
        let keys = [(libc::VINTR, libc::SIGINT), (libc::VQUIT, libc::SIGQUIT)];
        keys.into_iter().find(|(key, _)| self.has(libc::ISIG) && self.is(byte, *key)).map(|(_, signal)| signal)
    }

    /// `stty sane`, for UTF-8.
    pub fn make_sane(&mut self) {
        use libc::*;
        let modes = &mut self.0;
        modes.c_iflag &= !(IGNBRK | PARMRK | INPCK | ISTRIP | INLCR | IGNCR | IXOFF);
        modes.c_iflag |= BRKINT | ICRNL | IXON | IMAXBEL | IUTF8;
        modes.c_oflag &= !(OCRNL | ONOCR | ONLRET);
        modes.c_oflag |= OPOST | ONLCR;
        modes.c_cflag &= !(CSIZE | PARENB | CSTOPB);
        modes.c_cflag |= CS8 | CREAD;
        modes.c_lflag &= !(ECHONL | NOFLSH | TOSTOP | ECHOPRT);
        modes.c_lflag |= ISIG | ICANON | IEXTEN | ECHO | ECHOE | ECHOK | ECHOCTL | ECHOKE;
        let keys = [
            (VINTR, 0x03), (VQUIT, 0x1c), (VERASE, 0x7f), (VKILL, 0x15), (VEOF, 0x04), (VSTART, 0x11), (VSTOP, 0x13), (VSUSP, 0x1a),
            (VREPRINT, 0x12), (VDISCARD, 0x0f), (VWERASE, 0x17), (VLNEXT, 0x16), (VEOL, NO_KEY), (VEOL2, NO_KEY), (VMIN, 1), (VTIME, 0),
        ];
        keys.into_iter().for_each(|(key, value)| modes.c_cc[key] = value);
    }

    pub fn make_raw(&mut self) {
        unsafe { libc::cfmakeraw(&mut self.0) };
        (self.0.c_cc[libc::VMIN], self.0.c_cc[libc::VTIME]) = (1, 0);
    }
}
