//! A shell's variables, and the names that stand for something it knows itself.

use crate::expand::change_case;
use crate::parse::is_name;
use crate::shell::{Frame, Options, Shell};
use crate::shell::sum;
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;
use std::hash::{BuildHasher, Hasher, RandomState};
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime};

/// The bash whose language this shell takes.
pub const BASH_VERSION: &str = "5.2.0(1)-vsh";

/// Where an element of an array is.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Key {
    Number(usize),
    /// After `declare -A`.
    Name(String),
    /// Below zero, further from the end than there are elements.
    Nowhere,
}

impl fmt::Display for Key {
    fn fmt(&self, out: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Key::Number(number) => number.fmt(out),
            Key::Name(name) => name.fmt(out),
            Key::Nowhere => Ok(()),
        }
    }
}

pub type Array = BTreeMap<Key, String>;

/// The words of `NAME=(...)`, each with what its `[ ]` holds, if it has one.
pub type Elements = Vec<(Option<String>, String)>;

#[derive(Clone, Default)]
pub struct Variable {
    pub value: String,
    /// `a=(x y)`: then `value` is not used.
    pub array: Option<Arc<Array>>,
    /// `declare -A`: the elements have names, not numbers.
    pub named: bool,
    pub exported: bool,
    pub readonly: bool,
    /// `declare -i`: what is assigned is a sum.
    pub integer: bool,
    /// `declare -u`, or `-l` where it is false: what is assigned gets large or small letters.
    pub upper: Option<bool>,
    /// `declare -n`: `value` names another variable or an element of one, and this name is one more for that.
    pub reference: bool,
    /// Of `OPTIND`: how far `getopts` is in an argument that holds several letters. Any new value starts again.
    pub letter: usize,
}

impl Variable {
    /// Those of `declare` that make it what it is.
    pub fn letters(&self) -> String {
        let is_array = self.array.is_some();
        let of_values = [('i', self.integer), ('l', self.upper == Some(false)), ('n', self.reference), ('r', self.readonly), ('u', self.upper == Some(true))];
        let all = [('a', is_array && !self.named), ('A', self.named)].into_iter().chain(of_values).chain([('x', self.exported)]);
        all.filter(|(_, is)| *is).map(|(letter, _)| letter).collect()
    }
}

/// What `IFS` is at first: the characters that split `$name`.
pub const SPACES: &str = " \t\n";

/// Names that `own` and `array` have a value for.
const OWN: [&str; 24] = [
    "BASH", "BASHOPTS", "BASHPID", "BASH_COMMAND", "BASH_LINENO", "BASH_SOURCE", "BASH_SUBSHELL", "BASH_VERSINFO", "BASH_VERSION",
    "EPOCHREALTIME", "EPOCHSECONDS", "EUID", "FUNCNAME", "GROUPS", "LINENO", "OSTYPE", "PIPESTATUS", "PPID", "RANDOM", "SECONDS",
    "SHELLOPTS", "SRANDOM", "UID", "_",
];

impl Shell {
    pub fn get(&self, name: &str) -> Option<&str> {
        let variable = self.variables.get(name)?;
        match &variable.array {
            Some(array) => array.get(&first(variable.named)).map(String::as_str),
            None => Some(&variable.value),
        }
    }

    /// What a name is one more name for.
    pub fn reference(&self, name: &str) -> Option<&str> {
        self.variables.get(name).filter(|variable| variable.reference && !variable.value.is_empty()).map(|variable| variable.value.as_str())
    }

    /// `NAME` or `NAME[INDEX]` that a reference leads to, maybe through others. Any other name is itself.
    pub fn referred<'a>(&self, name: &'a str) -> Result<Cow<'a, str>, String> {
        let mut found = Cow::Borrowed(name);
        for _ in 0..8 {
            match self.reference(&found) {
                Some(next) => found = Cow::Owned(next.into()),
                None => return Ok(found),
            }
        }
        Err(format!("{name}: references that go round in a circle"))
    }

    /// The variable that a name means, and which element of it, if it refers to one.
    pub fn meant<'a>(&mut self, name: &'a str) -> Result<(Cow<'a, str>, Option<Key>), String> {
        let found = self.referred(name)?;
        let Some((array, index)) = in_brackets(&found) else { return Ok((found, None)) };
        let (array, index) = (self.referred(array)?.into_owned(), index.to_string());
        let key = self.key(&array, &index)?;
        Ok((Cow::Owned(array), Some(key)))
    }

    /// Whatever it was before, even readonly.
    pub fn set(&mut self, name: &str, value: String) {
        let variable = self.variables.entry(name.into()).or_default();
        variable.value = value;
        (variable.array, variable.named, variable.letter) = (None, false, 0);
        variable.exported |= self.options.allexport || self.promised.remove(name);
    }

    pub fn export(&mut self, name: &str, value: String) {
        self.set(name, value);
        self.variables.get_mut(name).unwrap().exported = true;
    }

    /// `NAME=value` or `NAME[key]=value`
    pub fn assign(&mut self, name: &str, key: Option<Key>, value: String) -> Result<(), String> {
        self.check(name)?;
        self.put(name, key, value)
    }

    /// The same for a command that is given the name, which may be `name[key]`.
    pub fn assign_to(&mut self, target: &str, value: String) -> Result<(), String> {
        let (name, index) = in_brackets(target).map_or((target, None), |(name, index)| (name, Some(index)));
        let (name, element) = self.meant(name)?;
        let key = index.map(|index| self.key(&name, index)).transpose()?;
        self.assign(&name, key.or(element), value)
    }

    fn put(&mut self, name: &str, key: Option<Key>, mut value: String) -> Result<(), String> {
        if name == "_" {
            self.last_word = value;
            return Ok(());
        }
        value = self.converted(name, value)?;
        if key.is_none() && self.variables.get(name).is_some_and(|variable| variable.reference) {
            let target = in_brackets(&value).map_or(value.as_str(), |(name, _)| name);
            if !is_name(target) || target == name {
                return Err(format!("{name} cannot be a name for \"{value}\""));
            }
        }
        if name == "SECONDS" {
            let past = Duration::from_secs(value.parse().unwrap_or(0));
            self.started = Instant::now().checked_sub(past).unwrap_or(self.started);
        }
        if key == Some(Key::Nowhere) {
            return Err(format!("{name}: no such index"));
        }
        let named = self.is_named(name);
        // Taken out, so that an array which nobody else has is changed in place.
        let array = self.variables.get_mut(name).and_then(|variable| variable.array.take());
        if key.is_none() && array.is_none() {
            self.set(name, value);
            return Ok(());
        }
        let mut array = array.or_else(|| self.array(name)).unwrap_or_default();
        Arc::make_mut(&mut array).insert(key.unwrap_or(first(named)), value);
        let variable = self.variables.entry(name.into()).or_default();
        (variable.array, variable.reference) = (Some(array), false);
        Ok(())
    }

    /// What a value becomes in a variable that takes only sums, or only large or small letters.
    fn converted(&mut self, name: &str, mut value: String) -> Result<String, String> {
        let Some(&Variable { integer, upper, .. }) = self.variables.get(name) else { return Ok(value) };
        if integer {
            value = sum::evaluate(&value, self)?.to_string();
        }
        if let Some(upper) = upper {
            change_case(&mut value, upper, true, |_| true);
        }
        Ok(value)
    }

    pub fn is_named(&self, name: &str) -> bool {
        self.variables.get(name).is_some_and(|variable| variable.named)
    }

    /// What the text between `[ ]` after a name stands for: a sum, or after `declare -A` itself.
    pub fn key(&mut self, name: &str, text: &str) -> Result<Key, String> {
        if self.is_named(name) {
            return Ok(Key::Name(text.into()));
        }
        let index = sum::evaluate(text, self)?;
        Ok(self.place(name, index))
    }

    /// An index below zero counts from the end.
    pub fn place(&self, name: &str, index: i64) -> Key {
        let end = if index < 0 { self.array(name).map_or(0, |array| end(&array)) as i64 } else { 0 };
        usize::try_from(end.saturating_add(index)).map_or(Key::Nowhere, Key::Number)
    }

    /// `NAME=(...)`, or `+=`, even if it is readonly: `readonly a=(x)` made it that before.
    pub fn set_elements(&mut self, name: &str, append: bool, elements: Elements) -> Result<(), String> {
        let before = self.array(name).filter(|_| append).unwrap_or_default();
        let named = self.is_named(name);
        let mut next = end(&before);
        let variable = self.variables.entry(name.into()).or_default();
        // No program can be given an array.
        (variable.array, variable.exported, variable.reference) = (Some(before), false, false);
        // `(NAME VALUE NAME VALUE)`
        let pairs = named && elements.first().is_some_and(|(index, _)| index.is_none());
        let mut elements = elements.into_iter();
        while let Some((mut index, mut value)) = elements.next() {
            if pairs && index.is_none() {
                let given = elements.next().map(|(_, value)| value);
                (index, value) = (Some(value), given.unwrap_or_default());
            }
            let key = match index {
                Some(index) => self.key(name, &index)?,
                None if named => return Err(format!("{name}: {value} has no [NAME]= before it")),
                None => Key::Number(next),
            };
            if let Key::Number(number) = key {
                next = number.saturating_add(1);
            }
            self.put(name, Some(key), value)?;
        }
        Ok(())
    }

    pub fn assign_array(&mut self, name: &str, values: Vec<String>) -> Result<(), String> {
        let (name, _) = self.meant(name)?;
        self.check(&name)?;
        let values = values.into_iter().map(|value| self.converted(&name, value)).collect::<Result<_, _>>()?;
        self.set_array(&name, values);
        Ok(())
    }

    pub fn set_array(&mut self, name: &str, values: Vec<String>) {
        let variable = self.variables.entry(name.into()).or_default();
        variable.array = numbered(values);
        (variable.named, variable.exported, variable.reference) = (false, false, false);
    }

    /// Whether the name may be given a value.
    pub fn check(&self, name: &str) -> Result<(), String> {
        if !is_name(name) {
            return Err(format!("{name} is not a name"));
        }
        if self.variables.get(name).is_some_and(|variable| variable.readonly) {
            return Err(format!("{name} is readonly"));
        }
        Ok(())
    }

    /// `unset NAME` or `unset 'NAME[index]'`, where `@` and `*` are all that have a number.
    pub fn unset_meant(&mut self, target: &str) -> Result<(), String> {
        let (name, index) = in_brackets(target).map_or((target, None), |(name, index)| (name, Some(index)));
        let (name, element) = self.meant(name)?;
        let key = match index {
            Some("@" | "*") if !self.is_named(&name) && self.variables.get(name.as_ref()).is_none_or(|variable| variable.array.is_some()) => {
                self.check(&name)?;
                self.variables.entry(name.into()).and_modify(|variable| variable.array = numbered(Vec::new()));
                return Ok(());
            }
            Some("@" | "*") if !self.is_named(&name) => return Err(format!("{name}: no such array")),
            Some(index) => Some(self.key(&name, index)?),
            None => element,
        };
        self.unset(&name, key)
    }

    pub fn unset(&mut self, name: &str, key: Option<Key>) -> Result<(), String> {
        self.check(name)?;
        self.promised.remove(name);
        match (key, self.variables.get_mut(name).and_then(|variable| variable.array.as_mut())) {
            (Some(key), Some(array)) => drop(Arc::make_mut(array).remove(&key)),
            _ => drop(self.variables.remove(name)),
        }
        Ok(())
    }

    /// `$name` or `${name[key]}`: None when it is not set.
    pub fn element(&self, name: &str, key: Option<&Key>) -> Option<String> {
        if let Some(value) = self.own(name) {
            return matches!(key, None | Some(Key::Number(0))).then_some(value);
        }
        let first = first(self.is_named(name));
        self.array(name)?.get(key.unwrap_or(&first)).cloned()
    }

    /// Whether `name` or `name[key]` is there.
    pub fn is_set(&mut self, text: &str) -> bool {
        let (name, index) = in_brackets(text).map_or((text, None), |(name, index)| (name, Some(index)));
        let Ok((name, element)) = self.meant(name) else { return false };
        let key = match index.map(|index| (index, index.parse())) {
            None => element,
            Some((index, _)) if self.is_named(&name) => Some(Key::Name(index.into())),
            Some((_, Ok(index))) => Some(self.place(&name, index)),
            Some((index, _)) => return matches!(index, "@" | "*") && self.array(&name).is_some_and(|array| !array.is_empty()),
        };
        self.element(&name, key.as_ref()).is_some()
    }

    /// All that `${name[@]}` is, with the keys. One value is an array of one.
    pub fn array(&self, name: &str) -> Option<Arc<Array>> {
        match name {
            // Scripts ask for these before they use what only bash has.
            "BASH_VERSINFO" => return numbered(["5", "2", "0", "1", "vsh", "aarch64"].map(String::from).to_vec()),
            "@" | "*" => return numbered(self.arguments[1..].to_vec()),
            "GROUPS" => return numbered(groups().iter().map(u32::to_string).collect()),
            "PIPESTATUS" => return numbered(self.statuses.iter().map(i32::to_string).collect()),
            "FUNCNAME" | "BASH_SOURCE" | "BASH_LINENO" => {
                let tell = |frame: &Frame| match name {
                    "FUNCNAME" => frame.name.clone(),
                    "BASH_SOURCE" => frame.source.to_string(),
                    _ => frame.line.to_string(),
                };
                let is_there = if name == "FUNCNAME" { !self.calls.is_empty() } else { !self.frames.is_empty() };
                return is_there.then(|| numbered(self.frames.iter().rev().map(tell).collect())).flatten();
            }
            _ => {}
        }
        let variable = self.variables.get(name).filter(|variable| !variable.reference)?;
        variable.array.clone().or_else(|| numbered(vec![variable.value.clone()]))
    }

    /// The variables, and what else `$name` knows.
    pub fn names(&self) -> BTreeSet<&str> {
        self.variables.keys().map(String::as_str).chain(OWN).collect()
    }

    /// The value of a name that is no variable.
    fn own(&self, name: &str) -> Option<String> {
        Some(match name {
            "?" => self.status.to_string(),
            "$" => self.process().to_string(),
            "BASHPID" => self.own_number().to_string(),
            "BASH_COMMAND" => self.command.to_string(),
            "BASH_SUBSHELL" => self.subshells().to_string(),
            "#" => (self.arguments.len() - 1).to_string(),
            "!" => return self.last_job.as_ref().map(|job| job.process().to_string()),
            "-" => self.options.letters(self.interactive),
            "_" => self.last_word.clone(),
            "PPID" => self.processes.iter().nth_back(1).copied().unwrap_or_else(|| unsafe { libc::getppid() }).to_string(),
            "UID" | "EUID" => unsafe { libc::getuid() }.to_string(),
            "SHELLOPTS" => Options::NAMES.into_iter().filter(|name| self.options.has(name)).collect::<Vec<_>>().join(":"),
            "BASHOPTS" => Options::known().into_iter().filter(|name| self.options.is_on(name)).collect::<Vec<_>>().join(":"),
            "OSTYPE" => "linux".into(),
            "BASH" => "/bin/bash".into(),
            "BASH_VERSION" => BASH_VERSION.into(),
            "LINENO" => self.line.to_string(),
            "EPOCHSECONDS" => since_1970().as_secs().to_string(),
            "EPOCHREALTIME" => {
                let now = since_1970();
                format!("{}.{:06}", now.as_secs(), now.subsec_micros())
            },
            "SECONDS" => self.started.elapsed().as_secs().to_string(),
            "RANDOM" => (random() & 0x7fff).to_string(),
            "SRANDOM" => (random() as u32).to_string(),
            _ => return self.arguments.get(name.parse::<usize>().ok()?).cloned(),
        })
    }
}

fn since_1970() -> Duration {
    SystemTime::UNIX_EPOCH.elapsed().unwrap_or_default()
}

fn random() -> u64 {
    RandomState::new().build_hasher().finish()
}

/// The user's own first.
fn groups() -> Vec<u32> {
    let mut all = [0; 64];
    let count = unsafe { libc::getgroups(all.len() as i32, all.as_mut_ptr()) }.max(0) as usize;
    let own = unsafe { libc::getgid() };
    std::iter::once(own).chain(all[..count].iter().copied().filter(|&group| group != own)).collect()
}

/// `NAME[INDEX]`
pub fn in_brackets(text: &str) -> Option<(&str, &str)> {
    text.strip_suffix(']')?.split_once('[').filter(|(name, _)| is_name(name))
}

/// Where `$name` finds the value of an array.
fn first(named: bool) -> Key {
    if named { Key::Name("0".into()) } else { Key::Number(0) }
}

/// The number after the last.
fn end(array: &Array) -> usize {
    if let Some((Key::Number(last), _)) = array.last_key_value() { last.saturating_add(1) } else { 0 }
}

fn numbered(values: Vec<String>) -> Option<Arc<Array>> {
    Some(Arc::new(values.into_iter().enumerate().map(|(number, value)| (Key::Number(number), value)).collect()))
}
