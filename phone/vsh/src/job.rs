//! What a shell runs: processes, and built-ins that look at `is_cancelled`. All programs without a terminal are in the
//! shell's own process group, so each is signalled by itself; what it started in turn is not reached. One that has the
//! pane's terminal leads a group and is signalled with it (pty.rs).
//!
//! Each shell has a job of its own, also a subshell or a script, though these are threads. So a signal is to each of
//! them what it is to a process: they all get it, and each does with it what its own traps say.

use crate::pty::Pty;
use crate::signals::{self, kill};
use crate::tty::Tty;
use std::collections::BTreeMap;
use std::io;
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicIsize, AtomicU64, AtomicUsize, Ordering::SeqCst};
use std::sync::{Arc, Condvar, Mutex, Weak};
use std::time::{Duration, Instant};

/// ^C and ^\, as bits: a program may take one and go on.
const KEYS: u64 = 1 << (libc::SIGINT - 1) | 1 << (libc::SIGQUIT - 1);
/// A ^C that no program answered for this long: the next one kills.
const PATIENCE: Duration = Duration::from_millis(500);
/// How long a job may take to come to a program, as `cd folder && program` does.
const STARTING: Duration = Duration::from_secs(2);
/// And how long from its first `$(...)` on, which may take any time.
const SUBSTITUTING: Duration = Duration::from_millis(200);
/// And how long a program may take to end when its terminal has gone.
const LEAVING: Duration = Duration::from_secs(3);

pub struct Job {
    /// What `$!` calls it when it is more than a program, `$$` when it is a script and `$BASHPID` when it is a subshell.
    /// No process has such a number: a PID is below 2^22.
    pub number: i32,
    /// That of the shell which this one is in. What ends that ends this too.
    outer: Option<Arc<Job>>,
    /// Signals that its shell has still to see to, as bits: they end what it runs, and it too without a trap for them.
    pending: AtomicU64,
    /// Those of them that were for the shell alone, as far as it knows. There is a trap, so what runs may come to its end.
    alone: AtomicU64,
    /// And those of these that what runs has got since.
    passed: AtomicU64,
    /// Those `KEYS` that it took and went on after, so the shell around it does too.
    survived: AtomicU64,
    /// How many signals had come from outside when it last heard of one, or when it began (signals.rs).
    heard: AtomicUsize,
    /// How many threads of the shell it needs to go on.
    busy: AtomicIsize,
    /// The terminal is for a program after this one in the pipeline.
    leaves_terminal: AtomicBool,
    /// Its line has ended. What is left of it does not read what is typed.
    over: AtomicBool,
    state: Mutex<State>,
    changed: Condvar,
}

/// Signals that a shell has a `trap` for, as bits.
#[derive(Clone, Copy, Default)]
pub struct Trapped {
    /// `trap '' TERM`: nothing takes any notice of them.
    pub ignored: u64,
    /// They end what runs now, but not the shell.
    pub handled: u64,
    /// Those whose trap runs now: they do not come again meanwhile. That is for this shell, not for one it starts.
    pub held: u64,
}

impl Trapped {
    pub fn add(set: &mut u64, signal: i32) {
        *set |= bit(signal);
    }

    /// What a shell in this one, or a job of it, begins with.
    pub fn inherited(self) -> Trapped {
        Trapped { ignored: self.ignored, ..Trapped::default() }
    }

    /// Whether there is a trap for the signal.
    pub fn takes(self, signal: i32) -> bool {
        (self.ignored | self.handled | self.held) & bit(signal) != 0
    }

    /// Whether that runs commands.
    pub fn handles(self, signal: i32) -> bool {
        self.handled & bit(signal) != 0
    }
}

fn bit(signal: i32) -> u64 {
    if (1..=64).contains(&signal) { 1 << (signal - 1) } else { 0 }
}

/// The one that counts most: KILL, then the lowest.
fn first(set: u64) -> Option<i32> {
    if set & bit(libc::SIGKILL) != 0 { Some(libc::SIGKILL) } else { (set != 0).then(|| set.trailing_zeros() as i32 + 1) }
}

#[derive(Default)]
struct State {
    trapped: Trapped,
    programs: Vec<Program>,
    /// The shells in it.
    inner: Vec<Weak<Job>>,
    /// The program that is all there is to it, or None: it is more than that.
    program: Option<Option<i32>>,
    /// When it is taken for more than that at the latest.
    more_from: Option<Instant>,
    /// `kill` was told to end its program, which says nothing about this shell.
    killed: bool,
    /// The first ^C since a program last wrote something.
    unanswered: Option<Instant>,
}

struct Program {
    pid: i32,
    /// The terminal that it has. Without one it has pipes and files.
    pty: Option<Arc<Pty>>,
    /// The signals that the shell has sent it, as bits.
    sent: u64,
}

impl Program {
    fn send(&mut self, signal: i32) {
        self.sent |= bit(signal);
        match &self.pty {
            Some(pty) => pty.signal(self.pid, signal),
            None => drop(kill(self.pid, signal)),
        }
    }
}

impl State {
    /// To its programs. `again`: also to those that have got it from the shell before.
    fn send(&mut self, signal: i32, again: bool) {
        self.programs.iter_mut().filter(|program| again || program.sent & bit(signal) == 0).for_each(|program| program.send(signal));
    }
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
        Job::with(new_number(), None)
    }
}

impl Job {
    pub fn new() -> Arc<Job> {
        Arc::default()
    }

    fn with(number: i32, outer: Option<Arc<Job>>) -> Job {
        Job {
            number,
            outer,
            pending: 0.into(),
            alone: 0.into(),
            passed: 0.into(),
            survived: 0.into(),
            heard: signals::heard().into(),
            busy: 0.into(),
            leaves_terminal: false.into(),
            over: false.into(),
            state: Mutex::default(),
            changed: Condvar::new(),
        }
    }

    pub fn numbered(number: i32) -> Arc<Job> {
        Arc::new(Job::with(number, None))
    }

    /// One for a subshell or a script in this job. What ends this one ends that too, and it ignores the same signals.
    pub fn within(self: &Arc<Job>, number: i32) -> Arc<Job> {
        let job = Arc::new(Job::with(number, Some(self.clone())));
        let mut state = self.state.lock().unwrap();
        job.trap(state.trapped.inherited());
        job.pending.store(self.pending.load(SeqCst) & !state.trapped.handled, SeqCst);
        state.inner.retain(|job| job.strong_count() > 0);
        state.inner.push(Arc::downgrade(&job));
        job
    }

    /// The one in it with this number.
    pub fn find(&self, number: i32) -> Option<Arc<Job>> {
        let inner: Vec<_> = self.state.lock().unwrap().inner.iter().filter_map(Weak::upgrade).collect();
        inner.into_iter().find_map(|job| if job.number == number { Some(job) } else { job.find(number) })
    }

    /// Itself, or that of the first shell around it.
    pub fn root(&self) -> &Job {
        self.outer.as_ref().map_or(self, |outer| outer.root())
    }

    /// Changes this job and those in it. Whoever waits here looks again.
    fn all(&self, change: &mut dyn FnMut(&Job, &mut State)) {
        let mut state = self.state.lock().unwrap();
        change(self, &mut state);
        for job in state.inner.iter().filter_map(Weak::upgrade) {
            job.all(change);
        }
        self.changed.notify_all();
    }

    /// Only one program can have the terminal as its own, which /dev/tty is then.
    pub fn leave_terminal(&self) {
        self.leaves_terminal.store(true, SeqCst);
    }

    pub fn leaves_terminal(&self) -> bool {
        self.leaves_terminal.load(SeqCst) || self.outer.as_ref().is_some_and(|outer| outer.leaves_terminal())
    }

    pub fn line_is_over(&self) {
        self.over.store(true, SeqCst);
    }

    pub fn is_over(&self) -> bool {
        self.root().over.load(SeqCst)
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

    /// Whether what it runs is to end.
    pub fn is_cancelled(&self) -> bool {
        self.pending.load(SeqCst) != 0
    }

    pub fn has(&self, signal: i32) -> bool {
        self.pending.load(SeqCst) & bit(signal) != 0
    }

    /// 130 after ^C: what a command that a signal ended ends with.
    pub fn cancelled_status(&self) -> Option<i32> {
        first(self.pending.load(SeqCst)).map(|signal| 128 + signal)
    }

    /// For the loops of built-ins: Err once the user pressed ^C.
    pub fn check(&self) -> io::Result<()> {
        let pending = self.pending.load(SeqCst);
        if pending & (!self.alone.load(SeqCst) | self.passed.load(SeqCst)) == 0 { Ok(()) } else { Err(cancelled()) }
    }

    /// Whether a command that ended with this did so only because the shell takes a signal: it has not failed.
    pub fn has_cut_off(&self, status: i32) -> bool {
        self.pending.load(SeqCst) & self.alone.load(SeqCst) & bit(status - 128) != 0
    }

    /// A program has got that signal from elsewhere, so it was not for this shell alone, nor for those around it.
    pub fn is_for_all(&self, signal: i32) {
        self.alone.fetch_and(!bit(signal), SeqCst);
        if let Some(outer) = &self.outer {
            outer.is_for_all(signal);
        }
    }

    /// Whether all that came are signals which say something to a shell that has a trap for them, and stop nothing.
    pub fn is_only_told(&self) -> bool {
        let told = [libc::SIGHUP, libc::SIGUSR1, libc::SIGUSR2, libc::SIGALRM].into_iter().fold(0, |set, signal| set | bit(signal));
        let pending = self.pending.load(SeqCst);
        pending != 0 && pending & !(told & self.trapped().handled) == 0
    }

    /// The signal that ends its shell: there is no trap for it.
    pub fn ended_by(&self) -> Option<i32> {
        let pending = self.pending.load(SeqCst);
        if pending == 0 { None } else { first(pending & !self.trapped().handled) }
    }

    pub fn ended_status(&self) -> Option<i32> {
        self.ended_by().map(|signal| 128 + signal)
    }

    /// `check` for what a trap does not cut off: `echo` has been called, so its line comes.
    pub fn check_ended(&self) -> io::Result<()> {
        if self.ended_by().is_some() { Err(cancelled()) } else { Ok(()) }
    }

    /// The signals that there are traps for. Its shell runs those now, and goes on.
    pub fn take_trapped(&self) -> Vec<i32> {
        let (handled, mut signals) = (self.trapped().handled, Vec::new());
        while let Some(signal) = first(self.pending.load(SeqCst) & handled) {
            self.goes_on(signal);
            signals.push(signal);
        }
        self.answer();
        signals
    }

    fn goes_on(&self, signal: i32) {
        let before = self.pending.fetch_and(!bit(signal), SeqCst);
        self.survived.fetch_or(before & bit(signal) & KEYS, SeqCst);
    }

    /// For what is done at the end (`trap ... EXIT`): only what comes from now on ends it. What there was until now.
    pub fn begin_again(&self) -> u64 {
        self.pending.swap(0, SeqCst)
    }

    pub fn end_again(&self, pending: u64) {
        self.pending.fetch_or(pending, SeqCst);
    }

    /// A program took ^C or ^\ and went on, or ended in its own way: the line goes on too, unless there is a trap for that.
    pub fn resume(&self) {
        self.resume_after(KEYS);
    }

    fn resume_after(&self, keys: u64) {
        let is_over = |signal: &i32| keys & bit(*signal) != 0 && !self.takes(*signal);
        [libc::SIGINT, libc::SIGQUIT].into_iter().filter(is_over).for_each(|signal| self.goes_on(signal));
        self.answer();
    }

    /// Its shell has ended. After such a key the one around it does as after a program.
    pub fn leave(&self) {
        let went_on = (self.survived.load(SeqCst) | self.trapped().ignored) & KEYS & !self.pending.load(SeqCst);
        if let Some(outer) = self.outer.as_ref().filter(|_| went_on != 0) {
            outer.resume_after(went_on);
        }
    }

    pub fn trapped(&self) -> Trapped {
        self.state.lock().unwrap().trapped
    }

    pub fn trap(&self, trapped: Trapped) {
        self.state.lock().unwrap().trapped = trapped;
    }

    /// Whether there is a trap for the signal.
    pub fn takes(&self, signal: i32) -> bool {
        self.trapped().takes(signal)
    }

    /// Whether that runs commands.
    pub fn handles(&self, signal: i32) -> bool {
        self.trapped().handles(signal)
    }

    pub fn ignores(&self, signal: i32) -> bool {
        self.trapped().ignored & bit(signal) != 0
    }

    /// Says whether a program is all there is to it. Only the first call counts.
    pub fn is_program(&self, pid: Option<i32>) {
        let root = self.root();
        root.state.lock().unwrap().program.get_or_insert(pid);
        root.changed.notify_all();
    }

    /// The program that is all there is to it, if it is one. It may have ended.
    pub fn program(&self) -> Option<i32> {
        let (mut state, until) = (self.state.lock().unwrap(), Instant::now() + STARTING);
        loop {
            let left = state.more_from.unwrap_or(until).min(until).saturating_duration_since(Instant::now());
            if state.program.is_some() || left.is_zero() {
                return *state.program.get_or_insert(None);
            }
            state = self.changed.wait_timeout(state, left).unwrap().0;
        }
    }

    /// It runs a `$(...)`. Whoever waits for its program does not wait for all that one may do.
    pub fn substitutes(&self) {
        let root = self.root();
        root.state.lock().unwrap().more_from.get_or_insert_with(|| Instant::now() + SUBSTITUTING);
        root.changed.notify_all();
    }

    /// A program of it runs now. What ended the shell while that started was too early for it, so it gets that here.
    /// Whether there was a ^C or ^\ before it: it is not this program then that takes it.
    pub fn add(&self, pid: i32, pty: Option<Arc<Pty>>) -> bool {
        let mut state = self.state.lock().unwrap();
        let pending = self.pending.load(SeqCst);
        let mut program = Program { pid, pty, sent: 0 };
        if let Some(signal) = first(pending & !state.trapped.handled) {
            program.send(signal);
        }
        state.programs.push(program);
        pending & KEYS != 0
    }

    /// Those of ^C and ^\ that its shell has still to see to.
    pub fn keys(&self) -> u64 {
        self.pending.load(SeqCst) & KEYS
    }

    pub fn remove(&self, pid: i32) {
        self.state.lock().unwrap().programs.retain(|program| program.pid != pid);
    }

    pub fn pids(&self) -> Vec<i32> {
        let mut pids = Vec::new();
        self.all(&mut |_, state| pids.extend(state.programs.iter().map(|program| program.pid)));
        pids
    }

    pub fn interrupt(&self) {
        let mut has_terminal = false;
        self.all(&mut |_, state| has_terminal |= state.programs.iter().any(|program| program.pty.is_some()));
        // As everywhere: what takes no notice has ^\, or does something else with ^C.
        if has_terminal {
            return self.signal(libc::SIGINT);
        }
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

    /// The signal is for its shell. `alone`: what that runs does not know of it.
    pub fn tell(&self, signal: i32, alone: bool) {
        self.take(signal, alone, &self.state.lock().unwrap());
        self.changed.notify_all();
    }

    /// False: its shell takes no notice.
    fn take(&self, signal: i32, alone: bool, state: &State) -> bool {
        if (state.trapped.ignored | state.trapped.held) & bit(signal) != 0 {
            return false;
        }
        if !alone {
            self.alone.fetch_and(!bit(signal), SeqCst);
        } else if !self.has(signal) {
            self.alone.fetch_or(bit(signal), SeqCst);
            self.passed.fetch_and(!bit(signal), SeqCst);
        }
        if !matches!(signal, libc::SIGCHLD | libc::SIGCONT | libc::SIGWINCH | libc::SIGTSTP | libc::SIGSTOP) {
            self.pending.fetch_or(bit(signal), SeqCst);
        }
        true
    }

    /// Everything in it gets the signal, now.
    pub fn signal(&self, signal: i32) {
        self.all(&mut |job, state| {
            if job.take(signal, false, state) {
                state.send(signal, true);
            }
        });
    }

    /// The page has said the size of its terminal. The system tells only the program that owns that, and only when it `is_new`.
    /// But a page that has connected again wants to see everything again.
    pub fn has_size(&self, is_new: bool) {
        self.all(&mut |_, state| {
            let hears = |program: &Program| program.pty.as_ref().is_some_and(|pty| !(is_new && pty.is_owned_by(program.pid)));
            state.programs.iter_mut().filter(|program| hears(program)).for_each(|program| program.send(libc::SIGWINCH));
        });
    }

    /// Its terminal has gone. Programs hear of that (SIGHUP) and may take a moment to end; the rest ends now.
    pub fn hang_up(self: &Arc<Job>) {
        let mut waits = false;
        self.all(&mut |job, state| {
            job.take(libc::SIGKILL, false, state);
            for program in &mut state.programs {
                match &program.pty {
                    // The system tells this one.
                    Some(pty) if pty.is_owned_by(program.pid) => waits = true,
                    Some(_) => {
                        waits = true;
                        program.send(libc::SIGHUP);
                    }
                    None => program.send(libc::SIGKILL),
                }
            }
        });
        let job = self.clone();
        let later = move || {
            std::thread::sleep(LEAVING);
            job.signal(libc::SIGKILL);
        };
        if waits && std::thread::Builder::new().spawn(later).is_err() {
            self.signal(libc::SIGKILL);
        }
    }

    /// The signal came from outside, as the `count`th: it is told to each shell once.
    pub fn hear(&self, signal: i32, count: usize, alone: bool) {
        if self.heard.fetch_max(count, SeqCst) < count {
            self.tell(signal, alone);
        }
    }

    /// The same for all shells in it.
    pub fn hear_all(&self, signal: i32, count: usize) {
        self.all(&mut |job, state| {
            if job.heard.fetch_max(count, SeqCst) < count {
                job.take(signal, false, state);
            }
        });
    }

    /// What still runs since that signal came gets it as well: the shells, and the `programs` if they have not got it.
    pub fn pass_on(&self, signal: i32, count: usize, programs: bool) {
        let mut state = self.state.lock().unwrap();
        if !self.has(signal) {
            return;
        }
        self.passed.fetch_or(bit(signal), SeqCst);
        if programs {
            state.send(signal, false);
        }
        for job in state.inner.iter().filter_map(Weak::upgrade) {
            job.hear(signal, count, false);
            job.pass_on(signal, count, programs);
        }
    }

    /// `kill` ends the program that is all there is to it.
    pub fn end_program(&self, pid: i32, signal: i32) -> io::Result<()> {
        self.state.lock().unwrap().killed |= signal != 0;
        signals::kill_one(pid, signal)
    }

    /// Whether it is known why a program of it was ended by a signal.
    pub fn is_ending(&self) -> bool {
        self.is_cancelled() || self.root().state.lock().unwrap().killed
    }

    /// Any signal ends it, also one with a trap: nothing is lost.
    pub fn sleep(&self, time: Duration) -> io::Result<()> {
        let state = self.state.lock().unwrap();
        let _ = self.changed.wait_timeout_while(state, time, |_| !self.is_cancelled()).unwrap();
        if self.is_cancelled() { Err(cancelled()) } else { Ok(()) }
    }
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
        job.add(child.id() as i32, None);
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
