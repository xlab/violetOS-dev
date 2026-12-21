//! less: a file a page at a time. It reads keys as they are typed.

use super::{Call, usage};
use crate::streams::Input;
use crate::tty::{Keys, Tty};
use crate::width;
use std::io::{self, Write};
use std::sync::Arc;

pub fn less(call: &mut Call) -> io::Result<i32> {
    let name = call.args.first().cloned().unwrap_or("-".into());
    if name == "-" && matches!(call.io.input, Input::Tty(_) | Input::Empty) {
        return Err(usage("needs a file"));
    }
    let bytes = call.read(&name)?;
    let Some(tty) = call.io.out.terminal() else { return call.out.write_all(&bytes).map(|()| 0) };
    let text = String::from_utf8_lossy(&bytes).replace('\t', "    ");
    let lines: Vec<String> = text.lines().map(plain).collect();
    tty.set_raw(true);
    // The other screen: what was there comes back afterwards.
    let result = tty.write(b"\x1b[?1049h", None).and_then(|()| page(tty, &lines));
    let _ = tty.write(b"\x1b[?1049l", None);
    tty.set_raw(false);
    result.map(|()| 0)
}

/// Without control characters, which would move the cursor.
fn plain(line: &str) -> String {
    line.chars().filter(|c| !c.is_control()).collect()
}

/// Pieces of a line that fit in a row.
fn rows_of(line: &str, cols: usize) -> Vec<&str> {
    let (mut rows, mut start, mut column) = (Vec::new(), 0, 0);
    for (at, c) in line.char_indices() {
        if column + width::of(c) > cols {
            rows.push(&line[start..at]);
            (start, column) = (at, 0);
        }
        column += width::of(c);
    }
    rows.push(&line[start..]);
    rows
}

fn page(tty: &Arc<Tty>, lines: &[String]) -> io::Result<()> {
    let mut top = 0;
    let mut wanted = String::new();
    let mut asking = false;
    loop {
        let (cols, height) = tty.size();
        let rows: Vec<(usize, &str)> = lines.iter().enumerate().flat_map(|(i, line)| rows_of(line, cols).into_iter().map(move |row| (i, row))).collect();
        let page = height.saturating_sub(1).max(1);
        let last = rows.len().saturating_sub(page);
        top = top.min(last);
        let mut out = String::from("\x1b[H");
        for i in 0..page {
            let row = rows.get(top + i).map_or("", |(_, row)| row);
            let marked = if wanted.is_empty() || asking { row.to_string() } else { row.replace(&wanted, &format!("\x1b[7m{wanted}\x1b[27m")) };
            out += &format!("{marked}\x1b[K\r\n");
        }
        out += &match () {
            () if asking => format!("/{wanted}\x1b[K"),
            () if top >= last => "\x1b[7m(end)\x1b[0m\x1b[K".into(),
            () => format!("\x1b[7m{}%\x1b[0m\x1b[K", (top + page) * 100 / rows.len().max(1)),
        };
        tty.write(out.as_bytes(), None)?;

        let keys = match tty.keys(None) {
            Keys::Typed(keys) => keys,
            Keys::Resized | Keys::Nothing => continue,
            Keys::Closed => return Ok(()),
        };
        let find = |from: usize, wanted: &str| (from..rows.len()).find(|&i| rows[i].1.contains(wanted));
        if asking {
            for key in String::from_utf8_lossy(&keys).chars() {
                match key {
                    '\r' => {
                        asking = false;
                        top = find(top, &wanted).unwrap_or(top);
                    }
                    '\x7f' => drop(wanted.pop()),
                    '\x03' | '\x1b' => {
                        asking = false;
                        wanted.clear();
                    }
                    _ => wanted.push(key),
                }
            }
            continue;
        }
        match keys.as_slice() {
            b"q" | b"\x03" | b"\x1b" => return Ok(()),
            b" " | b"f" | b"\x1b[6~" | b"\x06" => top += page,
            b"b" | b"\x1b[5~" | b"\x02" => top = top.saturating_sub(page),
            b"d" | b"\x04" => top += page / 2,
            b"u" | b"\x15" => top = top.saturating_sub(page / 2),
            b"j" | b"\r" | b"\x1b[B" | b"\x1bOB" => top += 1,
            b"k" | b"\x1b[A" | b"\x1bOA" => top = top.saturating_sub(1),
            b"g" | b"\x1b[H" => top = 0,
            b"G" | b"\x1b[F" => top = last,
            b"n" if !wanted.is_empty() => top = find(top + 1, &wanted).unwrap_or(top),
            b"/" => {
                asking = true;
                wanted.clear();
            }
            _ => {}
        }
    }
}
