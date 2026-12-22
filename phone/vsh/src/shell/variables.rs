//! A shell's variables, and the names that stand for something it knows itself.

use crate::parse::is_name;
use crate::shell::{Background, Shell};
use crate::shell::sum;
use std::collections::BTreeMap;
use std::hash::{BuildHasher, Hasher, RandomState};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub type Array = BTreeMap<usize, String>;

#[derive(Clone, Default)]
pub struct Variable {
    pub value: String,
    /// `a=(x y)`: then `value` is not used.
    pub array: Option<Arc<Array>>,
    pub exported: bool,
    pub readonly: bool,
    /// `declare -i`: what is assigned is a sum.
    pub integer: bool,
}

/// What `IFS` is at first: the characters that split `$name`.
pub const SPACES: &str = " \t\n";

impl Shell {
    pub fn get(&self, name: &str) -> Option<&str> {
        let variable = self.variables.get(name)?;
        match &variable.array {
            Some(array) => array.get(&0).map(String::as_str),
            None => Some(&variable.value),
        }
    }

    /// Whatever it was before, even readonly.
    pub fn set(&mut self, name: &str, value: String) {
        let variable = self.variables.entry(name.into()).or_default();
        variable.value = value;
        variable.array = None;
        variable.exported |= self.options.allexport;
    }

    pub fn export(&mut self, name: &str, value: String) {
        self.set(name, value);
        self.variables.get_mut(name).unwrap().exported = true;
    }

    /// `NAME=value` or `NAME[index]=value`
    pub fn assign(&mut self, name: &str, index: Option<i64>, mut value: String) -> Result<(), String> {
        self.check(name)?;
        if self.variables.get(name).is_some_and(|variable| variable.integer) {
            value = sum::evaluate(&value, self)?.to_string();
        }
        if name == "SECONDS" {
            let past = Duration::from_secs(value.parse().unwrap_or(0));
            self.started = Instant::now().checked_sub(past).unwrap_or(self.started);
        }
        let array = self.variables.get(name).and_then(|variable| variable.array.clone());
        if index.is_none() && array.is_none() {
            self.set(name, value);
            return Ok(());
        }
        let mut array = array.or_else(|| self.array(name)).unwrap_or_default();
        let at = place(&array, index.unwrap_or(0)).ok_or_else(|| format!("{name}: no such index"))?;
        Arc::make_mut(&mut array).insert(at, value);
        self.variables.entry(name.into()).or_default().array = Some(array);
        Ok(())
    }

    pub fn assign_array(&mut self, name: &str, values: Vec<String>) -> Result<(), String> {
        self.check(name)?;
        self.set_array(name, values);
        Ok(())
    }

    pub fn set_array(&mut self, name: &str, values: Vec<String>) {
        let variable = self.variables.entry(name.into()).or_default();
        variable.array = Some(Arc::new(values.into_iter().enumerate().collect()));
        // No program can be given an array.
        variable.exported = false;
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

    /// `unset NAME` or `unset 'NAME[index]'`
    pub fn unset(&mut self, name: &str, index: Option<i64>) -> Result<(), String> {
        self.check(name)?;
        match (index, self.variables.get_mut(name).and_then(|variable| variable.array.as_mut())) {
            (Some(index), Some(array)) => {
                if let Some(at) = place(array, index) {
                    Arc::make_mut(array).remove(&at);
                }
            }
            _ => drop(self.variables.remove(name)),
        }
        Ok(())
    }

    /// `$name` or `${name[index]}`: None when it is not set.
    pub fn element(&self, name: &str, index: i64) -> Option<String> {
        if let Some(value) = self.own(name) {
            return Some(value).filter(|_| index == 0);
        }
        let array = self.array(name)?;
        array.get(&place(&array, index)?).cloned()
    }

    /// All that `${name[@]}` is, with the indexes. One value is an array of one.
    pub fn array(&self, name: &str) -> Option<Arc<Array>> {
        let numbered = |values: Vec<String>| Some(Arc::new(values.into_iter().enumerate().collect()));
        match name {
            "@" | "*" => return numbered(self.arguments[1..].to_vec()),
            "PIPESTATUS" => return numbered(self.statuses.iter().map(i32::to_string).collect()),
            "FUNCNAME" => return numbered(self.calls.iter().rev().map(|call| call.name.clone()).collect()),
            "BASH_SOURCE" => return self.source().and_then(|name| numbered(vec![name.into()])),
            _ => {}
        }
        let variable = self.variables.get(name)?;
        variable.array.clone().or_else(|| numbered(vec![variable.value.clone()]))
    }

    /// The file that is being read; none for commands that were given as text.
    fn source(&self) -> Option<&str> {
        let script = || Some(self.arguments[0].as_str()).filter(|name| !matches!(name.rsplit('/').next(), Some("vsh" | "sh" | "bash")));
        self.sources.last().map(String::as_str).or_else(script)
    }

    /// The value of a name that is no variable.
    fn own(&self, name: &str) -> Option<String> {
        Some(match name {
            "?" => self.status.to_string(),
            "$" => std::process::id().to_string(),
            "#" => (self.arguments.len() - 1).to_string(),
            "!" => {
                let jobs = self.background.lock().unwrap();
                return jobs.iter().find(|background| Some(background.number) == self.last_job).map(Background::name);
            }
            "-" => self.options.letters(!self.tty.unattended),
            "PPID" => unsafe { libc::getppid() }.to_string(),
            "UID" | "EUID" => unsafe { libc::getuid() }.to_string(),
            "OSTYPE" => "linux".into(),
            "LINENO" => self.line.to_string(),
            "SECONDS" => self.started.elapsed().as_secs().to_string(),
            "RANDOM" => (RandomState::new().build_hasher().finish() & 0x7fff).to_string(),
            _ => return self.arguments.get(name.parse::<usize>().ok()?).cloned(),
        })
    }
}

/// Where an index is; one below zero counts from the end.
fn place(array: &Array, index: i64) -> Option<usize> {
    let end = array.last_key_value().map_or(0, |(last, _)| *last as i64 + 1);
    usize::try_from(if index < 0 { end + index } else { index }).ok()
}
