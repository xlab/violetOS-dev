//! Lines typed in any pane, kept in the shell's folder over restarts.

use std::fs::OpenOptions;
use std::io::{ErrorKind, Write};
use std::path::PathBuf;
use std::sync::{Mutex, MutexGuard};

const KEPT: usize = 1000;
/// Stands in the file for a newline inside a command. It cannot be typed, so
/// files written without it read the same.
const NEWLINE: &str = "\x1e";

pub struct History {
    file: PathBuf,
    lines: Mutex<Lines>,
}

/// What the file held when it was `length` bytes long.
#[derive(Default)]
struct Lines {
    all: Vec<String>,
    length: u64,
}

impl History {
    pub fn new(file: PathBuf) -> History {
        History { file, lines: Mutex::default() }
    }

    fn length(&self) -> u64 {
        std::fs::metadata(&self.file).map_or(0, |file| file.len())
    }

    /// Reads the file again when it is not the one read or written last. Until the
    /// first unlock /data is an empty folder; then the files from before are in it,
    /// in place of any written meanwhile.
    fn current(&self) -> MutexGuard<'_, Lines> {
        let mut lines = self.lines.lock().unwrap();
        if self.length() != lines.length {
            let text = match std::fs::read(&self.file) {
                Err(error) if error.kind() != ErrorKind::NotFound => return lines,
                text => text.unwrap_or_default(),
            };
            lines.all = String::from_utf8_lossy(&text).lines().map(|line| line.replace(NEWLINE, "\n")).collect();
            if lines.all.len() > 2 * KEPT {
                let extra = lines.all.len() - KEPT;
                lines.all.drain(..extra);
                let _ = std::fs::write(&self.file, lines.all.iter().map(|line| in_file(line)).collect::<String>());
            }
            lines.length = self.length();
        }
        lines
    }

    pub fn add(&self, line: &str) {
        let mut lines = self.current();
        if line.trim().is_empty() || lines.all.last().is_some_and(|last| last == line) {
            return;
        }
        lines.all.push(line.into());
        // Without a place to keep it the line is still there until the restart.
        if let Ok(mut file) = OpenOptions::new().append(true).create(true).open(&self.file) {
            let _ = file.write_all(in_file(line).as_bytes());
        }
        lines.length = self.length();
    }

    pub fn lines(&self) -> Vec<String> {
        self.current().all.clone()
    }

    pub fn clear(&self) {
        let mut lines = self.lines.lock().unwrap();
        let _ = std::fs::remove_file(&self.file);
        *lines = Lines { all: Vec::new(), length: self.length() };
    }
}

fn in_file(line: &str) -> String {
    line.replace('\n', NEWLINE) + "\n"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_command_of_several_lines_comes_back_whole() {
        let file = crate::testing::folder("history-lines").join("history");
        // Written before newlines were marked.
        std::fs::write(&file, "printf 'a\\nb'\n").unwrap();
        let history = History::new(file.clone());
        history.add("for i in 1 2; do\necho $i\ndone");
        history.add("ls");
        let kept = ["printf 'a\\nb'", "for i in 1 2; do\necho $i\ndone", "ls"];
        assert_eq!(history.lines(), kept);
        assert_eq!(History::new(file).lines(), kept);
    }

    #[test]
    fn a_long_file_is_cut() {
        let file = crate::testing::folder("history-long").join("history");
        std::fs::write(&file, "a\x1eb\n".repeat(2 * KEPT + 1)).unwrap();
        let history = History::new(file.clone());
        assert_eq!(history.lines(), vec!["a\nb"; KEPT]);
        assert_eq!(std::fs::read_to_string(file).unwrap(), "a\x1eb\n".repeat(KEPT));
    }

    #[test]
    fn the_first_unlock_brings_the_file_from_before() {
        let file = crate::testing::folder("history-locked").join("history");
        let history = History::new(file.clone());
        assert!(history.lines().is_empty());
        history.add("typed while locked");
        assert_eq!(history.lines(), ["typed while locked"]);
        std::fs::write(&file, "from before\n").unwrap();
        history.add("ls");
        assert_eq!(history.lines(), ["from before", "ls"]);
        history.clear();
        assert!(history.lines().is_empty());
        assert!(!file.exists());
    }
}
