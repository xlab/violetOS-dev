//! For tests on the Mac: folders, a shell in one, and what a line prints.

use crate::history::History;
use crate::job::Job;
use crate::link::Outbox;
use crate::shell::Shell;
use crate::streams::{Input, Output, Streams};
use crate::tty::Tty;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// A new empty folder.
pub fn folder(name: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!("vsh-test-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&path);
    std::fs::create_dir_all(&path).unwrap();
    path
}

pub fn shell(home: &Path) -> Shell {
    let tty = Arc::new(Tty::new(1, Arc::new(Outbox::default()), 80, 24, "xterm", true));
    let history = Arc::new(History::load(home.join("history")));
    Shell::new(tty, history, home.to_str().unwrap(), [("PATH".to_string(), "/bin:/usr/bin".to_string())])
}

/// (status, what it wrote to 1, what it wrote to 2)
pub fn run_in(shell: &mut Shell, line: &str) -> (i32, String, String) {
    let (out, err) = (Arc::new(Mutex::new(Vec::new())), Arc::new(Mutex::new(Vec::new())));
    let io = Streams { input: Input::Empty, out: Output::Text(out.clone()), err: Output::Text(err.clone()), job: Job::new() };
    let status = shell.run_text(line, &io);
    let text = |bytes: &Mutex<Vec<u8>>| String::from_utf8_lossy(&bytes.lock().unwrap()).into_owned();
    (status, text(&out), text(&err))
}
