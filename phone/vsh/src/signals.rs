//! Signals that other processes send to this one while it is a shell for one of them (standalone.rs).
//!
//! Whoever stops a shell may mean its process alone, as `kill PID` and most languages do, or may signal its group or
//! everything it has started, and nobody tells the shell which. A program that has the signal already must not get it
//! again: the second ends many of them in the middle of tidying up. So the shell itself hears of a signal at once, and
//! what it runs gets it only if it still runs a little later. Whatever is not in the middle of tidying up has ended by
//! then if it got the signal itself. When a program does end of it, all have got it. ^C is always for all, and as in
//! bash no program gets one from the shell.
//!
//! The handler may do little: it counts and writes to a pipe, and a thread does the rest. Until that has caught up no
//! shell starts its next command (`settle`).

use crate::job::Job;
use crate::streams::{arrives, pipe};
use crate::tty::Tty;
use std::fs::File;
use std::io::{self, Read};
use std::os::fd::AsRawFd;
use std::sync::atomic::{AtomicI32, AtomicU64, AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

/// When the signal is passed on to a program: there is a trap, so what runs may come to its end,
const LATER: Duration = Duration::from_secs(1);
/// or there is none, and whoever ended the shell waits.
const SOON: Duration = Duration::from_millis(300);
/// A program that a signal ended may be heard of before the shell's own copy of that comes, by up to this.
const COMING: Duration = Duration::from_millis(30);
/// Who still sends signals after this does not want to wait for `trap ... EXIT` any more.
const PATIENCE: Duration = Duration::from_secs(3);

/// Without a trap the shell sees to these all the same: it ends what it runs and runs `trap ... EXIT` first.
const CAUGHT: [i32; 7] = [libc::SIGHUP, libc::SIGINT, libc::SIGQUIT, libc::SIGUSR1, libc::SIGUSR2, libc::SIGALRM, libc::SIGTERM];

/// Where the handler writes, once this process is a shell for another one.
static WRITER: AtomicI32 = AtomicI32::new(-1);
/// How many have come, and how many of them the shell has heard of.
static COME: AtomicUsize = AtomicUsize::new(0);
static HEARD: AtomicUsize = AtomicUsize::new(0);
/// Those that were a ^C.
static INTERRUPTS: AtomicUsize = AtomicUsize::new(0);
/// Those that are not passed on yet.
static STOPS: Mutex<Vec<Stop>> = Mutex::new(Vec::new());
/// Which ones other processes have sent, as bits.
static SENT: AtomicU64 = AtomicU64::new(0);
/// Programs that `kill` in this shell has signalled: how they end says nothing about anybody else.
static KILLED: Mutex<Vec<i32>> = Mutex::new(Vec::new());

struct Stop {
    signal: i32,
    /// It was the how manieth of all.
    count: usize,
    due: Instant,
    /// The programs have got it themselves: one of them ended of it, or it is a ^C.
    shared: bool,
}

/// Who a signal is from, as far as the system says it.
const UNKNOWN: u8 = 0;
const PARENT: u8 = 1;
const OTHER: u8 = 2;
const ITSELF: u8 = 3;

/// What this process does when the signal comes. Programs it starts take no notice of those that it ignores either.
pub enum How {
    Told,
    Ignored,
    Usual,
}

extern "C" fn caught(signal: i32, about: *mut libc::siginfo_t, _: *mut libc::c_void) {
    INTERRUPTS.fetch_add((signal == libc::SIGINT) as usize, SeqCst);
    COME.fetch_add(1, SeqCst);
    let sender = match unsafe { (*about).si_pid() } {
        0 => UNKNOWN,
        pid if pid == unsafe { libc::getppid() } => PARENT,
        pid if pid == unsafe { libc::getpid() } => ITSELF,
        _ => OTHER,
    };
    unsafe { libc::write(WRITER.load(SeqCst), [signal as u8, sender].as_ptr().cast(), 2) };
}

pub fn is_on() -> bool {
    WRITER.load(SeqCst) >= 0
}

pub fn when(signal: i32, how: How) {
    // The system sends the others for an error in this program, which would only go on making it.
    if !is_on() || matches!(signal, libc::SIGSEGV | libc::SIGBUS | libc::SIGILL | libc::SIGFPE | libc::SIGTRAP | libc::SIGPIPE) {
        return;
    }
    let mut action: libc::sigaction = unsafe { std::mem::zeroed() };
    action.sa_sigaction = match how {
        How::Usual if !CAUGHT.contains(&signal) => libc::SIG_DFL,
        How::Told | How::Usual => caught as extern "C" fn(i32, *mut libc::siginfo_t, *mut libc::c_void) as usize,
        How::Ignored => libc::SIG_IGN,
    };
    action.sa_flags = libc::SA_RESTART | libc::SA_SIGINFO;
    unsafe { libc::sigaction(signal, &action, std::ptr::null_mut()) };
}

/// `kill` for a job of this process that is not in front. As from outside, with a trap for the signal its shell alone
/// hears of it at once: what that runs, as `$(...)`, may come to its end.
pub fn tell(job: &Arc<Job>, tty: &Arc<Tty>, signal: i32) {
    /// The numbers of jobs, and signals, that a thread waits for: one each, however many come.
    static WAITING: Mutex<Vec<(i32, i32)>> = Mutex::new(Vec::new());
    if !job.handles(signal) {
        job.signal(signal);
        return tty.wake();
    }
    job.tell(signal, true);
    tty.wake();
    let (this, mut waiting) = ((job.number, signal), WAITING.lock().unwrap());
    if !waiting.contains(&this) {
        waiting.push(this);
        let (job, tty) = (job.clone(), tty.clone());
        let later = move || {
            thread::sleep(LATER);
            WAITING.lock().unwrap().retain(|waiting| *waiting != this);
            if job.has(signal) {
                job.signal(signal);
                tty.wake();
            }
        };
        // Without one what runs decides how long it takes, as in bash.
        let _ = thread::Builder::new().spawn(later);
    }
}

fn action(signal: i32) -> libc::sighandler_t {
    let mut action: libc::sigaction = unsafe { std::mem::zeroed() };
    unsafe { libc::sigaction(signal, std::ptr::null(), &mut action) };
    action.sa_sigaction
}

/// Signals this process and others with it. The shell has heard of that afterwards.
pub fn send(group: i32, signal: i32) -> io::Result<()> {
    let (until, came) = (Instant::now() + COMING, COME.load(SeqCst));
    kill(group, signal)?;
    while !matches!(action(signal), libc::SIG_IGN | libc::SIG_DFL) && COME.load(SeqCst) == came && Instant::now() < until {
        thread::sleep(Duration::from_micros(200));
    }
    settle();
    // To everything that it runs.
    STOPS.lock().unwrap().iter_mut().filter(|stop| stop.signal == signal).for_each(|stop| stop.shared = true);
    Ok(())
}

/// The same for a process that the user has named.
pub fn kill_one(pid: i32, signal: i32) -> io::Result<()> {
    let mut killed = KILLED.lock().unwrap();
    // Most are no programs of this shell, and nobody hears how they end.
    if killed.len() == 64 {
        killed.remove(0);
    }
    killed.push(pid);
    drop(killed);
    kill(pid, signal)
}

/// Whether another process has sent this one.
pub fn is_from_outside(signal: i32) -> bool {
    SENT.load(SeqCst) & 1 << signal != 0
}

/// Runs `exec`, which only comes back when it fails. A signal is for the program from now on, or ends this process as it
/// would that. None if one came before.
pub fn give_up<T>(job: &Job, exec: impl FnOnce() -> T) -> Option<T> {
    let caught: Vec<i32> = CAUGHT.into_iter().filter(|signal| !matches!(action(*signal), libc::SIG_IGN | libc::SIG_DFL)).collect();
    for &signal in &caught {
        unsafe { libc::signal(signal, libc::SIG_DFL) };
    }
    settle();
    let result = (!job.is_cancelled()).then(exec);
    caught.iter().for_each(|&signal| when(signal, How::Told));
    result
}

pub fn kill(pid: i32, signal: i32) -> io::Result<()> {
    if unsafe { libc::kill(pid, signal) } != 0 {
        return Err(io::Error::last_os_error());
    }
    // Some systems take a moment to end this process.
    if signal == libc::SIGKILL && pid == std::process::id() as i32 {
        thread::sleep(LATER);
    }
    Ok(())
}

/// Signals to this process are for `job` from now on. Gives those that it ignores from the start: they stay so.
pub fn begin(job: &Arc<Job>, tty: &Arc<Tty>) -> Vec<i32> {
    static KEPT: OnceLock<File> = OnceLock::new();
    let Ok((reader, writer)) = pipe() else { return Vec::new() };
    let (job, tty) = (job.clone(), tty.clone());
    if thread::Builder::new().spawn(move || listen(reader, &job, &tty)).is_err() {
        return Vec::new();
    }
    WRITER.store(KEPT.get_or_init(|| writer).as_raw_fd(), SeqCst);
    let (ignored, others): (Vec<i32>, Vec<i32>) = CAUGHT.into_iter().partition(|signal| action(*signal) == libc::SIG_IGN);
    others.into_iter().for_each(|signal| when(signal, How::Told));
    ignored
}

fn listen(mut reader: File, job: &Job, tty: &Tty) {
    // The last of each that is from neither the parent nor nobody, and the first one that ended the shell.
    let (mut from_others, mut ending): (Vec<(i32, Instant)>, Option<Instant>) = (Vec::new(), None);
    loop {
        let until = STOPS.lock().unwrap().iter().map(|stop| stop.due).min();
        let mut read = [0; 2];
        if arrives(&reader, until.unwrap_or(Instant::now() + Duration::from_secs(3600))) && reader.read_exact(&mut read).is_ok() {
            let (signal, sender, count, now) = (read[0] as i32, read[1], HEARD.load(SeqCst) + 1, Instant::now());
            from_others.retain(|(_, came)| now - *came < 2 * LATER);
            // The shell that runs this one has passed on what this one got itself.
            let again = sender == PARENT && from_others.iter().any(|(other, _)| *other == signal);
            if sender == OTHER {
                from_others.push((signal, now));
            }
            if sender != ITSELF {
                SENT.fetch_or(1 << signal, SeqCst);
            }
            let is_trapped = job.takes(signal);
            if job.ended_by().is_none() {
                ending = None;
            }
            // As bash does it.
            if !again && (is_trapped || signal != libc::SIGQUIT) {
                let for_all = signal == libc::SIGINT;
                if !is_trapped && !for_all && now - *ending.get_or_insert(now) >= PATIENCE {
                    end_by(signal);
                }
                stop(Stop { signal, count, due: now + if is_trapped { LATER } else { SOON }, shared: for_all }, job);
                // Without a trap all that is in the shell ends with it.
                if is_trapped && !for_all { job.hear(signal, count, true) } else { job.hear_all(signal, count) }
                tty.wake();
            }
            HEARD.store(count, SeqCst);
        }
        let over = STOPS.lock().unwrap().extract_if(.., |stop| stop.due <= Instant::now()).collect::<Vec<_>>();
        for stop in over {
            job.pass_on(stop.signal, stop.count, !stop.shared);
            tty.wake();
        }
    }
}

/// One that still waits for what runs is not put off by the next one.
fn stop(next: Stop, job: &Job) {
    let mut stops = STOPS.lock().unwrap();
    if !job.has(next.signal) {
        stops.retain(|stop| stop.signal != next.signal);
    }
    if !stops.iter().any(|stop| stop.signal == next.signal) {
        stops.push(next);
    }
}

/// How many ^C have come, heard of or not.
pub fn interrupts() -> usize {
    INTERRUPTS.load(SeqCst)
}

/// How many signals the shell has heard of.
pub fn heard() -> usize {
    HEARD.load(SeqCst)
}

/// Waits until the shell knows of every signal that has come.
pub fn settle() {
    while HEARD.load(SeqCst) < COME.load(SeqCst) {
        thread::sleep(Duration::from_micros(200));
    }
}

/// The program `pid` of `job` has ended, of `signal` or in its own way. When that signal came to this process too, whoever
/// sent it has sent it to all: then it is also for the shell that ran the program, a subshell or a job in the background,
/// and for those beside it. In `program | cat` the shell's own `cat` would not end of it otherwise.
pub fn after(pid: i32, signal: Option<i32>, job: &Job) {
    settle();
    let was_killed = KILLED.lock().unwrap().extract_if(.., |killed| *killed == pid).count() > 0;
    let Some(signal) = signal.filter(|signal| is_on() && !was_killed && CAUGHT.contains(signal)) else { return };
    let (until, came) = (Instant::now() + COMING, COME.load(SeqCst));
    let share = || {
        let mut stops = STOPS.lock().unwrap();
        let stop = stops.iter_mut().find(|stop| stop.signal == signal)?;
        stop.shared = true;
        Some(stop.count)
    };
    let mut count = share();
    while count.is_none() && !job.is_ending() && COME.load(SeqCst) == came && Instant::now() < until {
        thread::sleep(Duration::from_millis(1));
    }
    settle();
    count = count.or_else(share);
    if let Some(count) = count {
        job.root().hear_all(signal, count);
        job.is_for_all(signal);
    }
}

/// Ends this process as the signal does when nothing takes it, so that whoever waits for it can tell.
pub fn end_by(signal: i32) {
    unsafe {
        libc::signal(signal, libc::SIG_DFL);
        libc::kill(libc::getpid(), signal);
    }
    thread::sleep(LATER);
}
