//! What `[[ ]]` finds.

use crate::builtins::{Regex, literal, test_word, test_words};
use crate::bytes::{decode, encode};
use crate::glob::{self, characters};
use crate::parse::{Condition, Word};
use crate::shell::Shell;
use crate::streams::Streams;
use crate::shell::sum;
use std::ffi::CString;

impl Shell {
    /// 0 for yes, 1 for no. A mistake in a number or a regular expression is no, one in a word is an error.
    pub fn condition(&mut self, condition: &Condition, io: &Streams) -> Result<i32, String> {
        self.decide(condition, "", io)
    }

    /// `not` is what `set -x` shows before it.
    fn decide(&mut self, condition: &Condition, not: &str, io: &Streams) -> Result<i32, String> {
        let yes = match condition {
            Condition::Not(inner) => self.decide(inner, "! ", io)? != 0,
            Condition::Both(left, right) => match self.condition(left, io)? {
                0 => return self.condition(right, io),
                no => return Ok(no),
            },
            Condition::Either(left, right) => match self.condition(left, io)? {
                0 => true,
                _ => return self.condition(right, io),
            },
            Condition::Word(operator, word) => {
                let text = self.text(word, io)?;
                self.show(io, || [not, operator, " ", or_quotes(&text)].concat());
                test_word(self, io, operator, &text)
            }
            Condition::Words(left, operator, right) => {
                let left = self.text(left, io)?;
                let shown = |right: &str| [not, or_quotes(&left), " ", operator, " ", or_quotes(right)].concat();
                match operator.as_str() {
                    "=~" => return self.matches_regex(&left, right, shown, io),
                    "=" | "==" | "!=" => {
                        let pattern = self.pattern(right, io)?;
                        self.show(io, || shown(&glob::written(&pattern)));
                        glob::matches_as(&pattern, &characters(&left), self.options.nocasematch) == (operator != "!=")
                    }
                    _ => {
                        let right = self.text(right, io)?;
                        self.show(io, || shown(&right));
                        match test_words(self, &left, operator, &right, sum::evaluate) {
                            Ok(yes) => yes,
                            // `set -u` ends the shell.
                            Err(what) if self.leave.is_some() => return Err(what),
                            Err(what) => {
                                self.complain(io, &what);
                                false
                            }
                        }
                    }
                }
            }
        };
        Ok(!yes as i32)
    }

    fn show(&mut self, io: &Streams, test: impl FnOnce() -> String) {
        if self.options.xtrace {
            self.trace(&format!("[[ {} ]]", test()), io);
        }
    }

    /// Quoted text stands for itself. `BASH_REMATCH` gets the match and its groups. 2: it is no regular expression.
    fn matches_regex(&mut self, text: &str, pattern: &Word, shown: impl FnOnce(&str) -> String, io: &Streams) -> Result<i32, String> {
        let mut regex = String::new();
        self.pieces(pattern, io, &mut |text, quoted| regex += &if quoted { literal(text) } else { text.into() })?;
        self.show(io, || shown(&regex));
        let regex = match Regex::new(&regex, true, self.options.nocasematch) {
            Ok(regex) => regex,
            Err(error) => {
                self.complain(io, &error.to_string());
                return Ok(2);
            }
        };
        let text = CString::new(encode(&text.replace('\0', ""))).unwrap();
        let groups = regex.groups(&text);
        let group = |group: Option<(usize, usize)>| group.map_or(String::new(), |(start, end)| decode(&text.as_bytes()[start..end]));
        let found = !groups.is_empty();
        self.set_array("BASH_REMATCH", groups.into_iter().map(group).collect());
        Ok(!found as i32)
    }
}

fn or_quotes(text: &str) -> &str {
    if text.is_empty() { "''" } else { text }
}
