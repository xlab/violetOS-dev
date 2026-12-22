//! What one command line (or one `&`) runs: processes, and built-ins that look
//! at `cancelled`. The phone has no process groups, so each process is signalled
//! by itself; what it started in turn is not reached.

use crate::tty::Tty;
use std::collections::BTreeMap;
use std::io;
use std::sync::atomic::{AtomicI32, AtomicIsize, Ordering::SeqCst};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// A ^C that no program answered for this long: the next one kills.
const PATIENCE: Duration = Duration::from_millis(500);
/// How long a job may take to come to a program, as `cd folder && program` does.
const STARTING: Duration = Duration::from_secs(2);

pub struct Job {
    /// What `$!` calls it when it is more than a program. No process has such a number: a PID is below 2^22.
    pub number: i32,
    /// The signal that ends it, or 0.
    ending: AtomicI32,
    /// How many threads of the shell it needs to go on.
    busy: AtomicIsize,
    state: Mutex<State>,
    changed: Condvar,
}

#[derive(Default)]
struct State {
    pids: Vec<i32>,
    /// The program that is all there is to it, or None: it is more than that.
    program: Option<Option<i32>>,
    /// The first ^C since a program last wrote something.
    unanswered: Option<Instant>,
}

pub fn cancelled() -> io::Error {
    io::Error::other("cancelled")
}

/// A job, and the terminal it writes to.
type Found = (Arc<Job>, Arc<Tty>);
/// The jobs that `kill` finds by their number.
static KNOWN: Mutex<BTreeMap<i32, Found>> = Mutex::new(BTreeMap::new());

pub fn known(number: i32) -> Option<Found> {
    KNOWN.lock().unwrap().get(&number).cloned()
}

/// Keeps a job known.
pub struct Known(i32);

impl Drop for Known {
    fn drop(&mut self) {
        KNOWN.lock().unwrap().remove(&self.0);
    }
}

/// Counts threads that a job needs, or (negative) needs no more.
pub struct Busy(Arc<Job>, isize);

impl Drop for Busy {
    fn drop(&mut self) {
        self.0.busy.fetch_sub(self.1, SeqCst);
    }
}

impl Default for Job {
    fn default() -> Job {
        static NUMBER: AtomicI32 = AtomicI32::new(1_000_000_000);
        Job { number: NUMBER.fetch_add(1, SeqCst), ending: 0.into(), busy: 0.into(), state: Mutex::default(), changed: Condvar::new() }
    }
}

impl Job {
    pub fn new() -> Arc<Job> {
        Arc::default()
    }

    pub fn become_known(self: &Arc<Job>, tty: &Arc<Tty>) -> Known {
        KNOWN.lock().unwrap().insert(self.number, (self.clone(), tty.clone()));
        Known(self.number)
    }

    pub fn busy(self: &Arc<Job>, threads: isize) -> Busy {
        self.busy.fetch_add(threads, SeqCst);
        Busy(self.clone(), threads)
    }

    /// Whether anything of it is left to do for this process. Its programs go on by themselves.
    pub fn is_busy(&self) -> bool {
        self.busy.load(SeqCst) > 0
    }

    pub fn is_cancelled(&self) -> bool {
        self.ending.load(SeqCst) != 0
    }

    /// 130 after ^C: what a command that a signal ended ends with.
    pub fn cancelled_status(&self) -> Option<i32> {
        Some(self.ending.load(SeqCst)).filter(|&signal| signal != 0).map(|signal| 128 + signal)
    }

    /// For the loops of built-ins: Err once the user pressed ^C.
    pub fn check(&self) -> io::Result<()> {
        if self.is_cancelled() { Err(cancelled()) } else { Ok(()) }
    }

    /// A program took the ^C and went on, or ended in its own way: the line goes on too.
    pub fn resume(&self) {
        let _ = self.ending.compare_exchange(libc::SIGINT, 0, SeqCst, SeqCst);
        self.answer();
    }

    /// Says whether a program is all there is to it. Only the first call counts.
    pub fn is_program(&self, pid: Option<i32>) {
        self.state.lock().unwrap().program.get_or_insert(pid);
        self.changed.notify_all();
    }

    /// The program that is all there is to it, if it is one. It may have ended.
    pub fn program(&self) -> Option<i32> {
        let state = self.state.lock().unwrap();
        *self.changed.wait_timeout_while(state, STARTING, |state| state.program.is_none()).unwrap().0.program.get_or_insert(None)
    }

    pub fn add(&self, pid: i32) {
        self.state.lock().unwrap().pids.push(pid);
        if self.is_cancelled() {
            kill(pid, libc::SIGINT);
        }
    }

    pub fn remove(&self, pid: i32) {
        self.state.lock().unwrap().pids.retain(|&p| p != pid);
    }

    pub fn pids(&self) -> Vec<i32> {
        self.state.lock().unwrap().pids.clone()
    }

    pub fn interrupt(&self) {
        let first = *self.state.lock().unwrap().unanswered.get_or_insert_with(Instant::now);
        self.signal(if first.elapsed() >= PATIENCE { libc::SIGKILL } else { libc::SIGINT });
    }

    /// A program wrote something.
    pub fn answer(&self) {
        if self.state.lock().unwrap().unanswered.take().is_some() {
            self.changed.notify_all();
        }
    }

    /// Waits for a ^C. None once `stop` says so.
    pub fn next_interrupt(&self, stop: impl Fn() -> bool) -> Option<Instant> {
        let state = self.state.lock().unwrap();
        let state = self.changed.wait_while(state, |state| state.unanswered.is_none() && !stop()).unwrap();
        state.unanswered.filter(|_| !stop())
    }

    /// Waits until the ^C at `since` is `time` old. False once it was answered or `stop` says so.
    pub fn is_unanswered(&self, since: Instant, time: Duration, stop: impl Fn() -> bool) -> bool {
        let same = |state: &State| state.unanswered == Some(since) && !stop();
        let left = time.saturating_sub(since.elapsed());
        let state = self.changed.wait_timeout_while(self.state.lock().unwrap(), left, |state| same(state)).unwrap().0;
        same(&state)
    }

    /// Whoever waits here looks at its `stop` again.
    pub fn wake(&self) {
        let _state = self.state.lock().unwrap();
        self.changed.notify_all();
    }

    pub fn signal(&self, signal: i32) {
        let state = self.state.lock().unwrap();
        if matches!(signal, libc::SIGHUP | libc::SIGINT | libc::SIGQUIT | libc::SIGKILL | libc::SIGTERM) {
            self.ending.store(signal, SeqCst);
        }
        for &pid in &state.pids {
            kill(pid, signal);
        }
        self.changed.notify_all();
    }

    pub fn sleep(&self, time: Duration) -> io::Result<()> {
        let state = self.state.lock().unwrap();
        let _ = self.changed.wait_timeout_while(state, time, |_| !self.is_cancelled()).unwrap();
        self.check()
    }
}

fn kill(pid: i32, signal: i32) {
    unsafe { libc::kill(pid, signal) };
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::Command;

    #[test]
    fn the_second_interrupt_kills_only_what_did_not_answer() {
        let job = Job::new();
        // It has a handler for ^C, and takes no notice.
        let mut child = Command::new("/bin/sh").args(["-c", "trap : INT; while :; do sleep 0.01; done"]).spawn().unwrap();
        job.add(child.id() as i32);
        std::thread::sleep(Duration::from_millis(100));
        job.interrupt();
        std::thread::sleep(PATIENCE);
        job.answer();
        job.interrupt();
        job.interrupt();
        std::thread::sleep(Duration::from_millis(50));
        assert!(child.try_wait().unwrap().is_none());
        std::thread::sleep(PATIENCE);
        job.interrupt();
        assert!(!child.wait().unwrap().success());
        assert_eq!(job.cancelled_status(), Some(137));
    }

    #[test]
    fn silence_after_an_interrupt() {
        let job = Job::new();
        let never = || false;
        job.interrupt();
        let since = job.next_interrupt(never).unwrap();
        assert!(job.is_unanswered(since, Duration::from_millis(20), never));
        let waiter = std::thread::spawn({
            let job = job.clone();
            move || job.is_unanswered(since, Duration::from_secs(60), || false)
        });
        job.answer();
        assert!(!waiter.join().unwrap());
        assert!(job.next_interrupt(|| true).is_none());
    }
}
