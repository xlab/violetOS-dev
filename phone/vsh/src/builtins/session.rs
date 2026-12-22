//! The shell itself: folders, variables, jobs, time.

use super::{Builtin, Call, help, number, pause, usage};
use crate::phone;
use crate::pane::ending;
use crate::program::signal;
use crate::shell::{Leave, Variable, why};
use crate::tty::RESET_MODES;
use std::ffi::CString;
use std::io::{self, Read, Write};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const BUILTINS: &[Builtin] = &[
    Builtin { name: "help", usage: "[COMMAND]  this list", run: help },
    Builtin { name: "cd", usage: "[FOLDER | -]  change the folder", run: cd },
    Builtin { name: "pwd", usage: " the folder", run: pwd },
    Builtin { name: "echo", usage: "[-n] [-e] [TEXT]", run: echo },
    Builtin { name: "printf", usage: "FORMAT [VALUE]..  %s %d %x %c %%", run: printf },
    Builtin { name: "read", usage: "[NAME]..  a line of input into variables", run: read },
    Builtin { name: "env", usage: "[NAME=VALUE].. [COMMAND]", run: env },
    Builtin { name: "export", usage: "[NAME[=VALUE]]..  give a variable to programs", run: export },
    Builtin { name: "unset", usage: "NAME..", run: unset },
    Builtin { name: "alias", usage: "[NAME='COMMAND']..", run: alias },
    Builtin { name: "unalias", usage: "NAME..", run: unalias },
    Builtin { name: "history", usage: "[-c | N]  lines typed before; -c forgets them", run: history },
    Builtin { name: "sh", usage: "FILE [ARGUMENT].. | -c COMMAND  run a script", run: sh },
    Builtin { name: "source", usage: "FILE  run a script in this shell", run: source },
    Builtin { name: "which", usage: "NAME..  what a name runs", run: which },
    Builtin { name: "test", usage: "EXPRESSION  -e -f -d -s -z -n = != -eq -ne -lt -le -gt -ge", run: test },
    Builtin { name: "[", usage: "EXPRESSION ]  as test", run: test },
    Builtin { name: "true", usage: "", run: |_| Ok(0) },
    Builtin { name: "false", usage: "", run: |_| Ok(1) },
    Builtin { name: ":", usage: "", run: |_| Ok(0) },
    Builtin { name: "sleep", usage: "SECONDS", run: sleep },
    Builtin { name: "date", usage: "[-u] [+FORMAT]", run: date },
    Builtin { name: "uname", usage: "[-a]", run: uname },
    Builtin { name: "hostname", usage: "", run: hostname },
    Builtin { name: "uptime", usage: "", run: uptime },
    Builtin { name: "id", usage: "", run: id },
    Builtin { name: "jobs", usage: "commands started with &", run: jobs },
    Builtin { name: "wait", usage: "[%JOB]  until they end", run: wait },
    Builtin { name: "kill", usage: "[-SIGNAL] PID | %JOB ..", run: kill },
    Builtin { name: "break", usage: "[N]", run: |call| leave(call, Leave::Break) },
    Builtin { name: "continue", usage: "[N]", run: |call| leave(call, Leave::Continue) },
    Builtin { name: "exit", usage: "[STATUS]", run: exit },
    Builtin { name: "clear", usage: "", run: clear },
    Builtin { name: "reset", usage: " clear, and undo what a program left on: no cursor, mouse reports, colours", run: reset },
];

fn cd(call: &mut Call) -> io::Result<i32> {
    let back = call.args.first().is_some_and(|arg| arg == "-");
    let to = match call.args.first() {
        Some(_) if back => call.shell.get("OLDPWD").ok_or_else(|| usage("no folder before this one"))?,
        Some(name) => name,
        None => call.shell.get("HOME").unwrap_or("/"),
    };
    let path = call.shell.path(if to.is_empty() { "." } else { to });
    if let Err(error) = path.read_dir() {
        return Err(io::Error::other(format!("{to}: {}", why(&error))));
    }
    let path = path.to_string_lossy().into_owned();
    let before = std::mem::replace(&mut call.shell.cwd, path.clone());
    call.shell.export("OLDPWD", before);
    call.shell.export("PWD", path.clone());
    if back {
        writeln!(call.out, "{path}")?;
    }
    Ok(0)
}

fn pwd(call: &mut Call) -> io::Result<i32> {
    writeln!(call.out, "{}", call.shell.cwd)?;
    Ok(0)
}

fn echo(call: &mut Call) -> io::Result<i32> {
    let flags = call.args.iter().take_while(|arg| matches!(arg.as_str(), "-n" | "-e" | "-ne" | "-en")).count();
    let has = |letter| call.args[..flags].iter().any(|arg| arg.contains(letter));
    let mut text = call.args[flags..].join(" ").into_bytes();
    if has('e') {
        text = unescape(&String::from_utf8_lossy(&text));
    }
    if !has('n') {
        text.push(b'\n');
    }
    call.out.write_all(&text)?;
    Ok(0)
}

fn unescape(text: &str) -> Vec<u8> {
    let mut out = Vec::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes());
            continue;
        }
        let code = |chars: &mut std::iter::Peekable<std::str::Chars>, mut value: u32, radix, most| {
            for _ in 0..most {
                let Some(digit) = chars.peek().and_then(|c| c.to_digit(radix)) else { break };
                value = value * radix + digit;
                chars.next();
            }
            value as u8
        };
        match chars.next() {
            Some('n') => out.push(b'\n'),
            Some('t') => out.push(b'\t'),
            Some('r') => out.push(b'\r'),
            Some('a') => out.push(7),
            Some('b') => out.push(8),
            Some('e') => out.push(0x1b),
            Some('0') => out.push(code(&mut chars, 0, 8, 3)),
            Some(digit @ '1'..='7') => out.push(code(&mut chars, digit as u32 - '0' as u32, 8, 2)),
            Some('x') => out.push(code(&mut chars, 0, 16, 2)),
            Some('\\') | None => out.push(b'\\'),
            Some(other) => {
                out.push(b'\\');
                out.extend_from_slice(other.encode_utf8(&mut [0; 4]).as_bytes());
            }
        }
    }
    out
}

fn printf(call: &mut Call) -> io::Result<i32> {
    let (format, mut values) = call.args.split_first().ok_or_else(|| usage("needs a format"))?;
    loop {
        let before = values.len();
        let out = format_once(format, &mut values)?;
        call.out.write_all(&out)?;
        // The format again for the values it has not used.
        if values.is_empty() || values.len() == before {
            return Ok(0);
        }
    }
}

fn format_once(format: &str, values: &mut &[String]) -> io::Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut rest = format;
    while let Some(at) = rest.find('%') {
        out.extend(unescape(&rest[..at]));
        rest = &rest[at + 1..];
        let length = rest.find(|c: char| c.is_ascii_alphabetic() || c == '%').ok_or_else(|| usage("% at the end"))?;
        let (spec, kind) = (&rest[..length], rest.as_bytes()[length]);
        rest = &rest[length + 1..];
        if kind == b'%' {
            out.push(b'%');
            continue;
        }
        let value = values.split_first().map_or("", |(value, more)| {
            *values = more;
            value
        });
        let integer = || if value.is_empty() { Ok(0) } else { value.parse::<i64>().map_err(|_| usage(&format!("{value} is not a number"))) };
        let (width, precision) = spec.split_once('.').map_or((spec, None), |(width, precision)| (width, precision.parse().ok()));
        let text = match kind {
            b's' => precision.map_or(value.to_string(), |most| value.chars().take(most).collect()),
            b'b' => String::from_utf8_lossy(&unescape(value)).into_owned(),
            b'c' => value.chars().take(1).collect(),
            b'd' | b'i' | b'u' => integer()?.to_string(),
            b'x' => format!("{:x}", integer()?),
            b'X' => format!("{:X}", integer()?),
            b'o' => format!("{:o}", integer()?),
            b'f' => format!("{:.*}", precision.unwrap_or(6), if value.is_empty() { 0.0 } else { value.parse::<f64>().map_err(|_| usage(&format!("{value} is not a number")))? }),
            other => return Err(usage(&format!("no format %{}", other as char))),
        };
        let left = width.starts_with('-');
        let zero = width.starts_with('0') && kind != b's';
        let fill = width.trim_start_matches(['-', '0']).parse::<usize>().unwrap_or(0).saturating_sub(text.chars().count());
        let padded = match (left, zero, text.strip_prefix('-')) {
            (true, ..) => text.clone() + &" ".repeat(fill),
            (_, true, Some(digits)) => format!("-{}{digits}", "0".repeat(fill)),
            (_, true, None) => "0".repeat(fill) + &text,
            _ => " ".repeat(fill) + &text,
        };
        out.extend_from_slice(padded.as_bytes());
    }
    out.extend(unescape(rest));
    Ok(out)
}

fn read(call: &mut Call) -> io::Result<i32> {
    let names: Vec<&String> = call.args.iter().filter(|arg| *arg != "-r").collect();
    // Byte by byte: what follows the line is for whoever reads next.
    let (mut input, mut line, mut byte, mut ended) = (call.input(), Vec::new(), [0], true);
    while input.read(&mut byte)? > 0 {
        if byte[0] == b'\n' {
            ended = false;
            break;
        }
        line.push(byte[0]);
    }
    let line = String::from_utf8_lossy(&line).into_owned();
    let mut rest = line.trim();
    for (i, name) in names.iter().enumerate() {
        let (value, after) = if i + 1 == names.len() { (rest, "") } else { rest.split_once(char::is_whitespace).unwrap_or((rest, "")) };
        call.shell.set(name, value.into());
        rest = after.trim_start();
    }
    Ok(ended as i32)
}

fn env(call: &mut Call) -> io::Result<i32> {
    let given = call.args.iter().take_while(|arg| arg.contains('=')).count();
    let mut shell = call.shell.clone();
    for (name, value) in call.args[..given].iter().filter_map(|arg| arg.split_once('=')) {
        shell.export(name, value.into());
    }
    if given < call.args.len() {
        call.out.flush()?;
        return Ok(shell.external(&call.args[given..], call.io));
    }
    for (name, Variable { value, .. }) in shell.variables.iter().filter(|(_, variable)| variable.exported) {
        writeln!(call.out, "{name}={value}")?;
    }
    Ok(0)
}

fn export(call: &mut Call) -> io::Result<i32> {
    for arg in call.args {
        let (name, value) = match arg.split_once('=') {
            Some((name, value)) => (name, value.to_string()),
            None => (arg.as_str(), call.shell.get(arg).unwrap_or_default().to_string()),
        };
        if !crate::parse::is_name(name) {
            return Err(usage(&format!("{name} is not a name")));
        }
        call.shell.export(name, value);
    }
    if call.args.is_empty() { env(call) } else { Ok(0) }
}

fn unset(call: &mut Call) -> io::Result<i32> {
    for name in call.args {
        call.shell.variables.remove(name);
    }
    Ok(0)
}

fn alias(call: &mut Call) -> io::Result<i32> {
    for arg in call.args {
        match arg.split_once('=') {
            Some((name, value)) => drop(call.shell.aliases.insert(name.into(), value.into())),
            None => match call.shell.aliases.get(arg) {
                Some(value) => writeln!(call.out, "{arg}='{value}'")?,
                None => call.complain(&format!("{arg}: no such alias")),
            },
        }
    }
    if call.args.is_empty() {
        for (name, value) in &call.shell.aliases {
            writeln!(call.out, "{name}='{value}'")?;
        }
    }
    Ok(0)
}

fn unalias(call: &mut Call) -> io::Result<i32> {
    for name in call.args {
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
    match call.args {
        [flag, line, ..] if flag == "-c" => {
            let mut shell = call.shell.clone();
            shell.arguments = if call.args.len() > 2 { call.args[2..].to_vec() } else { vec!["sh".into()] };
            let status = shell.run_text(line, call.io);
            Ok(if let Some(Leave::Exit(status)) = shell.leave { status } else { status })
        }
        [file, ..] => Ok(call.shell.script(&call.shell.path(file), call.args, call.io)),
        [] => Err(usage("needs a file; this is the shell already")),
    }
}

fn source(call: &mut Call) -> io::Result<i32> {
    let file = call.args.first().ok_or_else(|| usage("needs a file"))?;
    let text = String::from_utf8_lossy(&call.read(file)?).into_owned();
    Ok(call.shell.run_text(&text, call.io))
}

fn which(call: &mut Call) -> io::Result<i32> {
    let mut status = 0;
    for name in call.args {
        if let Some(alias) = call.shell.aliases.get(name) {
            writeln!(call.out, "{name}: alias for {alias}")?;
        } else if super::find(name).is_some() {
            writeln!(call.out, "{name}: in the shell")?;
        } else if let Some(path) = call.shell.search(name) {
            writeln!(call.out, "{}", path.display())?;
        } else {
            status = 1;
        }
    }
    Ok(status)
}

fn test(call: &mut Call) -> io::Result<i32> {
    let mut args: Vec<&str> = call.args.iter().map(String::as_str).collect();
    if call.name == "[" && args.pop() != Some("]") {
        return Err(usage("needs a ] at the end"));
    }
    Ok(!evaluate(call, &args)? as i32)
}

fn evaluate(call: &Call, args: &[&str]) -> io::Result<bool> {
    for (operator, any) in [("-o", true), ("-a", false)] {
        if let Some(at) = args.iter().position(|arg| *arg == operator).filter(|&at| at > 0 && at + 1 < args.len()) {
            let (left, right) = (evaluate(call, &args[..at])?, evaluate(call, &args[at + 1..])?);
            return Ok(if any { left || right } else { left && right });
        }
    }
    let about = |name: &str| std::fs::metadata(call.shell.path(name)).ok();
    let integer = |text: &str| text.trim().parse::<i64>().map_err(|_| usage(&format!("{text} is not a number")));
    Ok(match args {
        [] => false,
        [text] => !text.is_empty(),
        ["!", rest @ ..] => !evaluate(call, rest)?,
        ["-n", text] => !text.is_empty(),
        ["-z", text] => text.is_empty(),
        ["-e" | "-r" | "-w" | "-x", name] => about(name).is_some(),
        ["-f", name] => about(name).is_some_and(|file| file.is_file()),
        ["-d", name] => about(name).is_some_and(|file| file.is_dir()),
        ["-s", name] => about(name).is_some_and(|file| file.len() > 0),
        [a, "=" | "==", b] => a == b,
        [a, "!=", b] => a != b,
        [a, "-eq", b] => integer(a)? == integer(b)?,
        [a, "-ne", b] => integer(a)? != integer(b)?,
        [a, "-lt", b] => integer(a)? < integer(b)?,
        [a, "-le", b] => integer(a)? <= integer(b)?,
        [a, "-gt", b] => integer(a)? > integer(b)?,
        [a, "-ge", b] => integer(a)? >= integer(b)?,
        _ => return Err(usage(&format!("cannot test {}", args.join(" ")))),
    })
}

fn sleep(call: &mut Call) -> io::Result<i32> {
    let time = call.args.first().and_then(|arg| arg.trim_end_matches('s').parse().ok());
    let time = time.and_then(|seconds| Duration::try_from_secs_f64(seconds).ok()).ok_or_else(|| usage("needs a number of seconds"))?;
    pause(call, time)?;
    Ok(0)
}

fn date(call: &mut Call) -> io::Result<i32> {
    let utc = call.args.iter().any(|arg| arg == "-u");
    let format = match call.args.iter().find(|arg| *arg != "-u") {
        Some(arg) => arg.strip_prefix('+').ok_or_else(|| usage("the clock is set by the phone; +FORMAT shows it"))?,
        None => "%a %b %e %H:%M:%S %Z %Y",
    };
    let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs() as i64;
    let zone = if utc { "UTC0" } else { call.shell.get("TZ").unwrap_or("UTC0") }.to_string();
    writeln!(call.out, "{}", time_text(now, format, &zone))?;
    Ok(0)
}

/// strftime in a time zone. The zone is a variable of the whole process, so one at a time.
pub fn time_text(seconds: i64, format: &str, zone: &str) -> String {
    unsafe extern "C" {
        fn tzset();
    }
    static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _lock = ONE_AT_A_TIME.lock().unwrap();
    let (Ok(format), Ok(zone)) = (CString::new(format), CString::new(zone)) else { return String::new() };
    let mut buffer = vec![0u8; 512];
    let length = unsafe {
        libc::setenv(c"TZ".as_ptr(), zone.as_ptr(), 1);
        tzset();
        let mut parts: libc::tm = std::mem::zeroed();
        libc::localtime_r((&raw const seconds).cast(), &mut parts);
        libc::strftime(buffer.as_mut_ptr().cast(), buffer.len(), format.as_ptr(), &parts)
    };
    buffer.truncate(length);
    String::from_utf8_lossy(&buffer).into_owned()
}

fn uname(call: &mut Call) -> io::Result<i32> {
    let options = call.options("asnrvm", "")?;
    let names = phone::system();
    let chosen: Vec<&str> = "snrvm".chars().zip(&names).filter(|(letter, _)| options.has('a') || options.has(*letter)).map(|(_, name)| name.as_str()).collect();
    writeln!(call.out, "{}", if chosen.is_empty() { names[0].clone() } else { chosen.join(" ") })?;
    Ok(0)
}

fn hostname(call: &mut Call) -> io::Result<i32> {
    writeln!(call.out, "{}", phone::system()[1])?;
    Ok(0)
}

fn uptime(call: &mut Call) -> io::Result<i32> {
    let mut now: libc::timespec = unsafe { std::mem::zeroed() };
    unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut now) };
    let seconds = now.tv_sec;
    writeln!(call.out, "up {}:{:02}:{:02}", seconds / 3600, seconds / 60 % 60, seconds % 60)?;
    Ok(0)
}

fn id(call: &mut Call) -> io::Result<i32> {
    let (user, group) = unsafe { (libc::getuid(), libc::getgid()) };
    writeln!(call.out, "uid={user} gid={group} pid={}", std::process::id())?;
    Ok(0)
}

fn jobs(call: &mut Call) -> io::Result<i32> {
    for background in call.shell.background.lock().unwrap().iter() {
        let pids: Vec<String> = background.job.pids().iter().map(i32::to_string).collect();
        let state = background.status.lock().unwrap().map_or("running".into(), ending);
        writeln!(call.out, "[{}] {state}  {}  {}", background.number, background.source, pids.join(" "))?;
    }
    Ok(0)
}

/// "%2" or "2"
fn job_number(text: &str) -> Option<usize> {
    text.strip_prefix('%')?.parse().ok()
}

fn wait(call: &mut Call) -> io::Result<i32> {
    let wanted = call.args.first().map(|arg| job_number(arg).ok_or_else(|| usage("needs %JOB"))).transpose()?;
    let mut status = 0;
    loop {
        let mut running = false;
        for background in call.shell.background.lock().unwrap().iter().filter(|b| wanted.is_none_or(|number| number == b.number)) {
            match *background.status.lock().unwrap() {
                Some(code) => status = code,
                None => running = true,
            }
        }
        if !running {
            return Ok(status);
        }
        pause(call, Duration::from_millis(20))?;
    }
}

const SIGNALS: [(&str, i32); 9] = [
    ("HUP", libc::SIGHUP),
    ("INT", libc::SIGINT),
    ("QUIT", libc::SIGQUIT),
    ("KILL", libc::SIGKILL),
    ("USR1", libc::SIGUSR1),
    ("USR2", libc::SIGUSR2),
    ("ALRM", libc::SIGALRM),
    ("TERM", libc::SIGTERM),
    ("CHLD", libc::SIGCHLD),
];

fn kill(call: &mut Call) -> io::Result<i32> {
    let (mut number, mut targets) = (libc::SIGTERM, call.args);
    if let Some(name) = targets.first().and_then(|arg| arg.strip_prefix('-')) {
        let named = SIGNALS.iter().find(|(known, _)| *known == name.trim_start_matches("SIG")).map(|(_, number)| *number);
        number = named.or(name.parse().ok()).ok_or_else(|| usage(&format!("no signal {name}")))?;
        targets = &targets[1..];
    }
    if targets.is_empty() {
        return Err(usage("needs a PID or %JOB"));
    }
    for target in targets {
        if let Some(wanted) = job_number(target) {
            let background = call.shell.background.lock().unwrap();
            let Some(found) = background.iter().find(|b| b.number == wanted) else {
                drop(background);
                call.complain(&format!("{target}: no such job"));
                continue;
            };
            signal(&found.job, &call.shell.tty, number);
        } else {
            let pid = target.parse().map_err(|_| usage(&format!("{target} is not a PID")))?;
            if unsafe { libc::kill(pid, number) } != 0 {
                let error = io::Error::last_os_error();
                call.about(target, Err(error))?;
            }
        }
    }
    Ok(0)
}

fn leave(call: &mut Call, how: fn(usize) -> Leave) -> io::Result<i32> {
    let loops = call.args.first().map_or(Ok(1), |arg| number(arg))?.max(1);
    call.shell.leave = Some(how(loops));
    Ok(0)
}

fn exit(call: &mut Call) -> io::Result<i32> {
    let status = call.args.first().map_or(Ok(call.shell.status), |arg| arg.parse().map_err(|_| usage(&format!("{arg} is not a number"))))?;
    call.shell.leave = Some(Leave::Exit(status & 0xff));
    Ok(status & 0xff)
}

fn clear(call: &mut Call) -> io::Result<i32> {
    // With the lines that scrolled away.
    call.out.write_all(b"\x1b[H\x1b[2J\x1b[3J")?;
    Ok(0)
}

fn reset(call: &mut Call) -> io::Result<i32> {
    call.out.write_all(RESET_MODES.as_bytes())?;
    clear(call)
}
