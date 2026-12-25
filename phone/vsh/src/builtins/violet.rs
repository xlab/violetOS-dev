//! Commands about this phone: its runtime answers, or the page around it.

use super::{Builtin, Call, unknown, usage};
use crate::frame::{HOSTREQ, MAX_PAYLOAD};
use crate::link;
use crate::phone;
use std::io::{self, Write};

pub const BUILTINS: &[Builtin] = &[
    Builtin { name: "open", usage: "APP | ADDRESS  bring an app to the front, or open a web address in your browser", run: open },
    Builtin { name: "home", usage: "show the Home screen", run: |call| ask_host(call, "home") },
    Builtin { name: "ps", usage: "running apps, and what this pane runs", run: ps },
    Builtin { name: "free", usage: "memory, by app", run: free },
    Builtin { name: "wifi", usage: "[list]", run: wifi },
    Builtin { name: "notify", usage: "TEXT  a notification", run: |call| with_text(call, "notify") },
    Builtin { name: "log", usage: "TEXT  a line in the phone's log", run: |call| with_text(call, "log") },
    Builtin { name: "sys", usage: "LINE  ask the runtime: status running installed memory device power wakelocks get KEY", run: sys },
];

fn ask_phone(call: &mut Call, line: &str) -> io::Result<i32> {
    let answer = phone::sys(line)?;
    call.out.write_all(answer.as_bytes())?;
    if !answer.ends_with('\n') && !answer.is_empty() {
        writeln!(call.out)?;
    }
    Ok(answer.starts_with("error") as i32)
}

/// The phone lets only the app in front do some things. The page around it can ask for them.
fn ask_host(call: &mut Call, request: &str) -> io::Result<i32> {
    if request.len() > MAX_PAYLOAD {
        return Err(usage("the address is too long"));
    }
    let tty = &call.shell.tty;
    // A shell that a program started is in no pane.
    if tty.pane() != 0 {
        tty.outbox().send(HOSTREQ, tty.pane(), request.as_bytes());
        return Ok(0);
    }
    match link::ask(link::dial()?, request, &call.io.job)?.as_str() {
        "ok" => Ok(0),
        refusal => Err(io::Error::other(refusal)),
    }
}

fn open(call: &mut Call) -> io::Result<i32> {
    let [what] = call.args else { return Err(usage("needs an app's name, or an address; ls /apps shows the apps")) };
    let is_address = what.split_once("://").is_some_and(|(scheme, _)| matches!(scheme.to_lowercase().as_str(), "http" | "https"));
    if !is_address && !std::path::Path::new("/apps").join(what).exists() {
        return Err(usage(&format!("no app {what}; ls /apps shows them, and an address begins with https:// or http://")));
    }
    ask_host(call, &format!("open {what}"))
}

fn free(call: &mut Call) -> io::Result<i32> {
    // Its numbers are for people anyway.
    call.options("h", "")?;
    ask_phone(call, "memory")
}

fn ps(call: &mut Call) -> io::Result<i32> {
    // These ask for all, or for more about each. What chooses, or says what to show, is not here.
    if let Some(arg) = call.args.iter().find(|arg| !arg.trim_start_matches('-').chars().all(|letter| "aAdefluwx".contains(letter))) {
        return Err(unknown(&format!("shows all there is, not {arg}")));
    }
    ask_phone(call, "running")?;
    for background in call.shell.background.lock().unwrap().iter() {
        for pid in background.job.pids() {
            writeln!(call.out, "{pid} [{}] {}", background.number, background.source)?;
        }
    }
    Ok(0)
}

fn wifi(call: &mut Call) -> io::Result<i32> {
    let line = format!("wifi {}", call.args.join(" "));
    ask_phone(call, line.trim_end())
}

fn with_text(call: &mut Call, verb: &str) -> io::Result<i32> {
    if call.args.is_empty() {
        return Err(usage("needs a text"));
    }
    let line = format!("{verb} {}", call.args.join(" ").replace('\n', " "));
    ask_phone(call, &line)
}

fn sys(call: &mut Call) -> io::Result<i32> {
    if call.args.is_empty() {
        return Err(usage("needs a question, such as: sys memory"));
    }
    let line = call.args.join(" ").replace('\n', " ");
    ask_phone(call, &line)
}
