//! Lines typed in any pane, kept in the shell's folder over restarts.

use std::fs::OpenOptions;
use std::io::Write;
use std::path::PathBuf;
use std::sync::Mutex;

const KEPT: usize = 1000;

pub struct History {
    file: PathBuf,
    lines: Mutex<Vec<String>>,
}

impl History {
    pub fn load(file: PathBuf) -> History {
        let text = std::fs::read(&file).unwrap_or_default();
        let mut lines: Vec<String> = String::from_utf8_lossy(&text).lines().map(String::from).collect();
        if lines.len() > 2 * KEPT {
            lines.drain(..lines.len() - KEPT);
            let _ = std::fs::write(&file, lines.join("\n") + "\n");
        }
        History { file, lines: Mutex::new(lines) }
    }

    pub fn add(&self, line: &str) {
        let mut lines = self.lines.lock().unwrap();
        if line.trim().is_empty() || lines.last().is_some_and(|last| last == line) {
            return;
        }
        lines.push(line.into());
        // Without a place to keep it the line is still there until the restart.
        if let Ok(mut file) = OpenOptions::new().append(true).create(true).open(&self.file) {
            let _ = file.write_all(format!("{line}\n").as_bytes());
        }
    }

    pub fn lines(&self) -> Vec<String> {
        self.lines.lock().unwrap().clone()
    }

    pub fn clear(&self) {
        self.lines.lock().unwrap().clear();
        let _ = std::fs::remove_file(&self.file);
    }
}
