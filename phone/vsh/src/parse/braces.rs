//! `{a,b}` and `{1..9}`: one word as it is written becomes several.

use crate::parse::{Error, Part, Word, push};
use crate::stack;

/// More words than this are a mistake that would take all memory.
const MOST: usize = 1 << 18;

/// A word in pieces: characters, and parts that no brace looks into.
#[derive(Clone)]
enum Piece {
    Character(char, bool),
    Whole(Part),
}

pub fn expand(word: Word) -> Result<Vec<Word>, Error> {
    if !word.0.iter().any(|part| matches!(part, Part::Text { text, quoted: false } if text.contains('{'))) {
        return Ok(vec![word]);
    }
    let mut pieces = Vec::new();
    for part in word.0 {
        match part {
            Part::Text { text, quoted } if !text.is_empty() => pieces.extend(text.chars().map(|c| Piece::Character(c, quoted))),
            part => pieces.push(Piece::Whole(part)),
        }
    }
    let join = |pieces: Vec<Piece>| {
        let mut word = Word::default();
        for piece in pieces {
            match piece {
                Piece::Character(c, quoted) => push(&mut word, c, quoted),
                Piece::Whole(part) => word.0.push(part),
            }
        }
        word
    };
    Ok(alternatives(&pieces)?.into_iter().map(join).collect())
}

fn alternatives(pieces: &[Piece]) -> Result<Vec<Vec<Piece>>, Error> {
    if !stack::has_room() {
        return Err(too_many());
    }
    let is = |at: usize, wanted: char| matches!(pieces[at], Piece::Character(c, false) if c == wanted);
    for open in (0..pieces.len()).filter(|&at| is(at, '{')) {
        let (mut depth, mut edges) = (0, vec![open]);
        let close = (open..pieces.len()).find(|&at| {
            depth += is(at, '{') as i32 - is(at, '}') as i32;
            if depth == 1 && is(at, ',') {
                edges.push(at);
            }
            depth == 0
        });
        let Some(close) = close else { continue };
        let inside = if edges.len() > 1 {
            edges.push(close);
            let mut inside = Vec::new();
            for edge in edges.windows(2) {
                inside.extend(alternatives(&pieces[edge[0] + 1..edge[1]])?);
            }
            inside
        } else {
            let Some(inside) = sequence(&pieces[open + 1..close])? else { continue };
            inside
        };
        let after = alternatives(&pieces[close + 1..])?;
        if inside.len() * after.len() > MOST {
            return Err(too_many());
        }
        let join = |inside: &Vec<Piece>, after: &Vec<Piece>| [&pieces[..open], inside, after].concat();
        return Ok(inside.iter().flat_map(|inside| after.iter().map(move |after| join(inside, after))).collect());
    }
    Ok(vec![pieces.to_vec()])
}

fn too_many() -> Error {
    Error::Syntax("{ } makes too many words".into())
}

/// `1..9`, `01..10..2`, `a..e`
fn sequence(pieces: &[Piece]) -> Result<Option<Vec<Vec<Piece>>>, Error> {
    let text: Option<String> = pieces.iter().map(|piece| if let Piece::Character(c, false) = piece { Some(*c) } else { None }).collect();
    let text = text.unwrap_or_default();
    let ends: Vec<&str> = text.split("..").collect();
    let (first, last, step) = match ends[..] {
        [first, last] => (first, last, Some(1)),
        [first, last, step] => (first, last, step.parse::<i64>().ok()),
        _ => return Ok(None),
    };
    let letter = |text: &str| text.chars().next().filter(|c| c.is_ascii_alphabetic() && text.len() == 1).map(|c| c as i64);
    let (numbers, letters) = ((first.parse().ok(), last.parse().ok()), (letter(first), letter(last)));
    let is_letter = letters.0.is_some();
    let ((Some(from), Some(to)), Some(step)) = (if is_letter { letters } else { numbers }, step) else { return Ok(None) };
    let step = step.unsigned_abs().max(1);
    let count = i64::abs_diff(from, to) / step;
    if count >= MOST as u64 {
        return Err(too_many());
    }
    // `{01..10}`: as wide as the wider end.
    let padded = [first, last].iter().any(|end| end.trim_start_matches('-').starts_with('0') && end.trim_start_matches('-').len() > 1);
    let width = if padded { first.len().max(last.len()) } else { 0 };
    let value = |i: u64| {
        let away = (i * step) as i64;
        let value = if from <= to { from + away } else { from - away };
        let text = if is_letter { (value as u8 as char).to_string() } else { format!("{value:0width$}") };
        text.chars().map(|c| Piece::Character(c, true)).collect()
    };
    Ok(Some((0..=count).map(value).collect()))
}

#[cfg(test)]
mod tests {
    use crate::testing::{folder, run_in, shell};

    #[test]
    fn words_with_braces() {
        let mut shell = shell(&folder("braces"));
        for (words, expected) in [
            ("{a,b}{1..3}", "a1 a2 a3 b1 b2 b3"),
            ("{3..1} {01..10..3} {a..e..2} {-2..1}", "3 2 1 01 04 07 10 a c e -2 -1 0 1"),
            ("x{,y} {{a,b},c} a{b,c}d{e,f}", "x xy a b c abde abdf acde acdf"),
            ("{a} {a,b {1..} {} \"{a,b}\" \\{a,b} {a..3}", "{a} {a,b {1..} {} {a,b} {a,b} {a..3}"),
            ("{a,\"b c\"} {$HOME,x}/y {1..$#}", "a b c HOME/y x/y {1..0}"),
        ] {
            let out = run_in(&mut shell, &format!("HOME=HOME; echo {words}")).1;
            assert_eq!(out.trim_end(), expected, "{words}");
        }
        assert_eq!(run_in(&mut shell, "echo {1..999999999}"), (2, "".into(), "{ } makes too many words\n".into()));
        assert_eq!(run_in(&mut shell, "echo {1..1000}{1..1000}").0, 2);
    }
}
