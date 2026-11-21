//! The digits a misread glyph may stand for, where recognition printed it.

/// Where a misread digit is read, which says how far a mark may stand for one: quote marks stand for "1" only in a note's
/// label at a line's opening ("'2" for "12"), and the loose shapes ("t", "n", "A", "T", "?") only where an expected value
/// confirms them (a note pairing's gap or residue).
#[derive(Clone, Copy, Default)]
pub struct DigitReading {
    pub quotes: bool,
    pub loose: bool,
}

/// The digits recognition may have printed `c` for: a digit, superscript or not, is itself; a glyph it confuses with a
/// digit stands for each digit it may be (an "S" is a 5 or an 8); anything else stands for none.
pub fn misread_digits(c: char, reading: DigitReading) -> Vec<char> {
    if let Some(digit) = legal_structure_model::normalize_decimal_digit(c) {
        return vec![digit];
    }
    match c {
        'I' | 'l' | '|' | 'i' | '!' | 'í' => vec!['1'],
        '\'' | '\u{2019}' | '`' if reading.quotes => vec!['1'],
        'O' | 'o' | '\u{b0}' | 'º' | 'ð' | 'D' | 'Q' => vec!['0'],
        'J' | 'j' => vec!['3'],
        'S' | 's' => vec!['5', '8'],
        'B' => vec!['8'],
        'G' | 'b' => vec!['6'],
        'Z' | 'z' => vec!['2'],
        'g' | 'q' => vec!['9'],
        't' if reading.loose => vec!['1'],
        'A' if reading.loose => vec!['4'],
        'T' | '?' | 'n' if reading.loose => vec!['7'],
        _ => Vec::new(),
    }
}
