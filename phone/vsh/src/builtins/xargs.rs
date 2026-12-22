//! xargs: what the input holds becomes the arguments of a command. One that is
//! in the shell takes no process.

use super::{Call, parse_options};
use crate::parse::escape::quote;
use crate::streams::{Input, Streams};
use std::io::{self, Read, Write};

const VALUED: &str = "InLdPsE";
/// Of one command's arguments together, unless `-s` says how many.
const MOST_BYTES: usize = 64 << 10;

pub fn xargs(call: &mut Call) -> io::Result<i32> {
    let (own, command) = call.args.split_at(own_arguments(call.args));
    let options = parse_options(own, "0rtx", VALUED, false)?;
    let mut bytes = Vec::new();
    call.input().read_to_end(&mut bytes)?;
    let text = String::from_utf8_lossy(&bytes);
    let placeholder = options.value('I');
    let by_line = placeholder.is_some() || options.value('L').is_some();
    let items: Vec<String> = if options.has('0') {
        text.split_terminator('\0').map(String::from).collect()
    } else if let Some(end) = options.value('d') {
        let end = String::from_utf8_lossy(&crate::parse::escape::unescape(end).0).into_owned();
        text.split_terminator(end.as_str()).map(String::from).collect()
    } else if by_line {
        text.lines().map(str::trim_start).filter(|line| !line.is_empty()).map(String::from).collect()
    } else {
        words(&text)
    };

    let most = if placeholder.is_some() { 1 } else { options.number('n')?.or(options.number('L')?).unwrap_or(usize::MAX).max(1) };
    let most_bytes = options.number('s')?.unwrap_or(MOST_BYTES);
    let echo = ["echo".to_string()];
    let command = if command.is_empty() { &echo } else { command };
    let io = Streams { input: Input::Empty, ..call.io.clone() };
    let (mut rest, mut status) = (items.as_slice(), 0);
    let mut idle = !options.has('r') && placeholder.is_none();
    while !rest.is_empty() || idle {
        idle = false;
        let mut size = 0;
        let fits = rest.iter().take(most).take_while(|item| {
            size += item.len() + 1;
            size <= most_bytes
        });
        let (now, later) = rest.split_at(fits.count().max(1).min(rest.len()));
        rest = later;
        let words: Vec<String> = match placeholder {
            Some(mark) => command.iter().map(|word| word.replace(mark, &now[0])).collect(),
            None => command.iter().chain(now).cloned().collect(),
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

/// How many arguments come before the command.
fn own_arguments(args: &[String]) -> usize {
    let mut at = 0;
    while let Some(letters) = args.get(at).and_then(|arg| arg.strip_prefix('-')).filter(|letters| !letters.is_empty()) {
        at += 1;
        if letters == "-" {
            break;
        }
        // A letter with a value has it here or in the next argument.
        at += (letters.find(|letter| VALUED.contains(letter)) == Some(letters.len() - 1)) as usize;
    }
    at.min(args.len())
}

/// Divided at blanks. Quotes and `\` keep them, and nothing else means anything.
fn words(text: &str) -> Vec<String> {
    let (mut out, mut word, mut open) = (Vec::new(), None::<String>, None);
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match open {
            Some(quote) if quote == c => open = None,
            Some(_) => word.get_or_insert_default().push(c),
            None if c.is_whitespace() => out.extend(word.take()),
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
    out.extend(word);
    out
}
