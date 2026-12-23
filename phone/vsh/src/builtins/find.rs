//! find: names in folders below a path.

use super::{Call, number, unknown};
use crate::bytes::from_os;
use crate::glob::{self, Pattern};
use std::io::{self, Write};
use std::path::Path;

#[derive(Default)]
struct Wanted {
    /// (pattern, whatever case)
    names: Vec<(Pattern, bool)>,
    kinds: Vec<char>,
    /// (at least instead of at most, bytes)
    sizes: Vec<(bool, u64)>,
    depth: Option<usize>,
}

pub fn find(call: &mut Call) -> io::Result<i32> {
    let (mut paths, mut wanted) = (Vec::new(), Wanted::default());
    let mut args = call.args.iter();
    while let Some(arg) = args.next() {
        if matches!(arg.as_str(), "!" | "(") {
            return Err(unknown(&format!("no test {arg}")));
        }
        if !arg.starts_with('-') {
            paths.push(arg.clone());
            continue;
        }
        let value = args.next().ok_or_else(|| unknown(&format!("{arg} needs a value")))?;
        match arg.as_str() {
            "-name" => wanted.names.push((glob::plain(value), false)),
            "-iname" => wanted.names.push((glob::plain(&value.to_lowercase()), true)),
            "-type" if matches!(value.as_str(), "f" | "d") => wanted.kinds.extend(value.chars()),
            "-size" => wanted.sizes.push(size(value)?),
            "-maxdepth" => wanted.depth = Some(number(value)?),
            _ => return Err(unknown(&format!("no test {arg} {value}"))),
        }
    }
    if paths.is_empty() {
        paths.push(".".into());
    }
    for path in &paths {
        let result = std::fs::symlink_metadata(call.shell.path(path)).and_then(|_| walk(call, &wanted, path, &call.shell.path(path), 0));
        call.about(path, result)?;
    }
    Ok(0)
}

/// "+10k", "-1M", "+100c": more or less than so many bytes.
fn size(text: &str) -> io::Result<(bool, u64)> {
    let wrong = || unknown("-size needs +N or -N, with c, k or M");
    let (more, digits) = if let Some(rest) = text.strip_prefix('+') { (true, rest) } else { (false, text.strip_prefix('-').ok_or_else(wrong)?) };
    let unit = match digits.chars().last() {
        Some('c') => 1,
        Some('k') => 1024,
        Some('M') => 1 << 20,
        _ => return Err(wrong()),
    };
    Ok((more, digits[..digits.len() - 1].parse::<u64>().map_err(|_| wrong())? * unit))
}

fn walk(call: &mut Call, wanted: &Wanted, shown: &str, path: &Path, depth: usize) -> io::Result<()> {
    call.check()?;
    let about = std::fs::symlink_metadata(path)?;
    let name = from_os(path.file_name().unwrap_or_default());
    let named = wanted.names.iter().all(|(pattern, any_case)| glob::matches(pattern, &glob::characters(&if *any_case { name.to_lowercase() } else { name.to_string() })));
    let sized = wanted.sizes.iter().all(|&(more, bytes)| if more { about.len() > bytes } else { about.len() < bytes });
    if named && sized && wanted.kinds.iter().all(|kind| if *kind == 'd' { about.is_dir() } else { about.is_file() }) {
        writeln!(call.out, "{shown}")?;
    }
    if !about.is_dir() || wanted.depth.is_some_and(|most| depth >= most) {
        return Ok(());
    }
    let mut names: Vec<_> = path.read_dir()?.flatten().map(|entry| entry.file_name()).collect();
    names.sort();
    for name in names {
        let shown = format!("{}/{}", shown.trim_end_matches('/'), from_os(&name));
        let result = walk(call, wanted, &shown, &path.join(&name), depth + 1);
        call.about(&shown, result)?;
    }
    Ok(())
}
