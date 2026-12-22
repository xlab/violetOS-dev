//! `printf` and `echo`.

use super::session::time_text;
use super::{Call, usage};
use crate::bytes::{byte, decode, encode};
use crate::parse::escape::{quote, unescape, unescape_echo, unescape_value};
use std::ffi::CString;
use std::io::{self, Write};
use std::time::{SystemTime, UNIX_EPOCH};

pub fn echo(call: &mut Call) -> io::Result<i32> {
    let is_flags = |arg: &&String| arg.strip_prefix('-').is_some_and(|letters| !letters.is_empty() && letters.chars().all(|c| "neE".contains(c)));
    let flags = call.args.iter().take_while(is_flags).count();
    let letters = call.args[..flags].concat();
    let has = |letter| letters.contains(letter);
    let text = call.args[flags..].join(" ");
    // The last of -e and -E counts.
    let (text, ended) = if letters.rfind('e') > letters.rfind('E') { unescape_echo(&text) } else { (encode(&text).into_owned(), false) };
    call.out.write_all(&text)?;
    if !has('n') && !ended {
        call.out.write_all(b"\n")?;
    }
    Ok(0)
}

pub fn printf(call: &mut Call) -> io::Result<i32> {
    let (name, args) = match call.args {
        [flag, name, rest @ ..] if flag == "-v" => (Some(name.as_str()), rest),
        [flag, rest @ ..] if flag.starts_with("-v") => (Some(&flag[2..]), rest),
        args => (None, args),
    };
    let args = if args.first().is_some_and(|arg| arg == "--") { &args[1..] } else { args };
    let (format, mut values) = args.split_first().ok_or_else(|| usage("needs a format"))?;
    let mut out = Vec::new();
    loop {
        let before = values.len();
        let ended = format_once(call, format, &mut values, &mut out);
        if name.is_none() {
            call.out.write_all(&std::mem::take(&mut out))?;
        }
        // The format again for the values it has not used.
        if ended? || values.is_empty() || values.len() == before {
            break;
        }
    }
    if let Some(name) = name {
        // A variable ends at a zero, as in C.
        let text = decode(out.split(|&byte| byte == 0).next().unwrap_or_default());
        call.shell.assign_to(name, text).map_err(|what| usage(&what))?;
    }
    Ok(0)
}

/// Whether a `\c` ended it.
fn format_once(call: &mut Call, format: &str, values: &mut &[String], out: &mut Vec<u8>) -> io::Result<bool> {
    let mut rest = format;
    while let Some(at) = rest.find('%') {
        let (text, ended) = unescape(&rest[..at]);
        out.extend(text);
        if ended {
            return Ok(true);
        }
        rest = &rest[at + 1..];
        let mut next = || {
            let (value, more) = values.split_first()?;
            *values = more;
            Some(value.as_str())
        };
        let length = rest.find(|c| !"-+ #'0123456789.*".contains(c)).ok_or_else(|| usage("% at the end"))?;
        let mut spec = rest[..length].to_string();
        while let Some(at) = spec.find('*') {
            spec.replace_range(at..=at, &integer(call, next().unwrap_or("0"), i32::MAX.into()).to_string());
        }
        // The length of a number in C, as in `%ld`, says nothing here.
        rest = rest[length..].trim_start_matches(['h', 'l', 'L', 'j', 'z', 't']);
        let kind = rest.chars().next().ok_or_else(|| usage("% at the end"))?;
        rest = &rest[kind.len_utf8()..];
        match kind {
            '%' => out.push(b'%'),
            'd' | 'i' | 'u' | 'x' | 'X' | 'o' => {
                let most = if matches!(kind, 'd' | 'i') { i64::MAX.into() } else { u64::MAX.into() };
                out.extend(formatted(&format!("%{spec}ll{kind}"), Number::Integer(integer(call, next().unwrap_or("0"), most))));
            }
            'f' | 'F' | 'e' | 'E' | 'g' | 'G' => out.extend(formatted(&format!("%{spec}{kind}"), Number::Float(float(call, next().unwrap_or("0"))))),
            's' | 'b' | 'q' | 'c' => {
                let value = next().unwrap_or("");
                let (text, ended) = match kind {
                    'b' => unescape_value(value),
                    'q' => (encode(&quote(value)).into_owned(), false),
                    'c' => (encode(&value.chars().take(1).collect::<String>()).into_owned(), false),
                    _ => (encode(value).into_owned(), false),
                };
                pad(&spec, &text, out)?;
                if ended {
                    return Ok(true);
                }
            }
            '(' if let Some((wanted, after)) = rest.split_once(")T") => {
                rest = after;
                let since_1970 = |time: SystemTime| time.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs() as i64;
                let seconds = match next().unwrap_or("-1") {
                    "-1" => since_1970(SystemTime::now()),
                    "-2" => since_1970(call.shell.born),
                    seconds => integer(call, seconds, i64::MAX.into()),
                };
                let zone = call.shell.get("TZ").unwrap_or("UTC0");
                let time = time_text(seconds, if wanted.is_empty() { "%X" } else { wanted }, zone);
                pad(&spec, &encode(&time), out)?;
            }
            other => return Err(usage(&format!("no format %{other}"))),
        }
    }
    let (text, ended) = unescape(rest);
    out.extend(text);
    Ok(ended)
}

fn pad(spec: &str, text: &[u8], out: &mut Vec<u8>) -> io::Result<()> {
    let (width, most) = spec.split_once('.').map_or((spec, None), |(width, most)| (width, Some(most.parse().unwrap_or(0))));
    // Text that is not text, as `%b '\377'`, counts its bytes.
    let shown = std::str::from_utf8(text).ok();
    let text = match (shown, most) {
        (Some(shown), Some(most)) => &text[..shown.char_indices().nth(most).map_or(text.len(), |(at, _)| at)],
        (None, Some(most)) => &text[..text.len().min(most)],
        _ => text,
    };
    let count = std::str::from_utf8(text).map_or(text.len(), |text| text.chars().count());
    let fill = width.trim_start_matches(['-', '0', '+', ' ', '#', '\'']).parse().unwrap_or(0usize).saturating_sub(count);
    let blanks = " ".repeat(fill);
    if width.starts_with('-') {
        out.extend_from_slice(text);
    }
    out.write_all(blanks.as_bytes())?;
    if !width.starts_with('-') {
        out.extend_from_slice(text);
    }
    Ok(())
}

/// A number, `0x1f`, `017`, or `'A` for a character's. Of a text that only begins with one that is taken, and it is a
/// mistake.
fn integer(call: &mut Call, text: &str, most: i128) -> i64 {
    if let Some(quoted) = text.strip_prefix(['\'', '"']) {
        return character(quoted);
    }
    let start = text.trim_start();
    let digits = start.strip_prefix(['-', '+']).unwrap_or(start);
    let hex = digits.strip_prefix("0x").or(digits.strip_prefix("0X")).filter(|digits| digits.starts_with(|c: char| c.is_ascii_hexdigit()));
    let (digits, base) = hex.map_or((digits, if digits.starts_with('0') { 8 } else { 10 }), |digits| (digits, 16));
    let (number, rest) = digits.split_at(digits.find(|c: char| !c.is_digit(base)).unwrap_or(digits.len()));
    let value = number.chars().filter_map(|c| c.to_digit(base)).fold(0i128, |value, digit| value.saturating_mul(base.into()).saturating_add(digit.into()));
    let value = if start.starts_with('-') { -value } else { value };
    let near = value.clamp(i64::MIN.into(), most);
    if !text.is_empty() && (number.is_empty() || !rest.is_empty() || near != value) {
        call.complain(&format!("{text} is not a whole number"));
    }
    near as i64
}

fn character(text: &str) -> i64 {
    text.chars().next().map_or(0, |c| byte(c).map_or(c as i64, i64::from))
}

fn float(call: &mut Call, text: &str) -> f64 {
    if let Some(quoted) = text.strip_prefix(['\'', '"']) {
        return character(quoted) as f64;
    }
    let start = CString::new(encode(text)).unwrap_or_default();
    let mut end = std::ptr::null_mut();
    let value = unsafe { libc::strtod(start.as_ptr(), &mut end) };
    if !text.is_empty() && (end.cast_const() == start.as_ptr() || unsafe { *end } != 0) {
        call.complain(&format!("{text} is not a number"));
    }
    value
}

enum Number {
    Integer(i64),
    Float(f64),
}

/// By the C library. `format` is made of what `format_once` let through.
fn formatted(format: &str, number: Number) -> Vec<u8> {
    let format = CString::new(format).unwrap();
    let print = |to: *mut libc::c_char, size: usize| unsafe {
        match number {
            Number::Integer(value) => libc::snprintf(to, size, format.as_ptr(), value),
            Number::Float(value) => libc::snprintf(to, size, format.as_ptr(), value),
        }
    };
    let length = print(std::ptr::null_mut(), 0).max(0) as usize;
    let mut out = vec![0; length + 1];
    print(out.as_mut_ptr().cast(), out.len());
    out.truncate(length);
    out
}
