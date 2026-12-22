//! Commands that read text and write text.

use super::regex::{Regex, literal};
use super::{Builtin, Call, Options, number, pager, pause, unknown, usage};
use crate::glob::CLASSES;
use crate::streams::{Input, Reader};
use std::collections::VecDeque;
use std::ffi::CString;
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::time::Duration;

pub const BUILTINS: &[Builtin] = &[
    Builtin { name: "cat", usage: "[-n] [FILE]..", run: cat },
    Builtin { name: "less", usage: "[FILE]  a page at a time: space b j k g G / n q", run: pager::less },
    Builtin { name: "head", usage: "[-n LINES | -c BYTES] [FILE]..  -n -5: all but the last 5", run: head },
    Builtin { name: "tail", usage: "[-n LINES | -c BYTES] [-f] [FILE]..  -n +5: from the fifth on", run: tail },
    Builtin { name: "grep", usage: "[-E|-F] [-i] [-v] [-w] [-r] [-n] [-c] [-l|-L] [-o] [-q] [-h|-H] PATTERN [FILE]..", run: grep },
    Builtin { name: "sort", usage: "[-n] [-r] [-u] [-f] [-k FIELD] [-t CHARACTER] [FILE]..", run: sort },
    Builtin { name: "uniq", usage: "[-c] [-d] [-u] [FILE]", run: uniq },
    Builtin { name: "cut", usage: "-d CHARACTER -f LIST | -c LIST  [FILE]..", run: cut },
    Builtin { name: "tr", usage: "[-c] [-d] [-s] SET [SET]", run: tr },
    Builtin { name: "tee", usage: "[-a] FILE..", run: tee },
    Builtin { name: "wc", usage: "[-l] [-w] [-c] [FILE]..", run: wc },
    Builtin { name: "xxd", usage: "[-l BYTES] [-s START] [FILE]", run: xxd },
    Builtin { name: "seq", usage: "[FIRST] LAST", run: seq },
    Builtin { name: "yes", usage: "[TEXT]", run: yes },
    Builtin { name: "xargs", usage: "[-0rt] [-d END] [-I MARK] [-n COUNT] [COMMAND]..  the input as its arguments", run: super::xargs::xargs },
];

/// Whether the input is typed, so that what it gives has to be shown at once.
fn is_typed(reader: &Reader) -> bool {
    matches!(reader.from, Input::Tty(_))
}

/// Lines with their newline, which the last may lack, for as long as `each` wants more.
fn each_line(reader: Reader, mut each: impl FnMut(&[u8]) -> io::Result<bool>) -> io::Result<()> {
    let mut reader = BufReader::with_capacity(16 << 10, reader);
    let mut line = Vec::new();
    while reader.read_until(b'\n', &mut line)? > 0 && each(&line)? {
        line.clear();
    }
    leave_rest(&reader);
    Ok(())
}

/// What was read ahead is for whoever reads next: a file goes back, as POSIX says, and typed text is typed again.
/// A pipe cannot.
fn leave_rest(reader: &BufReader<Reader>) {
    let rest = reader.buffer();
    match &reader.get_ref().from {
        Input::File(file) if !rest.is_empty() => drop((&**file).seek(SeekFrom::Current(-(rest.len() as i64)))),
        Input::Tty(tty) => tty.unread(rest),
        _ => {}
    }
}

fn without_newline(line: &[u8]) -> &[u8] {
    line.strip_suffix(b"\n").unwrap_or(line)
}

fn all_lines(call: &mut Call, names: &[String]) -> io::Result<Vec<Vec<u8>>> {
    let mut lines = Vec::new();
    call.each_file(names, |_, _, reader| {
        each_line(reader, |line| {
            lines.push(without_newline(line).to_vec());
            Ok(true)
        })
    })?;
    Ok(lines)
}

fn cat(call: &mut Call) -> io::Result<i32> {
    let options = call.options("n", "")?;
    let mut count = 0;
    call.each_file(&options.rest, |call, _, mut reader| {
        let typed = is_typed(&reader);
        if options.has('n') {
            return each_line(reader, |line| {
                count += 1;
                write!(call.out, "{count:>6}  ")?;
                call.out.write_all(line)?;
                if typed {
                    call.out.flush()?;
                }
                Ok(true)
            });
        }
        let mut buffer = vec![0; 16 << 10];
        loop {
            let count = reader.read(&mut buffer)?;
            if count == 0 {
                return Ok(());
            }
            call.out.write_all(&buffer[..count])?;
            // A pipe gives what there is: it may be all for a while.
            if count < buffer.len() {
                call.out.flush()?;
            }
        }
    })?;
    Ok(0)
}

/// "-20" as "-n 20", for head and tail, unless it is what -n or -c needs.
fn with_count(call: &Call, flags: &str) -> io::Result<Options> {
    let mut args: Vec<String> = Vec::new();
    for arg in call.args {
        let digits = arg.strip_prefix('-').filter(|digits| !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()));
        let wanted = args.last().is_some_and(|last| last.starts_with('-') && last.ends_with(['n', 'c']));
        match digits.filter(|_| !wanted) {
            Some(digits) => args.extend(["-n".to_string(), digits.into()]),
            None => args.push(arg.clone()),
        }
    }
    super::parse_options(&args, flags, "nc", false)
}

fn title(call: &mut Call, options: &Options, name: &str, first: bool) -> io::Result<()> {
    if options.rest.len() > 1 && !options.has('q') {
        writeln!(call.out, "{}==> {name} <==", if first { "" } else { "\n" })?;
    }
    Ok(())
}

fn head(call: &mut Call) -> io::Result<i32> {
    let options = with_count(call, "q")?;
    let (unit, count) = options.all("nc").next_back().unwrap_or(('n', "10"));
    let without_last = count.starts_with('-');
    let count = number(count.strip_prefix('-').unwrap_or(count))?;
    let mut first = true;
    call.each_file(&options.rest, |call, name, mut reader| {
        title(call, &options, name, std::mem::take(&mut first))?;
        match unit {
            'c' if without_last => {
                let mut all = Vec::new();
                reader.read_to_end(&mut all)?;
                call.out.write_all(&all[..all.len().saturating_sub(count)])
            }
            'c' => io::copy(&mut reader.take(count as u64), &mut call.out).map(drop),
            _ if without_last => {
                let mut kept = VecDeque::new();
                each_line(reader, |line| {
                    kept.push_back(line.to_vec());
                    if kept.len() > count {
                        call.out.write_all(&kept.pop_front().unwrap())?;
                    }
                    Ok(true)
                })
            }
            _ if count == 0 => Ok(()),
            _ => {
                let mut left = count;
                each_line(reader, |line| {
                    left -= 1;
                    call.out.write_all(line).map(|()| left > 0)
                })
            }
        }
    })?;
    Ok(0)
}

fn tail(call: &mut Call) -> io::Result<i32> {
    let options = with_count(call, "fq")?;
    let (unit, count) = options.all("nc").next_back().unwrap_or(('n', "10"));
    // "+3": from the third on.
    let from = count.strip_prefix('+').map(number).transpose()?;
    let count = if from.is_some() { 0 } else { number(count.strip_prefix('-').unwrap_or(count))? };
    if options.has('f') && options.rest.len() > 1 {
        return Err(unknown("-f is for one file"));
    }
    let mut first = true;
    call.each_file(&options.rest, |call, name, mut reader| {
        title(call, &options, name, std::mem::take(&mut first))?;
        if unit == 'c' {
            if let Some(from) = from {
                io::copy(&mut (&mut reader).take(from.saturating_sub(1) as u64), &mut io::sink())?;
                return io::copy(&mut reader, &mut call.out).map(drop);
            }
            let mut all = Vec::new();
            reader.read_to_end(&mut all)?;
            return call.out.write_all(&all[all.len().saturating_sub(count)..]);
        }
        let (mut kept, mut number) = (VecDeque::new(), 0);
        each_line(reader, |line| {
            number += 1;
            if from.is_some_and(|from| number >= from) {
                call.out.write_all(line)?;
            } else if from.is_none() {
                kept.push_back(line.to_vec());
                if kept.len() > count {
                    kept.pop_front();
                }
            }
            Ok(true)
        })?;
        kept.iter().try_for_each(|line| call.out.write_all(line))
    })?;
    // The input ended above: nothing comes after that.
    if let Some(name) = options.rest.first().filter(|name| options.has('f') && *name != "-") {
        follow(call, name)?;
    }
    Ok(0)
}

fn follow(call: &mut Call, name: &str) -> io::Result<()> {
    let path = call.shell.path(name);
    let mut file = std::fs::File::open(&path)?;
    let mut at = file.seek(SeekFrom::End(0))?;
    loop {
        call.out.flush()?;
        pause(call, Duration::from_millis(500))?;
        let length = std::fs::metadata(&path)?.len();
        if length < at {
            at = 0;
        }
        file.seek(SeekFrom::Start(at))?;
        at += io::copy(&mut file, &mut call.out)?;
    }
}

// ---------------------------------------------------------------- grep

struct Search {
    patterns: Vec<Regex>,
    options: Options,
    /// Names go before the lines.
    named: bool,
    found: bool,
}

fn grep(call: &mut Call) -> io::Result<i32> {
    let mut options = call.options("EFivwrRnclLoqhH", "e")?;
    let pattern = match options.value('e') {
        Some(pattern) => pattern.to_string(),
        None if options.rest.is_empty() => return Err(usage("needs a pattern")),
        None => options.rest.remove(0),
    };
    let patterns = pattern.split('\n').map(|line| {
        let (mut line, mut extended) = (line.to_string(), options.has('E'));
        if options.has('F') {
            (line, extended) = (literal(&line), true);
        }
        Regex::new(&line, extended, options.has('i'))
    });
    let patterns = patterns.collect::<io::Result<Vec<_>>>()?;
    let deep = options.has('r') || options.has('R');
    let names = if deep && options.rest.is_empty() { vec![".".to_string()] } else { options.rest.clone() };
    let named = !options.has('h') && (options.has('H') || deep || names.len() > 1);
    let mut search = Search { patterns, options, named, found: false };
    if deep {
        for name in &names {
            let path = call.shell.path(name);
            search.folder(call, name, &path)?;
        }
    } else {
        call.each_file(&names, |call, name, reader| search.file(call, name, reader))?;
    }
    Ok(!search.found as i32)
}

impl Search {
    fn folder(&mut self, call: &mut Call, name: &str, path: &Path) -> io::Result<()> {
        call.check()?;
        if !path.is_dir() {
            let result = call.open(name).and_then(|reader| self.file(call, name, reader));
            return call.about(name, result);
        }
        let mut names: Vec<_> = path.read_dir()?.flatten().map(|entry| entry.file_name()).collect();
        names.sort();
        for inside in names {
            let shown = format!("{}/{}", name.trim_end_matches('/'), inside.to_string_lossy());
            self.folder(call, &shown, &path.join(&inside))?;
        }
        Ok(())
    }

    /// The first match at or after `from`, by `-w` only of whole words.
    fn find(&self, line: &CString, from: usize) -> Option<(usize, usize)> {
        let bytes = line.as_bytes();
        let in_word = |at: Option<usize>| at.and_then(|at| bytes.get(at)).is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_');
        let find = |pattern: &Regex| {
            let mut from = from;
            loop {
                let (start, end) = pattern.find(line, from)?;
                if !self.options.has('w') || (end > start && !in_word(start.checked_sub(1)) && !in_word(Some(end))) {
                    return Some((start, end));
                }
                from = start + 1;
            }
        };
        self.patterns.iter().filter_map(find).min_by_key(|&(start, end)| (start, usize::MAX - end))
    }

    fn file(&mut self, call: &mut Call, name: &str, reader: Reader) -> io::Result<()> {
        let (typed, tty) = (is_typed(&reader), call.tty_size().is_some());
        let (mut number, mut count) = (0, 0);
        // One match says it all.
        let once = self.options.has('q') || self.options.has('l') || self.options.has('L');
        let shown = if name == "-" { "(input)" } else { name };
        let mut before = String::new();
        if self.named {
            before = if tty { format!("\x1b[35m{shown}\x1b[0m:") } else { format!("{shown}:") };
        }
        each_line(reader, |line| {
            number += 1;
            let line = without_newline(line);
            let zero = line.iter().position(|&byte| byte == 0);
            let text = CString::new(&line[..zero.unwrap_or(line.len())]).unwrap();
            let first = self.find(&text, 0);
            if first.is_some() == self.options.has('v') {
                return Ok(true);
            }
            count += 1;
            if once {
                return Ok(false);
            }
            if self.options.has('c') {
                return Ok(true);
            }
            if zero.is_some() {
                writeln!(call.out, "{shown} matches, and is not text")?;
                return Ok(false);
            }
            let mut before = before.clone();
            if self.options.has('n') {
                before += &if tty { format!("\x1b[32m{number}\x1b[0m:") } else { format!("{number}:") };
            }
            self.show(call, &text, &before, first, tty)?;
            if typed {
                call.out.flush()?;
            }
            Ok(true)
        })?;
        self.found |= count > 0;
        if self.options.has('c') {
            writeln!(call.out, "{before}{count}")?;
        } else if self.options.has(if count > 0 { 'l' } else { 'L' }) && !self.options.has('q') {
            writeln!(call.out, "{shown}")?;
        }
        Ok(())
    }

    /// The line with its matches marked, or with -o only them.
    fn show(&self, call: &mut Call, line: &CString, before: &str, first: Option<(usize, usize)>, tty: bool) -> io::Result<()> {
        let bytes = line.as_bytes();
        let only = self.options.has('o');
        if !only {
            call.out.write_all(before.as_bytes())?;
        }
        let (mark, unmark): (&[u8], &[u8]) = if tty { (b"\x1b[1;31m", b"\x1b[0m") } else { (b"", b"") };
        let (mut shown, mut next) = (0, first);
        while let Some((start, end)) = next.filter(|_| only || tty) {
            if end > start {
                call.out.write_all(if only { before.as_bytes() } else { &bytes[shown..start] })?;
                for part in [mark, &bytes[start..end], unmark, if only { b"\n" } else { b"" }] {
                    call.out.write_all(part)?;
                }
                shown = end;
            }
            next = if end >= bytes.len() { None } else { self.find(line, end.max(start + 1)) };
        }
        if only {
            return Ok(());
        }
        call.out.write_all(&bytes[shown..])?;
        call.out.write_all(b"\n")
    }
}

// ---------------------------------------------------------------- sort, uniq, cut, tr

/// The number a line begins with; 0 when it does not.
fn leading_number(text: &[u8]) -> f64 {
    let text = String::from_utf8_lossy(text);
    let text = text.trim_start();
    let end = text.char_indices().find(|&(i, c)| !(c.is_ascii_digit() || c == '.' || (i == 0 && c == '-'))).map_or(text.len(), |(i, _)| i);
    text[..end].parse().unwrap_or(0.0)
}

fn sort(call: &mut Call) -> io::Result<i32> {
    let options = call.options("nruf", "kt")?;
    let separator = options.value('t').map(|value| value.bytes().next().unwrap_or(b' '));
    // "2", "2n", "2,2": from field 2 on, or that field alone.
    let field = options.value('k').map(|key| {
        let (first, last) = key.split_once(',').map_or((key, None), |(first, last)| (first, Some(last)));
        let digits = |text: &str| number(text.trim_end_matches(char::is_alphabetic));
        Ok::<_, io::Error>((digits(first)?, last.map(digits).transpose()?, key.contains('n'), key.contains('r')))
    });
    let field = field.transpose()?;
    if field.is_some_and(|(first, ..)| first == 0) {
        return Err(usage("fields are counted from 1"));
    }
    let numeric = options.has('n') || field.is_some_and(|(_, _, numeric, _)| numeric);
    let reverse = options.has('r') || field.is_some_and(|(.., reverse)| reverse);
    let key = |line: &[u8]| -> Vec<u8> {
        let Some((first, last, ..)) = field else { return if options.has('f') { line.to_ascii_lowercase() } else { line.to_vec() } };
        let fields: Vec<&[u8]> = match separator {
            Some(separator) => line.split(|&byte| byte == separator).collect(),
            None => line.split(|byte| byte.is_ascii_whitespace()).filter(|part| !part.is_empty()).collect(),
        };
        let end = last.unwrap_or(fields.len()).min(fields.len());
        let key = fields.get(first - 1..end).unwrap_or_default().join(&separator.unwrap_or(b' '));
        if options.has('f') { key.to_ascii_lowercase() } else { key }
    };
    let mut lines: Vec<(Vec<u8>, Vec<u8>)> = all_lines(call, &options.rest)?.into_iter().map(|line| (key(&line), line)).collect();
    let compare = |a: &(Vec<u8>, Vec<u8>), b: &(Vec<u8>, Vec<u8>)| {
        if numeric { leading_number(&a.0).total_cmp(&leading_number(&b.0)) } else { a.0.cmp(&b.0) }
    };
    lines.sort_by(|a, b| {
        let order = compare(a, b).then_with(|| if options.has('u') { std::cmp::Ordering::Equal } else { a.1.cmp(&b.1) });
        if reverse { order.reverse() } else { order }
    });
    if options.has('u') {
        lines.dedup_by(|a, b| compare(a, b).is_eq());
    }
    for (_, line) in &lines {
        call.out.write_all(line)?;
        call.out.write_all(b"\n")?;
    }
    Ok(0)
}

fn uniq(call: &mut Call) -> io::Result<i32> {
    let options = call.options("cdui", "")?;
    let lines = all_lines(call, &options.rest)?;
    let same = |a: &Vec<u8>, b: &Vec<u8>| if options.has('i') { a.eq_ignore_ascii_case(b) } else { a == b };
    for group in lines.chunk_by(same) {
        if (options.has('d') && group.len() == 1) || (options.has('u') && group.len() > 1) {
            continue;
        }
        if options.has('c') {
            write!(call.out, "{:>7} ", group.len())?;
        }
        call.out.write_all(&group[0])?;
        call.out.write_all(b"\n")?;
    }
    Ok(0)
}

/// "1,3-5,7-": inclusive ranges counted from 1.
fn ranges(text: &str) -> io::Result<Vec<(usize, usize)>> {
    let range = |part: &str| {
        let (first, last) = part.split_once('-').unwrap_or((part, part));
        let first = if first.is_empty() { 1 } else { number(first)? };
        let last = if last.is_empty() { usize::MAX } else { number(last)? };
        if first == 0 || first > last { Err(usage(&format!("{part} is not a range"))) } else { Ok((first, last)) }
    };
    text.split(',').map(range).collect()
}

fn cut(call: &mut Call) -> io::Result<i32> {
    let options = call.options("s", "dfcb")?;
    let by_field = options.value('f');
    let list = by_field.or(options.value('c')).or(options.value('b')).ok_or_else(|| usage("needs -f or -c"))?;
    let ranges = ranges(list)?;
    let chosen = |at: usize| ranges.iter().any(|&(first, last)| (first..=last).contains(&(at + 1)));
    let separator = options.value('d').unwrap_or("\t").to_string();
    call.each_file(&options.rest, |call, _, reader| {
        each_line(reader, |line| {
            let line = String::from_utf8_lossy(without_newline(line)).into_owned();
            let kept: String = if by_field.is_none() {
                line.chars().enumerate().filter(|(at, _)| chosen(*at)).map(|(_, c)| c).collect()
            } else if !line.contains(&separator) {
                if options.has('s') {
                    return Ok(true);
                }
                line
            } else {
                line.split(&separator).enumerate().filter(|(at, _)| chosen(*at)).map(|(_, part)| part).collect::<Vec<_>>().join(&separator)
            };
            writeln!(call.out, "{kept}")?;
            Ok(true)
        })
    })?;
    Ok(0)
}

/// One character, or what a `\` makes of those after it: `\n`, `\101`.
fn unescaped(chars: &mut VecDeque<char>) -> Option<char> {
    let c = chars.pop_front()?;
    if c != '\\' {
        return Some(c);
    }
    Some(match chars.pop_front() {
        Some('n') => '\n',
        Some('t') => '\t',
        Some('r') => '\r',
        Some('a') => '\x07',
        Some('b') => '\x08',
        Some('f') => '\x0c',
        Some('v') => '\x0b',
        Some(digit @ '0'..='7') => {
            let mut code = digit as u32 - '0' as u32;
            for _ in 0..2 {
                let Some(next) = chars.front().and_then(|c| c.to_digit(8)).filter(|next| code * 8 + next < 256) else { break };
                chars.pop_front();
                code = code * 8 + next;
            }
            char::from(code as u8)
        }
        Some(other) => other,
        None => '\\',
    })
}

/// "a-z\n[:digit:]" as its characters. In the second set `[x*3]` is three times x, and `[x*]` as many as `first` needs.
fn set(mut chars: VecDeque<char>, first: Option<&[char]>) -> io::Result<Vec<char>> {
    let (mut out, mut fill) = (Vec::new(), None);
    while !chars.is_empty() {
        let rest: String = chars.iter().collect();
        if let Some((name, is)) = CLASSES.into_iter().find(|(name, _)| rest.starts_with(name)) {
            chars.drain(..name.len());
            out.extend((0..128u8).map(char::from).filter(is));
            continue;
        }
        if rest.starts_with("[:") && rest.contains(":]") {
            return Err(usage(&format!("no such class: {rest}")));
        }
        if let Some((c, count, length)) = repeated(&chars) {
            let first = first.ok_or_else(|| usage("[x*] is for the second set"))?;
            chars.drain(..length);
            if count == 0 {
                fill = Some((out.len(), c));
            }
            out.extend(std::iter::repeat_n(c, count.min(first.len())));
            continue;
        }
        let c = unescaped(&mut chars).unwrap_or_default();
        if chars.front() == Some(&'-') && chars.len() > 1 {
            chars.pop_front();
            let last = unescaped(&mut chars).unwrap_or_default();
            if last < c {
                return Err(usage("a range ends before it begins"));
            }
            out.extend(c..=last);
        } else {
            out.push(c);
        }
    }
    if let (Some((at, c)), Some(first)) = (fill, first) {
        out.splice(at..at, std::iter::repeat_n(c, first.len().saturating_sub(out.len())));
    }
    Ok(out)
}

/// "[x*3]" at the front: x, 3, and how many characters say so. 0: as many as it takes.
fn repeated(chars: &VecDeque<char>) -> Option<(char, usize, usize)> {
    let mut rest = chars.clone();
    let c = rest.pop_front().filter(|c| *c == '[').and_then(|_| unescaped(&mut rest))?;
    if rest.pop_front() != Some('*') {
        return None;
    }
    let digits: String = rest.iter().take_while(|c| c.is_ascii_digit()).collect();
    rest.drain(..digits.len());
    let count = if digits.is_empty() { 0 } else { usize::from_str_radix(&digits, if digits.starts_with('0') { 8 } else { 10 }).ok()? };
    (rest.pop_front() == Some(']')).then_some((c, count, chars.len() - rest.len()))
}

/// Whether a set has `\200` or more in it.
fn names_a_byte(set: &str) -> bool {
    let mut chars: VecDeque<char> = set.chars().collect();
    while let Some(&c) = chars.front() {
        let number = c == '\\' && chars.get(1).is_some_and(char::is_ascii_digit);
        if unescaped(&mut chars).is_some_and(|c| number && !c.is_ascii()) {
            return true;
        }
    }
    false
}

fn tr(call: &mut Call) -> io::Result<i32> {
    let options = call.leading_options("dsc", "")?;
    let (first, second) = match options.rest.as_slice() {
        [] => return Err(usage("needs a set of characters")),
        [first] => (first, None),
        [first, second] => (first, Some(second)),
        _ => return Err(unknown("takes two sets")),
    };
    let sets = |bytes: bool| {
        let chars = |text: &str| -> VecDeque<char> { if bytes { text.bytes().map(char::from).collect() } else { text.chars().collect() } };
        let from = set(chars(first), None)?;
        let to = second.map_or(Ok(Vec::new()), |second| set(chars(second), Some(&from)))?;
        Ok::<_, io::Error>((from, to))
    };
    // Bytes are for a line that is not UTF-8, and for sets that name one which is no character: `\377`.
    let (characters, bytes) = (sets(false)?, sets(true)?);
    let only_bytes = options.rest.iter().any(|set| names_a_byte(set));
    if characters.1.is_empty() && !options.has('d') && !options.has('s') {
        return Err(usage("needs a second set"));
    }
    let mut last = None;
    each_line(call.input(), |line| {
        let text = std::str::from_utf8(line).ok().filter(|_| !only_bytes);
        let (from, to) = if text.is_some() { &characters } else { &bytes };
        let within = |c: char| from.contains(&c) != options.has('c');
        let squeezed = |c: char| if to.is_empty() { within(c) } else { to.contains(&c) };
        let chars: Vec<char> = text.map_or_else(|| line.iter().copied().map(char::from).collect(), |text| text.chars().collect());
        let mut out = Vec::with_capacity(line.len());
        for mut c in chars {
            if within(c) {
                if options.has('d') {
                    continue;
                }
                if !to.is_empty() {
                    // The last of the same characters in a set counts.
                    let at = from.iter().rposition(|&known| known == c).unwrap_or(usize::MAX);
                    c = to[at.min(to.len() - 1)];
                }
            }
            if options.has('s') && last == Some(c) && squeezed(c) {
                continue;
            }
            last = Some(c);
            match text {
                Some(_) => out.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes()),
                None => out.push(c as u8),
            }
        }
        call.out.write_all(&out)?;
        Ok(true)
    })?;
    Ok(0)
}

// ---------------------------------------------------------------- tee, wc, xxd, seq, yes

fn tee(call: &mut Call) -> io::Result<i32> {
    let options = call.options("a", "")?;
    let mut files = Vec::new();
    for name in &options.rest {
        let mut how = std::fs::OpenOptions::new();
        how.create(true).append(options.has('a')).write(true).truncate(!options.has('a'));
        match how.open(call.shell.path(name)) {
            Ok(file) => files.push(file),
            Err(error) => call.about(name, Err(error))?,
        }
    }
    let mut reader = call.input();
    let mut buffer = vec![0; 16 << 10];
    loop {
        let count = reader.read(&mut buffer)?;
        if count == 0 {
            return Ok(0);
        }
        for file in &mut files {
            file.write_all(&buffer[..count])?;
        }
        call.out.write_all(&buffer[..count])?;
        call.out.flush()?;
    }
}

fn wc(call: &mut Call) -> io::Result<i32> {
    let options = call.options("lwcm", "")?;
    let all = !"lwcm".chars().any(|letter| options.has(letter));
    let mut total = [0; 3];
    let print = |call: &mut Call, counts: [usize; 3], name: &str| {
        let shown = [options.has('l'), options.has('w'), options.has('c') || options.has('m')];
        let columns: Vec<String> = counts.iter().zip(shown).filter(|(_, shown)| all || *shown).map(|(count, _)| count.to_string()).collect();
        let columns = if columns.len() == 1 { columns[0].clone() } else { columns.iter().map(|column| format!("{column:>8}")).collect() };
        writeln!(call.out, "{columns}{}{name}", if name.is_empty() { "" } else { " " })
    };
    call.each_file(&options.rest, |call, name, mut reader| {
        let (mut counts, mut in_word, mut buffer) = ([0; 3], false, vec![0; 16 << 10]);
        loop {
            let count = reader.read(&mut buffer)?;
            if count == 0 {
                break;
            }
            for byte in &buffer[..count] {
                counts[0] += (*byte == b'\n') as usize;
                let space = byte.is_ascii_whitespace();
                counts[1] += (!space && !in_word) as usize;
                in_word = !space;
                counts[2] += (!options.has('m') || byte & 0xc0 != 0x80) as usize;
            }
        }
        total.iter_mut().zip(counts).for_each(|(sum, count)| *sum += count);
        print(call, counts, if name == "-" { "" } else { name })
    })?;
    if options.rest.len() > 1 {
        print(call, total, "total")?;
    }
    Ok(0)
}

fn xxd(call: &mut Call) -> io::Result<i32> {
    let options = call.options("", "ls")?;
    let start = options.number('s')?.unwrap_or(0);
    let most = options.number('l')?.unwrap_or(usize::MAX);
    call.each_file(&options.rest, |call, _, mut reader| {
        io::copy(&mut (&mut reader).take(start as u64), &mut io::sink())?;
        let mut reader = BufReader::new(reader.take(most as u64));
        let mut at = start;
        loop {
            let mut row = Vec::new();
            (&mut reader).take(16).read_to_end(&mut row)?;
            if row.is_empty() {
                return Ok(());
            }
            let pairs: String = row.chunks(2).map(|pair| pair.iter().map(|byte| format!("{byte:02x}")).collect::<String>() + " ").collect();
            let text: String = row.iter().map(|&byte| if (b' '..0x7f).contains(&byte) { byte as char } else { '.' }).collect();
            writeln!(call.out, "{at:08x}: {pairs:<40} {text}")?;
            at += row.len();
        }
    })?;
    Ok(0)
}

fn seq(call: &mut Call) -> io::Result<i32> {
    let integer = |text: &String| text.parse::<i64>().map_err(|_| usage(&format!("{text} is not a number")));
    let (first, last) = match call.args {
        [last] => (1, integer(last)?),
        [first, last] => (integer(first)?, integer(last)?),
        _ => return Err(usage("needs [FIRST] LAST")),
    };
    for i in first..=last {
        writeln!(call.out, "{i}")?;
    }
    Ok(0)
}

fn yes(call: &mut Call) -> io::Result<i32> {
    let line = if call.args.is_empty() { "y\n".to_string() } else { call.args.join(" ") + "\n" };
    let many = line.repeat((4096 / line.len()).max(1));
    loop {
        call.out.write_all(many.as_bytes())?;
    }
}
