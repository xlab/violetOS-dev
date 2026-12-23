//! Commands inside the shell. They run on threads of this process, so they take
//! none of the phone's app slots.

mod files;
mod find;
mod hash;
mod pager;
mod printf;
mod regex;
mod script;
mod session;
mod stty;
mod test;
mod text;
mod violet;
mod xargs;

pub use regex::{Regex, literal};
pub use script::declaration;
pub use session::signal_name;
pub use test::{BINARY_TESTS, is_unary_test, test_word, test_words};

use crate::bytes::{encode, to_os};
use crate::job::cancelled;
use crate::pty;
use crate::shell::{Shell, stands_in, why};
use crate::streams::{Input, Output, Reader, Streams, Writer};
use std::fmt;
use std::io::{self, BufWriter, ErrorKind, Read, Write};
use std::path::{Path, PathBuf};

pub struct Builtin {
    pub name: &'static str,
    /// What `help` shows after the name: arguments, then what it does.
    pub usage: &'static str,
    pub run: fn(&mut Call) -> io::Result<i32>,
}

const GROUPS: [(&str, &[Builtin]); 5] = [
    ("Files", files::BUILTINS),
    ("Text", text::BUILTINS),
    ("Session", session::BUILTINS),
    ("Scripts", script::BUILTINS),
    ("This phone", violet::BUILTINS),
];

pub fn find(name: &str) -> Option<&'static Builtin> {
    GROUPS.iter().flat_map(|(_, group)| group.iter()).find(|builtin| builtin.name == name)
}

pub fn names() -> impl Iterator<Item = &'static str> {
    GROUPS.iter().flat_map(|(_, group)| group.iter()).map(|builtin| builtin.name)
}

/// Whether bash runs it inside itself too, and not as a program.
fn is_of_the_shell(name: &str) -> bool {
    let programs = ["env", "sh", "which", "sleep", "date", "uname", "hostname", "uptime", "id", "tty", "stty", "clear", "reset"];
    session::BUILTINS.iter().chain(script::BUILTINS).any(|builtin| builtin.name == name) && !programs.contains(&name)
}

/// Whether no system has it as a program.
fn is_only_of_the_shell(name: &str) -> bool {
    is_of_the_shell(name) && !["[", "echo", "false", "kill", "printf", "pwd", "test", "true"].contains(&name)
}

/// `wifi` and the like, which are no programs anywhere.
fn is_of_the_phone(name: &str) -> bool {
    violet::BUILTINS.iter().any(|builtin| builtin.name == name)
}

/// The file that runs when a name is taken for a program's. Of one that the shell stands in for, the phone may have no
/// file, but by this path the shell runs it too.
fn program(shell: &Shell, name: &str) -> Option<PathBuf> {
    shell.executable(name).or_else(|| is_program(name).then(|| Path::new("/bin").join(to_os(name))))
}

/// Whether the shell runs a program of its own by this name or path where the phone has no file.
fn is_program(name: &str) -> bool {
    let base = stands_in(name);
    find(base).is_some() && !is_only_of_the_shell(base) && !is_of_the_phone(base)
}

/// One run of a built-in.
pub struct Call<'a> {
    pub shell: &'a mut Shell,
    pub name: &'a str,
    pub args: &'a [String],
    pub io: &'a mut Streams,
    pub out: Out,
    failed: bool,
    /// It is part of the shell, not a program: a trap does not cut it off.
    is_shell: bool,
}

/// Where it writes: bytes as they are, and what `write!` makes, which is text, as the bytes it stands for.
pub struct Out(BufWriter<Writer>);

impl Write for Out {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.write(bytes)
    }

    fn write_fmt(&mut self, text: fmt::Arguments) -> io::Result<()> {
        self.0.write_all(&encode(&text.to_string()))
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

pub fn run(shell: &mut Shell, builtin: &'static Builtin, words: &[String], io: &mut Streams) -> i32 {
    // These run something else, which says what the job is; sleep only passes the time.
    let goes_on = matches!(builtin.name, "eval" | "source" | "." | "command" | "builtin" | "exec" | "env" | "sh" | "sleep");
    // And these may ask what this very job is.
    if (!goes_on && shell.is_last()) || matches!(builtin.name, "jobs" | "kill" | "wait") {
        shell.is_more_than_a_program(io);
    }
    // In a job these may come to its last program, but none in them takes the place of this process.
    let is_a_list = matches!(builtin.name, "eval" | "source" | ".");
    shell.before(!goes_on || (is_a_list && !shell.is_last()), |shell| run_here(shell, builtin, words, io))
}

fn run_here(shell: &mut Shell, builtin: &'static Builtin, words: &[String], io: &mut Streams) -> i32 {
    let (is_shell, writer) = (is_of_the_shell(builtin.name), Writer::new(io.out.clone(), &io.job));
    let out = Out(BufWriter::with_capacity(8192, if is_shell { writer.of_the_shell() } else { writer }));
    let mut call = Call { shell, name: &words[0], args: &words[1..], io, out, failed: false, is_shell };
    let result = (builtin.run)(&mut call).and_then(|status| call.out.flush().map(|()| status));
    // The program of the same name may know what the one in the shell does not.
    if matches!(&result, Err(error) if error.kind() == ErrorKind::Unsupported) && call.shell.has_program(call.name) {
        // The phone takes an empty path for the folder that a program is in, which is its root.
        if call.args.iter().any(String::is_empty) && files::BUILTINS.iter().any(|builtin| builtin.name == call.name) {
            call.complain("an empty name, and options that the shell does not know: nothing is done");
            return 1;
        }
        return call.shell.fresh().external(words, call.io);
    }
    let status = match result {
        Ok(status) => status.max(call.failed as i32),
        // It had more to do when a signal came.
        Err(_) if call.io.job.is_cancelled() => call.io.job.cancelled_status().unwrap_or(1),
        // Whoever read this has gone: SIGPIPE says nothing, and ends a program or the shell itself.
        Err(error) if error.kind() == ErrorKind::BrokenPipe && !call.io.job.ignores(libc::SIGPIPE) => {
            let is_trapped = is_shell && call.io.job.takes(libc::SIGPIPE);
            if is_trapped {
                call.complain(&why(&error));
            }
            if is_shell && !call.shell.is_typed_into() {
                call.io.job.tell(libc::SIGPIPE, false);
            }
            if is_trapped { 1 } else { 128 + libc::SIGPIPE }
        }
        Err(error) => {
            call.complain(&why(&error));
            1
        }
    };
    // What a failed write left would be tried again.
    drop(call.out.0.into_parts());
    status
}

impl Call<'_> {
    /// An error that does not end the command: "name: text", and the status will be 1.
    pub fn complain(&mut self, text: &str) {
        self.failed = true;
        let _ = self.out.flush();
        self.shell.complain(self.io, &format!("{}: {text}", self.name));
    }

    /// Reports an error about one of several files and goes on; ^C and a closed pipe do not.
    pub fn about(&mut self, name: &str, result: io::Result<()>) -> io::Result<()> {
        match result {
            Err(error) if self.io.job.is_cancelled() || error.kind() == ErrorKind::BrokenPipe => Err(error),
            Err(error) => {
                self.complain(&format!("{name}: {}", why(&error)));
                Ok(())
            }
            Ok(()) => Ok(()),
        }
    }

    pub fn input(&self) -> Reader {
        self.reader(self.io.input.clone())
    }

    pub fn reader(&self, from: Input) -> Reader {
        let reader = Reader::new(from, &self.io.job);
        if self.is_shell { reader.of_the_shell() } else { reader }
    }

    /// A file by its name, or the input for "-".
    pub fn open(&self, name: &str) -> io::Result<Reader> {
        if name == "-" {
            return Ok(self.input());
        }
        let from = self.shell.reads(name, self.io)?;
        if let Input::File(file) = &from
            && file.metadata()?.is_dir()
        {
            return Err(io::Error::other("is a folder"));
        }
        Ok(self.reader(from))
    }

    /// `each` for every file named, or for the input when none is.
    pub fn each_file(&mut self, names: &[String], mut each: impl FnMut(&mut Self, &str, Reader) -> io::Result<()>) -> io::Result<()> {
        let input = ["-".to_string()];
        for name in if names.is_empty() { &input } else { names } {
            let result = self.open(name).and_then(|reader| each(self, name, reader));
            self.about(name, result)?;
        }
        Ok(())
    }

    pub fn read(&self, name: &str) -> io::Result<Vec<u8>> {
        let mut bytes = Vec::new();
        self.open(name)?.read_to_end(&mut bytes)?;
        Ok(bytes)
    }

    /// Only a terminal gets colours and columns.
    pub fn tty_size(&self) -> Option<(usize, usize)> {
        match &self.io.out {
            // One that nobody has told a size says 0.
            Output::File(file) => pty::size(file).map(|(cols, rows)| if cols == 0 { (80, 24) } else { (cols, rows) }),
            out => out.terminal().map(|tty| tty.size()),
        }
    }

    pub fn check(&self) -> io::Result<()> {
        self.io.job.check()
    }

    pub fn options(&self, flags: &str, valued: &str) -> io::Result<Options> {
        parse_options(self.args, flags, valued, false)
    }

    /// The same, for a command whose options end at its first operand: what follows may be another command's.
    pub fn leading_options(&self, flags: &str, valued: &str) -> io::Result<Options> {
        parse_options(self.args, flags, valued, true)
    }
}

/// `flags`: letters that stand alone. `valued`: letters with a value, joined or next.
fn parse_options(args: &[String], flags: &str, valued: &str, leading: bool) -> io::Result<Options> {
    let mut options = Options::default();
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        if arg == "--" {
            options.rest.extend(args.by_ref().cloned());
        } else if arg.starts_with("--") {
            return Err(unknown(&format!("no option {arg}")));
        } else if let Some(letters) = arg.strip_prefix('-').filter(|letters| !letters.is_empty()) {
            for (at, letter) in letters.char_indices() {
                if valued.contains(letter) {
                    let joined = &letters[at + letter.len_utf8()..];
                    let value = if joined.is_empty() { args.next().cloned() } else { Some(joined.into()) };
                    options.values.push((letter, value.ok_or_else(|| usage(&format!("-{letter} needs a value")))?));
                    break;
                }
                if !flags.contains(letter) {
                    return Err(unknown(&format!("no option -{letter}")));
                }
                options.flags.push(letter);
            }
        } else {
            options.rest.push(arg.clone());
            if leading {
                options.rest.extend(args.by_ref().cloned());
            }
        }
    }
    Ok(options)
}

#[derive(Default)]
pub struct Options {
    flags: String,
    values: Vec<(char, String)>,
    pub rest: Vec<String>,
}

impl Options {
    pub fn has(&self, letter: char) -> bool {
        self.flags.contains(letter)
    }

    /// The last one counts. Where each does, there is `all`.
    pub fn value(&self, letter: char) -> Option<&str> {
        self.values.iter().rev().find(|(l, _)| *l == letter).map(|(_, value)| value.as_str())
    }

    /// Every value of any of these letters, in the order given.
    pub fn all(&self, letters: &str) -> impl DoubleEndedIterator<Item = (char, &str)> {
        self.values.iter().filter(move |(letter, _)| letters.contains(*letter)).map(|(letter, value)| (*letter, value.as_str()))
    }

    pub fn number(&self, letter: char) -> io::Result<Option<usize>> {
        self.value(letter).map(number).transpose()
    }
}

/// Another command of the same name may know more: `1k`, `0x10`.
pub fn number(text: &str) -> io::Result<usize> {
    text.parse().map_err(|_| unknown(&format!("{text} is not a number")))
}

pub fn usage(text: &str) -> io::Error {
    io::Error::new(ErrorKind::InvalidInput, text.to_string())
}

/// Something that the command in the shell cannot do. It says so before it does anything else.
pub fn unknown(text: &str) -> io::Error {
    io::Error::new(ErrorKind::Unsupported, text.to_string())
}

/// 1.5K, 20M
pub fn human(bytes: u64) -> String {
    let mut size = bytes as f64;
    for unit in ["", "K", "M"] {
        if size < 1024.0 {
            return if unit.is_empty() || size >= 9.95 { format!("{size:.0}{unit}") } else { format!("{size:.1}{unit}") };
        }
        size /= 1024.0;
    }
    format!("{size:.1}G")
}

/// Sleeps; Err when interrupted.
pub fn pause(call: &Call, time: std::time::Duration) -> io::Result<()> {
    call.shell.is_more_than_a_program(call.io);
    call.io.job.sleep(time).map_err(|_| cancelled())
}

fn help(call: &mut Call) -> io::Result<i32> {
    if let Some(name) = call.args.first() {
        let Some(builtin) = find(name) else { return Err(usage(&format!("no command {name} in the shell"))) };
        writeln!(call.out, "{name} {}", builtin.usage)?;
        return Ok(0);
    }
    for (title, group) in GROUPS {
        writeln!(call.out, "\x1b[1m{title}\x1b[0m")?;
        for builtin in group {
            writeln!(call.out, "  {:<10} {}", builtin.name, builtin.usage)?;
        }
    }
    // An image without this file has no terminals to give.
    let programs = if Path::new("/dev/ptmx").exists() {
        "What you start here has a terminal: vi, watch and fx work"
    } else {
        "A program has pipes, not a terminal: full-screen ones do not work"
    };
    writeln!(call.out, "\x1b[1mPrograms\x1b[0m\n  /bin/python3, /apps/vsh/*. {programs}.")?;
    // What only some images have.
    let some = [
        ("bash", "GNU bash: slower, with ^Z, bg, fg and most of what is not here"),
        ("htop", "all processes, and what they use"),
    ];
    for (name, text) in some.iter().filter(|(name, _)| Path::new("/apps/vsh").join(name).exists()) {
        writeln!(call.out, "  {name:<10} {text}")?;
    }
    writeln!(
        call.out,
        "\x1b[1mLanguage\x1b[0m\n  | |& < > >> 2>&1 &> && || ; & ! {{ }} ( ) if while until for case NAME() {{ }}\n  \
         $NAME ${{NAME...}} NAME=( ) $(command) $(( )) (( )) [[ ]] {{a,b}} {{1..9}} * ? [a-z] <<END <<< <(command)\n  \
         Not here: descriptors above 2 for programs, >( ), select, coproc, +( )"
    )?;
    Ok(0)
}

#[cfg(test)]
mod tests;
