//! stty: what the terminal of programs does with what goes through it.

use super::{Call, unknown, usage};
use crate::pty::{self, Modes, NO_KEY, Pty};
use crate::streams::Input;
use std::fs::File;
use std::io::{self, Write};
use std::sync::Arc;

/// Where a mode is.
#[derive(Clone, Copy, PartialEq)]
enum Part {
    Control,
    Input,
    Output,
    Local,
}

const MODES: [(Part, &str, libc::tcflag_t); 31] = [
    (Part::Control, "parenb", libc::PARENB),
    (Part::Control, "cstopb", libc::CSTOPB),
    (Part::Control, "cread", libc::CREAD),
    (Part::Input, "ignbrk", libc::IGNBRK),
    (Part::Input, "brkint", libc::BRKINT),
    (Part::Input, "parmrk", libc::PARMRK),
    (Part::Input, "istrip", libc::ISTRIP),
    (Part::Input, "inlcr", libc::INLCR),
    (Part::Input, "igncr", libc::IGNCR),
    (Part::Input, "icrnl", libc::ICRNL),
    (Part::Input, "ixon", libc::IXON),
    (Part::Input, "ixoff", libc::IXOFF),
    (Part::Input, "imaxbel", libc::IMAXBEL),
    (Part::Input, "iutf8", libc::IUTF8),
    (Part::Output, "opost", libc::OPOST),
    (Part::Output, "onlcr", libc::ONLCR),
    (Part::Output, "ocrnl", libc::OCRNL),
    (Part::Output, "onocr", libc::ONOCR),
    (Part::Output, "onlret", libc::ONLRET),
    (Part::Local, "isig", libc::ISIG),
    (Part::Local, "icanon", libc::ICANON),
    (Part::Local, "iexten", libc::IEXTEN),
    (Part::Local, "echo", libc::ECHO),
    (Part::Local, "echoe", libc::ECHOE),
    (Part::Local, "echok", libc::ECHOK),
    (Part::Local, "echonl", libc::ECHONL),
    (Part::Local, "noflsh", libc::NOFLSH),
    (Part::Local, "tostop", libc::TOSTOP),
    (Part::Local, "echoprt", libc::ECHOPRT),
    (Part::Local, "echoctl", libc::ECHOCTL),
    (Part::Local, "echoke", libc::ECHOKE),
];

const KEYS: [(&str, usize); 14] = [
    ("intr", libc::VINTR),
    ("quit", libc::VQUIT),
    ("erase", libc::VERASE),
    ("kill", libc::VKILL),
    ("eof", libc::VEOF),
    ("eol", libc::VEOL),
    ("eol2", libc::VEOL2),
    ("start", libc::VSTART),
    ("stop", libc::VSTOP),
    ("susp", libc::VSUSP),
    ("rprnt", libc::VREPRINT),
    ("werase", libc::VWERASE),
    ("lnext", libc::VLNEXT),
    ("discard", libc::VDISCARD),
];

/// A pane's, which the shell keeps open, or the one that this shell was started on.
pub enum Terminal {
    Pane(Arc<Pty>),
    File(Arc<File>),
}

impl Terminal {
    pub fn file(&self) -> &File {
        match self {
            Terminal::Pane(pty) => pty.file(),
            Terminal::File(file) => file,
        }
    }
}

/// That of the input.
pub fn terminal(call: &Call) -> Option<Terminal> {
    match &call.io.input {
        Input::Tty(tty) => tty.terminal().map(Terminal::Pane),
        Input::File(file) => Modes::of(file).map(|_| Terminal::File(file.clone())),
        Input::Empty => None,
    }
}

pub fn stty(call: &mut Call) -> io::Result<i32> {
    let terminal = terminal(call).ok_or_else(|| usage("the input is no terminal"))?;
    let file = terminal.file();
    let mut modes = Modes::of(file).ok_or_else(io::Error::last_os_error)?;
    let (cols, rows) = pty::size(file).unwrap_or_default();
    let before = modes;
    let mut words = call.args.iter().map(String::as_str);
    let Some(first) = call.args.first() else { return show(call, &modes, None) };
    match first.as_str() {
        "-a" | "--all" => return show(call, &modes, Some((cols, rows))),
        "-g" | "--save" => return writeln!(call.out, "{}", written(&modes)).map(|()| 0),
        _ => {}
    }
    let mut size = (cols, rows);
    while let Some(word) = words.next() {
        let mut value = || words.next().ok_or_else(|| usage(&format!("{word} needs a value")));
        match word {
            "size" => writeln!(call.out, "{rows} {cols}")?,
            "speed" => writeln!(call.out, "38400")?,
            "rows" => size.1 = super::number(value()?)?,
            "cols" | "columns" => size.0 = super::number(value()?)?,
            "sane" => modes.make_sane(),
            "raw" | "-cooked" => {
                // Unlike cfmakeraw this leaves the echo as it is.
                let echo = modes.0.c_lflag & (libc::ECHO | libc::ECHONL);
                modes.make_raw();
                modes.0.c_lflag |= echo;
            }
            "cooked" | "-raw" => {
                modes.0.c_iflag |= libc::BRKINT | libc::ICRNL | libc::IXON;
                modes.0.c_oflag |= libc::OPOST;
                modes.0.c_lflag |= libc::ISIG | libc::ICANON | libc::IEXTEN;
            }
            "min" => modes.0.c_cc[libc::VMIN] = super::number(value()?)?.min(255) as u8,
            "time" => modes.0.c_cc[libc::VTIME] = super::number(value()?)?.min(255) as u8,
            _ => {
                let (name, on) = word.strip_prefix('-').map_or((word, true), |name| (name, false));
                if let Some(&(_, key)) = KEYS.iter().find(|(name, _)| *name == word) {
                    modes.0.c_cc[key] = key_of(value()?)?;
                } else if let Some(&(part, _, flag)) = MODES.iter().find(|(_, known, _)| *known == name) {
                    let place = place(&mut modes, part);
                    if on { *place |= flag } else { *place &= !flag }
                } else {
                    modes = saved(word, modes).ok_or_else(|| unknown(&format!("no mode {word}")))?;
                }
            }
        }
    }
    if size != (cols, rows) {
        pty::set_size(file, size.0, size.1)?;
    }
    if written(&modes) != written(&before) {
        modes.set(file)?;
    }
    Ok(0)
}

fn place(modes: &mut Modes, part: Part) -> &mut libc::tcflag_t {
    match part {
        Part::Control => &mut modes.0.c_cflag,
        Part::Input => &mut modes.0.c_iflag,
        Part::Output => &mut modes.0.c_oflag,
        Part::Local => &mut modes.0.c_lflag,
    }
}

/// All of them, or only what is not as `sane` makes it.
fn show(call: &mut Call, modes: &Modes, size: Option<(usize, usize)>) -> io::Result<i32> {
    let (mut modes, mut sane) = (*modes, *modes);
    sane.make_sane();
    match size {
        Some((cols, rows)) => writeln!(call.out, "speed 38400 baud; rows {rows}; columns {cols};")?,
        None => writeln!(call.out, "speed 38400 baud;")?,
    }
    let wanted = |same: bool| size.is_some() || !same;
    let key = |(name, key): &(&str, usize)| wanted(modes.0.c_cc[*key] == sane.0.c_cc[*key]).then(|| format!("{name} = {};", shown(modes.0.c_cc[*key])));
    let mut lines = vec![KEYS.iter().filter_map(key).collect::<Vec<_>>()];
    if !modes.has(libc::ICANON) {
        lines[0].push(format!("min = {}; time = {};", modes.0.c_cc[libc::VMIN], modes.0.c_cc[libc::VTIME]));
    }
    for part in [Part::Control, Part::Input, Part::Output, Part::Local] {
        let mut words = Vec::new();
        for &(_, name, flag) in MODES.iter().filter(|(of, ..)| *of == part) {
            let (on, usual) = (*place(&mut modes, part) & flag != 0, *place(&mut sane, part) & flag != 0);
            if wanted(on == usual) {
                words.push(format!("{}{name}", if on { "" } else { "-" }));
            }
        }
        lines.push(words);
    }
    for line in lines.iter().filter(|line| !line.is_empty()) {
        writeln!(call.out, "{}", line.join(" "))?;
    }
    Ok(0)
}

fn shown(key: u8) -> String {
    match key {
        NO_KEY => "<undef>".into(),
        0x7f => "^?".into(),
        0..0x20 => format!("^{}", (key + b'@') as char),
        0x20..0x7f => (key as char).into(),
        _ => format!("M-{}", shown(key - 0x80)),
    }
}

/// `^C`, `undef`, or the key itself.
fn key_of(text: &str) -> io::Result<u8> {
    match text.as_bytes() {
        b"undef" | b"^-" => Ok(NO_KEY),
        b"^?" => Ok(0x7f),
        [b'^', key] => Ok(key & 0x1f),
        [key] => Ok(*key),
        _ => Err(usage(&format!("{text} is no key"))),
    }
}

/// All of them for another `stty`.
fn written(modes: &Modes) -> String {
    let modes = &modes.0;
    let parts = [modes.c_iflag, modes.c_oflag, modes.c_cflag, modes.c_lflag].map(|part| format!("{part:x}"));
    parts.into_iter().chain(modes.c_cc.iter().map(|key| format!("{key:x}"))).collect::<Vec<_>>().join(":")
}

fn saved(text: &str, mut modes: Modes) -> Option<Modes> {
    let numbers = text.split(':').map(|number| libc::tcflag_t::from_str_radix(number, 16).ok()).collect::<Option<Vec<_>>>()?;
    let [input, output, control, local, keys @ ..] = numbers.as_slice() else { return None };
    if keys.len() != modes.0.c_cc.len() {
        return None;
    }
    (modes.0.c_iflag, modes.0.c_oflag, modes.0.c_cflag, modes.0.c_lflag) = (*input, *output, *control, *local);
    modes.0.c_cc.iter_mut().zip(keys).for_each(|(to, key)| *to = *key as libc::cc_t);
    Some(modes)
}
