//! A pane's shell: its state, and how a parsed line runs.

use crate::builtins;
use crate::history::History;
use crate::job::Job;
use crate::parse::{Aliases, Body, Command, Error, Item, List, Pipeline, Redirect, Target, Word, parse};
use crate::streams::{Input, Output, Streams, pipe};
use crate::tty::Tty;
use std::collections::BTreeMap;
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Instant;

/// Threads that run commands: a deep nest of `$(...)` and `( )` fits.
const STACK: usize = 512 << 10;

#[derive(Clone)]
pub struct Variable {
    pub value: String,
    pub exported: bool,
}

/// Something that leaves the commands around it.
#[derive(Clone, Copy, PartialEq)]
pub enum Leave {
    Exit(i32),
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

/// What `set` turns on and off.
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
}

impl Options {
    pub fn letter(&mut self, letter: char, on: bool) -> Result<(), String> {
        match letter {
            'e' => self.errexit = on,
            'u' => self.nounset = on,
            'x' => self.xtrace = on,
            _ => return Err(format!("no option -{letter}")),
        }
        Ok(())
    }

    /// `-o NAME`
    pub fn name(&mut self, name: &str, on: bool) -> Result<(), String> {
        match name {
            "errexit" => self.errexit = on,
            "nounset" => self.nounset = on,
            "xtrace" => self.xtrace = on,
            "pipefail" => self.pipefail = on,
            _ => return Err(format!("no option {name}")),
        }
        Ok(())
    }
}

/// A clone is a subshell: changes to it stay in it.
#[derive(Clone)]
pub struct Shell {
    pub cwd: String,
    pub variables: BTreeMap<String, Variable>,
    pub aliases: Aliases,
    pub options: Options,
    /// `$0`, `$1` ...
    pub arguments: Vec<String>,
    pub status: i32,
    /// Of the last `$(...)`: what `NAME=$(command)` ends with.
    pub substituted: i32,
    pub leave: Option<Leave>,
    pub background: Arc<Mutex<Vec<Background>>>,
    pub tty: Arc<Tty>,
    pub history: Arc<History>,
}

impl Shell {
    pub fn new(tty: Arc<Tty>, history: Arc<History>, home: &str, environment: impl IntoIterator<Item = (String, String)>) -> Shell {
        let mut shell = Shell {
            cwd: if Path::new(home).is_dir() { home.into() } else { "/".into() },
            variables: BTreeMap::new(),
            aliases: Aliases::from([("ll".into(), "ls -l".into()), ("la".into(), "ls -la".into())]),
            options: Options::default(),
            arguments: vec!["vsh".into()],
            status: 0,
            substituted: 0,
            leave: None,
            background: Arc::default(),
            tty,
            history,
        };
        for (name, value) in environment {
            shell.export(&name, value);
        }
        shell.export("HOME", home.into());
        shell.export("TERM", shell.tty.term.clone());
        shell.export("PWD", shell.cwd.clone());
        shell
    }

    pub fn get(&self, name: &str) -> Option<&str> {
        self.variables.get(name).map(|variable| variable.value.as_str())
    }

    pub fn set(&mut self, name: &str, value: String) {
        let exported = self.variables.get(name).is_some_and(|variable| variable.exported);
        self.variables.insert(name.into(), Variable { value, exported });
    }

    pub fn export(&mut self, name: &str, value: String) {
        self.variables.insert(name.into(), Variable { value, exported: true });
    }

    /// Absolute: the process has one working directory for every pane, so nothing relies on it.
    pub fn path(&self, name: &str) -> PathBuf {
        let mut path = PathBuf::from("/");
        for part in Path::new(&self.cwd).join(name).components() {
            match part {
                Component::ParentDir => drop(path.pop()),
                Component::Normal(name) => path.push(name),
                _ => {}
            }
        }
        path
    }

    pub fn complain(&self, io: &Streams, text: &str) {
        let _ = io.err.write(format!("{text}\n").as_bytes(), None);
    }

    /// Runs a script's text, or a line that is known to be whole.
    pub fn run_text(&mut self, text: &str, io: &Streams) -> i32 {
        match parse(text, &self.aliases) {
            Ok(list) => self.run(&list, io),
            Err(error) => {
                self.complain(io, &describe(&error));
                2
            }
        }
    }

    pub fn run(&mut self, list: &List, io: &Streams) -> i32 {
        for item in &list.0 {
            if io.job.is_cancelled() || self.leave.is_some() {
                break;
            }
            self.status = if item.background { self.start_background(item, io) } else { self.chain(item, io) };
        }
        self.status = io.job.cancelled_status().unwrap_or(self.status);
        self.status
    }

    fn chain(&mut self, item: &Item, io: &Streams) -> i32 {
        let mut status = self.pipeline(&item.first, io);
        for (and, pipeline) in &item.rest {
            if self.leave.is_some() || io.job.is_cancelled() {
                break;
            }
            if (status == 0) == *and {
                status = self.pipeline(pipeline, io);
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
        let streams = Streams { input: Input::Empty, job: job.clone(), ..io.clone() };
        let done = status.clone();
        let started = thread::Builder::new().stack_size(STACK).spawn(move || {
            let code = shell.run(&List(vec![item_]), &streams);
            *done.lock().unwrap() = Some(code);
            shell.tty.wake();
        });
        if started.is_err() {
            drop(jobs);
            self.complain(io, "no room for another job");
            return 1;
        }
        jobs.push(Background { number, source: item.source.clone(), job, status });
        0
    }

    fn pipeline(&mut self, pipeline: &Pipeline, io: &Streams) -> i32 {
        let started = Instant::now();
        let status = match pipeline.stages.as_slice() {
            [one] => self.command(one, io),
            stages => self.stages(stages, io),
        };
        self.status = status;
        if pipeline.timed {
            self.complain(io, &format!("{:.3} s", started.elapsed().as_secs_f64()));
        }
        if pipeline.negate { (status == 0) as i32 } else { status }
    }

    /// Every stage is a subshell on a thread of its own; the last one's status counts.
    fn stages(&self, stages: &[Command], io: &Streams) -> i32 {
        let (last, others) = stages.split_last().unwrap();
        thread::scope(|scope| {
            let mut input = io.input.clone();
            for stage in others {
                let Ok((reader, writer)) = pipe() else {
                    self.complain(io, "no room for another pipe");
                    return 1;
                };
                let input = std::mem::replace(&mut input, Input::File(Arc::new(reader)));
                let streams = Streams { input, out: Output::File(Arc::new(writer)), ..io.clone() };
                let mut shell = self.clone();
                let run = move || {
                    shell.command(stage, &streams);
                };
                if thread::Builder::new().stack_size(STACK).spawn_scoped(scope, run).is_err() {
                    self.complain(io, "no room for another command");
                    return 1;
                }
            }
            // Dropped before the others are waited for: a stage that still writes must see that nobody reads.
            let streams = Streams { input, ..io.clone() };
            self.clone().command(last, &streams)
        })
    }

    fn command(&mut self, command: &Command, io: &Streams) -> i32 {
        let redirected;
        let io = if command.redirects.is_empty() {
            io
        } else {
            match self.redirect(&command.redirects, io) {
                Ok(streams) => {
                    redirected = streams;
                    &redirected
                }
                Err(error) => {
                    self.complain(io, &error);
                    return 1;
                }
            }
        };
        match &command.body {
            Body::Simple { assignments, words } => self.simple(assignments, words, io),
            Body::Group(list) => self.run(list, io),
            Body::Subshell(list) => {
                let mut shell = self.clone();
                let status = shell.run(list, io);
                if let Some(Leave::Exit(status)) = shell.leave { status } else { status }
            }
            Body::If { arms, otherwise } => {
                for (test, body) in arms {
                    let passed = self.run(test, io) == 0;
                    if self.leave.is_some() || io.job.is_cancelled() {
                        return self.status;
                    }
                    if passed {
                        return self.run(body, io);
                    }
                }
                otherwise.as_ref().map_or(0, |list| self.run(list, io))
            }
            Body::Loop { until, test, body } => self.repeat(body, io, |shell| (shell.run(test, io) == 0) != *until),
            Body::For { name, words, body } => {
                let mut values = self.words(words, io).into_iter();
                self.repeat(body, io, |shell| values.next().map(|value| shell.set(name, value)).is_some())
            }
        }
    }

    fn repeat(&mut self, body: &List, io: &Streams, mut more: impl FnMut(&mut Shell) -> bool) -> i32 {
        let mut status = 0;
        while more(self) {
            if self.leave.is_none() {
                status = self.run(body, io);
            }
            match self.leave {
                Some(Leave::Continue(1)) => self.leave = None,
                Some(Leave::Continue(outer)) => self.leave = Some(Leave::Continue(outer - 1)),
                Some(Leave::Break(1)) => {
                    self.leave = None;
                    break;
                }
                Some(Leave::Break(outer)) => self.leave = Some(Leave::Break(outer - 1)),
                Some(Leave::Exit(_)) | None => {}
            }
            if self.leave.is_some() || io.job.is_cancelled() {
                break;
            }
        }
        status
    }

    fn simple(&mut self, assignments: &[(String, Word)], words: &[Word], io: &Streams) -> i32 {
        self.substituted = 0;
        let words = self.words(words, io);
        let values: Vec<(&String, String)> = assignments.iter().map(|(name, word)| (name, self.text(word, io))).collect();
        let Some(name) = words.first() else {
            for (name, value) in values {
                self.set(name, value);
            }
            return self.substituted;
        };
        if let Some(status) = io.job.cancelled_status() {
            return status;
        }
        // `NAME=value command`: for this command only.
        let before = (!values.is_empty()).then(|| self.variables.clone());
        for (name, value) in values {
            self.export(name, value);
        }
        let status = match builtins::find(name) {
            Some(builtin) => builtins::run(self, builtin, &words, io),
            None => self.external(&words, io),
        };
        if let Some(before) = before {
            self.variables = before;
        }
        status
    }

    fn redirect(&mut self, redirects: &[Redirect], io: &Streams) -> Result<Streams, String> {
        let mut streams = io.clone();
        for Redirect { fd, to } in redirects {
            let mut open = |word: &Word, options: &mut OpenOptions| {
                let name = self.text(word, io);
                let file = options.open(self.path(&name)).map_err(|error| format!("{name}: {}", why(&error)))?;
                Ok::<_, String>(Arc::new(file))
            };
            let output = match to {
                Target::Read(word) => {
                    streams.input = Input::File(open(word, OpenOptions::new().read(true))?);
                    continue;
                }
                Target::Text(word) => {
                    streams.input = Input::File(Arc::new(self.document(word, io)?));
                    continue;
                }
                Target::Write(word) => Output::File(open(word, OpenOptions::new().write(true).create(true).truncate(true))?),
                Target::Append(word) => Output::File(open(word, OpenOptions::new().append(true).create(true))?),
                Target::Same(1) => streams.out.clone(),
                Target::Same(_) => streams.err.clone(),
            };
            match fd {
                1 => streams.out = output,
                2 => streams.err = output,
                _ => return Err("input cannot be written to".into()),
            }
        }
        Ok(streams)
    }

    /// A pipe that a here-document comes out of. It may be longer than a pipe holds.
    fn document(&mut self, word: &Word, io: &Streams) -> Result<std::fs::File, String> {
        let text = self.text(word, io);
        let (reader, mut writer) = pipe().map_err(|error| why(&error))?;
        thread::spawn(move || drop(writer.write_all(text.as_bytes())));
        Ok(reader)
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

    #[test]
    fn background_jobs() {
        check("background", &[
            ("sleep 60 & /bin/sleep 60 & jobs | cut -d ' ' -f 1-4", 0, "[1] running  sleep\n[2] running  /bin/sleep\n"),
            ("kill %1 %2; wait; echo $?", 0, "143\n"),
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
            let io = Streams { input: Input::Empty, out: Output::Text(text.clone()), err: Output::Text(text.clone()), job: job.clone() };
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
