//! Tab: names of commands for the first word of a command, else of files.

use crate::builtins;
use crate::editor::Editor;
use crate::shell::Shell;
use crate::width;
use std::path::Path;

/// Extends the word before the cursor. When it cannot, returns the choices to show.
pub fn complete(shell: &Shell, editor: &mut Editor) -> Option<String> {
    let before = editor.before();
    let (start, word) = last_word(&before);
    let first = before[..start].trim_end().chars().last().is_none_or(|c| "|;&(".contains(c));
    let (typed, mut choices) = if first && !word.contains('/') {
        (word.clone(), commands(shell))
    } else if before[..start].trim_end().ends_with("open") {
        (word.clone(), names(Path::new("/apps")))
    } else {
        files(shell, &word)
    };
    choices.retain(|choice| choice.starts_with(&typed) && (typed.starts_with('.') || !choice.starts_with('.')));
    choices.sort();
    choices.dedup();
    let common = common_start(&choices)?;
    let mut more = escape(&common[typed.len()..]);
    if choices.len() == 1 && !common.ends_with('/') {
        more.push(' ');
    }
    if !more.is_empty() {
        editor.insert(&more.chars().collect::<Vec<_>>());
        return None;
    }
    Some(columns(&choices, shell.tty.size().0))
}

/// Where the last word begins, and what it says without its backslashes.
fn last_word(text: &str) -> (usize, String) {
    let (mut start, mut word, mut escaped) = (0, String::new(), false);
    for (at, c) in text.char_indices() {
        if escaped {
            word.push(c);
            escaped = false;
        } else if c == '\\' {
            escaped = true;
        } else if " \t\n|;&()<>=".contains(c) {
            (start, word) = (at + 1, String::new());
        } else {
            word.push(c);
        }
    }
    (start, word)
}

fn commands(shell: &Shell) -> Vec<String> {
    let mut out: Vec<String> = builtins::names().map(String::from).collect();
    out.extend(shell.aliases.keys().cloned());
    for folder in shell.get("PATH").unwrap_or("/bin").split(':') {
        out.extend(names(Path::new(folder)));
    }
    out
}

fn names(folder: &Path) -> Vec<String> {
    let entries = folder.read_dir().into_iter().flatten().flatten();
    entries.map(|entry| entry.file_name().to_string_lossy().into_owned()).collect()
}

fn files(shell: &Shell, word: &str) -> (String, Vec<String>) {
    let (folder, typed) = word.rsplit_once('/').map_or(("", word), |(folder, name)| (if folder.is_empty() { "/" } else { folder }, name));
    let folder = match folder.strip_prefix('~') {
        Some(rest) => format!("{}{rest}", shell.get("HOME").unwrap_or("/")),
        None => folder.into(),
    };
    let folder = shell.path(&folder);
    let mut choices = names(&folder);
    for name in &mut choices {
        if folder.join(&*name).is_dir() {
            name.push('/');
        }
    }
    (typed.into(), choices)
}

fn common_start(choices: &[String]) -> Option<String> {
    let first = choices.first()?;
    let shared = |other: &String| first.char_indices().zip(other.chars()).find(|((_, a), b)| a != b).map_or(first.len().min(other.len()), |((at, _), _)| at);
    let length = choices.iter().map(shared).min()?;
    Some(first[..length].into())
}

fn escape(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        if " \t\\'\"$`|;&()<>*?[#".contains(c) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// Names below each other, as many next to each other as fit.
pub fn columns(names: &[String], cols: usize) -> String {
    let wide = names.iter().map(|name| width::text(name)).max().unwrap_or(0) + 2;
    let across = (cols / wide).max(1);
    let down = names.len().div_ceil(across);
    let mut out = String::new();
    for row in 0..down {
        let mut line = String::new();
        for name in names.iter().skip(row).step_by(down) {
            line += name;
            line += &" ".repeat(wide - width::text(name));
        }
        out += line.trim_end();
        out.push('\n');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_word_before_the_cursor() {
        assert_eq!(last_word("cat a\\ b"), (4, "a b".into()));
        assert_eq!(last_word("a|b"), (2, "b".into()));
        assert_eq!(last_word("ls "), (3, "".into()));
    }

    #[test]
    fn completing() {
        let folder = crate::testing::folder("complete");
        std::fs::create_dir(folder.join("sub dir")).unwrap();
        for name in ["apple.txt", "apricot", ".hidden"] {
            std::fs::write(folder.join(name), "").unwrap();
        }
        let shell = crate::testing::shell(&folder);
        let run = |line: &str| {
            let mut editor = Editor::new("$ ".into(), 2, 80, Vec::new());
            editor.insert(&line.chars().collect::<Vec<_>>());
            let listing = complete(&shell, &mut editor);
            (editor.before(), listing)
        };
        assert_eq!(run("cat a"), ("cat ap".into(), None));
        assert_eq!(run("cat ap"), ("cat ap".into(), Some("apple.txt  apricot\n".into())));
        assert_eq!(run("cat app"), ("cat apple.txt ".into(), None));
        assert_eq!(run("cat .h"), ("cat .hidden ".into(), None));
        assert_eq!(run("ls ./s"), ("ls ./sub\\ dir/".into(), None));
        assert_eq!(run("true | histo"), ("true | history ".into(), None));
        assert_eq!(run("cat zz"), ("cat zz".into(), None));
    }
}
