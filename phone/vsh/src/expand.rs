//! From words as written to the strings a command gets.

use crate::builtins;
use crate::bytes;
use crate::glob::{self, Pattern};
use crate::parse::escape::{always_quoted, unescape_text};
use crate::parse::{Body, Change, Command, Index, List, Parameter, Part, Pipeline, TOO_DEEP, Target, Word, is_name, unquoted};
use crate::program::NOT_FOUND;
use crate::shell::{Leave, Shell, describe, why};
use crate::stack;
use crate::streams::{Output, Reader, Streams};
use crate::shell::sum;
use crate::shell::variables::{Key, SPACES, Variable, in_brackets};
use std::borrow::Cow;
use std::io;
use std::ops::Range;
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// What `${...}` stands for.
enum Found<'a> {
    /// One value, or the elements of an array; none when it is not set.
    Values(Vec<String>),
    /// The word after `:-` and its like.
    Word(&'a Word),
}

impl Shell {
    /// Variables and commands replaced, the results split at `IFS`, patterns matched.
    pub fn words(&mut self, words: &[Word], io: &Streams) -> Result<Vec<String>, String> {
        let mut out = Vec::new();
        for word in words {
            let mut fields = Fields { all: Vec::new(), last: Last::Closed, separators: self.get("IFS").unwrap_or(SPACES).into() };
            self.fields(word, false, &mut fields, io)?;
            for field in fields.all {
                let is_pattern = !self.options.noglob && glob::is_pattern(&field);
                let names = if is_pattern { glob::expand(&field, &self.cwd, &self.options) } else { Vec::new() };
                if !names.is_empty() {
                    out.extend(names);
                } else if !is_pattern || !self.options.nullglob || self.options.failglob {
                    let word = field.into_iter().map(|(c, _)| c).collect();
                    if is_pattern && self.options.failglob {
                        return Err(format!("no match: {word}"));
                    }
                    out.push(word);
                }
            }
        }
        Ok(out)
    }

    /// Replaced, but neither split nor matched: the value of `NAME=`, a file after `>`.
    pub fn text(&mut self, word: &Word, io: &Streams) -> Result<String, String> {
        let mut out = String::new();
        self.pieces(word, io, &mut |text, _| out.push_str(text))?;
        Ok(out)
    }

    /// The same, where `*` and its like keep their meaning unless they are quoted.
    pub fn pattern(&mut self, word: &Word, io: &Streams) -> Result<Pattern, String> {
        let mut out = Pattern::new();
        self.pieces(word, io, &mut |text, quoted| {
            for c in text.chars() {
                match out.last_mut() {
                    // One from a variable quotes there.
                    Some(last) if !quoted && *last == ('\\', false) => *last = (c, true),
                    _ => out.push((c, quoted)),
                }
            }
        })?;
        Ok(out)
    }

    /// What `${name/pattern/word}` puts there: a `&` that nothing quotes is what was found. A `\` from a variable quotes
    /// that or another `\`, and is one like any other before the rest: JSON and regular expressions stay what they are.
    fn replacement(&mut self, word: &Word, io: &Streams) -> Result<Pattern, String> {
        let (mut out, plain) = (Pattern::new(), self.options.plain_replacement);
        self.pieces(word, io, &mut |text, quoted| {
            for c in text.chars() {
                match out.last_mut() {
                    Some(last) if !quoted && !plain && matches!(c, '&' | '\\') && *last == ('\\', false) => *last = (c, true),
                    _ => out.push((c, quoted || plain)),
                }
            }
        })?;
        Ok(out)
    }

    pub fn sum(&mut self, expression: &Word, io: &Streams) -> Result<i64, String> {
        let text = self.text(expression, io)?;
        sum::evaluate(&text, self)
    }

    /// `add` gets each part of the word, and whether it is quoted.
    pub fn pieces(&mut self, word: &Word, io: &Streams, add: &mut dyn FnMut(&str, bool)) -> Result<(), String> {
        for part in &word.0 {
            match part {
                Part::Text { text, quoted } => add(text, *quoted),
                Part::Variable { parameter, quoted } => {
                    let parameter = self.target(parameter, io)?;
                    match self.parameter(&parameter, io)? {
                        Found::Values(values) => add(&self.join(&parameter, &values), *quoted),
                        Found::Word(word) => self.pieces(word, io, add)?,
                    }
                }
                Part::Command { list, quoted } => add(&self.substitute(list, io)?, *quoted),
                Part::Sum { expression, quoted } => add(&self.sum(expression, io)?.to_string(), *quoted),
                Part::File(list) => add(&self.file(list, io)?, true),
            }
        }
        Ok(())
    }

    /// `inside`: the word stands in a `${name:-word}` without quotes, so that what is written there is split too.
    fn fields(&mut self, word: &Word, inside: bool, fields: &mut Fields, io: &Streams) -> Result<(), String> {
        for part in &word.0 {
            match part {
                Part::Text { text, quoted: false } if inside => fields.split(text),
                Part::Text { text, quoted } if *quoted || !text.is_empty() => fields.add(text, *quoted),
                Part::Text { .. } => {}
                Part::Variable { parameter, quoted } => {
                    let parameter = self.target(parameter, io)?;
                    let whole = *quoted && (parameter.whole || parameter.index != Some(Index::Each));
                    match self.parameter(&parameter, io)? {
                        Found::Word(word) if *quoted && word.0.is_empty() => fields.add("", true),
                        Found::Word(word) => self.fields(word, true, fields, io)?,
                        Found::Values(values) if whole => fields.add(&self.join(&parameter, &values), true),
                        Found::Values(values) => {
                            for (i, value) in values.iter().enumerate() {
                                if i > 0 {
                                    fields.close();
                                }
                                if *quoted { fields.add(value, true) } else { fields.split(value) }
                            }
                        }
                    }
                }
                Part::Command { list, quoted: true } => fields.add(&self.substitute(list, io)?, true),
                Part::Command { list, .. } => fields.split(&self.substitute(list, io)?),
                Part::Sum { expression, quoted } => fields.add(&self.sum(expression, io)?.to_string(), *quoted),
                Part::File(list) => fields.add(&self.file(list, io)?, true),
            }
        }
        Ok(())
    }

    /// `"$*"` has the first character of `IFS` between the arguments.
    fn join(&self, parameter: &Parameter, values: &[String]) -> String {
        match self.get("IFS").filter(|_| parameter.index == Some(Index::Joined)) {
            Some(separators) => values.join(separators.get(..1).unwrap_or_default()),
            None => values.join(" "),
        }
    }

    /// `${!name...}`: the same of what this one names: a variable, an argument, `array[index]`.
    fn target<'a>(&mut self, parameter: &'a Parameter, io: &Streams) -> Result<Cow<'a, Parameter>, String> {
        // One that refers to another variable is its name.
        if !parameter.through || (parameter.index.is_none() && self.reference(&parameter.name).is_some()) {
            return Ok(Cow::Borrowed(parameter));
        }
        let asked = Parameter { through: false, change: None, ..parameter.clone() };
        let Found::Values(values) = self.parameter(&asked, io)? else { unreachable!() };
        let text = self.join(&asked, &values);
        let mut target = match in_brackets(&text) {
            Some((name, index)) => Parameter {
                index: Some(match index {
                    "@" => Index::Each,
                    "*" => Index::Joined,
                    index => Index::At(unquoted(index).map_err(|error| describe(&error))?.0),
                }),
                ..Parameter::named(name.into())
            },
            None => Parameter::named(text.clone()),
        };
        let name = &target.name;
        let is_argument = !name.is_empty() && name.bytes().all(|b| b.is_ascii_digit());
        if !is_name(name) && !is_argument && !["@", "*", "#", "?", "-", "$", "!"].contains(&name.as_str()) {
            return Err(format!("${{!{}}}: \"{text}\" is not a name", parameter.name));
        }
        (target.change, target.whole) = (parameter.change.clone(), parameter.whole);
        Ok(Cow::Owned(target))
    }

    fn parameter<'a>(&mut self, parameter: &'a Parameter, io: &Streams) -> Result<Found<'a>, String> {
        if !stack::has_room() {
            return Err(self.fatal(TOO_DEEP.into()));
        }
        let Parameter { name, index, change, through, .. } = parameter;
        if let Some(Change::Unknown(what)) = change {
            return Err(format!("{what} is not supported"));
        }
        let called = name;
        let (name, element) = match if *through { Ok((Cow::Borrowed(name.as_str()), None)) } else { self.meant(name) } {
            // As in bash it is not set then, and what follows goes on.
            Err(error) if self.referred(name).is_err() => {
                self.complain(io, &error);
                (Cow::Borrowed(""), None)
            }
            found => found?,
        };
        let name = name.as_ref();
        let many = element.is_none() && matches!(index, Some(Index::Each | Index::Joined));
        let key = if let Some(Index::At(word)) = index { Some(self.key_of(name, word, io)?) } else { element };
        let mut values: Vec<String> = match (many, change) {
            (true, Some(Change::Keys)) => self.array(name).iter().flat_map(|array| array.keys()).map(Key::to_string).collect(),
            // Not one by one: `for ((i = 0; i < ${#a[@]}; i++))` asks each time.
            (true, Some(Change::Length)) => vec![self.array(name).map_or(0, |array| array.len()).to_string()],
            (true, Some(Change::Names)) => self.names().into_iter().filter(|known| known.starts_with(name)).map(String::from).collect(),
            (true, _) => self.array(name).iter().flat_map(|array| array.values()).cloned().collect(),
            _ if *through => vec![self.referred(name)?.into_owned()],
            _ => self.element(name, key.as_ref()).into_iter().collect(),
        };
        if let Some(Change::Default { operator, or_empty, word }) = change {
            let missing = values.is_empty() || (*or_empty && values.iter().all(String::is_empty));
            match (operator, missing) {
                ('+', true) => values.clear(),
                ('+', false) | ('-', true) => return Ok(Found::Word(word)),
                ('=', true) => {
                    values = vec![self.text(word, io)?];
                    self.assign(name, key, values[0].clone())?;
                }
                ('?', true) => {
                    let what = self.text(word, io)?;
                    return Err(self.fatal(format!("{called}: {}", if what.is_empty() { "not set" } else { &what })));
                }
                _ => {}
            }
            return Ok(Found::Values(values));
        }
        if values.is_empty() && !many && self.options.nounset {
            return Err(self.unbound(called));
        }
        if let Some(Change::As(how @ ('A' | 'a'))) = change {
            return Ok(Found::Values(self.told(name, many, values, *how == 'a')));
        }
        match change {
            None | Some(Change::Default { .. } | Change::Keys | Change::Names | Change::Unknown(_)) => {}
            Some(Change::Length) if many => {}
            Some(Change::Length) => values = vec![values.concat().chars().count().to_string()],
            Some(Change::Trim { from_end, most, pattern }) => {
                let pattern = self.pattern(pattern, io)?;
                values.iter_mut().for_each(|value| *value = trim(value, &pattern, *from_end, *most));
            }
            Some(Change::Replace { every, edge, pattern, with }) => {
                let (pattern, with) = (self.pattern(pattern, io)?, self.replacement(with, io)?);
                let any_case = self.options.nocasematch;
                values.iter_mut().for_each(|value| *value = replace(value, &pattern, &with, *every, *edge, any_case));
            }
            Some(Change::Slice { from, length }) => {
                let from = self.sum(from, io)?;
                let length = length.as_ref().map(|length| self.sum(length, io)).transpose()?;
                let wrong = || format!("{name}: the length is below zero");
                if many {
                    if !is_name(name) {
                        values.insert(0, self.arguments[0].clone());
                    }
                    values = values[span(values.len(), from, length).ok_or_else(wrong)?].to_vec();
                } else {
                    let value: Vec<char> = values.concat().chars().collect();
                    values = vec![value[span(value.len(), from, length).ok_or_else(wrong)?].iter().collect()];
                }
            }
            Some(Change::Case { upper, every, pattern }) => {
                let pattern = self.pattern(pattern, io)?;
                let is_meant = |c| pattern.is_empty() || glob::matches(&pattern, &[c]);
                values.iter_mut().for_each(|value| change_case(value, *upper, *every, is_meant));
            }
            Some(Change::As(how)) => values.iter_mut().for_each(|value| match how {
                'U' => change_case(value, true, true, |_| true),
                'u' => change_case(value, true, false, |_| true),
                'L' => change_case(value, false, true, |_| true),
                'E' => *value = unescape_text(value),
                _ => *value = always_quoted(value),
            }),
        }
        Ok(Found::Values(values))
    }

    /// `${name@A}`, a command that makes the variable, and `${name@a}`, its letters of `declare`, for each element.
    fn told(&self, name: &str, many: bool, values: Vec<String>, letters: bool) -> Vec<String> {
        let variable = self.variables.get(name);
        let is = variable.map(Variable::letters).unwrap_or_default();
        let quoted = || values.iter().map(|value| always_quoted(value)).collect::<Vec<_>>().join(" ");
        match variable {
            _ if letters => vec![is; if many { values.len() } else { 1 }],
            _ if many && matches!(name, "@" | "*") => vec![format!("set -- {}", quoted())],
            Some(variable) if variable.array.is_some() && (many || values.is_empty()) => vec![builtins::declaration(self, name)],
            Some(_) if !is.is_empty() => vec![format!("declare -{is} {name}={}", quoted())],
            Some(_) => vec![format!("{name}={}", quoted())],
            None => Vec::new(),
        }
    }

    pub fn unbound(&mut self, name: &str) -> String {
        self.fatal(format!("{name}: unbound variable"))
    }

    /// An error that ends the shell; only the line where somebody types. After `-c` bash ends with 127, of all numbers.
    pub fn fatal(&mut self, what: String) -> String {
        if !self.is_typed_into() {
            self.leave = Some(Leave::Exit(if self.given && !self.is_subshell() { NOT_FOUND } else { 1 }));
        }
        what
    }

    fn substitute(&mut self, list: &List, io: &Streams) -> Result<String, String> {
        let output = Arc::new(Mutex::new(Vec::new()));
        let streams = Streams { out: Output::Text(output.clone()), ..io.clone() };
        if let Some(file) = only_reads(list) {
            let name = self.text(file, io)?;
            let copied = self.reads(&name, io).and_then(|from| io::copy(&mut Reader::new(from, &io.job).of_the_shell(), &mut *output.lock().unwrap()));
            self.substituted = copied.is_err() as i32;
            if let Err(error) = copied {
                self.complain(io, &format!("{name}: {}", why(&error)));
            }
        } else {
            self.substitutes(io);
            let mut shell = self.aside();
            shell.options.errexit &= shell.options.inherit_errexit;
            let mut streams = shell.inside(streams);
            shell.run(&list.0, &mut streams);
            self.substituted = shell.finish(&streams);
            // What it left in the background may write more, as in `$( (sleep 1; echo late) & )`.
            drop(streams);
            while Arc::strong_count(&output) > 1 && !io.job.is_cancelled() {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        let output = std::mem::take(&mut *output.lock().unwrap());
        Ok(bytes::decode(&output).trim_end_matches('\n').replace('\0', ""))
    }
}

pub fn change_case(value: &mut String, upper: bool, every: bool, is_meant: impl Fn(char) -> bool) {
    let mut changed = String::with_capacity(value.len());
    for (i, c) in value.chars().enumerate() {
        match c {
            c if (i > 0 && !every) || !is_meant(c) => changed.push(c),
            // As in C, where a character becomes one character: ß stays.
            c if upper && c.to_uppercase().len() == 1 => changed.extend(c.to_uppercase()),
            c if !upper && c.to_lowercase().len() == 1 => changed.extend(c.to_lowercase()),
            c => changed.push(c),
        }
    }
    *value = changed;
}

/// `$(<file)`
fn only_reads(list: &List) -> Option<&Word> {
    let [item] = list.0.as_slice() else { return None };
    let Pipeline { stages, .. } = &item.first;
    let [Command { body: Body::Simple(simple), redirects, .. }] = stages.as_slice() else { return None };
    match redirects.as_slice() {
        [redirect] if item.rest.is_empty() && simple.words.is_empty() && simple.assignments.is_empty() => match &redirect.to {
            Target::Read(word) => Some(word),
            _ => None,
        },
        _ => None,
    }
}

/// The words that one word becomes.
struct Fields {
    all: Vec<Pattern>,
    last: Last,
    /// `IFS`
    separators: String,
}

/// The state of the last word.
#[derive(PartialEq)]
enum Last {
    /// The next text goes on with it.
    Open,
    /// A blank ended it. A separator like `,` after that belongs to the same gap.
    Blank,
    /// Such a separator ended it, or there is none yet: the next one ends an empty word.
    Closed,
}

impl Fields {
    fn add(&mut self, text: &str, quoted: bool) {
        if std::mem::replace(&mut self.last, Last::Open) != Last::Open {
            self.all.push(Pattern::new());
        }
        self.all.last_mut().unwrap().extend(text.chars().map(|c| (c, quoted)));
    }

    fn close(&mut self) {
        if self.last == Last::Open {
            self.last = Last::Blank;
        }
    }

    fn split(&mut self, text: &str) {
        for part in text.split_inclusive(|c| self.separators.contains(c)).collect::<Vec<_>>() {
            let separator = part.chars().next_back().filter(|&c| self.separators.contains(c));
            let word = &part[..part.len() - separator.map_or(0, char::len_utf8)];
            if !word.is_empty() {
                self.add(word, false);
            }
            match separator {
                None => {}
                Some(c) if c.is_ascii_whitespace() => self.close(),
                Some(_) => {
                    if self.last == Last::Closed {
                        self.all.push(Pattern::new());
                    }
                    self.last = Last::Closed;
                }
            }
        }
    }
}

fn trim(value: &str, pattern: &Pattern, from_end: bool, most: bool) -> String {
    let text: Vec<char> = value.chars().collect();
    if !from_end {
        return text[glob::prefix(pattern, &text, most).unwrap_or(0)..].iter().collect();
    }
    let matches = |&start: &usize| glob::matches(pattern, &text[start..]);
    let start = if most { (0..=text.len()).find(matches) } else { (0..=text.len()).rev().find(matches) };
    text[..start.unwrap_or(text.len())].iter().collect()
}

/// In what replaces a match, `&` is that match.
fn replace(value: &str, pattern: &Pattern, with: &Pattern, every: bool, edge: Option<char>, any_case: bool) -> String {
    let characters: Vec<char> = value.chars().collect();
    let (mut pattern, mut text) = (Cow::Borrowed(pattern), Cow::Borrowed(&characters));
    if any_case {
        glob::make_small(pattern.to_mut(), text.to_mut());
    }
    let replaced = |found: Range<usize>| -> String {
        with.iter().flat_map(|with| if *with == ('&', false) { &characters[found.clone()] } else { std::slice::from_ref(&with.0) }).collect()
    };
    let mut out = String::new();
    let mut at = 0;
    while at < text.len() {
        let found = if edge == Some('%') {
            glob::matches(&pattern, &text[at..]).then_some(text.len() - at)
        } else {
            glob::prefix(&pattern, &text[at..], true)
        };
        if let Some(length) = found.filter(|&length| length > 0) {
            out += &replaced(at..at + length);
            at += length;
            if !every {
                break;
            }
        } else if edge == Some('#') {
            break;
        } else {
            out.push(characters[at]);
            at += 1;
        }
    }
    // An empty pattern stands for the edge itself: `${x/#/before}`.
    match edge {
        Some('#') if pattern.is_empty() => replaced(0..0) + value,
        Some('%') if pattern.is_empty() => value.to_string() + &replaced(0..0),
        _ => out + &characters[at..].iter().collect::<String>(),
    }
}

/// `:from:length` of so many; numbers below zero count from the end. None when it ends before it begins.
fn span(count: usize, from: i64, length: Option<i64>) -> Option<Range<usize>> {
    let count = count as i64;
    let start = if from < 0 { count + from } else { from };
    if !(0..=count).contains(&start) {
        return Some(0..0);
    }
    let end = match length {
        None => count,
        Some(length) if length < 0 => count + length,
        Some(length) => start.saturating_add(length).min(count),
    };
    (start <= end).then_some(start as usize..end as usize)
}
