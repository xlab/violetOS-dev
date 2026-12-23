//! One pane: a session with prompt, editor and history, or one command line.

use crate::bytes;
use crate::complete;
use crate::editor::{Editor, Step};
use crate::frame::{EXIT, OPENED, Open};
use crate::history::History;
use crate::job::{Job, Process, know};
use crate::link::{Outbox, Panes};
use crate::parse::{Error, List, parse};
use crate::phone;
use crate::shell::{Leave, Shell, describe};
use crate::stack;
use crate::streams::{Input, Output, Streams};
use crate::tty::{Keys, Tty};
use crate::width;
use std::path::Path;
use std::sync::{Arc, OnceLock};

const CONTINUED: &str = "> ";
/// The terminal says where a paste begins and ends, so that its lines do not run one by one.
const PASTE_ON: &str = "\x1b[?2004h";
const PASTE_OFF: &str = "\x1b[?2004l";

/// A pane that is open already keeps its number: the request is a mistake of the page.
pub fn start(number: u16, open: Open, outbox: &Arc<Outbox>, panes: &Panes) {
    let tty = {
        let mut panes = panes.lock().unwrap();
        if panes.contains_key(&number) {
            return;
        }
        let tty = Arc::new(Tty::new(number, outbox.clone(), open.cols, open.rows, &open.term, open.command.is_some()));
        panes.insert(number, tty.clone());
        tty
    };
    let run = {
        let (outbox, panes) = (outbox.clone(), panes.clone());
        move || {
            outbox.send(OPENED, number, &0u32.to_le_bytes());
            let status = serve(&tty, open.command.as_deref());
            // The number is free once EXIT is sent.
            panes.lock().unwrap().remove(&number);
            outbox.send(EXIT, number, &status.to_le_bytes());
        }
    };
    if stack::spawn(run).is_err() {
        panes.lock().unwrap().remove(&number);
        outbox.send(OPENED, number, &(libc::EAGAIN as u32).to_le_bytes());
    }
}

fn serve(tty: &Arc<Tty>, command: Option<&str>) -> i32 {
    static HISTORY: OnceLock<Arc<History>> = OnceLock::new();
    let home = phone::home();
    // Before the first unlock this does not last, so it is done for every pane.
    let _ = std::fs::create_dir_all(&home);
    let history = HISTORY.get_or_init(|| Arc::new(History::new(Path::new(&home).join("history")))).clone();
    let mut shell = Shell::new(tty.clone(), history, &home, bytes::environment());
    if phone::is_phone() {
        shell.export("TZ", phone::FIRST_ZONE.into());
        // The tools beside this program (scripts/pack.mjs).
        shell.export("PATH", "/bin:/apps/vsh".into());
    }
    // /lib/python3.12 has no compiled modules: without a place to keep them
    // every start compiles them again, for several seconds.
    shell.variables.remove("PYTHONDONTWRITEBYTECODE");
    shell.export("PYTHONPYCACHEPREFIX", format!("{home}/.cache/python"));
    shell.aliases.extend([("ll".into(), "ls -l".into()), ("la".into(), "ls -la".into())]);
    shell.options.expand_aliases = true;
    shell.count_level();
    let status = match command {
        Some(line) => run_one(&mut shell, line),
        None => converse(&mut shell),
    };
    for background in shell.background.lock().unwrap().iter().filter(|background| !background.fate().stays) {
        background.job.hang_up();
    }
    // Wakes a job that waits for the page to draw: nothing is drawn after EXIT.
    tty.close();
    status
}

/// Settings may name the city only later, after the first unlock. A zone that was typed stays.
fn set_zone(shell: &mut Shell) {
    if shell.get("TZ") == Some(phone::FIRST_ZONE)
        && let Some(zone) = phone::time_zone()
    {
        shell.export("TZ", zone.into());
    }
}

fn streams(shell: &Shell, input: Input, job: &Arc<Job>) -> Streams {
    let out = Output::Tty(shell.tty.clone());
    Streams::new(input, out.clone(), out, job.clone())
}

/// Nobody types into this pane, so a command that reads finds the end at once.
fn run_one(shell: &mut Shell, line: &str) -> i32 {
    let job = Job::new();
    shell.tty.begin(&job);
    set_zone(shell);
    let _known = job.known(&shell.tty);
    shell.processes.push(job.number);
    let mut io = streams(shell, Input::Empty, &job);
    shell.run_text(line, &mut io)
}

fn converse(shell: &mut Shell) -> i32 {
    (shell.interactive, shell.nested) = (true, 1);
    // Many programs ask for this instead of TERM.
    shell.export("COLORTERM", "truecolor".into());
    let tty = shell.tty.clone();
    let print = |text: &str| tty.write(text.as_bytes(), None);
    let _ = print("The shell of this phone. \x1b[1mhelp\x1b[0m lists its commands.\n");
    // Kept from line to line: `exec > file` is for all that follow.
    let mut io = streams(shell, Input::Tty(tty.clone()), &Job::new());
    let _known = know(io.job.number, Process::Pane(tty.clone()));
    shell.processes.push(io.job.number);
    loop {
        report_background(shell);
        let Some((text, list)) = read_command(shell) else {
            return finish(shell, Streams { input: Input::Empty, ..io });
        };
        shell.history.add(&text);
        let list = match list {
            Ok(list) => list,
            Err(what) => {
                let _ = print(&format!("{what}\n"));
                shell.status = 2;
                continue;
            }
        };
        if list.0.is_empty() {
            continue;
        }
        let _ = print(&format!("\x1b]133;C;cmdline_url={}\x07", percent(&text)));
        io.job = Job::new();
        shell.changed_traps(&io.job);
        tty.begin(&io.job);
        set_zone(shell);
        shell.run_lines(&list, &mut io);
        tty.end();
        let edge = if tty.at_line_start() { "" } else { "\n" };
        if print(&format!("{edge}\x1b]133;D;{}\x07", shell.status)).is_err() {
            return shell.status;
        }
        if matches!(shell.leave, Some(Leave::Exit(_))) {
            return finish(shell, io);
        }
    }
}

/// The shell ends. What its `trap ... EXIT` runs is in front as a line is: it gets keys, and ^C.
fn finish(shell: &mut Shell, io: Streams) -> i32 {
    let (tty, io) = (shell.tty.clone(), Streams { job: Job::new(), ..io });
    shell.changed_traps(&io.job);
    tty.begin(&io.job);
    let status = shell.finish(&io);
    tty.end();
    status
}

/// Jobs that ended since the last prompt.
fn report_background(shell: &Shell) {
    for job in shell.take_ended() {
        let _ = shell.tty.write(format!("[{}] {}  {}\n", job.number, ending(job.ended().unwrap_or(0)), job.source).as_bytes(), None);
    }
}

/// How a background job ended.
pub fn ending(status: i32) -> String {
    if status == 0 { "done".into() } else { format!("status {status}") }
}

/// Reads until the lines make a whole command. None: ^D, or the pane was closed.
#[allow(clippy::type_complexity)]
fn read_command(shell: &mut Shell) -> Option<(String, Result<List, String>)> {
    let tty = shell.tty.clone();
    let print = |text: &str| tty.write(text.as_bytes(), None);
    let mut text = String::new();
    loop {
        let continued = !text.is_empty();
        let mut editor = editor(shell, continued);
        print(&(PASTE_ON.to_string() + &editor.draw())).ok()?;
        match read_line(shell, &mut editor)? {
            Step::Submit(line) => {
                print(&(editor.leave() + PASTE_OFF)).ok()?;
                text += &line;
            }
            Step::Interrupt => {
                print(&format!("{}^C\n{PASTE_OFF}", editor.finish())).ok()?;
                shell.status = 128 + libc::SIGINT;
                text.clear();
                continue;
            }
            Step::End if continued => {
                print(&format!("\n{PASTE_OFF}")).ok()?;
                text.clear();
                continue;
            }
            _ => {
                let _ = print(&format!("exit\n{PASTE_OFF}"));
                return None;
            }
        }
        match parse(&text, &shell.aliases) {
            Ok(list) => return Some((text, Ok(list))),
            Err(Error::Incomplete) => text.push('\n'),
            Err(error) => return Some((text, Err(describe(&error)))),
        }
    }
}

fn editor(shell: &Shell, continued: bool) -> Editor {
    let (cols, _) = shell.tty.size();
    let (prompt, indent) = if continued { (CONTINUED.into(), CONTINUED.len()) } else { prompt(shell, cols) };
    Editor::new(prompt, indent, cols, shell.history.lines())
}

/// One row, whatever the folder is called.
fn prompt(shell: &Shell, cols: usize) -> (String, usize) {
    let home = shell.get("HOME").unwrap_or("/");
    let place = match shell.cwd.strip_prefix(home) {
        Some(rest) if home != "/" && (rest.is_empty() || rest.starts_with('/')) => format!("~{rest}"),
        _ => shell.cwd.clone(),
    };
    let last = place.rsplit('/').next().unwrap_or_default().to_string();
    let widest = cols / 2;
    let place = [place, last].into_iter().find(|place| width::text(place) + 9 <= widest);
    // The marks (OSC 133) tell the terminal where the prompt begins and what is typed after it.
    match place {
        Some(place) => (
            format!("\x1b]133;A\x07\x1b[35mviolet\x1b[0m:\x1b[34m{place}\x1b[0m$ \x1b]133;B\x07"),
            width::text(&place) + 9,
        ),
        None => ("\x1b]133;A\x07$ \x1b]133;B\x07".into(), 2),
    }
}

fn read_line(shell: &Shell, editor: &mut Editor) -> Option<Step> {
    let tty = &shell.tty;
    let print = |text: &str| tty.write(text.as_bytes(), None).ok();
    loop {
        let keys = match tty.keys(None) {
            Keys::Typed(keys) => keys,
            Keys::Resized => {
                print(&editor.resize(tty.size().0))?;
                continue;
            }
            Keys::Closed | Keys::Nothing => return None,
        };
        for (i, &key) in keys.iter().enumerate() {
            match editor.feed(key) {
                Step::More => {}
                Step::Clear => print(&("\x1b[H\x1b[2J".to_string() + &editor.draw()))?,
                Step::Complete => {
                    if let Some(listing) = complete::complete(shell, editor) {
                        print(&(editor.finish() + "\n" + &listing + &editor.draw()))?;
                    }
                }
                step => {
                    tty.put_back(&keys[i + 1..]);
                    return Some(step);
                }
            }
        }
        print(&editor.update())?;
    }
}

fn percent(text: &str) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || b"-_.~/".contains(&byte) {
            out.push(byte as char);
        } else {
            out += &format!("%{byte:02X}");
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;
    use std::time::{Duration, Instant};

    #[test]
    fn a_pane_that_ended_leaves_no_job_behind() {
        let tty = Arc::new(Tty::new(1, Arc::default(), 80, 24, "dumb", true));
        // They write until the page does not draw any more.
        assert_eq!(serve(&tty, Some("yes & yes | /bin/cat & sleep 0.2; exit 3")), 3);
        let started = Instant::now();
        while Arc::strong_count(&tty) > 1 {
            assert!(started.elapsed() < Duration::from_secs(5), "a job still has the terminal");
            thread::sleep(Duration::from_millis(10));
        }
    }
}
