//! The shell itself: folders, variables, jobs, time.

use super::printf::{echo, printf};
use super::script::{declaration, functions};
use super::stty::{stty, terminal};
use super::{Builtin, Call, help, number, pause, unknown, usage};
use crate::bytes::{self, decode, encode, from_os};
use crate::phone;
use crate::pty::{self, Modes};
use crate::pane::ending;
use crate::parse::escape::in_quotes;
use crate::job::{Job, Process, cancelled, known};
use crate::shell::{Background, Frame, Leave, Shell, stands_in, why};
use crate::signals;
use crate::standalone::{Request, Source};
use crate::streams::Input;
use crate::tty::RESET_MODES;
use std::ffi::CString;
use std::io::{self, IsTerminal, Write};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const BUILTINS: &[Builtin] = &[
    Builtin { name: "help", usage: "[COMMAND]  this list", run: help },
    Builtin { name: "cd", usage: "[FOLDER | -]  change the folder", run: cd },
    Builtin { name: "pwd", usage: " the folder", run: pwd },
    Builtin { name: "pushd", usage: "[FOLDER | +N | -N]  change the folder, and keep this one for popd", run: pushd },
    Builtin { name: "popd", usage: "[+N | -N]  back to the folder before pushd", run: popd },
    Builtin { name: "dirs", usage: "[-clpv] [+N | -N]  the folders that pushd keeps", run: dirs },
    Builtin { name: "echo", usage: "[-n] [-e] [TEXT]..", run: echo },
    Builtin { name: "printf", usage: "[-v NAME] FORMAT [VALUE]..  %s %b %q %c %d %x %o %f %e %g %%", run: printf },
    Builtin { name: "env", usage: "[-i] [-u NAME] [-0] [NAME=VALUE].. [COMMAND]", run: env },
    Builtin { name: "export", usage: "[-n] [-p] [-f] [NAME[=VALUE]]..  give a variable to programs, or with -f a function", run: export },
    Builtin { name: "unset", usage: "[-f|-n] NAME..", run: unset },
    Builtin { name: "umask", usage: "[-Sp] [MODE]  what new files do not allow, as 022 or u=rwx,go=rx", run: umask },
    Builtin { name: "alias", usage: "[-p] [NAME='COMMAND']..", run: alias },
    Builtin { name: "unalias", usage: "[-a] NAME..", run: unalias },
    Builtin { name: "history", usage: "[-c | N]  lines typed before; -c forgets them", run: history },
    Builtin { name: "sh", usage: "[-euxfn] [-o NAME] [FILE [ARGUMENT].. | -c COMMAND | -s]  run a script, or what the input holds", run: sh },
    Builtin { name: "source", usage: "FILE [ARGUMENT]..  run a script in this shell", run: source },
    Builtin { name: ".", usage: "as source", run: source },
    Builtin { name: "which", usage: "NAME..  what a name runs", run: which },
    Builtin { name: "true", usage: "", run: |_| Ok(0) },
    Builtin { name: "false", usage: "", run: |_| Ok(1) },
    Builtin { name: ":", usage: "", run: |_| Ok(0) },
    Builtin { name: "sleep", usage: "SECONDS", run: sleep },
    Builtin { name: "date", usage: "[-u] [+FORMAT]", run: date },
    Builtin { name: "uname", usage: "[-a]", run: uname },
    Builtin { name: "hostname", usage: "[-s]", run: hostname },
    Builtin { name: "uptime", usage: "[-p]", run: uptime },
    Builtin { name: "id", usage: "[-u | -g]", run: id },
    Builtin { name: "tty", usage: "[-s]  whether somebody types what it would read", run: tty },
    Builtin { name: "stty", usage: "[-a | -g | size | sane | raw | cooked | [-]echo | rows N | cols N | intr KEY ..]  what the terminal of programs does", run: stty },
    Builtin { name: "jobs", usage: "[-p] [-r | -s] [%JOB]..  commands started with &; $! is the last", run: jobs },
    Builtin { name: "wait", usage: "[-n] [-p NAME] [%JOB | PID]..  until they end; -n: until one does", run: wait },
    Builtin { name: "disown", usage: "[-h] [-a | -r | %JOB | PID]..  jobs that do not end with the pane", run: disown },
    Builtin { name: "kill", usage: "[-SIGNAL | -s SIGNAL] PID | %JOB ..  0: this script and its jobs; -l: the signals", run: kill },
    Builtin { name: "times", usage: " what the shell and its programs took of the processor", run: times },
    Builtin { name: "ulimit", usage: "[-HS] [-a | -LETTER] [LIMIT]  the phone has no limits to set", run: ulimit },
    Builtin { name: "bind", usage: " accepted, and does nothing", run: |_| Ok(0) },
    Builtin { name: "complete", usage: " likewise", run: |_| Ok(0) },
    Builtin { name: "compopt", usage: " likewise", run: |_| Ok(0) },
    Builtin { name: "break", usage: "[N]", run: |call| leave(call, Leave::Break) },
    Builtin { name: "continue", usage: "[N]", run: |call| leave(call, Leave::Continue) },
    Builtin { name: "exit", usage: "[STATUS]", run: exit },
    Builtin { name: "clear", usage: "", run: clear },
    Builtin { name: "reset", usage: " clear, and undo what a program left on: no cursor, mouse reports, colours", run: reset },
];

fn cd(call: &mut Call) -> io::Result<i32> {
    // There are no links here that these could be about.
    let mut folders = call.args.iter().skip_while(|arg| matches!(arg.as_str(), "-P" | "-L" | "--"));
    let to = folders.next();
    if folders.next().is_some() {
        return Err(usage("goes to one folder"));
    }
    let back = to.is_some_and(|arg| arg == "-");
    let to = match to {
        Some(_) if back => call.shell.get("OLDPWD").ok_or_else(|| usage("no folder before this one"))?,
        Some(name) => name,
        None => call.shell.get("HOME").unwrap_or("/"),
    };
    let to = if to.is_empty() { ".".into() } else { to.to_string() };
    go(call.shell, &to)?;
    if back {
        writeln!(call.out, "{}", call.shell.cwd)?;
    }
    Ok(0)
}

/// Changes the folder. What it was until now.
fn go(shell: &mut Shell, to: &str) -> io::Result<String> {
    let path = shell.path(to);
    if let Err(error) = path.read_dir() {
        return Err(io::Error::other(format!("{to}: {}", why(&error))));
    }
    let path = from_os(path);
    let before = std::mem::replace(&mut shell.cwd, path.clone());
    shell.export("OLDPWD", before.clone());
    shell.export("PWD", path);
    Ok(before)
}

/// `+N` or `-N` of so many, counted from the first or the last. None when it is something else.
fn place(text: &str, count: usize) -> io::Result<Option<usize>> {
    let digits = text.strip_prefix(['+', '-']).filter(|digits| !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()));
    let Some(digits) = digits else { return Ok(None) };
    let place = number(digits)?;
    let place = if text.starts_with('-') { (count - 1).checked_sub(place) } else { Some(place) };
    place.filter(|place| *place < count).map(Some).ok_or_else(|| usage(&format!("{text}: there are {count} folders")))
}

fn pushd(call: &mut Call) -> io::Result<i32> {
    let count = call.shell.folders.len() + 1;
    let nowhere = || usage("no other folder");
    let folder = call.args.iter().find(|arg| *arg != "--");
    let place = folder.map_or(Ok(Some(1)), |folder| place(folder, count))?;
    match (folder, place) {
        (Some(folder), None) => {
            let before = go(call.shell, folder)?;
            call.shell.folders.insert(0, before);
        }
        (None, _) if count == 1 => return Err(nowhere()),
        // Two change places; with a number all turn.
        (folder, place) => {
            let mut all = [std::slice::from_ref(&call.shell.cwd), &call.shell.folders].concat();
            if folder.is_none() { all.swap(0, 1) } else { all.rotate_left(place.unwrap_or(0)) }
            go(call.shell, &all[0])?;
            call.shell.folders = all.split_off(1);
        }
    }
    show_folders(call, false, " ")
}

fn popd(call: &mut Call) -> io::Result<i32> {
    let count = call.shell.folders.len() + 1;
    if count == 1 {
        return Err(usage("no other folder"));
    }
    let place = match call.args.first() {
        Some(arg) => place(arg, count)?.ok_or_else(|| usage("takes +N or -N"))?,
        None => 0,
    };
    if place == 0 {
        let to = call.shell.folders[0].clone();
        go(call.shell, &to)?;
    }
    call.shell.folders.remove(place.max(1) - 1);
    show_folders(call, false, " ")
}

fn dirs(call: &mut Call) -> io::Result<i32> {
    let count = call.shell.folders.len() + 1;
    if let Some(place) = call.args.first().map_or(Ok(None), |arg| place(arg, count))? {
        let folder = if place == 0 { &call.shell.cwd } else { &call.shell.folders[place - 1] };
        writeln!(call.out, "{}", from_home(call.shell, folder))?;
        return Ok(0);
    }
    let options = call.options("clpv", "")?;
    if options.has('c') {
        call.shell.folders.clear();
        return Ok(0);
    }
    if options.has('v') {
        let all = std::iter::once(&call.shell.cwd).chain(&call.shell.folders);
        for (number, folder) in all.enumerate() {
            let folder = if options.has('l') { folder.clone() } else { from_home(call.shell, folder) };
            writeln!(call.out, "{number:>2}  {folder}")?;
        }
        return Ok(0);
    }
    show_folders(call, options.has('l'), if options.has('p') { "\n" } else { " " })
}

fn show_folders(call: &mut Call, long: bool, between: &str) -> io::Result<i32> {
    let all = std::iter::once(&call.shell.cwd).chain(&call.shell.folders);
    let all: Vec<String> = all.map(|folder| if long { folder.clone() } else { from_home(call.shell, folder) }).collect();
    writeln!(call.out, "{}", all.join(between))?;
    Ok(0)
}

fn from_home(shell: &Shell, folder: &str) -> String {
    let rest = shell.get("HOME").filter(|home| *home != "/").and_then(|home| folder.strip_prefix(home));
    rest.filter(|rest| rest.is_empty() || rest.starts_with('/')).map_or(folder.into(), |rest| format!("~{rest}"))
}

fn pwd(call: &mut Call) -> io::Result<i32> {
    call.options("LP", "")?;
    writeln!(call.out, "{}", call.shell.cwd)?;
    Ok(0)
}

fn env(call: &mut Call) -> io::Result<i32> {
    let mut shell = call.shell.subshell();
    let (mut args, mut end) = (call.args, '\n');
    while let [arg, rest @ ..] = args {
        args = rest;
        match arg.as_str() {
            "-0" | "--null" => end = '\0',
            "-" | "-i" | "--ignore-environment" => {
                shell.variables.values_mut().for_each(|variable| variable.exported = false);
                shell.functions.clear();
            }
            "-u" => {
                let (name, rest) = rest.split_first().ok_or_else(|| usage("-u needs a name"))?;
                shell.variables.remove(name);
                args = rest;
            }
            "--" => {}
            flag if flag.starts_with('-') => return Err(unknown(&format!("no option {flag}"))),
            arg => match arg.split_once('=') {
                Some((name, value)) => shell.export(name, value.into()),
                None => {
                    call.out.flush()?;
                    let command = &call.args[call.args.len() - rest.len() - 1..];
                    if super::find(stands_in(arg)).is_none() && call.shell.ends_here(call.io) {
                        shell.become_program(command, call.io);
                    }
                    return Ok(shell.invoke_command(command, call.io));
                }
            },
        }
    }
    show_exported(&shell, end, &mut call.out)
}

fn show_exported(shell: &Shell, end: char, out: &mut impl Write) -> io::Result<i32> {
    for (name, value) in shell.environment() {
        write!(out, "{name}={value}{end}")?;
    }
    Ok(0)
}

fn export(call: &mut Call) -> io::Result<i32> {
    let options = call.options("npf", "")?;
    if options.has('f') {
        return functions(call, &options.rest, if options.has('n') { "" } else { "x" }, if options.has('n') { "x" } else { "" });
    }
    for arg in &options.rest {
        let (name, value) = arg.split_once('=').map_or((arg.as_str(), None), |(name, value)| (name, Some(value.to_string())));
        let (name, append) = name.strip_suffix('+').map_or((name, false), |name| (name, true));
        let name = call.shell.meant(name).map_err(|what| usage(&what))?.0;
        let name = name.as_ref();
        if value.is_none() && !call.shell.variables.contains_key(name) {
            // Once it has a value, programs get it.
            call.shell.check(name).map_err(|what| usage(&what))?;
            if options.has('n') { call.shell.promised.remove(name) } else { call.shell.promised.insert(name.into()) };
        } else if value.is_some() {
            let value = value.unwrap_or_default();
            let value = if append { call.shell.appended(name, None, value) } else { value };
            call.shell.assign(name, None, value).map_err(|what| usage(&what))?;
        }
        if let Some(variable) = call.shell.variables.get_mut(name) {
            variable.exported = !options.has('n');
        }
    }
    if options.rest.is_empty() {
        // To be read back, unlike what env prints.
        for (name, _) in call.shell.variables.iter().filter(|(_, variable)| variable.exported) {
            writeln!(call.out, "{}", declaration(call.shell, name))?;
        }
    }
    Ok(0)
}

fn unset(call: &mut Call) -> io::Result<i32> {
    let options = call.options("vfn", "")?;
    for name in &options.rest {
        if options.has('f') || (!options.has('v') && !options.has('n') && !call.shell.variables.contains_key(name) && call.shell.functions.contains_key(name)) {
            call.shell.functions.remove(name);
            continue;
        }
        // -n: not what it refers to.
        let result = if options.has('n') { call.shell.unset(name, None) } else { call.shell.unset_meant(name) };
        if let Err(what) = result {
            call.complain(&what);
        }
    }
    Ok(0)
}

/// Of the whole process: the phone keeps no other.
fn umask(call: &mut Call) -> io::Result<i32> {
    let options = call.options("Sp", "")?;
    let before = unsafe { libc::umask(0o22) };
    unsafe { libc::umask(before) };
    let mut mask = before as u32;
    if let Some(mode) = options.rest.first() {
        let number = mode.starts_with(|c: char| c.is_ascii_digit());
        let wanted = if number { u32::from_str_radix(mode, 8).ok().filter(|mode| *mode <= 0o777) } else { symbolic_mask(mode, mask) };
        mask = wanted.ok_or_else(|| usage(&format!("{mode} is not a mode such as 022 or u=rwx,go=rx")))?;
        unsafe { libc::umask(mask as libc::mode_t) };
        call.shell.traps.umask.get_or_insert(before);
        if !options.has('S') {
            return Ok(0);
        }
    }
    let start = if options.has('p') { "umask " } else { "" };
    if options.has('S') {
        let allowed = |shift: u32| "rwx".chars().zip([4, 2, 1]).filter(|(_, bit)| mask >> shift & bit == 0).map(|(letter, _)| letter).collect::<String>();
        writeln!(call.out, "{}u={},g={},o={}", start.replace(' ', " -S "), allowed(6), allowed(3), allowed(0))?;
    } else {
        writeln!(call.out, "{start}{mask:04o}")?;
    }
    Ok(0)
}

/// `u=rwx,g-w` says what is allowed, the mask what is not.
fn symbolic_mask(text: &str, mask: u32) -> Option<u32> {
    let mut allowed = !mask & 0o777;
    for clause in text.split(',') {
        let mut rest = clause.trim_start_matches(['u', 'g', 'o', 'a']);
        let who = &clause[..clause.len() - rest.len()];
        let of_these = |all: &str| who.is_empty() || who.contains(|c| all.contains(c));
        let whose = [("ua", 0o700), ("ga", 0o070), ("oa", 0o007)].into_iter().filter(|(all, _)| of_these(all)).fold(0, |sum, (_, bits)| sum | bits);
        if rest.is_empty() {
            return None;
        }
        while let Some(after) = rest.strip_prefix(['+', '-', '=']) {
            let (letters, next) = after.split_at(after.find(['+', '-', '=']).unwrap_or(after.len()));
            let mut bits = 0;
            for letter in letters.chars() {
                bits |= match letter {
                    'r' => 0o444,
                    'w' => 0o222,
                    'x' => 0o111,
                    'X' if allowed & 0o111 != 0 => 0o111,
                    'X' | 's' | 't' => 0,
                    'u' => (allowed >> 6) * 0o111,
                    'g' => (allowed >> 3 & 7) * 0o111,
                    'o' => (allowed & 7) * 0o111,
                    _ => return None,
                };
            }
            allowed = match rest.as_bytes()[0] {
                b'+' => allowed | bits & whose,
                b'-' => allowed & !(bits & whose),
                _ => allowed & !whose | bits & whose,
            };
            rest = next;
        }
        if !rest.is_empty() {
            return None;
        }
    }
    Some(!allowed & 0o777)
}

fn alias(call: &mut Call) -> io::Result<i32> {
    let options = call.options("p", "")?;
    for arg in &options.rest {
        match arg.split_once('=') {
            // It would be read as something else, also from what this prints.
            Some((name, _)) if name.is_empty() || name.contains(|c: char| c.is_whitespace() || "$`'\"\\/;&|()<>".contains(c)) => {
                call.complain(&format!("{name} is not a name"));
            }
            Some((name, value)) => drop(call.shell.aliases.insert(name.into(), value.into())),
            None => match call.shell.aliases.get(arg) {
                Some(value) => writeln!(call.out, "{}", alias_text(arg, value))?,
                None => call.complain(&format!("{arg}: no such alias")),
            },
        }
    }
    if options.rest.is_empty() {
        for (name, value) in &call.shell.aliases {
            writeln!(call.out, "{}", alias_text(name, value))?;
        }
    }
    Ok(0)
}

fn alias_text(name: &str, value: &str) -> String {
    format!("alias {}{name}={}", if name.starts_with('-') { "-- " } else { "" }, in_quotes(value))
}

fn unalias(call: &mut Call) -> io::Result<i32> {
    let options = call.options("a", "")?;
    if options.has('a') {
        call.shell.aliases.clear();
    }
    for name in &options.rest {
        if call.shell.aliases.remove(name).is_none() {
            call.complain(&format!("{name}: no such alias"));
        }
    }
    Ok(0)
}

fn history(call: &mut Call) -> io::Result<i32> {
    if call.args.first().is_some_and(|arg| arg == "-c") {
        call.shell.history.clear();
        return Ok(0);
    }
    let lines = call.shell.history.lines();
    let shown = call.args.first().map_or(Ok(lines.len()), |arg| number(arg))?;
    for (i, line) in lines.iter().enumerate().skip(lines.len().saturating_sub(shown)) {
        writeln!(call.out, "{:>5}  {line}", i + 1)?;
    }
    Ok(0)
}

fn sh(call: &mut Call) -> io::Result<i32> {
    let name = call.shell.called.take().unwrap_or(call.name.into());
    let request = match Request::read(&[&[name], call.args].concat()) {
        Ok(request) => request,
        Err(what) => {
            call.complain(&what);
            return Ok(2);
        }
    };
    if matches!(request.from, Source::Input) && matches!(call.io.input, Input::Tty(_)) {
        return Err(usage("needs a file; this is the shell already"));
    }
    Ok(call.shell.fresh().run_apart(request, call.io))
}

fn source(call: &mut Call) -> io::Result<i32> {
    let (file, arguments) = call.args.split_first().ok_or_else(|| usage("needs a file"))?;
    let found = if file.contains('/') { None } else { call.shell.search(file).map(from_os) };
    let file = found.as_ref().unwrap_or(file);
    let text = call.read(file).and_then(|text| bytes::script(&text)).map_err(|error| io::Error::other(format!("{file}: {}", why(&error))))?;
    let before = (!arguments.is_empty()).then(|| {
        let arguments = [&call.shell.arguments[..1], arguments].concat();
        std::mem::replace(&mut call.shell.arguments, arguments)
    });
    call.shell.frames.push(Frame { name: "source".into(), source: file.as_str().into(), line: call.shell.line });
    let status = call.shell.include(&text, call.io);
    call.shell.run_return_trap(status, call.io);
    call.shell.frames.pop();
    if let Some(before) = before {
        call.shell.arguments = before;
    }
    Ok(call.shell.returned(status))
}

fn which(call: &mut Call) -> io::Result<i32> {
    let options = call.options("", "")?;
    let mut status = 0;
    for name in &options.rest {
        if let Some(alias) = call.shell.known_aliases().get(name) {
            writeln!(call.out, "{name}: alias for {alias}")?;
        } else if super::find(name).is_some() && call.tty_size().is_some() {
            writeln!(call.out, "{name}: in the shell")?;
        } else if let Some(path) = super::program(call.shell, name) {
            writeln!(call.out, "{}", from_os(path))?;
        } else {
            status = 1;
        }
    }
    Ok(status)
}

fn sleep(call: &mut Call) -> io::Result<i32> {
    let time = if let [arg] = call.args { arg.trim_end_matches('s').parse().ok() } else { None };
    let time = time.and_then(|seconds| Duration::try_from_secs_f64(seconds).ok()).ok_or_else(|| unknown("needs a number of seconds"))?;
    // Nobody misses it when the shell ends before it, if nothing comes after it.
    let _free = call.shell.is_last().then(|| call.io.job.busy(-1));
    let started = Instant::now();
    loop {
        let result = pause(call, time.saturating_sub(started.elapsed()));
        if result.is_ok() || !call.io.job.is_only_told() {
            return result.map(|()| 0);
        }
        // The trap runs now, and the time passes on: `while sleep 10; do` is not over.
        if call.shell.stops(call.io) {
            return Ok(0);
        }
    }
}

fn date(call: &mut Call) -> io::Result<i32> {
    let options = call.options("u", "")?;
    let utc = options.has('u');
    let format = match options.rest.as_slice() {
        [] => "%a %b %e %H:%M:%S %Z %Y",
        [format] => format.strip_prefix('+').filter(|format| is_known(format)).ok_or_else(|| unknown("shows the time now, by a +FORMAT of strftime"))?,
        _ => return Err(unknown("takes one +FORMAT")),
    };
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs() as i64;
    let zone = if utc { "UTC0" } else { call.shell.get("TZ").unwrap_or("UTC0") }.to_string();
    writeln!(call.out, "{}", time_text(now, format, &zone))?;
    Ok(0)
}

/// Whether the phone's strftime knows all of a format: it writes nothing at all for one such as `%N`.
fn is_known(format: &str) -> bool {
    let mut parts = format.split('%').skip(1);
    while let Some(part) = parts.next() {
        if part.is_empty() {
            // `%%`, and text after it.
            parts.next();
        } else if !part.trim_start_matches(['-', '_', '0']).starts_with(|c| "aAbBcCdDeFgGhHIjmMnprRsStTuUVwWxXyYzZ".contains(c)) {
            return false;
        }
    }
    true
}

/// strftime in a time zone. The zone is a variable of the whole process, so one at a time.
pub fn time_text(seconds: i64, format: &str, zone: &str) -> String {
    unsafe extern "C" {
        fn tzset();
    }
    static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _lock = ONE_AT_A_TIME.lock().unwrap();
    let (Ok(format), Ok(zone)) = (CString::new(encode(format)), CString::new(encode(zone))) else { return String::new() };
    let mut buffer = vec![0u8; 512 + format.count_bytes() * 32];
    let length = unsafe {
        libc::setenv(c"TZ".as_ptr(), zone.as_ptr(), 1);
        tzset();
        let mut parts: libc::tm = std::mem::zeroed();
        libc::localtime_r((&raw const seconds).cast(), &mut parts);
        libc::strftime(buffer.as_mut_ptr().cast(), buffer.len(), format.as_ptr(), &parts)
    };
    buffer.truncate(length);
    decode(&buffer)
}

fn uname(call: &mut Call) -> io::Result<i32> {
    let options = call.options("asnrvm", "")?;
    let names = phone::system();
    let chosen: Vec<&str> = "snrvm".chars().zip(&names).filter(|(letter, _)| options.has('a') || options.has(*letter)).map(|(_, name)| name.as_str()).collect();
    writeln!(call.out, "{}", if chosen.is_empty() { names[0].clone() } else { chosen.join(" ") })?;
    Ok(0)
}

fn hostname(call: &mut Call) -> io::Result<i32> {
    let options = call.options("sf", "")?;
    if !options.rest.is_empty() {
        return Err(unknown("cannot be changed"));
    }
    let name = &phone::system()[1];
    writeln!(call.out, "{}", if options.has('s') { name.split('.').next().unwrap_or_default() } else { name })?;
    Ok(0)
}

fn uptime(call: &mut Call) -> io::Result<i32> {
    let options = call.options("p", "")?;
    let mut now: libc::timespec = unsafe { std::mem::zeroed() };
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut now) };
    let seconds = now.tv_sec;
    if options.has('p') {
        let part = |count: i64, unit: &str| (count > 0).then(|| format!("{count} {unit}{}", if count == 1 { "" } else { "s" }));
        let parts = [part(seconds / 86400, "day"), part(seconds / 3600 % 24, "hour"), Some(part(seconds / 60 % 60, "minute").unwrap_or("0 minutes".into()))];
        writeln!(call.out, "up {}", parts.into_iter().flatten().collect::<Vec<_>>().join(", "))?;
        return Ok(0);
    }
    writeln!(call.out, "up {}:{:02}:{:02}", seconds / 3600, seconds / 60 % 60, seconds % 60)?;
    Ok(0)
}

fn tty(call: &mut Call) -> io::Result<i32> {
    let options = call.options("s", "")?;
    let name = match &call.io.input {
        // Where programs have pipes, nothing has a name for it but this one.
        Input::Tty(tty) => Some(tty.terminal().map_or("/dev/tty".into(), |pty| pty.name.clone())),
        Input::File(file) if file.is_terminal() => Some(pty::name(file).unwrap_or("/dev/tty".into())),
        _ => None,
    };
    if !options.has('s') {
        writeln!(call.out, "{}", name.as_deref().unwrap_or("not a tty"))?;
    }
    Ok(name.is_none() as i32)
}

fn id(call: &mut Call) -> io::Result<i32> {
    let options = call.options("ug", "")?;
    let (user, group) = unsafe { (libc::getuid(), libc::getgid()) };
    match (options.has('u'), options.has('g')) {
        _ if !options.rest.is_empty() => return Err(unknown("knows only who runs it")),
        (true, true) => return Err(unknown("takes -u or -g")),
        (true, false) => writeln!(call.out, "{user}")?,
        (false, true) => writeln!(call.out, "{group}")?,
        _ => writeln!(call.out, "uid={user} gid={group} pid={}", std::process::id())?,
    }
    Ok(0)
}

/// The job that `%N`, `%%`, `%-`, `%TEXT`, `%?TEXT` or a number like that of `$!` means, of these, the newest first.
fn named(jobs: Vec<Background>, name: &str) -> io::Result<Background> {
    let no_such = || io::Error::other("no such job");
    let Some(text) = name.strip_prefix('%') else {
        let number: i32 = name.parse().map_err(|_| no_such())?;
        // What the program of one is may take a while to know.
        let found = jobs.iter().find(|job| job.job.number == number).or_else(|| jobs.iter().find(|job| job.process() == number));
        return found.cloned().ok_or_else(no_such);
    };
    // Once it is said that a job has ended its number may be another one's too.
    let (told, jobs): (Vec<_>, Vec<_>) = jobs.into_iter().filter(|job| !job.fate().disowned).partition(|job| job.fate().told);
    let mut jobs = jobs.into_iter();
    let found = match text.parse::<usize>() {
        Ok(number) => jobs.chain(told).find(|job| job.number == number),
        _ if matches!(text, "" | "%" | "+") => jobs.next(),
        _ if text == "-" => jobs.nth(1),
        _ => {
            let fits = |job: &Background| text.strip_prefix('?').map_or(job.source.starts_with(text), |part| job.source.contains(part));
            let mut fitting = jobs.filter(|job| fits(job));
            let found = fitting.next();
            if fitting.next().is_some() {
                return Err(io::Error::other("more than one job is called that"));
            }
            found
        }
    };
    found.ok_or_else(no_such)
}

fn jobs(call: &mut Call) -> io::Result<i32> {
    let options = call.options("plrsn", "")?;
    let mut shown = Vec::new();
    for name in &options.rest {
        match named(call.shell.jobs(), name) {
            Ok(job) => shown.push(job),
            Err(error) => call.complain(&format!("{name}: {error}")),
        }
    }
    if options.rest.is_empty() {
        shown.extend(call.shell.jobs().into_iter().rev().filter(|job| !job.fate().disowned && !job.fate().told));
    }
    for background in shown {
        let status = background.ended();
        // Nothing here is ever stopped. One that ended is shown once, by the shell itself: `$(jobs | wc -l)` waits for one to go.
        if options.has('s') || (status.is_some() && (options.has('r') || (call.shell.is_subshell() && options.rest.is_empty()))) {
            continue;
        }
        // The pane says it before the next line too.
        background.fate().told |= status.is_some() && !call.shell.is_subshell() && !call.shell.interactive;
        if options.has('p') {
            writeln!(call.out, "{}", background.process())?;
            continue;
        }
        let pids: Vec<String> = background.job.pids().iter().map(i32::to_string).collect();
        let state = status.map_or("running".into(), ending);
        writeln!(call.out, "[{}] {state}  {}  {}", background.number, background.source, pids.join(" "))?;
    }
    Ok(0)
}

/// What each name stands for ends with; without a name all have to end, which is 0. `-n`: only the next of them.
fn wait(call: &mut Call) -> io::Result<i32> {
    let options = call.options("fn", "p")?;
    let all = options.rest.is_empty();
    let mut jobs: Vec<Option<Background>> = Vec::new();
    if all {
        jobs.extend(call.shell.own_jobs().into_iter().rev().filter(|job| !job.fate().disowned).map(Some));
    }
    for name in &options.rest {
        let job = named(call.shell.own_jobs(), name).ok();
        if job.is_none() {
            call.complain(&format!("{name} is no job of this shell"));
        }
        jobs.push(job);
    }
    let mut last = None;
    if options.has('n') {
        jobs.retain(|job| job.as_ref().is_some_and(|job| !job.fate().told));
        if !jobs.is_empty() {
            last = Some(until(call, || jobs.iter().flatten().find(|job| job.ended().is_some()).cloned())?);
        }
    } else {
        for job in jobs {
            if let Some(job) = &job {
                until(call, || job.ended())?;
                job.fate().told = true;
            }
            last = job;
        }
    }
    if let Some(job) = &last {
        job.fate().told = true;
    }
    if let Some(name) = options.value('p') {
        call.shell.unset(name, None).map_err(|what| usage(&what))?;
        if let Some(job) = last.as_ref().filter(|_| !all || options.has('n')) {
            call.shell.assign(name, None, job.process().to_string()).map_err(|what| usage(&what))?;
        }
    }
    Ok(if all && !options.has('n') { 0 } else { last.and_then(|job| job.ended()).unwrap_or(127) })
}

/// Waits for what a job does, or a signal.
fn until<T>(call: &Call, done: impl Fn() -> Option<T>) -> io::Result<T> {
    call.shell.tty.wait(|| call.io.job.is_cancelled() || done().is_some());
    done().filter(|_| !call.io.job.is_cancelled()).ok_or_else(cancelled)
}

fn disown(call: &mut Call) -> io::Result<i32> {
    let options = call.options("ahr", "")?;
    let mut jobs = Vec::new();
    if options.has('a') || options.has('r') {
        jobs.extend(call.shell.jobs().into_iter().filter(|job| options.has('a') || job.ended().is_none()));
    } else {
        let last = ["%%".to_string()];
        for name in if options.rest.is_empty() { &last } else { options.rest.as_slice() } {
            match named(call.shell.jobs(), name) {
                Ok(job) => jobs.push(job),
                Err(error) => call.complain(&format!("{name}: {error}")),
            }
        }
    }
    for job in jobs {
        let mut fate = job.fate();
        (fate.stays, fate.disowned) = (true, fate.disowned || !options.has('h'));
    }
    Ok(0)
}

pub const SIGNALS: [(&str, i32); 29] = [
    ("HUP", libc::SIGHUP),
    ("INT", libc::SIGINT),
    ("QUIT", libc::SIGQUIT),
    ("ILL", libc::SIGILL),
    ("TRAP", libc::SIGTRAP),
    ("ABRT", libc::SIGABRT),
    ("BUS", libc::SIGBUS),
    ("FPE", libc::SIGFPE),
    ("KILL", libc::SIGKILL),
    ("USR1", libc::SIGUSR1),
    ("SEGV", libc::SIGSEGV),
    ("USR2", libc::SIGUSR2),
    ("PIPE", libc::SIGPIPE),
    ("ALRM", libc::SIGALRM),
    ("TERM", libc::SIGTERM),
    ("CHLD", libc::SIGCHLD),
    ("CONT", libc::SIGCONT),
    ("STOP", libc::SIGSTOP),
    ("TSTP", libc::SIGTSTP),
    ("TTIN", libc::SIGTTIN),
    ("TTOU", libc::SIGTTOU),
    ("URG", libc::SIGURG),
    ("XCPU", libc::SIGXCPU),
    ("XFSZ", libc::SIGXFSZ),
    ("VTALRM", libc::SIGVTALRM),
    ("PROF", libc::SIGPROF),
    ("WINCH", libc::SIGWINCH),
    ("IO", libc::SIGIO),
    ("SYS", libc::SIGSYS),
];

/// "TERM", "term", "SIGTERM" or "15"
pub fn signal_number(name: &str) -> Option<i32> {
    let name = name.strip_prefix("SIG").or(name.strip_prefix("sig")).unwrap_or(name);
    let known = SIGNALS.iter().find(|(known, _)| known.eq_ignore_ascii_case(name)).map(|(_, number)| *number);
    known.or_else(|| name.parse().ok().filter(|number| (0..=64).contains(number)))
}

pub fn signal_name(number: i32) -> String {
    SIGNALS.iter().find(|(_, known)| *known == number).map_or_else(|| number.to_string(), |(name, _)| name.to_string())
}

/// `kill -l`: all, or the name for a number, also of a status, and the number for a name.
fn show_signals(call: &mut Call, asked: &[String]) -> io::Result<i32> {
    if asked.is_empty() {
        let mut all = SIGNALS;
        all.sort_by_key(|(_, number)| *number);
        for row in all.chunks(5) {
            writeln!(call.out, "{}", row.iter().map(|(name, number)| format!("{number:>2}) SIG{name:<8}")).collect::<String>().trim_end())?;
        }
    }
    for name in asked {
        match (name.parse::<i32>(), signal_number(name)) {
            (Ok(0), _) => writeln!(call.out, "EXIT")?,
            (Ok(number), _) => match SIGNALS.iter().find(|(_, known)| *known == number || known + 128 == number) {
                Some((name, _)) => writeln!(call.out, "{name}")?,
                None => call.complain(&format!("no signal {name}")),
            },
            (_, Some(number)) => writeln!(call.out, "{number}")?,
            _ => call.complain(&format!("no signal {name}")),
        }
    }
    Ok(0)
}

fn kill(call: &mut Call) -> io::Result<i32> {
    let (mut signal, mut targets) = (libc::SIGTERM, call.args);
    if let [flag, rest @ ..] = targets
        && let Some(mut name) = flag.strip_prefix('-').filter(|name| *name != "-")
    {
        targets = rest;
        if matches!(name, "l" | "L") {
            return show_signals(call, targets);
        }
        if matches!(name, "s" | "n") {
            let (next, rest) = rest.split_first().ok_or_else(|| usage(&format!("{flag} needs a signal")))?;
            (name, targets) = (next, rest);
        }
        signal = signal_number(name).ok_or_else(|| usage(&format!("no signal {name}")))?;
    }
    if targets.first().is_some_and(|target| target == "--") {
        targets = &targets[1..];
    }
    if targets.is_empty() {
        return Err(usage("needs a PID or %JOB"));
    }
    for target in targets {
        let result = send(call, target, signal);
        call.about(target, result)?;
    }
    Ok(0)
}

fn send(call: &Call, target: &str, signal: i32) -> io::Result<()> {
    // The phone may have no process groups. 0, and a script's number after a `-`, mean the script with its background jobs.
    let name = target.strip_prefix('-').unwrap_or(target);
    let group = name != target || target == "0";
    match named(call.shell.jobs(), name) {
        Ok(job) if job.ended().is_none() => return stop(call, &job.job, signal),
        _ if name.starts_with('%') => return Err(io::Error::other("no such job")),
        _ => {}
    }
    let number = name.parse().map_err(|_| io::Error::other("is not a PID"))?;
    let number = if number == 0 { call.shell.process() } else { number };
    let this_process = number == std::process::id() as i32;
    let process = known(number);
    let all = call.shell.background.lock().unwrap().clone();
    if group && matches!(process, Some(Process::Job(..))) {
        let jobs = || all.iter().filter(|job| job.processes.contains(&number) && job.ended().is_none()).map(|job| &job.job);
        // This reaches what the programs have started too, and this process.
        if this_process && signals::send(if target == "0" { 0 } else { -number }, signal).is_ok() {
            jobs().for_each(|job| job.hear_all(signal, signals::heard()));
            call.shell.tty.wake();
            return Ok(());
        }
        for job in jobs() {
            let _ = stop(call, job, signal);
        }
    }
    match process {
        Some(Process::Job(job, tty)) if !this_process || signal != libc::SIGKILL => {
            if group { job.signal(signal) } else { signals::tell(&job, &tty, signal) }
            tty.wake();
            Ok(())
        }
        Some(Process::Pane(tty)) if tty.tell(signal) => Ok(()),
        // It takes no notice of these, as bash does not when somebody types into it.
        Some(Process::Pane(_)) if matches!(signal, 0 | libc::SIGINT | libc::SIGQUIT | libc::SIGTERM | libc::SIGCHLD) => Ok(()),
        Some(Process::Pane(tty)) => {
            tty.close();
            Ok(())
        }
        // `$BASHPID` is only known here.
        _ => match call.io.job.root().find(number).or_else(|| all.iter().find_map(|job| job.job.find(number))) {
            Some(job) => {
                signals::tell(&job, &call.shell.tty, signal);
                Ok(())
            }
            None if group || signal == 0 => signals::kill(if group { -number } else { number }, signal),
            None => signals::kill_one(number, signal),
        },
    }
}

/// A job that is a program may do something else than end, but not for KILL.
fn stop(call: &Call, job: &Arc<Job>, signal: i32) -> io::Result<()> {
    match job.program() {
        Some(pid) if signal != libc::SIGKILL => job.end_program(pid, signal),
        _ => {
            signals::tell(job, &call.shell.tty, signal);
            Ok(())
        }
    }
}

/// First the shell, then its programs: as the user, and in the system.
fn times(call: &mut Call) -> io::Result<i32> {
    for who in [libc::RUSAGE_SELF, libc::RUSAGE_CHILDREN] {
        let mut used: libc::rusage = unsafe { std::mem::zeroed() };
        unsafe { libc::getrusage(who, &mut used) };
        let text = |time: libc::timeval| format!("{}m{}.{:03}s", time.tv_sec / 60, time.tv_sec % 60, time.tv_usec / 1000);
        writeln!(call.out, "{} {}", text(used.ru_utime), text(used.ru_stime))?;
    }
    Ok(0)
}

const LIMITS: [(char, &str); 9] = [
    ('c', "core file size"),
    ('d', "data seg size"),
    ('f', "file size"),
    ('l', "max locked memory"),
    ('n', "open files"),
    ('s', "stack size"),
    ('t', "cpu time"),
    ('u', "max user processes"),
    ('v', "virtual memory"),
];

fn ulimit(call: &mut Call) -> io::Result<i32> {
    let options = call.options("HSacdflnstuvmx", "")?;
    for (letter, name) in LIMITS.iter().filter(|_| options.has('a')) {
        writeln!(call.out, "{name:<20} (-{letter}) unlimited")?;
    }
    if options.rest.is_empty() && !options.has('a') {
        writeln!(call.out, "unlimited")?;
    }
    Ok(0)
}

/// `break` and `continue`
fn leave(call: &mut Call, how: fn(usize) -> Leave) -> io::Result<i32> {
    let loops = call.args.first().map_or(Ok(1), |arg| number(arg))?.max(1);
    if call.shell.loops == 0 {
        return Err(usage("is only for loops"));
    }
    call.shell.leave = Some(how(loops.min(call.shell.loops)));
    Ok(0)
}

fn exit(call: &mut Call) -> io::Result<i32> {
    let usual = call.shell.status_before_traps();
    let status = call.args.first().map_or(Ok(usual), |arg| arg.parse().map_err(|_| usage(&format!("{arg} is not a number"))))?;
    (call.shell.leave, call.shell.exits) = (Some(Leave::Exit(status & 0xff)), true);
    Ok(status & 0xff)
}

fn clear(call: &mut Call) -> io::Result<i32> {
    // With the lines that scrolled away.
    call.out.write_all(b"\x1b[H\x1b[2J\x1b[3J")?;
    Ok(0)
}

fn reset(call: &mut Call) -> io::Result<i32> {
    if let Some(terminal) = terminal(call)
        && let Some(mut modes) = Modes::of(terminal.file())
    {
        modes.make_sane();
        modes.set(terminal.file())?;
    }
    call.out.write_all(RESET_MODES.as_bytes())?;
    clear(call)
}
