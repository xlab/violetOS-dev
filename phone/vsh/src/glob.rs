//! `*`, `?` and `[a-z]` in names. A pattern is characters with a mark: quoted
//! ones stand for themselves.

use std::path::Path;

pub type Pattern = Vec<(char, bool)>;

pub fn is_pattern(pattern: &[(char, bool)]) -> bool {
    pattern.iter().any(|&(c, quoted)| !quoted && matches!(c, '*' | '?' | '['))
}

pub fn plain(text: &str) -> Pattern {
    text.chars().map(|c| (c, false)).collect()
}

pub fn matches(pattern: &[(char, bool)], name: &str) -> bool {
    let name: Vec<char> = name.chars().collect();
    let (mut p, mut n) = (0, 0);
    // Where to go on when a `*` has to take one character more.
    let mut star = None;
    while n < name.len() {
        match pattern.get(p) {
            Some(&('*', false)) => {
                star = Some((p, n));
                p += 1;
                continue;
            }
            Some(&('?', false)) => {
                p += 1;
                n += 1;
                continue;
            }
            Some(&('[', false)) => {
                if let Some((found, length)) = set(&pattern[p..], name[n]) {
                    if found {
                        p += length;
                        n += 1;
                        continue;
                    }
                } else if name[n] == '[' {
                    p += 1;
                    n += 1;
                    continue;
                }
            }
            Some(&(c, _)) if c == name[n] => {
                p += 1;
                n += 1;
                continue;
            }
            _ => {}
        }
        let Some((at, taken)) = star else { return false };
        star = Some((at, taken + 1));
        (p, n) = (at + 1, taken + 1);
    }
    pattern[p..].iter().all(|&(c, quoted)| c == '*' && !quoted)
}

/// Whether `c` is in the set that `pattern` begins with, and how long the set is written.
fn set(pattern: &[(char, bool)], c: char) -> Option<(bool, usize)> {
    let negated = matches!(pattern.get(1), Some(&('!' | '^', false)));
    let first = 1 + negated as usize;
    let end = first + 1 + pattern.get(first + 1..)?.iter().position(|&(c, quoted)| c == ']' && !quoted)?;
    let mut found = false;
    let mut at = first;
    while at < end {
        if at + 2 < end && pattern[at + 1] == ('-', false) {
            found |= (pattern[at].0..=pattern[at + 2].0).contains(&c);
            at += 3;
        } else {
            found |= pattern[at].0 == c;
            at += 1;
        }
    }
    Some((found != negated, end + 1))
}

/// The names that match, sorted; nothing when none does. `base` is where relative patterns start.
pub fn expand(pattern: &[(char, bool)], base: &str) -> Vec<String> {
    let text: String = pattern.iter().map(|&(c, _)| c).collect();
    let mut found = vec![if text.starts_with('/') { "/".to_string() } else { String::new() }];
    let parts: Vec<&[(char, bool)]> = pattern.split(|&(c, _)| c == '/').filter(|part| !part.is_empty()).collect();
    for (i, part) in parts.iter().enumerate() {
        let last = i + 1 == parts.len();
        let mut next = Vec::new();
        for prefix in found {
            let directory = Path::new(base).join(&prefix);
            if !is_pattern(part) {
                let name: String = part.iter().map(|&(c, _)| c).collect();
                if directory.join(&name).symlink_metadata().is_ok() {
                    next.push(prefix + &name);
                }
            } else if let Ok(entries) = directory.read_dir() {
                for entry in entries.flatten() {
                    let name = entry.file_name().to_string_lossy().into_owned();
                    let hidden = name.starts_with('.') && part[0].0 != '.';
                    if !hidden && matches(part, &name) && (last || directory.join(&name).is_dir()) {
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
        found.retain(|name| Path::new(base).join(name).is_dir());
        found.iter_mut().for_each(|name| name.push('/'));
    }
    found.sort();
    found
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
        ] {
            for name in yes {
                assert!(matches(&plain(pattern), name), "{pattern} {name}");
            }
            for name in no {
                assert!(!matches(&plain(pattern), name), "{pattern} {name}");
            }
        }
        assert!(!matches(&[('*', true)], "a") && matches(&[('*', true)], "*"));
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
        let run = |pattern: &str| expand(&plain(pattern), base);
        assert_eq!(run("a*/x*"), ["a1/x.txt", "a2/x.txt"]);
        assert_eq!(run("a*/"), ["a1/", "a2/"]);
        assert_eq!(run("a2/.x*"), ["a2/.x.txt"]);
        assert_eq!(run("a?"), ["a1", "a2", "a3"]);
        assert_eq!(run(&format!("{base}/*/x.t?t")), [format!("{base}/a1/x.txt"), format!("{base}/a2/x.txt")]);
        assert!(run("z*").is_empty());
    }
}
