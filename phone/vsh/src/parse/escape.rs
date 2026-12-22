//! `\n` and its like to characters, and text to what the shell reads back.

use crate::bytes::{decode, encode};
use std::iter::Peekable;
use std::str::Chars;

/// (what the text says, whether a `\c` ended it)
pub fn unescape(text: &str) -> (Vec<u8>, bool) {
    characters(text, 2, true)
}

/// The same as a text of the shell, which ends at a zero as in C: no program could be given one.
pub fn unescape_text(text: &str) -> String {
    let bytes = unescape(text).0;
    decode(bytes.split(|&byte| byte == 0).next().unwrap_or_default())
}

/// The same for `%b`, where the 0 of `\0101` is not one of the three digits.
pub fn unescape_value(text: &str) -> (Vec<u8>, bool) {
    characters(text, 3, true)
}

/// The same for `echo -e`, where digits mean something only after that 0.
pub fn unescape_echo(text: &str) -> (Vec<u8>, bool) {
    characters(text, 3, false)
}

fn characters(text: &str, after_zero: usize, without_zero: bool) -> (Vec<u8>, bool) {
    let mut out = Vec::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.extend_from_slice(&encode(c.encode_utf8(&mut [0; 4])));
            continue;
        }
        match chars.next() {
            Some('n') => out.push(b'\n'),
            Some('t') => out.push(b'\t'),
            Some('r') => out.push(b'\r'),
            Some('a') => out.push(7),
            Some('b') => out.push(8),
            Some('f') => out.push(0x0c),
            Some('v') => out.push(0x0b),
            Some('e' | 'E') => out.push(0x1b),
            Some('0') => out.push(code(&mut chars, 0, 8, after_zero) as u8),
            Some(digit @ '1'..='7') if without_zero => out.push(code(&mut chars, digit as u32 - '0' as u32, 8, 2) as u8),
            Some('x') => out.push(code(&mut chars, 0, 16, 2) as u8),
            Some(letter @ ('u' | 'U')) => {
                let code = code(&mut chars, 0, 16, if letter == 'u' { 4 } else { 8 });
                out.extend(char::from_u32(code).unwrap_or(char::REPLACEMENT_CHARACTER).to_string().bytes());
            }
            Some('c') => return (out, true),
            Some('\\') | None => out.push(b'\\'),
            Some(other) => {
                out.push(b'\\');
                out.extend_from_slice(&encode(other.encode_utf8(&mut [0; 4])));
            }
        }
    }
    (out, false)
}

/// At most so many digits, after those that `value` stands for.
fn code(chars: &mut Peekable<Chars>, mut value: u32, radix: u32, most: usize) -> u32 {
    for _ in 0..most {
        let Some(digit) = chars.peek().and_then(|c| c.to_digit(radix)) else { break };
        value = value * radix + digit;
        chars.next();
    }
    value
}

/// One word that says `text`, as bash's `%q` writes it.
pub fn quote(text: &str) -> String {
    if text.is_empty() {
        return "''".into();
    }
    if text.chars().any(|c| c.is_control()) {
        let mut out = String::from("$'");
        for c in text.chars() {
            match c {
                '\n' => out += "\\n",
                '\t' => out += "\\t",
                '\r' => out += "\\r",
                '\\' | '\'' => out.extend(['\\', c]),
                c if c.is_ascii_control() => out += &format!("\\{:03o}", c as u32),
                c if c.is_control() => out += &format!("\\u{:04x}", c as u32),
                c => out.push(c),
            }
        }
        return out + "'";
    }
    let mut out = String::new();
    for (at, c) in text.char_indices() {
        // `~` is a home folder at the start, and in what is assigned after `:` and `=` too.
        let starts = at == 0 || (c == '~' && text[..at].ends_with([':', '=']));
        if " \t\\'\"$`|;&()<>*?[]{}!^,".contains(c) || (starts && "~#".contains(c)) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// The same, with quotes even around what needs none: `${name@Q}`.
pub fn always_quoted(text: &str) -> String {
    if text.chars().any(|c| c.is_control()) { quote(text) } else { in_quotes(text) }
}

/// The same only where quotes are needed, as `set -x` shows it.
pub fn quoted_if_needed(text: &str) -> String {
    let plain = text.replace(',', "");
    if !plain.is_empty() && quote(&plain) == plain { text.into() } else { always_quoted(text) }
}

/// The same in `' '`, which reads better.
pub fn in_quotes(text: &str) -> String {
    format!("'{}'", text.replace('\'', "'\\''"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn there_and_back() {
        for (escaped, text) in [("a\\tb\\x41\\101\\0010\\q\\\\", "a\tbAA\x010\\q\\"), ("\\u00e9\\e", "é\x1b"), ("a\\cb", "a")] {
            assert_eq!(String::from_utf8(unescape(escaped).0).unwrap(), text, "{escaped}");
        }
        assert_eq!(unescape_value("\\0101\\0"), (b"A\0".to_vec(), false));
        for (text, quoted) in [("a-b/c.d", "a-b/c.d"), ("", "''"), ("a b's", "a\\ b\\'s"), ("a\nb'", "$'a\\nb\\''"), ("~", "\\~"), ("a~#", "a~#"), ("a:~/b", "a:\\~/b"), ("\u{85}1", "$'\\u00851'")] {
            assert_eq!(quote(text), quoted);
        }
        assert_eq!(in_quotes("a b's"), "'a b'\\''s'");
    }
}
