//! What scripts are made of: options, arguments, functions, reading lines.

use super::session::{SIGNALS, signal_number};
use super::test::test;
use super::{Builtin, Call, Options, number, usage};
use crate::bytes::{self, decode, encode, from_os};
use crate::parse::escape::{in_quotes, quote};
use crate::program::{NOT_FOUND, NOT_RUNNABLE};
use crate::shell::{self, Leave, Shell, stands_in};
use crate::signals::{self, How};
use crate::pty::Modes;
use crate::streams::{End, Input, Reader, arrives};
use crate::shell::sum;
use crate::shell::variables::{SPACES, Variable};
use std::io::{self, ErrorKind, Read, Write};
use std::path::PathBuf;
use std::time::{Duration, Instant};

pub const BUILTINS: &[Builtin] = &[
    Builtin { name: "set", usage: "[-eufxanC] [-o pipefail] [--] [ARGUMENT]..  options, off with +; arguments", run: set },
    Builtin { name: "shopt", usage: "[-supqo] [NAME]..  on, off, to read again, only the status, as set -o", run: shopt },
    Builtin { name: "shift", usage: "[N]", run: shift },
    Builtin { name: "local", usage: "[-aAilnrux] NAME[=VALUE]..  only in this function", run: declare },
    Builtin { name: "declare", usage: "[-aAilnruxgp] [+ilnux] [NAME[=VALUE]]..  -A: elements with names; -f, -F: functions", run: declare },
    Builtin { name: "typeset", usage: "as declare", run: declare },
    Builtin { name: "readonly", usage: "[-p] NAME[=VALUE]..", run: declare },
    Builtin { name: "return", usage: "[STATUS]", run: leave_function },
    Builtin { name: "caller", usage: "[N]  where the function was called, or the one N further out", run: caller },
    Builtin { name: "eval", usage: "TEXT..  run it", run: eval },
    Builtin { name: "exec", usage: "[-a NAME] COMMAND..  run it, then exit; without one, redirect what follows", run: exec },
    Builtin { name: "command", usage: "[-v|-V] NAME..  not a function; -v tells what it is", run: command },
    Builtin { name: "builtin", usage: "NAME..  the command in the shell", run: builtin },
    Builtin { name: "type", usage: "[-a] [-t|-p|-P] NAME..  what a name is", run: kind },
    Builtin { name: "trap", usage: "[-p] COMMANDS EXIT|ERR|RETURN|DEBUG|SIGNAL..  when the shell ends, a command fails, a function returns, before each command, or for a signal", run: trap },
    Builtin { name: "hash", usage: "[-r] [NAME]..  whether there is such a command", run: hash },
    Builtin { name: "compgen", usage: "[-abcekv] [-A KIND] [-W WORDS] [START]  names there are", run: compgen },
    Builtin { name: "getopts", usage: "LETTERS NAME [ARGUMENT]..", run: getopts },
    Builtin { name: "let", usage: "SUM..", run: arithmetic },
    Builtin { name: "read", usage: "[-r] [-s] [-p PROMPT] [-t SECONDS] [-u DESCRIPTOR] [-d END] [-n COUNT | -N COUNT] [-a ARRAY] [NAME]..", run: read },
    Builtin { name: "mapfile", usage: "[-t] [-n COUNT] [-s SKIPPED] [-O FIRST] [-d END] [-u DESCRIPTOR] [ARRAY]  lines of input into an array", run: mapfile },
    Builtin { name: "readarray", usage: "as mapfile", run: mapfile },
    Builtin { name: "test", usage: "EXPRESSION  -e -f -d -L -s -r -w -x -nt -z -n -v = != -eq -ne -lt -le -gt -ge ! ( )", run: test },
    Builtin { name: "[", usage: "EXPRESSION ]  as test", run: test },
];

/// An error whose text says it all.
fn wrong(what: String) -> io::Error {
    usage(&what)
}

// ---------------------------------------------------------------- options and arguments

fn set(call: &mut Call) -> io::Result<i32> {
    if call.args.is_empty() {
        for name in call.shell.variables.keys() {
            writeln!(call.out, "{}", assignment(call.shell, name))?;
        }
        return Ok(0);
    }
    let mut args = call.args.iter();
    while let Some(arg) = args.next() {
        if arg == "-" {
            call.shell.options.xtrace = false;
            if args.len() > 0 {
                call.shell.arguments.truncate(1);
            }
            break;
        }
        let on = arg.starts_with('-');
        let Some(letters) = arg.strip_prefix(['-', '+']).filter(|letters| !letters.is_empty()) else {
            call.shell.arguments.truncate(1);
            call.shell.arguments.push(arg.clone());
            break;
        };
        if letters == "-" {
            call.shell.arguments.truncate(1);
            break;
        }
        for letter in letters.chars() {
            let done = if letter == 'o' {
                let Some(name) = args.next() else { return list_options(call, on) };
                call.shell.options.name(name, on)
            } else {
                call.shell.options.letter(letter, on)
            };
            done.map_err(wrong)?;
        }
    }
    call.shell.arguments.extend(args.cloned());
    Ok(0)
}

/// `set -o` for people, `set +o` for a shell to read again.
fn list_options(call: &mut Call, for_people: bool) -> io::Result<i32> {
    for name in shell::Options::NAMES {
        let on = call.shell.options.has(name);
        if for_people {
            writeln!(call.out, "{name:<15}\t{}", if on { "on" } else { "off" })?;
        } else {
            writeln!(call.out, "set {}o {name}", if on { '-' } else { '+' })?;
        }
    }
    Ok(0)
}

fn shopt(call: &mut Call) -> io::Result<i32> {
    let options = call.options("suqpo", "")?;
    // -o: those of `set -o`.
    let (of_set, on, changes) = (options.has('o'), options.has('s'), options.has('s') || options.has('u'));
    let is_on = |call: &Call, name: &str| if of_set { call.shell.options.has(name) } else { call.shell.options.is_on(name) };
    let known = if of_set { shell::Options::NAMES.to_vec() } else { shell::Options::known() };
    let mut names: Vec<&str> = options.rest.iter().map(String::as_str).collect();
    if names.is_empty() {
        names = known.iter().copied().filter(|name| !changes || is_on(call, name) == on).collect();
    }
    let mut status = 0;
    for name in names {
        if changes && !options.rest.is_empty() {
            let done = if of_set { call.shell.options.name(name, on) } else { call.shell.options.turn(name, on) };
            if let Err(what) = done {
                call.complain(&what);
                status = 1;
            }
            continue;
        }
        if !known.contains(&name) {
            call.complain(&format!("no option {name}"));
            status = 1;
            continue;
        }
        let is_on = is_on(call, name);
        // Without a name, off is an answer like any other.
        status |= (!is_on && !options.rest.is_empty()) as i32;
        if options.has('p') {
            let (command, sign) = if of_set { ("set", if is_on { "-o" } else { "+o" }) } else { ("shopt", if is_on { "-s" } else { "-u" }) };
            writeln!(call.out, "{command} {sign} {name}")?;
        } else if !options.has('q') {
            writeln!(call.out, "{name:<20}\t{}", if is_on { "on" } else { "off" })?;
        }
    }
    Ok(status)
}

fn shift(call: &mut Call) -> io::Result<i32> {
    let count = call.args.first().map_or(Ok(1), |arg| number(arg))?;
    if count >= call.shell.arguments.len() {
        return Ok(1);
    }
    call.shell.arguments.drain(1..=count);
    Ok(0)
}

fn getopts(call: &mut Call) -> io::Result<i32> {
    let [letters, name, rest @ ..] = call.args else { return Err(usage("needs LETTERS and NAME")) };
    let args = if rest.is_empty() { call.shell.arguments[1..].to_vec() } else { rest.to_vec() };
    let mut at: usize = call.shell.get("OPTIND").and_then(|text| text.parse().ok()).unwrap_or(1).max(1);
    let quiet = letters.starts_with(':');
    let tells = call.shell.get("OPTERR") != Some("0");
    let set = |call: &mut Call, name: &str, value: String| call.shell.assign_to(name, value).map_err(wrong);
    // The status stays 0, so that the loop comes to its `?`.
    let complain = |call: &Call, what: &str| if tells { call.shell.complain(call.io, &format!("getopts: {what}")) };
    let word = args.get(at - 1).filter(|word| word.starts_with('-') && *word != "-");
    let Some(word) = word.filter(|word| *word != "--") else {
        set(call, "OPTIND", (at + word.is_some() as usize).to_string())?;
        set(call, name, "?".into())?;
        return Ok(1);
    };
    let place = call.shell.variables.get("OPTIND").map_or(0, |variable| variable.letter).max(1);
    let letter = word.chars().nth(place).unwrap_or('?');
    let after: String = word.chars().skip(place + 1).collect();
    let mut next = place + 1;
    if after.is_empty() {
        (at, next) = (at + 1, 0);
    }
    let known = letters.trim_start_matches(':').split_once(letter).filter(|_| letter != ':');
    let (mut found, mut value) = (letter, None);
    if known.is_none() {
        found = '?';
        if quiet {
            value = Some(letter.to_string());
        } else {
            complain(call, &format!("no option -{letter}"));
        }
    } else if known.is_some_and(|(_, after)| after.starts_with(':')) {
        value = if after.is_empty() { args.get(at - 1).cloned() } else { Some(after) };
        (at, next) = (at + 1, 0);
        if value.is_none() {
            found = if quiet { ':' } else { '?' };
            if quiet {
                value = Some(letter.to_string());
            } else {
                complain(call, &format!("-{letter} needs a value"));
            }
        }
    }
    set(call, "OPTIND", at.min(args.len() + 1).to_string())?;
    if let Some(variable) = call.shell.variables.get_mut("OPTIND") {
        variable.letter = next;
    }
    set(call, name, found.to_string())?;
    match value {
        Some(value) => set(call, "OPTARG", value)?,
        None => call.shell.unset("OPTARG", None).map_err(wrong)?,
    }
    Ok(0)
}

fn arithmetic(call: &mut Call) -> io::Result<i32> {
    let mut last = 0;
    for text in call.args {
        last = sum::evaluate(text, call.shell).map_err(wrong)?;
    }
    Ok((last == 0) as i32)
}

// ---------------------------------------------------------------- variables

/// `declare`, `typeset`, `local`, `readonly`. Arrays get their values from the shell, after this.
fn declare(call: &mut Call) -> io::Result<i32> {
    let mut args = call.args.iter().peekable();
    // Those after `-`, and those after `+`, which take something away.
    let (mut flags, mut off) = (String::new(), String::new());
    while let Some(arg) = args.next_if(|arg| arg.len() > 1 && arg.starts_with(['-', '+'])) {
        match arg.split_at(1) {
            ("-", "-") => break,
            ("-", letters) => flags += letters,
            (_, letters) => off += letters,
        }
    }
    let known = match call.name {
        "local" => "aAilnruxp",
        "readonly" => "aAp",
        _ => "aAilnruxgpfF",
    };
    if let Some(letter) = flags.chars().find(|letter| !known.contains(*letter)) {
        return Err(usage(&format!("no option -{letter}")));
    }
    if let Some(letter) = off.chars().find(|letter| !"xirnlu".contains(*letter)) {
        return Err(usage(&format!("no option +{letter}")));
    }
    let local = call.name == "local" || (!flags.contains('g') && matches!(call.name, "declare" | "typeset"));
    if call.name == "local" && call.shell.calls.is_empty() {
        return Err(usage("is only for functions"));
    }
    if call.name == "local" && args.peek().is_none() {
        let mut names: Vec<String> = call.shell.calls.last().into_iter().flat_map(|call| call.locals()).map(String::from).collect();
        names.sort();
        for name in names {
            let text = if call.shell.variables.contains_key(&name) { declaration(call.shell, &name) } else { format!("declare -- {name}") };
            writeln!(call.out, "{text}")?;
        }
        return Ok(0);
    }
    if flags.contains(['f', 'F']) {
        return functions(call, &args.cloned().collect::<Vec<_>>(), &flags, &off);
    }
    if flags.contains('p') || args.peek().is_none() {
        // `declare -x` shows what programs get, and `readonly` what cannot be changed.
        let wanted = flags.replace(['g', 'p'], "") + if call.name == "readonly" { "r" } else { "" };
        let of_these = |variable: &Variable| wanted.chars().all(|letter| variable.letters().contains(letter));
        let all: Vec<String> = call.shell.variables.iter().filter(|(_, variable)| of_these(variable)).map(|(name, _)| name.clone()).collect();
        for name in if args.peek().is_none() { all.iter().collect() } else { args.collect::<Vec<_>>() } {
            if call.shell.variables.contains_key(name) {
                writeln!(call.out, "{}", declaration(call.shell, name))?;
            } else {
                call.complain(&format!("{name}: no such variable"));
            }
        }
        return Ok(0);
    }
    for arg in args {
        if arg == "-" && call.name == "local" {
            let options = call.shell.options.clone();
            call.shell.calls.last_mut().unwrap().options.get_or_insert(options);
            continue;
        }
        let (target, value) = arg.split_once('=').map_or((arg.as_str(), None), |(target, value)| (target, Some(value)));
        let (name, append) = target.strip_suffix('+').map_or((target, false), |name| (name, true));
        // What is readonly may still be given to programs, or not.
        let changes = value.is_some() || flags.contains(['a', 'A', 'i']) || off.contains('r') || (local && !call.shell.calls.is_empty());
        let is_local = call.shell.calls.last().is_some_and(|call| call.locals().any(|local| local == name));
        let refers = flags.contains('n');
        if refers && local && !is_local && value == Some(name) && !call.shell.calls.is_empty() {
            // `local -n r=$1` for an r of the caller: without another one, that is what r means here.
            continue;
        }
        // What is new in a function, and what `-n` and `+n` change, is the name itself.
        let itself = refers || off.contains('n') || (local && !is_local && !call.shell.calls.is_empty());
        let (name, element) = if itself { (name.into(), None) } else { call.shell.meant(name).map_err(wrong)? };
        let name = name.as_ref();
        if let Err(what) = call.shell.check(name)
            && (changes || !call.shell.variables.contains_key(name))
        {
            call.complain(&what);
            continue;
        }
        let exported = !off.contains('x') && (flags.contains('x') || call.shell.variables.get(name).is_some_and(|variable| variable.exported));
        if local {
            call.shell.hide(name);
        }
        if flags.contains('A') && call.shell.variables.get(name).is_some_and(|variable| variable.array.is_some() && !variable.named) {
            call.complain(&format!("{name} has numbers already, not names"));
            continue;
        }
        let before = call.shell.element(name, None);
        if value.is_some() || flags.contains(['i', 'l', 'n', 'u', 'x', 'r', 'a', 'A']) || call.name == "readonly" {
            call.shell.variables.entry(name.into()).or_default().integer |= flags.contains('i');
        }
        if refers {
            call.shell.variables.entry(name.into()).and_modify(|variable| (variable.reference, variable.integer, variable.array) = (true, false, None));
        }
        if off.contains('n') && let Some(variable) = call.shell.variables.get_mut(name) {
            variable.reference = false;
        }
        // Before the value, which is text from now on.
        if let Some(variable) = call.shell.variables.get_mut(name) {
            variable.integer &= !off.contains('i');
            variable.upper = match (flags.contains('u'), flags.contains('l')) {
                (true, true) => None,
                (false, false) => variable.upper.filter(|upper| !off.contains(if *upper { 'u' } else { 'l' })),
                (upper, _) => Some(upper),
            };
        }
        if flags.contains(['a', 'A']) && call.shell.variables[name].array.is_none() && value.is_none() {
            call.shell.set_array(name, Vec::new());
            call.shell.variables.get_mut(name).unwrap().named = flags.contains('A');
            // One value is an array of one.
            before.map_or(Ok(()), |before| call.shell.assign(name, None, before)).map_err(wrong)?;
        }
        if let Some(value) = value {
            let value = if append { call.shell.appended(name, None, value.into()) } else { value.into() };
            let assigned = call.shell.assign(name, element, value);
            if assigned.is_err() && refers && let Some(variable) = call.shell.variables.get_mut(name) {
                // It refers to nothing then, and is a variable like any other.
                variable.reference = false;
            }
            assigned.map_err(wrong)?;
        }
        if let Some(variable) = call.shell.variables.get_mut(name) {
            variable.exported = exported || (variable.exported && !off.contains('x'));
            variable.readonly |= call.name == "readonly" || flags.contains('r');
        }
    }
    Ok(0)
}

/// `declare -f` and `-F`: functions as they were written, or their names. With names and `x`, which may be among the
/// letters that are taken `off`, programs get them or not.
pub fn functions(call: &mut Call, names: &[String], flags: &str, off: &str) -> io::Result<i32> {
    let mut status = 0;
    if names.is_empty() {
        for (name, defined) in call.shell.functions.iter().filter(|(_, defined)| defined.exported || !flags.contains('x')) {
            if !flags.contains('F') {
                writeln!(call.out, "{}", defined.function.text)?;
            }
            if flags.contains('F') || defined.exported {
                writeln!(call.out, "declare -f{} {name}", if defined.exported { "x" } else { "" })?;
            }
        }
    }
    for name in names {
        let changes = flags.contains('x') || off.contains('x');
        match call.shell.functions.get_mut(name) {
            Some(defined) if changes => defined.exported = flags.contains('x'),
            Some(_) if flags.contains('F') => writeln!(call.out, "{name}")?,
            Some(defined) => writeln!(call.out, "{}", defined.function.text)?,
            None if changes => call.complain(&format!("{name}: no such function")),
            None => status = 1,
        }
    }
    Ok(status)
}

/// `NAME=value` as the shell reads it back.
fn assignment(shell: &Shell, name: &str) -> String {
    let variable = &shell.variables[name];
    match &variable.array {
        Some(array) => {
            let elements: Vec<String> = array.iter().map(|(key, value)| format!("[{}]={}", quote(&key.to_string()), quote(value))).collect();
            format!("{name}=({})", elements.join(" "))
        }
        None => format!("{name}={}", quote(&variable.value)),
    }
}

/// The variable with all that it is, for a shell to read back.
pub fn declaration(shell: &Shell, name: &str) -> String {
    let letters = shell.variables[name].letters();
    format!("declare -{} {}", if letters.is_empty() { "-" } else { &letters }, assignment(shell, name))
}

// ---------------------------------------------------------------- running

fn leave_function(call: &mut Call) -> io::Result<i32> {
    if call.shell.calls.is_empty() && !call.shell.frames.iter().any(|frame| frame.name == "source") {
        return Err(usage("is only for functions and files that source reads"));
    }
    let status = call.args.first().map_or(Ok(call.shell.status), |arg| arg.parse().map_err(|_| usage(&format!("{arg} is not a number"))))?;
    call.shell.leave = Some(Leave::Return(status & 0xff));
    Ok(status & 0xff)
}

/// The line, and with N also the function, and the file.
fn caller(call: &mut Call) -> io::Result<i32> {
    let mut frames = call.shell.frames.iter().rev().skip(call.args.first().map_or(Ok(0), |arg| number(arg))?);
    match (frames.next(), frames.next()) {
        (Some(called), Some(by)) if !call.args.is_empty() => writeln!(call.out, "{} {} {}", called.line, by.name, by.source)?,
        _ if !call.args.is_empty() => return Ok(1),
        (called, by) => writeln!(call.out, "{} {}", called.map_or(0, |called| called.line), by.map_or("NULL", |by| &by.source))?,
    }
    Ok(0)
}

fn eval(call: &mut Call) -> io::Result<i32> {
    let words = if call.args.first().is_some_and(|arg| arg == "--") { &call.args[1..] } else { call.args };
    Ok(call.shell.include(&words.join(" "), call.io))
}

fn exec(call: &mut Call) -> io::Result<i32> {
    let options = call.leading_options("", "a")?;
    if options.rest.is_empty() {
        return Ok(0);
    }
    // The program takes the shell's place, so nothing is left of its traps.
    let traps = call.shell.traps.clone();
    let traps = std::mem::replace(&mut call.shell.traps, traps);
    call.shell.changed_traps(&call.io.job);
    call.shell.called = options.value('a').map(String::from);
    call.shell.is_the_end();
    let status = call.shell.invoke_own(&options.rest, call.io);
    call.shell.called = None;
    if matches!(status, NOT_RUNNABLE | NOT_FOUND) {
        call.shell.traps = traps;
        call.shell.changed_traps(&call.io.job);
    } else {
        call.shell.traps.umask = traps.umask;
    }
    call.shell.leave = Some(Leave::Exit(status));
    Ok(status)
}

fn builtin(call: &mut Call) -> io::Result<i32> {
    let Some(name) = call.args.first() else { return Ok(0) };
    if super::find(name).is_none() {
        return Err(usage(&format!("{name} is not in the shell")));
    }
    Ok(call.shell.invoke_own(call.args, call.io))
}

fn command(call: &mut Call) -> io::Result<i32> {
    let options = call.leading_options("pvV", "")?;
    if !options.has('v') && !options.has('V') {
        return if options.rest.is_empty() { Ok(0) } else { Ok(call.shell.invoke_own(&options.rest, call.io)) };
    }
    let mut status = 1;
    for name in &options.rest {
        let Some(found) = look(call, name).into_iter().next() else {
            if options.has('V') {
                call.complain(&format!("{name}: not found"));
            }
            continue;
        };
        status = 0;
        match found {
            _ if options.has('V') => writeln!(call.out, "{name} is {}", found.description())?,
            Found::Alias(text) => writeln!(call.out, "alias {name}={}", in_quotes(&text))?,
            Found::Program(path) => writeln!(call.out, "{}", from_os(path))?,
            _ => writeln!(call.out, "{name}")?,
        }
    }
    Ok(status)
}

enum Found {
    Alias(String),
    Keyword,
    Function,
    Builtin,
    Program(PathBuf),
}

impl Found {
    fn description(&self) -> String {
        match self {
            Found::Alias(text) => format!("an alias for {text}"),
            Found::Keyword => "a word of the shell's language".into(),
            Found::Function => "a function".into(),
            Found::Builtin => "in the shell".into(),
            Found::Program(path) => from_os(path),
        }
    }
}

const KEYWORDS: [&str; 19] =
    ["if", "then", "elif", "else", "fi", "for", "in", "while", "until", "do", "done", "case", "esac", "function", "time", "{", "}", "!", "[["];

/// What the name runs, then what it would run without that.
fn look(call: &Call, name: &str) -> Vec<Found> {
    let mut found = Vec::from_iter(call.shell.known_aliases().get(name).map(|text| Found::Alias(text.clone())));
    found.extend(KEYWORDS.contains(&name).then_some(Found::Keyword));
    found.extend(call.shell.functions.contains_key(name).then_some(Found::Function));
    // Of the others here a script asks for the file: `[ -x "$(command -v sort)" ]`.
    found.extend((super::is_of_the_shell(stands_in(name)) || super::is_of_the_phone(name)).then_some(Found::Builtin));
    found.extend(super::program(call.shell, name).map(Found::Program));
    found
}

fn kind(call: &mut Call) -> io::Result<i32> {
    let options = call.options("tpPa", "")?;
    let mut status = 0;
    for name in &options.rest {
        let mut found = if options.has('P') { Vec::from_iter(super::program(call.shell, name).map(Found::Program)) } else { look(call, name) };
        if found.is_empty() {
            status = 1;
            if options.flags.chars().all(|letter| letter == 'a') {
                call.complain(&format!("{name}: not found"));
            }
        }
        if !options.has('a') {
            found.truncate(1);
        }
        for found in found {
            if options.has('t') {
                let kind = match found {
                    Found::Alias(_) => "alias",
                    Found::Keyword => "keyword",
                    Found::Function => "function",
                    Found::Builtin => "builtin",
                    Found::Program(_) => "file",
                };
                writeln!(call.out, "{kind}")?;
            } else if options.has('p') || options.has('P') {
                if let Found::Program(path) = found {
                    writeln!(call.out, "{}", from_os(path))?;
                }
            } else {
                writeln!(call.out, "{name} is {}", found.description())?;
            }
        }
    }
    Ok(status)
}

fn trap(call: &mut Call) -> io::Result<i32> {
    let args = if call.args.first().is_some_and(|arg| arg == "--") { &call.args[1..] } else { call.args };
    let Some((first, rest)) = args.split_first().filter(|(first, _)| *first != "-p") else {
        let same = |asked: &String, name: &str| {
            let (asked, name) = (asked.to_ascii_uppercase(), name.trim_start_matches("SIG"));
            asked.trim_start_matches("SIG") == name || (asked == "0" && name == "EXIT") || signal_number(name).is_some_and(|number| asked == number.to_string())
        };
        for (name, commands) in call.shell.traps.list() {
            if args.len() < 2 || args[1..].iter().any(|asked| same(asked, &name)) {
                writeln!(call.out, "trap -- {} {name}", in_quotes(&commands))?;
            }
        }
        return Ok(0);
    };
    if first.len() > 1 && first.starts_with('-') && args.len() == call.args.len() {
        return Err(usage(&format!("no option {first}")));
    }
    // `trap EXIT` is `trap - EXIT`, and `trap 0 2` too.
    let resets = rest.is_empty() || first.parse::<u32>().is_ok();
    let (commands, names) = if resets { (None, args) } else { (Some(first.clone()).filter(|commands| commands != "-"), rest) };
    call.shell.traps.outer.clear();
    for name in names {
        match name.to_ascii_uppercase().trim_start_matches("SIG") {
            "EXIT" | "0" => call.shell.traps.exit = commands.clone(),
            "ERR" => call.shell.traps.error = commands.clone(),
            "RETURN" => call.shell.traps.returned = commands.clone(),
            "DEBUG" => call.shell.traps.debug = commands.clone(),
            signal => match signal_number(signal) {
                None => call.complain(&format!("no signal {name}")),
                // Nobody can take the first two, and a shell without groups of processes has no use for the others.
                Some(libc::SIGKILL | libc::SIGSTOP | libc::SIGTSTP | libc::SIGCONT | libc::SIGCHLD | libc::SIGWINCH) => {}
                Some(signal) => trap_signal(call.shell, signal, commands.clone()),
            },
        }
    }
    call.shell.changed_traps(&call.io.job);
    Ok(0)
}

fn trap_signal(shell: &mut Shell, signal: i32, commands: Option<String>) {
    if shell.is_the_process() {
        signals::when(signal, commands.as_ref().map_or(How::Usual, |commands| if commands.is_empty() { How::Ignored } else { How::Told }));
    }
    match commands {
        Some(commands) => drop(shell.traps.signals.insert(signal, commands)),
        None => drop(shell.traps.signals.remove(&signal)),
    }
}

/// Nothing is kept here that would have to be forgotten.
fn hash(call: &mut Call) -> io::Result<i32> {
    let options = call.options("rdlt", "p")?;
    for name in &options.rest {
        let found = look(call, name).into_iter().find(|found| matches!(found, Found::Program(_) | Found::Builtin | Found::Function));
        match found {
            Some(Found::Program(path)) if options.has('t') => writeln!(call.out, "{}", from_os(path))?,
            Some(_) => {}
            None => call.complain(&format!("{name}: not found")),
        }
    }
    Ok(0)
}

fn compgen(call: &mut Call) -> io::Result<i32> {
    let options = call.options("abcekv", "AW")?;
    let start = options.rest.first().map_or("", String::as_str);
    let kinds: Vec<&str> = options.all("A").map(|(_, kind)| kind).collect();
    let known = ["alias", "arrayvar", "builtin", "command", "export", "function", "keyword", "setopt", "shopt", "signal", "variable"];
    if let Some(kind) = kinds.iter().find(|kind| !known.contains(kind)) {
        return Err(usage(&format!("no kind {kind}")));
    }
    let wanted = |letter, kind| options.has(letter) || kinds.contains(&kind);
    let commands = wanted('c', "command");
    let mut names: Vec<String> = Vec::new();
    if commands || wanted('a', "alias") {
        names.extend(call.shell.aliases.keys().cloned());
    }
    if commands || kinds.contains(&"function") {
        names.extend(call.shell.functions.keys().cloned());
    }
    if commands || wanted('b', "builtin") {
        names.extend(super::names().map(String::from));
    }
    if commands || wanted('k', "keyword") {
        names.extend(KEYWORDS.map(String::from));
    }
    if wanted('v', "variable") {
        names.extend(call.shell.names().into_iter().map(String::from));
    }
    let variables = |of_these: fn(&Variable) -> bool| call.shell.variables.iter().filter(move |(_, variable)| of_these(variable)).map(|(name, _)| name.clone());
    if wanted('e', "export") {
        names.extend(variables(|variable| variable.exported));
    }
    if kinds.contains(&"arrayvar") {
        names.extend(variables(|variable| variable.array.is_some()));
    }
    if kinds.contains(&"setopt") {
        names.extend(shell::Options::NAMES.map(String::from));
    }
    if kinds.contains(&"shopt") {
        names.extend(shell::Options::known().into_iter().map(String::from));
    }
    if kinds.contains(&"signal") {
        names.extend(SIGNALS.map(|(name, _)| format!("SIG{name}")));
    }
    names.extend(options.value('W').unwrap_or_default().split_whitespace().map(String::from));
    names.retain(|name| name.starts_with(start));
    for name in &names {
        writeln!(call.out, "{name}")?;
    }
    Ok(names.is_empty() as i32)
}

// ---------------------------------------------------------------- reading

/// The input, or what `-u` says.
fn input(call: &Call, options: &Options) -> io::Result<Reader> {
    let Some(number) = options.value('u') else { return Ok(call.input()) };
    match call.io.get(number.parse().map_err(|_| usage(&format!("{number} is no descriptor")))?) {
        Ok(End::Input(input)) => Ok(call.reader(input)),
        _ => Err(usage(&format!("{number} cannot be read"))),
    }
}

/// Whether what is typed there is shown.
fn set_echo(input: &Input, on: bool) {
    match input {
        Input::Tty(tty) => tty.set_echo(on),
        Input::File(file) => {
            if let Some(mut modes) = Modes::of(file) {
                if on { modes.0.c_lflag |= libc::ECHO } else { modes.0.c_lflag &= !libc::ECHO }
                let _ = modes.set(file);
            }
        }
        Input::Empty => {}
    }
}

/// What bash ends with when `-t` is over.
const LATE: i32 = 128 + libc::SIGALRM;

fn read(call: &mut Call) -> io::Result<i32> {
    let options = call.options("rse", "pdnNatu")?;
    // `-N` takes so many characters, whatever they are: nothing ends or separates them.
    let exact = options.number('N')?;
    let end = options.value('d').map_or(b'\n', |text| encode(text).first().copied().unwrap_or(0));
    let most = exact.or(options.number('n')?).unwrap_or(usize::MAX);
    if let Some(prompt) = options.value('p')
        && call.io.input.is_terminal()
    {
        call.io.err.write(&encode(prompt), None)?;
    }
    let mut from = input(call, &options)?;
    from.at_once = true;
    if let Some(seconds) = options.value('t') {
        let time = seconds.parse().ok().and_then(|seconds| Duration::try_from_secs_f64(seconds).ok());
        let time = time.ok_or_else(|| usage(&format!("{seconds} is not a number of seconds")))?;
        if time.is_zero() {
            // Only whether there is something to read.
            let ready = match &from.from {
                Input::Empty => true,
                Input::Tty(tty) => tty.is_ready(),
                Input::File(file) => arrives(file, Instant::now()),
            };
            return Ok(!ready as i32);
        }
        from.until = Some(Instant::now() + time);
    }
    let hidden = options.has('s').then(|| from.from.clone());
    hidden.iter().for_each(|input| set_echo(input, false));
    // A trap runs meanwhile, and what follows it is still read.
    let next = |byte: &mut [u8]| loop {
        match from.read(byte) {
            Err(_) if call.io.job.is_cancelled() && call.io.job.ended_by().is_none() => {
                if call.shell.stops(call.io) {
                    break Ok(0);
                }
            }
            result => break result,
        }
    };
    let result = read_line(next, end, most, exact.is_some(), !options.has('r'));
    hidden.iter().for_each(|input| set_echo(input, true));
    let (line, ended) = match result {
        Err(error) if error.kind() == ErrorKind::TimedOut => return Ok(LATE),
        result => result?,
    };
    let separators = if exact.is_some() { String::new() } else { call.shell.get("IFS").unwrap_or(SPACES).to_string() };
    let assign = |call: &mut Call, name: &str, value: String| call.shell.assign_to(name, value).map_err(wrong);
    if let Some(name) = options.value('a') {
        let (mut values, mut rest) = (Vec::new(), line.as_slice());
        while let Some((value, after)) = cut(rest, &separators) {
            values.push(value);
            rest = after;
        }
        call.shell.assign_array(name, values).map_err(wrong)?;
    } else if let Some((last, names)) = options.rest.split_last() {
        let mut rest = line.as_slice();
        for name in names {
            let (value, after) = cut(rest, &separators).unwrap_or_default();
            assign(call, name, value)?;
            rest = after;
        }
        // The last gets all that is left, unless that is one value with a separator after it.
        let value = match cut(rest, &separators) {
            Some((value, [])) => value,
            _ => {
                let blank = |&(c, kept): &(char, bool)| !kept && c.is_ascii_whitespace() && separators.contains(c);
                let start = rest.iter().position(|c| !blank(c)).unwrap_or(rest.len());
                let end = rest.iter().rposition(|c| !blank(c)).map_or(start, |at| at + 1);
                rest[start..end].iter().map(|(c, _)| c).collect()
            }
        };
        assign(call, last, value)?;
    } else {
        assign(call, "REPLY", line.iter().map(|(c, _)| c).collect())?;
    }
    Ok(!ended as i32)
}

/// Characters, each with whether a `\` before it keeps it from being a separator.
type Line = Vec<(char, bool)>;

/// The line, and whether its end was there. Byte by byte: what follows it is for whoever reads next.
fn read_line(mut next: impl FnMut(&mut [u8]) -> io::Result<usize>, end: u8, most: usize, exact: bool, escapes: bool) -> io::Result<(Line, bool)> {
    let (mut bytes, mut kept, mut escaped, mut count, mut byte) = (Vec::new(), Vec::new(), false, 0, [0]);
    let mut ended = most == 0;
    // Bytes that the last character has yet to get.
    let mut missing = 0;
    while !ended && next(&mut byte)? > 0 {
        // No program could be given a zero.
        if byte[0] == 0 && (end != 0 || exact) {
            continue;
        }
        if escaped {
            escaped = false;
            if byte[0] == b'\n' {
                continue;
            }
            kept.push(bytes.len());
        } else if escapes && byte[0] == b'\\' {
            escaped = true;
            continue;
        } else if byte[0] == end && !exact {
            ended = true;
            continue;
        }
        bytes.push(byte[0]);
        missing = match byte[0] {
            0x80..=0xbf if missing > 0 => missing - 1,
            0xc2..=0xdf => 1,
            0xe0..=0xef => 2,
            0xf0..=0xf4 => 3,
            _ => 0,
        };
        count += (missing == 0) as usize;
        ended = count == most;
    }
    let mut at = 0;
    let marked = |c: char| {
        let start = at;
        at += if bytes::byte(c).is_some() { 1 } else { c.len_utf8() };
        (c, kept.contains(&start))
    };
    Ok((decode(&bytes).chars().map(marked).collect(), ended))
}

/// The first value of a line, and what comes after its separator.
fn cut<'a>(line: &'a [(char, bool)], separators: &str) -> Option<(String, &'a [(char, bool)])> {
    let separates = |&(c, kept): &(char, bool)| !kept && separators.contains(c);
    let blank = |c: &(char, bool)| separates(c) && c.0.is_ascii_whitespace();
    let blanks = |line: &[(char, bool)]| line.iter().take_while(|c| blank(c)).count();
    let line = &line[blanks(line)..];
    if line.is_empty() {
        return None;
    }
    let end = line.iter().position(separates).unwrap_or(line.len());
    let mut after = end + blanks(&line[end..]);
    // One separator that is no blank belongs to the gap, with the blanks around it.
    if line.get(after).is_some_and(separates) {
        after += 1;
        after += blanks(&line[after..]);
    }
    Some((line[..end].iter().map(|(c, _)| c).collect(), &line[after..]))
}

fn mapfile(call: &mut Call) -> io::Result<i32> {
    let options = call.options("t", "dunsO")?;
    let end = options.value('d').map_or('\n', |text| text.chars().next().unwrap_or('\0'));
    let (most, skipped, first) = (options.number('n')?.unwrap_or(0), options.number('s')?.unwrap_or(0), options.number('O')?);
    let mut bytes = Vec::new();
    let mut from = input(call, &options)?;
    if most == 0 {
        from.read_to_end(&mut bytes)?;
    }
    // What follows so many lines is for whoever reads next.
    let (mut left, mut byte) = (if most > 0 { most.saturating_add(skipped) } else { 0 }, [0]);
    while left > 0 && from.read(&mut byte)? > 0 {
        bytes.push(byte[0]);
        left -= (char::from(byte[0]) == end) as usize;
    }
    let text = decode(&bytes);
    let lines = text.split_inclusive(end).skip(skipped);
    let lines = lines.map(|line| if options.has('t') { line.strip_suffix(end).unwrap_or(line) } else { line }.replace('\0', ""));
    let name = options.rest.first().map_or("MAPFILE", String::as_str);
    let done = match first {
        None => call.shell.assign_array(name, lines.collect()),
        // The other elements stay.
        Some(first) => {
            let elements = lines.enumerate().map(|(at, line)| (Some(first.saturating_add(at).to_string()), line)).collect();
            let (name, _) = call.shell.meant(name).map_err(wrong)?;
            call.shell.check(&name).and_then(|()| call.shell.set_elements(&name, true, elements))
        }
    };
    done.map_err(wrong)?;
    Ok(0)
}
