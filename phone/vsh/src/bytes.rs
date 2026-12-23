//! Text that need not be UTF-8: names, variables and scripts are any bytes, and the shell works with characters. A
//! byte that belongs to no character has one that stands in for it, U+10FF80 to U+10FFFF, for as long as it is in the
//! shell. These mean nothing to anybody; where one is in a text itself, its four bytes are taken like that too.

use std::borrow::Cow;
use std::ffi::{OsStr, OsString};
use std::io;
use std::os::unix::ffi::{OsStrExt, OsStringExt};

/// For the byte 0x80. In UTF-8 each of them begins with 0xf4.
const FIRST: u32 = 0x10ff80;

fn stand_in(byte: &u8) -> char {
    char::from_u32(FIRST + *byte as u32 - 0x80).unwrap()
}

/// The byte that a character stands in for.
pub fn byte(c: char) -> Option<u8> {
    (c as u32).checked_sub(FIRST).map(|number| number as u8 + 0x80)
}

pub fn decode(bytes: &[u8]) -> String {
    let mut text = String::with_capacity(bytes.len());
    for chunk in bytes.utf8_chunks() {
        for part in chunk.valid().split_inclusive(|c| byte(c).is_some()) {
            let taken = if part.ends_with(|c| byte(c).is_some()) { 4 } else { 0 };
            let (valid, bytes) = part.split_at(part.len() - taken);
            text += valid;
            text.extend(bytes.as_bytes().iter().map(stand_in));
        }
        text.extend(chunk.invalid().iter().map(stand_in));
    }
    text
}

pub fn encode(text: &str) -> Cow<'_, [u8]> {
    if !text.as_bytes().contains(&0xf4) {
        return Cow::Borrowed(text.as_bytes());
    }
    let mut bytes = Vec::with_capacity(text.len());
    for c in text.chars() {
        match byte(c) {
            Some(byte) => bytes.push(byte),
            None => bytes.extend_from_slice(c.encode_utf8(&mut [0; 4]).as_bytes()),
        }
    }
    Cow::Owned(bytes)
}

pub fn from_os(name: impl AsRef<OsStr>) -> String {
    decode(name.as_ref().as_bytes())
}

/// For a file's name, an argument or a variable of a program.
pub fn to_os(text: &str) -> OsString {
    OsString::from_vec(encode(text).into_owned())
}

/// What this process was given.
pub fn environment() -> impl Iterator<Item = (String, String)> {
    std::env::vars_os().map(|(name, value)| (from_os(name), from_os(value)))
}

/// The text of a script. A program is none: it has a zero in what would be its first line. In what follows the commands
/// of a script there may be some.
pub fn script(bytes: &[u8]) -> io::Result<String> {
    match bytes.split(|&byte| byte == b'\n').next() {
        Some(line) if line.contains(&0) => Err(io::Error::other("is not a script")),
        _ => Ok(decode(bytes)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn there_and_back() {
        let all: Vec<u8> = (0..=255).collect();
        for (bytes, characters) in [
            (&b"abc"[..], 3),
            ("日é\u{10ff7f}".as_bytes(), 3),
            (b"Andr\xe9 \xe9t\xe9", 9),
            (b"\xe6\x97", 2),
            ("a\u{10ff80}b\u{10ffff}".as_bytes(), 10),
            (&all, 256),
        ] {
            let text = decode(bytes);
            assert_eq!((encode(&text).as_ref(), text.chars().count()), (bytes, characters), "{bytes:?}");
        }
        assert_eq!(byte('é'), None);
    }
}
