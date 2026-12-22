//! A pane's shell: its state, and how a parsed line runs.

mod condition;
pub mod sum;
pub mod variables;

use crate::builtins;
use crate::bytes::{encode, from_os, to_os};
use crate::parse::escape::quote;
use crate::glob::{self, characters};
use crate::history::History;
use crate::job::Job;
use crate::parse::{Aliases, Arm, Assignment, Body, Command, Element, Error, Function, Item, List, Next, Pipeline, Redirect, Script, Simple, Target, Value, Word};
use crate::streams::{End, Input, Output, Streams, descriptor, pipe};
use crate::tty::Tty;
use std::collections::BTreeMap;
use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Instant;
use variables::{Elements, Key, SPACES, Variable};

/// Threads that run commands: a deep nest of `$(...)` and `( )` fits.
const STACK: usize = 512 << 10;
/// Commands within commands and calls within calls, before the thread's stack ends.
const DEEPEST: usize = 200;

/// Something that leaves the commands around it.
#[derive(Clone, Copy, PartialEq)]
pub enum Leave {
    Exit(i32),
    /// The function, or the file that `source` reads.
    Return(i32),
    /// What was typed or written on one line, after an error in it.
    Line,
    Break(usize),
    Continue(usize),
}

pub struct Background {
    pub number: usize,
    pub source: String,
    pub job: Arc<Job>,
    /// None while it runs.
    pub status: Arc<Mutex<Option<i32>>>,
}

impl Background {
    /// `$!`: the process it began with. A job inside the shell has none, and is `%1`.
    pub fn name(&self) -> String {
        self.job.first_pid().map_or(format!("%{}", self.number), |pid| pid.to_string())
    }

    pub fn is(&self, name: &str) -> bool {
        name.strip_prefix('%').map_or(self.name() == name, |number| number.parse() == Ok(self.number))
    }
}

/// What `set` and `shopt` turn on and off.
#[derive(Clone, Default)]
pub struct Options {
    /// `-e`: the first command that fails ends the shell.
    pub errexit: bool,
    /// `-u`: a variable that is not set is an error.
    pub nounset: bool,
    /// `-x`: every command is shown before it runs.
    pub xtrace: bool,
    /// `-o pipefail`: a pipeline fails when any part of it does.
    pub pipefail: bool,
    /// `-f`: `*` is a `*`.
    pub noglob: bool,
    /// `-n`: scripts are read, not run.
    pub noexec: bool,
    /// `-a`: every variable that is set is for programs too.
    pub allexport: bool,
    /// `-E`: `trap ... ERR` is for functions too.
    pub errtrace: bool,
    /// A pattern that matches nothing is no word.
    pub nullglob: bool,
    /// Patterns match names that begin with a dot.
    pub dotglob: bool,
    /// `**` is folders at any depth.
    pub globstar: bool,
    /// `-e` is for `$(...)` too.
    pub inherit_errexit: bool,
}

impl Options {
    pub fn letter(&mut self, letter: char, on: bool) -> Result<(), String> {
        match letter {
            'e' => self.errexit = on,
            'u' => self.nounset = on,
            'x' => self.xtrace = on,
            'f' => self.noglob = on,
            'n' => self.noexec = on,
            'a' => self.allexport = on,
            'E' => self.errtrace = on,
            // How it is here anyway, or about what a phone does not have.
            'b' | 'h' | 'm' | 'p' | 'v' | 'B' | 'H' | 'P' | 'T' => {}
            _ => return Err(format!("no option -{letter}")),
        }
        Ok(())
    }

    /// `-o NAME`
    pub fn name(&mut self, name: &str, on: bool) -> Result<(), String> {
        let letter = match name {
            "pipefail" => {
                self.pipefail = on;
                return Ok(());
            }
            "errexit" => 'e',
            "nounset" => 'u',
            "xtrace" => 'x',
            "noglob" => 'f',
            "noexec" => 'n',
            "allexport" => 'a',
            "errtrace" => 'E',
            "braceexpand" | "emacs" | "functrace" | "hashall" | "histexpand" | "history" | "interactive-comments" | "monitor" | "notify" | "physical"
            | "posix" | "verbose" | "vi" => 'h',
            _ => return Err(format!("no option {name}")),
        };
        self.letter(letter, on)
    }

    /// `[[ -o NAME ]]`: what is on, or how it is here anyway.
    pub fn has(&self, name: &str) -> bool {
        match name {
            "errexit" => self.errexit,
            "nounset" => self.nounset,
            "xtrace" => self.xtrace,
            "pipefail" => self.pipefail,
            "noglob" => self.noglob,
            "noexec" => self.noexec,
            "allexport" => self.allexport,
            "errtrace" => self.errtrace,
            "braceexpand" | "hashall" | "interactive-comments" => true,
            _ => false,
        }
    }

    /// Of `shopt`
    pub fn extra(&mut self, name: &str) -> Option<&mut bool> {
        Some(match name {
            "nullglob" => &mut self.nullglob,
            "dotglob" => &mut self.dotglob,
            "globstar" => &mut self.globstar,
            "inherit_errexit" => &mut self.inherit_errexit,
            _ => return None,
        })
    }

    /// `$-`
    pub fn letters(&self, interactive: bool) -> String {
        let all = [('a', self.allexport), ('e', self.errexit), ('f', self.noglob), ('h', true), ('i', interactive), ('n', self.noexec)];
        let more = [('u', self.nounset), ('x', self.xtrace), ('B', true), ('E', self.errtrace)];
        all.into_iter().chain(more).filter(|(_, on)| *on).map(|(letter, _)| letter).collect()
    }
}

/// Variables as they were, to be put back in the opposite order.
type Hidden = Vec<(String, Option<Variable>)>;

/// A function that has not returned.
#[derive(Clone)]
pub struct Call {
    pub name: String,
    /// What its `local` hides.
    hidden: Hidden,
}

/// The commands of `trap`. A subshell has none of its parent's.
#[derive(Default)]
pub struct Traps {
    pub exit: Option<String>,
    pub error: Option<String>,
}

impl Clone for Traps {
    fn clone(&self) -> Traps {
        Traps::default()
    }
}

/// A clone is a subshell: changes to it stay in it.
#[derive(Clone)]
pub struct Shell {
    pub cwd: String,
    pub variables: BTreeMap<String, Variable>,
    pub functions: BTreeMap<String, Arc<Function>>,
    pub aliases: Aliases,
    pub options: Options,
    pub traps: Traps,
    /// `$0`, `$1` ...
    pub arguments: Vec<String>,
    pub status: i32,
    /// Of each part of the last pipeline.
    pub statuses: Vec<i32>,
    /// Of the last `$(...)`: what `NAME=$(command)` ends with.
    pub substituted: i32,
    pub leave: Option<Leave>,
    /// Functions that run, the innermost last.
    pub calls: Vec<Call>,
    /// Files that `source` reads, likewise.
    pub sources: Vec<String>,
    /// Loops around the command, in this function.
    pub loops: usize,
    /// Somebody looks at the status, as `if` does: a failure does not end the shell.
    guarded: bool,
    depth: usize,
    /// Of the command that runs, in its script.
    pub line: usize,
    /// The commands of `trap ... ERR` run: the line stays that of the failure.
    trapped: bool,
    /// When `$SECONDS` was 0.
    pub started: Instant,
    /// How far `getopts` is in an argument that holds several letters.
    pub letter: usize,
    /// What `<(...)` wrote for the commands that run now.
    files: Vec<PathBuf>,
    pub background: Arc<Mutex<Vec<Background>>>,
    /// The number of the last `&`.
    pub last_job: Option<usize>,
    pub tty: Arc<Tty>,
    pub history: Arc<History>,
}

impl Shell {
    pub fn new(tty: Arc<Tty>, history: Arc<History>, home: &str, environment: impl IntoIterator<Item = (String, String)>) -> Shell {
        let mut shell = Shell {
            cwd: if Path::new(&to_os(home)).is_dir() { home.into() } else { "/".into() },
            variables: BTreeMap::new(),
            functions: BTreeMap::new(),
            aliases: Aliases::from([("ll".into(), "ls -l".into()), ("la".into(), "ls -la".into())]),
            options: Options::default(),
            traps: Traps::default(),
            arguments: vec!["vsh".into()],
            status: 0,
            statuses: Vec::new(),
            substituted: 0,
            leave: None,
            calls: Vec::new(),
            sources: Vec::new(),
            loops: 0,
            guarded: false,
            depth: 0,
            line: 1,
            trapped: false,
            started: Instant::now(),
            letter: 0,
            files: Vec::new(),
            background: Arc::default(),
            last_job: None,
            tty,
            history,
        };
        for (name, value) in environment {
            shell.export(&name, value);
        }
        shell.export("HOME", home.into());
        shell.export("TERM", shell.tty.term.clone());
        shell.export("PWD", shell.cwd.clone());
        shell.variables.insert("IFS".into(), Variable { value: SPACES.into(), ..Variable::default() });
        shell
    }

    /// The shell that a program or a script starts in: of this one, only what is exported.
    pub fn fresh(&self) -> Shell {
        let environment = self.variables.iter().filter(|(_, variable)| variable.exported).map(|(name, variable)| (name.clone(), variable.value.clone()));
        let mut shell = Shell::new(self.tty.clone(), self.history.clone(), self.get("HOME").unwrap_or("/"), environment);
        // Programs are looked for where this shell would, exported or not.
        if let Some(path) = self.variables.get("PATH") {
            shell.variables.insert("PATH".into(), path.clone());
        }
        (shell.cwd, shell.depth, shell.background) = (self.cwd.clone(), self.depth, self.background.clone());
        shell
    }

    /// Absolute: the process has one working directory for every pane, so nothing relies on it. An empty name stays
    /// empty, so that no file has it: `rm -r "$UNSET"` must not mean the current folder.
    pub fn path(&self, name: &str) -> PathBuf {
        if name.is_empty() {
            return PathBuf::new();
        }
        let mut path = PathBuf::from("/");
        for part in Path::new(&to_os(&self.cwd)).join(to_os(name)).components() {
            match part {
                Component::ParentDir => drop(path.pop()),
                Component::Normal(name) => path.push(name),
                _ => {}
            }
        }
        path
    }

    pub fn complain(&self, io: &Streams, text: &str) {
        let _ = io.err.write(&encode(&format!("{text}\n")), None);
    }

    /// Runs a script's text, or a line that is known to be whole, and ends the shell.
    pub fn run_text(&mut self, text: &str, io: &Streams) -> i32 {
        self.include(text, io);
        self.finish(io)
    }

    /// Runs a script's text as part of this shell, each line before the next one is read.
    pub fn include(&mut self, text: &str, io: &Streams) -> i32 {
        let (line, mut io) = (self.line, io.clone());
        let text: Vec<char> = text.chars().collect();
        let mut script = Script::new(&text);
        let mut status = 0;
        while self.leave.is_none() && !io.job.is_cancelled() {
            match script.next(&self.aliases) {
                Ok(None) => break,
                Ok(_) if self.options.noexec => {}
                Ok(Some(list)) => status = self.run_lines(&list, &mut io),
                Err(error) => {
                    self.complain(&io, &describe(&error));
                    status = 2;
                    break;
                }
            }
        }
        (self.line, self.status) = (line, io.job.cancelled_status().unwrap_or(status));
        self.status
    }

    /// An error in a word or a sum ends its line; the next one runs.
    pub fn run_lines(&mut self, list: &List, io: &mut Streams) -> i32 {
        for line in list.0.split_inclusive(|item| item.ends_line) {
            self.run(line, io);
            if self.leave == Some(Leave::Line) {
                self.leave = None;
            }
        }
        self.status
    }

    /// The shell ends: `trap '...' EXIT` runs, and may say what the status is.
    pub fn finish(&mut self, io: &Streams) -> i32 {
        let status = if let Some(Leave::Exit(status)) = self.leave.take() { status } else { self.status };
        self.status = status;
        if let Some(commands) = self.traps.exit.take() {
            // Also after ^C, which would end what it runs.
            self.include(&commands, &Streams { job: Job::new(), ..io.clone() });
        }
        self.status = if let Some(Leave::Exit(status)) = self.leave.take() { status } else { status };
        self.status
    }

    /// `&mut`: `exec > file` changes where the commands after it write.
    pub fn run(&mut self, items: &[Item], io: &mut Streams) -> i32 {
        for item in items {
            if io.job.is_cancelled() || self.leave.is_some() {
                break;
            }
            if !self.trapped {
                self.line = item.line;
            }
            self.status = if item.background { self.start_background(item, io) } else { self.chain(item, io) };
        }
        self.status = io.job.cancelled_status().unwrap_or(self.status);
        self.status
    }

    /// Runs something whose failure is an answer, not an error.
    fn guard<T>(&mut self, guarded: bool, run: impl FnOnce(&mut Shell) -> T) -> T {
        let before = self.guarded;
        self.guarded |= guarded;
        let result = run(self);
        self.guarded = before;
        result
    }

    fn chain(&mut self, item: &Item, io: &mut Streams) -> i32 {
        let last = item.rest.len();
        let mut status = self.guard(last > 0, |shell| shell.pipeline(&item.first, io));
        for (i, (and, pipeline)) in item.rest.iter().enumerate() {
            if self.leave.is_some() || io.job.is_cancelled() {
                break;
            }
            if (status == 0) == *and {
                status = self.guard(i + 1 < last, |shell| shell.pipeline(pipeline, io));
            }
        }
        status
    }

    fn start_background(&mut self, item: &Item, io: &Streams) -> i32 {
        let job = Job::new();
        let status = Arc::new(Mutex::new(None));
        let mut jobs = self.background.lock().unwrap();
        let number = jobs.iter().map(|job| job.number).max().unwrap_or(0) + 1;
        let (mut shell, item_) = (self.clone(), Item { background: false, ..item.clone() });
        let mut streams = Streams { input: Input::Empty, job: job.clone(), ..io.clone() };
        let done = status.clone();
        let started = thread::Builder::new().stack_size(STACK).spawn(move || {
            shell.run(&[item_], &mut streams);
            *done.lock().unwrap() = Some(shell.finish(&streams));
            streams.job.begins_with(None);
            shell.tty.wake();
        });
        if started.is_err() {
            drop(jobs);
            self.complain(io, "no room for another job");
            return 1;
        }
        jobs.push(Background { number, source: item.source.clone(), job, status });
        drop(jobs);
        self.last_job = Some(number);
        0
    }

    fn pipeline(&mut self, pipeline: &Pipeline, io: &mut Streams) -> i32 {
        let started = Instant::now();
        let status = self.guard(pipeline.negate, |shell| match pipeline.stages.as_slice() {
            [one] => shell.command(one, io),
            stages => shell.stages(stages, io),
        });
        if pipeline.stages.len() == 1 {
            self.statuses = vec![status];
        }
        self.status = status;
        if pipeline.timed {
            self.complain(io, &format!("{:.3} s", started.elapsed().as_secs_f64()));
        }
        if pipeline.negate {
            return (status == 0) as i32;
        }
        // What failed inside these was looked at there already.
        let looked_at = |body: &Body| !matches!(body, Body::Simple(_) | Body::Subshell(_) | Body::Condition(_) | Body::Sum(_));
        if status == 0 || self.guarded || self.leave.is_some() || io.job.is_cancelled() || matches!(pipeline.stages.as_slice(), [one] if looked_at(&one.body)) {
            return status;
        }
        if let Some(commands) = self.traps.error.clone().filter(|_| self.calls.is_empty() || self.options.errtrace) {
            self.trapped = true;
            self.guard(true, |shell| shell.include(&commands, io));
            (self.trapped, self.status) = (false, status);
        }
        if self.options.errexit && self.leave.is_none() {
            self.leave = Some(Leave::Exit(status));
        }
        status
    }

    /// Every stage is a subshell on a thread of its own.
    fn stages(&mut self, stages: &[Command], io: &Streams) -> i32 {
        let (last, others) = stages.split_last().unwrap();
        let run = |mut shell: Shell, stage: &Command, mut streams: Streams| {
            shell.status = shell.command(stage, &mut streams);
            shell.finish(&streams)
        };
        let statuses = thread::scope(|scope| {
            let mut input = io.input.clone();
            let mut running = Vec::new();
            for stage in others {
                let Ok((reader, writer)) = pipe() else {
                    self.complain(io, "no room for another pipe");
                    return vec![1];
                };
                let input = std::mem::replace(&mut input, Input::File(Arc::new(reader)));
                let streams = Streams { input, out: Output::File(Arc::new(writer)), ..io.clone() };
                let shell = self.clone();
                match thread::Builder::new().stack_size(STACK).spawn_scoped(scope, move || run(shell, stage, streams)) {
                    Ok(thread) => running.push(thread),
                    Err(_) => {
                        self.complain(io, "no room for another command");
                        return vec![1];
                    }
                }
            }
            // Its input goes with it, before the others are waited for: a stage that still writes must see that nobody reads.
            let status = run(self.clone(), last, Streams { input, ..io.clone() });
            running.into_iter().map(|thread| thread.join().unwrap_or(1)).chain([status]).collect()
        });
        self.statuses = statuses;
        let mut failures = self.statuses.iter().rev().copied().filter(|&status| status != 0);
        if self.options.pipefail { failures.next().unwrap_or(0) } else { *self.statuses.last().unwrap() }
    }

    fn command(&mut self, command: &Command, io: &mut Streams) -> i32 {
        if self.depth == DEEPEST {
            self.complain(io, "too many commands within commands");
            self.leave = Some(Leave::Exit(1));
            return 1;
        }
        self.depth += 1;
        let files = self.files.len();
        let result = match &command.body {
            Body::Simple(simple) => self.simple(simple, &command.redirects, io),
            body if command.redirects.is_empty() => self.compound(body, io),
            body => match self.redirect(&command.redirects, io) {
                Ok(mut streams) => self.compound(body, &mut streams),
                Err(error) => {
                    self.complain(io, &error);
                    Ok(1)
                }
            },
        };
        self.depth -= 1;
        for file in self.files.drain(files..) {
            let _ = std::fs::remove_file(file);
        }
        result.unwrap_or_else(|error| {
            self.complain(io, &error);
            self.leave.get_or_insert(Leave::Line);
            1
        })
    }

    /// Err: an error in a word or a sum.
    fn compound(&mut self, body: &Body, io: &mut Streams) -> Result<i32, String> {
        Ok(match body {
            Body::Simple(_) => unreachable!(),
            Body::Group(list) => self.run(&list.0, io),
            Body::Subshell(list) => {
                let (mut shell, mut io) = (self.clone(), io.clone());
                shell.run(&list.0, &mut io);
                shell.finish(&io)
            }
            Body::If { arms, otherwise } => {
                for (test, body) in arms {
                    let passed = self.guard(true, |shell| shell.run(&test.0, io)) == 0;
                    if self.leave.is_some() || io.job.is_cancelled() {
                        return Ok(self.status);
                    }
                    if passed {
                        return Ok(self.run(&body.0, io));
                    }
                }
                otherwise.as_ref().map_or(0, |list| self.run(&list.0, io))
            }
            Body::Loop { until, test, body } => {
                self.repeat(body, io, |shell, io| Ok((shell.guard(true, |shell| shell.run(&test.0, io)) == 0) != *until))?
            }
            Body::For { name, words, body } => {
                let mut values = self.words(words, io)?.into_iter();
                self.repeat(body, io, |shell, _| values.next().map(|value| shell.assign(name, None, value)).transpose().map(|next| next.is_some()))?
            }
            Body::Count { start, test, step, body } => {
                self.sum(start, io)?;
                let mut first = true;
                self.repeat(body, io, |shell, io| {
                    if !std::mem::take(&mut first) {
                        shell.sum(step, io)?;
                    }
                    Ok(shell.sum(test, io)? != 0)
                })?
            }
            Body::Case { word, arms } => self.case(word, arms, io)?,
            Body::Condition(condition) => !self.condition(condition, io)? as i32,
            Body::Sum(expression) => match self.sum(expression, io) {
                Ok(value) => (value == 0) as i32,
                Err(error) => {
                    self.complain(io, &error);
                    1
                }
            },
            Body::Function { name, function } => {
                self.functions.insert(name.clone(), function.clone());
                0
            }
        })
    }

    fn repeat(&mut self, body: &List, io: &mut Streams, mut more: impl FnMut(&mut Shell, &mut Streams) -> Result<bool, String>) -> Result<i32, String> {
        let mut status = 0;
        self.loops += 1;
        let mut go_on = more(self, io);
        while let Ok(true) = go_on {
            if self.leave.is_none() {
                status = self.run(&body.0, io);
            }
            match self.leave {
                Some(Leave::Continue(1)) => self.leave = None,
                Some(Leave::Continue(outer)) => self.leave = Some(Leave::Continue(outer - 1)),
                Some(Leave::Break(1)) => {
                    self.leave = None;
                    break;
                }
                Some(Leave::Break(outer)) => self.leave = Some(Leave::Break(outer - 1)),
                _ => {}
            }
            if self.leave.is_some() || io.job.is_cancelled() {
                break;
            }
            go_on = more(self, io);
        }
        self.loops -= 1;
        go_on.map(|_| status)
    }

    fn case(&mut self, word: &Word, arms: &[Arm], io: &mut Streams) -> Result<i32, String> {
        let text = characters(&self.text(word, io)?);
        let (mut status, mut run) = (0, false);
        for arm in arms {
            for pattern in &arm.patterns {
                run = run || glob::matches(&self.pattern(pattern, io)?, &text);
            }
            if run {
                status = self.run(&arm.body.0, io);
                if arm.next == Next::Leave || self.leave.is_some() {
                    break;
                }
                run = arm.next == Next::Run;
            }
        }
        Ok(status)
    }

    fn simple(&mut self, simple: &Simple, redirects: &[Redirect], io: &mut Streams) -> Result<i32, String> {
        self.substituted = 0;
        let words = self.words(&simple.words, io)?;
        if words.is_empty() {
            for assignment in &simple.assignments {
                self.give(assignment, io)?;
            }
            if let Err(error) = self.redirect(redirects, io) {
                self.complain(io, &error);
                return Ok(1);
            }
            return Ok(self.substituted);
        }
        let mut arrays = Vec::new();
        for (name, values) in &simple.arrays {
            arrays.push((name, self.elements(values, io)?));
        }
        let mut redirected;
        let io = if redirects.is_empty() {
            io
        } else {
            redirected = match self.redirect(redirects, io) {
                Ok(streams) => streams,
                Err(error) => {
                    self.complain(io, &error);
                    return Ok(1);
                }
            };
            if words == ["exec"] {
                *io = redirected;
                return Ok(0);
            }
            &mut redirected
        };
        // `NAME=value command`: for this command only.
        let mut hidden = Hidden::new();
        for assignment in &simple.assignments {
            hidden.push((assignment.name.clone(), self.variables.get(&assignment.name).cloned()));
            if let Err(error) = self.give(assignment, io) {
                self.put_back(hidden);
                return Err(error);
            }
            self.variables.entry(assignment.name.clone()).and_modify(|variable| variable.exported = true);
        }
        if self.options.xtrace {
            self.complain(io, &format!("+ {}", words.iter().map(|word| quote(word)).collect::<Vec<_>>().join(" ")));
        }
        let status = io.job.cancelled_status().unwrap_or_else(|| self.invoke(&words, io));
        self.put_back(hidden);
        for (name, values) in arrays {
            self.set_elements(name, false, values)?;
        }
        Ok(status)
    }

    fn give(&mut self, assignment: &Assignment, io: &Streams) -> Result<(), String> {
        let Assignment { name, index, append, value } = assignment;
        let key = index.as_ref().map(|index| self.key_of(name, index, io)).transpose()?;
        match value {
            Value::Array(words) => {
                let elements = self.elements(words, io)?;
                self.check(name)?;
                self.set_elements(name, *append, elements)
            }
            Value::Text(word) => {
                let mut value = self.text(word, io)?;
                if *append {
                    value = self.appended(name, key.as_ref(), value);
                }
                if self.options.xtrace {
                    self.complain(io, &format!("+ {name}={}", quote(&value)));
                }
                self.assign(name, key, value)
            }
        }
    }

    /// What the word between the `[ ]` after a name stands for.
    pub fn key_of(&mut self, name: &str, index: &Word, io: &Streams) -> Result<Key, String> {
        let text = self.text(index, io)?;
        self.key(name, &text)
    }

    /// The words of `NAME=(...)`.
    fn elements(&mut self, elements: &[Element], io: &Streams) -> Result<Elements, String> {
        let mut out = Elements::new();
        for Element { index, word } in elements {
            match index {
                Some(index) => out.push((Some(self.text(index, io)?), self.text(word, io)?)),
                None => out.extend(self.words(std::slice::from_ref(word), io)?.into_iter().map(|value| (None, value))),
            }
        }
        Ok(out)
    }

    /// `+=`: text goes on, an integer grows.
    pub fn appended(&self, name: &str, key: Option<&Key>, value: String) -> String {
        let before = self.element(name, key).unwrap_or_default();
        let plus = if self.variables.get(name).is_some_and(|variable| variable.integer) { "+" } else { "" };
        before + plus + &value
    }

    fn put_back(&mut self, hidden: Hidden) {
        for (name, variable) in hidden.into_iter().rev() {
            match variable {
                Some(variable) => drop(self.variables.insert(name, variable)),
                None => drop(self.variables.remove(&name)),
            }
        }
    }

    /// `local NAME`: the variable is another one until the function returns. False outside of one.
    pub fn hide(&mut self, name: &str) -> bool {
        let Some(call) = self.calls.last_mut() else { return false };
        if !call.hidden.iter().any(|(hidden, _)| hidden == name) {
            call.hidden.push((name.into(), self.variables.remove(name)));
        }
        true
    }

    /// Runs a command by its name and arguments.
    pub fn invoke(&mut self, words: &[String], io: &mut Streams) -> i32 {
        match self.functions.get(&words[0]).cloned() {
            Some(function) => self.call(&function.body, words, io),
            None => self.invoke_command(words, io),
        }
    }

    /// The same, but not a function.
    pub fn invoke_command(&mut self, words: &[String], io: &Streams) -> i32 {
        match builtins::find(stands_in(&words[0])) {
            Some(builtin) => builtins::run(self, builtin, words, io),
            None => self.fresh().external(words, io),
        }
    }

    fn call(&mut self, body: &Command, words: &[String], io: &mut Streams) -> i32 {
        let arguments = [&self.arguments[..1], &words[1..]].concat();
        let arguments = std::mem::replace(&mut self.arguments, arguments);
        let (line, loops) = (self.line, std::mem::take(&mut self.loops));
        self.calls.push(Call { name: words[0].clone(), hidden: Hidden::new() });
        let status = self.command(body, io);
        if let Some(call) = self.calls.pop() {
            self.put_back(call.hidden);
        }
        (self.arguments, self.line, self.loops) = (arguments, line, loops);
        self.returned(status)
    }

    /// After a function or a sourced file: `return` got here.
    pub fn returned(&mut self, status: i32) -> i32 {
        let Some(Leave::Return(status)) = self.leave else { return status };
        self.leave = None;
        status
    }

    fn redirect(&mut self, redirects: &[Redirect], io: &Streams) -> Result<Streams, String> {
        let mut streams = io.clone();
        for Redirect { fd, to } in redirects {
            let end = match to {
                Target::Read(word) => {
                    let name = self.text(word, io)?;
                    Some(End::Input(self.reads(&name, &streams).map_err(|error| format!("{name}: {}", why(&error)))?))
                }
                Target::Write(word) | Target::Append(word) => {
                    let name = self.text(word, io)?;
                    let output = self.writes(&name, matches!(to, Target::Append(_)), &streams);
                    Some(End::Output(output.map_err(|error| format!("{name}: {}", why(&error)))?))
                }
                Target::Text(word) => Some(End::Input(Input::File(Arc::new(self.document(word, io)?)))),
                Target::Output(list) => Some(End::Input(Input::File(Arc::new(self.output(list, io)?)))),
                Target::Same(from) => Some(streams.get(*from)?),
                Target::Named { word, both } => {
                    let name = self.text(word, io)?;
                    self.named(&name, *both, &mut streams)?
                }
                Target::Close => None,
            };
            streams.set(*fd, end)?;
        }
        Ok(streams)
    }

    /// What `>&NAME` stands for: a descriptor's number, with a `-` after it one that is closed then, or `-` alone.
    fn named(&self, name: &str, both: bool, streams: &mut Streams) -> Result<Option<End>, String> {
        let number = name.strip_suffix('-').unwrap_or(name);
        if number.is_empty() && !name.is_empty() {
            return Ok(None);
        }
        if let Ok(from) = number.parse() {
            let end = streams.get(from)?;
            if number != name {
                streams.set(from, None)?;
            }
            return Ok(Some(end));
        }
        if !both || number.bytes().all(|b| b.is_ascii_digit()) {
            return Err(format!("\"{name}\" is no descriptor"));
        }
        let end = End::Output(self.writes(name, false, streams).map_err(|error| format!("{name}: {}", why(&error)))?);
        streams.set(2, Some(end.clone()))?;
        Ok(Some(end))
    }

    /// A file to read from, by its name.
    pub fn reads(&self, name: &str, io: &Streams) -> io::Result<Input> {
        let Some(number) = descriptor(name) else { return Ok(Input::File(Arc::new(File::open(self.path(name))?))) };
        match io.get(number) {
            Ok(End::Input(input)) => Ok(input),
            _ => Err(io::Error::other("cannot be read")),
        }
    }

    fn writes(&self, name: &str, append: bool, io: &Streams) -> io::Result<Output> {
        let Some(number) = descriptor(name) else {
            let mut options = OpenOptions::new();
            if append { options.append(true) } else { options.write(true).truncate(true) };
            return Ok(Output::File(Arc::new(options.create(true).open(self.path(name))?)));
        };
        match io.get(number) {
            Ok(End::Output(output)) => Ok(output),
            _ => Err(io::Error::other("cannot be written to")),
        }
    }

    /// `<(...)`: the name of a file with what the commands print. They have ended by then.
    pub fn file(&mut self, list: &List, io: &Streams) -> Result<String, String> {
        static NUMBER: AtomicUsize = AtomicUsize::new(0);
        let path = std::env::temp_dir().join(format!("vsh-{}-{}", std::process::id(), NUMBER.fetch_add(1, Relaxed)));
        let file = File::create(&path).map_err(|error| format!("{}: {}", path.display(), why(&error)))?;
        self.files.push(path.clone());
        let mut shell = self.clone();
        let mut streams = Streams { out: Output::File(Arc::new(file)), ..io.clone() };
        shell.run(&list.0, &mut streams);
        shell.finish(&streams);
        Ok(from_os(path))
    }

    /// A pipe that a here-document comes out of. It may be longer than a pipe holds.
    fn document(&mut self, word: &Word, io: &Streams) -> Result<File, String> {
        let text = self.text(word, io)?;
        let (reader, mut writer) = pipe().map_err(|error| why(&error))?;
        thread::spawn(move || drop(writer.write_all(&encode(&text))));
        Ok(reader)
    }

    /// `< <(...)`: a pipe that these commands write to.
    fn output(&self, list: &List, io: &Streams) -> Result<File, String> {
        let (reader, writer) = pipe().map_err(|error| why(&error))?;
        let (mut shell, list) = (self.clone(), list.clone());
        let mut streams = Streams { out: Output::File(Arc::new(writer)), ..io.clone() };
        let run = move || {
            shell.run(&list.0, &mut streams);
            shell.finish(&streams);
        };
        thread::Builder::new().stack_size(STACK).spawn(run).map_err(|error| why(&error))?;
        Ok(reader)
    }
}

/// The command that a program's path stands for: `/usr/bin/env` is `env`. The phone keeps no such files.
pub fn stands_in(name: &str) -> &str {
    match name.rsplit_once('/') {
        Some(("/bin" | "/sbin" | "/usr/bin" | "/usr/sbin" | "/usr/local/bin", base)) if !Path::new(name).exists() => base,
        _ => name,
    }
}

pub fn describe(error: &Error) -> String {
    match error {
        Error::Incomplete => "the line is not complete".into(),
        Error::Syntax(what) => what.clone(),
    }
}

/// "No such file or directory", without Rust's "(os error 2)".
pub fn why(error: &std::io::Error) -> String {
    let text = error.to_string();
    text.split(" (os error").next().unwrap_or(&text).to_string()
}

#[cfg(test)]
mod tests {
    use crate::testing::{folder, run_in, shell};

    /// What each line prints to 1 and 2 together with its status, in one shell.
    fn check(name: &str, lines: &[(&str, i32, &str)]) {
        let mut shell = shell(&folder(name));
        for (line, status, output) in lines {
            let (code, out, err) = run_in(&mut shell, line);
            assert_eq!((code, format!("{out}{err}").as_str()), (*status, *output), "{line}");
        }
    }

    #[test]
    fn variables_and_quoting() {
        check("variables", &[
            ("a='x  y'; echo $a \"$a\" '$a' ${a}z ${b:-no thing} \\$a", 0, "x y x  y $a x yz no thing $a\n"),
            ("e=; echo \"$e\" $e | wc -c", 0, "1\n"),
            ("printf '[%s]' a\"\" '' $e \"$e\" b", 0, "[a][][][b]"),
            ("a=1 env | grep ^a=; echo $a", 0, "a=1\nx y\n"),
            ("export a=2; env | grep ^a=", 0, "a=2\n"),
            ("false; echo $? $?; echo $?", 0, "1 1\n0\n"),
            ("x=$(false); echo $?; x=1; echo $?", 0, "1\n0\n"),
            ("cd /; echo ~root ~/x \"~\" | sed s/a/a/ | grep -c x", 0, "1\n"),
            ("echo \"$(printf 'a\\nb\\n\\n')\" $(printf 'c\\nd\\n')", 0, "a\nb c d\n"),
        ]);
    }

    #[test]
    fn home_folders() {
        check("home", &[
            ("HOME=/h; p=/a:~/b:~; echo $p; p=~:~/b\"$p\"~/c; echo $p; export q=$p:~/d; echo ${q##*:}", 0, "/a:/h/b:/h\n/h:/h/b/a:/h/b:/h~/c\n/h/d\n"),
            ("p=a:\"~/b\":\\~/c:~d/e:~$q; echo $p; echo a:~/b x=~/b:~ 'y'=~/b --p=~/b; f() { local r=~:~; echo $r; }; f", 0,
                "a:~/b:~/c:~d/e:~/h:/h/b/a:/h/b:/h~/c:/h/d\na:~/b x=/h/b:/h y=~/b --p=~/b\n/h:/h\n"),
            ("p=${NO:-a:~/b}; echo $p; for p in x=~/b; do echo $p; done; p+=:~; echo $p; a=(x:~/b); echo $a", 0, "a:/h/b\nx=/h/b\nx=/h/b:/h\nx:~/b\n"),
        ]);
    }

    #[test]
    fn names_in_variables() {
        check("indirect", &[
            ("f() { for ((i = 1; i <= $#; i++)); do echo \"${!i}\"; done; echo ${!#} ${!1:-c}; }; f p 'q r'", 0, "p\nq r\nq r c\n"),
            ("n=v; v='a  b'; echo \"${!n:-no}\" ${!n%b} ${!n:0:1} ${!n+set}; n=w; echo ${!n:-c d} \"${!n-e  f}\" ${!n:=g}$w", 0, "a  b a a set\nc d e  f gg\n"),
            ("a=(1 '2 3'); r='a[@]'; for n in \"${!r}\"; do echo $n.; done; r='a[1]'; echo ${!r}; i=0 r='a[$i]'; echo ${!r}; r='a[@]'; export x=${!r}; echo \"$x\"", 0, "1.\n2 3.\n2 3\n1\n1 2 3\n"),
            ("A_1=x; A_2=y; echo ${!A_*}; for n in \"${!A_@}\"; do echo ${!n}; done; echo \"[${!NONE@}]\"; a=(v w); echo ${!a[1]} ${!a[@]}", 0, "A_1 A_2\nx\ny\n[]\ng 0 1\n"),
            ("n='x y'; echo ${!n:-no}; echo not", 1, "${!n}: \"x y\" is not a name\n"),
            ("echo ${!nothing}", 1, "${!nothing}: \"\" is not a name\n"),
        ]);
    }

    #[test]
    fn owners_modes_and_options() {
        check("owners", &[
            ("touch f g; chgrp $(/usr/bin/id -g) f; chmod 6755 f; mkdir t; chmod 1777 t; [[ -O f && -G f && -u f && -g f && ! -k f && -k t ]] && echo is; for t in O G u g k; do [ -$t no ] || printf $t; done; [ -u g ]", 1, "is\nOGugk"),
            ("[[ -o pipefail ]] || echo off; set -o pipefail; [[ -o pipefail && ! -o errexit && -o braceexpand && ! -o nothing ]] && [ -o pipefail ] && echo on; set +o pipefail", 0, "off\non\n"),
            ("[ ! -o errexit ] && [ ! -a no ] && [ ! '' -a x ] && echo not; [ ! x -o y ] || [ '' -o '' ] || echo or", 0, "not\nor\n"),
        ]);
    }

    /// The word of `${name:-word}` is split like a value, but for what is quoted in it.
    #[test]
    fn words_for_a_missing_value() {
        check("missing", &[
            ("for f in ${NO:-a.c b.c}; do echo $f; done; p=/usr; printf '[%s]' ${p:+--prefix \"$p\"} ${NO-c d}", 0, "a.c\nb.c\n[--prefix][/usr][c][d]"),
            ("printf '[%s]' x${NO:-a \"b  c\" 'd  '\\ e }y ${NO:-${NO:-1 2}} \"${NO:-a  b}\" ${NO:-\"\"} ${NO:-}", 0, "[xa][b  c][d   e][y][1][2][a  b][]"),
            ("touch 1.z 2.z; echo ${NO:-*.z '*.z'}; v=${NO:-a  b}; echo \"$v\"; export w=${NO:-a  b}; echo \"$w\"", 0, "1.z 2.z *.z\na  b\na  b\n"),
            ("IFS=:; printf '[%s]' ${NO:-a:b c}; unset IFS", 0, "[a][b c]"),
        ]);
    }

    #[test]
    fn control() {
        check("control", &[
            ("true && echo a || echo b; false && echo c || echo d; ! true || echo e", 0, "a\nd\ne\n"),
            ("if false; then echo 1; elif true; then echo 2; else echo 3; fi", 0, "2\n"),
            ("for i in 1 2 3 4; do [ $i = 2 ] && continue; [ $i = 4 ] && break; echo $i; done; echo end", 0, "1\n3\nend\n"),
            ("for i in a b; do for j in 1 2; do echo $i$j; break 2; done; done; echo $i", 0, "a1\na\n"),
            ("n=; while [ ${n:-0} != xxx ]; do n=x$n; done; echo $n", 0, "xxx\n"),
            ("until true; do echo never; done; echo $?", 0, "0\n"),
            ("(cd /; x=in; pwd); echo ${x:-out}; { x=in; }; echo $x", 0, "/\nout\nin\n"),
            ("(exit 3); echo $?; (exit 4) || echo no", 0, "3\nno\n"),
            ("f() { f; }; f", 1, "too many commands within commands\n"),
            ("exit 5; echo not reached", 5, ""),
        ]);
    }

    #[test]
    fn pipelines_and_files() {
        check("pipelines", &[
            ("seq 5 | grep -v 3 | tail -n 2", 0, "4\n5\n"),
            ("yes | head -n 2", 0, "y\ny\n"),
            ("seq 3 | while read n; do echo $n.; done", 0, "1.\n2.\n3.\n"),
            ("false | true; echo $?; true | false; echo $?", 0, "0\n1\n"),
            ("echo one > f; echo two >> f; cat < f; cat f nofile > g 2>&1; cat g", 0, "one\ntwo\none\ntwo\ncat: nofile: No such file or directory\n"),
            ("cat <<E | tr a-z A-Z\nhi $(echo you)\nE", 0, "HI YOU\n"),
            ("echo x > no/where; echo $?", 0, "1\nno/where: No such file or directory\n"),
            ("nosuch; echo $?", 0, "127\nnosuch: not found\n"),
        ]);
    }

    /// Bytes that are not UTF-8 come out as they went in, and count as characters.
    #[test]
    fn bytes_of_any_encoding() {
        check("bytes", &[
            ("printf 'a\\351 b\\\\\\377c\\n' > f; x=$(cat f); echo \"$x\" | cmp - f && read -r y < f && [ \"$x\" = \"$y\" ] && cat <<< $y | cmp - f && mapfile z < f && printf %s \"$z\" | cmp - f && echo ${#x} ${#z}", 0, "7 8\n"),
            ("read x < f; echo $x | xxd; for w in $(<f); do echo ${#w}; done; [[ $x == a?' b'?c ]] && [[ $x =~ a(.) ]] && [ ${BASH_REMATCH[1]} = $'\\351' ] && echo ${x%?' b'*}", 0,
                "00000000: 61e9 2062 ff63 0a                        a. b.c.\n2\n4\na\n"),
            ("export X=$'\\351'; /bin/sh -c 'printf \"$X$1\"' - $'\\377' | xxd; echo \"${X/$X/ok}\" ${X#$X}. $(printf %d \"'$X\"); case $X in [[:print:]]) ;; [$X]) echo in;; esac", 0,
                "00000000: e9ff                                     ..\nok . 233\nin\n"),
            // Not every system has such names.
            ("n=$'\\351'; mkdir d; { echo in > d/$n; } 2> /dev/null || { n=e; echo in > d/$n; }; for f in d/*; do cat $f; done; cp -r d c; find c -type f | xargs cat; cd c; [ \"$(ls)$(echo ?)\" = $n$n ] && rm $n && ls", 0, "in\nin\n"),
            ("printf 'echo x\\0\\n' > s; sh s; . ./s", 1, "s: is not a script\n.: ./s: is not a script\n"),
        ]);
    }

    #[test]
    fn programs() {
        check("programs", &[
            ("/bin/echo a b", 0, "a b\n"),
            ("/bin/sh -c 'echo out; echo err >&2; exit 7' 2>&1", 7, "out\nerr\n"),
            ("printf 'c\\nb\\n' | /usr/bin/sort | cat -n", 0, "     1  b\n     2  c\n"),
            ("echo $(/bin/echo in) | /bin/cat", 0, "in\n"),
            ("cd /; /bin/pwd", 0, "/\n"),
            ("X=5 /bin/sh -c 'echo $X'; echo ${X:-none}", 0, "5\nnone\n"),
            ("/bin/sh -c 'kill -9 $$' | cat; /bin/sh -c 'kill -15 $$'; echo $?", 0, "143\n/bin/sh: closed by the phone, which needed its app slot or its memory\n"),
            ("/bin/sh -c 'sleep 3 & echo left'", 0, "left\n"),
            ("/", 126, "/: is a folder\n"),
        ]);
    }

    #[test]
    fn scripts() {
        check("scripts", &[
            ("printf '#!/bin/bash\\necho $0 $# \"$@\" $2; x=1; exit 9\\n' > s", 0, ""),
            ("./s 'a b' c; echo $? ${x:-kept out}", 0, "./s 2 a b c c\n9 kept out\n"),
            ("sh s; echo $?", 0, "s 0\n9\n"),
            ("echo 'y=2' > t; source t; echo $y", 0, "2\n"),
            ("printf '#!/usr/bin/env cat\\ntext\\n' > c; ./c", 0, "#!/usr/bin/env cat\ntext\n"),
            ("printf '\\0\\1' > z; ./z 2> /dev/null", 126, ""),
        ]);
    }

    /// What is after a line is not looked at before it has run.
    #[test]
    fn scripts_line_by_line() {
        check("lines", &[
            ("echo a; echo b\necho c; fi\necho d", 2, "a\nb\nunexpected fi\n"),
            ("echo a\nselect x in y; do z; done\necho b", 2, "a\nselect is not supported\n"),
            ("echo a\necho 'b", 2, "a\nthe line is not complete\n"),
            ("if true; then\n  echo a; exit 3\nfi\n)) 'x `${", 3, "a\n"),
            ("alias hi='echo hello'\nhi you; alias hi='echo again'; hi you\nhi; f() { echo f; }\nf; unalias hi\nhi", 127, "hello you\nhello you\nagain\nf\nhi: not found\n"),
            ("alias two='echo 1\necho 2'; echo 0\ntwo; echo 3\necho 4", 0, "0\n1\n2\n3\n4\n"),
            ("eval 'echo a\nfi\necho b'; echo $?; false; eval ''; echo $?; false; eval '# nothing'; echo $?; false; eval 'echo $?\n\n'", 0, "a\n2\n0\n0\n1\nunexpected fi\n"),
            ("printf 'echo a\\nreturn 4\\n)))' > s; . ./s; echo $?; printf 'x=1\\n)))\\nx=2' > s; . ./s; echo $? $x; sh s; echo $?", 0, "a\n4\n2 1\n2\nunexpected )\nunexpected )\n"),
            ("for i in 1 2 3; do eval 'echo $i\n[ $i = 2 ] && break\ncontinue\n)))'; echo no; done", 0, "1\n2\n"),
            ("exec 3> f\necho a >&3\ntrap 'echo end' EXIT\ncat f - <<X |\n$(echo b)\nX\n\nsed s/^/-/ &&\n  # no more\necho and; echo $LINENO\necho $LINENO; ((", 2, "-a\n-b\nand\n10\nend\nthe line is not complete\n"),
            ("set -n\necho a\nfi", 2, "unexpected fi\n"),
        ]);
    }

    /// Every line is read once, however many there are and whatever is around them.
    #[test]
    fn long_scripts() {
        let mut shell = shell(&folder("long"));
        let lines = "x=$((x + 1)); [ $x ]\n".repeat(20000);
        let started = std::time::Instant::now();
        for text in [format!("x=0\n{lines}echo $x\nfi"), format!("x=0; {{\n{lines}}}\necho $x\nfi")] {
            assert_eq!(run_in(&mut shell, &text), (2, "20000\n".into(), "unexpected fi\n".into()));
        }
        assert!(started.elapsed() < std::time::Duration::from_secs(20));
    }

    #[test]
    fn arrays_with_names() {
        check("named", &[
            ("declare -A m=([a]=1 [\"b c\"]='x y'); m[a]+=2; echo ${m[a]} \"${m[b c]}\" ${#m[@]} \"${!m[@]}\" ${m[z]-none}", 0, "12 x y 2 a b c none\n"),
            ("k='b c'; unset 'm[a]'; [[ -v m[$k] && ! -v m[a] ]] && echo ${!m[*]}; m+=([d]=); declare -p m", 0, "b c\ndeclare -A m=([b\\ c]=x\\ y [d]='')\n"),
            ("declare -A n; for w in a b a; do ((n[$w]++, n[\"$w\"]++)); done; echo ${n[a]} ${n[b]}; o=(1); declare -A o", 1, "4 2\ndeclare: o has numbers already, not names\n"),
            ("m=(x)", 1, "m needs [NAME]=VALUE\n"),
            ("f() { local -A in=([k]=v); echo ${in[k]}; }; f; echo ${in-gone}", 0, "v\ngone\n"),
            ("a=([3]=c [1]=a d); echo ${!a[@]} ${a[-1]} ${a[a[1]=3]}; a[-9]=x", 1, "1 2 3 c c\na: no such index\n"),
            ("readonly r=(p q); echo ${r[1]}; r[0]=x", 1, "q\nr is readonly\n"),
            ("i=0; while ((i < 20000)); do b[i]=$i; ((i++)); done; echo ${#b[@]}", 0, "20000\n"),
        ]);
    }

    #[test]
    fn descriptors() {
        check("descriptors", &[
            ("exec 3> f 4>&1; echo in >&3; echo out >&4; exec 3>&-; cat f; echo x >&3", 1, "out\nin\n3: no such descriptor\n"),
            ("printf 'a b\\nc d\\n' > g; while read -ru 5 x y; do echo $y; done 5< g; cat <&5", 1, "b\nd\n5: no such descriptor\n"),
            ("{ echo o; echo e >&2; } 3>&1 1>&2 2>&3 3>&- | sed s/^/pipe:/", 0, "pipe:e\no\n"),
            ("exec 9>&2 2> /dev/null; echo no >&2; exec 2>&9 9>&-; echo yes >&2", 0, "yes\n"),
            ("cat /dev/fd/0 - <<< a; cat 7<<< b /dev/fd/7; echo $(< /dev/fd/7) 7<<< c", 0, "a\nb\n\n/dev/fd/7: cannot be read\n"),
            ("echo a >&300", 2, "300: descriptors end at 255\n"),
            ("exec 5> h; n=5; echo a >&$n; f() { echo b >&\"$1\"; }; f 5; exec 5>&-; cat h; ls", 0, "a\nb\nf\ng\nh\n"),
            ("n=1; echo a 2>&$n; exec 7< h; n=7; cat <&$n 7<&-; n=-; exec 7<&$n; cat <&7", 1, "a\na\nb\n7: no such descriptor\n"),
            ("n=i; { echo a; echo b >&2; } >&$n; cat i; echo c >&j; cat j; exec 4>&1 5>&4-; echo d >&5; echo e >&4", 1, "a\nb\nc\nd\n4: no such descriptor\n"),
            ("n=i; echo a 2>&$n; echo a >&\"$NO\"; echo a <&i; echo $?; n=300; echo a >&$n", 1,
                "1\n\"i\" is no descriptor\n\"\" is no descriptor\n\"i\" is no descriptor\n\"300\" is no descriptor\n"),
        ]);
    }

    #[test]
    fn files_from_commands() {
        check("substitution", &[
            ("cat <(echo a) <(echo b; exit 3); echo $?; /bin/cat --  <(echo c)", 0, "a\nb\n0\nc\n"),
            ("f=<(echo d); [ -e $f ] || echo gone; for f in <(echo e); do cat $f; done", 0, "gone\ne\n"),
        ]);
    }

    /// What fx runs to learn what a login shell has set up, and to give that to later ones.
    #[test]
    fn looking_at_the_shell_itself() {
        check("itself", &[
            ("f() { echo hi; } # text\nunset -f nothing; declare -f f; declare -F; declare -F f; compgen -A function; declare -f g", 1, "f() { echo hi; } # text\ndeclare -f f\nf\nf\n"),
            ("unalias -a; alias a='b c'; alias -p; compgen -a; \\builtin eval -- 'echo $1' $((1+1))", 0, "alias a='b c'\na\n2\n"),
            ("shopt -p nullglob globasciiranges; shopt -s nullglob; shopt -p nullglob; trap - DEBUG; set +x +v", 0, "shopt -u nullglob\nshopt -s globasciiranges\nshopt -s nullglob\n"),
            ("env -i A=1 env -0 | tr '\\0' ,; /usr/local/bin/pwd > /dev/null && echo is; ((BASH_VERSINFO[0] > 3)) && echo new", 0, "A=1,is\nnew\n"),
            ("read -t 0.05 x < <(sleep 0.3); echo $?; read -t 5 x <<< in; echo $? $x", 0, "142\n0 in\n"),
        ]);
    }

    #[test]
    fn background_jobs() {
        check("background", &[
            ("sleep 60 & /bin/sleep 60 & jobs | cut -d ' ' -f 1-4", 0, "[1] running  sleep\n[2] running  /bin/sleep\n"),
            ("kill %1 $!; wait %1 %2; echo $?; wait; echo $?; kill %1", 1, "143\n0\nkill: %1: no such job\n"),
            ("(exit 3) & wait %3; echo $?", 0, "3\n"),
        ]);
    }

    #[test]
    fn interrupting_a_line() {
        use crate::job::Job;
        use crate::streams::{Input, Output, Streams};
        use std::sync::{Arc, Mutex};
        use std::time::{Duration, Instant};
        for line in ["sleep 60; echo no", "/bin/sleep 60; echo no", "while true; do true; done", "yes > /dev/null", "/bin/sleep 60 | cat", "yes | /bin/cat > /dev/null", "sleep 60 | wc", "for i in 1 2; do (/bin/sleep 60); done"] {
            let mut shell = shell(&folder("interrupt"));
            let text = Arc::new(Mutex::new(Vec::new()));
            let job = Job::new();
            let io = Streams::new(Input::Empty, Output::Text(text.clone()), Output::Text(text.clone()), job.clone());
            let started = Instant::now();
            let status = std::thread::scope(|scope| {
                let run = scope.spawn(|| shell.run_text(line, &io));
                std::thread::sleep(Duration::from_millis(150));
                job.interrupt();
                run.join().unwrap()
            });
            assert_eq!(status, 130, "{line}");
            assert!(started.elapsed() < Duration::from_secs(2), "{line}");
            assert!(!String::from_utf8_lossy(&text.lock().unwrap()).contains("no"), "{line}");
        }
    }
}
