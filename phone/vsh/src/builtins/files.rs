//! Files and folders.

use super::session::time_text;
use super::{Builtin, Call, Options, human, usage};
use crate::bytes::{from_os, to_os};
use crate::complete::columns;
use crate::shell::{Shell, why};
use std::fs::{self, Metadata, OpenOptions};
use std::io::{self, ErrorKind, Read, Write};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

pub const BUILTINS: &[Builtin] = &[
    Builtin { name: "ls", usage: "[-a] [-l] [-h] [-R] [-t] [-S] [-r] [-1] [-d] [-F] [PATH]..", run: ls },
    Builtin { name: "find", usage: "[PATH].. [-name|-iname PATTERN] [-type f|d] [-size +N] [-maxdepth N]", run: super::find::find },
    Builtin { name: "cp", usage: "[-r] FROM.. TO", run: cp },
    Builtin { name: "mv", usage: "FROM.. TO", run: mv },
    Builtin { name: "rm", usage: "[-r] [-f] PATH..", run: rm },
    Builtin { name: "mkdir", usage: "[-p] FOLDER..", run: mkdir },
    Builtin { name: "rmdir", usage: "FOLDER..", run: rmdir },
    Builtin { name: "touch", usage: "FILE..", run: touch },
    Builtin { name: "stat", usage: "PATH..", run: stat },
    Builtin { name: "du", usage: "[-s] [-h] [PATH]..", run: du },
    Builtin { name: "basename", usage: "PATH [ENDING] | -a [-s ENDING] PATH..", run: basename },
    Builtin { name: "dirname", usage: "PATH..", run: dirname },
    Builtin { name: "realpath", usage: "[-e | -m] PATH..  -e: it is there, -m: nothing of it need be", run: realpath },
    Builtin { name: "sha256sum", usage: "[FILE]..", run: super::hash::sha256sum },
];

// ---------------------------------------------------------------- ls

struct Entry {
    name: String,
    about: Metadata,
}

fn ls(call: &mut Call) -> io::Result<i32> {
    let options = call.options("alhRtSr1dF", "")?;
    let paths = if options.rest.is_empty() { vec![".".to_string()] } else { options.rest.clone() };
    let (mut files, mut folders) = (Vec::new(), Vec::new());
    for name in &paths {
        match fs::metadata(call.shell.path(name)) {
            Ok(about) if about.is_dir() && !options.has('d') => folders.push(name.clone()),
            Ok(about) => files.push(Entry { name: name.clone(), about }),
            Err(error) => call.complain(&format!("{name}: {}", why(&error))),
        }
    }
    let titles = paths.len() > 1 || options.has('R');
    let mut blank = !files.is_empty();
    if blank {
        list(call, &options, files)?;
    }
    folders.reverse();
    while let Some(folder) = folders.pop() {
        call.check()?;
        let entries = match read_folder(&call.shell.path(&folder)) {
            Ok(entries) => entries,
            Err(error) => {
                call.complain(&format!("{folder}: {}", why(&error)));
                continue;
            }
        };
        let entries: Vec<Entry> = entries.into_iter().filter(|entry| options.has('a') || !entry.name.starts_with('.')).collect();
        if std::mem::replace(&mut blank, true) {
            writeln!(call.out)?;
        }
        if titles {
            writeln!(call.out, "{folder}:")?;
        }
        if options.has('R') {
            let inside = entries.iter().rev().filter(|entry| entry.about.is_dir());
            folders.extend(inside.map(|entry| format!("{}/{}", folder.trim_end_matches('/'), entry.name)));
        }
        list(call, &options, entries)?;
    }
    Ok(0)
}

/// Sorted by name; what cannot be looked at is left out.
fn read_folder(path: &Path) -> io::Result<Vec<Entry>> {
    let mut entries: Vec<Entry> = path
        .read_dir()?
        .flatten()
        .filter_map(|entry| Some(Entry { name: from_os(entry.file_name()), about: entry.metadata().ok()? }))
        .collect();
    entries.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(entries)
}

fn list(call: &mut Call, options: &Options, mut entries: Vec<Entry>) -> io::Result<()> {
    if options.has('t') {
        entries.sort_by_key(|entry| std::cmp::Reverse(entry.about.mtime()));
    }
    if options.has('S') {
        entries.sort_by_key(|entry| std::cmp::Reverse(entry.about.len()));
    }
    if options.has('r') {
        entries.reverse();
    }
    let tty = call.tty_size();
    let mark = |entry: &Entry| match () {
        () if !options.has('F') => "",
        () if entry.about.is_dir() => "/",
        () if entry.about.is_file() && entry.about.mode() & 0o111 != 0 => "*",
        () => "",
    };
    let coloured = |entry: &Entry| {
        let colour = if entry.about.is_dir() { "34" } else if entry.about.mode() & 0o111 != 0 { "32" } else { "" };
        if tty.is_none() || colour.is_empty() { entry.name.clone() } else { format!("\x1b[{colour}m{}\x1b[0m", entry.name) }
    };
    if options.has('l') {
        let zone = call.shell.get("TZ").unwrap_or("UTC0").to_string();
        let sizes: Vec<String> = entries.iter().map(|entry| if options.has('h') { human(entry.about.len()) } else { entry.about.len().to_string() }).collect();
        let wide = sizes.iter().map(String::len).max().unwrap_or(0);
        for (entry, size) in entries.iter().zip(sizes) {
            let time = time_text(entry.about.mtime(), "%Y-%m-%d %H:%M", &zone);
            writeln!(call.out, "{} {size:>wide$} {time} {}{}", mode(&entry.about), coloured(entry), mark(entry))?;
        }
        return Ok(());
    }
    if let Some((cols, _)) = tty.filter(|_| !options.has('1')) {
        // Laid out by the names, coloured after: escapes take no columns.
        let names: Vec<String> = entries.iter().map(|entry| entry.name.clone() + mark(entry)).collect();
        let mut text = columns(&names, cols);
        if entries.iter().all(|entry| !entry.name.contains(['\n', ' '])) {
            text = text.split_inclusive([' ', '\n']).map(|cell| {
                let name = cell.trim_end();
                let entry = entries.iter().find(|entry| !name.is_empty() && entry.name.clone() + mark(entry) == name);
                entry.map_or(cell.to_string(), |entry| format!("{}{}", coloured(entry), &cell[entry.name.len()..]))
            }).collect();
        }
        return write!(call.out, "{text}");
    }
    for entry in &entries {
        writeln!(call.out, "{}{}", entry.name, mark(entry))?;
    }
    Ok(())
}

/// "drwxr-xr-x"
fn mode(about: &Metadata) -> String {
    let kind = if about.is_dir() { 'd' } else if about.is_file() { '-' } else { 'c' };
    let bits = (0..9).map(|i| if about.mode() >> (8 - i) & 1 == 1 { b"rwx"[i % 3] as char } else { '-' });
    std::iter::once(kind).chain(bits).collect()
}

fn stat(call: &mut Call) -> io::Result<i32> {
    let options = call.options("", "")?;
    if options.rest.is_empty() {
        return Err(usage("needs a path"));
    }
    for name in &options.rest {
        match fs::metadata(call.shell.path(name)) {
            Ok(about) => {
                let zone = call.shell.get("TZ").unwrap_or("UTC0").to_string();
                let time = time_text(about.mtime(), "%Y-%m-%d %H:%M:%S %Z", &zone);
                writeln!(call.out, "{name}\n  {} ({:04o})  {} bytes  {time}", mode(&about), about.mode() & 0o7777, about.len())?;
            }
            Err(error) => call.complain(&format!("{name}: {}", why(&error))),
        }
    }
    Ok(0)
}

// ---------------------------------------------------------------- names

fn basename(call: &mut Call) -> io::Result<i32> {
    let options = call.leading_options("a", "s")?;
    let (names, ending) = match options.rest.as_slice() {
        names if options.has('a') || options.value('s').is_some() => (names, options.value('s').unwrap_or("")),
        [name, ending] => (std::slice::from_ref(name), ending.as_str()),
        names @ ([] | [_]) => (names, ""),
        _ => return Err(usage("needs -a for several paths")),
    };
    if names.is_empty() {
        return Err(usage("needs a path"));
    }
    for name in names {
        let last = name.trim_end_matches('/').rsplit('/').next().unwrap_or_default();
        // "/" is its own name.
        let last = if last.is_empty() { &name[..name.len().min(1)] } else { last };
        writeln!(call.out, "{}", last.strip_suffix(ending).filter(|rest| !rest.is_empty()).unwrap_or(last))?;
    }
    Ok(0)
}

fn dirname(call: &mut Call) -> io::Result<i32> {
    let options = call.options("", "")?;
    if options.rest.is_empty() {
        return Err(usage("needs a path"));
    }
    for name in &options.rest {
        let folder = match name.trim_end_matches('/').rsplit_once('/') {
            Some((folder, _)) if !folder.trim_end_matches('/').is_empty() => folder.trim_end_matches('/'),
            None if !name.starts_with('/') => ".",
            _ => "/",
        };
        writeln!(call.out, "{folder}")?;
    }
    Ok(0)
}

fn realpath(call: &mut Call) -> io::Result<i32> {
    let options = call.options("emq", "")?;
    if options.rest.is_empty() {
        return Err(usage("needs a path"));
    }
    let mut status = 0;
    for name in &options.rest {
        let path = call.shell.path(name);
        // The phone has no links to look through, and may refuse to look. Only the end of a path may be missing.
        let known = path.exists() || options.has('m') || (!options.has('e') && path.parent().is_some_and(Path::is_dir));
        match fs::canonicalize(&path).or_else(|error| if known { Ok(path) } else { Err(error) }) {
            Ok(path) => writeln!(call.out, "{}", from_os(path))?,
            Err(_) if options.has('q') => status = 1,
            Err(error) => call.complain(&format!("{name}: {}", why(&error))),
        }
    }
    Ok(status)
}

// ---------------------------------------------------------------- changing

/// The end of a path, without the slashes after it.
fn last(name: &str) -> &str {
    name.trim_end_matches('/').rsplit('/').next().unwrap_or_default()
}

/// `NAME/` is a folder or nothing, never a file.
fn no_file_with_slash(shell: &Shell, name: &str) -> io::Result<()> {
    let path = shell.path(name);
    if !name.ends_with('/') || path.is_dir() {
        return Ok(());
    }
    fs::symlink_metadata(&path).and(Err(io::Error::from_raw_os_error(libc::ENOTDIR)))
}

/// Neither `.` nor `..`, and not everything: a variable without a value makes `/` of "$FOLDER/".
pub fn protect(shell: &Shell, name: &str) -> io::Result<()> {
    if matches!(last(name), "." | "..") || shell.path(name) == Path::new("/") {
        return Err(usage("is not to be moved or removed"));
    }
    no_file_with_slash(shell, name)
}

/// The last argument, and whether it is a folder that the others go into. `new/` can only become a folder.
fn destination(call: &Call, rest: &[String]) -> io::Result<(PathBuf, bool)> {
    let [froms @ .., to] = rest else { return Err(usage("needs FROM and TO")) };
    let path = call.shell.path(to);
    let inside = path.is_dir();
    let folder = |name: &String| call.shell.path(name).is_dir();
    match froms {
        [] => Err(usage("needs FROM and TO")),
        _ if inside => Ok((path, true)),
        [from] if folder(from) || !(to.ends_with('/') || last(to) == ".") => Ok((path, false)),
        _ => Err(usage(&format!("{to} is not a folder"))),
    }
}

fn cp(call: &mut Call) -> io::Result<i32> {
    let options = call.options("rRf", "")?;
    let deep = options.has('r') || options.has('R');
    let (to, inside) = destination(call, &options.rest)?;
    for name in &options.rest[..options.rest.len() - 1] {
        let from = call.shell.path(name);
        // What is in FOLDER/. goes there without a folder of its own.
        let to = if inside && !matches!(last(name), "." | "..") { to.join(from.file_name().unwrap_or_default()) } else { to.clone() };
        let result = if from.is_dir() && !deep { Err(usage("is a folder; -r copies it")) } else { no_file_with_slash(call.shell, name).and_then(|()| copy(call, &from, &to)) };
        call.about(name, result)?;
    }
    Ok(0)
}

fn copy(call: &Call, from: &Path, to: &Path) -> io::Result<()> {
    call.check()?;
    if from == to || (from.is_dir() && to.starts_with(from)) {
        return Err(usage("cannot be copied into itself"));
    }
    if !from.is_dir() {
        let mut reader = fs::File::open(from)?;
        let mut writer = fs::File::create(to)?;
        let mut buffer = vec![0; 64 << 10];
        loop {
            call.check()?;
            match reader.read(&mut buffer)? {
                0 => return Ok(()),
                count => writer.write_all(&buffer[..count])?,
            }
        }
    }
    fs::create_dir(to).or_else(|error| if to.is_dir() { Ok(()) } else { Err(error) })?;
    for entry in read_folder(from)? {
        copy(call, &from.join(to_os(&entry.name)), &to.join(to_os(&entry.name)))?;
    }
    Ok(())
}

fn mv(call: &mut Call) -> io::Result<i32> {
    let options = call.options("f", "")?;
    let (to, inside) = destination(call, &options.rest)?;
    for name in &options.rest[..options.rest.len() - 1] {
        let from = call.shell.path(name);
        let to = if inside { to.join(from.file_name().unwrap_or_default()) } else { to.clone() };
        let other = || if from == to && from.exists() { Err(io::Error::other("is that file already")) } else { Ok(()) };
        // /tmp and /data are not one file system.
        let result = protect(call.shell, name).and_then(|()| other()).and_then(|()| fs::rename(&from, &to)).or_else(|error| match error.kind() {
            ErrorKind::CrossesDevices => copy(call, &from, &to).and_then(|()| remove(call, &from)),
            _ => Err(error),
        });
        call.about(name, result)?;
    }
    Ok(0)
}

fn remove(call: &Call, path: &Path) -> io::Result<()> {
    call.check()?;
    if !fs::symlink_metadata(path)?.is_dir() {
        return fs::remove_file(path);
    }
    for entry in read_folder(path)? {
        remove(call, &path.join(to_os(&entry.name)))?;
    }
    fs::remove_dir(path)
}

fn rm(call: &mut Call) -> io::Result<i32> {
    let options = call.options("rRf", "")?;
    if options.rest.is_empty() && !options.has('f') {
        return Err(usage("needs a path"));
    }
    for name in &options.rest {
        let path = call.shell.path(name);
        let result = if path.is_dir() && !options.has('r') && !options.has('R') {
            Err(usage("is a folder; -r removes it"))
        } else {
            protect(call.shell, name).and_then(|()| remove(call, &path))
        };
        match result {
            Err(error) if options.has('f') && error.kind() == ErrorKind::NotFound => {}
            result => call.about(name, result)?,
        }
    }
    Ok(0)
}

fn mkdir(call: &mut Call) -> io::Result<i32> {
    let options = call.options("p", "")?;
    if options.rest.is_empty() {
        return Err(usage("needs a name"));
    }
    for name in &options.rest {
        let path = call.shell.path(name);
        call.about(name, if options.has('p') && !name.is_empty() { fs::create_dir_all(path) } else { fs::create_dir(path) })?;
    }
    Ok(0)
}

fn rmdir(call: &mut Call) -> io::Result<i32> {
    let options = call.options("", "")?;
    if options.rest.is_empty() {
        return Err(usage("needs a folder"));
    }
    for name in &options.rest {
        let result = protect(call.shell, name).and_then(|()| fs::remove_dir(call.shell.path(name)));
        call.about(name, result)?;
    }
    Ok(0)
}

fn touch(call: &mut Call) -> io::Result<i32> {
    let options = call.options("", "")?;
    if options.rest.is_empty() {
        return Err(usage("needs a name"));
    }
    for name in &options.rest {
        let path = call.shell.path(name);
        let open = || if path.is_dir() { fs::File::open(&path) } else { OpenOptions::new().append(true).create(true).open(&path) };
        let file = no_file_with_slash(call.shell, name).and_then(|()| open());
        call.about(name, file.and_then(|file| file.set_modified(SystemTime::now())))?;
    }
    Ok(0)
}

// ---------------------------------------------------------------- sizes

fn du(call: &mut Call) -> io::Result<i32> {
    let options = call.options("sh", "")?;
    let here = [".".to_string()];
    for name in if options.rest.is_empty() { &here[..] } else { &options.rest } {
        let path = call.shell.path(name);
        let result = measure(call, &options, name, &path, true).map(drop);
        call.about(name, result)?;
    }
    Ok(0)
}

fn measure(call: &mut Call, options: &Options, name: &str, path: &Path, top: bool) -> io::Result<u64> {
    call.check()?;
    let about = fs::symlink_metadata(path)?;
    let mut bytes = if about.is_dir() { 0 } else { about.len() };
    if about.is_dir() {
        for entry in read_folder(path)? {
            bytes += measure(call, options, &format!("{}/{}", name.trim_end_matches('/'), entry.name), &path.join(to_os(&entry.name)), false)?;
        }
    }
    if top || (about.is_dir() && !options.has('s')) {
        let size = if options.has('h') { human(bytes) } else { bytes.div_ceil(1024).to_string() };
        writeln!(call.out, "{size:<8}{name}")?;
    }
    Ok(bytes)
}
