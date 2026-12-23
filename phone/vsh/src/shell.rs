//! A pane's shell: its state, and how a parsed line runs.

mod condition;
pub mod sum;
mod timing;
pub mod variables;

use crate::builtins;
use crate::bytes::{decode, encode, from_os, to_os};
use crate::parse::escape::quoted_if_needed;
use crate::glob::{self, characters};
use crate::history::History;
use crate::phone;
use crate::job::{Job, Trapped, new_number};
use crate::parse::{Aliases, Arm, Assignment, Body, Command, Element, Error, Function, Item, List, Missing, Next, Pipeline, Redirect, Script, Simple, TOO_DEEP, Target, Value, Word, parse_begun, unquoted};
use crate::signals;
use crate::stack;
use crate::standalone::Request;
use crate::streams::{End, Input, Output, Streams, descriptor, pipe, read_line};
use crate::tty::Tty;
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::os::unix::fs::FileTypeExt;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex, MutexGuard, Weak};
use std::thread;
use std::time::{Instant, SystemTime};
use timing::Clock;
use variables::{Elements, Key, SPACES, Variable};

/// Threads that a thread comes from: the phone has 250 of them for all panes, and `f() { f | cat; }` may not take all.
const DEEPEST: usize = 120;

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

/// The shells that a shell is a subshell of, and itself: their `$BASHPID`. A clone is one more.
pub struct Family(Vec<Arc<i32>>);

impl Default for Family {
    fn default() -> Family {
        Family(vec![Arc::new(new_number())])
    }
}

impl Clone for Family {
    fn clone(&self) -> Family {
        Family(self.0.iter().cloned().chain([Arc::new(new_number())]).collect())
    }
}

impl Family {
    /// How far this shell is from the one that started a job: 0 is itself.
    fn distance(&self, owner: &Weak<i32>) -> Option<usize> {
        self.0.iter().rev().position(|shell| Arc::as_ptr(shell) == owner.as_ptr())
    }
}

#[derive(Clone)]
pub struct Background {
    pub number: usize,
    /// The shell that started it.
    owner: Weak<i32>,
    /// The scripts that it belongs to.
    pub processes: Vec<i32>,
    pub source: String,
    pub job: Arc<Job>,
    fate: Arc<Mutex<Fate>>,
}

/// What has become of a job.
#[derive(Clone, Copy, Default)]
pub struct Fate {
    /// What it ended with. None while it runs.
    pub ended: Option<i32>,
    /// `wait` or `jobs` has said so.
    pub told: bool,
    /// By `disown`: it does not end with the pane.
    pub stays: bool,
    /// Also by `disown`: only `wait` knows it, by its number.
    pub disowned: bool,
}

impl Background {
    /// `$!`: its PID when it is just a program. Otherwise a number that only this process understands.
    pub fn process(&self) -> i32 {
        self.job.program().unwrap_or(self.job.number)
    }

    pub fn fate(&self) -> MutexGuard<'_, Fate> {
        self.fate.lock().unwrap()
    }

    /// What it ended with. None while it runs.
    pub fn ended(&self) -> Option<i32> {
        self.fate().ended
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
    /// `-E`: `trap ... ERR` is for functions and subshells too.
    pub errtrace: bool,
    /// `-T`: and so are `trap ... RETURN` and `DEBUG`.
    pub functrace: bool,
    /// `-C`: `>` leaves a file that is there alone.
    pub noclobber: bool,
    /// A pattern that matches nothing is no word.
    pub nullglob: bool,
    /// Patterns match names that begin with a dot.
    pub dotglob: bool,
    /// `**` is folders at any depth.
    pub globstar: bool,
    /// `-e` is for `$(...)` too.
    pub inherit_errexit: bool,
    /// Aliases mean something: where somebody types, and in `sh`, but not in `bash`.
    pub expand_aliases: bool,
    /// A pattern that matches nothing is an error.
    pub failglob: bool,
    /// Patterns match names whatever their case is.
    pub nocaseglob: bool,
    /// The same for `case`, `[[ ]]` and `${name/pattern/text}`.
    pub nocasematch: bool,
    /// The last part of a pipeline is no subshell.
    pub lastpipe: bool,
    /// A `&` in `${name/pattern/&}` is no more than that: `patsub_replacement` is off.
    pub plain_replacement: bool,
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
            'T' => self.functrace = on,
            'C' => self.noclobber = on,
            // How it is here anyway, or about what a phone does not have.
            'b' | 'h' | 'm' | 'p' | 'v' | 'B' | 'H' | 'P' => {}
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
            "functrace" => 'T',
            "noclobber" => 'C',
            "braceexpand" | "emacs" | "hashall" | "histexpand" | "history" | "interactive-comments" | "monitor" | "notify" | "physical"
            | "posix" | "verbose" | "vi" => 'h',
            _ => return Err(format!("no option {name}")),
        };
        self.letter(letter, on)
    }

    /// What `set -o` lists.
    pub const NAMES: [&str; 22] = [
        "allexport", "braceexpand", "emacs", "errexit", "errtrace", "functrace", "hashall", "histexpand", "history", "interactive-comments",
        "monitor", "noclobber", "noexec", "noglob", "notify", "nounset", "physical", "pipefail", "posix", "verbose", "vi", "xtrace",
    ];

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
            "functrace" => self.functrace,
            "noclobber" => self.noclobber,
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
            "expand_aliases" => &mut self.expand_aliases,
            "failglob" => &mut self.failglob,
            "nocaseglob" => &mut self.nocaseglob,
            "nocasematch" => &mut self.nocasematch,
            "lastpipe" => &mut self.lastpipe,
            _ => return None,
        })
    }

    /// `shopt -s NAME` and `-u`
    pub fn turn(&mut self, name: &str, on: bool) -> Result<(), String> {
        match self.extra(name) {
            Some(option) => *option = on,
            None if name == "patsub_replacement" => self.plain_replacement = !on,
            None if !on && Self::FIXED.contains(&name) => return Err(format!("{name} is always on here")),
            None if on && Self::MISSING.contains(&name) => return Err(format!("{name} is not supported")),
            None if !Self::known().contains(&name) => return Err(format!("no option {name}")),
            None => {}
        }
        Ok(())
    }

    /// Whether `shopt` has it on.
    pub fn is_on(&self, name: &str) -> bool {
        let usual = Self::FIXED.contains(&name) || Self::ALWAYS.contains(&name) || (name == "patsub_replacement" && !self.plain_replacement);
        self.clone().extra(name).map_or(usual, |option| *option)
    }

    /// What `shopt` lists.
    pub fn known() -> Vec<&'static str> {
        let here = [
            "dotglob", "expand_aliases", "failglob", "globstar", "inherit_errexit", "lastpipe", "nocaseglob", "nocasematch", "nullglob",
            "patsub_replacement",
        ];
        let mut all = [&here[..], &Self::FIXED, &Self::ALWAYS, &Self::IDLE, &Self::MISSING].concat();
        all.sort();
        all
    }

    /// How it is here, whatever a script would like,
    const FIXED: [&str; 5] = ["extquote", "globasciiranges", "globskipdots", "interactive_comments", "sourcepath"];
    /// the same for what only matters to those who type,
    const ALWAYS: [&str; 7] =
        ["checkwinsize", "cmdhist", "complete_fullquote", "force_fignore", "hostcomplete", "progcomp", "promptvars"];
    /// what makes no difference to a script, and
    const IDLE: [&str; 21] = [
        "array_expand_once", "assoc_expand_once", "autocd", "cdspell", "checkhash", "checkjobs", "direxpand", "dirspell", "gnu_errfmt",
        "histappend", "histreedit", "histverify", "huponexit", "lithist", "login_shell", "mailwarn", "no_empty_cmd_completion",
        "noexpand_translation", "progcomp_alias", "restricted_shell", "varredir_close",
    ];
    /// what a script would miss.
    const MISSING: [&str; 16] = [
        "bash_source_fullpath", "cdable_vars", "compat31", "compat32", "compat40", "compat41", "compat42", "compat43", "compat44", "execfail",
        "extdebug", "extglob", "localvar_inherit", "localvar_unset", "shift_verbose", "xpg_echo",
    ];

    /// `$-`
    pub fn letters(&self, interactive: bool) -> String {
        let all = [('a', self.allexport), ('e', self.errexit), ('f', self.noglob), ('h', true), ('i', interactive), ('n', self.noexec)];
        let more = [('u', self.nounset), ('x', self.xtrace), ('B', true), ('C', self.noclobber), ('E', self.errtrace), ('T', self.functrace)];
        all.into_iter().chain(more).filter(|(_, on)| *on).map(|(letter, _)| letter).collect()
    }
}

/// Whether a background job needs the shell after the command that runs now.
#[derive(Clone, Copy, PartialEq)]
enum Place {
    /// The command is in no such job, or in a `$(...)`, which is only a part of a command.
    Aside,
    Before,
    /// Nothing comes after it: once it is a program that runs, the job needs the shell no more.
    Last,
    /// It is in no such job either, and the last one of `bash -c`: a program takes the place of this process.
    End,
}

/// Variables as they were, to be put back in the opposite order.
type Hidden = Vec<(String, Option<Variable>)>;

/// A function, once its definition has run.
#[derive(Clone)]
pub struct Defined {
    pub function: Arc<Function>,
    /// The file it is from.
    source: Arc<str>,
    /// `export -f`: programs get it too.
    pub exported: bool,
}

/// What `BASH_SOURCE` and its like tell: a function that runs, a file that `source` reads, or the script itself.
#[derive(Clone)]
pub struct Frame {
    /// `source` and `main` for files.
    pub name: String,
    pub source: Arc<str>,
    /// Where it was called.
    pub line: usize,
}

/// A function that has not returned.
#[derive(Clone)]
pub struct Call {
    /// What its `local` hides.
    hidden: Hidden,
    /// After `local -`: the options it was called with.
    pub options: Option<Options>,
}

impl Call {
    pub fn locals(&self) -> impl Iterator<Item = &str> {
        self.hidden.iter().map(|(name, _)| name.as_str())
    }
}

/// The commands of `trap`, and what else is done at the end. A subshell has none of its parent's, but takes no notice
/// of the same signals (`Job::within`).
#[derive(Default)]
pub struct Traps {
    pub exit: Option<String>,
    pub error: Option<String>,
    pub returned: Option<String>,
    pub debug: Option<String>,
    /// By number. No commands: nothing takes any notice of the signal.
    pub signals: BTreeMap<i32, String>,
    /// Those whose commands run now. They do not come again meanwhile: `trap 'kill 0' TERM`
    running: Vec<i32>,
    /// Those of the shell that this one is a subshell of, as `trap -p` shows them until this one has some.
    pub outer: Vec<(String, String)>,
    /// The mode of the whole process before this shell changed it, for when this one ends.
    pub umask: Option<libc::mode_t>,
}

impl Clone for Traps {
    fn clone(&self) -> Traps {
        let signals = self.signals.iter().filter(|(_, commands)| commands.is_empty()).map(|(signal, _)| (*signal, String::new())).collect();
        Traps { signals, outer: self.list(), ..Traps::default() }
    }
}

impl Traps {
    /// (the name of the signal, its commands)
    pub fn list(&self) -> Vec<(String, String)> {
        if !self.outer.is_empty() {
            return self.outer.clone();
        }
        let some = |name: &str, commands: &Option<String>| commands.as_ref().map(|commands| (name.to_string(), commands.clone()));
        let signals = self.signals.iter().map(|(signal, commands)| (format!("SIG{}", builtins::signal_name(*signal)), commands.clone()));
        some("EXIT", &self.exit).into_iter().chain(signals).chain(some("DEBUG", &self.debug)).chain(some("ERR", &self.error)).chain(some("RETURN", &self.returned)).collect()
    }

    /// Those that a function or a subshell begins with, which these are without a `set -E` or `-T`.
    fn inherited(&self, options: &Options) -> Traps {
        let (error, both) = (self.error.clone().filter(|_| options.errtrace), |commands: &Option<String>| commands.clone().filter(|_| options.functrace));
        Traps { error, returned: both(&self.returned), debug: both(&self.debug), ..Traps::default() }
    }

    /// Whether they need the shell after its last command.
    fn need_the_shell(&self) -> bool {
        self.exit.is_some() || self.error.is_some() || self.returned.is_some() || self.signals.values().any(|commands| !commands.is_empty())
    }

    fn trapped(&self) -> Trapped {
        let mut trapped = Trapped::default();
        for (signal, commands) in &self.signals {
            let set = match commands.as_str() {
                "" => &mut trapped.ignored,
                _ if self.running.contains(signal) => &mut trapped.held,
                _ => &mut trapped.handled,
            };
            Trapped::add(set, *signal);
        }
        trapped
    }
}

/// A clone is a subshell: changes to it stay in it.
#[derive(Clone)]
pub struct Shell {
    pub cwd: String,
    pub variables: BTreeMap<String, Variable>,
    pub functions: BTreeMap<String, Defined>,
    pub aliases: Aliases,
    pub options: Options,
    /// Somebody types the commands.
    pub interactive: bool,
    /// They were given with `-c`.
    pub given: bool,
    pub traps: Traps,
    /// `$0`, `$1` ...
    pub arguments: Vec<String>,
    pub status: i32,
    /// Of each part of the last pipeline.
    pub statuses: Vec<i32>,
    /// Of the last `$(...)`: what `NAME=$(command)` ends with.
    pub substituted: i32,
    /// `$_`: of the last command.
    pub last_word: String,
    /// `$BASH_COMMAND`: the one that runs, in a trap the one before that.
    pub command: Arc<str>,
    pub leave: Option<Leave>,
    /// Functions that run, the innermost last.
    pub calls: Vec<Call>,
    /// The same with the files around them, likewise.
    pub frames: Vec<Frame>,
    /// Loops around the command, in this function.
    pub loops: usize,
    /// Somebody looks at the status, as `if` does: a failure does not end the shell.
    guarded: bool,
    /// A redirect of a loop, `if` or `{ }` failed, so that nothing in it has run.
    unopened: bool,
    place: Place,
    /// The threads that this one comes from.
    depth: usize,
    /// Of the command that runs, in its script.
    pub line: usize,
    /// The commands of a trap run: the line stays that where it was, and `exit` ends with the status from before.
    trapped: Option<i32>,
    /// `exit` was called: the shell ends where it stands, not only once the function has returned.
    pub exits: bool,
    /// The signal whose trap ended the shell.
    pub ended_for: Option<i32>,
    /// Of `pushd`: the folders to go back to, the last one first.
    pub folders: Vec<String>,
    /// Names that `export` was given before they had a value.
    pub promised: BTreeSet<String>,
    /// When `$SECONDS` was 0.
    pub started: Instant,
    /// When this shell started: `printf '%(%T)T' -2`
    pub born: SystemTime,
    /// `exec -a`: what the program that starts next is told that it is called.
    pub called: Option<String>,
    /// Texts and `$(...)` that run within one another: `eval`, a file, a trap. `set -x` shows how many.
    pub nested: usize,
    /// What `<(...)` wrote for the commands that run now.
    pub files: Vec<PathBuf>,
    family: Family,
    /// `$$` last, before it `$PPID`: a script has a number of its own (job.rs).
    pub processes: Vec<i32>,
    /// Of the whole pane: when it closes, all of them end.
    pub background: Arc<Mutex<Vec<Background>>>,
    /// The last `&`.
    pub last_job: Option<Background>,
    pub tty: Arc<Tty>,
    pub history: Arc<History>,
}

impl Shell {
    pub fn new(tty: Arc<Tty>, history: Arc<History>, home: &str, environment: impl IntoIterator<Item = (String, String)>) -> Shell {
        let mut shell = Shell {
            cwd: if Path::new(&to_os(home)).is_dir() { home.into() } else { "/".into() },
            variables: BTreeMap::new(),
            functions: BTreeMap::new(),
            aliases: Aliases::new(),
            options: Options::default(),
            interactive: false,
            given: false,
            traps: Traps::default(),
            arguments: vec!["vsh".into()],
            status: 0,
            statuses: Vec::new(),
            substituted: 0,
            last_word: String::new(),
            command: "".into(),
            leave: None,
            calls: Vec::new(),
            frames: Vec::new(),
            loops: 0,
            guarded: false,
            unopened: false,
            place: Place::Aside,
            depth: 0,
            line: 1,
            trapped: None,
            exits: false,
            ended_for: None,
            folders: Vec::new(),
            promised: BTreeSet::new(),
            started: Instant::now(),
            born: SystemTime::now(),
            called: None,
            nested: 0,
            files: Vec::new(),
            family: Family::default(),
            processes: vec![std::process::id() as i32],
            background: Arc::default(),
            last_job: None,
            tty,
            history,
        };
        // `_` says how whoever started this was called.
        for (name, value) in environment.into_iter().filter(|(name, _)| name != "_") {
            match name.strip_prefix("BASH_FUNC_").and_then(|name| name.strip_suffix("%%")) {
                Some(name) => {
                    let defined = |function| (name.into(), Defined { function, source: "environment".into(), exported: true });
                    shell.functions.extend(Function::imported(name, &value).map(defined));
                }
                None => shell.export(&name, value),
            }
        }
        let [_, host, ..] = phone::system();
        for (name, value) in [("HOSTNAME", host.as_str()), ("HOSTTYPE", "aarch64"), ("MACHTYPE", "aarch64-unknown-linux-gnu"), ("PS4", "+ "), ("OPTERR", "1")] {
            shell.variables.entry(name.into()).or_insert_with(|| Variable { value: value.into(), ..Variable::default() });
        }
        // Not what a parent has these as.
        shell.set("OPTIND", "1".into());
        shell.export("HOME", home.into());
        shell.export("TERM", shell.tty.term.clone());
        shell.export("PWD", shell.cwd.clone());
        shell.variables.insert("IFS".into(), Variable { value: SPACES.into(), ..Variable::default() });
        shell
    }

    /// `$SHLVL`: for a shell that another one started, one more.
    pub fn count_level(&mut self) {
        let level: i64 = self.get("SHLVL").and_then(|text| text.trim().parse().ok()).unwrap_or(0);
        self.export("SHLVL", if (0..999).contains(&level) { level + 1 } else { (level >= 0) as i64 }.to_string());
    }

    fn exported_variables(&self) -> impl Iterator<Item = (String, String)> {
        self.variables.iter().filter(|(_, variable)| variable.exported).map(|(name, variable)| (name.clone(), variable.value.clone()))
    }

    /// What programs are given.
    pub fn environment(&self) -> impl Iterator<Item = (String, String)> {
        let functions = self.functions.iter().filter(|(_, defined)| defined.exported);
        self.exported_variables().chain(functions.map(|(name, defined)| (format!("BASH_FUNC_{name}%%"), defined.function.exported())))
    }

    /// The shell that a program or a script starts in: of this one, only what is exported.
    pub fn fresh(&self) -> Shell {
        let mut shell = Shell::new(self.tty.clone(), self.history.clone(), self.get("HOME").unwrap_or("/"), self.exported_variables());
        // Not as text, which would be parsed again for each program.
        let functions = self.functions.iter().filter(|(_, defined)| defined.exported);
        shell.functions.extend(functions.map(|(name, defined)| (name.clone(), Defined { source: "environment".into(), ..defined.clone() })));
        // Programs are looked for where this shell would, exported or not.
        if let Some(path) = self.variables.get("PATH") {
            shell.variables.insert("PATH".into(), path.clone());
        }
        if !self.variables.get("HOME").is_some_and(|home| home.exported) {
            shell.variables.remove("HOME");
        }
        (shell.cwd, shell.depth, shell.background, shell.traps) = (self.cwd.clone(), self.depth, self.background.clone(), Traps { outer: Vec::new(), ..self.traps.clone() });
        (shell.place, shell.processes) = (self.place_of_a_subshell(), self.processes.clone());
        shell.export("PWD", shell.cwd.clone());
        shell
    }

    /// `$$`: the script that this shell belongs to.
    pub fn process(&self) -> i32 {
        *self.processes.last().unwrap()
    }

    /// Runs a script in this fresh shell. `kill` takes it for a process.
    pub fn run_apart(mut self, request: Request, io: &Streams) -> i32 {
        let mut io = Streams { job: io.job.within(new_number()), ..io.clone() };
        let _known = io.job.known(&self.tty);
        self.processes.push(io.job.number);
        request.run(&mut self, &mut io)
    }

    pub fn subshell(&self) -> Shell {
        let Traps { error, returned, debug, .. } = self.traps.inherited(&self.options);
        Shell { place: self.place_of_a_subshell(), traps: Traps { error, returned, debug, ..self.traps.clone() }, ..self.clone() }
    }

    /// The streams for this subshell, with a job of its own in that of the shell it comes from.
    pub fn inside(&self, io: Streams) -> Streams {
        Streams { job: io.job.within(self.own_number()), ..io }
    }

    /// A subshell for another thread.
    fn apart(&self) -> Shell {
        Shell { depth: self.depth + 1, ..self.subshell() }
    }

    /// A subshell for a part of a command.
    pub fn aside(&self) -> Shell {
        Shell { place: Place::Aside, nested: self.nested + 1, ..self.subshell() }
    }

    /// Whether a background job has nothing to do any more after the command that runs now.
    pub fn is_last(&self) -> bool {
        self.place == Place::Last && !self.traps.need_the_shell() && self.files.is_empty()
    }

    fn place_of_a_subshell(&self) -> Place {
        match self.place {
            Place::Last if !self.is_last() => Place::Before,
            Place::End => Place::Aside,
            place => place,
        }
    }

    /// Runs something with or without more to come after it.
    pub fn before<T>(&mut self, more: bool, run: impl FnOnce(&mut Shell) -> T) -> T {
        let place = self.place;
        if more {
            self.is_followed();
        }
        let result = run(self);
        self.place = place;
        result
    }

    /// Until `place` is put back.
    fn is_followed(&mut self) {
        self.place = match self.place {
            Place::Last => Place::Before,
            Place::End => Place::Aside,
            place => place,
        };
    }

    fn is_in_a_job(&self) -> bool {
        matches!(self.place, Place::Before | Place::Last)
    }

    /// The one that reads what is typed. What ends another shell ends only a line of it.
    pub fn is_typed_into(&self) -> bool {
        self.interactive && !self.is_subshell()
    }

    pub fn is_subshell(&self) -> bool {
        self.family.0.len() > 1
    }

    /// `$BASH_SUBSHELL`: how many `( )` and the like are around this one.
    fn subshells(&self) -> usize {
        self.family.0.len() - 1
    }

    /// `$BASHPID`: `$$`, but in a subshell a number that nothing else has.
    fn own_number(&self) -> i32 {
        self.family.0.last().filter(|_| self.is_subshell()).map_or(self.process(), |number| **number)
    }

    /// Absolute: the process has one working directory for every pane, so nothing relies on it. An empty name is
    /// that of no file: `rm -r "$UNSET"` must not mean the current folder. The phone would take an empty path for the
    /// folder the process is in, so it gets one that no system has and none can make.
    pub fn path(&self, name: &str) -> PathBuf {
        if name.is_empty() {
            return PathBuf::from("/proc/none/none");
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

    /// `exit` in a trap ends with this.
    pub fn status_before_traps(&self) -> i32 {
        self.trapped.unwrap_or(self.status)
    }

    /// Runs the commands of a trap, after which `$?` is what it was, and `exit` or `return` goes on.
    pub fn run_trap(&mut self, commands: &str, status: i32, io: &mut Streams) {
        let (before, leave, statuses) = (self.trapped.replace(status), self.leave.take(), self.statuses.clone());
        self.status = status;
        self.before(true, |shell| shell.include(commands, io));
        (self.trapped, self.status, self.statuses) = (before, status, statuses);
        self.leave = self.leave.or(leave);
    }

    /// The traps for signals have changed.
    pub fn changed_traps(&self, job: &Job) {
        job.trap(self.traps.trapped());
    }

    /// Nothing comes after what runs now, so that a program may take the place of this process.
    pub fn is_the_end(&mut self) {
        if self.is_the_process() {
            self.place = Place::End;
        }
    }

    /// Whether the program that comes now takes the place of this process.
    pub fn ends_here(&self, io: &Streams) -> bool {
        self.place == Place::End && !self.traps.need_the_shell() && self.is_free(io)
    }

    /// Whether the process that this is belongs to this shell alone.
    pub fn is_the_process(&self) -> bool {
        self.processes.len() == 1 && !self.is_subshell()
    }

    /// Whether a signal ends the shell. The commands for those that there is a trap for run here, and what follows goes on.
    fn is_ended(&mut self, io: &mut Streams) -> bool {
        signals::settle();
        io.job.is_cancelled() && self.sees_to_signals(io)
    }

    #[inline(never)]
    fn sees_to_signals(&mut self, io: &mut Streams) -> bool {
        while io.job.is_cancelled() {
            if io.job.ended_by().is_some() {
                return true;
            }
            let leave = self.leave;
            for signal in io.job.take_trapped() {
                if self.leave != leave {
                    break;
                }
                let commands = self.traps.signals.get(&signal).cloned().unwrap_or_default();
                self.traps.running.push(signal);
                self.changed_traps(&io.job);
                self.run_trap(&commands, self.status, io);
                self.traps.running.retain(|running| *running != signal);
                self.changed_traps(&io.job);
                if matches!(self.leave, Some(Leave::Exit(_))) {
                    self.ended_for = Some(signal);
                }
            }
        }
        false
    }

    /// Whether nothing that follows runs.
    pub fn stops(&mut self, io: &mut Streams) -> bool {
        self.is_ended(io) || self.leave.is_some()
    }

    /// Those that mean something now.
    pub fn known_aliases(&self) -> &Aliases {
        static NONE: Aliases = Aliases::new();
        if self.options.expand_aliases { &self.aliases } else { &NONE }
    }

    pub fn complain(&self, io: &Streams, text: &str) {
        let _ = io.err.write(&encode(&format!("{text}\n")), None);
    }

    /// `set -x`: what runs now, after `$PS4`, whose first character stands there once for each text around it.
    pub fn trace(&mut self, text: &str, io: &Streams) {
        let mut start = self.get("PS4").unwrap_or_default().to_string();
        if start.contains(['$', '`']) && let Ok((word, _)) = unquoted(&start) {
            // On a copy, that is not traced itself and changes nothing here.
            let mut shell = self.aside();
            shell.options.xtrace = false;
            start = shell.text(&word, io).unwrap_or(start);
        }
        let first = start.chars().next().map_or(String::new(), |c| c.to_string());
        let line = format!("{}{start}{text}\n", first.repeat(self.nested.saturating_sub(1)));
        let other = self.get("BASH_XTRACEFD").and_then(|fd| io.get(fd.parse().ok()?).ok());
        let to = if let Some(End::Output(output)) = &other { output } else { &io.err };
        let _ = to.write(&encode(&line), None);
    }

    /// Runs a script's text, or a line that is known to be whole, and ends the shell.
    pub fn run_text(&mut self, text: &str, io: &mut Streams) -> i32 {
        self.include(text, io);
        self.finish(io)
    }

    /// Runs a script's text as part of this shell, each line before the next one is read.
    pub fn include(&mut self, text: &str, io: &mut Streams) -> i32 {
        let line = self.line;
        self.nested += 1;
        let text: Vec<char> = text.chars().collect();
        let mut script = Script::new(&text);
        let mut status = 0;
        while !self.stops(io) {
            let next = script.next(self.known_aliases());
            if let Some(mark) = script.unended() {
                self.complain(io, &format!("the text up to {mark} ends without it"));
            }
            match next {
                Ok(None) => break,
                Ok(_) if self.options.noexec => {}
                Ok(Some(list)) => status = self.before(!script.is_over(), |shell| shell.run_lines(&list, io)),
                Err(error) => {
                    self.complain(io, &describe(&error));
                    status = 2;
                    break;
                }
            }
        }
        self.nested -= 1;
        (self.line, self.status) = (line, io.job.ended_status().unwrap_or(status));
        self.status
    }

    /// Runs the commands that the input holds, each line as soon as it is whole: what follows is for whoever reads next,
    /// and that may be one of the commands.
    pub fn run_input(&mut self, io: &mut Streams) -> i32 {
        self.nested = 1;
        let (mut read, mut text, mut line, mut next) = (Vec::new(), String::new(), 1, 1);
        // Else a long function would be parsed again for each of its lines.
        let mut missing = Missing::Anything;
        while !self.stops(io) {
            match read_line(&io.input, &io.job, &mut read) {
                Ok(()) => {}
                // A trap runs, and the rest of the line is still to come.
                Err(_) if io.job.is_cancelled() => continue,
                Err(error) => {
                    self.complain(io, &why(&error));
                    self.status = 1;
                    break;
                }
            }
            if read.is_empty() && text.is_empty() {
                break;
            }
            let read = decode(&std::mem::take(&mut read));
            let may_be_complete = read.is_empty() || text.ends_with("\\\n") || missing.is_in(read.trim_end_matches('\n'));
            text += &read;
            next += 1;
            if !may_be_complete {
                continue;
            }
            // The end of the line stays after a last `\`, which would be a character without it.
            let whole = text.strip_suffix('\n').filter(|text| !read.is_empty() || !text.ends_with('\\')).unwrap_or(&text);
            match parse_begun(line, whole, read.is_empty(), self.known_aliases()) {
                Ok(list) if !self.options.noexec => drop(self.before(true, |shell| shell.run_lines(&list, io))),
                Ok(_) => {}
                Err((Error::Incomplete, waits_for)) if !read.is_empty() => {
                    missing = waits_for;
                    continue;
                }
                Err((error, _)) => {
                    self.complain(io, &describe(&error));
                    self.status = 2;
                    break;
                }
            }
            text.clear();
            missing = Missing::Anything;
            line = next;
        }
        self.status
    }

    /// An error in a word or a sum ends its line; the next one runs.
    pub fn run_lines(&mut self, list: &List, io: &mut Streams) -> i32 {
        let mut lines = list.0.split_inclusive(|item| item.ends_line).peekable();
        while let Some(line) = lines.next() {
            self.before(lines.peek().is_some(), |shell| shell.run(line, io));
            if self.leave == Some(Leave::Line) {
                self.leave = None;
            }
        }
        self.is_ended(io);
        self.status
    }

    /// The shell ends: `trap '...' EXIT` runs, and may say what the status is. Before that those for signals that came
    /// while its last command ran.
    pub fn finish(&mut self, io: &Streams) -> i32 {
        self.is_ended(&mut io.clone());
        self.run_exit_trap(io);
        self.status = if let Some(Leave::Exit(status)) = self.leave.take() { status } else { io.job.ended_status().unwrap_or(self.status) };
        if let Some(mode) = self.traps.umask.take() {
            unsafe { libc::umask(mode) };
        }
        io.job.leave();
        self.status
    }

    #[inline(never)]
    fn run_exit_trap(&mut self, io: &Streams) {
        let Some(commands) = self.traps.exit.take() else { return };
        // Not after `kill -9 $$`, but when the pane closed.
        if io.job.has(libc::SIGKILL) && !io.job.root().has(libc::SIGKILL) {
            return;
        }
        let status = if let Some(Leave::Exit(status)) = self.leave.take() { status } else { io.job.ended_status().unwrap_or(self.status) };
        // What ended the shell would end what this runs too.
        let ended = io.job.begin_again();
        self.run_trap(&commands, status, &mut io.clone());
        if !matches!(self.leave, Some(Leave::Exit(_))) {
            self.leave = Some(Leave::Exit(io.job.ended_status().unwrap_or(status)));
        }
        io.job.end_again(ended);
    }

    /// `&mut`: `exec > file` changes where the commands after it write.
    pub fn run(&mut self, items: &[Item], io: &mut Streams) -> i32 {
        for (i, item) in items.iter().enumerate() {
            if self.stops(io) {
                break;
            }
            if self.trapped.is_none() {
                self.line = item.line;
            }
            let more = i + 1 < items.len();
            self.status = if item.background { self.start_background(item, io) } else { self.before(more, |shell| shell.chain(item, io)) };
        }
        self.status = io.job.ended_status().unwrap_or(self.status);
        self.status
    }

    /// Runs something whose failure is an answer, not an error.
    fn guard<T>(&mut self, guarded: bool, run: impl FnOnce(&mut Shell) -> T) -> T {
        let before = self.guarded;
        self.guarded |= guarded;
        let result = self.before(guarded, run);
        self.guarded = before;
        result
    }

    fn chain(&mut self, item: &Item, io: &mut Streams) -> i32 {
        let last = item.rest.len();
        let mut status = self.guard(last > 0, |shell| shell.pipeline(&item.first, io));
        for (i, (and, pipeline)) in item.rest.iter().enumerate() {
            if self.stops(io) {
                break;
            }
            if (status == 0) == *and {
                status = self.guard(i + 1 < last, |shell| shell.pipeline(pipeline, io));
            }
        }
        status
    }

    /// The streams for something that runs apart. Those it is run with are let go when nothing comes after it, so that
    /// `$(program > file &)` waits for nobody.
    fn last_streams(&self, io: &mut Streams) -> Streams {
        let nowhere = || Streams::new(Input::Empty, Output::Text(Arc::default()), Output::Text(Arc::default()), io.job.clone());
        if self.is_last() { std::mem::replace(io, nowhere()) } else { io.clone() }
    }

    /// `$!` is not the PID of a program that this job runs.
    pub fn is_more_than_a_program(&self, io: &Streams) {
        if self.is_in_a_job() {
            io.job.is_program(None);
        }
    }

    /// Nor does it become one soon: a `$(...)` runs first, and that may take any time.
    pub fn substitutes(&self, io: &Streams) {
        if self.is_in_a_job() {
            io.job.substitutes();
        }
    }

    fn too_deep(&mut self, io: &Streams) -> i32 {
        let what = self.fatal(TOO_DEEP.into());
        self.complain(io, &what);
        self.leave.get_or_insert(Leave::Line);
        1
    }

    /// The jobs that `%N` and `jobs` mean, the newest first: those of this shell, then those of the ones it is a subshell of.
    pub fn jobs(&self) -> Vec<Background> {
        let all = self.background.lock().unwrap();
        let mut known: Vec<_> = all.iter().rev().filter_map(|job| Some((self.family.distance(&job.owner)?, job.clone()))).collect();
        known.sort_by_key(|(distance, _)| *distance);
        known.into_iter().map(|(_, job)| job).collect()
    }

    /// The jobs that `wait` waits for: a subshell has none of its parent's, and may be one of them itself.
    pub fn own_jobs(&self) -> Vec<Background> {
        self.last_job.clone().into_iter().chain(self.jobs()).filter(|job| self.family.distance(&job.owner) == Some(0)).collect()
    }

    /// Its own jobs that ended, each only once.
    pub fn take_ended(&self) -> Vec<Background> {
        let mut ended: Vec<_> = self.background.lock().unwrap().extract_if(.., |job| job.ended().is_some() && self.family.distance(&job.owner) == Some(0)).collect();
        ended.retain(|job| !job.fate().disowned);
        ended
    }

    #[inline(never)]
    fn start_background(&mut self, item: &Item, io: &Streams) -> i32 {
        if self.depth == DEEPEST {
            return self.too_deep(io);
        }
        let fate = Arc::new(Mutex::new(Fate::default()));
        let number = self.jobs().iter().filter(|job| !job.fate().told).map(|job| job.number).max().unwrap_or(0) + 1;
        let (mut shell, mut item_) = (Shell { place: Place::Last, ..self.apart() }, Item { background: false, ..item.clone() });
        if let (Pipeline { negate: false, timed: None, stages }, []) = (&mut item_.first, item_.rest.as_slice())
            && let [one] = stages.as_mut_slice()
        {
            *one = alone(one).unwrap_or(one.clone());
        }
        let job = Job::numbered(shell.own_number());
        job.trap(self.traps.trapped().inherited());
        let mut streams = Streams { input: Input::Empty, job: job.clone(), ..io.clone() };
        let done = fate.clone();
        let (known, busy) = (job.known(&self.tty), job.busy(1));
        let started = stack::spawn(move || {
            shell.run(&[item_], &mut streams);
            let status = shell.finish(&streams);
            done.lock().unwrap().ended = Some(status);
            streams.job.is_program(None);
            drop((known, busy));
            shell.tty.wake();
        });
        if started.is_err() {
            self.complain(io, "no room for another job");
            return 1;
        }
        let background = Background { number, owner: Arc::downgrade(self.family.0.last().unwrap()), processes: self.processes.clone(), source: item.source.clone(), job, fate };
        self.last_job = Some(background.clone());
        let mut jobs = self.background.lock().unwrap();
        // Nobody can ask any more for one that ended when its shell has.
        jobs.retain(|job| job.ended().is_none() || job.owner.strong_count() > 0);
        jobs.push(background);
        0
    }

    fn pipeline(&mut self, pipeline: &Pipeline, io: &mut Streams) -> i32 {
        let started = pipeline.timed.map(|_| Clock::now());
        let status = self.before(pipeline.timed.is_some(), |shell| shell.guard(pipeline.negate, |shell| match pipeline.stages.as_slice() {
            [one] => shell.command(one, io),
            stages => shell.stages(stages, io),
        }));
        if pipeline.stages.len() == 1 {
            self.statuses = vec![status];
        }
        self.status = if pipeline.negate { (status == 0) as i32 } else { status };
        if let (Some(started), Some(posix)) = (started, pipeline.timed) {
            self.tell_time(&started, posix, io);
        }
        let unopened = std::mem::take(&mut self.unopened);
        if pipeline.negate {
            return self.status;
        }
        // What failed inside these was looked at there already.
        let looked_at = |body: &Body| !unopened && !matches!(body, Body::Simple(_) | Body::Subshell(_) | Body::Condition(_) | Body::Sum(_));
        let is_ending = io.job.ended_by().is_some() || io.job.has_cut_off(status);
        if status == 0 || self.guarded || self.leave.is_some() || is_ending || matches!(pipeline.stages.as_slice(), [one] if looked_at(&one.body)) {
            return status;
        }
        if let Some(commands) = self.traps.error.clone() {
            self.guard(true, |shell| shell.run_trap(&commands, status, io));
        }
        if self.options.errexit && self.leave.is_none() {
            self.leave = Some(Leave::Exit(status));
        }
        status
    }

    /// Every stage is a subshell on a thread of its own, but for the last one after `shopt -s lastpipe`.
    #[inline(never)]
    fn stages(&mut self, stages: &[Command], outer: &mut Streams) -> i32 {
        if self.depth == DEEPEST {
            return self.too_deep(outer);
        }
        self.is_more_than_a_program(outer);
        // The stages have none of their own.
        for stage in if self.options.functrace { &[] } else { stages } {
            self.tell_command(stage);
            self.run_debug_trap(stage, outer);
        }
        let io = self.last_streams(outer);
        let (last, others) = stages.split_last().unwrap();
        self.tell_command(last);
        // The last program is the one that asks for keys, as in `git log | less`: /dev/tty is for that.
        let last_program = stages.iter().rposition(|stage| self.runs_programs(stage, &mut Vec::new())).unwrap_or(0);
        let run = |mut shell: Shell, stage: &Command, streams: Streams| {
            let mut streams = shell.inside(streams);
            if stages[..last_program].iter().any(|before| std::ptr::eq(before, stage)) {
                streams.job.leave_terminal();
            }
            shell.status = shell.command(alone(stage).as_ref().unwrap_or(stage), &mut streams);
            shell.finish(&streams)
        };
        let statuses = thread::scope(|scope| {
            let mut input = io.input.clone();
            let mut running = Vec::new();
            for stage in others {
                let Ok((reader, writer)) = pipe() else {
                    self.complain(&io, "no room for another pipe");
                    return vec![1];
                };
                let input = std::mem::replace(&mut input, Input::File(Arc::new(reader)));
                let streams = Streams { input, out: Output::File(Arc::new(writer)), ..io.clone() };
                let (shell, busy) = (self.apart(), io.job.busy(1));
                let run = move || {
                    let _busy = busy;
                    run(shell, stage, streams)
                };
                match stack::spawn_scoped(scope, run) {
                    Ok(thread) => running.push(thread),
                    Err(_) => {
                        self.complain(&io, "no room for another command");
                        return vec![1];
                    }
                }
            }
            // Its input goes with it, before the others are waited for: a stage that still writes must see that nobody reads.
            let mut streams = Streams { input, ..io };
            let status = if self.options.lastpipe && !self.is_typed_into() {
                let status = self.before(true, |shell| shell.command(last, &mut streams));
                outer.follow(streams, &[0]);
                status
            } else {
                run(self.subshell(), last, streams)
            };
            running.into_iter().map(|thread| thread.join().unwrap_or(1)).chain([status]).collect()
        });
        self.statuses = statuses;
        let mut failures = self.statuses.iter().rev().copied().filter(|&status| status != 0);
        if self.options.pipefail { failures.next().unwrap_or(0) } else { *self.statuses.last().unwrap() }
    }

    /// Whether it may run a program, as far as that can be seen before. `seen`: functions that are looked through already.
    fn runs_programs(&self, command: &Command, seen: &mut Vec<String>) -> bool {
        let mut any = |lists: &[&List]| {
            let items = lists.iter().flat_map(|list| &list.0);
            let mut pipelines = items.flat_map(|item| [&item.first].into_iter().chain(item.rest.iter().map(|(_, next)| next)));
            pipelines.any(|pipeline| pipeline.stages.iter().any(|stage| self.runs_programs(stage, seen)))
        };
        match &command.body {
            Body::Simple(simple) => self.names_a_program(simple.words.iter().map(Word::plain), seen),
            Body::If { arms, otherwise } => arms.iter().any(|(test, body)| any(&[test, body])) || otherwise.as_ref().is_some_and(|body| any(&[body])),
            Body::Loop { test, body, .. } => any(&[test, body]),
            Body::For { body, .. } | Body::Count { body, .. } | Body::Group(body) | Body::Subshell(body) => any(&[body]),
            Body::Case { arms, .. } => arms.iter().any(|arm| any(&[&arm.body])),
            Body::Condition(_) | Body::Sum(_) | Body::Function { .. } => false,
        }
    }

    /// The same for the words of a command. None: what that word will be is not known yet.
    fn names_a_program<'a>(&self, mut words: impl Iterator<Item = Option<&'a str>>, seen: &mut Vec<String>) -> bool {
        let Some(word) = words.next() else { return false };
        let Some(name) = word.map(stands_in) else { return true };
        if let Some(function) = self.functions.get(name) {
            let is_new = !seen.iter().any(|seen| seen == name);
            seen.push(name.into());
            return is_new && self.runs_programs(&function.function.body, seen);
        }
        match name {
            "command" | "builtin" | "env" | "exec" => {
                let mut rest = words.skip_while(|word| word.is_some_and(|word| word.starts_with('-') || word.contains('='))).peekable();
                // What `exec` opens is for all that comes later.
                if rest.peek().is_none() { name == "exec" } else { self.names_a_program(&mut rest as &mut dyn Iterator<Item = _>, seen) }
            }
            "eval" | "source" | "." | "sh" => true,
            "find" => words.any(|word| word.is_none_or(|word| word.starts_with("-exec"))),
            // Not `xargs`: when its program begins the ones before it have ended.
            _ => builtins::find(name).is_none(),
        }
    }

    fn tell_command(&mut self, command: &Command) {
        if self.trapped.is_none() && !command.source.is_empty() {
            self.command = command.source.clone();
        }
    }

    fn command(&mut self, command: &Command, io: &mut Streams) -> i32 {
        if !stack::has_room() {
            return self.too_deep(io);
        }
        self.tell_command(command);
        self.run_debug_trap(command, io);
        let (files, place) = (self.files.len(), self.place);
        // As in bash, only a command by itself is the end: a list may still set a trap, whose commands come after it.
        if place == Place::End && !matches!(command.body, Body::Simple(_)) {
            self.is_followed();
        }
        let result = match &command.body {
            Body::Simple(simple) => self.simple(simple, &command.redirects, io),
            body if command.redirects.is_empty() => self.compound(body, io),
            body => match self.redirect(&command.redirects, io, self.runs_programs(command, &mut Vec::new())) {
                Ok((streams, _)) if self.is_last() => {
                    *io = streams;
                    self.compound(body, io)
                }
                Ok((mut streams, changed)) => {
                    let result = self.compound(body, &mut streams);
                    io.follow(streams, &changed);
                    result
                }
                Err(error) => {
                    self.complain(io, &error);
                    self.unopened = true;
                    Ok(1)
                }
            },
        };
        self.place = place;
        for file in self.files.drain(files..) {
            let _ = std::fs::remove_file(file);
        }
        result.unwrap_or_else(|error| {
            self.complain(io, &error);
            self.leave.get_or_insert(Leave::Line);
            1
        })
    }

    #[inline(never)]
    fn run_in_a_subshell(&mut self, list: &List, io: &mut Streams) -> i32 {
        let (mut shell, io) = (self.subshell(), self.last_streams(io));
        let mut io = shell.inside(io);
        shell.run(&list.0, &mut io);
        shell.finish(&io)
    }

    /// Err: an error in a word or a sum.
    fn compound(&mut self, body: &Body, io: &mut Streams) -> Result<i32, String> {
        Ok(match body {
            Body::Simple(_) => unreachable!(),
            Body::Group(list) => self.run(&list.0, io),
            Body::Subshell(list) => self.run_in_a_subshell(list, io),
            Body::If { arms, otherwise } => {
                for (test, body) in arms {
                    let passed = self.guard(true, |shell| shell.run(&test.0, io)) == 0;
                    if self.stops(io) {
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
            // A reference goes from one variable to the next.
            Body::For { name, words, body, head } => {
                let mut values = self.words(words, io)?.into_iter();
                self.repeat(body, io, |shell, io| {
                    let Some(value) = values.next() else { return Ok(false) };
                    if shell.options.xtrace {
                        shell.trace(head, io);
                    }
                    shell.assign(name, None, value).map(|()| true)
                })?
            }
            Body::Count { start, test, step, body } => {
                let mut first = true;
                let mut more = |shell: &mut Shell, io: &mut Streams| {
                    if !std::mem::take(&mut first) {
                        shell.command_sum(step, io)?;
                    }
                    Ok(shell.command_sum(test, io)? != 0)
                };
                let status = self.command_sum(start, io).and_then(|_| self.repeat(body, io, &mut more));
                self.or_complain(status, io)
            }
            Body::Case { word, arms, head } => {
                if self.options.xtrace {
                    self.trace(head, io);
                }
                self.case(word, arms, io)?
            }
            Body::Condition(condition) => self.condition(condition, io)?,
            Body::Sum(expression) => {
                let status = self.command_sum(expression, io).map(|value| (value == 0) as i32);
                self.or_complain(status, io)
            }
            Body::Function { name, function } => {
                self.define(name, function.clone());
                0
            }
        })
    }

    /// The sum of a `(( ))`.
    fn command_sum(&mut self, expression: &Word, io: &Streams) -> Result<i64, String> {
        let text = self.text(expression, io)?;
        if self.options.xtrace && !text.is_empty() {
            self.trace(&format!("(( {} ))", text.trim()), io);
        }
        sum::evaluate(&text, self)
    }

    /// A mistake in a sum is a failure, and what follows goes on.
    fn or_complain(&self, status: Result<i32, String>, io: &Streams) -> i32 {
        status.unwrap_or_else(|error| {
            self.complain(io, &error);
            1
        })
    }

    fn repeat(&mut self, body: &List, io: &mut Streams, more: impl FnMut(&mut Shell, &mut Streams) -> Result<bool, String>) -> Result<i32, String> {
        self.is_more_than_a_program(io);
        self.before(true, |shell| shell.rounds(body, io, more))
    }

    fn rounds(&mut self, body: &List, io: &mut Streams, mut more: impl FnMut(&mut Shell, &mut Streams) -> Result<bool, String>) -> Result<i32, String> {
        let mut status = 0;
        self.loops += 1;
        let mut go_on = more(self, io);
        while let Ok(true) = go_on {
            if self.leave.is_none() {
                status = self.run(&body.0, io);
            }
            let ended = self.is_ended(io);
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
            if ended || self.leave.is_some() {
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
                run = run || glob::matches_as(&self.pattern(pattern, io)?, &text, self.options.nocasematch);
            }
            if run {
                status = self.before(arm.next != Next::Leave, |shell| shell.run(&arm.body.0, io));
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
        let mut words = self.words(&simple.words, io)?;
        if words.is_empty() {
            for assignment in &simple.assignments {
                self.give(assignment, io)?;
            }
            self.last_word.clear();
            match self.redirect(redirects, io, false) {
                Ok((streams, changed)) => io.follow(streams, &changed),
                Err(error) => {
                    self.complain(io, &error);
                    return Ok(1);
                }
            }
            return Ok(self.substituted);
        }
        let result = self.run_words(&words, simple, redirects, io);
        self.last_word = words.pop().unwrap_or_default();
        result
    }

    fn run_words(&mut self, words: &[String], simple: &Simple, redirects: &[Redirect], outer: &mut Streams) -> Result<i32, String> {
        let io = &mut *outer;
        let mut arrays = Vec::new();
        for (name, values) in &simple.arrays {
            let has = |letter| words.iter().any(|word| word.starts_with('-') && word.contains(letter));
            // In a function these make another one, whatever the one outside is.
            let is_new = matches!(words[0].as_str(), "local" | "declare" | "typeset")
                && !has('g')
                && self.calls.last().is_some_and(|call| !call.locals().any(|local| local == name.as_str()));
            let named = has('A') || (!is_new && self.is_named(name));
            arrays.push((name, self.elements(values, named, io)?));
        }
        // To where the shell writes, not the command: `$(command 2>&1)` is without it.
        let trace = |shell: &mut Shell, io: &Streams| {
            if shell.options.xtrace {
                shell.trace(&words.iter().map(|word| quoted_if_needed(word)).collect::<Vec<_>>().join(" "), io);
            }
        };
        let mut redirected = None;
        if !redirects.is_empty() {
            let is_program = self.names_a_program(words.iter().map(|word| Some(word.as_str())), &mut Vec::new());
            let (streams, changed) = match self.redirect(redirects, io, is_program) {
                Ok(redirected) => redirected,
                Err(error) => {
                    trace(self, io);
                    self.complain(io, &error);
                    return Ok(1);
                }
            };
            // `command exec > file` too
            if words.iter().skip_while(|word| *word == "command").eq(["exec"]) {
                trace(self, io);
                *io = streams;
                return Ok(0);
            }
            redirected = Some((streams, changed));
        }
        // `NAME=value command`: for this command only.
        let mut hidden = Hidden::new();
        for assignment in &simple.assignments {
            let name = self.meant(&assignment.name)?.0.into_owned();
            hidden.push((name.clone(), self.variables.get(&name).cloned()));
            if let Err(error) = self.give(assignment, io) {
                self.put_back(hidden);
                return Err(error);
            }
            self.variables.entry(name).and_modify(|variable| variable.exported = true);
        }
        trace(self, io);
        if self.is_last() && let Some((streams, _)) = redirected.take() {
            *io = streams;
        }
        let io = redirected.as_mut().map_or(io, |(streams, _)| streams);
        let status = if self.stops(io) { io.job.ended_status().unwrap_or(self.status) } else { self.invoke(words, io) };
        if let Some((streams, changed)) = redirected {
            outer.follow(streams, &changed);
        }
        self.put_back(hidden);
        for (name, values) in arrays {
            let (name, _) = self.meant(name)?;
            if self.options.xtrace {
                self.trace(&format!("{name}={}", written(&values)), outer);
            }
            self.set_elements(&name, false, values)?;
        }
        Ok(status)
    }

    fn give(&mut self, assignment: &Assignment, io: &Streams) -> Result<(), String> {
        let Assignment { name, index, append, value } = assignment;
        let (name, element) = self.meant(name)?;
        let equals = if *append { "+=" } else { "=" };
        let key = index.as_ref().map(|index| self.key_of(&name, index, io)).transpose()?.or(element);
        match value {
            Value::Array(words) => {
                let elements = self.elements(words, self.is_named(&name), io)?;
                if self.options.xtrace {
                    self.trace(&format!("{name}{equals}{}", written(&elements)), io);
                }
                self.check(&name)?;
                self.set_elements(&name, *append, elements)
            }
            Value::Text(word) => {
                let mut value = self.text(word, io)?;
                if self.options.xtrace {
                    let index = key.as_ref().map_or(String::new(), |key| format!("[{key}]"));
                    let value = if value.is_empty() { String::new() } else { quoted_if_needed(&value) };
                    self.trace(&format!("{name}{index}{equals}{value}"), io);
                }
                if *append {
                    value = self.appended(&name, key.as_ref(), value);
                }
                self.assign(&name, key, value)
            }
        }
    }

    /// What the word between the `[ ]` after a name stands for.
    pub fn key_of(&mut self, name: &str, index: &Word, io: &Streams) -> Result<Key, String> {
        let text = self.text(index, io)?;
        self.key(name, &text)
    }

    /// The words of `NAME=(...)`. Those of one whose elements have names are one word each.
    fn elements(&mut self, elements: &[Element], named: bool, io: &Streams) -> Result<Elements, String> {
        let mut out = Elements::new();
        for Element { index, word } in elements {
            match index {
                Some(index) => out.push((Some(self.text(index, io)?), self.text(word, io)?)),
                None if named => out.push((None, self.text(word, io)?)),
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
            Some(defined) => self.call(&defined, words, io),
            None => self.invoke_own(words, io),
        }
    }

    /// The same for a program that runs others: not a function, and what ends it or is redirected ends with it.
    pub fn invoke_command(&mut self, words: &[String], io: &Streams) -> i32 {
        let mut io = Streams { job: io.job.within(new_number()), ..io.clone() };
        let status = self.invoke_own(words, &mut io);
        io.job.leave();
        status
    }

    /// The same, but not a function.
    pub fn invoke_own(&mut self, words: &[String], io: &mut Streams) -> i32 {
        match builtins::find(stands_in(&words[0])) {
            Some(builtin) => builtins::run(self, builtin, words, io),
            None => self.invoke_program(words, io),
        }
    }

    #[inline(never)]
    fn invoke_program(&mut self, words: &[String], io: &Streams) -> i32 {
        if self.ends_here(io) {
            self.become_program(words, io);
        }
        let mut shell = self.fresh();
        shell.called = self.called.take();
        shell.external(words, io)
    }

    fn define(&mut self, name: &str, function: Arc<Function>) {
        let source = self.frames.last().map_or_else(|| self.arguments[0].as_str().into(), |frame| frame.source.clone());
        let exported = self.functions.get(name).is_some_and(|before| before.exported);
        self.functions.insert(name.into(), Defined { function, source, exported });
    }

    fn call(&mut self, defined: &Defined, words: &[String], io: &mut Streams) -> i32 {
        let arguments = [&self.arguments[..1], &words[1..]].concat();
        let arguments = std::mem::replace(&mut self.arguments, arguments);
        let (line, loops) = (self.line, std::mem::take(&mut self.loops));
        self.calls.push(Call { hidden: Hidden::new(), options: None });
        self.frames.push(Frame { name: words[0].clone(), source: defined.source.clone(), line });
        let place = self.place;
        // The traps that are put aside here come after it.
        if place == Place::End || self.traps.need_the_shell() {
            self.is_followed();
        }
        let Traps { error, returned, debug, .. } = self.traps.inherited(&self.options);
        let traps = [(&mut self.traps.error, error), (&mut self.traps.returned, returned), (&mut self.traps.debug, debug)].map(|(trap, now)| std::mem::replace(trap, now));
        let status = self.command(&defined.function.body, io);
        self.status = status;
        // Traps run where the locals still are, and write where the function does. After a failure (`set -e`) the function
        // is over first, as in bash: what is told then is not for its `> log`.
        if self.is_ended(io) && !self.is_typed_into() || (self.exits && matches!(self.leave, Some(Leave::Exit(_)))) {
            self.run_exit_trap(io);
        } else {
            self.run_return_trap(status, io);
        }
        self.place = place;
        // What it has set itself stays.
        let [error, returned, debug] = traps;
        for (trap, before) in [(&mut self.traps.error, error), (&mut self.traps.returned, returned), (&mut self.traps.debug, debug)] {
            *trap = trap.take().or(before);
        }
        self.frames.pop();
        if let Some(call) = self.calls.pop() {
            self.put_back(call.hidden);
            self.options = call.options.unwrap_or(std::mem::take(&mut self.options));
        }
        (self.arguments, self.line, self.loops) = (arguments, line, loops);
        self.returned(status)
    }

    #[inline(never)]
    fn run_debug_trap(&mut self, command: &Command, io: &mut Streams) {
        if let Some(commands) = self.traps.debug.clone().filter(|_| self.trapped.is_none())
            && matches!(command.body, Body::Simple(_) | Body::Condition(_) | Body::Sum(_))
        {
            self.run_trap(&commands, self.status, io);
        }
    }

    pub fn run_return_trap(&mut self, status: i32, io: &mut Streams) {
        if let Some(commands) = self.traps.returned.clone() {
            self.run_trap(&commands, status, io);
        }
    }

    /// After a function or a sourced file: `return` got here.
    pub fn returned(&mut self, status: i32) -> i32 {
        let Some(Leave::Return(status)) = self.leave else { return status };
        self.leave = None;
        status
    }

    /// Also gives the descriptors that are others now.
    fn redirect(&mut self, redirects: &[Redirect], io: &Streams, runs_programs: bool) -> Result<(Streams, Vec<u8>), String> {
        let (mut streams, mut changed) = (io.clone(), Vec::new());
        for Redirect { fd, name, to } in redirects {
            let end = match to {
                Target::Read(word) => {
                    let name = self.name_of_a_file(word, io)?;
                    Some(End::Input(self.reads(&name, &streams).map_err(|error| format!("{name}: {}", why(&error)))?))
                }
                Target::Write(word) | Target::Over(word) | Target::Append(word) => {
                    let name = self.name_of_a_file(word, io)?;
                    if matches!(to, Target::Write(_)) && self.options.noclobber && self.path(&name).is_file() {
                        return Err(format!("{name}: is there already, and set -C keeps it"));
                    }
                    let output = self.writes(&name, matches!(to, Target::Append(_)), &streams);
                    Some(End::Output(output.map_err(|error| format!("{name}: {}", why(&error)))?))
                }
                Target::Text(word) => Some(End::Input(Input::File(Arc::new(self.document(word, io)?)))),
                Target::Output(list) => Some(End::Input(Input::File(Arc::new(self.output(list, io, runs_programs)?)))),
                Target::Same(from) => Some(streams.get(*from)?),
                Target::Named { word, both } => {
                    let name = self.name_of_a_file(word, io)?;
                    self.named(&name, *both, &mut streams, &mut changed)?
                }
                Target::Close => None,
            };
            let Some(name) = name else {
                streams.set(*fd, end)?;
                changed.push(*fd);
                continue;
            };
            let fd = match &end {
                Some(_) => (10..=u8::MAX).find(|fd| !streams.more.contains_key(fd)),
                None => {
                    let (name, key) = self.meant(name)?;
                    self.element(&name, key.as_ref()).and_then(|fd| fd.parse().ok())
                }
            };
            let fd = fd.ok_or_else(|| format!("{name} has no descriptor"))?;
            if end.is_some() {
                self.assign_to(name, fd.to_string())?;
            }
            streams.set(fd, end)?;
        }
        Ok((streams, changed))
    }

    /// The one word that is after a `>` or its like.
    fn name_of_a_file(&mut self, word: &Word, io: &Streams) -> Result<String, String> {
        let mut names = self.words(std::slice::from_ref(word), io)?;
        match names.len() {
            1 => Ok(names.remove(0)),
            0 => Err("ambiguous redirect: the name is empty".into()),
            _ => Err(format!("{}: ambiguous redirect", names.join(" "))),
        }
    }

    /// What `>&NAME` stands for: a descriptor's number, with a `-` after it one that is closed then, or `-` alone.
    fn named(&self, name: &str, both: bool, streams: &mut Streams, changed: &mut Vec<u8>) -> Result<Option<End>, String> {
        let number = name.strip_suffix('-').unwrap_or(name);
        if number.is_empty() && !name.is_empty() {
            return Ok(None);
        }
        if let Ok(from) = number.parse() {
            let end = streams.get(from)?;
            if number != name {
                streams.set(from, None)?;
                changed.push(from);
            }
            return Ok(Some(end));
        }
        if !both || number.bytes().all(|b| b.is_ascii_digit()) {
            return Err(format!("\"{name}\" is no descriptor"));
        }
        let end = End::Output(self.writes(name, false, streams).map_err(|error| format!("{name}: {}", why(&error)))?);
        streams.set(2, Some(end.clone()))?;
        changed.push(2);
        Ok(Some(end))
    }

    /// Where the file is that is opened next. With a FIFO that may take any time, and `$!` does not wait for it.
    fn opens(&self, name: &str, io: &Streams) -> PathBuf {
        let path = self.path(name);
        if self.is_in_a_job() && path.metadata().is_ok_and(|about| about.file_type().is_fifo()) {
            self.is_more_than_a_program(io);
        }
        path
    }

    /// A file to read from, by its name.
    pub fn reads(&self, name: &str, io: &Streams) -> io::Result<Input> {
        if self.is_own_terminal(name) {
            return Ok(Input::Tty(self.tty.clone()));
        }
        let Some(number) = descriptor(name) else { return Ok(Input::File(Arc::new(File::open(self.opens(name, io))?))) };
        match io.get(number) {
            Ok(End::Input(input)) => Ok(input),
            _ => Err(io::Error::other("cannot be read")),
        }
    }

    /// The one that its commands have, which is not that of any program: `exec > /dev/tty` undoes `exec > file`.
    fn is_own_terminal(&self, name: &str) -> bool {
        !self.tty.unattended && (name == "/dev/tty" || (name.starts_with("/dev/pts/") && self.tty.terminal().is_some_and(|pty| pty.name == name)))
    }

    fn writes(&self, name: &str, append: bool, io: &Streams) -> io::Result<Output> {
        if self.is_own_terminal(name) {
            return Ok(Output::Tty(self.tty.clone()));
        }
        let Some(number) = descriptor(name) else {
            if name.ends_with('/') {
                return Err(io::ErrorKind::IsADirectory.into());
            }
            let mut options = OpenOptions::new();
            if append { options.append(true) } else { options.write(true).truncate(true) };
            return Ok(Output::File(Arc::new(options.create(true).open(self.opens(name, io))?)));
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
        let file = File::create(&path).map_err(|error| format!("{}: {}", from_os(&path), why(&error)))?;
        self.files.push(path.clone());
        let mut shell = self.aside();
        let mut streams = shell.inside(Streams { out: Output::File(Arc::new(file)), ..io.clone() });
        shell.run(&list.0, &mut streams);
        shell.finish(&streams);
        Ok(from_os(path))
    }

    /// A pipe that a here-document comes out of. It may be longer than a pipe holds.
    fn document(&mut self, word: &Word, io: &Streams) -> Result<File, String> {
        let text = self.text(word, io)?;
        let (reader, mut writer) = pipe().map_err(|error| why(&error))?;
        let busy = io.job.busy(1);
        let write = move || {
            let _ = writer.write_all(&encode(&text));
            drop(busy);
        };
        thread::Builder::new().spawn(write).map_err(|error| why(&error))?;
        Ok(reader)
    }

    /// `< <(...)`: a pipe that these commands write to. As in a pipeline, /dev/tty is for the one that reads it.
    fn output(&mut self, list: &List, io: &Streams, is_for_program: bool) -> Result<File, String> {
        if self.depth == DEEPEST {
            return Err(self.fatal(TOO_DEEP.into()));
        }
        let (reader, writer) = pipe().map_err(|error| why(&error))?;
        let (mut shell, list) = (Shell { depth: self.depth + 1, ..self.aside() }, list.clone());
        let mut streams = shell.inside(Streams { out: Output::File(Arc::new(writer)), ..io.clone() });
        if is_for_program {
            streams.job.leave_terminal();
        }
        let busy = io.job.busy(1);
        let run = move || {
            let _busy = busy;
            shell.run(&list.0, &mut streams);
            shell.finish(&streams);
        };
        stack::spawn(run).map_err(|error| why(&error))?;
        Ok(reader)
    }
}

/// `( ... )` for a shell that runs nothing else, which is that subshell itself then: `$!` is its `$BASHPID`, and what
/// signals that finds its traps.
fn alone(command: &Command) -> Option<Command> {
    let Body::Subshell(list) = &command.body else { return None };
    Some(Command { body: Body::Group(list.clone()), ..command.clone() })
}

/// `( )` with what an array is given.
fn written(elements: &Elements) -> String {
    let word = |(index, value): &(Option<String>, String)| {
        let index = index.as_ref().map_or(String::new(), |index| format!("[{}]=", quoted_if_needed(index)));
        index + &quoted_if_needed(value)
    };
    format!("({})", elements.iter().map(word).collect::<Vec<_>>().join(" "))
}

/// Where programs are: those beside this one (scripts/pack.mjs), then those of the phone.
pub const PATH: &str = "/apps/vsh:/bin";

/// The command that a program's path stands for: `/usr/bin/env` is `env`. The phone keeps no such files.
pub fn stands_in(name: &str) -> &str {
    match name.rsplit_once('/') {
        Some((folder, base)) if is_usual(folder) && !Path::new(name).exists() => base,
        _ => name,
    }
}

/// Whether scripts for other systems look for programs there.
pub fn is_usual(folder: &str) -> bool {
    matches!(folder, "/bin" | "/sbin" | "/usr/bin" | "/usr/sbin" | "/usr/local/bin")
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
            ("i=3 c=(1 2); echo $[i+1] \"$[ (1+2)*$i ]\" a$[c[1]]b '$[1]'", 0, "4 9 a2b $[1]\n"),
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
            ("true && echo a || echo b; false && echo c || echo d; ! true || echo e $?; ! false && echo f $?", 0, "a\nd\ne 1\nf 0\n"),
            ("if false; then echo 1; elif true; then echo 2; else echo 3; fi", 0, "2\n"),
            ("for i in 1 2 3 4; do [ $i = 2 ] && continue; [ $i = 4 ] && break; echo $i; done; echo end", 0, "1\n3\nend\n"),
            ("for i in a b; do for j in 1 2; do echo $i$j; break 2; done; done; echo $i", 0, "a1\na\n"),
            ("n=; while [ ${n:-0} != xxx ]; do n=x$n; done; echo $n", 0, "xxx\n"),
            ("until true; do echo never; done; echo $?", 0, "0\n"),
            ("(cd /; x=in; pwd); echo ${x:-out}; { x=in; }; echo $x", 0, "/\nout\nin\n"),
            ("(exit 3); echo $?; (exit 4) || echo no", 0, "3\nno\n"),
            ("{ time -p case a in a) false;; esac; } 2>&1 | cut -d ' ' -f 1; TIMEFORMAT=%%; time -- [[ a = b ]]; echo $?; time; (TIMEFORMAT=; time true)", 0, "real\nuser\nsys\n1\n%\n%\n"),
            ("f() { f; }; f", 1, "too many commands within commands\n"),
            ("exit 5; echo not reached", 5, ""),
        ]);
    }

    #[test]
    fn the_last_word_of_the_last_command() {
        check("last", &[
            ("mkdir -p x/y && cd $_ && basename $PWD; f() { echo $1 $_; }; : y; f 'p q'; echo \"[$_]\"; nosuch u 2> /dev/null; echo $_", 0, "y\np q y\n[p q]\nu\n"),
            ("echo a; x=1; echo \"[$_]\"; true a; [[ b ]]; (echo c); echo $_; for _ in d e; do echo $_; done; read -r x _ <<< 'f g'; echo $x$_", 0, "a\n[]\nc\na\nd\ne\nf_\n"),
            ("echo '[ $_ = $0 ] && echo run || echo read' > s; _=no sh s; . ./s; sh -uc 'echo $_'; /usr/bin/env | grep ^_=", 0, "run\nread\nsh\n_=/usr/bin/env\n"),
        ]);
    }

    /// A mistake in a test is no answer but no; a mistake in a word ends the line.
    #[test]
    fn mistakes_in_tests() {
        check("mistakes", &[
            ("n=$'0\\n0'; if [[ $n -gt 0 ]]; then echo yes; else echo no; fi; [[ ! 1 -eq 1/0 ]] && echo not", 0, "no\nnot\n0\n0: unexpected 0\n1/0: division by zero\n"),
            ("r='('; { [[ x =~ $r ]]; echo $?; [[ ! x =~ $r || a ]]; echo $?; [[ a && x =~ $r ]]; echo $?; } 2> /dev/null", 0, "2\n0\n2\n"),
            ("[[ $((1/0)) = 0 ]]; echo no", 1, "1/0: division by zero\n"),
            ("set -u; [[ nope -eq 0 ]]; echo no", 1, "nope: unbound variable\n"),
            ("set -u; echo ${nope@A}; echo no", 1, "nope: unbound variable\n"),
            ("n='0 0'; for ((i = 0; i < n; i++)); do echo no; done 2> /dev/null; echo $?; for ((i = 0 0;;)); do echo no; done 2> /dev/null || echo failed", 0, "1\nfailed\n"),
        ]);
    }

    /// Only a `&` or another one takes a `\` from what a variable holds.
    #[test]
    fn what_a_replacement_holds() {
        check("replacements", &[
            (r#"j='{"a":"b\nc"}'; t=X@Y; echo "${t/@/$j}" ${t//@/$j}; w='C:\new\dir' q="'\''"; echo "${t/@/$w}"; s="it's"; echo "${s//\'/$q}"; re='^\s+\d$'; echo "${s/#it/$re}""#, 0,
                "X{\"a\":\"b\\nc\"}Y X{\"a\":\"b\\nc\"}Y\nXC:\\new\\dirY\nit'\\''s\n^\\s+\\d$'s\n"),
            (r#"t() { echo "${x/1/$1}" ${x/1/$1}; }; x=1; t 'a\&b&'; t 'a\\b&'; t '\\&'; t '&\'; v='a&b'; echo "${x/1/"$v"}" "${x/1/\&}" "${x/1/&&}""#, 0,
                "a&b1 a&b1\na\\b1 a\\b1\n\\1 \\1\n1\\ 1\\\na&b & 11\n"),
            (r#"shopt -u patsub_replacement; shopt patsub_replacement; v='R&D\&' x=a@; echo "${x/@/$v}" "${x/@/&}"; shopt -s patsub_replacement; echo "${x/@/&&}"; shopt -u sourcepath"#, 1,
                "patsub_replacement  \toff\naR&D\\& a&\na@@\nshopt: sourcepath is always on here\n"),
        ]);
    }

    /// Nobody has looked yet at what fails before a loop or a group begins.
    #[test]
    fn redirects_of_groups() {
        check("groups", &[
            ("trap 'echo err' ERR; { { echo a; } > no/x; }; for i in 1; do :; done > no/x; { echo a; } > no/x || echo or; trap - ERR", 0,
                &["err\nerr\nor\n", &"no/x: No such file or directory\n".repeat(3)].concat()),
            ("(set -e; while read x; do :; done < none; echo no); echo $?", 0, "1\nnone: No such file or directory\n"),
        ]);
    }

    /// At the end of a thread's stack the app would be gone, with every pane.
    #[test]
    fn recursion_ends_in_an_error() {
        let mut shell = shell(&folder("recursion"));
        run_in(&mut shell, "printf '. ./src' > src; printf 'sh ./scr' > scr; T='sh -c \"$T\"'; export T; E='eval \"$E\"'");
        for body in [
            "f", "x=$(f)", "eval f", "( f )", "f | cat", "true | f", "cat <(f)", "cat < <(f)", "echo ${x:-$(f)}", "[[ a == $(f) ]]", "((a[0$(f)]++))",
            "while f; do break; done", ". ./src", "sh ./scr", "sh -c \"$T\"", "eval \"$E\"", "f & wait $!", "command eval f",
        ] {
            let (_, out, err) = run_in(&mut shell, &format!("( f() {{ {body}\n}}; f; ); echo; echo end"));
            assert!(out.ends_with("\nend\n") && err.contains("too many commands within commands\n"), "{body}: {err}");
        }
        for (before, open, inside, close, after, error) in [
            ("echo ", "$(", "", ")", "", "commands"),
            ("", "\"${x:-", "", "}\"", "", "commands"),
            ("echo ", "$((", "1", "))", "", "commands"),
            ("", "{ ", "a; ", "}; ", "", "commands"),
            ("", "( ", "a", " )", "", "commands"),
            ("", "if a; then ", "a; ", "fi; ", "", "commands"),
            ("", "f() ", "{ a; }", "", "", "commands"),
            ("", "a <(", "a", ")", "", "commands"),
            ("[[ ", "( ", "a", " )", " ]]", "commands"),
            ("[[ ", "! ", "a", "", " ]]", "commands"),
            ("echo ", "{a,", "b", "}", "", "words"),
            ("test ", "! ", "a", "", "", "tests"),
        ] {
            let levels = if error == "commands" { 300 } else { 9999 };
            let text = format!("{before}{}{inside}{}{after}", open.repeat(levels), close.repeat(levels));
            let (_, _, err) = run_in(&mut shell, &text);
            assert!(err.contains(&format!("too many {error}")) && err.lines().count() == 1, "{open}: {err}");
        }
        let (_, out, err) = run_in(&mut shell, &format!("echo $(({}1{})); echo no", "-(".repeat(9999), ")".repeat(9999)));
        assert!(out.is_empty() && err.contains("a sum too deep"), "{err}");
    }

    /// What a correct script may need.
    #[test]
    fn a_hundred_calls_deep() {
        check("calls", &[
            ("sum() { if [ $1 = 0 ]; then echo 0; else echo $(($1 + $(sum $(($1 - 1))))); fi; }; sum 100", 0, "5050\n"),
            ("sum() { local n=$1 r; case $n in 0) r=0 ;; *) for r in $(sum $((n - 1))); do r=$((r + n)); done ;; esac; echo $r; }; sum 100", 0, "5050\n"),
            ("down() { [ $1 = 0 ] || { echo $1 | cat; eval 'down $(($1 - 1))'; }; }; down 100 | wc -l | tr -d ' '", 0, "100\n"),
            ("pass() { if [ $1 = 0 ]; then cat; else pass $(($1 - 1)) | cat; fi; }; echo through | pass 100", 0, "through\n"),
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

    /// As by SIGPIPE: the shell that writes ends, but only that one, and not because of a program.
    #[test]
    fn writing_where_nobody_reads() {
        check("pipe", &[
            ("while true; do echo a; done | head -n 1; echo ${PIPESTATUS[0]}", 0, "a\n141\n"),
            ("{ (while true; do printf a; done); echo in $? >&2; } | head -c 1; echo; echo out", 0, "a\nout\nin 141\n"),
            ("{ trap 'echo end >&2' EXIT; while true; do echo a; done; } | true; echo out", 0, "out\nend\n"),
            ("{ seq 100000; echo in $? >&2; } | true; { sleep 0.1; /bin/echo a; echo in >&2; } | true; echo out", 0, "out\nin 141\nin\n"),
            ("{ trap '' PIPE; while echo a; do :; done; (echo a); echo in $? >&2; } | true; echo out", 0, "out\necho: Broken pipe\necho: Broken pipe\nin 1\n"),
            ("{ sh -c 'while true; do echo a; done'; echo in $? >&2; } | true", 0, "in 141\n"),
            ("{ trap 'echo pipe >&2; exit 5' PIPE; while true; do echo a; done; } | true; echo ${PIPESTATUS[0]}", 0, "5\necho: Broken pipe\npipe\n"),
        ]);
    }

    /// Which file and line a command is in, for messages.
    #[test]
    fn where_functions_are_called() {
        check("frames", &[
            ("mkdir lib; echo 'here() { basename $(dirname ${BASH_SOURCE[0]}) ${1-}; }\nlog() {\n  echo ${BASH_SOURCE[1]}:${BASH_LINENO[0]} ${FUNCNAME[*]}\n}\nlog; return 3' > lib/l; . lib/l; echo $? ${BASH_SOURCE-none}; here", 0,
                "lib/l:5 log source\n3 none\nlib\n"),
            ("echo '. ./lib/l\nmain() {\n  log $(here)\n  caller; caller 0; caller 1 || echo top\n}\nmain; echo ${BASH_SOURCE[@]} ${FUNCNAME-none}; caller' > s; sh s", 0,
                "./lib/l:5 log source main\ns:3 log main main\n6 s\n6 main s\ntop\ns none\n0 NULL\n"),
            ("echo 'set -Eeuo pipefail\ntrap \"echo \\\"\\$BASH_COMMAND, line \\$LINENO\\\"\" ERR\nf() {\n  true; echo $BASH_SUBSHELL $(echo $BASH_SUBSHELL)\n  true | [[ a = $1 ]] # not\n}\nf b' > s; sh s", 1,
                "0 1\n[[ a = $1 ]], line 5\n"),
        ]);
    }

    #[test]
    fn functions_for_programs() {
        check("functions", &[
            ("f() { echo f $1 $FUNCNAME; }; g() ( cat <<X; )\nx $1\nX\nexport -f f g; sh -c 'f 1; g 2; sh -c \"g 3\"'; env | grep -c '^BASH_FUNC_[fg]%%=() {'; env -i sh -c f; export -nf f; declare -F; sh -c f", 127,
                "f 1 f\nx 2\nx 3\n2\ndeclare -f f\ndeclare -fx g\nf: not found\nf: not found\n"),
            // What is no function does not run.
            ("unset -f f g; env 'BASH_FUNC_h-i%%=() { echo hi; }' 'BASH_FUNC_j%%=() { :; }; echo no' 'BASH_FUNC_k%%=echo no' sh -c 'h-i; declare -F'; export -f nosuch", 1,
                "hi\ndeclare -fx h-i\nexport: nosuch: no such function\n"),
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
            ("printf 'echo a\\\\\\n' > s; sh s; sh < s; sh -c 'echo b \\'; printf 'echo c\\\\' | sh; echo d \\", 0, "a\na\nb \\\nc\\\nd \\\n"),
            ("if true; then\n  echo a; exit 3\nfi\n)) 'x `${", 3, "a\n"),
            ("alias hi='echo no'\nhi; shopt -s expand_aliases\nunalias hi", 0, "hi: not found\n"),
            ("alias hi='echo hello'\nhi you; alias hi='echo again'; hi you\nhi; f() { echo f; }\nf; unalias hi\nhi", 127, "hello you\nhello you\nagain\nf\nhi: not found\n"),
            ("alias s='command ' l='echo listed' x='X=1 ' e='/usr/bin/env ' n=s\ns l; s s l l; x e | grep ^X=; s \\l; n l", 0, "listed\nlisted l\nX=1\nlisted\nl: not found\n"),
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
            ("m=([a]=1 x)", 1, "m: x has no [NAME]= before it\n"),
            ("f() { local -A in=([k]=v); echo ${in[k]}; }; f; echo ${in-gone}", 0, "v\ngone\n"),
            ("a=([3]=c [1]=a d); echo ${!a[@]} ${a[-1]} ${a[a[1]=3]}; a[-9]=x", 1, "1 2 3 c c\na: no such index\n"),
            ("readonly r=(p q); echo ${r[1]}; r[0]=x", 1, "q\nr is readonly\n"),
            ("touch p.t q.t; declare -A m=([k]=v); f() { local m=(*.t); echo ${m[@]}; m=(1 2); echo ${#m[@]}; }; f; g() { local -A m=([z]=1); m+=([y]=2); echo ${!m[@]}; }; g; echo ${m[k]}", 0, "p.t q.t\n2\ny z\nv\n"),
            ("e[9223372036854775807]=1; e+=(x); echo ${#e[@]} ${e[-1]-none}; set -- ${e[@]}; echo $#", 0, "2 none\n2\n"),
            ("for ((i = 0; i < 20000; i++)); do b[${#b[@]}]=$i; done; echo ${#b[@]} ${#b[*]} ${#none[@]}; set a b; echo ${#@}", 0, "20000 20000 0\n2\n"),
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

    /// Wherever it is: only a subshell has descriptors of its own.
    #[test]
    fn exec_is_for_all_that_follows() {
        check("exec", &[
            ("open() { exec 3> f; }; open; echo a >&3; eval 'exec 3>> f'; echo b >&3; cat f", 0, "a\nb\n"),
            ("{ exec 3> g; } 2> /dev/null; echo a >&3; eval 'exec 3>> g' 2> /dev/null; echo b >&3; ! command exec 3>> g; echo c >&3; cat g", 0, "a\nb\nc\n"),
            ("echo 'exec 3> h' > s; . ./s; echo a >&3; . ./s 2> /dev/null; echo b >&3; cat h", 0, "b\n"),
            ("{ exec 3> i 4> i4; } 3> j; echo a >&4; cat i4; echo b >&3", 1, "a\n3: no such descriptor\n"),
            ("( exec 3> k ); echo a | exec 3> k; x=$(exec 3> k); echo b >&3", 1, "3: no such descriptor\n"),
            ("printf '1\\n2\\n3\\n' > n; if true; then exec < n; fi; read a; read b; echo $b $a; cat", 0, "2 1\n3\n"),
            ("while true; do exec > l; break; done 2> m; echo in; cat l >&2", 0, "in\n"),
            ("trap 'cat o >&2' EXIT; f() { exec > o; }; f; echo in", 0, "in\n"),
            ("sh -c 'exec > p; echo in'; echo out; cat p", 0, "out\nin\n"),
        ]);
    }

    /// A signal ends what runs. Where there is a trap for it, what follows goes on.
    #[test]
    fn traps_for_signals() {
        check("signals", &[
            ("sh -c 'trap \"echo int\" INT; kill -INT $$; echo after $?; trap - INT; kill -INT $$; echo no'", 130, "int\nafter 0\n"),
            ("sh -c 'trap \"echo term; exit\" term; (exit 3); kill $$; echo no'; echo $?; sh -c 'trap \"exit 5\" SIGHUP 10; trap \"echo end\" exit; kill -10 $$'", 5, "term\n0\nend\n"),
            ("sh -c 'trap \"\" TERM INT; kill $$; (kill $$; kill -INT $$; echo in); echo on; trap - TERM; kill $$; echo no'", 143, "in\non\n"),
            ("sh -c 'n=0; trap \"n=\\$((n + 1))\" USR1; while [ $n -lt 3 ]; do kill -USR1 $$; done; echo $n; trap \"break\" USR1; for i in 1 2; do kill -USR1 $$; echo no; done; echo out'", 0, "3\nout\n"),
            ("sh -c 'trap \"echo a; kill 0; echo b\" TERM; { sleep 0.05; kill $$; } & sleep 60; echo $?'", 0, "a\nb\n143\n"),
            ("sh -c 'trap \"echo cleaned; exit\" TERM; while :; do sleep 60; done' & sleep 0.1; kill $!; wait $!; echo $?", 0, "cleaned\n143\n"),
            ("sh -c 'trap \"echo end\" EXIT; trap \"echo x\" INT; (trap \"echo y\" QUIT; trap); echo $(trap -p EXIT 2); trap -p TERM'", 0,
                "trap -- 'echo y' SIGQUIT\ntrap -- 'echo end' EXIT trap -- 'echo x' SIGINT\nend\n"),
            ("sh -c 'trap \"echo end\" EXIT; exec true'; sh -c 'trap \"echo end\" EXIT; exec nosuch'; echo $?; sh -c 'trap \"echo end\" NOSUCH 99 ILL EXIT; echo $?'", 0,
                "end\n127\n1\nend\nnosuch: not found\ntrap: no signal NOSUCH\ntrap: no signal 99\n"),
            // Each shell has its own traps, and none is lost.
            ("sh -c 'trap \"echo outer; exit 4\" TERM; (trap \"echo inner; exit 3\" TERM; kill 0; echo no); echo no'; echo $?", 0, "inner\nouter\n4\n"),
            ("sh -c 'trap \"echo a\" USR1; trap \"echo b\" USR2; { kill -USR1 $$; kill -USR2 $$; } & wait; wait; echo c' | sort", 0, "a\nb\nc\n"),
            // What has done its work, or may do it, is not cut off.
            ("sh -c 'trap \"echo t\" USR1; if kill -USR1 $$; then echo on; fi; kill -USR1 $$'; echo $?", 0, "t\non\nt\n0\n"),
            ("sh -c 'trap \"echo t\" USR1; set -e; (sleep 0.1; kill -USR1 $$) & sleep 0.3; echo $?; trap \"echo t; exit\" HUP; (sleep 0.1; kill -HUP $$) & sleep 60'", 0, "t\n0\nt\n"),
            ("sh -c 'trap \"stop=1\" USR1; (sleep 0.1; kill -USR1 $$) & while [ -z \"$stop\" ]; do x=$(sleep 0.2; echo item); done; echo $x'", 0, "item\n"),
            ("sh -c 'trap \"echo t\" USR1; (sleep 0.1; kill -USR1 $$) & read x < <(sleep 0.2; echo in); echo $? $x'", 0, "t\n0 in\n"),
            ("trap 'exit' EXIT; false", 1, ""),
        ]);
        check("exit", &[("trap 'false; exit' EXIT; (exit 3)", 3, "")]);
        check("exit", &[("trap 'true; f() { return; }; f; echo $?' EXIT; exit 4", 4, "0\n")]);
    }

    #[test]
    fn traps_of_functions() {
        check("functions", &[
            ("(f() { local a=1; trap 'echo \"[$a] $1\"' EXIT; exit 3; }; f x); echo $?", 0, "[1] x\n3\n"),
            ("(f() { local a=1; trap 'echo \"[$a]\"; exit 4' TERM; kill $BASHPID; }; f); echo $?", 0, "[1]\n4\n"),
            // Of a failure the shell tells where it writes itself, not where the function does.
            ("sh -c 'set -e; trap \"echo failed; cat log\" EXIT; f() { echo in; false; }; f > log; echo no'; sh -c 'set -u; trap \"echo unset\" EXIT; f() { echo $nope; }; f > log'; sh -c 'trap \"echo end\" EXIT; f() { exit 3; }; f > log'; cat log", 0,
                "failed\nin\nunset\nend\nnope: unbound variable\n"),
            ("f() { trap 'echo cleanup; return 9' RETURN; echo work; return 3; }; f; echo $?; g() { echo g; }; g; trap 'echo c' RETURN; . /dev/null; trap - RETURN", 0, "work\ncleanup\n9\ng\nc\n"),
            ("trap 'echo d; false' DEBUG; echo a | cat; f() { :; echo in; }; f; trap - DEBUG", 0, "d\nd\na\nd\nin\nd\n"),
            ("(set -ET; trap 'echo err' ERR; trap 'echo ret' RETURN; f() { false; :; }; f; x=$(false; :); echo \"$x\"; (false; :))", 0, "err\nret\nerr\nerr\n"),
        ]);
    }

    #[test]
    fn files_that_are_there_stay() {
        check("noclobber", &[
            ("set -C; echo a > f; echo b > f; echo $? $-; echo c >| f; echo d >> f; echo e > /dev/null; cat f; set +o noclobber; echo g > f; cat f", 0,
                "1 hBC\nc\nd\ng\nf: is there already, and set -C keeps it\n"),
        ]);
    }

    /// The options of a shell are the same for `sh` and on a script's first line.
    #[test]
    fn a_shell_of_ones_own() {
        check("own", &[
            ("printf '#!/bin/bash -e\\nfalse\\necho no\\n' > s; chmod +x s; ./s; echo $?; printf '#!/usr/bin/env -S sh -eu\\necho $1 $-\\n$nope\\necho no' > s; ./s a; echo $?", 0,
                "1\na ehuB\n1\nnope: unbound variable\n"),
            // Names mean what the path says: another bash is that one, and what is nowhere is this shell.
            ("mkdir p; ln -s /bin/echo p/bash; PATH=$PWD/p:$PATH; bash 1; env bash 2; /usr/bin/env bash 3; /usr/bin/bash -c 'echo own'; type -P bash | grep -c $PWD/p", 0, "1\n2\n3\nown\n1\n"),
            ("for by in '/usr/bin/env bash' '/usr/bin/env -S bash -x' $PWD/p/bash p/bash; do echo \"#!$by\" > s; chmod +x s; ./s a; done | sed \"s|$PWD||\"", 0,
                "/s a\n-x /s a\n/s a\n/s a\n"),
            ("for by in /bin/bash /bin/sh /usr/bin/bash /nowhere/bash '/usr/bin/env sh' /nowhere/dash; do printf \"#!$by\\necho own \\$1\" > s; ./s a; done | uniq -c", 0, "      6 own a\n"),
            ("printf '#!/bin/sh -Z' > s; chmod +x s; ./s; echo $?; sh -Z; echo $?; sh -c; sh -o wrong -c 'echo no'; sh -O wrong -c 'echo no'", 2,
                "126\n2\n./s: no option -Z\nsh: no option -Z\nsh: -c needs a command\nsh: no option wrong\nsh: no option wrong\n"),
            ("mkdir b; echo 'echo ${0%/*} $1' > b/tool; chmod +x b/tool; PATH=$PWD/b:$PATH; [ \"$(tool x)\" = \"$PWD/b x\" ] && b/tool y; cd b; ./tool z", 0, "b y\n. z\n"),
            ("printf 'echo $1 $-\\nfalse\\necho on' > s; sh -e s a; echo $?; sh -x +e -- s b; sh -lic 'echo $0 $1' me you; sh -euo pipefail -c 'false | true; echo no'; echo $?", 0,
                "a ehB\n1\nb hxB\non\nme you\n1\n+ echo b hxB\n+ false\n+ echo on\n"),
            ("sh -O nullglob -O expand_aliases -c 'echo *.none'; sh -n -c 'echo no'; sh -nc 'fi'; sh no/file; echo $?; sh .; echo $?; printf 'a\\0b' > s; sh s", 126,
                "\n127\n126\nunexpected fi\nno/file: No such file or directory\n.: Is a directory\ns: is not a script\n"),
            ("printf 'echo a; exit 3\\n\\0' > s; sh s", 3, "a\n"),
        ]);
    }

    /// What a command reads is no part of the script, and the script ends where the shell does.
    #[test]
    fn a_script_from_the_input() {
        check("input", &[
            ("echo 'echo $0 $# $1' | sh; echo 'echo $# $1' | sh -s -- -a b; echo 'echo $# $1' | sh -es - a b", 0, "sh 0\n2 -a\n2 a\n"),
            ("printf 'read x\\na line\\necho $x; exec cat\\nthe\\nrest' | sh", 0, "a line\nthe\nrest"),
            ("printf 'read x\\na line\\necho $x; read x\\nrest\\necho $LINENO; cat; exit 4\\nrest\\n' > s; sh < s; echo $?; { sh; echo $?; } < s", 0, "a line\n3\nrest\n4\na line\n3\nrest\n4\n"),
            ("printf 'f() {\\n  x=\"}\\n\"; cat <<E\\n}\\nfi\\nE\\n  if read y; then echo $y; fi\\n}; f |\\n# more\\n\\nsed s/^/-/\\nin\\necho a \\\\\\nb; (exit 5)' | sh", 5, "-}\n-fi\n-in\na b\n"),
            ("printf 'for i in 1 2; do\\ndone=1; echo $i\\ndone\\ncase a in\\na) read x; echo $x;; esac\\nb\\nwhile read x; do echo $x\\ndone\\nc\\nd' | sh", 0, "1\n2\nb\nc\n"),
            ("printf 'echo a\\nif true; then\\necho b\\n' | sh; printf 'echo a\\nfi\\necho b\\n' | sh", 2, "a\na\nthe line is not complete\nunexpected fi\n"),
            ("printf 'set -e\\ntrap \"echo end\" EXIT\\nfalse\\necho no\\n' | sh; echo $?; printf 'echo no' | sh -n; echo 'X=1; cd /' | sh; echo ${X-none}; true | sh", 0, "end\n1\nnone\n"),
        ]);
    }

    /// `set -x` writes to where the shell does, not where the command does.
    #[test]
    fn traces() {
        check("traces", &[
            ("set -x; v=$(echo a 2>&1); echo $v b > f 2>&1; set +x; cat f", 0, "a b\n++ echo a\n+ v=a\n+ echo a b\n+ set +x\n"),
            ("set -x; f() { echo in; }; f 2> /dev/null; x=1 echo c 2> /dev/null; echo > no/where; set +x", 0,
             "in\nc\n+ f\n+ x=1\n+ echo c\n+ echo\nno/where: No such file or directory\n+ set +x\n"),
            ("v='a b'; set -x; for i in $v ''; do :; done; case $v in x) ;; esac; [[ ! $v == 'a*' && -z '' ]]; ((v = 1 + 1)); for ((; v < 3; v++)); do break; done; { set +x; } 2> /dev/null", 0,
                "+ for i in $v ''\n+ :\n+ for i in $v ''\n+ :\n+ for i in $v ''\n+ :\n+ case $v in\n+ [[ ! a b == a\\* ]]\n+ [[ -z '' ]]\n+ (( v = 1 + 1 ))\n+ (( v < 3 ))\n+ break\n"),
            ("exec 5> f; (BASH_XTRACEFD=5 PS4='>$(echo l) $v: ' v='1 2'; set -x; eval 'eval :' a; a=(x $v); a[0]+=\"it's\"; w= y=a,b); cat f", 0,
                ">l 1 2: eval 'eval :' a\n>>l 1 2: eval : a\n>>>l 1 2: : a\n>l 1 2: a=(x 1 2)\n>l 1 2: a[0]+='it'\\''s'\n>l 1 2: w=\n>l 1 2: y=a,b\n"),
            ("x=1; x=2 echo a > f$x; ls f?; x=$(echo err >&2) echo b 2> /dev/null", 0, "f1\nb\nerr\n"),
        ]);
    }

    #[test]
    fn files_from_commands() {
        check("substitution", &[
            ("cat <(echo a) <(echo b; exit 3); echo $?; /bin/cat --  <(echo c)", 0, "a\nb\n0\nc\n"),
            ("f=<(echo d); [ -e $f ] || echo gone; for f in <(echo e); do cat $f; done", 0, "gone\ne\n"),
        ]);
    }

    /// `declare -n`
    #[test]
    fn names_for_other_variables() {
        check("references", &[
            ("f() { local -n r=$1; r=(a b); r+=(c); r[1]=B; echo ${#r[@]} ${r[1]} ${!r} ${!r[@]}; unset 'r[0]'; }; f out; declare -p out", 0, "3 B out 0 1 2\ndeclare -a out=([1]=B [2]=c)\n"),
            ("f() { local -n h=$1; h[k]+=5; ((h[n]++)); [[ -v h[k] && ! -v h[x] ]] && echo ${h[k]} ${h[n]}; }; declare -A m=([k]=1); f m; echo ${m[k]}", 0, "15 1\n15\n"),
            ("declare -n r=v; r=1; ((r += 2)); r+=0; echo $r $v; read r <<< x; printf -v r y$r; export r; r=z env | grep -E '^[rv]='; echo $v; unset r; echo ${v-gone}; declare -p r; unset -n r; echo ${r-gone}", 0,
                "30 30\nv=z\nyx\ngone\ndeclare -n r=v\ngone\n"),
            ("a=(1 2 3); declare -n r='a[1]'; r+=x; echo ${a[@]} ${!r}; unset r; echo ${!a[@]}; b=1; for r in a b; do echo $r; done; declare +n r; echo $r; unset r", 0, "1 2x 3 a[1]\n0 2\n1\n1\nb\n"),
            ("v=out; f() { local -n v=$1; v=in; }; f v; echo $v; f() { local -n r=$1; r=5; echo $r; }; f 1x; f ''", 0, "in\n5\n5\nlocal: r cannot be a name for \"1x\"\nlocal: r cannot be a name for \"\"\n"),
            ("a=(1 2); unset 'a[@]'; echo ${#a[@]}; a+=(x); declare -p a; declare -A m=([@]=1 [k]=2); unset 'm[@]'; echo ${!m[@]}; s=1; unset 's[*]'; echo $s", 0,
                "0\ndeclare -a a=([0]=x)\nk\n1\nunset: s: no such array\n"),
            ("declare -n a=b b=a; echo ${a:-none} $a yes; [[ -R a ]] && echo is; unset -n a b; declare -n a=a", 1, "none yes\nis\na: references that go round in a circle\na: references that go round in a circle\ndeclare: a cannot be a name for \"a\"\n"),
        ]);
    }

    #[test]
    fn descriptors_with_names() {
        check("naming", &[
            ("exec {out}> f {in}< /dev/null; echo hi >&$out; echo $((out >= 10 && in != out)); (echo sub >&$out); exec {out}>&-; cat f; echo no >&$out", 1, "1\nhi\nsub\n10: no such descriptor\n"),
            ("while read -u $n x; do echo $x; done {n}<<E\na\nb\nE\nf() { echo x{y} {y}>&2 >&$y; }; f 2>&1; echo {1}> f; cat f; exec {none}>&-", 1, "a\nb\nx{y}\n{1}\nnone has no descriptor\n"),
        ]);
    }

    #[test]
    fn options_of_shopt() {
        check("shopt", &[
            ("shopt -u extglob dotglob promptvars; echo $?; shopt -q extglob; echo $?; shopt -p nullglob extglob; shopt -s extglob histappend; shopt nosuch", 1,
                "0\n1\nshopt -u nullglob\nshopt -u extglob\nshopt: extglob is not supported\nshopt: no option nosuch\n"),
            ("shopt -so pipefail; shopt -po pipefail xtrace; shopt -qo pipefail; echo $?; shopt -uo pipefail; shopt -o | grep pipe; echo $SHELLOPTS", 0,
                "set -o pipefail\nset +o xtrace\n0\npipefail            \toff\nbraceexpand:hashall:interactive-comments\n"),
            ("(shopt -s nocasematch; [[ ABÉ == a?é ]] && [[ xAy =~ a(Y) ]] && case B in [a-c]) x=aAb; echo ${BASH_REMATCH[1]} ${x//A/-} ${x#A};; esac; [ A = a ]); [[ A == a ]]", 1, "y --b aAb\n"),
            ("(shopt -s nocaseglob; touch x.TXT y.txt; echo *.txt; echo $BASHOPTS | grep -o nocaseg)", 0, "x.TXT y.txt\nnocaseg\n"),
            ("shopt -s failglob; f() { a=(n*o); echo no; }; f; echo no\necho $?; [[ -e n*o ]]; case x in n*o) ;; *) echo x; esac; for i in n*o; do echo no; done\necho $?; shopt -u failglob", 0,
                "1\nx\n1\nno match: n*o\nno match: n*o\n"),
            ("(shopt -s lastpipe; echo a b | read x y; seq 3 | while read n; do s=$((s + n)); done; echo $x-$y $s; f() { echo | return 4; }; f; echo $?; false | true; echo ${PIPESTATUS[@]}; seq 99999 | exit 5)", 5,
                "a-b 6\n4\n1 0\n"),
        ]);
    }

    /// `[ -x "$(command -v less)" ]`: the phone has no file for some of what the shell runs.
    #[test]
    fn programs_without_a_file() {
        check("nofile", &[
            ("PATH=/none; p=$(command -v less); echo $p; [ -x $p ] && [[ -e $p && -f $p ]] && echo there; type wifi cd; [ -e /bin/wifi ] || [ -e /bin/cd ] || [ -e less ] || [ -d /bin/less ]", 1,
                "/bin/less\nthere\nwifi is in the shell\ncd is in the shell\n"),
        ]);
    }

    /// What fx runs to learn what a login shell has set up, and to give that to later ones.
    #[test]
    fn looking_at_the_shell_itself() {
        check("itself", &[
            ("f() { echo hi; } # text\nunset -f nothing; declare -f f; declare -F; declare -F f; compgen -A function; declare -f g", 1, "f() { echo hi; }\ndeclare -f f\nf\nf\n"),
            ("f() { cat <<X; }; g() { cat <<A; cat <<-'B'; }; cat <<Z\nx $1\nX\na\nA\n\tb $1\n\tB\nz\nZ\nd=$(declare -f); unset -f f g; eval \"$d\"; f 1; g; declare -f f", 0,
                "z\nx 1\na\nb $1\nf() { cat <<X; }\nx $1\nX\n"),
            ("unalias -a; alias a='b c'; alias -p; compgen -a; \\builtin eval -- 'echo $1' $((1+1))", 0, "alias a='b c'\na\n2\n"),
            ("shopt -p nullglob globasciiranges; shopt -s nullglob; shopt -p nullglob; trap - DEBUG; set +x +v", 0, "shopt -u nullglob\nshopt -s globasciiranges\nshopt -s nullglob\n"),
            ("export E1=1; F1=2; compgen -e E1; compgen -e F1 || compgen -v F1; a1=(x); compgen -A arrayvar; compgen -A shopt nocase; compgen -v EPOCH; echo ${!EPOCH@}", 0,
                "E1\nF1\na1\nnocaseglob\nnocasematch\nEPOCHREALTIME\nEPOCHSECONDS\nEPOCHREALTIME EPOCHSECONDS\n"),
            ("((EPOCHSECONDS > 1700000000)) && [[ $EPOCHREALTIME == *.?????? ]] && [ $HOSTNAME = $(uname -n) ] && [ $GROUPS = $(id -g) ] && ((SRANDOM != SRANDOM)) && echo $OPTIND \"$PS4\" $HOSTTYPE", 0, "1 +  aarch64\n"),
            ("sh -c 'echo $SHLVL; sh -c \"echo \\$SHLVL\"; env' | grep -E '^(.$|SHLVL)'; SHLVL=x PS4=y OPTIND=7 sh -c 'echo $SHLVL $PS4 $OPTIND; OPTERR=0; getopts a x -b; echo $x'", 0, "1\n2\nSHLVL=1\n1 y 1\n?\n"),
            ("env -i A=1 env -0 | tr '\\0' ,; /usr/local/bin/pwd > /dev/null && echo is; ((BASH_VERSINFO[0] > 3)) && echo new", 0, "A=1,is\nnew\n"),
            ("read -t 0.05 x < <(sleep 0.3); echo $?; read -t 5 x <<< in; echo $? $x", 0, "142\n0 in\n"),
        ]);
    }

    #[test]
    fn background_jobs() {
        check("background", &[
            ("sleep 60 & /bin/sleep 60 & jobs | cut -d ' ' -f 1-4", 0, "[1] running  sleep\n[2] running  /bin/sleep\n"),
            ("kill %1 $!; wait %1 %2; echo $?; wait; echo $?; kill %1", 1, "143\n0\nkill: %1: no such job\n"),
            ("(exit 3) & wait %1; echo $?; sleep 60 & sleep 60 & kill %-; wait %1; echo $?; kill %sleep; wait %%; echo $?; kill %no", 1, "3\n143\n143\nkill: %no: no such job\n"),
            // Whoever counts them waits for one to go.
            ("true & sleep 0.1; echo $(jobs) .; jobs; jobs", 0, ".\n[1] done  true  \n"),
            ("for i in 1 2 3 4; do while (($(jobs -rp | wc -l) >= 2)); do wait -n; done; sleep 0.05 & done; (($(jobs -r | wc -l) <= 2)) && echo pool; jobs -s; wait", 0, "pool\n"),
            ("(sleep 0.2; exit 3) & a=$!; (exit 4) & wait -n; echo $?; wait -n -p who; echo $? $((who == a)); wait -n; echo $?", 0, "4\n3 1\n127\n"),
            ("sleep 60 & p=$!; disown; jobs; disown; echo $?; kill $p; wait $p; echo $?", 0, "1\n143\ndisown: %%: no such job\n"),
        ]);
    }

    /// `$!` is the whole job, and a PID when that is a program.
    #[test]
    fn stopping_jobs() {
        check("stopping", &[
            ("(/bin/sleep 0.2; echo no) & kill $!; wait $!; echo $?", 0, "143\n"),
            ("(/bin/echo in; sleep 60; echo no) & p=$!; sleep 0.2; kill -0 $p; echo $?; kill $p; wait $p; echo $?; kill $p 2> /dev/null; echo $?", 0, "in\n0\n143\n1\n"),
            ("f() { while true; do /bin/sleep 0.01; done; }; f & kill -9 $!; wait; f | cat & kill $!; wait $!; echo $?", 0, "143\n"),
            ("/bin/sh -c 'trap \"exit 5\" HUP; echo on; while :; do sleep 0.01; done' & sleep 0.3; kill -HUP $!; wait $!; echo $?", 0, "on\n5\n"),
            ("(echo $BASHPID; trap 'echo bye; exit 3' TERM; sleep 60) > f & sleep 0.1; [ $(head -n 1 f) = $! ] && kill $!; wait $!; echo $?; tail -n 1 f; (kill $BASHPID; echo no); echo $?", 0, "3\nbye\n143\n"),
            ("s=$SECONDS; { x=$(sleep 60); echo no; } & kill $!; wait $!; echo $? $((SECONDS - s < 2))", 0, "143 1\n"),
            ("cd / && env X=1 /bin/sleep 60 & [ $! -lt 100000000 ] && /bin/kill $!; wait $!; echo $?; cd; /bin/sleep 60 & kill -9 $!; wait $!; echo $?", 0, "143\n137\n"),
        ]);
    }

    /// A script is a process of its own to `kill`, though it runs in this one.
    #[test]
    fn scripts_that_end_themselves() {
        check("themselves", &[
            ("sh -c 'echo in; kill $$; echo no'; echo $?", 0, "in\n143\n"),
            ("echo 'trap \"echo bye\" EXIT; (kill -HUP $$); echo no' > s; sh s; echo $?; chmod +x s; ./s; echo $?", 0, "bye\n129\nbye\n129\n"),
            ("sh -c 'trap \"echo no\" EXIT; kill -s KILL $$'; echo $?; sh -c 'kill -0 -- $$ && echo there'", 0, "137\nthere\n"),
            ("sh -c '(sleep 0.1; kill $$) & while true; do :; done; echo no'; sh -c '(sleep 0.1; kill $$) & /bin/sleep 60; echo no'; echo $? $((SECONDS < 9))", 0, "143 1\n"),
            ("sh -c 'sh -c \"kill \\$PPID; echo no\"; echo no'; echo $?", 0, "143\n"),
            ("p=$(sh -c 'trap \"kill 0\" EXIT; (/bin/sleep 60 > /dev/null & echo $!)'); echo $?; sleep 0.1; kill -0 $p 2> /dev/null; echo $?", 0, "143\n1\n"),
            ("a=$(sh -c 'echo $$ $PPID'); b=$(sh -c 'echo $$ $PPID'); [ ${a% *} != ${b% *} ] && [ ${a#* } = $$ ] && [ $(echo $$) = $$ ] && echo own", 0, "own\n"),
        ]);
    }

    /// `$(...)` waits for whoever can still write into it, and for nobody else.
    #[test]
    fn jobs_in_a_substitution() {
        check("late", &[
            ("x=$( (sleep 0.1; echo late) & ); echo $x; echo $(/bin/echo program & )", 0, "late\nprogram\n"),
            ("for i in 1 2 3; do p=$(cd /; { sleep 60; /bin/sleep 60; } > /dev/null 2>&1 & echo $!); kill $p; done; echo $? $((SECONDS < 9))", 0, "0 1\n"),
        ]);
    }

    #[test]
    fn waiting_only_for_ones_own_jobs() {
        check("own", &[
            ("( sleep 0.1 & wait; echo in ) & wait; echo out", 0, "in\nout\n"),
            ("f() { sleep 0.1 & wait; echo in; }; f & wait $!; (sleep 60 &); wait; echo out", 0, "in\nout\n"),
            ("sleep 60 & sh -c 'sleep 0.1 & wait; echo built'; echo $(jobs | tail -n 1 | cut -d ' ' -f 1-5); kill $!", 0, "built\n[1] running sleep 60\n"),
            ("(exit 3) & p=$!; (wait $p 2> /dev/null; echo $?); wait $p; echo $?", 0, "127\n3\n"),
        ]);
    }

    #[test]
    fn interrupting_a_line() {
        use crate::job::Job;
        use crate::streams::{Input, Output, Streams};
        use std::sync::{Arc, Mutex};
        use std::time::{Duration, Instant};
        for line in [
            "sleep 60; echo no", "/bin/sleep 60; echo no", "while true; do true; done", "yes > /dev/null", "/bin/sleep 60 | cat", "yes | /bin/cat > /dev/null", "sleep 60 | wc",
            "for i in 1 2; do (/bin/sleep 60); done",
            // Somebody in the background keeps a pipe open, and the shell waits for it: to read, or for room to write.
            "{ /bin/sleep 5 & } | cat; echo no", "{ /bin/sleep 5 & } | read x; echo no", "yes | { exec 3<&0; /bin/sleep 5 <&3 & }; echo no",
        ] {
            let mut shell = shell(&folder("interrupt"));
            let text = Arc::new(Mutex::new(Vec::new()));
            let job = Job::new();
            let mut io = Streams::new(Input::Empty, Output::Text(text.clone()), Output::Text(text.clone()), job.clone());
            let started = Instant::now();
            let status = std::thread::scope(|scope| {
                let run = scope.spawn(|| shell.run_text(line, &mut io));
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
