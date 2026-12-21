//! The shell's language: words, quotes, `$name`, `$(...)`, pipelines, redirects,
//! `; & && ||`, `if`, `while`, `until`, `for`, `{ }`, `( )`, here-documents.
//! No functions, no arithmetic, no `case`: python3 is there for programs.

use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Word(pub Vec<Part>);

#[derive(Debug, Clone, PartialEq)]
pub enum Part {
    Text { text: String, quoted: bool },
    /// `$name`, or `${name:-other}`.
    Variable { name: String, other: Option<Word>, quoted: bool },
    Command { list: List, quoted: bool },
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct List(pub Vec<Item>);

#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub first: Pipeline,
    /// (true for `&&`, what follows it)
    pub rest: Vec<(bool, Pipeline)>,
    pub background: bool,
    pub source: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Pipeline {
    pub negate: bool,
    pub timed: bool,
    pub stages: Vec<Command>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Command {
    pub body: Body,
    pub redirects: Vec<Redirect>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Body {
    Simple { assignments: Vec<(String, Word)>, words: Vec<Word> },
    If { arms: Vec<(List, List)>, otherwise: Option<List> },
    Loop { until: bool, test: List, body: List },
    For { name: String, words: Vec<Word>, body: List },
    Group(List),
    Subshell(List),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Redirect {
    pub fd: u8,
    pub to: Target,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Target {
    Read(Word),
    Write(Word),
    Append(Word),
    /// `2>&1`
    Same(u8),
    /// `<<END`: the text itself.
    Text(Word),
}

#[derive(Debug, PartialEq)]
pub enum Error {
    /// More lines may complete it.
    Incomplete,
    Syntax(String),
}

pub type Aliases = BTreeMap<String, String>;

pub fn parse(text: &str, aliases: &Aliases) -> Result<List, Error> {
    let tokens = Lexer { text: text.chars().collect(), at: 0, documents: Vec::new() }.tokens()?;
    let mut parser = Parser { tokens, at: 0, aliases, expanded: Vec::new(), text: text.chars().collect() };
    let list = parser.list()?;
    match parser.peek() {
        Token::End => Ok(list),
        other => Err(unexpected(other)),
    }
}

fn unexpected(token: &Token) -> Error {
    Error::Syntax(match token {
        Token::End => return Error::Incomplete,
        Token::Newline => "unexpected end of line".into(),
        Token::Operator(text) => format!("unexpected {text}"),
        Token::Redirect(..) => "unexpected redirect".into(),
        Token::Word(word) => format!("unexpected {}", word.plain().unwrap_or("word")),
    })
}

impl Word {
    fn plain(&self) -> Option<&str> {
        match self.0.as_slice() {
            [Part::Text { text, quoted: false }] => Some(text),
            _ => None,
        }
    }
}

pub fn is_name(text: &str) -> bool {
    let mut chars = text.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_') && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

// ---------------------------------------------------------------- characters to tokens

#[derive(Debug, Clone, PartialEq)]
enum Token {
    Word(Word),
    Operator(&'static str),
    Redirect(u8, Target),
    Newline,
    End,
}

struct Lexer {
    text: Vec<char>,
    at: usize,
    /// Here-documents whose text begins after the next newline: (token, end mark, quoted, strip tabs)
    documents: Vec<(usize, String, bool, bool)>,
}

const OPERATORS: [&str; 8] = ["&&", "||", ";", "&", "|", "(", ")", "\n"];

impl Lexer {
    fn peek(&self, ahead: usize) -> Option<char> {
        self.text.get(self.at + ahead).copied()
    }

    fn starts(&self, prefix: &str) -> bool {
        prefix.chars().enumerate().all(|(i, c)| self.peek(i) == Some(c))
    }

    /// (token, where it starts in the text), closed by End.
    fn tokens(&mut self) -> Result<Vec<(Token, usize)>, Error> {
        let mut tokens = Vec::new();
        loop {
            while matches!(self.peek(0), Some(' ' | '\t')) || self.starts("\\\n") {
                self.at += if self.peek(0) == Some('\\') { 2 } else { 1 };
            }
            if self.peek(0) == Some('#') {
                while !matches!(self.peek(0), None | Some('\n')) {
                    self.at += 1;
                }
            }
            let start = self.at;
            let Some(next) = self.peek(0) else { break };
            if next == '\n' {
                self.at += 1;
                self.fill_documents(&mut tokens)?;
                tokens.push((Token::Newline, start));
            } else if let Some(redirect) = self.redirect(&mut tokens)? {
                tokens.extend(redirect.into_iter().map(|token| (token, start)));
            } else if let Some(operator) = OPERATORS.into_iter().find(|operator| self.starts(operator)) {
                self.at += operator.len();
                tokens.push((Token::Operator(operator), start));
            } else {
                tokens.push((Token::Word(self.word(|c| " \t\n;&|()<>".contains(c))?), start));
            }
        }
        if !self.documents.is_empty() {
            return Err(Error::Incomplete);
        }
        tokens.push((Token::End, self.at));
        Ok(tokens)
    }

    fn redirect(&mut self, tokens: &mut [(Token, usize)]) -> Result<Option<Vec<Token>>, Error> {
        let start = self.at;
        let digit = self.peek(0).filter(|c| matches!(c, '0'..='2') && matches!(self.peek(1), Some('<' | '>')));
        let both = self.starts("&>");
        self.at += (digit.is_some() || both) as usize;
        let operator = ["<<-", "<<", ">>", ">&", "<", ">"].into_iter().find(|operator| self.starts(operator));
        let Some(operator) = operator else {
            self.at = start;
            return Ok(None);
        };
        self.at += operator.len();
        while matches!(self.peek(0), Some(' ' | '\t')) {
            self.at += 1;
        }
        let word = self.word(|c| " \t\n;&|()<>".contains(c))?;
        if word.0.is_empty() {
            return Err(if self.peek(0).is_none() { Error::Incomplete } else { Error::Syntax(format!("{operator} needs a name")) });
        }
        let fd = digit.map_or(if operator.starts_with('<') { 0 } else { 1 }, |c| c as u8 - b'0');
        let target = match operator {
            "<" => Target::Read(word),
            ">" => Target::Write(word),
            ">>" => Target::Append(word),
            ">&" => match word.plain() {
                Some("1") => Target::Same(1),
                Some("2") => Target::Same(2),
                _ => return Err(Error::Syntax(">& needs 1 or 2".into())),
            },
            _ => {
                let quoted = word.0.iter().any(|part| matches!(part, Part::Text { quoted: true, .. }));
                let mark = word.0.iter().map(|part| if let Part::Text { text, .. } = part { text.as_str() } else { "" }).collect();
                self.documents.push((tokens.len(), mark, quoted, operator == "<<-"));
                Target::Text(Word::default())
            }
        };
        let mut out = vec![Token::Redirect(fd, target)];
        if both {
            out.push(Token::Redirect(2, Target::Same(1)));
        }
        Ok(Some(out))
    }

    fn fill_documents(&mut self, tokens: &mut [(Token, usize)]) -> Result<(), Error> {
        for (token, mark, quoted, strip) in std::mem::take(&mut self.documents) {
            let mut body = String::new();
            loop {
                if self.at >= self.text.len() {
                    return Err(Error::Incomplete);
                }
                let end = self.text[self.at..].iter().position(|&c| c == '\n').map_or(self.text.len(), |n| self.at + n);
                let line: String = self.text[self.at..end].iter().collect();
                self.at = (end + 1).min(self.text.len());
                let line = if strip { line.trim_start_matches('\t') } else { &line };
                if line == mark {
                    break;
                }
                body.push_str(line);
                body.push('\n');
            }
            let word = if quoted {
                Word(vec![Part::Text { text: body, quoted: true }])
            } else {
                Lexer { text: body.chars().collect(), at: 0, documents: Vec::new() }.quoted(None)?
            };
            tokens[token].0 = Token::Redirect(0, Target::Text(word));
        }
        Ok(())
    }

    fn word(&mut self, ends: fn(char) -> bool) -> Result<Word, Error> {
        let mut word = Word::default();
        while let Some(c) = self.peek(0).filter(|&c| !ends(c)) {
            self.at += 1;
            match c {
                '\\' => match self.peek(0) {
                    None => return Err(Error::Incomplete),
                    Some('\n') => self.at += 1,
                    Some(next) => {
                        self.at += 1;
                        push(&mut word, next, true);
                    }
                },
                '\'' => {
                    let length = self.text[self.at..].iter().position(|&c| c == '\'').ok_or(Error::Incomplete)?;
                    let text = self.text[self.at..self.at + length].iter().collect();
                    self.at += length + 1;
                    word.0.push(Part::Text { text, quoted: true });
                }
                '"' => {
                    let inner = self.quoted(Some('"'))?;
                    if inner.0.is_empty() {
                        word.0.push(Part::Text { text: String::new(), quoted: true });
                    }
                    word.0.extend(inner.0);
                }
                '$' => self.dollar(&mut word, false)?,
                '`' => self.backquoted(&mut word, false)?,
                _ => push(&mut word, c, false),
            }
        }
        Ok(word)
    }

    /// Text in which only `$`, backquotes and `\` mean something, up to `end`.
    fn quoted(&mut self, end: Option<char>) -> Result<Word, Error> {
        let mut word = Word::default();
        loop {
            let c = self.peek(0);
            self.at += 1;
            match c {
                c if c == end => return Ok(word),
                None => return Err(Error::Incomplete),
                Some('$') => self.dollar(&mut word, true)?,
                Some('`') => self.backquoted(&mut word, true)?,
                Some('\\') => match self.peek(0) {
                    Some('\n') => self.at += 1,
                    Some(next) if "$`\\".contains(next) || Some(next) == end => {
                        self.at += 1;
                        push(&mut word, next, true);
                    }
                    _ => push(&mut word, '\\', true),
                },
                Some(c) => push(&mut word, c, true),
            }
        }
    }

    /// After a `$`.
    fn dollar(&mut self, word: &mut Word, quoted: bool) -> Result<(), Error> {
        let variable = |name: String, other| Part::Variable { name, other, quoted };
        match self.peek(0) {
            Some('(') => {
                if self.peek(1) == Some('(') {
                    return Err(Error::Syntax("$(( )) is not supported; python3 -c does sums".into()));
                }
                let start = self.at + 1;
                self.at = start;
                self.skip_to_parenthesis()?;
                let text: String = self.text[start..self.at - 1].iter().collect();
                word.0.push(Part::Command { list: parse(&text, &Aliases::new())?, quoted });
            }
            Some('{') => {
                self.at += 1;
                let mut name = String::new();
                while let Some(c) = self.peek(0).filter(|&c| c != '}' && c != ':') {
                    name.push(c);
                    self.at += 1;
                }
                let other = if self.starts(":-") {
                    self.at += 2;
                    Some(self.word(|c| c == '}')?)
                } else {
                    None
                };
                match self.peek(0) {
                    None => return Err(Error::Incomplete),
                    Some('}') if is_name(&name) || is_special(&name) => {
                        self.at += 1;
                        word.0.push(variable(name, other));
                    }
                    _ => return Err(Error::Syntax(format!("${{{name}}} is not supported"))),
                }
            }
            Some(c) if is_special(&c.to_string()) => {
                self.at += 1;
                word.0.push(variable(c.to_string(), None));
            }
            Some(c) if c.is_ascii_alphabetic() || c == '_' => {
                let mut name = String::new();
                while let Some(c) = self.peek(0).filter(|c| c.is_ascii_alphanumeric() || *c == '_') {
                    name.push(c);
                    self.at += 1;
                }
                word.0.push(variable(name, None));
            }
            _ => push(word, '$', quoted),
        }
        Ok(())
    }

    /// Past the `)` that closes the `(` before the position.
    fn skip_to_parenthesis(&mut self) -> Result<(), Error> {
        let mut depth = 1;
        while let Some(c) = self.peek(0) {
            self.at += 1;
            match c {
                '(' => depth += 1,
                ')' if depth == 1 => return Ok(()),
                ')' => depth -= 1,
                '\\' => self.at += 1,
                '\'' => self.at += self.text[self.at.min(self.text.len())..].iter().position(|&c| c == '\'').ok_or(Error::Incomplete)? + 1,
                '"' => drop(self.quoted(Some('"'))?),
                _ => {}
            }
        }
        Err(Error::Incomplete)
    }

    fn backquoted(&mut self, word: &mut Word, quoted: bool) -> Result<(), Error> {
        let length = self.text[self.at..].iter().position(|&c| c == '`').ok_or(Error::Incomplete)?;
        let text: String = self.text[self.at..self.at + length].iter().collect();
        self.at += length + 1;
        word.0.push(Part::Command { list: parse(&text, &Aliases::new())?, quoted });
        Ok(())
    }
}

/// `$?`, `$#`, `$@`, `$*`, `$$` and the arguments of a script.
fn is_special(name: &str) -> bool {
    matches!(name, "?" | "#" | "@" | "*" | "$") || (name.len() == 1 && name.as_bytes()[0].is_ascii_digit())
}

fn push(word: &mut Word, c: char, quoted: bool) {
    match word.0.last_mut() {
        Some(Part::Text { text, quoted: same }) if *same == quoted => text.push(c),
        _ => word.0.push(Part::Text { text: c.into(), quoted }),
    }
}

// ---------------------------------------------------------------- tokens to commands

struct Parser<'a> {
    tokens: Vec<(Token, usize)>,
    at: usize,
    aliases: &'a Aliases,
    /// Aliases already replaced in the command being read: `alias ls='ls -l'` ends.
    expanded: Vec<String>,
    text: Vec<char>,
}

const CLOSING: [&str; 7] = ["then", "elif", "else", "fi", "do", "done", "}"];

impl Parser<'_> {
    fn peek(&self) -> &Token {
        &self.tokens[self.at].0
    }

    fn next(&mut self) -> Token {
        let token = self.peek().clone();
        if token != Token::End {
            self.at += 1;
        }
        token
    }

    fn eat(&mut self, operator: &str) -> bool {
        let found = matches!(self.peek(), Token::Operator(found) if *found == operator);
        self.at += found as usize;
        found
    }

    fn keyword(&mut self, keyword: &str) -> bool {
        let found = matches!(self.peek(), Token::Word(word) if word.plain() == Some(keyword));
        self.at += found as usize;
        found
    }

    fn expect(&mut self, keyword: &str) -> Result<(), Error> {
        if self.keyword(keyword) { Ok(()) } else { Err(unexpected(self.peek())) }
    }

    fn skip_newlines(&mut self) {
        while *self.peek() == Token::Newline {
            self.at += 1;
        }
    }

    /// Commands up to a word or `)` that closes something, or the end.
    fn list(&mut self) -> Result<List, Error> {
        let mut items = Vec::new();
        loop {
            self.skip_newlines();
            match self.peek() {
                Token::End | Token::Operator(")") => break,
                Token::Word(word) if word.plain().is_some_and(|word| CLOSING.contains(&word)) => break,
                _ => {}
            }
            let start = self.tokens[self.at].1;
            let first = self.pipeline()?;
            let mut rest = Vec::new();
            loop {
                let and = if self.eat("&&") { true } else if self.eat("||") { false } else { break };
                self.skip_newlines();
                rest.push((and, self.pipeline()?));
            }
            let end = self.tokens[self.at].1.max(start).min(self.text.len());
            let source = self.text[start.min(end)..end].iter().collect::<String>().trim().to_string();
            let background = self.eat("&");
            let more = background || self.eat(";") || *self.peek() == Token::Newline;
            items.push(Item { first, rest, background, source });
            if !more {
                break;
            }
        }
        Ok(List(items))
    }

    /// A list that must not be empty, then `keyword`.
    fn block(&mut self, keyword: &str) -> Result<List, Error> {
        let list = self.list()?;
        if list.0.is_empty() {
            return Err(unexpected(self.peek()));
        }
        self.expect(keyword)?;
        Ok(list)
    }

    fn pipeline(&mut self) -> Result<Pipeline, Error> {
        let mut pipeline = Pipeline { negate: false, timed: false, stages: Vec::new() };
        loop {
            if self.keyword("!") {
                pipeline.negate = !pipeline.negate;
            } else if self.keyword("time") {
                pipeline.timed = true;
            } else {
                break;
            }
        }
        loop {
            pipeline.stages.push(self.command()?);
            if !self.eat("|") {
                return Ok(pipeline);
            }
            self.skip_newlines();
        }
    }

    fn command(&mut self) -> Result<Command, Error> {
        self.expanded.clear();
        self.replace_alias()?;
        let body = if self.keyword("if") {
            let mut arms = Vec::new();
            let otherwise = loop {
                let test = self.block("then")?;
                let body = self.list()?;
                arms.push((test, body));
                if self.keyword("elif") {
                    continue;
                }
                break if self.keyword("else") { Some(self.block("fi")?) } else { self.expect("fi")?; None };
            };
            Body::If { arms, otherwise }
        } else if self.keyword("while") {
            Body::Loop { until: false, test: self.block("do")?, body: self.block("done")? }
        } else if self.keyword("until") {
            Body::Loop { until: true, test: self.block("do")?, body: self.block("done")? }
        } else if self.keyword("for") {
            self.for_loop()?
        } else if self.keyword("{") {
            Body::Group(self.block("}")?)
        } else if self.eat("(") {
            let list = self.list()?;
            if !self.eat(")") {
                return Err(unexpected(self.peek()));
            }
            Body::Subshell(list)
        } else {
            return self.simple();
        };
        let mut redirects = Vec::new();
        while let Token::Redirect(fd, to) = self.peek().clone() {
            self.at += 1;
            redirects.push(Redirect { fd, to });
        }
        Ok(Command { body, redirects })
    }

    fn for_loop(&mut self) -> Result<Body, Error> {
        let name = match self.next() {
            Token::Word(word) if word.plain().is_some_and(is_name) => word.plain().unwrap().to_string(),
            Token::End => return Err(Error::Incomplete),
            _ => return Err(Error::Syntax("for needs a name".into())),
        };
        self.expect("in")?;
        let mut words = Vec::new();
        while let Token::Word(word) = self.peek().clone() {
            self.at += 1;
            words.push(word);
        }
        if !self.eat(";") && *self.peek() != Token::Newline {
            return Err(unexpected(self.peek()));
        }
        self.skip_newlines();
        self.expect("do")?;
        Ok(Body::For { name, words, body: self.block("done")? })
    }

    fn simple(&mut self) -> Result<Command, Error> {
        let (mut assignments, mut words, mut redirects) = (Vec::new(), Vec::new(), Vec::new());
        loop {
            match self.peek().clone() {
                Token::Redirect(fd, to) => redirects.push(Redirect { fd, to }),
                Token::Word(word) => match assignment(&word).filter(|_| words.is_empty()) {
                    Some(assignment) => assignments.push(assignment),
                    None => words.push(word),
                },
                _ => break,
            }
            self.at += 1;
            if words.is_empty() {
                self.replace_alias()?;
            }
        }
        if assignments.is_empty() && words.is_empty() && redirects.is_empty() {
            return Err(unexpected(self.peek()));
        }
        Ok(Command { body: Body::Simple { assignments, words }, redirects })
    }

    /// The next word begins a command: its alias takes its place, as text.
    fn replace_alias(&mut self) -> Result<(), Error> {
        while let (Token::Word(word), start) = &self.tokens[self.at] {
            let Some(name) = word.plain().filter(|name| !self.expanded.iter().any(|done| done == name)) else { break };
            let Some(alias) = self.aliases.get(name) else { break };
            self.expanded.push(name.to_string());
            let start = *start;
            let mut tokens = Lexer { text: alias.chars().collect(), at: 0, documents: Vec::new() }.tokens()?;
            tokens.pop();
            tokens.iter_mut().for_each(|token| token.1 = start);
            self.tokens.splice(self.at..=self.at, tokens);
        }
        Ok(())
    }
}

/// `NAME=value`: the name must be plain text.
fn assignment(word: &Word) -> Option<(String, Word)> {
    let Some(Part::Text { text, quoted: false }) = word.0.first() else { return None };
    let (name, value) = text.split_once('=')?;
    if !is_name(name) {
        return None;
    }
    let mut parts = word.0.clone();
    parts[0] = Part::Text { text: value.into(), quoted: false };
    if value.is_empty() {
        parts.remove(0);
    }
    Some((name.into(), Word(parts)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(text: &str) -> List {
        parse(text, &Aliases::new()).unwrap_or_else(|error| panic!("{text}: {error:?}"))
    }

    fn error(text: &str) -> Error {
        parse(text, &Aliases::new()).unwrap_err()
    }

    fn words(command: &Command) -> Vec<&str> {
        let Body::Simple { words, .. } = &command.body else { panic!("{command:?}") };
        words.iter().map(|word| word.plain().unwrap()).collect()
    }

    #[test]
    fn chains_pipelines_and_background() {
        let List(items) = list("a 1 | b && ! c || d; e & f # not | this");
        assert_eq!(items.len(), 3);
        assert_eq!(items[0].source, "a 1 | b && ! c || d");
        assert_eq!(items[0].first.stages.iter().map(words).collect::<Vec<_>>(), [vec!["a", "1"], vec!["b"]]);
        assert!(items[0].rest[0].0 && items[0].rest[0].1.negate && !items[0].rest[1].0);
        assert_eq!((items[1].background, items[1].source.as_str()), (true, "e"));
        assert!(!items[2].background);
        assert_eq!(words(&items[2].first.stages[0]), ["f"]);
    }

    #[test]
    fn quoting_decides_what_is_special() {
        let List(items) = list(r#"echo 'a $b'"c $d"\$e ''"" x\ y a#b"#);
        let Body::Simple { words, .. } = &items[0].first.stages[0].body else { panic!() };
        let text = |text: &str, quoted| Part::Text { text: text.into(), quoted };
        assert_eq!(words[1].0, [
            text("a $b", true),
            text("c ", true),
            Part::Variable { name: "d".into(), other: None, quoted: true },
            text("$", true),
            text("e", false),
        ]);
        assert_eq!(words[2].0, [text("", true), text("", true)]);
        assert_eq!(words[3].0, [text("x", false), text(" ", true), text("y", false)]);
        assert_eq!(words[4].plain(), Some("a#b"));
    }

    #[test]
    fn redirects_take_their_descriptor_only_when_joined() {
        let List(items) = list("a 2>&1 >>f 2 < g &>h");
        let command = &items[0].first.stages[0];
        assert_eq!(words(command), ["a", "2"]);
        let word = |text: &str| Word(vec![Part::Text { text: text.into(), quoted: false }]);
        let seen: Vec<_> = command.redirects.iter().map(|r| (r.fd, r.to.clone())).collect();
        assert_eq!(seen, [
            (2, Target::Same(1)),
            (1, Target::Append(word("f"))),
            (0, Target::Read(word("g"))),
            (1, Target::Write(word("h"))),
            (2, Target::Same(1)),
        ]);
    }

    #[test]
    fn here_documents() {
        let List(items) = list("cat <<A <<-'B' | wc\nx $y\nA\n\tz $y\n\tB\nnext");
        let texts: Vec<_> = items[0].first.stages[0].redirects.iter().map(|r| r.to.clone()).collect();
        let Target::Text(first) = &texts[0] else { panic!() };
        assert_eq!(first.0.len(), 3);
        assert_eq!(texts[1], Target::Text(Word(vec![Part::Text { text: "z $y\n".into(), quoted: true }])));
        assert_eq!(items[0].first.stages.len(), 2);
        assert_eq!(words(&items[1].first.stages[0]), ["next"]);
        assert_eq!(error("cat <<A\nx"), Error::Incomplete);
    }

    #[test]
    fn compound_commands_nest() {
        let List(items) = list("for f in a b; do\n if x; then y; elif z; then w; else { v; }; fi\ndone > out; (a; b) | c");
        assert!(matches!(&items[0].first.stages[0], Command { body: Body::For { words, .. }, redirects } if words.len() == 2 && redirects.len() == 1));
        assert!(matches!(&items[1].first.stages[0].body, Body::Subshell(List(inner)) if inner.len() == 2));
        assert!(matches!(&list("while a; do b; done").0[0].first.stages[0].body, Body::Loop { until: false, .. }));
        assert_eq!(words(&list("echo if then fi").0[0].first.stages[0]), ["echo", "if", "then", "fi"]);
    }

    #[test]
    fn substitution_ends_at_its_own_parenthesis() {
        let List(items) = list(r#"echo $(a "$(b ')')" ")"; (c)) d"#);
        let Body::Simple { words, .. } = &items[0].first.stages[0].body else { panic!() };
        assert_eq!(words.len(), 3);
    }

    #[test]
    fn what_more_lines_can_complete() {
        for text in ["a |", "a &&", "'x", "\"x $(b", "a \\", "if a; then", "for f in 1 2; do b", "{ a;", "(a", "echo ${x", "for"] {
            assert_eq!(error(text), Error::Incomplete, "{text}");
        }
        for text in ["a | | b", "; a", "a && ;", "fi", "a )", "if ; then b; fi", "for 1 in a; do b; done", "a > ;", "${x!}", "while a; do done"] {
            assert!(matches!(error(text), Error::Syntax(_)), "{text}");
        }
    }

    #[test]
    fn aliases_replace_the_first_word_once() {
        let aliases = Aliases::from([("ls".into(), "ls -F".into()), ("l".into(), "ls -l | cat".into()), ("q".into(), "\\ls".into())]);
        let run = |text: &str| parse(text, &aliases).unwrap().0[0].first.stages.iter().map(|s| words(s).join(" ")).collect::<Vec<_>>();
        assert_eq!(run("ls ls"), ["ls -F ls"]);
        assert_eq!(run("a=1 l /x"), ["ls -F -l", "cat /x"]);
        let quoted = parse("\\ls", &aliases).unwrap();
        assert!(matches!(&quoted.0[0].first.stages[0].body, Body::Simple { words, .. } if words.len() == 1));
    }
}
