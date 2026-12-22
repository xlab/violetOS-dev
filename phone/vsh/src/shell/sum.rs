//! Sums as in C, for `$((...))` and `((...))`: integers of 64 bits, which wrap.

use crate::parse::is_name;
use crate::shell::Shell;
use crate::shell::variables::Key;
use crate::stack;
use std::borrow::Cow;

/// A variable's value may be a sum itself: `x=x+1; echo $((x))` must end.
const DEEPEST: usize = 32;

const ASSIGNING: [&str; 11] = ["=", "+=", "-=", "*=", "/=", "%=", "<<=", ">>=", "&=", "|=", "^="];

/// With how firmly each holds its sides together; of two that begin alike the longer comes first.
const BINARY: [(&str, u8); 19] = [
    ("||", 1),
    ("&&", 2),
    ("|", 3),
    ("^", 4),
    ("&", 5),
    ("==", 6),
    ("!=", 6),
    ("<<", 8),
    (">>", 8),
    ("<=", 7),
    (">=", 7),
    ("<", 7),
    (">", 7),
    ("+", 9),
    ("-", 9),
    ("**", 11),
    ("*", 10),
    ("/", 10),
    ("%", 10),
];

/// `text` is what is left when its `$name` and `$(...)` are replaced. Nothing is 0.
pub fn evaluate(text: &str, shell: &mut Shell) -> Result<i64, String> {
    nested(text, shell, 0)
}

fn nested(text: &str, shell: &mut Shell, depth: usize) -> Result<i64, String> {
    if let Ok(number) = text.parse::<i64>()
        && !text.trim_start_matches(['-', '+']).starts_with('0')
    {
        return Ok(number);
    }
    let mut sum = Sum { text, rest: text, shell, depth, skipped: false };
    if sum.peek().is_empty() {
        return Ok(0);
    }
    let value = sum.comma()?;
    if sum.peek().is_empty() { Ok(value) } else { Err(sum.wrong()) }
}

struct Sum<'a> {
    text: &'a str,
    rest: &'a str,
    shell: &'a mut Shell,
    depth: usize,
    /// In what `&&`, `||` or `? :` leaves out: read, but it changes nothing.
    skipped: bool,
}

impl<'a> Sum<'a> {
    /// What comes next. Quotes mean nothing here.
    fn peek(&mut self) -> &'a str {
        self.rest = self.rest.trim_start_matches(|c: char| c.is_whitespace() || c == '"');
        self.rest
    }

    fn eat(&mut self, operator: &str) -> bool {
        let found = self.peek().strip_prefix(operator);
        self.rest = found.unwrap_or(self.rest);
        found.is_some()
    }

    fn error(&self, what: &str) -> String {
        format!("{}: {what}", self.text.trim())
    }

    fn wrong(&mut self) -> String {
        match self.peek() {
            "" => self.error("the sum is not complete"),
            rest => self.error(&format!("unexpected {rest}")),
        }
    }

    fn unless<T>(&mut self, skipped: bool, read: impl FnOnce(&mut Self) -> T) -> T {
        let before = self.skipped;
        self.skipped |= skipped;
        let value = read(self);
        self.skipped = before;
        value
    }

    fn comma(&mut self) -> Result<i64, String> {
        let mut value = self.choice()?;
        while self.eat(",") {
            value = self.choice()?;
        }
        Ok(value)
    }

    fn choice(&mut self) -> Result<i64, String> {
        let test = self.binary(1)?;
        if !self.eat("?") {
            return Ok(test);
        }
        let yes = self.unless(test == 0, Self::comma)?;
        if !self.eat(":") {
            return Err(self.wrong());
        }
        let no = self.unless(test != 0, Self::choice)?;
        Ok(if test != 0 { yes } else { no })
    }

    fn binary(&mut self, weakest: u8) -> Result<i64, String> {
        let mut left = self.unary()?;
        loop {
            let next = self.peek();
            let Some((operator, level)) = BINARY.into_iter().find(|(operator, _)| next.starts_with(operator)) else { return Ok(left) };
            // `**` alone goes from right to left.
            if level < weakest || self.assigning().is_some() {
                return Ok(left);
            }
            self.eat(operator);
            let skipped = (operator == "&&" && left == 0) || (operator == "||" && left != 0);
            let right = self.unless(skipped, |sum| sum.binary(if operator == "**" { level } else { level + 1 }))?;
            left = if self.skipped || skipped { (operator == "||") as i64 } else { apply(operator, left, right).map_err(|what| self.error(what))? };
        }
    }

    fn unary(&mut self) -> Result<i64, String> {
        // Whatever a sum holds, one of these is in it.
        if !stack::has_room() {
            return Err(self.error("a sum too deep"));
        }
        for (operator, step) in [("++", 1), ("--", -1)] {
            let after = self.peek().strip_prefix(operator).map(str::trim_start);
            if after.is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')) {
                self.eat(operator);
                let (name, key) = self.name()?;
                let value = self.value(&name, &key)?.wrapping_add(step);
                return self.assign(&name, key, value);
            }
        }
        if self.eat("-") {
            return Ok(self.unary()?.wrapping_neg());
        }
        if self.eat("+") {
            return self.unary();
        }
        if self.eat("!") {
            return Ok((self.unary()? == 0) as i64);
        }
        if self.eat("~") {
            return Ok(!self.unary()?);
        }
        if self.eat("(") {
            let value = self.comma()?;
            return if self.eat(")") { Ok(value) } else { Err(self.wrong()) };
        }
        match self.peek().chars().next() {
            Some(c) if c.is_ascii_digit() => self.number(),
            Some(c) if c.is_ascii_alphabetic() || c == '_' => self.variable(),
            _ => Err(self.wrong()),
        }
    }

    fn take(&mut self, belongs: impl Fn(char) -> bool) -> &'a str {
        let rest = self.peek();
        let (taken, rest) = rest.split_at(rest.find(|c| !belongs(c)).unwrap_or(rest.len()));
        self.rest = rest;
        taken
    }

    /// `12`, `0x1f`, `017`, `2#101`
    fn number(&mut self) -> Result<i64, String> {
        let text = self.take(|c| c.is_ascii_alphanumeric() || c == '#' || c == '_');
        let (digits, base) = match (text.split_once('#'), text.strip_prefix("0x").or(text.strip_prefix("0X"))) {
            (Some((base, digits)), _) => (digits, base.parse().ok().filter(|base| (2..=36).contains(base))),
            (_, Some(digits)) => (digits, Some(16)),
            _ if text.starts_with('0') => (text, Some(8)),
            _ => (text, Some(10)),
        };
        let digit = |value: i64, c: char| Some(value.wrapping_mul(base? as i64).wrapping_add(c.to_digit(base?)? as i64));
        digits.chars().try_fold(0, digit).filter(|_| !digits.is_empty()).ok_or_else(|| self.error(&format!("{text} is not a number")))
    }

    /// `x`, or `x[i]` with where that is.
    fn name(&mut self) -> Result<(Cow<'a, str>, Option<Key>), String> {
        let name = self.take(|c| c.is_ascii_alphanumeric() || c == '_');
        let has_index = is_name(name) && self.rest.starts_with('[');
        let (name, element) = self.shell.meant(name)?;
        if !has_index {
            return Ok((name, element));
        }
        self.eat("[");
        let key = if self.shell.variables.get(name.as_ref()).is_some_and(|variable| variable.named) {
            let (key, rest) = self.rest.split_at(self.rest.find(']').unwrap_or(self.rest.len()));
            self.rest = rest;
            let unquoted = ['"', '\''].into_iter().find_map(|quote| key.strip_prefix(quote)?.strip_suffix(quote));
            Key::Name(unquoted.unwrap_or(key).into())
        } else {
            let index = self.comma()?;
            self.shell.place(&name, index)
        };
        if self.eat("]") { Ok((name, Some(key))) } else { Err(self.wrong()) }
    }

    fn assigning(&mut self) -> Option<&'static str> {
        let rest = self.peek();
        ASSIGNING.into_iter().find(|operator| rest.starts_with(operator)).filter(|_| !rest.starts_with("=="))
    }

    fn variable(&mut self) -> Result<i64, String> {
        let (name, key) = self.name()?;
        if let Some(operator) = self.assigning() {
            self.eat(operator);
            let right = self.choice()?;
            let value = match operator.trim_end_matches('=') {
                "" => right,
                _ if self.skipped => 0,
                operator => apply(operator, self.value(&name, &key)?, right).map_err(|what| self.error(what))?,
            };
            return self.assign(&name, key, value);
        }
        let value = self.value(&name, &key)?;
        for (operator, step) in [("++", 1), ("--", -1)] {
            if self.eat(operator) {
                self.assign(&name, key, value.wrapping_add(step))?;
                break;
            }
        }
        Ok(value)
    }

    fn value(&mut self, name: &str, key: &Option<Key>) -> Result<i64, String> {
        if self.skipped {
            return Ok(0);
        }
        if self.depth == DEEPEST {
            return Err(self.error(&format!("{name} stands for itself")));
        }
        match self.shell.element(name, key.as_ref()) {
            Some(value) => nested(&value, self.shell, self.depth + 1),
            None if self.shell.options.nounset => Err(self.shell.unbound(name)),
            None => Ok(0),
        }
    }

    fn assign(&mut self, name: &str, key: Option<Key>, value: i64) -> Result<i64, String> {
        if !self.skipped {
            self.shell.assign(name, key, value.to_string())?;
        }
        Ok(value)
    }
}

fn apply(operator: &str, left: i64, right: i64) -> Result<i64, &'static str> {
    Ok(match operator {
        "||" => (left != 0 || right != 0) as i64,
        "&&" => (left != 0 && right != 0) as i64,
        "|" => left | right,
        "^" => left ^ right,
        "&" => left & right,
        "==" => (left == right) as i64,
        "!=" => (left != right) as i64,
        "<=" => (left <= right) as i64,
        ">=" => (left >= right) as i64,
        "<" => (left < right) as i64,
        ">" => (left > right) as i64,
        "<<" => left.wrapping_shl(right as u32),
        ">>" => left.wrapping_shr(right as u32),
        "+" => left.wrapping_add(right),
        "-" => left.wrapping_sub(right),
        "*" => left.wrapping_mul(right),
        "/" | "%" if right == 0 => return Err("division by zero"),
        "/" => left.wrapping_div(right),
        "%" => left.wrapping_rem(right),
        _ if right < 0 => return Err("an exponent below zero"),
        _ => {
            let (mut power, mut base, mut exponent) = (1i64, left, right);
            while exponent > 0 {
                if exponent & 1 == 1 {
                    power = power.wrapping_mul(base);
                }
                base = base.wrapping_mul(base);
                exponent >>= 1;
            }
            power
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{folder, shell};

    #[test]
    fn values() {
        let mut shell = shell(&folder("sums"));
        for (text, value) in [
            ("", 0),
            ("1 + 2*3 - 4/2", 5),
            ("-2**2 + 2**3**2", 516),
            ("-7/2 * 10 + -7%3", -31),
            ("(1+2)*3 == 9 && !0", 1),
            ("1<<3|1 ^ 3 & 2", 11),
            ("010 + 0x1F + 2#101 + 36#z", 79),
            ("5 > 3 ? 1 ? 7 : 8 : 9", 7),
            ("x = 5, y = x += 2, y * x", 49),
            ("x++ + ++x, x", 9),
            ("x-- - --x", 2),
            ("- -3 - -1", 4),
            ("9223372036854775807 + 1", i64::MIN),
            ("(-9223372036854775807 - 1) / -1", i64::MIN),
            ("3**41", -420491770248316829),
            ("0 && (z = 9), 1 || (z = 9), 1 ? 2 : (z = 9), z", 0),
            ("0 && 1/0 || 1", 1),
            ("a[1] = 4, a[1+1] = 5, a[1] + a[2]", 9),
            ("\"3\" + 2", 5),
            ("5 & 3 <= 3, 7 >= 7 < 2", 1),
        ] {
            assert_eq!(evaluate(text, &mut shell), Ok(value), "{text}");
        }
        shell.set("s", "1 + 1".into());
        assert_eq!(evaluate("s * 2", &mut shell), Ok(4));
    }

    #[test]
    fn mistakes() {
        let mut shell = shell(&folder("mistakes"));
        shell.set("me", "me + 1".into());
        for (text, error) in [
            ("1/0", "1/0: division by zero"),
            ("5 % (1-1)", "5 % (1-1): division by zero"),
            ("2**-1", "2**-1: an exponent below zero"),
            ("1 +", "1 +: the sum is not complete"),
            ("1 2", "1 2: unexpected 2"),
            ("08", "08: 08 is not a number"),
            ("(1", "(1: the sum is not complete"),
            ("1 ? 2", "1 ? 2: the sum is not complete"),
            ("1.5", "1.5: unexpected .5"),
            ("me", "me + 1: me stands for itself"),
        ] {
            assert_eq!(evaluate(text, &mut shell), Err(error.into()), "{text}");
        }
    }
}
