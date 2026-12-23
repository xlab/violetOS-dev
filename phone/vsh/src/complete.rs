//! Tab: names of commands for the first word of a command, else of files.

use crate::builtins;
use crate::bytes::{from_os, to_os};
use crate::editor::Editor;
use crate::shell::{PATH, Shell};
use crate::width;
use std::path::Path;

/// Extends the word before the cursor. When it cannot, returns the choices to show.
pub fn complete(shell: &Shell, editor: &mut Editor) -> Option<String> {
    let before = editor.before();
    let Last { start, word, quote } = last_word(&before);
    let first = before[..start].trim_end().chars().last().is_none_or(|c| "|;&(".contains(c));
    let (typed, mut choices) = if first && !word.contains('/') {
        (word.clone(), commands(shell))
    } else if before[..start].trim_end().ends_with("open") {
        (word.clone(), names(Path::new("/apps")))
    } else {
        files(shell, &word, before[start..].starts_with('~'))
    };
    choices.retain(|choice| choice.starts_with(&typed) && (typed.starts_with('.') || !choice.starts_with('.')));
    choices.sort();
    choices.dedup();
    let common = common_start(&choices)?;
    let mut more = escape(&common[typed.len()..], quote);
    if choices.len() == 1 && !common.ends_with('/') {
        more.extend(quote);
        more.push(' ');
    }
    if !more.is_empty() {
        editor.insert(&more.chars().collect::<Vec<_>>());
        return None;
    }
    Some(columns(&choices, shell.tty.size().0))
}

/// The last word of a line that is still being typed.
#[derive(Debug, Default, PartialEq)]
struct Last {
    /// Where it begins, with its quote.
    start: usize,
    /// What it says, without quotes and backslashes.
    word: String,
    /// The quote that is still open.
    quote: Option<char>,
}

fn last_word(text: &str) -> Last {
    let (mut last, mut escaped) = (Last::default(), false);
    // Commands in quotes, `"$(`, that are still open.
    let mut commands = 0;
    for (at, c) in text.char_indices() {
        let begun = Last { start: at + 1, ..Last::default() };
        match last.quote {
            _ if escaped => {
                if last.quote.is_some() && !"$`\\\"".contains(c) {
                    last.word.push('\\');
                }
                last.word.push(c);
                escaped = false;
            }
            Some('"') if c == '(' && text[..at].ends_with('$') => {
                last = begun;
                commands += 1;
            }
            None if c == ')' && commands > 0 => {
                last = Last { quote: Some('"'), ..begun };
                commands -= 1;
            }
            Some(quote) if c == quote => last.quote = None,
            None | Some('"') if c == '\\' => escaped = true,
            None if matches!(c, '\'' | '"') => last.quote = Some(c),
            None if " \t\n|;&()<>=".contains(c) => last = begun,
            _ => last.word.push(c),
        }
    }
    last
}

fn commands(shell: &Shell) -> Vec<String> {
    let mut out: Vec<String> = builtins::names().map(String::from).collect();
    out.extend(shell.aliases.keys().cloned());
    out.extend(shell.functions.keys().cloned());
    for folder in shell.get("PATH").unwrap_or(PATH).split(':') {
        out.extend(names(Path::new(folder)));
    }
    out
}

fn names(folder: &Path) -> Vec<String> {
    let entries = folder.read_dir().into_iter().flatten().flatten();
    entries.map(|entry| from_os(entry.file_name())).collect()
}

/// `home`: the word begins with a `~` that is not quoted.
fn files(shell: &Shell, word: &str, home: bool) -> (String, Vec<String>) {
    let (folder, typed) = word.rsplit_once('/').map_or(("", word), |(folder, name)| (if folder.is_empty() { "/" } else { folder }, name));
    let folder = match folder.strip_prefix('~').filter(|_| home) {
        Some(rest) => format!("{}{rest}", shell.get("HOME").unwrap_or("/")),
        None => folder.into(),
    };
    let folder = shell.path(if folder.is_empty() { "." } else { &folder });
    let mut choices = names(&folder);
    for name in &mut choices {
        if folder.join(to_os(name)).is_dir() {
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

/// `text` as the shell reads it back, after an open quote or none.
fn escape(text: &str, quote: Option<char>) -> String {
    if quote == Some('\'') {
        return text.replace('\'', "'\\''");
    }
    let special = if quote.is_some() { "$`\\\"" } else { " \t\\'\"$`|;&()<>*?[#" };
    let mut out = String::new();
    for c in text.chars() {
        if special.contains(c) {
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
        for (text, start, word, quote) in [
            ("cat a\\ b", 4, "a b", None),
            ("a|b", 2, "b", None),
            ("ls ", 3, "", None),
            ("ls 'a b' c\"d; e", 9, "cd; e", Some('"')),
            ("ls 'a\\", 3, "a\\", Some('\'')),
            ("ls \"a\\$b\\c 'd", 3, "a$b\\c 'd", Some('"')),
            ("ls 'a b'/c", 3, "a b/c", None),
            ("echo \"in $(cat a", 15, "a", None),
            ("echo \"$(ls 'a') b", 15, " b", Some('"')),
        ] {
            assert_eq!(last_word(text), Last { start, word: word.into(), quote }, "{text}");
        }
    }

    #[test]
    fn completing() {
        let folder = crate::testing::folder("complete");
        std::fs::create_dir(folder.join("sub dir")).unwrap();
        for name in ["apple.txt", "apricot", ".hidden", "dirty.txt", "sub dir/it's $1"] {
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
        assert_eq!(run("cat \"sub d"), ("cat \"sub dir/".into(), None));
        assert_eq!(run("cat 'app"), ("cat 'apple.txt' ".into(), None));
        assert_eq!(run("cat \"sub dir/i"), ("cat \"sub dir/it's \\$1\" ".into(), None));
        assert_eq!(run("cat 'sub dir/i"), ("cat 'sub dir/it'\\''s $1' ".into(), None));
        assert_eq!(run("cat 'sub dir'/i"), ("cat 'sub dir'/it\\'s\\ \\$1 ".into(), None));
        assert_eq!(run("cat ~/ap"), ("cat ~/ap".into(), Some("apple.txt  apricot\n".into())));
        assert_eq!(run("cat \"~/app"), ("cat \"~/app".into(), None));
        assert_eq!(run("echo \"$(histo"), ("echo \"$(history ".into(), None));
    }
}
