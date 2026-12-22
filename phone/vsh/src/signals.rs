//! Signals that other processes send to this one while it is a shell for one of them (standalone.rs).
//!
//! Whoever stops a shell may mean its process alone, as `kill PID` and most languages do, or may signal its group or
//! everything it has started, and nobody tells the shell which. A program that has the signal already must not get it
//! again: the second ^C ends many of them in the middle of tidying up. So the shell itself hears of a signal at once,
//! and what it runs gets it only if it still runs a second later. Whatever is not in the middle of tidying up has ended
//! by then if it got the signal itself. When a program does end of it, all have got it.
//!
//! The handler may do little: it counts and writes to a pipe, and a thread does the rest. Until that has caught up no
//! shell starts its next command (`settle`).

use crate::job::Job;
use crate::streams::{arrives, pipe};
use crate::tty::Tty;
use std::fs::File;
use std::io::{self, Read};
use std::os::fd::AsRawFd;
use std::sync::atomic::{AtomicI32, AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

/// What a program gets to tidy up before the signal is passed on to it.
const LATER: Duration = Duration::from_secs(1);
/// A program that a signal ended may be heard of before the shell's own copy of that comes, by up to this.
const COMING: Duration = Duration::from_millis(100);

/// Without a trap the shell sees to these all the same: it ends what it runs and runs `trap ... EXIT` first.
const CAUGHT: [i32; 7] = [libc::SIGHUP, libc::SIGINT, libc::SIGQUIT, libc::SIGUSR1, libc::SIGUSR2, libc::SIGALRM, libc::SIGTERM];

/// Where the handler writes, once this process is a shell for another one.
static WRITER: AtomicI32 = AtomicI32::new(-1);
/// How many have come, and how many of them the shell has heard of.
static COME: AtomicUsize = AtomicUsize::new(0);
static HEARD: AtomicUsize = AtomicUsize::new(0);
/// Those that came less than LATER ago.
static STOPS: Mutex<Vec<Stop>> = Mutex::new(Vec::new());

struct Stop {
    signal: i32,
    /// It was the how manieth of all.
    count: usize,
    came: Instant,
    /// A program ended of it: the programs have got it themselves.
    shared: bool,
}

/// What this process does when the signal comes. Programs it starts take no notice of those that it ignores either.
pub enum How {
    Told,
    Ignored,
    Usual,
}

extern "C" fn caught(signal: i32, about: *mut libc::siginfo_t, _: *mut libc::c_void) {
    COME.fetch_add(1, SeqCst);
    let from_parent = unsafe { (*about).si_pid() == libc::getppid() };
    unsafe { libc::write(WRITER.load(SeqCst), [signal as u8, from_parent as u8].as_ptr().cast(), 2) };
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
    Ok(())
}

pub fn kill(pid: i32, signal: i32) -> io::Result<()> {
    if unsafe { libc::kill(pid, signal) } == 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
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
    // The last of each that did not come from the parent, and the first one that ended the shell.
    let (mut from_others, mut ending): (Vec<(i32, Instant)>, Option<Instant>) = (Vec::new(), None);
    loop {
        let until = STOPS.lock().unwrap().first().map(|stop| stop.came + LATER);
        let mut read = [0; 2];
        if arrives(&reader, until.unwrap_or(Instant::now() + Duration::from_secs(3600))) && reader.read_exact(&mut read).is_ok() {
            let (signal, count, now) = (read[0] as i32, HEARD.load(SeqCst) + 1, Instant::now());
            from_others.retain(|(_, came)| now - *came < 2 * LATER);
            // The shell that runs this one has passed on what this one got itself.
            let again = read[1] == 1 && from_others.iter().any(|(other, _)| *other == signal);
            if read[1] == 0 {
                from_others.push((signal, now));
            }
            let is_trapped = job.takes(signal);
            if job.ended_by().is_none() {
                ending = None;
            }
            // As bash does it.
            if !again && (is_trapped || signal != libc::SIGQUIT) {
                if !is_trapped && now - *ending.get_or_insert(now) >= LATER {
                    end_by(signal);
                }
                stop(signal, count, now, job);
                // Without a trap all that is in the shell ends with it.
                if is_trapped { job.hear(signal, count, true) } else { job.hear_all(signal, count) }
                tty.wake();
            }
            HEARD.store(count, SeqCst);
        }
        let over = STOPS.lock().unwrap().extract_if(.., |stop| stop.came.elapsed() >= LATER).collect::<Vec<_>>();
        for stop in over {
            job.pass_on(stop.signal, stop.count, !stop.shared);
            tty.wake();
        }
    }
}

/// One that still waits for what runs is not put off by the next one.
fn stop(signal: i32, count: usize, came: Instant, job: &Job) {
    let mut stops = STOPS.lock().unwrap();
    if !job.has(signal) {
        stops.retain(|stop| stop.signal != signal);
    }
    if !stops.iter().any(|stop| stop.signal == signal) {
        stops.push(Stop { signal, count, came, shared: false });
    }
}

/// How many signals the shell has heard of.
pub fn heard() -> usize {
    HEARD.load(SeqCst)
}

/// Whether what runs gets the signal later, if it still runs then.
pub fn will_pass_on(signal: i32) -> bool {
    STOPS.lock().unwrap().iter().any(|stop| stop.signal == signal && !stop.shared)
}

/// Waits until the shell knows of every signal that has come.
pub fn settle() {
    while HEARD.load(SeqCst) < COME.load(SeqCst) {
        thread::sleep(Duration::from_micros(200));
    }
}

/// A program of `job` has ended, of `signal` or in its own way. When that signal came to this process too, whoever sent
/// it has sent it to all: then it is also for the shell that ran the program, a subshell or a job in the background.
pub fn after(signal: Option<i32>, job: &Job) {
    settle();
    let Some(signal) = signal.filter(|signal| is_on() && CAUGHT.contains(signal)) else { return };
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
        job.hear(signal, count, false);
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
