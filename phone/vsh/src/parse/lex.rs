//! Characters to tokens: quotes, `$`, here-documents, and what has rules of its
//! own: `[[ ]]`, `(( ))`, `NAME=( )`.

use crate::builtins::{BINARY_TESTS, is_unary_test};
use crate::parse::braces;
use crate::parse::escape::unescape_text;
use crate::parse::{Aliases, Change, Condition, Element, Error, Index, List, Missing, Parameter, Part, Redirect, Target, Word, deeper, is_name, parse_nested, parse_tokens, push, start_at_home};

#[derive(Debug, Clone, PartialEq)]
pub enum Token {
    Word(Word),
    /// `NAME=(...)`, or `+=`
    Array { name: String, append: bool, values: Vec<Element> },
    Condition(Condition),
    /// What `((...))` holds.
    Sum(String),
    Operator(&'static str),
    Redirect(Redirect),
    /// The same with a here-document: its text and end mark as written, and where they begin.
    Document { redirect: Redirect, source: String, start: usize },
    Newline,
    End,
    /// Here the text stops making sense.
    Wrong(Error),
}

/// With where it starts in the text.
pub type Tokens = Vec<(Token, usize)>;

pub struct Lexer<'a> {
    pub text: &'a [char],
    at: usize,
    /// Here-documents whose text begins after the next newline: (token, end mark, quoted, strip tabs)
    documents: Vec<(usize, String, bool, bool)>,
    /// How many things within things the words have so far.
    pub nested: usize,
    /// On which line of its script the text begins.
    pub line: usize,
    /// What a text that is not complete waits for, if that is known.
    pub missing: Option<Missing>,
    /// No more text will come: a here-document may do without its end mark.
    pub whole: bool,
    pub unended: Option<String>,
}

/// What a `)` or an `esac` has yet to close.
#[derive(Clone, Copy, PartialEq)]
enum Open {
    Parenthesis,
    /// Of `case`: the patterns, up to the `)` that has no `(`.
    Pattern,
    /// Of `case`: the commands after them.
    Arm,
}

/// Where the lines so far have come to.
pub struct Place {
    open: Vec<Open>,
    /// Whether a command may begin here, so that `[[` and `case` are more than words.
    command: bool,
    /// The `)` of a `$(`, or the end of the text.
    end: Option<char>,
}

impl Place {
    pub fn start(end: Option<char>) -> Place {
        Place { open: Vec::new(), command: true, end }
    }
}

const OPERATORS: [&str; 11] = [";;&", ";;", ";&", "&&", "||", "|&", ";", "&", "|", "(", ")"];
const REDIRECTS: [&str; 10] = ["<<<", "<<-", "<<", "<>", "<&", ">>", ">&", ">|", "<", ">"];
const BEFORE_COMMANDS: [&str; 10] = ["if", "then", "elif", "else", "while", "until", "do", "!", "time", "{"];

pub fn ends_word(c: char) -> bool {
    " \t\n;&|()<>".contains(c)
}

fn unsupported<T>(what: &str) -> Result<T, Error> {
    Err(Error::Syntax(format!("{what} is not supported")))
}

fn no_descriptor(number: &str) -> Error {
    Error::Syntax(format!("{number}: descriptors end at 255"))
}

impl<'a> Lexer<'a> {
    pub fn new(text: &'a [char]) -> Lexer<'a> {
        Lexer { text, at: 0, documents: Vec::new(), nested: 0, line: 1, missing: None, whole: false, unended: None }
    }

    /// Reads what may hold more of its kind.
    fn nest<T>(&mut self, read: impl FnOnce(&mut Self) -> Result<T, Error>) -> Result<T, Error> {
        deeper(0)?;
        let beside = std::mem::take(&mut self.nested);
        let result = read(self)?;
        self.nested = deeper(self.nested)?.max(beside);
        Ok(result)
    }

    fn peek(&self, ahead: usize) -> Option<char> {
        self.text.get(self.at + ahead).copied()
    }

    fn starts(&self, prefix: &str) -> bool {
        prefix.chars().enumerate().all(|(i, c)| self.peek(i) == Some(c))
    }

    fn eat(&mut self, text: &str) -> bool {
        let found = self.starts(text);
        self.at += if found { text.len() } else { 0 };
        found
    }

    /// With a comment after them. Gives back where that begins, or whatever else comes.
    fn skip_blanks(&mut self) -> usize {
        while self.starts(" ") || self.starts("\t") || self.starts("\\\n") {
            self.at += if self.peek(0) == Some('\\') { 2 } else { 1 };
        }
        let start = self.at;
        if self.peek(0) == Some('#') {
            self.at = self.line_end();
        }
        start
    }

    pub fn is_over(&self) -> bool {
        self.text[self.at..].iter().all(|c| c.is_whitespace())
    }

    fn line_end(&self) -> usize {
        self.text[self.at..].iter().position(|&c| c == '\n').map_or(self.text.len(), |length| self.at + length)
    }

    /// All tokens, closed by End.
    pub fn tokens(&mut self) -> Result<Tokens, Error> {
        self.tokens_to(None)
    }

    fn tokens_to(&mut self, end: Option<char>) -> Result<Tokens, Error> {
        let (mut tokens, mut place) = (Tokens::new(), Place::start(end));
        while !matches!(tokens.last(), Some((Token::End, _))) {
            self.line(&mut tokens, &mut place)?;
        }
        Ok(tokens)
    }

    /// Adds the tokens of a line, or of more when quotes or a here-document go on after it. The last is Newline or End.
    pub fn line(&mut self, tokens: &mut Tokens, place: &mut Place) -> Result<(), Error> {
        let Place { open, command, end } = place;
        let start = loop {
            let start = self.skip_blanks();
            let next = self.peek(0);
            if (next == *end && open.is_empty()) || next.is_none() {
                break start;
            }
            let in_pattern = open.last() == Some(&Open::Pattern);
            if self.eat("\n") {
                self.fill_documents(tokens)?;
                tokens.push((Token::Newline, start));
                *command = true;
                return Ok(());
            } else if self.starts("((") && let Some(text) = self.sum()? {
                tokens.push((Token::Sum(text), start));
            } else if let Some(redirect) = self.redirect(tokens)? {
                tokens.extend(redirect.into_iter().map(|token| (token, start)));
            } else if let Some(operator) = OPERATORS.into_iter().find(|operator| self.eat(operator)) {
                match (operator, open.last_mut()) {
                    ("(", top) if top != Some(&mut Open::Pattern) => open.push(Open::Parenthesis),
                    (")", Some(top @ Open::Pattern)) => *top = Open::Arm,
                    (")", Some(Open::Parenthesis)) => drop(open.pop()),
                    (";;" | ";&" | ";;&", Some(top @ Open::Arm)) => *top = Open::Pattern,
                    _ => {}
                }
                tokens.push((Token::Operator(operator), start));
                *command = true;
            } else if *command && !in_pattern && self.starts("[[") && self.peek(2).is_none_or(char::is_whitespace) {
                self.at += 2;
                let condition = self.nest(Self::either)?;
                if !self.mark("]]") {
                    return Err(self.unexpected_in_condition());
                }
                tokens.push((Token::Condition(condition), start));
                *command = false;
            } else {
                let word = self.word(ends_word)?;
                let plain = word.plain().unwrap_or_default();
                match plain {
                    "case" if *command && !in_pattern => open.push(Open::Pattern),
                    "esac" if in_pattern || (*command && open.last() == Some(&Open::Arm)) => drop(open.pop()),
                    _ => {}
                }
                // The options of `time` are before a command too.
                let timed = matches!(plain, "-p" | "--") && matches!(tokens.last(), Some((Token::Word(word), _)) if matches!(word.plain(), Some("time" | "-p")));
                *command = (*command && (timed || BEFORE_COMMANDS.contains(&plain))) || plain == "{";
                tokens.push((self.array(word)?, start));
            }
        };
        if self.whole && self.peek(0).is_none() {
            self.fill_documents(tokens)?;
        }
        if !self.documents.is_empty() || self.peek(0) != *end {
            return Err(Error::Incomplete);
        }
        tokens.push((Token::End, start));
        Ok(())
    }

    /// `NAME=` before a `(` begins an array; another word there has no meaning.
    fn array(&mut self, word: Word) -> Result<Token, Error> {
        let Some(text) = word.plain().filter(|_| self.peek(0) == Some('(')) else { return Ok(Token::Word(word)) };
        if text.ends_with(['?', '*', '+', '@', '!']) && text != "!" {
            return unsupported("a pattern with ( )");
        }
        let Some(name) = text.strip_suffix('=') else { return Ok(Token::Word(word)) };
        let (name, append) = name.strip_suffix('+').map_or((name, false), |name| (name, true));
        if !is_name(name) {
            return Ok(Token::Word(word));
        }
        self.at += 1;
        let mut values = Vec::new();
        loop {
            self.skip_blanks();
            match self.peek(0) {
                Some('\n') => self.at += 1,
                Some(')') => break self.at += 1,
                None => return Err(Error::Incomplete),
                Some(c) if ends_word(c) => return Err(Error::Syntax(format!("unexpected {c} in {name}=( )"))),
                Some(_) => match self.element_index()? {
                    Some(index) => values.push(Element { index: Some(index), word: self.word(ends_word)? }),
                    None => values.extend(braces::expand(self.word(ends_word)?)?.into_iter().map(|word| Element { index: None, word })),
                },
            }
        }
        Ok(Token::Array { name: name.into(), append, values })
    }

    /// `[index]=` of an array's element, if that is what comes: `[ab]*` is a pattern.
    fn element_index(&mut self) -> Result<Option<Word>, Error> {
        let start = self.at;
        if self.eat("[") {
            let index = self.index()?;
            if self.eat("=") {
                return Ok(Some(index));
            }
        }
        self.at = start;
        Ok(None)
    }

    /// After a `[`, with its `]`.
    fn index(&mut self) -> Result<Word, Error> {
        let (mut word, mut depth) = (Word::default(), 0);
        loop {
            let c = self.peek(0).ok_or(Error::Incomplete)?;
            self.at += 1;
            match c {
                ']' if depth == 0 => return Ok(word),
                ']' => depth -= 1,
                '[' => depth += 1,
                _ => {}
            }
            self.piece(&mut word, c)?;
        }
    }

    fn redirect(&mut self, tokens: &Tokens) -> Result<Option<Vec<Token>>, Error> {
        let start = self.at;
        if self.starts("<(") {
            return Ok(None);
        }
        let digits: String = self.text[start..].iter().take_while(|c| c.is_ascii_digit()).collect();
        self.at += digits.len();
        let mut name = None;
        if self.eat("{") {
            name = self.name().filter(|name| is_name(name) && self.eat("}"));
            if name.is_none() {
                self.at = start;
                return Ok(None);
            }
        }
        let both = digits.is_empty() && self.starts("&>") && self.eat("&");
        let Some(operator) = REDIRECTS.into_iter().find(|operator| self.eat(operator)) else {
            self.at = start;
            return Ok(None);
        };
        let input = operator.starts_with('<');
        let fd = match digits.as_str() {
            "" => !input as u8,
            _ => digits.parse().map_err(|_| no_descriptor(&digits))?,
        };
        if operator == "<>" {
            return unsupported(operator);
        }
        self.skip_blanks();
        if operator == "<" && self.eat("<(") {
            return Ok(Some(vec![Token::Redirect(Redirect { fd, name, to: Target::Output(self.commands()?) })]));
        }
        if self.starts(">(") || (operator == ">" && self.starts("(")) {
            return unsupported(">( )");
        }
        let mut word = self.word(ends_word)?;
        if word.0.is_empty() {
            return Err(if self.peek(0).is_none() { Error::Incomplete } else { Error::Syntax(format!("{operator} needs a name")) });
        }
        let target = match operator {
            "<" => Target::Read(word),
            ">" => Target::Write(word),
            ">|" => Target::Over(word),
            ">>" => Target::Append(word),
            "<<<" => {
                push(&mut word, '\n', true);
                Target::Text(word)
            }
            ">&" | "<&" => match word.plain() {
                Some("-") => Target::Close,
                Some(number) if number.chars().all(|c| c.is_ascii_digit()) => Target::Same(number.parse().map_err(|_| no_descriptor(number))?),
                _ => Target::Named { word, both: fd == 1 && !input },
            },
            _ => {
                let quoted = word.0.iter().any(|part| matches!(part, Part::Text { quoted: true, .. }));
                let mark = word.0.iter().map(|part| if let Part::Text { text, .. } = part { text.as_str() } else { "" }).collect();
                self.documents.push((tokens.len(), mark, quoted, operator == "<<-"));
                Target::Text(Word::default())
            }
        };
        let mut out = vec![Token::Redirect(Redirect { fd, name, to: target })];
        if both {
            out.push(Token::Redirect(Redirect { fd: 2, name: None, to: Target::Same(1) }));
        }
        Ok(Some(out))
    }

    fn fill_documents(&mut self, tokens: &mut Tokens) -> Result<(), Error> {
        for (token, mark, quoted, strip) in std::mem::take(&mut self.documents) {
            let (mut body, start) = (String::new(), self.at);
            let end = loop {
                if self.at >= self.text.len() && self.whole {
                    self.unended = Some(mark.clone());
                    break self.at;
                }
                if self.at >= self.text.len() {
                    self.missing = Some(Missing::Line(mark, strip));
                    return Err(Error::Incomplete);
                }
                let (begin, end) = (self.at, self.line_end());
                let line: String = self.text[begin..end].iter().collect();
                self.at = (end + 1).min(self.text.len());
                let line = if strip { line.trim_start_matches('\t') } else { &line };
                if line == mark {
                    break begin;
                }
                body.push_str(line);
                body.push('\n');
            };
            let word = if quoted { Word(vec![Part::Text { text: body, quoted: true }]) } else { self.unquoted(&body)? };
            if let Token::Redirect(Redirect { fd, name, .. }) = &mut tokens[token].0 {
                let (fd, name) = (*fd, name.take());
                let source = self.text[start..end].iter().collect::<String>() + &mark;
                tokens[token].0 = Token::Document { redirect: Redirect { fd, name, to: Target::Text(word) }, source, start };
            }
        }
        Ok(())
    }

    // ---------------------------------------------------------------- words

    fn word(&mut self, ends: fn(char) -> bool) -> Result<Word, Error> {
        let mut word = Word::default();
        loop {
            if self.eat("<(") {
                word.0.push(Part::File(self.commands()?));
                continue;
            }
            let Some(c) = self.peek(0).filter(|&c| !ends(c)) else { break };
            self.at += 1;
            self.piece(&mut word, c)?;
        }
        start_at_home(&mut word);
        Ok(word)
    }

    /// `c`, which was just read, and what belongs to it.
    fn piece(&mut self, word: &mut Word, c: char) -> Result<(), Error> {
        match c {
            '\\' => match self.peek(0) {
                Some(next) => {
                    self.at += 1;
                    if next != '\n' {
                        push(word, next, true);
                    }
                }
                None if self.whole => push(word, c, true),
                None => return Err(Error::Incomplete),
            },
            '\'' => {
                let length = self.text[self.at..].iter().position(|&c| c == '\'').ok_or(Error::Incomplete)?;
                let text = self.text[self.at..self.at + length].iter().collect();
                self.at += length + 1;
                word.0.push(Part::Text { text, quoted: true });
            }
            '"' => {
                let inner = self.quoted("\"")?;
                self.at += 1;
                if inner.0.is_empty() {
                    word.0.push(Part::Text { text: String::new(), quoted: true });
                }
                word.0.extend(inner.0);
            }
            '$' => self.dollar(word, false)?,
            '`' => self.backquoted(word, false)?,
            _ => push(word, c, false),
        }
        Ok(())
    }

    /// Text in which only `$`, backquotes and `\` mean something, up to one of `ends`; without any, to the end.
    fn quoted(&mut self, ends: &str) -> Result<Word, Error> {
        let mut word = Word::default();
        loop {
            match self.peek(0) {
                None if ends.is_empty() => return Ok(word),
                None => return Err(Error::Incomplete),
                Some(c) if ends.contains(c) => return Ok(word),
                Some(c) => {
                    self.at += 1;
                    match (c, self.peek(0)) {
                        ('$', _) => self.dollar(&mut word, true)?,
                        ('`', _) => self.backquoted(&mut word, true)?,
                        ('\\', Some('\n')) => self.at += 1,
                        ('\\', Some(next)) if "$`\\".contains(next) || ends.contains(next) => {
                            self.at += 1;
                            push(&mut word, next, true);
                        }
                        _ => push(&mut word, c, true),
                    }
                }
            }
        }
    }

    /// After a `$`.
    fn dollar(&mut self, word: &mut Word, quoted: bool) -> Result<(), Error> {
        if self.starts("((") && let Some(text) = self.sum()? {
            word.0.push(Part::Sum { expression: self.nest(|lexer| lexer.unquoted(&text))?, quoted });
        } else if self.eat("[") {
            // The same as it was written before `$((...))`.
            let start = self.at;
            self.skip_to('[', ']')?;
            let text: String = self.text[start..self.at - 1].iter().collect();
            word.0.push(Part::Sum { expression: self.nest(|lexer| lexer.unquoted(&text))?, quoted });
        } else if self.eat("(") {
            word.0.push(Part::Command { list: self.commands()?, quoted });
        } else if self.eat("{") {
            word.0.push(Part::Variable { parameter: Box::new(self.nest(|lexer| lexer.braced(quoted))?), quoted });
        } else if !quoted && self.eat("'") {
            let start = self.at;
            while self.peek(0).ok_or(Error::Incomplete)? != '\'' {
                self.at += if self.peek(0) == Some('\\') { 2 } else { 1 };
            }
            let text: String = self.text[start..self.at].iter().collect();
            self.at += 1;
            let text = unescape_text(&text.replace("\\'", "'").replace("\\\"", "\""));
            word.0.push(Part::Text { text, quoted: true });
        } else if let Some(name) = self.name() {
            word.0.push(Part::Variable { parameter: Box::new(Parameter::named(name)), quoted });
        } else if quoted || self.peek(0) != Some('"') {
            push(word, '$', quoted);
        }
        Ok(())
    }

    /// A name, or one character that stands for something: `$?`. After `$1` a digit is text.
    fn name(&mut self) -> Option<String> {
        let first = self.peek(0)?;
        let length = if first.is_ascii_alphabetic() || first == '_' {
            self.text[self.at..].iter().take_while(|c| c.is_ascii_alphanumeric() || **c == '_').count()
        } else {
            ("?#@*$!-".contains(first) || first.is_ascii_digit()) as usize
        };
        let name = self.text[self.at..self.at + length].iter().collect();
        self.at += length;
        (length > 0).then_some(name)
    }

    /// After `${`, with its `}`.
    fn braced(&mut self, quoted: bool) -> Result<Parameter, Error> {
        let start = self.at;
        // `${!#}` is the last argument, `${#}` their number, and `${!}` the last job.
        let last = self.starts("!#") && self.peek(2).is_some_and(|c| "}%#/:^,@".contains(c));
        let named = self.peek(1).is_some_and(|c| c.is_ascii_alphanumeric() || "_@*".contains(c)) || last;
        let before = self.peek(0).filter(|c| "#!".contains(*c) && named);
        self.at += before.is_some() as usize;
        let mut name = self.name().unwrap_or_default();
        while name.starts_with(|c: char| c.is_ascii_digit()) && let Some(digit) = self.peek(0).filter(char::is_ascii_digit) {
            name.push(digit);
            self.at += 1;
        }
        let mut parameter = Parameter::named(name);
        if is_name(&parameter.name) && self.eat("[") {
            parameter.index = Some(if self.eat("@]") {
                Index::Each
            } else if self.eat("*]") {
                Index::Joined
            } else {
                Index::At(self.index()?)
            });
        }
        let is_list = is_name(&parameter.name) && matches!(parameter.index, Some(Index::Each | Index::Joined));
        parameter.change = match before {
            Some('#') => Some(Change::Length),
            Some(_) if is_list => Some(Change::Keys),
            Some(_) if is_name(&parameter.name) && (self.starts("@}") || self.starts("*}")) => {
                parameter.index = Some(if self.eat("@") { Index::Each } else { Index::Joined });
                self.eat("*");
                Some(Change::Names)
            }
            _ => {
                parameter.through = before.is_some();
                self.change(quoted)?
            }
        };
        if self.eat("}") && !parameter.name.is_empty() {
            return Ok(parameter);
        }
        self.at = start;
        if quoted { self.default_in_quotes()? } else { self.word(|c| c == '}')? };
        self.peek(0).ok_or(Error::Incomplete)?;
        let text: String = self.text[start..self.at].iter().collect();
        self.at += 1;
        Ok(Parameter { change: Some(Change::Unknown(format!("${{{text}}}"))), ..Parameter::named(String::new()) })
    }

    fn change(&mut self, quoted: bool) -> Result<Option<Change>, Error> {
        if self.starts("@") && self.peek(2) == Some('}') && let Some(how) = self.peek(1).filter(|c| "QEUuLAa".contains(*c)) {
            self.at += 2;
            return Ok(Some(Change::As(how)));
        }
        let or_empty = self.starts(":") && self.peek(1).is_some_and(|c| "-=+?".contains(c)) && self.eat(":");
        let Some(operator) = self.peek(0).filter(|c| "-=+?:#%/^,".contains(*c)) else { return Ok(None) };
        self.at += 1;
        let twice = "#%/^,".contains(operator) && self.eat(&operator.to_string());
        let closes = |c| c == '}';
        Ok(Some(match operator {
            ':' => {
                let from = self.quoted(":}")?;
                let length = if self.eat(":") { Some(self.quoted("}")?) } else { None };
                Change::Slice { from, length }
            }
            '#' | '%' => Change::Trim { from_end: operator == '%', most: twice, pattern: self.word(closes)? },
            '/' => {
                let edge = self.peek(0).filter(|c| !twice && "#%".contains(*c));
                self.at += edge.is_some() as usize;
                let pattern = self.word(|c| c == '/' || c == '}')?;
                let with = if self.eat("/") { self.word(closes)? } else { Word::default() };
                Change::Replace { every: twice, edge, pattern, with }
            }
            '^' | ',' => Change::Case { upper: operator == '^', every: twice, pattern: self.word(closes)? },
            _ if quoted => Change::Default { operator, or_empty, word: self.default_in_quotes()? },
            _ => Change::Default { operator, or_empty, word: self.word(closes)? },
        }))
    }

    /// What follows `:-` in `"${x:-...}"`: of the quotes, only `"` means something.
    fn default_in_quotes(&mut self) -> Result<Word, Error> {
        let mut word = self.quoted("\"}")?;
        while self.eat("\"") {
            word.0.extend(self.quoted("\"")?.0);
            self.at += 1;
            word.0.extend(self.quoted("\"}")?.0);
        }
        Ok(word)
    }

    /// The commands of a `$(` or `<(`, with its `)`.
    fn commands(&mut self) -> Result<List, Error> {
        self.nest(|lexer| {
            let documents = std::mem::take(&mut lexer.documents);
            let tokens = lexer.tokens_to(Some(')'))?;
            lexer.at += 1;
            lexer.documents = documents;
            let list;
            (list, lexer.nested) = parse_tokens(tokens, (lexer.line, lexer.text), &Aliases::new(), lexer.nested)?;
            Ok(list)
        })
    }

    /// What is in `((...))`. None when these are two `(`, and each has its own `)`.
    fn sum(&mut self) -> Result<Option<String>, Error> {
        let start = self.at;
        self.at += 2;
        self.skip_to('(', ')')?;
        let text = self.text[start + 2..self.at - 1].iter().collect();
        if self.eat(")") {
            return Ok(Some(text));
        }
        self.at = start;
        Ok(None)
    }

    /// Past the `)` that closes the `(` before the position, or another two that belong together.
    fn skip_to(&mut self, open: char, close: char) -> Result<(), Error> {
        let mut depth = 1;
        while let Some(c) = self.peek(0) {
            self.at += 1;
            match c {
                c if c == open => depth += 1,
                c if c == close && depth == 1 => return Ok(()),
                c if c == close => depth -= 1,
                '\\' | '\'' | '"' => self.piece(&mut Word::default(), c)?,
                _ => {}
            }
        }
        Err(Error::Incomplete)
    }

    fn backquoted(&mut self, word: &mut Word, quoted: bool) -> Result<(), Error> {
        let mut text = String::new();
        loop {
            let c = self.peek(0).ok_or(Error::Incomplete)?;
            self.at += 1;
            match (c, self.peek(0)) {
                ('`', _) => break,
                ('\\', Some(next)) if "$`\\".contains(next) || (quoted && next == '"') => {
                    self.at += 1;
                    text.push(next);
                }
                _ => text.push(c),
            }
        }
        let list = self.nest(|lexer| {
            let list;
            (list, lexer.nested) = parse_nested(lexer.line, &text, true, &Aliases::new())?;
            Ok(list)
        })?;
        word.0.push(Part::Command { list, quoted });
        Ok(())
    }

    // ---------------------------------------------------------------- [[ ]]

    fn skip_space(&mut self) {
        while self.starts("\n") || self.starts(" ") || self.starts("\t") || self.starts("\\\n") {
            self.at += if self.peek(0) == Some('\\') { 2 } else { 1 };
        }
    }

    fn mark(&mut self, mark: &str) -> bool {
        self.skip_space();
        self.eat(mark)
    }

    fn unexpected_in_condition(&mut self) -> Error {
        let rest: String = self.text[self.at..].iter().skip_while(|c| c.is_whitespace()).take_while(|c| !c.is_whitespace()).collect();
        if rest.is_empty() { Error::Incomplete } else { Error::Syntax(format!("unexpected {rest} in [[ ]]")) }
    }

    fn either(&mut self) -> Result<Condition, Error> {
        let mut left = self.both()?;
        while self.mark("||") {
            left = Condition::Either(Box::new(left), Box::new(self.both()?));
            self.nested = deeper(self.nested)?;
        }
        Ok(left)
    }

    fn both(&mut self) -> Result<Condition, Error> {
        let mut left = self.test()?;
        while self.mark("&&") {
            left = Condition::Both(Box::new(left), Box::new(self.test()?));
            self.nested = deeper(self.nested)?;
        }
        Ok(left)
    }

    fn test(&mut self) -> Result<Condition, Error> {
        if self.mark("(") {
            self.nested = deeper(self.nested)?;
            let inner = self.either()?;
            return if self.mark(")") { Ok(inner) } else { Err(self.unexpected_in_condition()) };
        }
        if self.starts("]]") {
            return Err(self.unexpected_in_condition());
        }
        let first = self.operand()?;
        if first.plain() == Some("!") {
            self.nested = deeper(self.nested)?;
            return Ok(Condition::Not(Box::new(self.test()?)));
        }
        self.skip_space();
        if ["]]", "&&", "||", ")"].into_iter().any(|end| self.starts(end)) {
            return Ok(Condition::Word("-n".into(), first));
        }
        if let Some(operator) = first.plain().filter(|operator| is_unary_test(operator)) {
            return Ok(Condition::Word(operator.into(), self.operand()?));
        }
        let start = self.at;
        let operator = match self.peek(0) {
            Some(c @ ('<' | '>')) => {
                self.at += 1;
                c.to_string()
            }
            _ => self.word(ends_word)?.plain().unwrap_or_default().to_string(),
        };
        if !BINARY_TESTS.contains(&operator.as_str()) {
            self.at = start;
            return Err(self.unexpected_in_condition());
        }
        let second = if operator == "=~" { self.regex()? } else { self.operand()? };
        Ok(Condition::Words(first, operator, second))
    }

    fn operand(&mut self) -> Result<Word, Error> {
        self.skip_space();
        let word = self.word(ends_word)?;
        if word.0.is_empty() {
            return Err(self.unexpected_in_condition());
        }
        if self.peek(0) == Some('(') && word.plain().is_some_and(|text| text.ends_with(['?', '*', '+', '@', '!'])) {
            return unsupported("a pattern with ( )");
        }
        Ok(word)
    }

    /// What follows `=~`: here `(`, `|` and what else ends a word belong to it, and `\s` keeps its `\`.
    fn regex(&mut self) -> Result<Word, Error> {
        self.skip_space();
        let (mut word, mut depth) = (Word::default(), 0);
        while let Some(c) = self.peek(0).filter(|&c| if depth == 0 { !c.is_whitespace() && c != ')' } else { c != '\n' }) {
            self.at += 1;
            depth += (c == '(') as i32 - (c == ')') as i32;
            match self.peek(0) {
                Some(next) if c == '\\' && next.is_ascii_alphanumeric() => {
                    push(&mut word, c, false);
                    push(&mut word, next, false);
                    self.at += 1;
                }
                _ => self.piece(&mut word, c)?,
            }
        }
        if word.0.is_empty() || depth > 0 { Err(self.unexpected_in_condition()) } else { Ok(word) }
    }

    fn unquoted(&mut self, text: &str) -> Result<Word, Error> {
        let (word, nested) = unquoted(text)?;
        self.nested = self.nested.max(nested);
        Ok(word)
    }
}

/// A here-document or a sum: text in which only `$`, backquotes and `\` mean something. With how deep it is nested.
pub fn unquoted(text: &str) -> Result<(Word, usize), Error> {
    let text: Vec<char> = text.chars().collect();
    let mut lexer = Lexer::new(&text);
    Ok((lexer.quoted("")?, lexer.nested))
}
