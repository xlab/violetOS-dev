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
    pub fn condition(&mut self, condition: &Condition, io: &Streams) -> Result<bool, String> {
        Ok(match condition {
            Condition::Not(inner) => !self.condition(inner, io)?,
            Condition::Both(left, right) => self.condition(left, io)? && self.condition(right, io)?,
            Condition::Either(left, right) => self.condition(left, io)? || self.condition(right, io)?,
            Condition::Word(operator, word) => {
                let text = self.text(word, io)?;
                test_word(self, io, operator, &text)
            }
            Condition::Words(left, operator, right) => {
                let left = self.text(left, io)?;
                match operator.as_str() {
                    "=~" => self.matches_regex(&left, right, io)?,
                    "=" | "==" => glob::matches(&self.pattern(right, io)?, &characters(&left)),
                    "!=" => !glob::matches(&self.pattern(right, io)?, &characters(&left)),
                    _ => {
                        let right = self.text(right, io)?;
                        test_words(self, &left, operator, &right, sum::evaluate)?
                    }
                }
            }
        })
    }

    /// Quoted text stands for itself. `BASH_REMATCH` gets the match and its groups.
    fn matches_regex(&mut self, text: &str, pattern: &Word, io: &Streams) -> Result<bool, String> {
        let mut regex = String::new();
        self.pieces(pattern, io, &mut |text, quoted| regex += &if quoted { literal(text) } else { text.into() })?;
        let regex = Regex::new(&regex, true, false).map_err(|error| error.to_string())?;
        let text = CString::new(encode(&text.replace('\0', ""))).unwrap();
        let groups = regex.groups(&text);
        let group = |group: Option<(usize, usize)>| group.map_or(String::new(), |(start, end)| decode(&text.as_bytes()[start..end]));
        let found = !groups.is_empty();
        self.set_array("BASH_REMATCH", groups.into_iter().map(group).collect());
        Ok(found)
    }
}
