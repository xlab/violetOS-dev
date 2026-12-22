//! The shell's language, as a tree. lex.rs makes the tokens.

mod braces;
pub mod escape;
mod lex;

use crate::stack;
pub use lex::unquoted;
use lex::{Lexer, Place, Token, Tokens, ends_word};
use std::collections::BTreeMap;
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Word(pub Vec<Part>);

#[derive(Debug, Clone, PartialEq)]
pub enum Part {
    Text { text: String, quoted: bool },
    Variable { parameter: Box<Parameter>, quoted: bool },
    Command { list: List, quoted: bool },
    /// `$((...))`
    Sum { expression: Word, quoted: bool },
    /// `<(...)`: the name of a file with what these print.
    File(List),
}

/// `$name`, or `${name[index]change}`.
#[derive(Debug, Clone, PartialEq)]
pub struct Parameter {
    pub name: String,
    pub index: Option<Index>,
    /// `${!name...}`: the change is of the variable that this one names.
    pub through: bool,
    pub change: Option<Change>,
    /// In what is assigned: one word, whatever it stands for.
    pub whole: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Index {
    /// `[@]`: all, in quotes each a word of its own. `$@` is this too.
    Each,
    /// `[*]`: all, in quotes one word.
    Joined,
    At(Word),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Change {
    /// `${#name}`
    Length,
    /// `${!name[@]}`: the indexes.
    Keys,
    /// `${!name@}`: the names of variables that begin so.
    Names,
    /// `${name:-word}`; `or_empty` is the colon.
    Default { operator: char, or_empty: bool, word: Word },
    Trim { from_end: bool, most: bool, pattern: Word },
    /// `edge`: `#` or `%`, only at the start or the end.
    Replace { every: bool, edge: Option<char>, pattern: Word, with: Word },
    Slice { from: Word, length: Option<Word> },
    /// Without a pattern: every character.
    Case { upper: bool, every: bool, pattern: Word },
    /// `${name@Q}`: `Q`, `E`, `U`, `u`, `L`.
    As(char),
    /// What it says means nothing. An error only once it is asked for: `if` may lead around it.
    Unknown(String),
}

impl Parameter {
    pub fn named(name: String) -> Parameter {
        let index = match name.as_str() {
            "@" => Some(Index::Each),
            "*" => Some(Index::Joined),
            _ => None,
        };
        Parameter { name, index, through: false, change: None, whole: false }
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct List(pub Vec<Item>);

#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    pub first: Pipeline,
    /// (true for `&&`, what follows it)
    pub rest: Vec<(bool, Pipeline)>,
    pub background: bool,
    /// Nothing follows it on its line.
    pub ends_line: bool,
    pub line: usize,
    pub source: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Pipeline {
    pub negate: bool,
    /// `time`; true after `time -p`.
    pub timed: Option<bool>,
    pub stages: Vec<Command>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Command {
    pub body: Body,
    pub redirects: Vec<Redirect>,
    /// For `$BASH_COMMAND`, so not of what holds more commands that count.
    pub source: Arc<str>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Body {
    Simple(Simple),
    If { arms: Vec<(List, List)>, otherwise: Option<List> },
    Loop { until: bool, test: List, body: List },
    /// With the text up to the first `;`, which `set -x` shows.
    For { name: String, words: Vec<Word>, body: List, head: String },
    /// `for ((start; test; step))`
    Count { start: Word, test: Word, step: Word, body: List },
    Case { word: Word, arms: Vec<Arm>, head: String },
    Group(List),
    Subshell(List),
    Condition(Condition),
    Sum(Word),
    Function { name: String, function: Arc<Function> },
}

#[derive(Debug, Clone, PartialEq)]
pub struct Function {
    pub body: Command,
    /// As it was written.
    pub text: String,
    /// Where in that text the body begins.
    pub start: usize,
}

impl Function {
    /// How programs are given it, in a variable: without its name, and with `{ }` in any case.
    pub fn exported(&self) -> String {
        let body = self.text[self.start..].trim_start();
        if body.starts_with('{') { format!("() {body}") } else { format!("() {{ {body}\n}}") }
    }

    /// And back. A variable that holds anything else is none, so that nothing in it runs.
    pub fn imported(name: &str, text: &str) -> Option<Arc<Function>> {
        let list = parse(&format!("{name} {text}"), &Aliases::new()).ok().filter(|_| text.starts_with("() {"))?;
        let [Item { first: Pipeline { stages, .. }, rest, .. }] = list.0.as_slice() else { return None };
        match stages.as_slice() {
            [Command { body: Body::Function { name: found, function }, .. }] if found == name && rest.is_empty() => Some(function.clone()),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Simple {
    pub assignments: Vec<Assignment>,
    pub words: Vec<Word>,
    /// Of `local a=(x y)` and its like: the name is in `words` too.
    pub arrays: Vec<(String, Vec<Element>)>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Assignment {
    pub name: String,
    pub index: Option<Word>,
    /// `+=`
    pub append: bool,
    pub value: Value,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Text(Word),
    Array(Vec<Element>),
}

/// Of `NAME=(...)`: a word, or `[index]=word`.
#[derive(Debug, Clone, PartialEq)]
pub struct Element {
    pub index: Option<Word>,
    pub word: Word,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Arm {
    pub patterns: Vec<Word>,
    pub body: List,
    pub next: Next,
}

/// What comes after the commands of a `case` arm.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Next {
    /// `;;`
    Leave,
    /// `;&`: the next arm's commands.
    Run,
    /// `;;&`: the next arm that matches.
    Match,
}

/// `[[ ]]`
#[derive(Debug, Clone, PartialEq)]
pub enum Condition {
    Not(Box<Condition>),
    Both(Box<Condition>, Box<Condition>),
    Either(Box<Condition>, Box<Condition>),
    /// `-f NAME`
    Word(String, Word),
    /// `A == B`
    Words(Word, String, Word),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Redirect {
    pub fd: u8,
    /// `{name}>file`: the variable gets a free descriptor, which stays open after the command, or has the one to close.
    pub name: Option<String>,
    pub to: Target,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Target {
    Read(Word),
    Write(Word),
    /// `>|`: also after `set -C`.
    Over(Word),
    Append(Word),
    /// `2>&1`
    Same(u8),
    /// `>&$name`: what the word stands for says which of these it is. `both`: it is about 1, so a name is a file for 1
    /// and 2.
    Named { word: Word, both: bool },
    /// `2>&-`
    Close,
    /// `<<END` and `<<<`: the text itself.
    Text(Word),
    /// `< <(...)`: what these print.
    Output(List),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Error {
    /// More lines may complete it.
    Incomplete,
    Syntax(String),
}

pub type Aliases = BTreeMap<String, String>;

/// Commands within commands, words within words: what is deeper could not be copied or thrown away either, which takes
/// some of the stack for each.
const DEEPEST: usize = 200;

pub const TOO_DEEP: &str = "too many commands within commands";

/// One more than `nested`, if there may be.
fn deeper(nested: usize) -> Result<usize, Error> {
    if nested < DEEPEST && stack::has_room() { Ok(nested + 1) } else { Err(Error::Syntax(TOO_DEEP.into())) }
}

pub fn parse(text: &str, aliases: &Aliases) -> Result<List, Error> {
    parse_nested(1, text, false, aliases).map(|(list, _)| list)
}

/// What a line must have in it to complete the text before it, as far as that is known.
pub enum Missing {
    Anything,
    Word(&'static str),
    /// The end mark of a here-document, before which there may be tabs or not.
    Line(String, bool),
}

impl Missing {
    pub fn is_in(&self, line: &str) -> bool {
        match self {
            Missing::Anything => true,
            Missing::Word(")") => line.contains(')'),
            Missing::Word(word) => line.split(ends_word).any(|found| found == *word),
            Missing::Line(mark, strip) => mark == if *strip { line.trim_start_matches('\t') } else { line },
        }
    }
}

/// The lines of a script from `line` on, which may not be complete. `last`: there are no more.
pub fn parse_begun(line: usize, text: &str, last: bool, aliases: &Aliases) -> Result<List, (Error, Missing)> {
    let text: Vec<char> = text.chars().collect();
    let mut lexer = Lexer::new(&text);
    (lexer.line, lexer.whole) = (line, last);
    let tokens = lexer.tokens().map_err(|error| (error, lexer.missing.take().unwrap_or(Missing::Anything)))?;
    let mut parser = Parser::new(tokens, (line, &text), aliases, lexer.nested);
    parser.all().map_err(|error| (error, parser.closing.map_or(Missing::Anything, Missing::Word)))
}

/// With how deep it is nested. `whole`: nothing will be added to the text.
fn parse_nested(line: usize, text: &str, whole: bool, aliases: &Aliases) -> Result<(List, usize), Error> {
    let text: Vec<char> = text.chars().collect();
    let mut lexer = Lexer::new(&text);
    (lexer.line, lexer.whole) = (line, whole);
    parse_tokens(lexer.tokens()?, (line, &text), aliases, lexer.nested)
}

/// `line`, `text`: what the tokens' places count in. `nested`: how deep their words are.
fn parse_tokens(tokens: Tokens, (line, text): (usize, &[char]), aliases: &Aliases, nested: usize) -> Result<(List, usize), Error> {
    let mut parser = Parser::new(tokens, (line, text), aliases, nested);
    Ok((parser.all()?, parser.deepest))
}

/// A script, which is read as it runs: a line may change what the next one means, or end it before text that is no
/// script at all.
pub struct Script<'a> {
    lexer: Lexer<'a>,
    place: Place,
    /// Read, and not parsed yet.
    tokens: Tokens,
    line: (usize, usize),
}

impl<'a> Script<'a> {
    pub fn new(text: &'a [char]) -> Script<'a> {
        let mut lexer = Lexer::new(text);
        lexer.whole = true;
        // As if a line had just ended: the first one is not read yet either.
        Script { lexer, place: Place::start(None), tokens: vec![(Token::Newline, 0)], line: (0, 1) }
    }

    /// The end mark that a here-document in the last commands was without, up to the end of the script.
    pub fn unended(&mut self) -> Option<String> {
        self.lexer.unended.take()
    }

    /// Whether nothing but blanks follows.
    pub fn is_over(&self) -> bool {
        self.lexer.is_over() && matches!(self.tokens[..], [] | [(Token::Newline | Token::End, _)])
    }

    /// The commands of the next line that has any, with the lines that they go on for. None at the end.
    pub fn next(&mut self, aliases: &Aliases) -> Result<Option<List>, Error> {
        let (tokens, text) = (std::mem::take(&mut self.tokens), self.lexer.text);
        let lines = Some((&mut self.lexer, &mut self.place));
        let mut parser = Parser { lines, line: self.line, ..Parser::new(tokens, (0, text), aliases, 0) };
        parser.skip_newlines();
        let mut items = Vec::new();
        while parser.item(&mut items)? && *parser.peek() != Token::Newline {}
        if !matches!(parser.peek(), Token::Newline | Token::End) {
            return Err(unexpected(parser.peek()));
        }
        (self.tokens, self.line) = (parser.tokens.split_off(parser.at), parser.line);
        Ok(Some(List(items)).filter(|list| !list.0.is_empty()))
    }
}

fn unexpected(token: &Token) -> Error {
    Error::Syntax(match token {
        Token::End => return Error::Incomplete,
        Token::Wrong(error) => return error.clone(),
        Token::Newline => "unexpected end of line".into(),
        Token::Operator(text) => format!("unexpected {text}"),
        Token::Redirect(_) | Token::Document { .. } => "unexpected redirect".into(),
        Token::Word(word) => format!("unexpected {}", word.plain().unwrap_or("word")),
        Token::Array { name, .. } => format!("unexpected {name}=( )"),
        Token::Condition(_) => "unexpected [[".into(),
        Token::Sum(_) => "unexpected ((".into(),
    })
}

impl Word {
    pub fn plain(&self) -> Option<&str> {
        match self.0.as_slice() {
            [Part::Text { text, quoted: false }] => Some(text),
            _ => None,
        }
    }

    /// Split at the first `mark` that is not quoted, which is in neither half.
    fn split(&self, mark: char) -> Option<(Word, Word)> {
        let (at, before, after) = self.0.iter().enumerate().find_map(|(at, part)| match part {
            Part::Text { text, quoted: false } => text.split_once(mark).map(|(before, after)| (at, before, after)),
            _ => None,
        })?;
        let text = |text: &str| (!text.is_empty()).then(|| Part::Text { text: text.into(), quoted: false });
        let before = self.0[..at].iter().cloned().chain(text(before)).collect();
        Some((Word(before), Word(text(after).into_iter().chain(self.0[at + 1..].iter().cloned()).collect())))
    }
}

pub fn is_name(text: &str) -> bool {
    let mut chars = text.chars();
    chars.next().is_some_and(|c| c.is_ascii_alphabetic() || c == '_') && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

pub fn push(word: &mut Word, c: char, quoted: bool) {
    match word.0.last_mut() {
        Some(Part::Text { text, quoted: same }) if *same == quoted => text.push(c),
        _ => word.0.push(Part::Text { text: c.into(), quoted }),
    }
}

/// `~` and `~/...` become `$HOME`.
pub fn start_at_home(word: &mut Word) {
    let alone = word.0.len() == 1;
    if let Some(Part::Text { text, quoted: false }) = word.0.first_mut()
        && let Some(rest) = text.strip_prefix('~')
        && (rest.starts_with('/') || (rest.is_empty() && alone))
    {
        *text = rest.into();
        word.0.insert(0, home());
    }
}

fn home() -> Part {
    Part::Variable { parameter: Box::new(Parameter::named("HOME".into())), quoted: true }
}

/// In what is assigned also after each `:`, as in `PATH=$PATH:~/bin`. Whether there were any.
fn homes(value: &mut Word) -> bool {
    let (parts, mut found) = (std::mem::take(&mut value.0), false);
    let last = parts.len().saturating_sub(1);
    for (at, mut part) in parts.into_iter().enumerate() {
        match &mut part {
            Part::Text { text, quoted: false } => {
                for (i, piece) in text.split_inclusive(':').enumerate() {
                    let rest = piece.strip_prefix('~').filter(|_| i > 0 || at == 0);
                    let rest = rest.filter(|rest| rest.starts_with(['/', ':']) || (rest.is_empty() && at == last));
                    if rest.is_some() {
                        value.0.push(home());
                        found = true;
                    }
                    rest.unwrap_or(piece).chars().for_each(|c| push(value, c, false));
                }
                continue;
            }
            Part::Variable { parameter, quoted: false } => {
                if let Some(Change::Default { word, .. }) = &mut parameter.change {
                    found |= homes(word);
                }
            }
            _ => {}
        }
        value.0.push(part);
    }
    found
}

struct Parser<'a, 'b> {
    tokens: Tokens,
    at: usize,
    /// Where the tokens after these come from. None when these are all.
    lines: Option<(&'a mut Lexer<'b>, &'a mut Place)>,
    aliases: &'a Aliases,
    /// Aliases already replaced in the command being read: `alias ls='ls -l'` ends.
    expanded: Vec<String>,
    text: &'a [char],
    /// Where the lines were last counted: (place in the text, line)
    line: (usize, usize),
    /// Commands around the one being read.
    depth: usize,
    /// How deep the words are nested, and with these the commands.
    nested: usize,
    deepest: usize,
    /// What ends the outermost command, if that began with a word that needs another.
    closing: Option<&'static str>,
}

/// Commands that go on up to a word.
const CLOSED_BY: [(&str, &str); 6] = [("if", "fi"), ("while", "done"), ("until", "done"), ("for", "done"), ("case", "esac"), ("{", "}")];

/// Words that end a list where a command could begin.
const CLOSING: [&str; 8] = ["then", "elif", "else", "fi", "do", "done", "esac", "}"];
/// Commands whose arguments are assignments, which are not split.
const DECLARING: [&str; 5] = ["local", "declare", "typeset", "readonly", "export"];

impl<'a> Parser<'a, '_> {
    fn new(tokens: Tokens, (line, text): (usize, &'a [char]), aliases: &'a Aliases, nested: usize) -> Self {
        Parser { tokens, at: 0, lines: None, aliases, expanded: Vec::new(), text, line: (0, line), depth: 0, nested, deepest: 0, closing: None }
    }

    /// All there is.
    fn all(&mut self) -> Result<List, Error> {
        let list = self.list()?;
        if *self.peek() == Token::End { Ok(list) } else { Err(unexpected(self.peek())) }
    }

    fn peek(&self) -> &Token {
        &self.tokens[self.at].0
    }

    /// Past a line's end only `skip_newlines` goes.
    fn next(&mut self) -> Token {
        let token = self.peek().clone();
        if !matches!(token, Token::Newline | Token::End | Token::Wrong(_)) {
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
            if self.at == self.tokens.len()
                && let Some((lexer, place)) = &mut self.lines
            {
                if let Err(error) = lexer.line(&mut self.tokens, place) {
                    self.tokens.push((Token::Wrong(error), self.text.len()));
                }
                self.nested = self.nested.max(std::mem::take(&mut lexer.nested));
            }
        }
    }

    fn line(&mut self, place: usize) -> usize {
        let (from, line) = self.line;
        let place = place.clamp(from, self.text.len());
        self.line = (place, line + self.text[from..place].iter().filter(|&&c| c == '\n').count());
        self.line.1
    }

    /// Commands up to something that closes them, or the end.
    fn list(&mut self) -> Result<List, Error> {
        let mut items = Vec::new();
        self.skip_newlines();
        while self.item(&mut items)? {
            self.skip_newlines();
        }
        Ok(List(items))
    }

    /// The next one, if there is one. Whether more may follow it.
    fn item(&mut self, items: &mut Vec<Item>) -> Result<bool, Error> {
        match self.peek() {
            Token::End | Token::Operator(")" | ";;" | ";&" | ";;&") => return Ok(false),
            Token::Word(word) if word.plain().is_some_and(|word| CLOSING.contains(&word)) => return Ok(false),
            _ => {}
        }
        let start = self.tokens[self.at].1;
        let line = self.line(start);
        let first = self.pipeline()?;
        let mut rest = Vec::new();
        loop {
            let and = if self.eat("&&") { true } else if self.eat("||") { false } else { break };
            self.skip_newlines();
            rest.push((and, self.pipeline()?));
        }
        let source = self.written(start);
        let background = self.eat("&");
        let more = background || self.eat(";") || *self.peek() == Token::Newline;
        items.push(Item { first, rest, background, ends_line: *self.peek() == Token::Newline, line, source });
        Ok(more)
    }

    /// The text from a place up to the next token.
    fn written(&self, start: usize) -> String {
        let end = self.tokens[self.at].1.clamp(start, self.text.len());
        self.text[start..end].iter().collect::<String>().trim().to_string()
    }

    /// A list that must not be empty.
    fn commands(&mut self) -> Result<List, Error> {
        let list = self.list()?;
        if list.0.is_empty() { Err(unexpected(self.peek())) } else { Ok(list) }
    }

    /// The same, then `keyword`.
    fn block(&mut self, keyword: &str) -> Result<List, Error> {
        let list = self.commands()?;
        self.expect(keyword)?;
        Ok(list)
    }

    fn pipeline(&mut self) -> Result<Pipeline, Error> {
        let mut pipeline = Pipeline { negate: false, timed: None, stages: Vec::new() };
        loop {
            if self.keyword("!") {
                pipeline.negate = !pipeline.negate;
            } else if self.keyword("time") {
                pipeline.timed = Some(self.keyword("-p"));
                self.keyword("--");
            } else {
                break;
            }
        }
        // `time` alone is a command too.
        if pipeline.timed.is_some() && matches!(self.peek(), Token::Newline | Token::End | Token::Operator(";" | ")")) {
            pipeline.stages.push(Command { body: Body::Simple(Simple::default()), redirects: Vec::new(), source: "".into() });
            return Ok(pipeline);
        }
        loop {
            let mut stage = self.command()?;
            let with_errors = self.eat("|&");
            if with_errors {
                stage.redirects.push(Redirect { fd: 2, name: None, to: Target::Same(1) });
            }
            pipeline.stages.push(stage);
            if !with_errors && !self.eat("|") {
                return Ok(pipeline);
            }
            self.skip_newlines();
        }
    }

    fn command(&mut self) -> Result<Command, Error> {
        self.depth += 1;
        self.holds(0)?;
        let start = self.tokens[self.at].1;
        let (body, redirects) = self.any_command()?;
        self.depth -= 1;
        let counts = matches!(body, Body::Simple(_) | Body::Condition(_) | Body::Sum(_) | Body::Subshell(_));
        Ok(Command { body, redirects, source: if counts { self.written(start).into() } else { "".into() } })
    }

    fn any_command(&mut self) -> Result<(Body, Vec<Redirect>), Error> {
        if let Some(function) = self.function()? {
            return Ok((function, Vec::new()));
        }
        self.expanded.clear();
        self.replace_aliases()?;
        let outermost = self.closing.is_none();
        if outermost {
            self.closing = match self.peek() {
                Token::Word(word) => CLOSED_BY.into_iter().find(|(first, _)| word.plain() == Some(first)).map(|(_, last)| last),
                Token::Operator("(") => Some(")"),
                _ => None,
            };
        }
        let body = if self.keyword("if") {
            let mut arms = Vec::new();
            let otherwise = loop {
                let test = self.block("then")?;
                arms.push((test, self.commands()?));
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
        } else if self.keyword("case") {
            self.case()?
        } else if self.keyword("{") {
            Body::Group(self.block("}")?)
        } else if self.eat("(") {
            let list = self.commands()?;
            if !self.eat(")") {
                return Err(unexpected(self.peek()));
            }
            Body::Subshell(list)
        } else if let Token::Condition(condition) = self.peek().clone() {
            self.at += 1;
            Body::Condition(condition)
        } else if let Token::Sum(text) = self.peek().clone() {
            self.at += 1;
            Body::Sum(self.unquoted(&text)?)
        } else {
            return self.simple();
        };
        if outermost {
            self.closing = None;
        }
        let mut redirects = Vec::new();
        while let Token::Redirect(redirect) | Token::Document { redirect, .. } = self.peek().clone() {
            self.at += 1;
            redirects.push(redirect);
        }
        Ok((body, redirects))
    }

    /// `name() { ...; }` or `function name { ...; }`
    fn function(&mut self) -> Result<Option<Body>, Error> {
        let (first, start) = (self.at, self.tokens[self.at].1);
        let keyword = self.keyword("function");
        let Token::Word(word) = self.peek() else {
            return if keyword { Err(unexpected(self.peek())) } else { Ok(None) };
        };
        let name = word.plain().map(String::from);
        let parentheses = matches!(self.tokens[self.at + 1..], [(Token::Operator("("), _), (Token::Operator(")"), _), ..]);
        if !keyword && !parentheses {
            return Ok(None);
        }
        let name = name.ok_or_else(|| Error::Syntax("a function needs a plain name".into()))?;
        self.at += if parentheses { 3 } else { 1 };
        self.skip_newlines();
        let head = self.written(start).len();
        let body = self.command()?;
        if matches!(body.body, Body::Simple(_) | Body::Function { .. }) {
            return Err(Error::Syntax(format!("{name}() needs {{ }} around its commands")));
        }
        let end = self.tokens[self.at].1;
        let mut text = self.written(start);
        // `f() { cat <<E; }`: the here-document begins only after the function.
        for (token, _) in &self.tokens[first..self.at] {
            if let Token::Document { source, start, .. } = token
                && *start > end
            {
                text += "\n";
                text += source;
            }
        }
        Ok(Some(Body::Function { name, function: Arc::new(Function { body, text, start: head }) }))
    }

    fn unquoted(&mut self, text: &str) -> Result<Word, Error> {
        let (word, nested) = unquoted(text)?;
        self.holds(nested)?;
        Ok(word)
    }

    /// A word that is nested so deep.
    fn holds(&mut self, nested: usize) -> Result<(), Error> {
        self.nested = self.nested.max(nested);
        self.deepest = self.deepest.max(deeper(self.depth - 1 + self.nested)?);
        Ok(())
    }

    fn for_loop(&mut self) -> Result<Body, Error> {
        let start = self.tokens[self.at - 1].1;
        let name = match self.next() {
            Token::Word(word) if word.plain().is_some_and(is_name) => word.plain().unwrap().to_string(),
            Token::Sum(text) => {
                let parts = text.split(';').map(|part| self.unquoted(part)).collect::<Result<Vec<_>, _>>()?;
                let Ok([start, mut test, step]) = <[Word; 3]>::try_from(parts) else {
                    return Err(Error::Syntax("for (( )) needs three parts".into()));
                };
                if text.split(';').nth(1).unwrap().trim().is_empty() {
                    push(&mut test, '1', true);
                }
                self.eat(";");
                return Ok(Body::Count { start, test, step, body: self.for_body()? });
            }
            end @ (Token::End | Token::Wrong(_)) => return Err(unexpected(&end)),
            _ => return Err(Error::Syntax("for needs a name".into())),
        };
        self.skip_newlines();
        let (mut words, mut head) = (Vec::new(), format!("for {name} in \"$@\""));
        if self.keyword("in") {
            while let Token::Word(word) = self.peek().clone() {
                self.at += 1;
                words.extend(braces::expand(argument(word))?);
            }
            head = self.written(start);
            if !self.eat(";") && *self.peek() != Token::Newline {
                return Err(unexpected(self.peek()));
            }
        } else {
            self.eat(";");
            words.push(Word(vec![Part::Variable { parameter: Box::new(Parameter::named("@".into())), quoted: true }]));
        }
        Ok(Body::For { name, words, body: self.for_body()?, head })
    }

    fn for_body(&mut self) -> Result<List, Error> {
        self.skip_newlines();
        self.expect("do")?;
        self.block("done")
    }

    fn case(&mut self) -> Result<Body, Error> {
        let start = self.tokens[self.at - 1].1;
        let Token::Word(word) = self.peek().clone() else { return Err(unexpected(self.peek())) };
        self.at += 1;
        self.skip_newlines();
        let head = self.written(start) + " in";
        self.expect("in")?;
        let mut arms = Vec::new();
        loop {
            self.skip_newlines();
            if self.keyword("esac") {
                return Ok(Body::Case { word, arms, head });
            }
            self.eat("(");
            let mut patterns = Vec::new();
            loop {
                let Token::Word(pattern) = self.peek().clone() else { return Err(unexpected(self.peek())) };
                self.at += 1;
                patterns.push(pattern);
                if !self.eat("|") {
                    break;
                }
            }
            if !self.eat(")") {
                return Err(unexpected(self.peek()));
            }
            let body = self.list()?;
            let next = [(";;", Next::Leave), (";&", Next::Run), (";;&", Next::Match)].into_iter().find(|(mark, _)| self.eat(mark));
            arms.push(Arm { patterns, body, next: next.map_or(Next::Leave, |(_, next)| next) });
            if next.is_none() {
                self.expect("esac")?;
                return Ok(Body::Case { word, arms, head });
            }
        }
    }

    fn simple(&mut self) -> Result<(Body, Vec<Redirect>), Error> {
        let (mut simple, mut redirects) = (Simple::default(), Vec::new());
        loop {
            let first = simple.words.is_empty();
            let declares = simple.words.first().and_then(Word::plain).is_some_and(|name| DECLARING.contains(&name));
            match self.peek().clone() {
                Token::Redirect(redirect) | Token::Document { redirect, .. } => redirects.push(redirect),
                Token::Array { name, append, values } if first => {
                    simple.assignments.push(Assignment { name, index: None, append, value: Value::Array(values) });
                }
                Token::Array { name, append: false, values } if declares => {
                    simple.words.push(Word(vec![Part::Text { text: name.clone(), quoted: true }]));
                    simple.arrays.push((name, values));
                }
                Token::Word(word) => {
                    if first && let Some(assignment) = assignment(&word) {
                        simple.assignments.push(assignment);
                    } else if let Some(name @ ("select" | "coproc")) = word.plain().filter(|_| first) {
                        return Err(Error::Syntax(format!("{name} is not supported")));
                    } else if declares {
                        simple.words.push(undivided(word));
                    } else {
                        simple.words.extend(braces::expand(argument(word))?);
                    }
                }
                _ => break,
            }
            self.at += 1;
            if simple.words.is_empty() {
                self.replace_aliases()?;
            }
        }
        if simple == Simple::default() && redirects.is_empty() {
            return Err(unexpected(self.peek()));
        }
        Ok((Body::Simple(simple), redirects))
    }

    /// The next word begins a command.
    fn replace_aliases(&mut self) -> Result<(), Error> {
        let mut at = Some(self.at);
        while let Some(word) = at {
            at = self.replace_alias(word)?;
            if at.is_some() {
                self.expanded.clear();
            }
        }
        Ok(())
    }

    /// The word's alias takes its place, as text. After one that ends with a blank the next word, which is given back,
    /// may be one too: `alias sudo='sudo '`.
    fn replace_alias(&mut self, at: usize) -> Result<Option<usize>, Error> {
        let mut next = None;
        while let (Token::Word(word), start) = &self.tokens[at] {
            let Some(name) = word.plain().filter(|name| !self.expanded.iter().any(|done| done == name)) else { break };
            let Some(alias) = self.aliases.get(name) else { break };
            self.expanded.push(name.to_string());
            let start = *start;
            let alias: Vec<char> = alias.chars().collect();
            let mut lexer = Lexer::new(&alias);
            let mut tokens = lexer.tokens()?;
            self.holds(lexer.nested)?;
            tokens.pop();
            tokens.iter_mut().for_each(|token| token.1 = start);
            next = next.map(|next| next + tokens.len() - 1);
            if !tokens.is_empty() && matches!(alias.last(), Some(' ' | '\t')) {
                next = Some(at + tokens.len());
            }
            self.tokens.splice(at..=at, tokens);
        }
        Ok(next)
    }
}

/// `NAME=value`, `NAME+=value`, `NAME[index]=value`: the name must be plain text.
fn assignment(word: &Word) -> Option<Assignment> {
    let (mut target, mut value) = word.split('=')?;
    homes(&mut value);
    let mut append = false;
    if let Part::Text { text, quoted: false } = target.0.last_mut()?
        && text.ends_with('+')
    {
        text.pop();
        append = true;
    }
    let mut index = None;
    if let Some((name, mut inside)) = target.split('[') {
        let Part::Text { text, quoted: false } = inside.0.last_mut()? else { return None };
        *text = text.strip_suffix(']')?.into();
        (target, index) = (name, Some(inside));
    }
    let name = target.plain().filter(|name| is_name(name))?.to_string();
    Some(Assignment { name, index, append, value: Value::Text(value) })
}

/// `make PREFIX=~/x` assigns nothing, but its folder is meant like that.
fn argument(word: Word) -> Word {
    let Some((mut whole, mut value)) = word.split('=').filter(|_| assignment(&word).is_some()) else { return word };
    if !homes(&mut value) {
        return word;
    }
    push(&mut whole, '=', false);
    whole.0.extend(value.0);
    whole
}

/// `NAME=value` after `export` and its like: one word, whatever the value holds.
fn undivided(word: Word) -> Word {
    let Some(Assignment { name, index: None, append, value: Value::Text(mut value) }) = assignment(&word) else { return word };
    quote(&mut value);
    let text = format!("{name}{}", if append { "+=" } else { "=" });
    value.0.insert(0, Part::Text { text, quoted: true });
    value
}

fn quote(word: &mut Word) {
    for part in &mut word.0 {
        match part {
            Part::Text { quoted, .. } | Part::Command { quoted, .. } | Part::Sum { quoted, .. } => *quoted = true,
            Part::Variable { parameter, quoted } => {
                (*quoted, parameter.whole) = (true, true);
                if let Some(Change::Default { word, .. }) = &mut parameter.change {
                    quote(word);
                }
            }
            Part::File(_) => {}
        }
    }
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

    fn simple(command: &Command) -> &Simple {
        let Body::Simple(simple) = &command.body else { panic!("{command:?}") };
        simple
    }

    fn words(command: &Command) -> Vec<&str> {
        simple(command).words.iter().map(|word| word.plain().unwrap()).collect()
    }

    /// The first command of a text.
    fn first(text: &str) -> Command {
        list(text).0[0].first.stages[0].clone()
    }

    fn word(text: &str) -> Word {
        Word(vec![Part::Text { text: text.into(), quoted: false }])
    }

    fn element(text: &str) -> Element {
        Element { index: None, word: word(text) }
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
        let command = first(r#"echo 'a $b'"c $d"\$e ''"" x\ y a#b $'\'\t'"#);
        let words = &simple(&command).words;
        let text = |text: &str, quoted| Part::Text { text: text.into(), quoted };
        assert_eq!(words[1].0, [
            text("a $b", true),
            text("c ", true),
            Part::Variable { parameter: Box::new(Parameter::named("d".into())), quoted: true },
            text("$", true),
            text("e", false),
        ]);
        assert_eq!(words[2].0, [text("", true), text("", true)]);
        assert_eq!(words[3].0, [text("x", false), text(" ", true), text("y", false)]);
        assert_eq!(words[4].plain(), Some("a#b"));
        assert_eq!(words[5].0, [text("'\t", true)]);
    }

    #[test]
    fn redirects_take_their_descriptor_only_when_joined() {
        let List(items) = list("a 2>&1 >>f 2 < g &>h");
        let command = &items[0].first.stages[0];
        assert_eq!(words(command), ["a", "2"]);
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
        assert!(matches!(&items[0].first.stages[0], Command { body: Body::For { words, .. }, redirects, .. } if words.len() == 2 && redirects.len() == 1));
        assert!(matches!(&items[1].first.stages[0].body, Body::Subshell(List(inner)) if inner.len() == 2));
        assert!(matches!(first("while a; do b; done").body, Body::Loop { until: false, .. }));
        assert_eq!(words(&first("echo if then case esac [[ fi")), ["echo", "if", "then", "case", "esac", "[[", "fi"]);
    }

    #[test]
    fn substitution_ends_at_its_own_parenthesis() {
        for text in [
            r#"echo $(a "$(b ')')" ")"; (c)) d"#,
            "echo $(case a in b) c;; (d) e; esac) d",
            "echo \"$(cat <<'E'\ndon't :)\nE\n)\" d",
            "echo $( (a); b # it's )\n) d",
            "echo $((1 + (2))) d",
            "echo $((a); (b)) d",
            "echo `a \\`b\\`` d",
        ] {
            assert_eq!(simple(&first(text)).words.len(), 3, "{text}");
        }
    }

    #[test]
    fn functions_and_cases() {
        for text in ["f() { a; }", "f ()\n{ a; }", "function f { a; }", "function f() { a; }"] {
            let Body::Function { name, function } = first(&format!("{text} # text\na")).body else { panic!("{text}") };
            assert_eq!((name.as_str(), matches!(function.body.body, Body::Group(_))), ("f", true), "{text}");
            assert!(function.text.starts_with(text), "{}", function.text);
        }
        let Body::Case { arms, .. } = first("case $x in a|b) c;; (esac2) ;& *) case y in z) d; esac; esac").body else { panic!() };
        assert_eq!(arms.iter().map(|arm| (arm.patterns.len(), arm.body.0.len(), arm.next)).collect::<Vec<_>>(), [
            (2, 1, Next::Leave),
            (1, 0, Next::Run),
            (1, 1, Next::Leave),
        ]);
    }

    #[test]
    fn assignments() {
        let command = first("a=1 b+=2 c[i]=3 d=(x\n y) e=~/f echo g=1");
        let Simple { assignments, words, .. } = simple(&command);
        let seen: Vec<_> = assignments.iter().map(|a| (a.name.as_str(), a.index.is_some(), a.append)).collect();
        assert_eq!(seen, [("a", false, false), ("b", false, true), ("c", true, false), ("d", false, false), ("e", false, false)]);
        assert_eq!(assignments[3].value, Value::Array(["x", "y"].map(element).to_vec()));
        assert!(matches!(&assignments[4].value, Value::Text(Word(parts)) if parts.len() == 2));
        assert_eq!(words.len(), 2);
        // One word each, though `$b` may hold several.
        let command = first("local a=$b c=(d e) -r");
        assert!(matches!(&simple(&command).words[1].0[1], Part::Variable { quoted: true, .. }));
        assert_eq!(simple(&command).arrays, [("c".to_string(), ["d", "e"].map(element).to_vec())]);
        assert!(assignment(&word("1a=b")).is_none() && assignment(&word("a[b=c")).is_none() && assignment(&word("=")).is_none());
    }

    #[test]
    fn where_commands_are() {
        let lines: Vec<_> = list("a; b\nc <<E\nx\nE\n\nd").0.iter().map(|item| (item.line, item.ends_line)).collect();
        assert_eq!(lines, [(1, false), (1, true), (2, true), (6, false)]);
    }

    #[test]
    fn what_is_not_supported_is_named() {
        for (text, what) in [
            ("a <>b", "<>"),
            ("a > >(b)", ">( )"),
            ("a >(b)", ">( )"),
            ("ls *.+(a|b)", "a pattern with ( )"),
            ("[[ a == @(a|b) ]]", "a pattern with ( )"),
            ("select a in b; do c; done", "select"),
            ("coproc a", "coproc"),
        ] {
            assert_eq!(error(text), Error::Syntax(format!("{what} is not supported")), "{text}");
        }
    }

    #[test]
    fn what_more_lines_can_complete() {
        for text in ["a |", "a &&", "'x", "\"x $(b", "a \\", "if a; then", "for f in 1 2; do b", "{ a;", "(a", "echo ${x", "for",
            "case a in b) c;;", "f() {", "f()", "[[ a", "[[ a &&\n", "((1 +", "a=(b\n", "echo $(case a in b) c", "echo $((1", "echo $'a"] {
            assert_eq!(error(text), Error::Incomplete, "{text}");
        }
        for text in ["a | | b", "; a", "a && ;", "fi", "a )", "if ; then b; fi", "for 1 in a; do b; done", "a > ;", "while a; do done",
            "if a; then fi", "[[ a b ]]", "[[ -f a -a b ]]", "f() a", "a=(b;c)", "case a in b c) d;; esac", "a (b)", "a b=(c)"] {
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
        assert_eq!(simple(&quoted.0[0].first.stages[0]).words.len(), 1);
    }
}
