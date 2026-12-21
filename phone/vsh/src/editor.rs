//! The line editor: keys in, an edited line and what to draw out. It does no
//! input or output of its own.

use crate::width;

#[derive(Debug, PartialEq)]
pub enum Step {
    More,
    Submit(String),
    Interrupt,
    End,
    Complete,
    Clear,
}

pub struct Editor {
    prompt: String,
    /// Columns of the prompt, which is one row long.
    indent: usize,
    cols: usize,
    line: Vec<char>,
    at: usize,
    drawn: Vec<char>,
    drawn_at: usize,
    /// The cursor's row, counted from the prompt's.
    row: usize,
    killed: Vec<char>,
    history: Vec<String>,
    /// Which line of the history is shown; its length for the line being typed.
    recalled: usize,
    typed: Vec<char>,
    escape: Escape,
    pasting: bool,
    /// Bytes of a character that has not come whole yet.
    partial: Vec<u8>,
}

enum Escape {
    No,
    Began,
    /// After ESC [ or ESC O
    Sequence(String),
}

impl Editor {
    pub fn new(prompt: String, indent: usize, cols: usize, history: Vec<String>) -> Editor {
        Editor {
            prompt,
            indent,
            cols,
            line: Vec::new(),
            at: 0,
            drawn: Vec::new(),
            drawn_at: 0,
            row: 0,
            killed: Vec::new(),
            recalled: history.len(),
            history,
            typed: Vec::new(),
            escape: Escape::No,
            pasting: false,
            partial: Vec::new(),
        }
    }

    pub fn feed(&mut self, byte: u8) -> Step {
        match std::mem::replace(&mut self.escape, Escape::No) {
            Escape::No => {}
            Escape::Began => {
                match byte {
                    b'[' | b'O' => self.escape = Escape::Sequence(String::new()),
                    b'b' => self.at = self.word_left(),
                    b'f' => self.at = self.word_right(),
                    b'd' => self.kill(self.at, self.word_right()),
                    8 | 0x7f => self.kill(self.word_left(), self.at),
                    _ => {}
                }
                return Step::More;
            }
            Escape::Sequence(mut sequence) => {
                sequence.push(byte as char);
                if (0x40..0x7f).contains(&byte) {
                    self.sequence(&sequence);
                } else {
                    self.escape = Escape::Sequence(sequence);
                }
                return Step::More;
            }
        }
        if byte == 0x1b {
            self.escape = Escape::Began;
            return Step::More;
        }
        if self.pasting && byte < b' ' {
            // Pasted lines are one text to look at, not commands that run.
            match byte {
                b'\r' => self.insert(&['\n']),
                b'\n' | b'\t' => self.insert(&[byte as char]),
                _ => {}
            }
            return Step::More;
        }
        match byte {
            b'\r' | b'\n' => return Step::Submit(self.line.iter().collect()),
            1 => self.at = 0,
            2 => self.at = self.at.saturating_sub(1),
            3 => return Step::Interrupt,
            4 if self.line.is_empty() => return Step::End,
            4 => self.delete(),
            5 => self.at = self.line.len(),
            6 => self.at = (self.at + 1).min(self.line.len()),
            8 | 0x7f if self.at > 0 => {
                self.at -= 1;
                self.delete();
            }
            b'\t' => return Step::Complete,
            0x0b => self.kill(self.at, self.line.len()),
            0x0c => return Step::Clear,
            0x0e => self.recall(1),
            0x10 => self.recall(-1),
            0x15 => self.kill(0, self.at),
            0x17 => {
                let blank = |c: &&char| **c == ' ';
                let end = self.at - self.line[..self.at].iter().rev().take_while(blank).count();
                let start = end - self.line[..end].iter().rev().take_while(|c| !blank(c)).count();
                self.kill(start, self.at);
            }
            0x19 => self.insert(&self.killed.clone()),
            0..b' ' | 0x7f => {}
            _ => self.character(byte),
        }
        Step::More
    }

    fn character(&mut self, byte: u8) {
        self.partial.push(byte);
        match std::str::from_utf8(&self.partial) {
            Ok(text) => {
                let characters: Vec<char> = text.chars().collect();
                self.partial.clear();
                self.insert(&characters);
            }
            Err(error) if error.error_len().is_some() => self.partial.clear(),
            Err(_) => {}
        }
    }

    fn sequence(&mut self, sequence: &str) {
        match sequence {
            "A" => self.recall(-1),
            "B" => self.recall(1),
            "C" => self.at = (self.at + 1).min(self.line.len()),
            "D" => self.at = self.at.saturating_sub(1),
            "H" | "1~" | "7~" => self.at = 0,
            "F" | "4~" | "8~" => self.at = self.line.len(),
            "3~" => self.delete(),
            "1;5C" | "1;3C" => self.at = self.word_right(),
            "1;5D" | "1;3D" => self.at = self.word_left(),
            "200~" => self.pasting = true,
            "201~" => self.pasting = false,
            _ => {}
        }
    }

    pub fn insert(&mut self, text: &[char]) {
        self.line.splice(self.at..self.at, text.iter().copied());
        self.at += text.len();
    }

    /// The line up to the cursor.
    pub fn before(&self) -> String {
        self.line[..self.at].iter().collect()
    }

    fn delete(&mut self) {
        if self.at < self.line.len() {
            self.line.remove(self.at);
        }
    }

    fn kill(&mut self, from: usize, to: usize) {
        if from < to {
            self.killed = self.line.drain(from..to).collect();
            self.at = from;
        }
    }

    fn word_left(&self) -> usize {
        let before = &self.line[..self.at];
        let end = before.iter().rposition(|c| c.is_alphanumeric()).map_or(0, |i| i + 1);
        before[..end].iter().rposition(|c| !c.is_alphanumeric()).map_or(0, |i| i + 1)
    }

    fn word_right(&self) -> usize {
        let after = &self.line[self.at..];
        let start = after.iter().position(|c| c.is_alphanumeric()).unwrap_or(after.len());
        self.at + start + after[start..].iter().position(|c| !c.is_alphanumeric()).unwrap_or(after.len() - start)
    }

    fn recall(&mut self, by: isize) {
        let Some(to) = self.recalled.checked_add_signed(by).filter(|&to| to <= self.history.len()) else { return };
        if self.recalled == self.history.len() {
            self.typed = std::mem::take(&mut self.line);
        }
        self.recalled = to;
        self.line = self.history.get(to).map_or_else(|| std::mem::take(&mut self.typed), |line| line.chars().collect());
        self.at = self.line.len();
    }

    // ---------------------------------------------------------------- drawing

    /// The prompt and the line on a fresh row, after the screen was cleared or something was printed.
    pub fn draw(&mut self) -> String {
        self.drawn.clear();
        self.drawn_at = 0;
        self.row = 0;
        self.prompt.clone() + &self.update()
    }

    /// The terminal has another width and has moved the text to fit it.
    pub fn resize(&mut self, cols: usize) -> String {
        self.cols = cols;
        let (row, _) = self.position(&self.drawn, self.drawn_at);
        up(row) + "\r\x1b[J" + &self.draw()
    }

    /// Past the line, for the output of its command.
    pub fn leave(&mut self) -> String {
        let out = self.finish();
        let (_, column) = self.position(&self.line, self.line.len());
        if column == 0 { out } else { out + "\r\n" }
    }

    /// To the end of the line, for something that is printed after it.
    pub fn finish(&mut self) -> String {
        let at = std::mem::replace(&mut self.at, self.line.len());
        let out = self.update();
        self.at = at;
        out
    }

    /// What brings the screen up to date.
    pub fn update(&mut self) -> String {
        if self.line == self.drawn && self.at == self.drawn_at {
            return String::new();
        }
        let old_end = self.drawn.len();
        let mut out = String::new();
        let from = if self.drawn_at == old_end && self.line.starts_with(&self.drawn) {
            old_end
        } else {
            out += &up(self.row);
            out += "\r";
            out += &right(self.indent);
            out += "\x1b[J";
            0
        };
        for &c in &self.line[from..] {
            match c {
                '\n' => out += "\r\n",
                '\t' => out.push(' '),
                _ => out.push(c),
            }
        }
        let (end_row, end_column) = self.position(&self.line, self.line.len());
        if from < self.line.len() && end_column == 0 && self.line.last() != Some(&'\n') {
            // The last column is filled, and the terminal's cursor still waits there.
            out += "\r\n";
        }
        let (row, column) = self.position(&self.line, self.at);
        if self.at < self.line.len() {
            out += &up(end_row - row);
            out += "\r";
            out += &right(column);
        }
        self.row = row;
        self.drawn.clone_from(&self.line);
        self.drawn_at = self.at;
        out
    }

    /// (row, column) of the cursor before character `at` of `line`.
    fn position(&self, line: &[char], at: usize) -> (usize, usize) {
        let (mut row, mut column) = (0, self.indent);
        for &c in &line[..at] {
            if c == '\n' {
                (row, column) = (row + 1, 0);
                continue;
            }
            let width = width::of(c);
            if column + width > self.cols {
                (row, column) = (row + 1, 0);
            }
            column += width;
        }
        if column >= self.cols { (row + 1, 0) } else { (row, column) }
    }
}

fn up(rows: usize) -> String {
    if rows == 0 { String::new() } else { format!("\x1b[{rows}A") }
}

fn right(columns: usize) -> String {
    if columns == 0 { String::new() } else { format!("\x1b[{columns}C") }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn editor(cols: usize) -> Editor {
        let mut editor = Editor::new("$ ".into(), 2, cols, vec!["first".into(), "second one".into()]);
        editor.draw();
        editor
    }

    fn type_in(editor: &mut Editor, keys: &str) {
        for byte in keys.bytes() {
            assert_eq!(editor.feed(byte), Step::More, "{keys:?}");
        }
    }

    fn line(editor: &Editor) -> String {
        format!("{}|{}", editor.before(), editor.line[editor.at..].iter().collect::<String>())
    }

    #[test]
    fn keys() {
        for (keys, result) in [
            ("abc\x1b[D\x1b[DX", "aX|bc"),
            ("abc\x01X\x05Y", "XabcY|"),
            ("a日c\x02\x7f", "a|c"),
            ("ab\x01\x04\x1b[3~", "|"),
            ("one two-three\x17\x19\x19", "one two-threetwo-three|"),
            ("one two-three\x1b\x7f", "one two-|"),
            ("one two\x1b[1;5D\x1b[1;5D\x1b[1;5C!", "one!| two"),
            ("one two\x02\x15\x05\x19", "oone tw|"),
            ("ab\x0b\x01\x0b", "|"),
            ("x\x1b[A\x1b[A\x1b[A", "first|"),
            ("x\x1b[A\x1b[A\x1b[B\x1b[B\x1b[By", "xy|"),
            ("a\x1b[200~b\rc\td\x03\x1b[201~e", "ab\nc\tde|"),
            ("a\x1b[?1;2cb\x1bOHc", "c|ab"),
            ("\u{1f600}\x7fok", "ok|"),
        ] {
            let mut editor = editor(80);
            type_in(&mut editor, keys);
            assert_eq!(line(&editor), result, "{keys:?}");
        }
    }

    #[test]
    fn keys_that_end_a_line() {
        let mut editor = editor(80);
        assert_eq!(editor.feed(4), Step::End);
        type_in(&mut editor, "ls");
        assert_eq!(editor.feed(4), Step::More);
        assert_eq!(editor.feed(9), Step::Complete);
        assert_eq!(editor.feed(13), Step::Submit("ls".into()));
        assert_eq!(editor.feed(3), Step::Interrupt);
    }

    /// Enough of a terminal to see what the editor draws.
    struct Screen {
        cols: usize,
        cells: Vec<Vec<char>>,
        row: usize,
        column: usize,
    }

    impl Screen {
        fn new(cols: usize) -> Screen {
            Screen { cols, cells: vec![vec![' '; cols]; 20], row: 0, column: 0 }
        }

        fn write(&mut self, text: &str) {
            let mut chars = text.chars();
            while let Some(c) = chars.next() {
                match c {
                    '\r' => self.column = 0,
                    '\n' => self.row += 1,
                    '\x1b' => {
                        assert_eq!(chars.next(), Some('['));
                        let mut number = String::new();
                        let end = loop {
                            match chars.next().unwrap() {
                                c if c.is_ascii_digit() => number.push(c),
                                c => break c,
                            }
                        };
                        let count = number.parse().unwrap_or(1);
                        match end {
                            'A' => self.row -= count,
                            'C' => self.column = (self.column + count).min(self.cols - 1),
                            'J' => {
                                self.cells[self.row][self.column..].fill(' ');
                                self.cells[self.row + 1..].iter_mut().for_each(|row| row.fill(' '));
                            }
                            _ => panic!("{end}"),
                        }
                    }
                    _ => {
                        // Written past the last column: the next row, as terminals do it late.
                        if self.column + width::of(c) > self.cols {
                            (self.row, self.column) = (self.row + 1, 0);
                        }
                        self.cells[self.row][self.column] = c;
                        if width::of(c) == 2 {
                            self.cells[self.row][self.column + 1] = '_';
                        }
                        self.column += width::of(c);
                    }
                }
            }
        }

        fn rows(&self) -> Vec<String> {
            let rows: Vec<String> = self.cells.iter().map(|row| row.iter().collect::<String>().trim_end().to_string()).collect();
            let used = rows.iter().rposition(|row| !row.is_empty()).map_or(0, |last| last + 1);
            rows[..used].to_vec()
        }
    }

    #[test]
    fn drawing_piece_by_piece_equals_drawing_at_once() {
        let keys = "echo 日本語日本 and more\x01X\x1b[C\x1b[C\x05 end\x1b[200~\rtwo\x1b[201~\x1b[D\x1b[D\x1b[D\x1b[D\x7f\x7fzz\x1b[A\x1b[B\x1b[D!";
        for cols in 6..30 {
            let mut editor = Editor::new("$ ".into(), 2, cols, vec!["a line that is long enough to wrap".into()]);
            let mut screen = Screen::new(cols);
            screen.write(&editor.draw());
            for byte in keys.bytes() {
                editor.feed(byte);
                screen.write(&editor.update());

                let mut whole = Screen::new(cols);
                let mut fresh = Editor::new("$ ".into(), 2, cols, Vec::new());
                fresh.line.clone_from(&editor.line);
                fresh.at = editor.at;
                whole.write(&fresh.draw());
                assert_eq!(screen.rows(), whole.rows(), "{cols} columns, {:?}", line(&editor));
                assert_eq!((screen.row, screen.column), (whole.row, whole.column), "{cols} columns, {:?}", line(&editor));
            }
        }
    }

    #[test]
    fn leaving_a_full_row_makes_no_empty_one() {
        for (text, row) in [("ab", 1), ("abcdefgh", 1), ("abcdefghi", 2)] {
            let mut editor = editor(10);
            let mut screen = Screen::new(10);
            screen.write(&editor.draw());
            type_in(&mut editor, text);
            screen.write(&editor.update());
            screen.write(&editor.leave());
            assert_eq!((screen.row, screen.column), (row, 0), "{text}");
        }
    }
}
