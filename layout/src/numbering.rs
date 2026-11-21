//! The enumerator grammar: how a list or provision marker ("(a)", "iv)", "12.", "2.3", "•") counts, read one way by
//! every reader of numbered text, the structure engine's and the PDF parser's alike.

use crate::{roman_value, NumberingMarker};

/// The glyphs that open a list item, Symbol and Wingdings bullets among them (a symbol font's
/// text extracts to private-use code points: U+F0B7 is Symbol's bullet).
pub const BULLETS: &[char] = &[
    '\u{2022}', '\u{25cf}', '\u{25aa}', '\u{25e6}', '\u{2023}', '\u{2043}', '\u{25a0}', '\u{25a1}',
    '\u{25cb}', '\u{27a2}', '\u{2713}', '\u{00b7}', '\u{f0b7}', '\u{f0a7}', '\u{f0d8}', '\u{2013}',
    '\u{2014}', '-', '*', '\u{25ba}',
];

pub fn inserted_letter_token(token: &str) -> Option<(&str, &str)> {
    let (letter, suffix) = token.split_once('.')?;
    (letter.len() == 1
        && letter.as_bytes()[0].is_ascii_alphabetic()
        && !suffix.is_empty()
        && suffix.bytes().all(|byte| byte.is_ascii_digit()))
    .then_some((letter, suffix))
}

/// How an enumerator counts: in digits ("12"), in dotted digits by their parts ("2.3" counts 3 in its second part), in
/// letters ("b", or a letter doubled past "z": "aa" is 27), or in roman numerals ("iv"), each of either case.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Count {
    Decimal,
    Dotted(usize),
    Letter { upper: bool },
    Roman { upper: bool },
}

/// The counts an enumerator's token (its brackets and stop off) reads as, each with its value: the one enumerator
/// grammar every reader of "(a)", "iv)", "12." and "2.3" reads. A token of letters may read both as letters and as a
/// numeral ("i", "v", "C", "ii", "xx"), its letters' reading first; which a reader takes, and how far it counts a
/// numeral, is that reader's. A numeral's case is any capital's in it ("Iv" is IV).
pub fn counts(token: &str) -> Vec<(Count, u32)> {
    let digits = |part: &str| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());
    if digits(token) {
        return token.parse().map(|value| vec![(Count::Decimal, value)]).unwrap_or_default();
    }
    let parts = token.split('.').collect::<Vec<_>>();
    if parts.len() > 1 && parts.iter().all(|part| digits(part)) {
        return parts[parts.len() - 1].parse().map(|value| vec![(Count::Dotted(parts.len()), value)]).unwrap_or_default();
    }
    let upper = token.bytes().any(|byte| byte.is_ascii_uppercase());
    let letter = match token.as_bytes() {
        [one] if one.is_ascii_alphabetic() => Some(u32::from(one.to_ascii_lowercase() - b'a' + 1)),
        [left, right] if left.is_ascii_alphabetic() && left.eq_ignore_ascii_case(right) => {
            Some(26 + u32::from(left.to_ascii_lowercase() - b'a' + 1))
        }
        _ => None,
    };
    letter
        .map(|value| (Count::Letter { upper }, value))
        .into_iter()
        .chain(roman_value(&token.to_ascii_lowercase()).map(|value| (Count::Roman { upper }, value)))
        .collect()
}

/// How a marker counts: its brackets, and whether it counts in digits, dotted digits, letters or
/// roman numerals of either case, or is a bullet.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Family {
    pub wrap: &'static str,
    pub count: &'static str,
}

/// A marker's family and the value it counts, read whole: "(a)", "1.", "iv)", "[12]", "2.3", "•".
/// A single letter that is also a roman numeral reads as a letter when `letter` says the letters
/// of its brackets stand open at the letter before it.
pub fn marker_family(
    marker: &str,
    letter: impl Fn(Family, u32, bool) -> bool,
) -> Option<(Family, u32)> {
    let text = marker.trim();
    if text.chars().count() == 1 && (text == "o" || text.chars().all(|c| BULLETS.contains(&c))) {
        return Some((
            Family {
                wrap: "•",
                count: "bullet",
            },
            1,
        ));
    }
    let (wrap, inner) =
        if let Some(inner) = text.strip_prefix('(').and_then(|t| t.strip_suffix(')')) {
            ("()", inner)
        } else if let Some(inner) = text.strip_prefix('[').and_then(|t| t.strip_suffix(']')) {
            ("[]", inner)
        } else if let Some(inner) = text.strip_suffix(')') {
            (")", inner)
        } else if let Some(inner) = text.strip_suffix('.') {
            (".", inner)
        } else {
            ("", text)
        };
    let insertion = inserted_letter_token(inner.trim());
    // An inserted letter retains its base counter's outline level; its label keeps the suffix.
    let inner = insertion.map_or(inner.trim(), |(letter, _)| letter);
    if inner.is_empty() || inner.chars().count() > 12 {
        return None;
    }
    // The enumerator grammar's readings (`counts`); of a token that is a letter and a numeral, the numeral,
    // unless it is one letter `letter` says continues its letters. (A marker's numeral counts below 90.)
    let readings = counts(inner);
    let read = |count: Count, value: u32| {
        let count = match count {
            Count::Decimal => "1",
            Count::Dotted(2) => "1.1",
            Count::Dotted(3) => "1.1.1",
            Count::Dotted(_) => "1.1.1.1",
            Count::Letter { upper } => if upper { "A" } else { "a" },
            Count::Roman { upper } => if upper { "I" } else { "i" },
        };
        (Family { wrap, count }, value)
    };
    let letters = readings.iter().copied().find(|(count, _)| matches!(count, Count::Letter { .. }));
    let numeral = readings.iter().copied().find(|(count, value)| matches!(count, Count::Roman { .. }) && *value < 90);
    if let Some((count, value)) = numeral {
        if let Some((alpha, value)) = letters.filter(|_| inner.chars().count() == 1).map(|(count, value)| read(count, value)) {
            if letter(alpha, value, insertion.is_some()) {
                return Some((alpha, value));
            }
        }
        return Some(read(count, value));
    }
    readings.into_iter().find(|(count, _)| !matches!(count, Count::Roman { .. })).map(|(count, value)| read(count, value))
}

pub fn numbering_marker(marker: &str, previous: Option<&NumberingMarker>) -> Option<NumberingMarker> {
    let (family, ordinal) = marker_family(marker, |family, ordinal, inserted| {
        previous.is_some_and(|previous| {
            previous.family == format!("{}:{}", family.wrap, family.count)
                && (previous.ordinal.checked_add(1) == Some(ordinal)
                    || inserted && previous.ordinal == ordinal)
        })
    })?;
    let mut components = marker
        .trim()
        .trim_matches(|c: char| !c.is_ascii_alphanumeric())
        .split('.')
        .map(str::parse::<u32>)
        .collect::<Result<Vec<_>, _>>()
        .unwrap_or_default();
    components.pop();
    Some(NumberingMarker {
        family: format!("{}:{}", family.wrap, family.count),
        ordinal,
        prefix: components,
    })
}
