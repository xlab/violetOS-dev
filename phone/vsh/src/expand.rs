//! From words as written to the strings a command gets.

use crate::glob::{self, Pattern};
use crate::parse::{List, Part, Word};
use crate::shell::Shell;
use crate::streams::{Output, Streams};
use std::sync::{Arc, Mutex};

impl Shell {
    /// Variables and commands replaced, the results split at spaces, patterns matched.
    pub fn words(&mut self, words: &[Word], io: &Streams) -> Vec<String> {
        let mut out = Vec::new();
        for word in words {
            for field in self.fields(word, io) {
                let names = if glob::is_pattern(&field) { glob::expand(&field, &self.cwd) } else { Vec::new() };
                if names.is_empty() {
                    out.push(field.into_iter().map(|(c, _)| c).collect());
                } else {
                    out.extend(names);
                }
            }
        }
        out
    }

    /// Replaced, but neither split nor matched: the value of `NAME=`, a file after `>`.
    pub fn text(&mut self, word: &Word, io: &Streams) -> String {
        let mut out = String::new();
        for part in &self.with_home(word).0 {
            match part {
                Part::Text { text, .. } => out.push_str(text),
                Part::Variable { name, other, .. } => out.push_str(&self.variable(name, other.as_ref(), io)),
                Part::Command { list, .. } => out.push_str(&self.substitute(list, io)),
            }
        }
        out
    }

    fn fields(&mut self, word: &Word, io: &Streams) -> Vec<Pattern> {
        let mut fields: Vec<Pattern> = Vec::new();
        // Whether the next text goes on with the last field.
        let mut open = false;
        let mut add = |text: &str, quoted: bool, split: bool| {
            if !split || text.is_empty() {
                if !quoted && text.is_empty() {
                    return;
                }
                if !std::mem::replace(&mut open, true) {
                    fields.push(Pattern::new());
                }
                fields.last_mut().unwrap().extend(text.chars().map(|c| (c, quoted)));
                return;
            }
            for c in text.chars() {
                if c.is_ascii_whitespace() {
                    open = false;
                    continue;
                }
                if !std::mem::replace(&mut open, true) {
                    fields.push(Pattern::new());
                }
                fields.last_mut().unwrap().push((c, false));
            }
        };
        for part in &self.with_home(word).0 {
            match part {
                Part::Text { text, quoted } => add(text, *quoted, false),
                Part::Variable { name, quoted: true, .. } if name == "@" => {
                    for (i, argument) in self.arguments.iter().skip(1).enumerate() {
                        if i > 0 {
                            add(" ", false, true);
                        }
                        add(argument, true, false);
                    }
                }
                Part::Variable { name, other, quoted } => add(&self.variable(name, other.as_ref(), io), *quoted, !quoted),
                Part::Command { list, quoted } => add(&self.substitute(list, io), *quoted, !quoted),
            }
        }
        fields
    }

    /// `~` and `~/...`
    fn with_home(&self, word: &Word) -> Word {
        let mut word = word.clone();
        if let Some(Part::Text { text, quoted: false }) = word.0.first()
            && let Some(rest) = text.strip_prefix('~')
            && (rest.starts_with('/') || (rest.is_empty() && word.0.len() == 1))
        {
            let rest = Part::Text { text: rest.into(), quoted: false };
            let home = Part::Text { text: self.get("HOME").unwrap_or("/").into(), quoted: true };
            word.0.splice(0..1, [home, rest]);
        }
        word
    }

    fn variable(&mut self, name: &str, other: Option<&Word>, io: &Streams) -> String {
        let value = match name {
            "?" => self.status.to_string(),
            "$" => std::process::id().to_string(),
            "#" => (self.arguments.len() - 1).to_string(),
            "@" | "*" => self.arguments[1..].join(" "),
            _ => match name.parse::<usize>() {
                Ok(at) => self.arguments.get(at).cloned().unwrap_or_default(),
                Err(_) => self.get(name).unwrap_or_default().to_string(),
            },
        };
        match other {
            Some(other) if value.is_empty() => self.text(other, io),
            _ => value,
        }
    }

    fn substitute(&mut self, list: &List, io: &Streams) -> String {
        let output = Arc::new(Mutex::new(Vec::new()));
        let mut shell = self.clone();
        self.substituted = shell.run(list, &Streams { out: Output::Text(output.clone()), ..io.clone() });
        let output = std::mem::take(&mut *output.lock().unwrap());
        String::from_utf8_lossy(&output).trim_end_matches('\n').to_string()
    }
}
