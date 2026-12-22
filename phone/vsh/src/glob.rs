//! `*`, `?` and `[a-z]` in names. A pattern is characters with a mark: quoted
//! ones stand for themselves.

use crate::bytes::{byte, from_os, to_os};
use crate::shell::Options;
use std::path::{Path, PathBuf};

pub type Pattern = Vec<(char, bool)>;

pub fn is_pattern(pattern: &[(char, bool)]) -> bool {
    // A `[` alone is a command.
    let closed = |at: usize| pattern[at + 1..].contains(&(']', false));
    pattern.iter().enumerate().any(|(at, &(c, quoted))| !quoted && (matches!(c, '*' | '?') || (c == '[' && closed(at))))
}

pub fn plain(text: &str) -> Pattern {
    text.chars().map(|c| (c, false)).collect()
}

/// As text, with a `\` before what is quoted and would mean something else.
pub fn written(pattern: &[(char, bool)]) -> String {
    pattern.iter().flat_map(|&(c, quoted)| (quoted && "*?[]\\".contains(c)).then_some('\\').into_iter().chain([c])).collect()
}

/// `[[:space:]]` in a pattern, `[:space:]` for `tr`.
#[allow(clippy::type_complexity)]
pub const CLASSES: [(&str, fn(&char) -> bool); 12] = [
    ("[:alpha:]", |c| c.is_alphabetic()),
    ("[:digit:]", |c| c.is_ascii_digit()),
    ("[:alnum:]", |c| c.is_alphanumeric()),
    ("[:upper:]", |c| c.is_uppercase()),
    ("[:lower:]", |c| c.is_lowercase()),
    ("[:space:]", |c| c.is_whitespace()),
    ("[:blank:]", |c| matches!(c, ' ' | '\t')),
    ("[:punct:]", |c| c.is_ascii_punctuation()),
    ("[:cntrl:]", |c| c.is_control()),
    ("[:print:]", |c| !c.is_control()),
    ("[:graph:]", |c| !c.is_control() && !c.is_whitespace()),
    ("[:xdigit:]", |c| c.is_ascii_hexdigit()),
];

/// Whether the pattern is that of the whole text. `any_case`: an A may be an a.
pub fn matches_as(pattern: &[(char, bool)], text: &[char], any_case: bool) -> bool {
    if !any_case {
        return matches(pattern, text);
    }
    let (mut pattern, mut text) = (pattern.to_vec(), text.to_vec());
    make_small(&mut pattern, &mut text);
    matches(&pattern, &text)
}

pub fn make_small(pattern: &mut [(char, bool)], text: &mut [char]) {
    let small = |c: &mut char| *c = c.to_lowercase().next().unwrap_or(*c);
    pattern.iter_mut().map(|(c, _)| c).for_each(small);
    text.iter_mut().for_each(small);
}

pub fn matches(pattern: &[(char, bool)], text: &[char]) -> bool {
    prefix(pattern, text, true) == Some(text.len())
}

/// How many characters at the start of `text` match: the most, or the fewest.
pub fn prefix(pattern: &[(char, bool)], text: &[char], most: bool) -> Option<usize> {
    let mut found = None;
    // Every place in the pattern that the text so far may have come to.
    let mut places = vec![0];
    for length in 0..=text.len() {
        let mut i = 0;
        while let Some(&place) = places.get(i) {
            // A `*` may be nothing.
            if pattern.get(place) == Some(&('*', false)) && !places.contains(&(place + 1)) {
                places.push(place + 1);
            }
            i += 1;
        }
        if places.contains(&pattern.len()) {
            found = Some(length);
            if !most {
                break;
            }
        }
        let Some(&c) = text.get(length) else { break };
        let mut next = Vec::with_capacity(places.len());
        for place in places {
            if let Some(place) = step(pattern, place, c).filter(|place| !next.contains(place)) {
                next.push(place);
            }
        }
        if next.is_empty() {
            break;
        }
        places = next;
    }
    found
}

/// The place after `c`, when it fits at this one.
fn step(pattern: &[(char, bool)], place: usize, c: char) -> Option<usize> {
    match *pattern.get(place)? {
        ('*', false) => Some(place),
        ('?', false) => Some(place + 1),
        ('[', false) if let Some((found, length)) = set(&pattern[place..], c) => found.then_some(place + length),
        (wanted, _) => (wanted == c).then_some(place + 1),
    }
}

/// Whether `c` is in the set that `pattern` begins with, and how long the set is written.
fn set(pattern: &[(char, bool)], c: char) -> Option<(bool, usize)> {
    let negated = matches!(pattern.get(1), Some(&('!' | '^', false)));
    let first = 1 + negated as usize;
    let (mut found, mut at) = (false, first);
    loop {
        let rest = pattern.get(at..)?;
        let &(from, quoted) = rest.first()?;
        if from == ']' && !quoted && at > first {
            return Some((found != negated, at + 1));
        }
        let class = CLASSES.iter().find(|(name, _)| rest.len() > name.len() && name.chars().zip(rest).all(|(c, &(wanted, _))| c == wanted));
        if let Some((name, is)) = class {
            // A byte that is no character is none of these.
            found |= is(&c) && byte(c).is_none();
            at += name.len();
        } else if let Some(&[(_, _), ('-', false), (to, quoted), ..]) = rest.get(..3)
            && (to != ']' || quoted)
        {
            found |= (from..=to).contains(&c);
            at += 3;
        } else {
            found |= from == c;
            at += 1;
        }
    }
}

/// The names that match, sorted; nothing when none does. `base` is where relative patterns start.
pub fn expand(pattern: &[(char, bool)], base: &str, options: &Options) -> Vec<String> {
    let text: String = pattern.iter().map(|&(c, _)| c).collect();
    let path = |name: &str| -> PathBuf { Path::new(&to_os(base)).join(to_os(name)) };
    let mut found = vec![if text.starts_with('/') { "/".to_string() } else { String::new() }];
    let parts: Vec<&[(char, bool)]> = pattern.split(|&(c, _)| c == '/').filter(|part| !part.is_empty()).collect();
    for (i, part) in parts.iter().enumerate() {
        let last = i + 1 == parts.len();
        let mut next = Vec::new();
        if options.globstar && **part == [('*', false); 2] {
            while let Some(folder) = found.pop() {
                for name in names(&path(&folder)).filter(|name| options.dotglob || !name.starts_with('.')) {
                    if path(&folder).join(to_os(&name)).is_dir() {
                        found.push(format!("{folder}{name}/"));
                    }
                    if last {
                        next.push(format!("{folder}{name}"));
                    }
                }
                if !last {
                    next.push(folder);
                }
            }
            found = next;
            continue;
        }
        for prefix in found {
            let directory = path(&prefix);
            if !is_pattern(part) {
                let name: String = part.iter().map(|&(c, _)| c).collect();
                if directory.join(to_os(&name)).symlink_metadata().is_ok() {
                    next.push(prefix + &name);
                }
            } else {
                for name in names(&directory) {
                    let hidden = name.starts_with('.') && part[0].0 != '.' && !options.dotglob;
                    if !hidden && matches_as(part, &characters(&name), options.nocaseglob) && (last || directory.join(to_os(&name)).is_dir()) {
                        next.push(format!("{prefix}{name}"));
                    }
                }
            }
        }
        if !last {
            next.iter_mut().for_each(|name| name.push('/'));
        }
        found = next;
    }
    if text.ends_with('/') {
        found.retain(|name| path(name).is_dir());
        found.iter_mut().for_each(|name| name.push('/'));
    }
    found.sort();
    found
}

fn names(folder: &Path) -> impl Iterator<Item = String> {
    folder.read_dir().into_iter().flatten().flatten().map(|entry| from_os(entry.file_name()))
}

pub fn characters(text: &str) -> Vec<char> {
    text.chars().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn patterns() {
        for (pattern, yes, no) in [
            ("*", &["", "a", "a.b"][..], &[][..]),
            ("a*b*c", &["abc", "axxbyyc", "abcbc"], &["ab", "abcd"]),
            ("?.[ch]", &["a.c", "日.h"], &["a.d", "ab.c", ".c"]),
            ("[!a-c]x", &["dx", "-x"], &["ax", "cx", "x"]),
            ("[]a]", &["]", "a"], &["b", "[]a]"]),
            ("[a", &["[a"], &["a"]),
            ("x[[:digit:]_-]", &["x1", "x_", "x-"], &["xa", "x:", "x["]),
            ("[![:space:]]*", &["a b"], &[" a", ""]),
        ] {
            for name in yes {
                assert!(matches(&plain(pattern), &characters(name)), "{pattern} {name}");
            }
            for name in no {
                assert!(!matches(&plain(pattern), &characters(name)), "{pattern} {name}");
            }
        }
        assert!(!matches(&[('*', true)], &['a']) && matches(&[('*', true)], &['*']));
        for (pattern, text, fewest, most) in [("a*", "abab", Some(1), Some(4)), ("*b", "abab", Some(2), Some(4)), ("", "a", Some(0), Some(0)), ("b", "a", None, None)] {
            let run = |longest| prefix(&plain(pattern), &characters(text), longest);
            assert_eq!((run(false), run(true)), (fewest, most), "{pattern}");
        }
    }

    #[test]
    fn names_from_directories() {
        let base = crate::testing::folder("glob");
        for file in ["a1/x.txt", "a2/x.txt", "a2/.x.txt", "b", "a3"] {
            let path = base.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, "").unwrap();
        }
        let base = base.to_str().unwrap();
        let mut options = Options::default();
        let run = |pattern: &str, options: &Options| expand(&plain(pattern), base, options);
        assert_eq!(run("a*/x*", &options), ["a1/x.txt", "a2/x.txt"]);
        assert_eq!(run("a*/", &options), ["a1/", "a2/"]);
        assert_eq!(run("a2/.x*", &options), ["a2/.x.txt"]);
        assert_eq!(run("a?", &options), ["a1", "a2", "a3"]);
        assert_eq!(run(&format!("{base}/*/x.t?t"), &options), [format!("{base}/a1/x.txt"), format!("{base}/a2/x.txt")]);
        assert!(run("z*", &options).is_empty());
        options.globstar = true;
        assert_eq!(run("**/x*", &options), ["a1/x.txt", "a2/x.txt"]);
        options.dotglob = true;
        assert_eq!(run("**", &options), ["a1", "a1/x.txt", "a2", "a2/.x.txt", "a2/x.txt", "a3", "b"]);
    }
}
