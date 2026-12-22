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
        let yes = match condition {
            Condition::Not(inner) => self.condition(inner, io)? != 0,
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
                test_word(self, io, operator, &text)
            }
            Condition::Words(left, operator, right) => {
                let left = self.text(left, io)?;
                match operator.as_str() {
                    "=~" => return self.matches_regex(&left, right, io),
                    "=" | "==" => self.fits(right, &left, io)?,
                    "!=" => !self.fits(right, &left, io)?,
                    _ => {
                        let right = self.text(right, io)?;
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

    /// Whether the word is the pattern of the text, in `[[ ]]` and `case`.
    pub fn fits(&mut self, word: &Word, text: &str, io: &Streams) -> Result<bool, String> {
        let pattern = self.pattern(word, io)?;
        Ok(glob::matches_as(&pattern, &characters(text), self.options.nocasematch))
    }

    /// Quoted text stands for itself. `BASH_REMATCH` gets the match and its groups. 2: it is no regular expression.
    fn matches_regex(&mut self, text: &str, pattern: &Word, io: &Streams) -> Result<i32, String> {
        let mut regex = String::new();
        self.pieces(pattern, io, &mut |text, quoted| regex += &if quoted { literal(text) } else { text.into() })?;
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
