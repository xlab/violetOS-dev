//! What one command line (or one `&`) runs: processes, and built-ins that look
//! at `cancelled`. The phone has no process groups, so each process is signalled
//! by itself; what it started in turn is not reached.

use crate::tty::Tty;
use std::collections::BTreeMap;
use std::io;
use std::sync::atomic::{AtomicI32, AtomicIsize, Ordering::SeqCst};
use std::sync::{Arc, Condvar, Mutex, Weak};
use std::time::{Duration, Instant};

/// A ^C that no program answered for this long: the next one kills.
const PATIENCE: Duration = Duration::from_millis(500);
/// How long a job may take to come to a program, as `cd folder && program` does.
const STARTING: Duration = Duration::from_secs(2);

pub struct Job {
    /// What `$!` calls it when it is more than a program, and `$$` when it is a script. No process has such a number:
    /// a PID is below 2^22.
    pub number: i32,
    /// That of the script or line which started this one as a script of its own. What ends that ends this too.
    outer: Option<Arc<Job>>,
    /// The signal that ends it, or 0.
    ending: AtomicI32,
    /// How many threads of the shell it needs to go on.
    busy: AtomicIsize,
    state: Mutex<State>,
    changed: Condvar,
}

/// Signals that a shell has a `trap` for, as bits.
#[derive(Clone, Copy, Default)]
pub struct Trapped {
    /// `trap '' TERM`: nothing takes any notice of them.
    pub ignored: u64,
    /// They end what runs now, but not the shell: it goes on with `Job::go_on`.
    pub handled: u64,
}

impl Trapped {
    pub fn add(set: &mut u64, signal: i32) {
        *set |= 1 << signal;
    }

    fn has(set: u64, signal: i32) -> bool {
        set >> signal & 1 == 1
    }
}

#[derive(Default)]
struct State {
    trapped: Trapped,
    pids: Vec<i32>,
    /// The scripts in it.
    inner: Vec<Weak<Job>>,
    /// The program that is all there is to it, or None: it is more than that.
    program: Option<Option<i32>>,
    /// The first ^C since a program last wrote something.
    unanswered: Option<Instant>,
}

pub fn cancelled() -> io::Error {
    io::Error::other("cancelled")
}

/// What `kill` finds by a number, though the system has no process for it alone.
#[derive(Clone)]
pub enum Process {
    /// With the terminal it writes to.
    Job(Arc<Job>, Arc<Tty>),
    /// A shell that somebody types into.
    Pane(Arc<Tty>),
}

static KNOWN: Mutex<BTreeMap<i32, Process>> = Mutex::new(BTreeMap::new());

pub fn known(number: i32) -> Option<Process> {
    KNOWN.lock().unwrap().get(&number).cloned()
}

/// Until it is dropped.
pub fn know(number: i32, process: Process) -> Known {
    KNOWN.lock().unwrap().insert(number, process);
    Known(number)
}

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
        self.0.root().busy.fetch_sub(self.1, SeqCst);
    }
}

/// For what is no process and is still told apart by a number.
pub fn new_number() -> i32 {
    static NUMBER: AtomicI32 = AtomicI32::new(1_000_000_000);
    NUMBER.fetch_add(1, SeqCst)
}

impl Default for Job {
    fn default() -> Job {
        Job { number: new_number(), outer: None, ending: 0.into(), busy: 0.into(), state: Mutex::default(), changed: Condvar::new() }
    }
}

impl Job {
    pub fn new() -> Arc<Job> {
        Arc::default()
    }

    /// One for a script in this job, or for what is done after this one (`trap ... EXIT`): only what comes from now on ends it.
    pub fn within(self: &Arc<Job>, after: bool) -> Arc<Job> {
        let mut state = self.state.lock().unwrap();
        let job = Arc::new(Job { outer: Some(self.clone()), ..Job::default() });
        if !after {
            job.ending.store(self.ending.load(SeqCst), SeqCst);
        }
        state.inner.retain(|job| job.strong_count() > 0);
        state.inner.push(Arc::downgrade(&job));
        job
    }

    /// Itself, or what a script is run for in the end.
    pub fn root(&self) -> &Job {
        self.outer.as_ref().map_or(self, |outer| outer.root())
    }

    /// Changes this job and the scripts in it. Whoever waits here looks again.
    fn all(&self, change: &mut dyn FnMut(&Job, &mut State)) {
        let mut state = self.state.lock().unwrap();
        change(self, &mut state);
        for job in state.inner.iter().filter_map(Weak::upgrade) {
            job.all(change);
        }
        self.changed.notify_all();
    }

    pub fn known(self: &Arc<Job>, tty: &Arc<Tty>) -> Known {
        know(self.number, Process::Job(self.clone(), tty.clone()))
    }

    pub fn busy(self: &Arc<Job>, threads: isize) -> Busy {
        self.root().busy.fetch_add(threads, SeqCst);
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
        self.signalled().map(|signal| 128 + signal)
    }

    /// For the loops of built-ins: Err once the user pressed ^C.
    pub fn check(&self) -> io::Result<()> {
        if self.is_cancelled() { Err(cancelled()) } else { Ok(()) }
    }

    /// The signal that ends it.
    pub fn signalled(&self) -> Option<i32> {
        Some(self.ending.load(SeqCst)).filter(|&signal| signal != 0)
    }

    /// A program took the ^C and went on, or ended in its own way: the line goes on too, unless there is a trap for that.
    pub fn resume(&self) {
        if self.signalled() == Some(libc::SIGINT) && !self.takes(libc::SIGINT) {
            self.go_on(libc::SIGINT);
        }
        self.answer();
    }

    /// The signal ended only what ran when it came. After ^C that is so for the whole line.
    pub fn go_on(&self, signal: i32) {
        let job = if signal == libc::SIGINT { self.root() } else { self };
        job.all(&mut |job, _| {
            let _ = job.ending.compare_exchange(signal, 0, SeqCst, SeqCst);
        });
        self.answer();
    }

    pub fn trapped(&self) -> Trapped {
        self.state.lock().unwrap().trapped
    }

    pub fn trap(&self, trapped: Trapped) {
        self.state.lock().unwrap().trapped = trapped;
    }

    /// Whether there is a trap for the signal.
    pub fn takes(&self, signal: i32) -> bool {
        let Trapped { ignored, handled } = self.trapped();
        Trapped::has(ignored | handled, signal)
    }

    /// Says whether a program is all there is to it. Only the first call counts.
    pub fn is_program(&self, pid: Option<i32>) {
        let root = self.root();
        root.state.lock().unwrap().program.get_or_insert(pid);
        root.changed.notify_all();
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
        let mut pids = Vec::new();
        self.all(&mut |_, state| pids.extend(&state.pids));
        pids
    }

    pub fn interrupt(&self) {
        let first = *self.state.lock().unwrap().unanswered.get_or_insert_with(Instant::now);
        self.all(&mut |_, state| state.unanswered = Some(first));
        self.signal(if first.elapsed() >= PATIENCE { libc::SIGKILL } else { libc::SIGINT });
    }

    /// A program wrote something.
    pub fn answer(&self) {
        if self.state.lock().unwrap().unanswered.is_some() {
            self.root().all(&mut |_, state| state.unanswered = None);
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
        let ends = !matches!(signal, 0 | libc::SIGCHLD | libc::SIGCONT | libc::SIGWINCH | libc::SIGTSTP | libc::SIGSTOP);
        self.all(&mut |job, state| {
            if Trapped::has(state.trapped.ignored, signal) {
                return;
            }
            if ends {
                job.ending.store(signal, SeqCst);
            }
            for &pid in &state.pids {
                kill(pid, signal);
            }
        });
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
