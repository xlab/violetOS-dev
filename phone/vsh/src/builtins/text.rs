//! Commands that read text and write text.

use super::regex::{Regex, literal};
use super::{Builtin, Call, Options, number, pager, pause, unknown, usage};
use crate::bytes::{byte, decode, encode, from_os};
use crate::glob::CLASSES;
use crate::streams::{Input, Reader};
use std::cmp::Ordering;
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
    Builtin { name: "grep", usage: "[-E|-F] [-i] [-v] [-w] [-r] [-n] [-c] [-l|-L] [-o] [-q] [-h|-H] PATTERN | -e PATTERN.. [FILE]..", run: grep },
    Builtin { name: "sort", usage: "[-n] [-r] [-u] [-f] [-k FIELD[,FIELD][nrf]].. [-t CHARACTER] [FILE]..", run: sort },
    Builtin { name: "uniq", usage: "[-c] [-d] [-u] [FILE]", run: uniq },
    Builtin { name: "cut", usage: "-d CHARACTER -f LIST | -c LIST  [FILE]..", run: cut },
    Builtin { name: "tr", usage: "[-c] [-d] [-s] SET [SET]", run: tr },
    Builtin { name: "tee", usage: "[-a] FILE..", run: tee },
    Builtin { name: "wc", usage: "[-l] [-w] [-c] [FILE]..", run: wc },
    Builtin { name: "xxd", usage: "[-l BYTES] [-s START] [FILE]", run: xxd },
    Builtin { name: "seq", usage: "[FIRST] LAST", run: seq },
    Builtin { name: "yes", usage: "[TEXT]", run: yes },
    Builtin { name: "xargs", usage: "[-0rt] [-d END] [-E LAST] [-I MARK | -L LINES] [-n COUNT] [COMMAND]..  the input as its arguments", run: super::xargs::xargs },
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

/// 2 is for what went wrong, 1 for no match.
fn grep(call: &mut Call) -> io::Result<i32> {
    match look_for(call) {
        Err(error) if error.kind() == io::ErrorKind::InvalidInput => {
            call.complain(&error.to_string());
            Ok(2)
        }
        result => result,
    }
}

fn look_for(call: &mut Call) -> io::Result<i32> {
    let mut options = call.options("EFivwrRnclLoqhH", "e")?;
    let mut patterns: Vec<String> = options.all("e").map(|(_, pattern)| pattern.to_string()).collect();
    if patterns.is_empty() {
        if options.rest.is_empty() {
            return Err(usage("needs a pattern"));
        }
        patterns.push(options.rest.remove(0));
    }
    let patterns = patterns.iter().flat_map(|pattern| pattern.split('\n')).map(|line| {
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
    call.failed &= !(search.found && search.options.has('q'));
    Ok(if call.failed { 2 } else { !search.found as i32 })
}

impl Search {
    fn folder(&mut self, call: &mut Call, name: &str, path: &Path) -> io::Result<()> {
        call.check()?;
        if !path.is_dir() {
            let result = call.open(name).and_then(|reader| self.file(call, name, reader));
            return call.about(name, result);
        }
        let entries = match path.read_dir() {
            Ok(entries) => entries,
            Err(error) => return call.about(name, Err(error)),
        };
        let mut names: Vec<_> = entries.flatten().map(|entry| entry.file_name()).collect();
        names.sort();
        for inside in names {
            let shown = format!("{}/{}", name.trim_end_matches('/'), from_os(&inside));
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
        let (bytes, before) = (line.as_bytes(), &*encode(before));
        let only = self.options.has('o');
        if !only {
            call.out.write_all(before)?;
        }
        let (mark, unmark): (&[u8], &[u8]) = if tty { (b"\x1b[1;31m", b"\x1b[0m") } else { (b"", b"") };
        let (mut shown, mut next) = (0, first);
        while let Some((start, end)) = next.filter(|_| only || tty) {
            if end > start {
                call.out.write_all(if only { before } else { &bytes[shown..start] })?;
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

/// The number a line begins with, however long it is: whether it is below zero, its digits before the point, and those
/// after it. 0 when there is none. "1.2.3" begins with 1.2.
fn leading_number(text: &[u8]) -> (bool, &[u8], &[u8]) {
    let digits = |text: &[u8]| text.iter().take_while(|byte| byte.is_ascii_digit()).count();
    let text = text.trim_ascii_start();
    let (below, text) = text.strip_prefix(b"-").map_or((false, text), |text| (true, text));
    let (whole, rest) = text.split_at(digits(text));
    let part = rest.strip_prefix(b".").map_or(&[][..], |rest| &rest[..digits(rest)]);
    let whole = &whole[whole.iter().take_while(|byte| **byte == b'0').count()..];
    let part = &part[..part.len() - part.iter().rev().take_while(|byte| **byte == b'0').count()];
    (below && !(whole.is_empty() && part.is_empty()), whole, part)
}

fn compare_numbers(a: &[u8], b: &[u8]) -> Ordering {
    let ((below, whole, part), (other_below, other_whole, other_part)) = (leading_number(a), leading_number(b));
    let size = whole.len().cmp(&other_whole.len()).then(whole.cmp(other_whole)).then(part.cmp(other_part));
    other_below.cmp(&below).then(if below { size.reverse() } else { size })
}

/// What `-k` asks for: the fields it is about, and how they are compared.
struct SortKey {
    first: usize,
    last: Option<usize>,
    numeric: bool,
    reverse: bool,
    fold: bool,
}

impl SortKey {
    /// "2": from field 2 on; "2,3n". Letters replace those of the whole sort.
    fn new(text: &str, options: &Options) -> io::Result<SortKey> {
        let (first, last) = text.split_once(',').map_or((text, None), |(first, last)| (first, Some(last)));
        let mut letters = String::new();
        let mut field = |text: &str| {
            let digits = text.trim_end_matches(char::is_alphabetic);
            letters += &text[digits.len()..];
            number(digits).and_then(|field| if field == 0 { Err(usage("fields are counted from 1")) } else { Ok(field) })
        };
        let (first, last) = (field(first)?, last.map(&mut field).transpose()?);
        if let Some(letter) = letters.chars().find(|letter| !"nrf".contains(*letter)) {
            return Err(unknown(&format!("no {letter} for a field")));
        }
        let has = |letter| if letters.is_empty() { options.has(letter) } else { letters.contains(letter) };
        Ok(SortKey { first, last, numeric: has('n'), reverse: has('r'), fold: has('f') })
    }

    /// Where it is in the line.
    fn place(&self, line: &[u8], separator: Option<u8>) -> (usize, usize) {
        let start = field(line, self.first, separator).0;
        (start, self.last.map_or(line.len(), |last| field(line, last, separator).1).max(start))
    }

    fn compare(&self, a: &[u8], b: &[u8]) -> Ordering {
        let order = if self.numeric {
            compare_numbers(a, b)
        } else if self.fold {
            a.iter().map(u8::to_ascii_uppercase).cmp(b.iter().map(u8::to_ascii_uppercase))
        } else {
            a.cmp(b)
        };
        if self.reverse { order.reverse() } else { order }
    }
}

/// Start and end of a field, or of nothing at the line's end. Without a separator the blanks before a field are its own.
fn field(line: &[u8], number: usize, separator: Option<u8>) -> (usize, usize) {
    let blank = |byte: &u8| matches!(byte, b' ' | b'\t');
    let (mut start, mut at) = (0, 1);
    loop {
        let rest = &line[start..];
        let blanks = if separator.is_none() { rest.iter().take_while(|byte| blank(byte)).count() } else { 0 };
        let length = rest[blanks..].iter().position(|byte| separator.map_or(blank(byte), |separator| *byte == separator));
        if at == number {
            return (start, start + blanks + length.unwrap_or(rest.len() - blanks));
        }
        let Some(length) = length else { return (line.len(), line.len()) };
        start += blanks + length + separator.is_some() as usize;
        at += 1;
    }
}

/// A line, and where its keys are.
type Placed = (Vec<(usize, usize)>, Vec<u8>);

fn sort(call: &mut Call) -> io::Result<i32> {
    let options = call.options("nruf", "kt")?;
    let separator = match options.value('t').map(encode).as_deref() {
        None => None,
        Some([separator]) => Some(*separator),
        Some(_) => return Err(unknown("-t needs one character")),
    };
    let mut keys = options.all("k").map(|(_, key)| SortKey::new(key, &options)).collect::<io::Result<Vec<_>>>()?;
    if keys.is_empty() {
        keys.push(SortKey::new("1", &options)?);
    }
    let place = |line: Vec<u8>| (keys.iter().map(|key| key.place(&line, separator)).collect(), line);
    let mut lines: Vec<Placed> = all_lines(call, &options.rest)?.into_iter().map(place).collect();
    let compare = |a: &Placed, b: &Placed| {
        let mut orders = keys.iter().enumerate().map(|(i, key)| key.compare(&a.1[a.0[i].0..a.0[i].1], &b.1[b.0[i].0..b.0[i].1]));
        orders.find(|order| order.is_ne()).unwrap_or(Ordering::Equal)
    };
    lines.sort_by(|a, b| {
        compare(a, b).then_with(|| match () {
            () if options.has('u') => Ordering::Equal,
            () if options.has('r') => b.1.cmp(&a.1),
            () => a.1.cmp(&b.1),
        })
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
    if options.rest.len() > 1 {
        return Err(unknown("writes to no file"));
    }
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
    text.split([',', ' ']).map(range).collect()
}

fn cut(call: &mut Call) -> io::Result<i32> {
    let options = call.options("s", "dfcb")?;
    let mut lists = options.all("fcb");
    let (kind, list) = lists.next().ok_or_else(|| usage("needs -f or -c"))?;
    if lists.next().is_some() {
        return Err(unknown("takes one list"));
    }
    let ranges = ranges(list)?;
    let chosen = |at: usize| ranges.iter().any(|&(first, last)| (first..=last).contains(&(at + 1)));
    let &[separator] = options.value('d').unwrap_or("\t").as_bytes() else { return Err(unknown("-d needs one character")) };
    call.each_file(&options.rest, |call, _, reader| {
        each_line(reader, |line| {
            let line = without_newline(line);
            let kept: Vec<u8> = if kind == 'c' {
                let line = decode(line);
                encode(&line.chars().enumerate().filter(|(at, _)| chosen(*at)).map(|(_, c)| c).collect::<String>()).into_owned()
            } else if kind == 'b' {
                line.iter().enumerate().filter(|(at, _)| chosen(*at)).map(|(_, byte)| *byte).collect()
            } else if !line.contains(&separator) {
                if options.has('s') {
                    return Ok(true);
                }
                line.to_vec()
            } else {
                let fields = line.split(|byte| *byte == separator).enumerate();
                fields.filter(|(at, _)| chosen(*at)).map(|(_, part)| part).collect::<Vec<_>>().join(&separator)
            };
            call.out.write_all(&kept)?;
            call.out.write_all(b"\n")?;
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
        if rest.strip_prefix("[:").and_then(|rest| rest.find(":]")).is_some_and(|length| length > 0) {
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

/// Whether a set has `\200` or more in it, or a byte itself that is no character.
fn names_a_byte(set: &str) -> bool {
    if set.chars().any(|c| byte(c).is_some()) {
        return true;
    }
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
        let chars = |text: &str| -> VecDeque<char> { if bytes { encode(text).iter().copied().map(char::from).collect() } else { text.chars().collect() } };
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
    if options.has('c') && options.has('m') {
        return Err(unknown("counts bytes or characters, not both"));
    }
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
    if options.rest.len() > 1 {
        return Err(unknown("writes to no file"));
    }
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
    let integer = |text: &String| text.parse::<i64>().map_err(|_| unknown(&format!("{text} is not a whole number")));
    let (first, last) = match call.args {
        [last] => (1, integer(last)?),
        [first, last] => (integer(first)?, integer(last)?),
        _ => return Err(unknown("needs [FIRST] LAST")),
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
        call.out.write_all(&encode(&many))?;
    }
}
