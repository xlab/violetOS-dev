//! xargs: what the input holds becomes the arguments of a command. One that is
//! in the shell takes no process.

use super::{Call, number, usage};
use crate::parse::escape::quote;
use crate::streams::{Input, Streams};
use std::io::{self, Read, Write};

/// Of one command and its arguments together, unless `-s` says how many.
const MOST_BYTES: usize = 64 << 10;

pub fn xargs(call: &mut Call) -> io::Result<i32> {
    // `-P`, how many commands at once, may be one: the phone has few processes.
    let options = call.leading_options("0rtx", "InLdPsE")?;
    let placeholder = options.value('I');
    // The last of these two counts.
    let (unit, most) = options.all("nL").next_back().unwrap_or(('n', ""));
    let most = if most.is_empty() { usize::MAX } else { number(most)?.max(1) };
    let most_bytes = options.number('s')?.unwrap_or(MOST_BYTES);
    let mut bytes = Vec::new();
    call.input().read_to_end(&mut bytes)?;
    let text = String::from_utf8_lossy(&bytes);
    // Each may be several arguments, of one line: `-L` counts those.
    let mut items: Vec<Vec<String>> = Vec::new();
    if options.has('0') {
        items.extend(text.split_terminator('\0').map(|item| vec![item.into()]));
    } else if let Some(end) = options.value('d') {
        let end = String::from_utf8_lossy(&crate::parse::escape::unescape(end).0).into_owned();
        if end.is_empty() {
            return Err(usage("-d needs a character"));
        }
        items.extend(text.split_terminator(end.as_str()).map(|item| vec![item.into()]));
    } else {
        if placeholder.is_some() {
            for line in text.split('\n').map(|line| line.trim_start_matches(BLANKS)) {
                items.extend(words(line, true)?.map(|line| vec![line]));
            }
        } else if unit == 'L' {
            let mut goes_on = false;
            for line in text.split('\n') {
                let words: Vec<String> = words(line, false)?.collect();
                match items.last_mut() {
                    Some(last) if goes_on => last.extend(words),
                    _ if words.is_empty() => continue,
                    _ => items.push(words),
                }
                // A blank at its end makes the next line a part of it.
                goes_on = line.ends_with(BLANKS);
            }
        } else {
            items.extend(words(&text, false)?.map(|word| vec![word]));
        }
        let end = options.value('E').filter(|end| !end.is_empty());
        if let Some(at) = items.iter().position(|item| item.iter().any(|word| Some(word.as_str()) == end)) {
            let last = items.drain(at..).next().unwrap();
            items.push(last.into_iter().take_while(|word| Some(word.as_str()) != end).collect());
            items.retain(|item| !item.is_empty());
        }
    }

    let echo = ["echo".to_string()];
    let command = if options.rest.is_empty() { &echo } else { options.rest.as_slice() };
    let io = Streams { input: Input::Empty, ..call.io.clone() };
    let most = if placeholder.is_some() { 1 } else { most };
    let length = |words: &[String]| words.iter().map(|word| word.len() + 1).sum::<usize>();
    let (mut rest, mut status) = (items.as_slice(), 0);
    let mut idle = !options.has('r') && placeholder.is_none();
    while !rest.is_empty() || idle {
        idle = false;
        let mut size = length(command);
        let fits = rest.iter().take(most).take_while(|item| {
            size += length(item);
            size <= most_bytes
        });
        let count = fits.count();
        let too_long = count < most.min(rest.len()) && (options.has('x') && most < usize::MAX || count == 0 && options.value('s').is_some());
        if too_long {
            return Err(usage("the arguments are longer than one command may have"));
        }
        let (now, later) = rest.split_at(count.max(1).min(rest.len()));
        rest = later;
        let words: Vec<String> = match placeholder {
            Some(mark) => command.iter().map(|word| word.replace(mark, &now[0][0])).collect(),
            None => command.iter().chain(now.iter().flatten()).cloned().collect(),
        };
        if options.has('t') {
            call.shell.complain(call.io, &words.iter().map(|word| quote(word)).collect::<Vec<_>>().join(" "));
        }
        call.out.flush()?;
        match call.shell.invoke_command(&words, &io) {
            0 => {}
            ended @ (126 | 127) => return Ok(ended),
            255 => return Ok(124),
            _ => status = 123,
        }
        call.check()?;
    }
    Ok(status)
}

const BLANKS: [char; 2] = [' ', '\t'];

/// Divided at blanks, unless it is a `whole` line. Quotes and `\` keep them, and nothing else means anything.
fn words(text: &str, whole: bool) -> io::Result<std::vec::IntoIter<String>> {
    let (mut out, mut word, mut open) = (Vec::new(), None::<String>, None);
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match open {
            Some(quote) if quote == c => open = None,
            Some(_) if c == '\n' => break,
            Some(_) => word.get_or_insert_default().push(c),
            None if c == '\n' || (BLANKS.contains(&c) && !whole) => out.extend(word.take()),
            None => {
                let word = word.get_or_insert_default();
                match c {
                    '"' | '\'' => open = Some(c),
                    '\\' => word.extend(chars.next()),
                    c => word.push(c),
                }
            }
        }
    }
    if let Some(quote) = open {
        return Err(usage(&format!("a {quote} without its other one; -0 or -d takes quotes as they are")));
    }
    out.extend(word);
    Ok(out.into_iter())
}
