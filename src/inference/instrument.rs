//! An instrument's enumerated grammar.

use legal_structure_model::ScalarRange;
use legal_structure_model::document::{provision_mark, Derivation, NodeKind, StructureNode};
use legal_structure_model::layout::roman_value;
use legal_structure_model::text::{utf16_len, ScalarText};
use crate::ENGINE_ORIGIN;
use super::{leading_ascii_space, lines, Line};
use super::headings::heading_enumerator;
pub(crate) use legal_structure_model::layout::numbering::{counts, inserted_letter_token, Count, BULLETS};
use super::sections::{compare_labels, statute_spine_from_lines};

/// An open level of a provision's enumerators: its family, the value last read in it, and the label and id of the
/// provision that value opened.
pub(super) struct EnumFrame {
    family: u8,
    value: String,
    label: String,
    id: String,
}

/// A subprovision's marker: its token, where its line opens, where the printed "(token)" opens, and where its words open.
pub(super) struct ChildMark<'a> {
    token: &'a str,
    start: usize,
    marker: usize,
    content_start: usize,
}

/// A provision the grammar reads, open to the text's end until the next at its depth or above closes it: its kind as
/// its marker reads ("section", "part", "schedule", ...), its label as printed, where its words open, its parent's id,
/// and the diagnostic its reading raises, if any. Its id is its place and start until `derive` numbers it: a label
/// printed twice ("2(a)" in a section and in its schedule) is told apart by it.
pub(super) fn grammar_section(start: usize, kind: &str, label: String, parent: Option<String>, content_start: usize, diagnostic: Option<&str>) -> StructureNode {
    let id = format!("{}{label}:{start}", provision_mark(Some(kind)));
    let mut node = StructureNode::new(id, NodeKind::Section, ScalarRange { start, end: usize::MAX }, ENGINE_ORIGIN, Derivation::Heuristic, parent);
    node.label = Some(label);
    node.locator_kind = Some(kind.to_owned());
    node.content_start = Some(content_start);
    if let Some(code) = diagnostic {
        node.properties.insert("diagnostic".to_owned(), code.to_owned());
    }
    node
}

/// A provision open for what the grammar reads under it: its kind, its label, its depth and its id.
pub(super) struct OpenSection {
    kind: &'static str,
    label: String,
    depth: usize,
    id: String,
}

#[derive(Default)]
pub(super) struct StructureState {
    nodes: Vec<(StructureNode, usize)>,
    /// The open container's id (an article's, part's or division's), its provisions' parent.
    container: Option<String>,
    section: Option<OpenSection>,
    stack: Vec<EnumFrame>,
}

pub(crate) fn enum_increment(family: u8, prior: &str, value: &str) -> bool {
    if let (Ok(prior), Ok(value)) = (prior.parse::<u32>(), value.parse::<u32>()) {
        return prior.checked_add(1) == Some(value);
    }
    if family == 0 {
        return compare_labels(value, prior, true).is_gt();
    }
    let base = |value: &str| {
        value
            .split('.')
            .next()
            .unwrap()
            .parse::<u32>()
            .expect("enumerator readings have a numeric base")
    };
    let (before, after) = (base(prior), base(value));
    (before == after && compare_child_values(value, prior).is_gt())
        || before.checked_add(1) == Some(after)
}

pub(crate) fn enum_readings(token: &str) -> [Option<(u8, String)>; 2] {
    if let Some((letter, suffix)) = inserted_letter_token(token) {
        return enum_readings(letter)
            .map(|reading| reading.map(|(family, value)| (family, format!("{value}.{suffix}"))));
    }
    let counts = counts(token);
    if counts.iter().any(|(count, _)| matches!(count, Count::Decimal | Count::Dotted(_))) {
        return [Some((0, token.to_owned())), None];
    }
    let alpha = counts.iter().find_map(|&(count, value)| match count {
        Count::Letter { upper } => Some((if upper { 3 } else { 1 }, value)),
        _ => None,
    });
    let roman = counts.iter().find_map(|&(count, value)| match count {
        Count::Roman { upper } => Some((if upper { 4 } else { 2 }, value)),
        _ => None,
    });
    if token.len() > 1 {
        [
            roman
                .filter(|(_, value)| *value <= 50)
                .or(alpha)
                .or(roman)
                .map(|(family, value)| (family, value.to_string())),
            None,
        ]
    } else {
        [alpha, roman].map(|reading| reading.map(|(family, value)| (family, value.to_string())))
    }
}

/// A bullet glyph standing as a whole token ("•", "-").
fn bullet(token: &str) -> bool {
    let mut glyphs = token.chars();
    glyphs.next().is_some_and(|glyph| BULLETS.contains(&glyph)) && glyphs.next().is_none()
}

/// An enumerator's readings: its family as the instrument grammar reads it (a letter that is
/// also a numeral has both), whether it is parenthesized, and its value.
fn readings(token: &str) -> Option<Vec<((u8, bool), String)>> {
    if bullet(token) {
        return Some(vec![((u8::MAX, false), "1".to_owned())]);
    }
    let (inner, wrapped) = match token.strip_prefix('(') {
        Some(rest) => (rest.strip_suffix(')')?, true),
        None => (token.strip_suffix(['.', ')'])?, false),
    };
    let readings = enum_readings(inner)
        .into_iter()
        .flatten()
        .filter_map(|(family, value)| {
            let value = if family == 0 {
                value.parse::<u32>().ok()?.to_string()
            } else {
                value
            };
            Some(((family, wrapped), value))
        })
        .collect::<Vec<_>>();
    (!readings.is_empty()).then_some(readings)
}

/// The open levels of a hierarchy of enumerators, outermost first: each one's family (the
/// instrument grammar's reading of the enumerator, and whether it is parenthesized) and the
/// value last read in it.
#[derive(Default)]
pub(crate) struct Levels(Vec<((u8, bool), String)>);

impl Levels {
    /// The depth an enumerator opens at, from 0, opening or closing levels to it. Of a letter
    /// that is also a numeral ("i", "v", "C") the reading taken continues an open level, or else
    /// starts one at its first value ("i" is 1, not the ninth letter).
    pub(crate) fn read(&mut self, token: &str) -> Option<usize> {
        let readings = readings(token)?;
        let mut continuing = readings.iter().filter(|reading| self.continued(reading));
        let inserted =
            inserted_letter_token(token.trim_start_matches('(').trim_end_matches(['.', ')']))
                .is_some();
        let continued = if inserted {
            continuing.max_by_key(|(family, _)| self.0.iter().rposition(|(open, _)| open == family))
        } else {
            continuing.next()
        };
        let (family, value) = continued
            .or_else(|| readings.iter().find(|(_, value)| value == "1"))
            .or_else(|| {
                readings
                    .iter()
                    .find(|(family, _)| self.0.iter().any(|(open, _)| open == family))
            })
            .or(readings.first())
            .cloned()?;
        Some(self.open(family, value))
    }

    /// Whether an enumerator goes on with an open level: "2." after "1.".
    pub(crate) fn continues(&self, token: &str) -> bool {
        readings(token)
            .is_some_and(|readings| readings.iter().any(|reading| self.continued(reading)))
    }

    /// Whether an enumerator opens a list at its first value ("1.", "(a)", "•").
    pub(crate) fn opens(token: &str) -> bool {
        readings(token).is_some_and(|readings| readings.iter().any(|(_, value)| value == "1"))
    }

    /// Whether an enumerator opens a level none open holds: "(1)" under "A.".
    pub(crate) fn nests(&self, token: &str) -> bool {
        readings(token).is_some_and(|readings| readings.iter().any(|(family, value)| value == "1" && !self.0.iter().any(|(open, _)| open == family)))
    }

    fn continued(&self, (family, value): &((u8, bool), String)) -> bool {
        self.0.iter().any(|(open, last)| {
            open == family && (family.0 == u8::MAX || enum_increment(family.0, last, value))
        })
    }

    fn open(&mut self, family: (u8, bool), value: String) -> usize {
        match self.0.iter().position(|(open, _)| *open == family) {
            Some(at) => {
                self.0.truncate(at + 1);
                self.0[at].1 = value;
                at
            }
            None => {
                self.0.push((family, value));
                self.0.len() - 1
            }
        }
    }
}

/// A line's leading enumerator and the words after it, where it opens with one.
pub(crate) fn enumerated(line: &str) -> Option<(&str, &str)> {
    let (token, rest) = line.split_once(char::is_whitespace)?;
    let rest = rest.trim_start();
    (!rest.is_empty()
        && (token.starts_with('(') && token.ends_with(')') && token.len() <= 7
            || heading_enumerator(token)
            || token.ends_with(['.', ')'])
                && inserted_letter_token(
                    token.trim_start_matches('(').trim_end_matches(['.', ')']),
                )
                .is_some()
            || bullet(token)))
    .then_some((token, rest))
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(super) enum InstrumentMarkerKind {
    Parenthesized,
    Tail,
    Dot,
}

/// An item's marker at the start of `value`: a bracketed number, letter or numeral ("(a)", "(12)",
/// "(iv)"), or a letter or numeral before a stop or bracket ("a.", "iv)"). A capital letter alone
/// ("A." of a contract's recitals) is one too: the runs that read markers take only a count of them,
/// so a name's initial ("J. Smith") numbers nothing.
pub(super) fn any_instrument_marker(value: &str) -> Option<(&str, usize, InstrumentMarkerKind)> {
    let capital = |token: &str| token.len() == 1 && token.bytes().all(|byte| byte.is_ascii_uppercase());
    if !value
        .as_bytes()
        .first()
        .is_some_and(|byte| *byte == b'(' || byte.is_ascii_alphabetic())
    {
        return None;
    }
    let valid_letters = |token: &str, upper: bool| {
        let token = inserted_letter_token(token).map_or(token, |(letter, _)| letter);
        let bytes = token.as_bytes();
        let case = |byte: &u8| {
            if upper {
                byte.is_ascii_uppercase()
            } else {
                byte.is_ascii_lowercase()
            }
        };
        (1..=2).contains(&bytes.len()) && bytes.iter().all(case)
            || (1..=6).contains(&bytes.len())
                && bytes.iter().all(|byte| {
                    matches!(
                        byte.to_ascii_lowercase(),
                        b'i' | b'v' | b'x' | b'l' | b'c' | b'd' | b'm'
                    )
                })
                && bytes.iter().all(case)
    };
    let valid_numeric = |token: &str| {
        let mut parts = token.split('.');
        let valid = |part: &str| {
            (1..=3).contains(&part.len()) && part.bytes().all(|byte| byte.is_ascii_digit())
        };
        parts.next().is_some_and(valid) && parts.next().is_none_or(valid) && parts.next().is_none()
    };
    if let Some(rest) = value.strip_prefix('(') {
        let close = rest.find(')')?;
        let token = &rest[..close];
        if !valid_numeric(token) && !valid_letters(token, false) && !valid_letters(token, true) {
            return None;
        }
        let after = &rest[close + 1..];
        return Some((
            token,
            close + 2 + leading_ascii_space(after),
            InstrumentMarkerKind::Parenthesized,
        ));
    }
    let delimiter = value.split_whitespace().next()?.rfind([')', '.'])?;
    let token = &value[..delimiter];
    if !valid_letters(token, false) && !capital(token) {
        return None;
    }
    let after = &value[delimiter + 1..];
    let gap = leading_ascii_space(after);
    let content = &after[gap..];
    if gap == 0 || content.chars().next().is_none_or(char::is_whitespace) {
        return None;
    }
    Some((
        token,
        delimiter + 1 + gap,
        if value.as_bytes()[delimiter] == b')' {
            InstrumentMarkerKind::Tail
        } else {
            InstrumentMarkerKind::Dot
        },
    ))
}

pub(super) fn instrument_marker(value: &str, tail: bool, dot: bool) -> Option<(&str, usize)> {
    any_instrument_marker(value).and_then(|(token, at, kind)| match kind {
        InstrumentMarkerKind::Parenthesized => Some((token, at)),
        InstrumentMarkerKind::Tail if tail => Some((token, at)),
        InstrumentMarkerKind::Dot if dot => Some((token, at)),
        _ => None,
    })
}

/// A numbered subsection's marker set with space inside its brackets, as a scan's text layer spaces it ("(  1 )",
/// "( 2)"): its number, and where its words open. None where the brackets hold no space (`instrument_marker` reads it).
pub(super) fn spaced_marker(value: &str) -> Option<(&str, usize)> {
    let found = cached_regex!(SPACED, r"^\(\s*(\d{1,3}(?:\.\d{1,3})?)\s*\)\s*").captures(value)?;
    let whole = found.get(0).unwrap();
    // (Words follow it: a folio printed "(8 )" alone on its line is no subsection.)
    (whole.as_str().trim_end().len() > found[1].len() + 2 && whole.end() < value.trim_end().len())
        .then(|| (found.get(1).unwrap().as_str(), whole.end()))
}

pub(super) fn instrument_space(character: char) -> bool {
    // Instrument grammar historically admits Rust whitespace, including U+0085;
    // it is therefore not the shared ECMAScript whitespace contract.
    character.is_whitespace() || character == '\u{feff}'
}

pub(super) fn legislation_marker(value: &str, followed_by_newline: bool) -> Option<(&str, usize, usize)> {
    let found = cached_regex!(
        MARKER,
        r"^\((\d+(?:\.\d+)?|[A-Za-z](?:\.\d+)?|[ivxlcdmIVXLCDM]+)\)"
    )
    .captures(value)?;
    let whole = found.get(0).unwrap();
    let rest = &value[whole.end()..];
    (rest.chars().next().is_some_and(char::is_whitespace)
        || (rest.is_empty() && followed_by_newline))
        .then(|| {
            (
                found.get(1).unwrap().as_str(),
                whole.end() + leading_ascii_space(rest),
                whole.end() - 1,
            )
        })
}

pub(super) fn compare_child_values(left: &str, right: &str) -> std::cmp::Ordering {
    let (left_head, left_tail) = left.split_once('.').unwrap_or((left, ""));
    let (right_head, right_tail) = right.split_once('.').unwrap_or((right, ""));
    let head = left_head
        .parse::<f64>()
        .unwrap_or_default()
        .partial_cmp(&right_head.parse::<f64>().unwrap_or_default())
        .unwrap_or(std::cmp::Ordering::Equal);
    if !head.is_eq() {
        return head;
    }
    left_tail
        .trim_end_matches('0')
        .cmp(right_tail.trim_end_matches('0'))
}

pub(super) fn admitted_dialects<'a>(
    text: &ScalarText<'_>,
    source: &mut [Line<'a>],
) -> ([bool; 2], Vec<(usize, &'a str, usize, usize)>) {
    let mut live: [[(String, usize); 5]; 2] = Default::default();
    let mut best = [0, 0];
    let mut markers = Vec::new();
    for line in source {
        let trimmed = line.text.trim_start_matches(instrument_space);
        let lead = line.text.len() - trimmed.len();
        line.byte_start += lead;
        line.start = text.utf16_of_byte(line.byte_start);
        line.text = trimmed.trim_end_matches(instrument_space);
        let value = line.text;
        if value.starts_with('(') {
            continue;
        }
        let Some((token, at, kind)) = any_instrument_marker(value) else {
            continue;
        };
        let index = match kind {
            InstrumentMarkerKind::Parenthesized => continue,
            InstrumentMarkerKind::Tail => 0,
            InstrumentMarkerKind::Dot => 1,
        };
        markers.push((line.byte_start, token, at, index));
        for (family, value) in enum_readings(token).into_iter().flatten() {
            let state = &mut live[index][usize::from(family)];
            if value == "1" {
                *state = (value, 1);
            } else if state.1 > 0 && compare_labels(&value, &state.0, true).is_gt() {
                *state = (value, state.1 + 1);
            }
            best[index] = best[index].max(state.1);
        }
    }
    ([best[0] >= 3, best[1] >= 3], markers)
}

impl StructureState {
    /// A subprovision under the frame at `parent` (the open section where none), its marker printed at `marker`: its label
    /// and id, which the frame its value opens takes.
    #[allow(clippy::too_many_arguments)]
    fn emit_child(
        &mut self,
        token: &str,
        start: usize,
        marker: ScalarRange,
        content_start: usize,
        parent: Option<usize>,
        depth: usize,
        code: &'static str,
    ) -> (String, String) {
        let open = self.section.as_ref().unwrap();
        let (parent_label, parent_id) = parent
            .map_or((&open.label, &open.id), |at| (&self.stack[at].label, &self.stack[at].id));
        let label = format!("{parent_label}({token})");
        let mut node = grammar_section(start, open.kind, label.clone(), Some(parent_id.clone()), content_start, Some(code));
        node.marker_range = Some(marker);
        let id = node.id.clone();
        self.nodes.push((node, depth));
        (label, id)
    }

    fn child(&mut self, token: &str, start: usize, content_start: usize) {
        let OpenSection { depth: root_depth, .. } = self.section.as_ref().unwrap();
        let readings = enum_readings(token).map(|reading| {
            reading.map(|(family, value)| {
                let at = self.stack.iter().rposition(|frame| frame.family == family);
                (family, value, at)
            })
        });
        // Ambiguous insertions continue the innermost open counter, as their base marker does.
        let inserted = inserted_letter_token(token).and_then(|_| {
            readings
                .iter()
                .flatten()
                .filter(|(family, value, at)| {
                    at.is_some_and(|index| enum_increment(*family, &self.stack[index].value, value))
                })
                .max_by_key(|(_, _, at)| *at)
                .map(|(family, value, at)| (0, *family, value.as_str(), *at))
        });
        let selected = inserted.or_else(|| {
            (0..4).find_map(|pass| {
                readings.iter().flatten().find_map(|(family, value, at)| {
                    match (pass, *at) {
                        (0, Some(index)) => {
                            enum_increment(*family, &self.stack[index].value, value)
                        }
                        (1, None) => value == "1" && self.stack.len() < 6,
                        (2, Some(index)) => {
                            value == "1"
                                || compare_labels(value, &self.stack[index].value, true).is_gt()
                        }
                        (3, None) => self.stack.len() < 6,
                        _ => false,
                    }
                    .then(|| (pass, *family, value.as_str(), *at))
                })
            })
        });
        let (pass, family, value, at) = selected.unwrap_or((4, 0, "", None));
        let (parent, depth) = if pass == 4 {
            (None, root_depth + 1)
        } else if let Some(index) = at {
            self.stack.truncate(index + 1);
            self.stack[index].value = value.to_owned();
            (index.checked_sub(1), root_depth + index + 1)
        } else {
            let parent = self.stack.len().checked_sub(1);
            let depth = root_depth + self.stack.len() + 1;
            self.stack.push(EnumFrame {
                family,
                value: value.to_owned(),
                label: String::new(),
                id: String::new(),
            });
            (parent, depth)
        };
        let code = match (pass, value) {
            (0, _) => "instrument_ladder_increment",
            (1, _) => "instrument_ladder_level_open",
            (2, "1") => "instrument_ladder_restart",
            (2, _) => "instrument_ladder_forward_jump",
            (3, _) => "instrument_ladder_midcounter_open",
            _ => "instrument_ladder_violation",
        };
        let marker = ScalarRange { start, end: content_start };
        let (label, id) = self.emit_child(token, start, marker, content_start, parent, depth, code);
        if pass < 4 {
            let frame = self.stack.last_mut().unwrap();
            (frame.label, frame.id) = (label, id);
        }
    }

    fn legislation_child(
        &mut self,
        token: &str,
        next: Option<&str>,
        start: usize,
        marker: usize,
        content_start: usize,
    ) {
        let (head, suffix) = token.split_once('.').unwrap_or((token, ""));
        let numeric = token
            .as_bytes()
            .first()
            .is_some_and(|value| value.is_ascii_digit());
        let roman = roman_value(head);
        let upper = head.bytes().any(|byte| byte.is_ascii_uppercase());
        let alpha_level = if upper { 4 } else { 2 };
        let alpha_value = head
            .as_bytes()
            .first()
            .filter(|value| value.is_ascii_alphabetic())
            .map(|value| u32::from(value.to_ascii_lowercase() - b'a' + 1));
        let prior = |family| {
            self.stack
                .iter()
                .find(|frame| frame.family == family)
                .map(|frame| frame.value.as_str())
        };
        let roman_preferred = if head.len() > 1 {
            true
        } else if let Some(value) = roman {
            if prior(3)
                .and_then(|prior| prior.parse::<u32>().ok())
                .is_some_and(|prior| prior + 1 == value)
            {
                true
            } else if alpha_value.is_some_and(|value| {
                prior(alpha_level)
                    .and_then(|prior| prior.parse::<u32>().ok())
                    .is_some_and(|prior| prior + 1 == value)
            }) {
                head.eq_ignore_ascii_case("i")
                    && next.is_some_and(|next| next.eq_ignore_ascii_case("ii"))
            } else {
                !upper && head == "i" && self.stack.iter().any(|frame| frame.family == 2)
            }
        } else {
            false
        };
        let (family, value) = if numeric {
            (1, token.to_owned())
        } else if roman_preferred {
            // A head of several letters that is no roman numeral ("aa") is no marker this ladder reads.
            let Some(roman) = roman else { return };
            (3, roman.to_string())
        } else {
            let Some(alpha) = alpha_value else { return };
            (
                alpha_level,
                if suffix.is_empty() {
                    alpha.to_string()
                } else {
                    format!("{alpha}.{suffix}")
                },
            )
        };
        if prior(family).is_some_and(|prior| !compare_child_values(&value, prior).is_gt()) {
            return;
        }

        self.stack.retain(|frame| frame.family <= family);
        let at = self.stack.iter().position(|frame| frame.family == family);
        let root_depth = self.section.as_ref().unwrap().depth;
        let parent = at
            .and_then(|index| index.checked_sub(1))
            .or_else(|| self.stack.iter().rposition(|frame| frame.family < family));
        if let Some(index) = at {
            self.stack[index].value = value;
        } else {
            self.stack.push(EnumFrame {
                family,
                value,
                label: String::new(),
                id: String::new(),
            });
        }
        let marker = ScalarRange { start: marker, end: marker + utf16_len(token) + 2 };
        let (label, id) = self.emit_child(
            token,
            start,
            marker,
            content_start,
            parent,
            root_depth + usize::from(family),
            "legislation_child",
        );
        let frame = self.stack.iter_mut().find(|frame| frame.family == family).unwrap();
        (frame.label, frame.id) = (label, id);
    }
}

/// What follows a section's number repeated on a subsection: "(2) The ...", "(2) [Repealed]
/// ...", or a run of repealed subsections ("(7) to (10) [Repealed]", "(1.1) and (1.2)
/// [Repealed]"), not a reference wrapped onto the line ("(1)(c) of the Act", "(1) and (2) of").
pub(super) fn repeated_subsection(rest: &str) -> bool {
    fn subsection(value: &str) -> Option<&str> {
        value
            .trim_start_matches([' ', '\t'])
            .strip_prefix('(')
            .and_then(|value| value.split_once(')'))
            .filter(|(token, _)| {
                (1..=6).contains(&token.len())
                    && token.chars().all(|c| c.is_ascii_alphanumeric() || c == '.')
            })
            .map(|(_, text)| text)
            // (A marginal note may run into the number: "50.4(9)Extension of time", or a standalone NB line "178(2)".)
            .filter(|text| text.trim().is_empty() || text.starts_with([' ', '\t']) || text.starts_with(char::is_uppercase))
    }
    subsection(rest).is_some_and(|text| {
        let trimmed = text.trim_start();
        trimmed.is_empty()
            || trimmed.starts_with(|c: char| c.is_uppercase() || "[\u{201c}\"\u{ab}".contains(c))
            || [" to ", " and "]
                .into_iter()
                .filter_map(|joint| text.strip_prefix(joint))
                .filter_map(subsection)
                .any(|text| text.trim_start().starts_with('['))
    })
}

pub(super) fn enumerated_children(
    text: &ScalarText<'_>,
    range: std::ops::Range<usize>,
    kind: &'static str,
    root: &str,
    root_id: &str,
    content_start: usize,
    inline_at_root: bool,
    leading_label: Option<&str>,
) -> Vec<StructureNode> {
    let bytes = text.byte_of_utf16(range.start)..text.byte_of_utf16(range.end);
    let value = &text.value[bytes.clone()];
    let mut markers = Vec::new();
    let leading = leading_label.and_then(|label| {
        let lead = leading_ascii_space(value);
        let rest = value[lead..].strip_prefix(label)?;
        let gap = leading_ascii_space(rest);
        let prefix = lead + label.len() + gap;
        let line = value[prefix..].lines().next().unwrap_or_default();
        let newline = line.len() < value[prefix..].len();
        let (token, content, close) = legislation_marker(line, newline)?;
        Some(ChildMark {
            token,
            start: text.utf16_of_byte(bytes.start + prefix + close),
            marker: text.utf16_of_byte(bytes.start + prefix),
            content_start: text.utf16_of_byte(bytes.start + prefix + content),
        })
    });
    if let Some(marker) = leading {
        markers.push(marker);
    } else {
        let inline = &text.value[text.byte_of_utf16(content_start)..bytes.end];
        let inline_line = inline.lines().next().unwrap_or_default();
        if let Some((token, at, _)) =
            legislation_marker(inline_line, inline_line.len() < inline.len())
        {
            let start = inline_at_root
                .then_some(range.start)
                .unwrap_or(content_start);
            markers.push(ChildMark {
                token,
                start,
                marker: content_start,
                content_start: text.utf16_of_byte(text.byte_of_utf16(content_start) + at),
            });
        }
    }
    let seeded_start = markers.first().map(|marker| marker.start);
    // A section that opens without a numbered subsection has none of its own: its number
    // repeated further on is quoted, as an amendment quotes the text it substitutes.
    let numbered = markers
        .first()
        .is_some_and(|marker| marker.token.starts_with(|c: char| c.is_ascii_digit()));
    let (mut line_byte, mut line_start) = (bytes.start, range.start);
    for raw in value.split_inclusive('\n') {
        let line = raw.strip_suffix('\n').unwrap_or(raw);
        let line = line.strip_suffix('\r').unwrap_or(line);
        let trimmed = line.trim_start_matches(instrument_space);
        // A subsection may repeat its section's number, as Manitoba prints "33(2) The ..." or NB prints "178(2)\n".
        let trimmed = (kind == "section")
            .then(|| trimmed.strip_prefix(root).map(|rest| rest.trim_start_matches([' ', '\t'])))
            .flatten()
            .filter(|rest| numbered && line_start != range.start && repeated_subsection(rest))
            .unwrap_or(trimmed);
        let newline = line_byte + line.len() < bytes.end;
        if let Some((token, at, _)) = legislation_marker(trimmed, newline) {
            if seeded_start != Some(line_start) {
                markers.push(ChildMark {
                    token,
                    start: line_start,
                    marker: text.utf16_of_byte(line_byte + line.len() - trimmed.len()),
                    content_start: text.utf16_of_byte(line_byte + line.len() - trimmed.len() + at),
                });
            }
        }
        line_byte += raw.len();
        line_start += utf16_len(raw);
    }
    if markers.is_empty() {
        return Vec::new();
    }
    markers.sort_by_key(|marker| marker.start);
    let mut state = StructureState {
        section: Some(OpenSection { kind, label: root.to_owned(), depth: 0, id: root_id.to_owned() }),
        ..Default::default()
    };
    for index in 0..markers.len() {
        let marker = &markers[index];
        state.legislation_child(
            marker.token,
            markers.get(index + 1).map(|next| next.token),
            marker.start,
            marker.marker,
            marker.content_start,
        );
    }
    let mut next_marker = 0;
    for (node, _) in &mut state.nodes {
        while markers
            .get(next_marker)
            .is_some_and(|marker| marker.start <= node.range.start)
        {
            next_marker += 1;
        }
        node.range.end = markers
            .get(next_marker)
            .map_or(range.end, |marker| marker.start);
    }
    state.nodes.into_iter().map(|(node, _)| node).collect()
}

pub(super) fn direct_section(value: &str) -> Option<(String, usize)> {
    if !value.starts_with("Section")
        && !value.starts_with("SECTION")
        && !value.as_bytes().first().is_some_and(u8::is_ascii_digit)
    {
        return None;
    }
    let found = cached_regex!(SECTION,
        r#"^(?:(?:Section|SECTION)\s+(\d{1,3}(?:\.\d{1,3})*[A-Za-z]?)[.)]?\s*[—–\-:]?\s*(["'“(A-Z].*|)|(\d{1,3}\.\d{1,3}(?:\.\d{1,3})*)\s+(["'“(A-Z].*)|((?:[0-4]?\d{1,2}|500))[.)]\s+(["'“(A-Z].*)|(\d{1,3}(?:\.\d{1,3}){0,3})[ \t]+(\(\d.*))$"#
    ).captures(value)?;
    let label = [1, 3, 5, 7]
        .into_iter()
        .find(|index| found.get(*index).is_some())?;
    Some((found[label].to_owned(), found.get(label + 1)?.start()))
}

/// A provision a line opens at the top of an instrument's ladder: its kind, its label, where its words open, and whether
/// it contains provisions (an article, a part, a division).
pub(super) fn instrument_top(value: &str, direct: bool) -> Option<(&'static str, String, usize, bool)> {
    let possible_top = value
        .as_bytes()
        .first()
        .is_some_and(|byte| matches!(byte, b'A' | b'P' | b'D' | b'S' | b'E'))
        && [
            "ARTICLE", "Article", "PART", "Part", "DIVISION", "Division", "SCHEDULE", "Schedule",
            "EXHIBIT", "Exhibit", "ANNEX", "Annex", "APPENDIX", "Appendix",
        ]
        .into_iter()
        .any(|word| {
            value
                .strip_prefix(word)
                .and_then(|rest| rest.chars().next())
                .is_some_and(char::is_whitespace)
        });
    if possible_top {
        if let Some(found) = cached_regex!(TOP,
        r"^(?:(ARTICLE|Article|PART|Part|DIVISION|Division)\s+([IVXLCDM]+|\d{1,3})\b\s*[—–\-.:]?\s*(.*)|(SCHEDULE|Schedule|EXHIBIT|Exhibit|ANNEX|Annex|APPENDIX|Appendix)\s+([A-Z0-9][\w.\-]*)\s*[—–\-.:]?\s*(.*))$"
    ).captures(value) {
        let container = found.get(1).is_some();
        let (word, token, rest) = if container { (1, 2, 3) } else { (4, 5, 6) };
        // "Article 40.4.2°" at a line's start is a provision cited by a wrapped sentence.
        if value[found.get(token)?.end()..]
            .strip_prefix('.')
            .is_some_and(|after| after.starts_with(|c: char| c.is_ascii_digit()))
        {
            return None;
        }
        let heading = &found[rest];
        if !container
            && !(heading.is_empty()
                || heading.starts_with(['"', '\'', '“', '('])
                || heading
                    .chars()
                    .next()
                    .is_some_and(|character| character.is_ascii_uppercase()))
        {
            return None;
        }
        let kind = match found[word].to_ascii_lowercase().as_str() {
            "article" => "article",
            "part" => "part",
            "division" => "division",
            "schedule" => "schedule",
            "exhibit" => "exhibit",
            "annex" => "annex",
            _ => "appendix",
        };
        let label = if container {
            found[token].parse().ok()
                .or_else(|| roman_value(&found[token]))?
                .to_string()
        } else {
            found[token].to_ascii_lowercase()
        };
        return Some((kind, label, found.get(rest)?.start(), true));
        }
    }
    direct
        .then_some(value)
        .and_then(direct_section)
        .map(|(label, at)| ("section", label, at, false))
}

/// The provisions an instrument's grammar reads, whether its sections are read from their numbers alone, and whether they
/// are read by its count (`counted_spine`). Read from their numbers alone: the text
/// has no statute's run of sections, or (`instrument`: a PDF its reader knows for an instrument) its numbers alone read
/// more than twice the sections that run does. A few stray marks of an old Act's "13. Section sixty-five ..." are no
/// spine of its hundred sections; a judgment's numbered paragraphs around the sections it quotes are no instrument's.
pub(crate) fn detect_instrument_grammar(
    text: &ScalarText<'_>,
    provider_refinements: bool,
    instrument: bool,
) -> (Vec<StructureNode>, bool, bool) {
    let mut lines = lines(text).collect::<Vec<_>>();
    // TEMP levers (remove before landing): a reading is on only where LEGALPDF_LEVERS names it, so one build reads both
    // ways; unset, the spine stands as it did. "count-spine": an instrument's sections are read by its count
    // (`counted_spine`), in place of the statute's run of one family and of the sparse-spine switch.
    let lever = |name: &str| legal_structure_model::lever(name);
    let rules = super::sections::CountRules { second: lever("count-2"), gaps: lever("count-gaps"), related: lever("count-related"), loose: lever("count-gaps-2"), wide: lever("count-gaps-10"), one_gap: lever("count-gap-one") };
    let counted = if instrument && lever("count-spine") { super::sections::counted_spine(text, &lines, rules) } else { Vec::new() };
    let by_count = !counted.is_empty();
    // "count-roots": a count's section stands at the top of its own ladder, under no Part's, Division's or Schedule's
    // heading (the headings are the outline's). "sub-forms": more of the ways a subsection's marker is set and misread.
    let (roots, sub_forms) = (by_count && lever("count-roots"), by_count && lever("sub-forms"));
    let spine = if by_count { counted } else { statute_spine_from_lines(text, false, &lines, provider_refinements) };
    let sparse_spine = instrument && lever("sparse-spine");
    let direct = !by_count
        && (spine.is_empty()
            || sparse_spine && spine.len() * 2 < lines.iter().filter(|line| direct_section(line.text).is_some()).count());
    let mut spine = spine.into_iter().filter(|_| !direct).collect::<Vec<_>>().into_iter().peekable();
    let (dialects, dialect_markers) = admitted_dialects(text, &mut lines);
    let mut dialect_markers = dialect_markers.into_iter().peekable();
    let mut state = StructureState::default();
    // Whether the open section opened with a numbered subsection; one that did not has none
    // of its own (see enumerated_children).
    let mut numbered = false;
    // The whole number of the open section's last numbered subsection (TEMP lever "sub-forms").
    let mut last_sub = None::<u32>;
    let whole = |token: &str| token[..token.bytes().take_while(u8::is_ascii_digit).count()].parse::<u32>().ok();
    for line in lines.iter().copied() {
        let value = line.text;
        if value.is_empty() {
            continue;
        }
        let dialect_marker = dialect_markers.next_if(|mark| mark.0 == line.byte_start);
        let start = line.start;
        // (A count's mark no line opens on is passed over: it holds up none of the marks after it.)
        while by_count && spine.next_if(|mark| mark.start < start).is_some() {}
        let selected = spine
            .next_if(|mark| mark.start == start)
            .map(|mark| ("section", mark.label.clone(), mark.content_start, false))
            .or_else(|| {
                instrument_top(value, direct).map(|(kind, label, at, container)| {
                    (kind, label, text.utf16_of_byte(line.byte_start + at), container)
                })
            })
            // A subsection repeating the number of the section it is in ("50.4(2) The ...", under "50.4(1) ...") is
            // that section's, read as its marker below, and opens no second section of the number.
            .filter(|(kind, label, _, container)| {
                *container
                    || !(provider_refinements
                        && numbered
                        && *kind == "section"
                        && state.section.as_ref().is_some_and(|open| open.kind == "section" && open.label == *label)
                        && value.strip_prefix(label.as_str()).is_some_and(repeated_subsection))
            });
        if let Some((kind, label, content_start, container)) = selected {
            let nested = !container && state.container.is_some() && !roots;
            let depth = usize::from(nested);
            let parent = nested.then(|| state.container.clone()).flatten();
            let section = grammar_section(start, kind, label.clone(), parent, content_start, None);
            let id = section.id.clone();
            state.nodes.push((section, depth));
            state.stack.clear();
            numbered = false;
            last_sub = None;
            if container {
                state.container = Some(id);
                state.section = None;
            } else {
                state.section = Some(OpenSection { kind, label, depth, id });
                let content_byte = text.byte_of_utf16(content_start);
                let inline = if content_byte <= line.byte_end {
                    &text.value[content_byte..line.byte_end]
                } else {
                    ""
                };
                // (Under `sub_forms`, also a marker with space inside its brackets, "14(  1 )".)
                let spaced = || sub_forms.then(|| spaced_marker(inline)).flatten();
                if let Some((token, at)) = instrument_marker(inline, false, false).or_else(spaced) {
                    // (A count's section opening on "(I)" or "(l)" straight after its number opens on its subsection (1),
                    // as a scan's layer prints the figure.)
                    // (TEMP lever "sub-i-one": "(i)" too, as recognition prints it after a garbled number, "3*|(i)".)
                    let lower_i = token == "i"
                        && legal_structure_model::lever("sub-i-one");
                    let token = if sub_forms && (matches!(token, "I" | "l") || lower_i) { "1" } else { token };
                    numbered = token.starts_with(|c: char| c.is_ascii_digit());
                    last_sub = whole(token).or(last_sub);
                    state.child(token, content_start, text.utf16_of_byte(content_byte + at));
                }
            }
            continue;
        }
        if state.section.is_none() {
            continue;
        }
        let marker = match dialect_marker {
            Some((_, token, at, dialect)) if dialects[dialect] => Some((token, at)),
            Some(_) => None,
            // (Under a count, a bracketed number that a comma, a stop or a closing bracket follows goes on with the sentence
            // above, as does one that a lower-case word follows unless it counts on from the section's last numbered
            // subsection: "(4), any mine or ...", "(2) shall be deemed ...", "(3)(a) or is dissatisfied ..." are a
            // reference wrapped onto the line; "(1) residual waste ...", "(2) organic waste ..." under "in the following
            // manner:" are the section's own.)
            None if value.starts_with('(') => instrument_marker(value, false, false).or_else(|| sub_forms.then(|| spaced_marker(value)).flatten()).filter(|(token, _)| {
                if !(sub_forms && token.starts_with(|c: char| c.is_ascii_digit())) {
                    return true;
                }
                let Some(closed) = value.find(')') else { return true };
                let mut rest = value[closed + 1..].trim_start();
                while let Some(close) = rest.strip_prefix('(').and_then(|inner| inner.find(')')).filter(|close| *close <= 4) {
                    rest = rest[close + 2..].trim_start();
                }
                let counts_on = whole(token).is_some_and(|number| match last_sub {
                    Some(last) => number == last + 1 || number == last && token.contains('.'),
                    None => number == 1,
                });
                !rest.starts_with(|c: char| matches!(c, ',' | '.' | ';' | ':' | ')')) && (!rest.starts_with(char::is_lowercase) || counts_on)
            }),
            // A subsection may repeat its section's number, as Manitoba prints "33(2) The ...".
            // A PDF's own lines also hold a parallel column's numbers; its candidate grammar
            // weighs those itself.
            None if !provider_refinements || !numbered => None,
            None => state.section.as_ref().and_then(|open| {
                let number = (open.kind == "section").then_some(open.label.as_str())?;
                // (A count's section sets a later subsection's number alone before its text too: "5(2)".)
                let alone = |rest: &str| {
                    by_count
                        && rest.strip_prefix('(').and_then(|rest| rest.strip_suffix(')')).is_some_and(|token| {
                            (1..=6).contains(&token.len()) && token.chars().all(|c| c.is_ascii_alphanumeric() || c == '.')
                        })
                };
                if sub_forms {
                    if let Some(at) = super::sections::repeated_number(value, number) {
                        return instrument_marker(&value[at..], false, false)
                            .or_else(|| spaced_marker(&value[at..]))
                            .map(|(token, more)| (token, at + more));
                    }
                }
                let rest = value
                    .strip_prefix(number)
                    .filter(|rest| repeated_subsection(rest) || alone(rest))?;
                instrument_marker(rest, false, false).map(|(token, at)| (token, at + number.len()))
            }),
        };
        if let Some((token, at)) = marker {
            last_sub = whole(token).or(last_sub);
            state.child(token, start, text.utf16_of_byte(line.byte_start + at));
        }
    }
    let mut open = Vec::<usize>::new();
    for index in 0..state.nodes.len() {
        let (start, depth) = (state.nodes[index].0.range.start, state.nodes[index].1);
        while open
            .last()
            .is_some_and(|prior| state.nodes[*prior].1 >= depth)
        {
            state.nodes[open.pop().expect("open node")].0.range.end = start;
        }
        open.push(index);
    }
    for index in open {
        state.nodes[index].0.range.end = text.utf16_len();
    }
    (state.nodes.into_iter().map(|(node, _)| node).collect(), direct, by_count)
}

pub(crate) fn detect_instrument(text: &ScalarText<'_>) -> Vec<StructureNode> {
    detect_instrument_grammar(text, true, false).0
}
