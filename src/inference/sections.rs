//! Legislation's sections: their labels, families and scopes.

use std::collections::{HashMap, HashSet};
use legal_structure_model::document::{NodeKind, StructureNode};
use legal_structure_model::text::ScalarText;
use super::{leading_ascii_space, lines, Line};
use super::instrument::{enumerated_children, grammar_section, repeated_subsection};

#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) enum SectionStyle {
    Integer,
    Dot,
    DotTerm,
    Hyphen,
    Mixed,
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) enum SectionFamily {
    Bare,
    DotTerm,
    Markdown,
    Emphasis,
    Range,
}

#[derive(Clone)]
pub(crate) struct SectionMark {
    pub(crate) label: String,
    pub(crate) start: usize,
    pub(crate) content_start: usize,
    pub(crate) style: SectionStyle,
    pub(crate) family: SectionFamily,
    pub(crate) aliases: Vec<String>,
}

pub(super) struct LabelPart<'a> {
    separator: char,
    digits: Option<&'a str>,
    text: &'a str,
    suffix: u32,
}

/// A label's letter suffix as a number ("a" 1, "z" 26, "aa" 27); only letters reach it.
pub(super) fn suffix_value(value: &str) -> u32 {
    value.bytes().fold(0u32, |total, value| {
        total.saturating_mul(26).saturating_add(u32::from(
            value
                .to_ascii_uppercase()
                .wrapping_sub(b'A')
                .wrapping_add(1),
        ))
    })
}

pub(super) fn label_parts(label: &str) -> impl Iterator<Item = LabelPart<'_>> {
    let mut separator = '\0';
    label.split_inclusive(['.', '-']).filter_map(move |piece| {
        let (body, next) = piece
            .strip_suffix('.')
            .map(|value| (value, '.'))
            .or_else(|| piece.strip_suffix('-').map(|value| (value, '-')))
            .unwrap_or((piece, '\0'));
        if body.is_empty() {
            separator = next;
            return None;
        }
        let digits = body.bytes().take_while(u8::is_ascii_digit).count();
        let numeric = (digits > 0
            && body[digits..]
                .chars()
                .all(|value| value.is_ascii_alphabetic()))
        .then_some(&body[..digits]);
        let value = LabelPart {
            separator,
            digits: numeric,
            text: body,
            // A part that is not a number and a letter suffix ("Schedule", "2(a)") orders by its text.
            suffix: numeric.map_or(0, |_| suffix_value(&body[digits..])),
        };
        separator = next;
        Some(value)
    })
}

pub(crate) fn compare_labels(left: &str, right: &str, fraction: bool) -> std::cmp::Ordering {
    use std::cmp::Ordering::*;
    let (mut left, mut right) = (label_parts(left), label_parts(right));
    loop {
        let (a, b) = match (left.next(), right.next()) {
            (None, None) => return Equal,
            (None, Some(_)) => return Less,
            (Some(_), None) => return Greater,
            (Some(a), Some(b)) => (a, b),
        };
        if a.separator != b.separator {
            return a.separator.cmp(&b.separator);
        }
        match (a.digits, b.digits) {
            (Some(a_digits), Some(b_digits)) => {
                let ordered = if fraction && a.separator == '.' {
                    let width = a_digits.len().max(b_digits.len());
                    (0..width)
                        .map(|index| *a_digits.as_bytes().get(index).unwrap_or(&b'0'))
                        .cmp(
                            (0..width)
                                .map(|index| *b_digits.as_bytes().get(index).unwrap_or(&b'0')),
                        )
                } else {
                    let a_trim = a_digits.trim_start_matches('0');
                    let b_trim = b_digits.trim_start_matches('0');
                    a_trim.len().cmp(&b_trim.len()).then_with(|| a_trim.cmp(b_trim))
                };
                if ordered != Equal {
                    return ordered;
                }
                if a_digits.len() != b_digits.len() {
                    return a_digits.len().cmp(&b_digits.len());
                }
                if a.suffix != b.suffix {
                    return a.suffix.cmp(&b.suffix);
                }
            }
            (Some(_), None) => return Less,
            (None, Some(_)) => return Greater,
            (None, None) => {
                let ordered = a
                    .text
                    .bytes()
                    .map(|byte| byte.to_ascii_uppercase())
                    .cmp(b.text.bytes().map(|byte| byte.to_ascii_uppercase()));
                if ordered != Equal {
                    return ordered;
                }
            }
        }
    }
}

pub(super) fn numeric_label(value: &str, markdown: bool) -> Option<(&str, usize)> {
    let bytes = value.as_bytes();
    let mut end = bytes
        .iter()
        .take(8)
        .take_while(|byte| byte.is_ascii_digit())
        .count();
    if end == 0 {
        return None;
    }
    for _ in 0..3 {
        // Saskatchewan prints part-numbered sections with a non-breaking hyphen ("1‑3") or spaced hyphen ("6 - 4").
        let pre_space = usize::from(value.as_bytes().get(end) == Some(&b' '));
        let Some(separator) = value[end + pre_space..]
            .chars()
            .next()
            .filter(|c| matches!(c, '.' | '-' | '\u{2010}' | '\u{2011}') && (pre_space == 0 || *c != '.'))
        else {
            break;
        };
        let after_sep = end + pre_space + separator.len_utf8();
        let post_space = if separator != '.' && value.as_bytes().get(after_sep) == Some(&b' ') { 1 } else { 0 };
        let digits = bytes[after_sep + post_space..]
            .iter()
            .take(8)
            .take_while(|byte| byte.is_ascii_digit())
            .count();
        if digits == 0 {
            break;
        }
        end = after_sep + post_space + digits;
    }
    let upper = bytes[end..]
        .iter()
        .take(2)
        .take_while(|byte| byte.is_ascii_uppercase())
        .count();
    end += upper;
    if upper > 0 {
        end += bytes[end..]
            .iter()
            .take(3)
            .take_while(|byte| byte.is_ascii_digit())
            .count();
    } else if &value[..end] == "1"
        && (value[end..].starts_with("er") || value[end..].starts_with("re"))
        && value[end + 2..]
            .chars()
            .next()
            .is_none_or(|c| c == '.' || c.is_whitespace())
    {
        end += 2;
    }
    let label = &value[..end];
    (!markdown || label.contains(['.', '-', '\u{2010}', '\u{2011}'])).then_some((label, end))
}

pub(crate) fn provision_label(value: &str) -> Option<(&str, usize)> {
    let matched = cached_regex!(VALUE,
    r"^(?:\d{1,8}[A-Za-z]{0,3}(?:[.-]\d{1,8}[A-Za-z]{0,3}){0,3}|[A-Za-z]{1,3}(?:[.-][0-9A-Za-z]{1,8}){1,3})"
).find(value)?;
    Some((matched.as_str(), matched.end()))
}

pub(super) fn section_style(label: &str, trailing: bool) -> SectionStyle {
    if trailing {
        SectionStyle::DotTerm
    } else if label.contains('.') && label.contains('-') {
        SectionStyle::Mixed
    } else if label.contains('-') {
        SectionStyle::Hyphen
    } else if label.contains('.') {
        SectionStyle::Dot
    } else {
        SectionStyle::Integer
    }
}

pub(super) fn bare_content_starts(value: &str) -> bool {
    value.chars().next().is_some_and(|character| {
        character.is_alphabetic() || character.is_ascii_digit() || "([*“\"«".contains(character)
    })
}

pub(super) fn dotterm_content_starts(value: &str) -> bool {
    value
        .chars()
        .next()
        .is_some_and(|character| character.is_alphanumeric() || "\"'“«(".contains(character))
}

pub(super) fn markdown_range_continuation(value: &str) -> bool {
    cached_regex!(
        VALUE,
        r"(?iu)^[ \t]*#{1,6}[ \t]+.*(?:[ \t](?:to|à)|[-–—])[ \t]*$"
    )
    .is_match(value)
}

/// Enactment-history notes printed under provisions ("2009 c50 s7", "2003 cP‑6.5 s13;2009 c50 s6",
/// "2014, c. 28, s. 6") begin with a year followed by a chapter reference; the year is not a
/// section number.
pub(super) fn enactment_history_note(label: &str, after_label: &str) -> bool {
    label.len() == 4
        && label.starts_with(['1', '2'])
        && cached_regex!(
            VALUE,
            r"^,?[ \t]*c\.?[ \t]?[A-Za-z]{0,3}[\u{2010}\u{2011}-]?[0-9][0-9A-Za-z.\u{2010}\u{2011}-]*(?:[ \t,;]|$)"
        )
        .is_match(after_label)
}

pub(super) fn section_mark(
    text: &ScalarText<'_>,
    line: &Line<'_>,
    family: SectionFamily,
    previous_nonblank: Option<&str>,
    provider_refinements: bool,
) -> Option<SectionMark> {
    let lead = leading_ascii_space(line.text);
    let mut value = &line.text[lead..];
    if family == SectionFamily::Markdown {
        let hashes = value.bytes().take_while(|byte| *byte == b'#').count();
        if !(1..=6).contains(&hashes) || !value[hashes..].starts_with([' ', '\t']) {
            return None;
        }
        value = value[hashes..].trim_start_matches([' ', '\t']);
    }
    let bold = value.starts_with("**");
    if bold {
        value = &value[2..];
    }
    let (label, length) = numeric_label(value, family == SectionFamily::Markdown)?;
    let mut after = length;
    if bold {
        if !value[after..].starts_with("**") {
            return None;
        }
        after += 2;
    }
    let mut trailing = false;
    if family == SectionFamily::DotTerm {
        let punctuation = value[after..]
            .chars()
            .next()
            .filter(|value| matches!(value, '.' | ')'))?;
        after += punctuation.len_utf8();
        trailing = true;
    } else if family == SectionFamily::Markdown && value[after..].starts_with('.') {
        after += 1;
        trailing = true;
    }
    let rest = &value[after..];
    // A printed statute may set its number apart with a wide space (an em space).
    let spaces = rest.len()
        - rest
            .trim_start_matches(|c: char| c.is_whitespace() && !matches!(c, '\n' | '\r'))
            .len();
    let content = &rest[spaces..];
    let accepted = match family {
        // A number whose next group is three digits is one amount set with spaced thousands
        // ("1 687 106,60 USD", "12 500 $"), not a section and its text.
        SectionFamily::Bare => {
            content.is_empty()
                || (spaces > 0
                    && bare_content_starts(content)
                    && !cached_regex!(GROUPED, r"^\d{3}(?:[^\d]|$)").is_match(content))
                || (spaces == 0 && repeated_subsection(content))
        }
        SectionFamily::DotTerm => {
            !content.is_empty()
                && dotterm_content_starts(content)
                && (spaces > 0 || content.starts_with('('))
        }
        SectionFamily::Markdown => content.is_empty() || (spaces > 0 && !content.is_empty()),
        _ => false,
    };
    if !accepted
        || family == SectionFamily::Bare
            && content.is_empty()
            && previous_nonblank.is_some_and(markdown_range_continuation)
        || provider_refinements && enactment_history_note(label, &value[length..])
    {
        return None;
    }
    let label = label.replace(['\u{2010}', '\u{2011}'], "-").replace(' ', "");
    Some(SectionMark {
        style: section_style(&label, trailing),
        label,
        start: text.utf16_of_byte(line.byte_start + lead),
        content_start: text.utf16_of_byte(line.byte_end - content.len()),
        family,
        aliases: Vec::new(),
    })
}

pub(super) fn collect_section_families(
    text: &ScalarText<'_>,
    source: &[Line<'_>],
    provider_refinements: bool,
) -> [Vec<SectionMark>; 3] {
    let mut result = std::array::from_fn(|_| Vec::new());
    let mut previous_nonblank = None;
    // (non-blank line ordinal, index into the bare family) of number-only lines.
    let mut number_only = Vec::<(usize, usize)>::new();
    let mut ordinal = 0;
    for source_line in source {
        let line = source_line.text.trim_start_matches([' ', '\t']);
        if !line.trim().is_empty() {
            ordinal += 1;
        }
        let bare_before = result[0].len();
        let number_line = !line.trim().is_empty()
            && line
                .trim()
                .bytes()
                .all(|byte| byte.is_ascii_digit() || byte == b'.');
        let numeric = line.as_bytes().first().is_some_and(u8::is_ascii_digit)
            || line
                .strip_prefix("**")
                .and_then(|value| value.as_bytes().first())
                .is_some_and(u8::is_ascii_digit);
        if numeric {
            for (family, marks) in [SectionFamily::Bare, SectionFamily::DotTerm]
                .into_iter()
                .zip(&mut result[..2])
            {
                if let Some(mark) = section_mark(
                    text,
                    source_line,
                    family,
                    previous_nonblank,
                    provider_refinements,
                ) {
                    marks.push(mark);
                }
            }
        } else if line.starts_with('#') {
            if let Some(mark) = section_mark(
                text,
                source_line,
                SectionFamily::Markdown,
                previous_nonblank,
                provider_refinements,
            ) {
                result[2].push(mark);
            }
        }
        if number_line && result[0].len() > bare_before {
            number_only.push((ordinal, bare_before));
        }
        if !source_line.text.trim().is_empty() {
            previous_nonblank = Some(source_line.text);
        }
    }
    // PDF candidate runs retain their original broad observations. Provider
    // text can reject contents columns, regnal heads and isolated years here.
    if !provider_refinements {
        return result;
    }
    // A table-of-contents column prints "1", "2", "3" … on consecutive lines above the titles. Only a
    // run of three or more number-only lines counting 1, 2, 3 … is taken for one; repealed sections
    // printed as bare numbers ("5.3", "5.4") and table columns do not start at 1.
    let mut contents = HashSet::new();
    let mut run_start = 0;
    let counts_from_one = |run: &[(usize, usize)]| {
        run.iter().enumerate().all(|(offset, (_, mark))| {
            let label = result[0][*mark].label.as_str();
            let bytes = label.as_bytes();
            !bytes.is_empty()
                && bytes[0] != b'0'
                && bytes.iter().all(u8::is_ascii_digit)
                && label.parse::<usize>() == Ok(offset + 1)
        })
    };
    for index in 1..=number_only.len() {
        if index < number_only.len() && number_only[index].0 == number_only[index - 1].0 + 1 {
            continue;
        }
        let run = &number_only[run_start..index];
        if run.len() >= 3 && counts_from_one(run) {
            contents.extend(run.iter().map(|(_, mark)| *mark));
        }
        run_start = index;
    }
    if !contents.is_empty() {
        let bare = std::mem::take(&mut result[0]);
        result[0] = bare
            .into_iter()
            .enumerate()
            .filter_map(|(index, mark)| (!contents.contains(&index)).then_some(mark))
            .collect();
    }
    // The regnal-year running head of printed statutes ("68 ELIZ. 2", "12-13 GEO. VI") is page
    // furniture, not a section.
    let regnal = cached_regex!(
        VALUE,
        r"^\d{1,2}(?:[-–]\d{1,2})?\s+(?:ELIZ|Eliz|GEO|Geo|EDW|Edw|VICT|Vict|WILL|Will)\.?\s+(?:\d{1,2}|[IVX]{1,5})\.?$"
    );
    let running = |mark: &SectionMark| {
        let start = text.byte_of_utf16(mark.start);
        let end = text.value[start..]
            .find('\n')
            .map_or(text.value.len(), |at| start + at);
        regnal.is_match(text.value[start..end].trim())
    };
    for marks in &mut result {
        marks.retain(|mark| !running(mark));
    }
    result.map(drop_isolated_year_sections)
}

pub(super) fn section_key(label: &str) -> impl Iterator<Item = u64> + '_ {
    label.split(['.', '-']).filter_map(|value| {
        value
            .bytes()
            .take_while(u8::is_ascii_digit)
            .fold(None, |total, digit| {
                Some(total.unwrap_or(0) * 10 + u64::from(digit - b'0'))
            })
    })
}

pub(super) fn section_scopes<'a>(
    marks: &[&'a SectionMark],
    styles: &[SectionStyle],
    root: bool,
    fraction: bool,
) -> Vec<Vec<&'a SectionMark>> {
    let mut scopes = Vec::<Vec<&SectionMark>>::new();
    for mark in marks
        .iter()
        .copied()
        .filter(|value| styles.contains(&value.style))
    {
        let parts = label_parts(&mark.label).count();
        let best = scopes
            .iter()
            .enumerate()
            .filter(|(_, scope)| {
                let last = scope.last().unwrap();
                parts == label_parts(&last.label).count()
                    && compare_labels(&mark.label, &last.label, fraction).is_gt()
            })
            .reduce(|best, candidate| {
                if compare_labels(
                    &candidate.1.last().unwrap().label,
                    &best.1.last().unwrap().label,
                    fraction,
                )
                .is_gt()
                {
                    candidate
                } else {
                    best
                }
            })
            .map(|value| value.0);
        if let Some(best) = best {
            scopes[best].push(mark);
        } else {
            scopes.push(vec![mark]);
        }
        if scopes.len() > 8 {
            let smallest = (0..scopes.len())
                .min_by_key(|index| scopes[*index].len())
                .unwrap();
            scopes.remove(smallest);
        }
    }
    scopes
        .into_iter()
        .filter(|scope| {
            scope.len() >= 3 && (!root || section_key(&scope[0].label).all(|value| value == 1))
        })
        .collect()
}

pub(super) fn expand_descendants<'a>(
    scope: Vec<&'a SectionMark>,
    marks: &[&'a SectionMark],
    length: usize,
) -> Vec<&'a SectionMark> {
    if scope
        .first()
        .is_none_or(|value| section_key(&value.label).count() != 1)
    {
        return scope;
    }
    let mut result = Vec::with_capacity(scope.len());
    let mut cursor = 0;
    let mut parents = scope.into_iter().peekable();
    // Prepend 0.x descendants (e.g. QC "0.1", "0.2") printed before section 1.
    if let Some(first_parent) = parents.peek() {
        if section_key(&first_parent.label).next() == Some(1) {
            let mut pre = Vec::new();
            let mut pre_counts = HashMap::<&str, usize>::new();
            for &mark in marks.iter().take_while(|m| m.start < first_parent.start) {
                if matches!(mark.style, SectionStyle::Dot | SectionStyle::DotTerm)
                    && mark.label.contains('.')
                    && section_key(&mark.label).next() == Some(0)
                {
                    pre.push(mark);
                    *pre_counts.entry(mark.label.as_str()).or_default() += 1;
                }
            }
            result.extend(
                pre.into_iter()
                    .filter(|v| pre_counts.get(v.label.as_str()) == Some(&1)),
            );
        }
    }
    while let Some(parent) = parents.next() {
        let end = parents.peek().map_or(length, |value| value.start);
        while marks
            .get(cursor)
            .is_some_and(|mark| mark.start <= parent.start)
        {
            cursor += 1;
        }
        let begin = cursor;
        while marks.get(cursor).is_some_and(|mark| mark.start < end) {
            cursor += 1;
        }
        let root = section_key(&parent.label).next();
        // A provision inserted after one whose own number is not printed ("668 and 669
        // [Repealed]" then "669.1") sits under the parent before it: its whole number is the one
        // right after the parent's, and the next parent's is higher still.
        let next_root = parents
            .peek()
            .and_then(|value| section_key(&value.label).next());
        let mut descendants = Vec::new();
        let mut seen = HashSet::<&str>::new();
        for &mark in &marks[begin..cursor] {
            let own = section_key(&mark.label).next();
            if matches!(mark.style, SectionStyle::Dot | SectionStyle::DotTerm)
                && mark.label.contains('.')
                && (own == root
                    || (root.is_some()
                        && own > root
                        && next_root.is_none_or(|next| own < Some(next))))
                && seen.insert(mark.label.as_str())
            {
                descendants.push(mark);
            }
        }
        result.push(parent);
        result.extend(descendants);
    }
    result
}

pub(super) fn same_labels(left: &[&SectionMark], right: &[&SectionMark]) -> bool {
    left.len() == right.len()
        && left
            .iter()
            .zip(right)
            .all(|(left, right)| left.label == right.label)
}

pub(super) fn choose_sections<'a>(
    left: Option<Vec<&'a SectionMark>>,
    right: Option<Vec<&'a SectionMark>>,
) -> Option<Vec<&'a SectionMark>> {
    match (left, right) {
        (None, value) | (value, None) => value,
        (Some(left), Some(right)) if same_labels(&left, &right) => Some(left),
        (Some(left), Some(right)) if left[0].start != right[0].start => {
            let (early, late) = if left[0].start < right[0].start {
                (left, right)
            } else {
                (right, left)
            };
            // The reading that starts first wins, unless the other, longer, reads nearly all its
            // provisions too: then the first is a part of it that a stray number ahead of the
            // body (a contents entry's leftover) made start sooner.
            let read = late
                .iter()
                .map(|mark| mark.label.as_str())
                .collect::<HashSet<_>>();
            let shared = early
                .iter()
                .filter(|mark| read.contains(mark.label.as_str()))
                .count();
            Some(
                if late.len() > early.len() && shared * 10 >= early.len() * 9 {
                    late
                } else {
                    early
                },
            )
        }
        (Some(left), Some(right)) if left.len() != right.len() => {
            Some(if left.len() > right.len() {
                left
            } else {
                right
            })
        }
        _ => None,
    }
}

pub(super) fn section_guard(value: &[&SectionMark], text: &ScalarText<'_>) -> bool {
    let length = text.utf16_len();
    !value.is_empty() && length > 0 && value[0].start as f64 / length as f64 <= 0.7
}

/// Where a walk over a text's section scopes stands: no scope yet, one leading, or the leader met by a scope reading
/// other sections at the same place, which only a better scope settles.
enum ScopeLeader<'a> {
    Open,
    Clear(Vec<&'a SectionMark>),
    Contested(Vec<&'a SectionMark>),
}

pub(super) fn scope_winner<'a>(
    scopes: Vec<Vec<&'a SectionMark>>,
    marks: &[&'a SectionMark],
    text: &ScalarText<'_>,
) -> Option<Vec<&'a SectionMark>> {
    let mut leader = ScopeLeader::Open;
    for scope in scopes.into_iter().map(|scope| {
        if scope
            .first()
            .is_some_and(|value| section_key(&value.label).count() == 1)
        {
            expand_descendants(scope, marks, text.utf16_len())
        } else {
            scope
        }
    }) {
        if !section_guard(&scope, text) {
            continue;
        }
        let current = match leader {
            ScopeLeader::Open => {
                leader = ScopeLeader::Clear(scope);
                continue;
            }
            ScopeLeader::Clear(ref current) | ScopeLeader::Contested(ref current) => current,
        };
        // The same provisions numbered twice, once as a contents list (each number with its
        // title alone, no sentence ended before the next) and once with their text: the second
        // is the body.
        let listed = |scope: &[&SectionMark]| {
            scope.windows(2).all(|pair| {
                let (from, to) = (text.byte_of_utf16(pair[0].content_start), text.byte_of_utf16(pair[1].start));
                from <= to
                    && !text.value[from..to]
                        .lines()
                        .any(|line| line.trim_end().ends_with(['.', ';', ':']))
            })
        };
        let better = scope.len() > current.len()
            || scope.len() == current.len()
                && if same_labels(&scope, current) && listed(current) != listed(&scope) {
                    listed(current)
                } else {
                    scope[0].start < current[0].start
                };
        let competing = scope.len() == current.len()
            && scope[0].start == current[0].start
            && !same_labels(&scope, current);
        if better {
            leader = ScopeLeader::Clear(scope);
        } else if competing {
            leader = ScopeLeader::Contested(current.clone());
        }
    }
    match leader {
        ScopeLeader::Clear(scope) => Some(scope),
        ScopeLeader::Open | ScopeLeader::Contested(_) => None,
    }
}

pub(super) fn statute_winner<'a>(
    marks: &[&'a SectionMark],
    text: &ScalarText<'_>,
    allow_hyphen: bool,
) -> Option<Vec<&'a SectionMark>> {
    if marks.len() < 3 {
        return None;
    }
    let mut component = section_scopes(
        marks,
        &[
            SectionStyle::Integer,
            SectionStyle::Dot,
            SectionStyle::DotTerm,
        ],
        false,
        false,
    );
    if allow_hyphen {
        component.extend(section_scopes(marks, &[SectionStyle::Hyphen], false, false));
        component.extend(section_scopes(marks, &[SectionStyle::Mixed], false, false));
    }
    choose_sections(
        scope_winner(component, marks, text),
        scope_winner(
            section_scopes(marks, &[SectionStyle::Dot], false, true),
            marks,
            text,
        ),
    )
}

pub(super) fn inline_section(text: &ScalarText<'_>, mark: &SectionMark) -> bool {
    let start = text.byte_of_utf16(mark.content_start);
    let end = text.value[start..]
        .find('\n')
        .map_or(text.value.len(), |value| start + value);
    !text.value[start..end].trim().is_empty()
}

pub(super) fn next_nonblank<'a>(source: &'a [Line<'a>], start: usize) -> Option<&'a Line<'a>> {
    source[source.partition_point(|line| line.start <= start)..]
        .iter()
        .find(|line| !line.text.trim().is_empty())
}

pub(super) fn short_root(
    text: &ScalarText<'_>,
    families: &[Vec<SectionMark>; 3],
    source: &[Line<'_>],
) -> Vec<SectionMark> {
    let status = cached_regex!(
        STATUS,
        r"(?iu)^(?:\[\s*)?(?:repealed|revoked|abrog(?:ated|é|ée|és|ées)|renumbered|spent|not (?:yet )?in force|omitted)\b"
    );
    let heading = cached_regex!(HEADING, r#"^(?:(?:["'“«]\s*)?\p{Lu}|\(\d+\))"#);
    let mut candidates = families
        .iter()
        .flatten()
        .filter(|value| matches!(value.label.as_str(), "1" | "2"))
        .cloned()
        .collect::<Vec<_>>();
    for line in source {
        let value = line.text.trim_matches([' ', '\t']);
        if matches!(value, "1" | "2") {
            candidates.push(SectionMark {
                label: value.to_owned(),
                start: line.start + leading_ascii_space(line.text),
                content_start: text.utf16_of_byte(line.byte_end),
                style: SectionStyle::Integer,
                family: SectionFamily::Bare,
                aliases: Vec::new(),
            });
        }
    }
    let mut invalid = false;
    for marker in &mut candidates {
        let start = text.byte_of_utf16(marker.content_start);
        let end = text.value[start..]
            .find('\n')
            .map_or(text.value.len(), |value| start + value);
        // Preserve the source grammar's raw offset check: on CRLF input a
        // label ending immediately before `\r` is not "at" the `\n` line
        // end, even though the intervening scalar is whitespace.
        if start >= end {
            let Some(next) = next_nonblank(source, marker.start) else {
                invalid = true;
                continue;
            };
            let next_value = next.text.trim_start();
            let parenthetical = next_value.starts_with('(')
                && next_value[1..].chars().next().is_some_and(char::is_numeric);
            if !heading.is_match(next_value) && !parenthetical && !status.is_match(next_value) {
                invalid = true;
            } else {
                marker.content_start = next.start + leading_ascii_space(next.text);
            }
        }
    }
    if invalid {
        return Vec::new();
    }
    candidates.sort_by_key(|value| value.start);
    candidates.dedup_by(|left, right| left.label == right.label && left.start == right.start);
    let mut ones = candidates.iter().filter(|value| value.label == "1");
    let Some(one) = ones.next() else {
        return Vec::new();
    };
    if ones.next().is_some() {
        return Vec::new();
    }
    let mut twos = candidates.iter().filter(|value| value.label == "2");
    let two = twos.next();
    if twos.next().is_some() || two.is_some_and(|two| two.start <= one.start) {
        return Vec::new();
    }
    let accepted = one.start as f64 / text.utf16_len().max(1) as f64 <= 0.7;
    if accepted {
        candidates
    } else {
        Vec::new()
    }
}

pub(super) fn statute_spine_over(
    text: &ScalarText<'_>,
    allow_hyphen: bool,
    inline_only: bool,
    all_families: &[Vec<SectionMark>; 3],
    source: &[Line<'_>],
) -> Vec<SectionMark> {
    let all = all_families
        .each_ref()
        .map(|marks| marks.iter().collect::<Vec<_>>());
    let filtered;
    let families = if inline_only {
        filtered = all.each_ref().map(|marks| {
            marks
                .iter()
                .copied()
                .filter(|mark| inline_section(text, mark))
                .collect::<Vec<_>>()
        });
        &filtered
    } else {
        &all
    };
    let mut candidates = families
        .iter()
        .filter_map(|marks| statute_winner(marks, text, allow_hyphen))
        .collect::<Vec<_>>();
    candidates.sort_by_key(|value| value[0].start);
    if candidates.is_empty() {
        return short_root(text, all_families, source);
    }
    let mut candidates = candidates.into_iter();
    let mut best = candidates.next().unwrap();
    let first_start = best[0].start;
    for candidate in candidates.take_while(|value| value[0].start == first_start) {
        let Some(chosen) = choose_sections(Some(best), Some(candidate)) else {
            return Vec::new();
        };
        best = chosen;
    }
    let best = if best[0].family == SectionFamily::DotTerm {
        let mut marks = families[0]
            .iter()
            .chain(&families[1])
            .copied()
            .collect::<Vec<_>>();
        marks.sort_by_key(|value| value.start);
        expand_descendants(best, &marks, text.utf16_len())
    } else {
        best
    };
    best.into_iter().cloned().collect()
}

pub(super) fn statute_spine_from_lines(
    text: &ScalarText<'_>,
    allow_hyphen: bool,
    source: &[Line<'_>],
    provider_refinements: bool,
) -> Vec<SectionMark> {
    let mut families = collect_section_families(text, source, provider_refinements);
    // A section's number repeated on each of its subsections ("3.02(1) The ...", "3.02(2) A
    // ...") opens the section once; the later ones are its subsections.
    for marks in &mut families {
        let mut last = None::<String>;
        marks.retain(|mark| {
            let repeated = last.as_deref() == Some(mark.label.as_str())
                && repeated_subsection(&text.value[text.byte_of_utf16(mark.content_start)..]);
            last = Some(mark.label.clone());
            !repeated
        });
    }
    let spine = |allow_hyphen| {
        let result = statute_spine_over(text, allow_hyphen, false, &families, source);
        if result.is_empty() || result.iter().any(|value| inline_section(text, value)) {
            result
        } else {
            // Prefer sections with text on the number's line, but a statute that prints every
            // number on its own line (as printed BC Acts do) keeps its own-line run.
            let inline = statute_spine_over(text, allow_hyphen, true, &families, source);
            if provider_refinements && inline.is_empty() {
                result
            } else {
                inline
            }
        }
    };
    let primary = spine(allow_hyphen);
    if !allow_hyphen {
        let hyphen = spine(true);
        if hyphen.len() > primary.len() {
            return hyphen;
        }
    }
    primary
}

/// How an instrument sets a section's number at a line's start.
#[derive(Clone, Copy, Eq, PartialEq)]
enum NumberForm {
    /// Before its first subsection's: "5(1)", "5 (1)", "5. (1)", "5.—(1)".
    Subsection,
    /// With its period: "5. Text", "5." alone.
    Period,
    /// Bare: "5 Text", "5" alone.
    Bare,
    /// With a comma recognition printed for its period: "16, And be it further enacted".
    Comma,
}

/// A section's number opening a line of an instrument, alone or before its text: its label, how it is set, the number
/// of the subsection it opens with where one follows it, and where what follows the number opens in the line. A scan's
/// own text layer sets it with a stray mark or two before it ("' 33. Goods", "=126. A notice"), spaces inside its
/// subsection's brackets ("58( 1 )"), its number printed again misread before its text ("7. %. Every person"), or a
/// comma for its period; its text may open on its first numbered or lettered paragraph ("5. 1. Le Barreau ...").
/// The stray mark or two recognition set before a number ("' 33. Goods", "=126. A notice"): how much of the line they
/// take. A quotation mark is none: a quoted provision's number is the quoted text's.
fn stray_lead(line: &str) -> usize {
    cached_regex!(LEAD, "^((?:[^\\p{L}\\p{N}\\s(\"\u{201c}\u{201d}\u{ab}\u{bb}]\\s*){1,2})\\d").captures(line).map_or(0, |found| found[1].len())
}

fn counted_number(line: &str) -> Option<(&str, NumberForm, Option<&str>, usize)> {
    if line.as_bytes().first().is_none_or(|b| b.is_ascii_alphabetic() || *b == b'(' || *b == b'"') {
        return None;
    }
    let lead = stray_lead(line);
    let value = &line[lead..];
    let found = cached_regex!(NUMBER, r"^(\d{1,3}(?:\.\d{1,3}){0,2}[A-Z]{0,2})(\.?)").captures(value)?;
    let (label, period) = (found.get(1).unwrap().as_str(), !found[2].is_empty());
    let rest = &value[found.get(0).unwrap().end()..];
    if let Some(subsection) = cached_regex!(SUBSECTION, r"^\s*[—–\-]{0,2}\s*\(\s*(\d{1,2}(?:\.\d{1,2})?)\s*\)").captures(rest) {
        let whole = subsection.get(0).unwrap();
        // (TEMP lever "count-refs": a subsection's marker a lower-case word follows, "15 (1) and (2) of Ordinance 131",
        // is a reference to the section, no opening of it.)
        let refers = legal_structure_model::lever("count-refs")
            && rest[whole.end()..].trim_start().starts_with(char::is_lowercase);
        if refers {
            return None;
        }
        if rest[whole.end()..].chars().next().is_none_or(|next| next.is_whitespace() || next.is_uppercase()) {
            let open = line.len() - rest.len() + whole.as_str().find('(').unwrap();
            return Some((label, NumberForm::Subsection, Some(subsection.get(1).unwrap().as_str()), open));
        }
    }
    // (TEMP lever "count-forms": stops or a dash a scan sets after the number, "24... Whosoever", "67 .. Section",
    // "5- No person", read as its stop, where a capital opens the words after them; never a contents leader of four stops or more.)
    if legal_structure_model::lever("count-forms") && lead == 0 {
        // (TEMP sub-levers, to price each form: "count-forms-nodash" reads no dash, "count-forms-nospace" no spaced stop.)
        let sub = |name: &str| legal_structure_model::lever(name);
        let stops = match (sub("count-forms-nodash"), sub("count-forms-nospace")) {
            (false, false) => cached_regex!(STOPS, r"^(?:\s?\.{2,3}|\s\.{1,3}|-)\s+(\p{Lu})").captures(rest),
            (true, false) => cached_regex!(STOPS_NODASH, r"^(?:\s?\.{2,3}|\s\.{1,3})\s+(\p{Lu})").captures(rest),
            (false, true) => cached_regex!(STOPS_NOSPACE, r"^(?:\.{2,3}|-)\s+(\p{Lu})").captures(rest),
            (true, true) => cached_regex!(STOPS_DOTS, r"^\.{2,3}\s+(\p{Lu})").captures(rest),
        };
        // (Sub-lever "count-forms-prose": only where the words after the stops read as a sentence, a lower-case word among
        // the first three: "5- No person shall", never a clause heading "1 - DEFINITIONS".)
        let stops = stops.filter(|found| !sub("count-forms-prose") || rest[found.get(1).unwrap().start()..].split_whitespace().take(3).any(|word| word.chars().any(char::is_lowercase) && word.chars().filter(|c| c.is_alphabetic()).all(char::is_lowercase)));
        if let Some(stops) = stops {
            return Some((label, NumberForm::Period, None, line.len() - rest.len() + stops.get(1).unwrap().start()));
        }
    }
    let after = rest.trim_start();
    let (spaced, at) = (after.len() < rest.len(), line.len() - after.len());
    let opens = after.chars().next().is_some_and(|first| first.is_uppercase() || "\"'\u{201c}\u{ab}([".contains(first))
        || cached_regex!(NESTED, r"^(?:\d{1,2}[.)°]|[a-z]{1,2}[.)])(?:\s|$)").is_match(after)
        || cached_regex!(AGAIN, r"^(\S{1,3})\.\s+\p{Lu}")
            .captures(after)
            .is_some_and(|again| again[1].chars().any(|c| !c.is_alphanumeric() && c != '.'));
    if period {
        return (after.is_empty() || spaced && opens).then_some((label, NumberForm::Period, None, at));
    }
    if lead == 0 {
        if let Some(comma) = cached_regex!(COMMA, r"^,\s+(\p{Lu}\S*)(\s+(?:and|et|or|ou)\b)?").captures(rest) {
            if comma.get(2).is_none() {
                return Some((label, NumberForm::Comma, None, line.len() - rest.len() + comma.get(1).unwrap().start()));
            }
        }
    }
    // A number whose next group is three digits is an amount ("12 500 $"); a regnal year heads a printed statute's
    // page ("68 ELIZ. 2"); "3 to 14 Repealed" opens on the first of the sections it names.
    let named = lead == 0
        && (after.is_empty()
            || spaced
                && !cached_regex!(GROUPED, r"^\d{3}(?:[^\d]|$)").is_match(after)
                && !cached_regex!(REGNAL, r"^(?:ELIZ|Eliz|GEO|Geo|EDW|Edw|VICT|Vict|WILL|Will)\.?\s").is_match(after)
                && (opens || cached_regex!(RANGE, r"^(?:to|and|à|et)\s+\d").is_match(after)));
    named.then_some((label, NumberForm::Bare, None, at))
}

/// Where a later subsection's marker opens on a line that repeats its open section's number before it ("1.1 (3)",
/// "4. (2)", "5(2)"), set as a count sets a section's number (`counted_number`).
pub(super) fn repeated_number(value: &str, number: &str) -> Option<usize> {
    counted_number(value).filter(|(label, form, ..)| *label == number && *form == NumberForm::Subsection).map(|(.., at)| at)
}

/// A line opening on a mark recognition may have printed for a number: one to three digits, letters it confuses with
/// digits or stray symbols (one character that reads as nothing, beside a digit), then a stop or a comma, a space and a
/// capital ("So, The Benchers", "6y. The Library", "§5. The Secretary"). Where its words open in the line.
fn misread_number(value: &str) -> Option<usize> {
    let found = cached_regex!(MISREAD, "^(\\S{1,4})([.,])\\s+[\\p{Lu}\"\u{201c}(]").captures(value)?;
    // (A number read behind a stray mark may be the misread one itself: "§5." for 55.)
    if stray_lead(value) == 0 && counted_number(value).is_some() {
        return None;
    }
    let body = found[1].trim_start_matches(['.', '\u{2018}', '\u{2019}', '\'', '"', '\u{201c}', '(']).chars().collect::<Vec<_>>();
    if !(1..=3).contains(&body.len()) {
        return None;
    }
    let count = |test: &dyn Fn(char) -> bool| body.iter().filter(|c| test(**c)).count();
    let (digit, like, symbol) = (
        count(&|c| c.is_ascii_digit()),
        count(&|c| "IlioODQJjSsBGbZzgq".contains(c)),
        count(&|c| !c.is_alphanumeric()),
    );
    let unknown = body.len() - digit - like - symbol;
    // Letters alone are a word ("Sol."), or a clause's own mark ("b.", "ii."): two or more with a capital among them
    // may be a number ("So," for 80, "Is." for 18).
    let word = digit == 0
        && symbol == 0
        && (body.len() < 2
            || !body.iter().any(|c| c.is_ascii_uppercase())
            || body.len() > 2 && body[1..].iter().all(|c| c.is_ascii_lowercase()));
    let last = found.get(0).unwrap().as_str().chars().next_back().map_or(0, char::len_utf8);
    (unknown == 0 && digit + like > 0 && !word || unknown == 1 && digit > 0).then_some(found.get(0).unwrap().end() - last)
}

/// An instrument's sections, read by its count: every line a section's number opens (`counted_number`), and of those
/// the chain climbing through the text that weighs most, no step over thirty numbers, a schedule's count its own. A
/// number weighs whole where it is set as most of the count's are, a little less otherwise, and less the fewer lines its
/// text runs to before the next number (a contents list's entry, a list's item); of chains weighing alike, the one
/// through the later lines is the text's. A number the chain passes over is a list's inside a section, a table's row, a
/// page's. Between two of the count's numbers that leave whole numbers out, the lines opening on a misread mark
/// (`misread_number`) bear the missing numbers, where there are as many such lines as numbers missing (four at most).
/// Decimals under whole numbers that head them ("1." over "1.1", "1.2") are those articles' clauses, read as the text's
/// numbered paragraphs, not sections set between. Empty where the text counts no three sections (two, counting from 1).
/// (`second`, TEMP lever "count-2": a decimal part printed with a leading zero stands before the ones without, "31.06"
/// before "31.1"; only a whole number that is a title alone, its decimal within two lines, heads clauses; and a
/// segment whose numbers a later segment counts again, at most a quarter of them ending a sentence before the next, is a
/// contents list and counts nothing.)
/// (`gaps`, TEMP lever "count-gaps": a number still left out between two of the count's numbers is on the one line
/// between them that opens on it as printed, else on the one line that opens a character off it, `opens_on`.
/// `related`, TEMP lever "count-related": a provision printed under the line naming where it was enacted, a
/// consolidation's related provisions ("— 2002, c. 8, s. 185"), bears the number that line names. Under `second` a
/// number alone on its line also weighs a little less than the same number printed with its text.)
pub(super) fn counted_spine(text: &ScalarText<'_>, source: &[Line<'_>], rules: CountRules) -> Vec<SectionMark> {
    let CountRules { second, gaps, related, loose, wide, one_gap } = rules;
    struct Number<'a> {
        line: usize,
        lead: usize,
        label: &'a str,
        form: NumberForm,
        at: usize,
        key: ([u32; 3], &'a str),
        /// How many lines its text runs to before the next number of its segment: twenty at most.
        runs: usize,
        /// Its line prints the number and no more.
        alone: bool,
    }
    /// A line's text without the space around it, and how much stood before it.
    fn trimmed<'a>(line: &Line<'a>) -> (usize, &'a str) {
        let trimmed = line.text.trim_start_matches(super::instrument::instrument_space);
        (line.text.len() - trimmed.len(), trimmed.trim_end_matches(super::instrument::instrument_space))
    }
    let mut segments: Vec<Vec<Number<'_>>> = vec![Vec::new()];
    let instruments = legal_structure_model::lever("count-instruments");
    let mut titled = false;
    let mut title_line = String::new();
    let mut titled_segments: Vec<usize> = Vec::new();
    let mut title_at = 0usize;
    // (TEMP lever "count-amend": an amending Act's replacement text, from a line closing on "substituted therefor:",
    // "lui est substituée :", "remplacé par le suivant :" to its next amending section ("2. La section sept de l'acte ...",
    // "3. Section sixty-four of the ...") or to the Act's own next number, numbers its own sections, none of the Act's.)
    let amend = legal_structure_model::lever("count-amend");
    // (`seen`, `last`: the replacement text has printed a number of its own, and its last. The Act's own next number ends
    // it, once the replacement has printed one and where it does not go on with the replacement's own count.)
    let (mut replacing, mut outer, mut seen, mut last, mut quoted) = (false, 0u32, false, None::<u32>, None::<bool>);
    let mut seen_labels: HashSet<&str> = HashSet::new();
    for (index, line) in source.iter().enumerate() {
        let (lead, value) = trimmed(line);
        if amend {
            let amending = cached_regex!(
                AMENDING,
                r"(?i)^(?:[^\p{L}\p{N}\s]\s*){0,2}(?:\S{1,4}[.,]{1,2}|\d{1,4}[A-Z]?)\s+(?:\([a-z0-9]{1,3}\)\s+)?(?:(?:(?:la|le|les|the)\s+|l['\u{2019}]\s*)(?:premier\s+|first\s+|following\s+(?:new\s+)?)?(?:section|sections|sous-section|sous-sections|paragraphe|article|sub-section|sub-sections|subsection|subsections|clause|clauses|paragraph|paragraphs|schedule|schedules|annexe|annexes|annex|form|formule)\b|(?:section|sections|sub-section|sub-sections|subsection|subsections|article|paragraph|paragraphs|clause|clauses|schedule|schedules|annexe|annexes|annex|form|formule)\b[^.;:]{0,80}?\b(?:of|de|du|des)\b)"
            )
            .is_match(value);
            // (A number alone on its line, its amending formula opening the next: "2" / "Section 1 of the Regulation is
            // amended ...".)
            let digits_only = value.trim_end_matches(['.', ',']);
            let alone_amending = !digits_only.is_empty() && digits_only.bytes().all(|b| b.is_ascii_digit())
                && source.get(index + 1).is_some_and(|next| {
                    cached_regex!(
                        AMENDING_NEXT,
                        r"(?i)^(?:(?:(?:la|le|les|the)\s+|l['\u{2019}]\s*)(?:premier\s+|first\s+|following\s+(?:new\s+)?)?(?:section|sections|sous-section|sous-sections|paragraphe|article|sub-section|sub-sections|subsection|subsections|clause|clauses|paragraph|paragraphs|schedule|schedules|annexe|annexes|annex|form|formule)\b|(?:section|sections|sub-section|sub-sections|subsection|subsections|article|paragraph|paragraphs|clause|clauses|schedule|schedules|annexe|annexes|annex|form|formule)\b[^.;:]{0,80}?\b(?:of|de|du|des)\b)"
                    )
                    .is_match(trimmed(next).1)
                });
            let amending = amending || alone_amending;
            // (A replacement quoted from its first line closes with its quotation: "“5). PUBLIC PARK ... ”".)
            if replacing && quoted.is_none() && !value.is_empty() {
                quoted = Some(value.starts_with(['"', '\u{201c}', '\u{ab}']));
            }
            let unquoted = replacing && quoted == Some(true) && value.trim_end_matches(['.', ';', ',']).ends_with(['"', '\u{201d}', '\u{bb}']);
            let number = counted_number(value).and_then(|(label, ..)| label.split('.').next().and_then(|whole| whole.trim_end_matches(|c: char| c.is_ascii_uppercase()).parse::<u32>().ok()));
            let goes_on = replacing
                && seen
                && number.is_some_and(|number| outer > 0 && number == outer + 1 && last.is_none_or(|last| number != last + 1));
            let enacting = cached_regex!(
                ENACTING,
                r"^(?:Be it (?:therefore |further )?enacted|BE IT (?:THEREFORE )?ENACTED|An? (?:Act|Ordinance|ACT|ORDINANCE|By-law|BY-LAW)\b|Sa Majest|HER MAJESTY|Her Majesty, by and with)"
            )
            .is_match(value);
            if unquoted {
                // (The quotation's last line is the replacement's; what follows it is the Act's again.)
                (replacing, seen, last, quoted) = (false, false, None, None);
                continue;
            }
            if amending || enacting || goes_on {
                (replacing, seen, last, quoted) = (false, false, None, None);
            } else if replacing {
                if number.is_some() {
                    (seen, last) = (true, number);
                }
                continue;
            }
            // (Only a line closing on its colon, its parentheses closed: a source note broken at "(Substitu-" is none. A
            // closing word broken over the line, "remplacée par la sui-" / "vante :", closes on the next.)
            let closed = value.matches('(').count() <= value.matches(')').count();
            let broken = index > 0
                && cached_regex!(REPLACING_BROKEN, r"(?i)^(?:vante?s?|stituted?(?:\s+therefor)?)\s*:\s*[\u{2014}\u{2013}\-]*\s*$").is_match(value)
                && cached_regex!(REPLACING_START, r"(?i)(?:remplac|substitu|sub-)").is_match(trimmed(&source[index - 1]).1);
            // (A trigger naming only a subsection, a paragraph or a clause replaces no section: "(c) by repealing subsection
            // (3) and substituting the following:".)
            let lower_only = cached_regex!(REPLACING_LOWER, r"(?i)\b(?:subsections?|sub-sections?|paragraphs?|subparagraphs?|clauses?|paragraphes?|alinéas?)\b").is_match(value)
                && !cached_regex!(REPLACING_WHOLE, r"(?i)(?:^|[^\-\p{L}])(?:sections?|articles?)\b")
                    .is_match(value.split_once(char::is_whitespace).map_or("", |(_, rest)| rest));
            if closed
                && !lower_only
                && (broken
                    || cached_regex!(
                        REPLACING,
                        r"(?i)(?:substitu\w*(?:\s+therefor)?|remplac\w*\s+par\s+(?:le|la|les)\s+suivante?s?|remplac\w*\s+par\s+ce\s+qui\s+suit|substitution\s+therefor\s+of\s+the\s+following(?:\s+[\p{L}\-]+){0,2})\s*:\s*[\u{2014}\u{2013}\-]*\s*$"
                    )
                    .is_match(value))
            {
                replacing = true;
            }
        }        if super::instrument::instrument_top(value, false)
            .is_some_and(|(kind, ..)| matches!(kind, "schedule" | "exhibit" | "annex" | "appendix"))
        {
            segments.push(Vec::new());
            seen_labels.clear();
            continue;
        }
        // ("Section 5." names its number by its word.)
        let word = ["Section", "SECTION"]
            .into_iter()
            .find_map(|word| value.strip_prefix(word).filter(|rest| rest.starts_with([' ', '\t'])))
            .map_or(0, |rest| value.len() - rest.trim_start().len());
        // (TEMP lever "count-instruments": a volume binds several instruments, each counting its own sections. After a line
        // that opens on an instrument's title, "An Act respecting Solicitors", a count that starts again at 1
        // below where it stands opens the instrument's own segment, so its "17.—(1)" is its 17 and not passed over.)
        // (Never a citation, "Loi sur la faillite … (L.R.C. 1985, ch. B-3)", nor a title running on from a sentence: the
        // line before ends one, or is a short heading.)
        let before_ends = index == 0 || {
            let before = trimmed(&source[index - 1]).1;
            before.is_empty() || cached_regex!(BEFORE_ENDS, r#"[.;:!?]["”)]?$"#).is_match(before) || before.split_whitespace().count() <= 6
        };
        if instruments
            && before_ends
            && cached_regex!(INSTRUMENT_TITLE, r"^(?:An Act|AN ACT|An Ordinance|AN ORDINANCE|Loi |LOI )\b").is_match(value)
            && !cached_regex!(INSTRUMENT_CITED, r"\((?:L\.R\.C\.|R\.S\.|S\.R\.|L\.R\.)|\b(?:c\.|ch\.|chap\.)\s*[A-Z]?-?\d").is_match(value)
        {
            titled = true;
            title_at = index;
            title_line = value.chars().take(50).collect();
            continue;
        }
        let Some((label, form, subsection, at)) = counted_number(&value[word..]) else { continue };
        // (An instrument's short-title section opens its own count too, wherever the count stands above 1: "1. This Act
        // may be cited as The Ontario Insurance Act", after a book's numbered notes on it.)
        if instruments
            && label == "1"
            && cached_regex!(SHORT_TITLE, r"(?i)^\S{1,4}\s+(?:this|the present)\s+(?:act|ordinance|regulation|by-law)s?\s+may\s+be\s+cited|^\S{1,4}\s+(?:la\s+présente|le\s+présent|cette)\s+(?:loi|ordonnance|règlement)\s+(?:peut|pourra)\s+être\s+cit").is_match(value)
        {
            titled = true;
            title_at = index;
            title_line = value.chars().take(50).collect();
        }
        if std::mem::take(&mut titled) {
            let whole = label.split('.').next().and_then(|whole| whole.parse::<u32>().ok()).unwrap_or(0);
            let standing = segments.last().and_then(|segment| segment.iter().map(|n| n.key.0[0]).max()).unwrap_or(0);
            // (Its "1." within twelve lines of the title: an enacting formula and a short title between, no section's body.)
            if whole == 1 && standing > whole && index - title_at <= 12 {
                segments.push(Vec::new());
                seen_labels.clear();
                titled_segments.push(segments.len() - 1);
                // TEMP diagnostic (remove before landing; prints only with LEGALPDF_DEBUG_GAPS set).
                if std::env::var_os("LEGALPDF_DEBUG_GAPS").is_some() {
                    eprintln!("INSTRUMENT after {standing}: title {title_line:?} first {:?}", value.chars().take(50).collect::<String>());
                }
            }
        }
        let segment = segments.last_mut().unwrap();
        // "5(2)" under "5(1)" is its section's subsection.
        if subsection.is_some_and(|number| number != "1") && seen_labels.contains(label) {
            continue;
        }
        let digits = label.trim_end_matches(|c: char| c.is_ascii_uppercase());
        let mut parts = digits.split('.').enumerate().map(|(at, part)| {
            let value = part.parse::<u32>().unwrap_or(0);
            if second && at > 0 && !part.starts_with('0') { 1000 + value } else { value }
        });
        let key = ([parts.next().unwrap_or(0), parts.next().unwrap_or(0), parts.next().unwrap_or(0)], &label[digits.len()..]);
        let alone = value[word..].strip_prefix(label).is_some_and(|rest| matches!(rest, "" | "." | ","));
        if amend && key.0[1] == 0 {
            outer = key.0[0];
        }
        seen_labels.insert(label);
        segment.push(Number { line: index, lead, label, form, at: word + at, key, runs: 20, alone });
    }
    for segment in &mut segments {
        for at in 0..segment.len().saturating_sub(1) {
            segment[at].runs = (segment[at + 1].line - segment[at].line).clamp(1, 20);
        }
    }
    // The chain climbing through the numbers that weighs most; `usual`: the form whose numbers weigh whole.
    let chain = |numbers: &[Number<'_>], usual: Option<NumberForm>| -> Vec<usize> {
        let weight = |number: &Number<'_>| {
            let set = usual.is_none() && number.form != NumberForm::Comma
                || usual == Some(number.form)
                || number.form == NumberForm::Subsection;
            (if set { 1.0 } else { 0.9 }) * (1.0 - 0.2 / number.runs as f64) * if second && number.alone { 0.9 } else { 1.0 }
        };
        let mut best: Vec<f64> = numbers.iter().map(weight).collect();
        let mut from: Vec<Option<usize>> = vec![None; numbers.len()];
        let mut by_major: HashMap<u32, Vec<usize>> = HashMap::new();
        for j in 0..numbers.len() {
            let wj = best[j];
            let mj = numbers[j].key.0[0];
            let min_i = j.saturating_sub(4096);
            for m in mj.saturating_sub(30)..=mj {
                let Some(bucket) = by_major.get(&m) else { continue };
                for &i in bucket.iter().rev() {
                    if i < min_i {
                        break;
                    }
                    if numbers[i].key < numbers[j].key {
                        let score = best[i] + wj;
                        if score > best[j] + 1e-9 || (score - best[j]).abs() <= 1e-9 && from[j].is_some() {
                            (best[j], from[j]) = (score, Some(i));
                        }
                    }
                }
            }
            by_major.entry(mj).or_default().push(j);
        }
        let mut end = None::<usize>;
        for j in 0..numbers.len() {
            if end.is_none_or(|end| best[j] >= best[end] - 1e-9) {
                end = Some(j);
            }
        }
        let mut taken = Vec::new();
        while let Some(at) = end {
            taken.push(at);
            end = from[at];
        }
        taken.reverse();
        taken
    };
    // Each segment's marks, the labels its chain counts, and how many of the chain's numbers end a sentence or a clause
    // before the next.
    let mut counts: Vec<(Vec<(usize, SectionMark)>, Vec<&str>, usize, usize, usize)> = Vec::new();
    for (segment_at, mut numbers) in segments.into_iter().enumerate() {
        let mut marks: Vec<(usize, SectionMark)> = Vec::new();
        let whole = |number: &Number<'_>| number.key.0[1] == 0;
        let wholes = numbers.iter().filter(|number| whole(number)).count();
        let headed = numbers
            .windows(2)
            .filter(|pair| whole(&pair[0]) && !whole(&pair[1]) && pair[1].key.0[0] == pair[0].key.0[0] && (!second || pair[0].runs <= 2))
            .count();
        if wholes >= 2 && headed * 2 >= wholes {
            numbers.retain(whole);
        }
        if numbers.len() < 2 {
            continue;
        }
        let first = chain(&numbers, None);
        let usual = [NumberForm::Subsection, NumberForm::Period, NumberForm::Bare]
            .into_iter()
            .max_by_key(|form| first.iter().filter(|&&at| numbers[at].form == *form).count());
        let taken = chain(&numbers, usual);
        // TEMP diagnostic (remove before landing; prints only with LEGALPDF_DEBUG_GAPS set): each number the chain keeps,
        // its line and text, and each number printed again that it does not keep.
        if std::env::var_os("LEGALPDF_DEBUG_GAPS").is_some() {
            for &at in &taken {
                eprintln!("TAKEN {} line {} alone {} runs {} {:?}", numbers[at].label, numbers[at].line, numbers[at].alone, numbers[at].runs, source[numbers[at].line].text.chars().take(40).collect::<String>());
            }
            for (at, number) in numbers.iter().enumerate().filter(|(at, _)| !taken.contains(at)) {
                eprintln!("PASSED {} line {} {:?}", number.label, number.line, source[number.line].text.chars().take(40).collect::<String>());
                let _ = at;
            }
        }
        if taken.len() < 2 || taken.len() == 2 && numbers[taken[0]].key.0[0] != 1 {
            continue;
        }
        let mut mark = |index: usize, lead: usize, at: usize, label: String, period: bool| {
            marks.push((index, counted_mark(text, &source[index], lead, at, label, period)));
        };
        for &at in &taken {
            let number = &numbers[at];
            mark(number.line, number.lead, number.at, number.label.to_owned(), matches!(number.form, NumberForm::Period | NumberForm::Comma));
        }
        for pair in taken.windows(2) {
            let (before, after) = (&numbers[pair[0]], &numbers[pair[1]]);
            let missing = (after.key.0[0] - before.key.0[0]).saturating_sub(1) as usize;
            // (TEMP lever "count-gaps-10": the looser forms restore numbers in a gap of up to ten.)
            let cap = if loose && wide { 10 } else { 4 };
            if !(1..=cap).contains(&missing) || !whole(before) || !whole(after) {
                continue;
            }
            let misread = (before.line + 1..after.line)
                .filter_map(|line| {
                    let (lead, value) = trimmed(&source[line]);
                    misread_number(value).map(|at| (line, lead, at))
                })
                .collect::<Vec<_>>();
            // TEMP diagnostic (remove before landing; prints only with LEGALPDF_DEBUG_GAPS set): each gap and its misread lines.
            if std::env::var_os("LEGALPDF_DEBUG_GAPS").is_some() {
                eprintln!("GAP {}..{} missing {} misread {:?} | lines {}..{} {:?} .. {:?}", before.label, after.label, missing,
                    misread.iter().map(|(line, ..)| source[*line].text.chars().take(30).collect::<String>()).collect::<Vec<_>>(),
                    before.line, after.line, source[before.line].text.chars().take(40).collect::<String>(),
                    source[after.line].text.chars().take(40).collect::<String>());
                for line in before.line + 1..after.line {
                    let (_, value) = trimmed(&source[line]);
                    for number in before.key.0[0] + 1..after.key.0[0] {
                        if let Some(found) = opens_on(value, &number.to_string(), loose) {
                            eprintln!("    candidate {number} {found:?} {:?}", value.chars().take(50).collect::<String>());
                        }
                    }
                }
            }
            // (Lines taken by their place alone only in a gap of four at most.)
            if missing <= 4 && misread.len() == missing {
                for (place, (line, lead, at)) in misread.into_iter().enumerate() {
                    mark(line, lead, at, (before.key.0[0] as usize + 1 + place).to_string(), true);
                }
                continue;
            }
            if !gaps {
                continue;
            }
            // First the lines that print a missing number itself, each number on its one such line; then a number still
            // missing on the one line, printing none of them, that opens a character off it. Each stands after the
            // number before it.
            let window: Vec<(usize, usize, &str)> = (before.line + 1..after.line)
                .map(|line| {
                    let (lead, value) = trimmed(&source[line]);
                    (line, lead, value)
                })
                .collect();
            let out: Vec<String> = (before.key.0[0] + 1..after.key.0[0]).map(|number| number.to_string()).collect();
            let one = |number: &str, exact: bool, printed: &[bool]| {
                let mut lines = window.iter().enumerate().filter_map(|(at, (_, _, value))| {
                    let (is_exact, content) = opens_on(value, number, loose)?;
                    (is_exact == exact && !printed.get(at).copied().unwrap_or(false)).then_some((at, content))
                });
                let line = lines.next()?;
                lines.next().is_none().then_some(line)
            };
            let fits = |list: &[(usize, usize, usize)]| list.windows(2).all(|pair| pair[0].1 < pair[1].1);
            // (number's place among those left out, line's place in the window, where its words open)
            let exact: Vec<(usize, usize, usize)> =
                out.iter().enumerate().filter_map(|(n, number)| one(number, true, &[]).map(|(at, content)| (n, at, content))).collect();
            let printed: Vec<bool> = window
                .iter()
                .map(|(_, _, value)| {
                    // (Under `loose`, a line printing either end of the gap stands for neither number inside it.)
                    let ends = [before.key.0[0].to_string(), after.key.0[0].to_string()];
                    out.iter().chain(ends.iter().filter(|_| loose)).any(|number| opens_on(value, number, loose).is_some_and(|(exact, _)| exact))
                })
                .collect();
            let mut found = if fits(&exact) { exact.clone() } else { Vec::new() };
            for (n, number) in out.iter().enumerate().filter(|(n, _)| !exact.iter().any(|(taken, ..)| taken == n)) {
                let Some((at, content)) = one(number, false, &printed) else { continue };
                let mut tried = found.clone();
                tried.push((n, at, content));
                tried.sort_unstable();
                if fits(&tried) {
                    found = tried;
                }
            }
            // (TEMP lever "count-gap-one" and "count-gap-k": lines inside a missing-section gap opening on a short mark,
            // stops, and a capital: "Be. Whereas" for 35, "%. Whosoever" for 5, "aig." for 219; never an abbreviation
            // or continuation in lowercase, nor a subsection "(2)." under count-gap-k.)
            let gap_mark_re = || cached_regex!(GAP_MARK, "^[^\\p{L}\\p{N}\\s]{0,3}\\s?\\S{1,5}?[.,;:]+\\s+[\"\u{201c}\u{2018}(]?\\p{Lu}");
            let gap_at_content = |value: &str| {
                cached_regex!(GAP_MARK_AT, r"^[^\p{L}\p{N}\s]{0,3}\s?\S{1,5}?[.,;:]+\s+")
                    .find(value)
                    .map_or(0, |found| found.end())
            };
            let gap_is_bad = |value: &str, multi: bool| {
                (multi && cached_regex!(GAP_K_SUB, r"^\(\s*\d").is_match(value))
                    || cached_regex!(GAP_BAD, r"^\W{0,3}(?:St|R\.?\s?S|BR|Sec|Art|Chap)\b").is_match(value)
                    || cached_regex!(GAP_LOWER, r"^\W{0,3}\p{Ll}").is_match(value)
                        && !if multi {
                            cached_regex!(GAP_SHORT_2, r"^\W{0,3}\p{Ll}{1,2}[.,]").is_match(value)
                        } else {
                            cached_regex!(GAP_SHORT_3, r"^\W{0,3}\p{Ll}{1,3}[.,]").is_match(value)
                        }
            };
            if one_gap && missing == 1 && found.is_empty() {
                let mark_re = gap_mark_re();
                let mut lines = window
                    .iter()
                    .enumerate()
                    .filter(|(_, (_, _, value))| !gap_is_bad(value, false) && mark_re.is_match(value));
                if let (Some((at, &(_, _, value))), None) = (lines.next(), lines.next()) {
                    found.push((0, at, gap_at_content(value)));
                }
            }
            if (2..=4).contains(&missing)
                && found.is_empty()
                && legal_structure_model::lever("count-gap-k")
            {
                let mark_re = gap_mark_re();
                let marked: Vec<(usize, &str)> = window
                    .iter()
                    .enumerate()
                    .filter(|(_, (_, _, value))| !gap_is_bad(value, true) && mark_re.is_match(value))
                    .map(|(at, &(_, _, value))| (at, value))
                    .collect();
                fn leading_token(value: &str) -> Option<&str> {
                    cached_regex!(GAP_K_TOKEN, r"^(\S{1,8}?)[.,;:]+\s")
                        .captures(value)
                        .and_then(|c| c.get(1))
                        .map(|m| m.as_str())
                }
                // (A mark printed wholly in figures names its own number: "4." in a gap of 23 and 24 is a list's item.)
                let legible = |n: usize, value: &str| {
                    leading_token(value)
                        .is_some_and(|token| token.bytes().all(|b| b.is_ascii_digit()) && token != out[n])
                };
                if marked.len() == missing && !marked.iter().enumerate().any(|(n, &(_, value))| legible(n, value)) {
                    found.extend(marked.iter().enumerate().map(|(n, &(at, value))| (n, at, gap_at_content(value))));
                } else {
                    let mut pairs: Vec<(usize, usize, usize)> = Vec::new();
                    for &(at, value) in &marked {
                        let Some(token) = leading_token(value) else { continue };
                        // (A token opening on a quotation mark is quoted matter running on, "“9, The Chief Justice", no number.)
                        if token.starts_with(['"', '\u{201c}', '\u{2018}', '\u{ab}']) {
                            continue;
                        }
                        let tail = token.trim_start_matches(|c: char| !c.is_ascii_digit());
                        if tail.is_empty() || tail.len() == token.len() || !tail.bytes().all(|b| b.is_ascii_digit()) {
                            continue;
                        }
                        let named: Vec<usize> = (0..missing).filter(|&n| out[n].ends_with(tail) && out[n] != tail).collect();
                        if let [n] = named[..] {
                            pairs.push((n, at, gap_at_content(value)));
                        }
                    }
                    for &(n, at, content) in &pairs {
                        if pairs.iter().filter(|other| other.0 == n).count() == 1 {
                            found.push((n, at, content));
                        }
                    }
                }
            }
            // (TEMP lever "count-garbled": one number missing and no tier naming a line, the one line of the gap where,
            // after a margin note's words, recognition printed the number's first figure and noise, its first subsection's
            // "(1)" after it: "Augment °f a   3*|(i)  jn  this  section" for 31. A legible number, "1." or "36", is none.)
            if missing == 1
                && found.is_empty()
                && legal_structure_model::lever("count-garbled")
            {
                if let Some(first) = out[0].chars().next().filter(char::is_ascii_digit) {
                    if let Ok(garbled) = regex::Regex::new(&format!(r"^(?:\S.{{0,40}}?\s)?{first}[^\d\s(.,]{{1,3}}\s*\((?:i|l|I|1)\)")) {
                        let mut lines = window.iter().enumerate().filter(|(_, (_, _, value))| garbled.is_match(value));
                        if let (Some((at, &(_, _, value))), None) = (lines.next(), lines.next()) {
                            // (Its words open at the misread "(i)", so that marker is read as its first subsection's.)
                            let content = garbled.find(value).map_or(0, |found| value[..found.end()].rfind('(').unwrap_or(found.end()));
                            found.push((0, at, content));
                        }
                    }
                }
            }
            for (n, at, content) in found {
                let (line, lead, _) = window[at];
                mark(line, lead, content, out[n].clone(), true);
            }
        }
        let ends = taken
            .windows(2)
            .filter(|pair| {
                source[numbers[pair[0]].line..numbers[pair[1]].line].iter().any(|line| {
                    let value = line.text.trim();
                    cached_regex!(ENDS, "[.;:][\"\u{201d})]?$").is_match(value) && !cached_regex!(ALONE, r"^\d+(\.\d+)*\.?$").is_match(value)
                })
            })
            .count();
        // (Taken numbers whose entry runs on into the next number within two lines: a contents list's entries. A section's
        // number alone in its margin, its text on the lines after, runs on further.)
        // (Under count-instruments: the taken numbers standing alone on their line. A contents list printing its numbers
        // alone ahead of Acts that print theirs inline is the volume's list, however long its entries' titles run.)
        let short = taken.iter().filter(|&&at| numbers[at].alone).count();
        counts.push((marks, taken.iter().map(|&at| numbers[at].label).collect(), ends, segment_at, short));
    }
    let mut marks = Vec::new();
    for k in 0..counts.len() {
        let (_, labels, ends, _, short) = &counts[k];
        let again = counts[k + 1..]
            .iter()
            .any(|(_, later, ..)| later.iter().filter(|label| labels.contains(label)).count() * 2 >= labels.len());
        // (Under count-instruments, a segment an instrument's title follows whose taken numbers mostly run on into the
        // next within two lines is the volume's contents list, "23" / "25" over the Acts.)
        // (Nearly all its numbers alone, nine in ten, and a later instrument's own count printing nearly all of its inline.)
        let inline_after = counts[k + 1..].iter().any(|(_, later, _, at, alone)| {
            titled_segments.contains(at) && later.len() >= 3 && *alone * 10 <= later.len()
        });
        if instruments && inline_after && *short * 10 >= labels.len() * 9 {
            // TEMP diagnostic (remove before landing; prints only with LEGALPDF_DEBUG_GAPS set).
            if std::env::var_os("LEGALPDF_DEBUG_GAPS").is_some() {
                eprintln!("CONTENTS dropped {} numbers, first {:?} lines {:?}", labels.len(), labels.iter().take(8).collect::<Vec<_>>(),
                    counts[k].0.iter().take(4).map(|(line, _)| source[*line].text.chars().take(30).chain(" | ".chars()).chain(source.get(line + 1).map_or("", |next| next.text).chars().take(40)).collect::<String>()).collect::<Vec<_>>());
            }
            continue;
        }
        if second && again && ends * 4 <= labels.len().saturating_sub(1) {
            continue;
        }
        marks.extend(counts[k].0.iter().cloned());
    }
    if related {
        for index in 0..source.len() {
            let (_, heading) = trimmed(&source[index]);
            let Some(named) = cached_regex!(
                NAMED,
                r"^[\u{2014}\u{2013}\-]\s*\d{4},\s*(?:c|ch)\.\s*[\p{L}\p{N}.\-]+,\s*(?:ss?|art)\.\s*(\d{1,3}(?:\.\d{1,3})*)"
            )
            .captures(heading) else {
                continue;
            };
            let found = (index + 1..(index + 5).min(source.len())).find_map(|next| {
                let (lead, value) = trimmed(&source[next]);
                let (label, form, subsection, at) = counted_number(value)?;
                (label == &named[1] && subsection.is_none_or(|number| number == "1")).then(|| (next, lead, at, label.to_owned(), form))
            });
            if let Some((next, lead, at, label, form)) = found {
                if !marks.iter().any(|(line, _)| *line == next) {
                    let period = matches!(form, NumberForm::Period | NumberForm::Comma);
                    marks.push((next, counted_mark(text, &source[next], lead, at, label, period)));
                }
            }
        }
    }
    let mut marks: Vec<SectionMark> = marks.into_iter().map(|(_, mark)| mark).collect();
    marks.sort_by_key(|mark| mark.start);
    marks
}

/// Which of the count's later rules are on (TEMP levers "count-2", "count-gaps", "count-related"; remove before landing).
#[derive(Clone, Copy, Default)]
pub(super) struct CountRules {
    pub second: bool,
    pub gaps: bool,
    /// TEMP lever "count-gaps-2": the looser forms of a restored number (`opens_on`).
    pub loose: bool,
    /// TEMP lever "count-gaps-10": gaps of up to ten numbers for the looser forms.
    pub wide: bool,
    /// TEMP lever "count-gap-one": one number missing, the one line of its gap that opens on a short mark.
    pub one_gap: bool,
    pub related: bool,
}

/// A count's mark for the section a line opens: `lead` what stands before its number, `at` where its words open after it.
fn counted_mark(text: &ScalarText<'_>, line: &Line<'_>, lead: usize, at: usize, label: String, period: bool) -> SectionMark {
    SectionMark {
        style: section_style(&label, period),
        label,
        start: text.utf16_of_byte(line.byte_start + lead),
        content_start: text.utf16_of_byte(line.byte_start + lead + at),
        family: if period { SectionFamily::DotTerm } else { SectionFamily::Bare },
        aliases: Vec::new(),
    }
}

/// How a line opens on a number its count leaves out (`digits`), and where its words open: on the number as printed
/// (true), a stray mark or two before it aside, then a stop or a comma (or neither) and its text, which opens on a
/// capital or a quotation mark, prints the number again ("148. 148 No person") or is its subsection (1); or on a mark of
/// the number's length one character off it (false: a figure among its characters, the letters recognition confuses
/// with figures read as them), then a stop or a comma, a space and a capital. None otherwise: a sentence run on from the
/// line above ("13. of this By-Law"), a range ("14-16"), a quoted section's number.
/// (`loose`, TEMP lever "count-gaps-2": the number as printed may be followed by any stops, commas, colons or dashes,
/// "81,", "59-", "67 ..", where words that open in lower case do not follow; a mark may stand for it whose characters are
/// figures or letters and signs recognition prints for figures ("Itt," 111, "1co." 100, "&4." 54), one of them read
/// right, at most one wrong (two of three or more), then stops and no lower-case word; never a quoted or bracketed
/// number, and never "/".)
fn opens_on(value: &str, digits: &str, loose: bool) -> Option<(bool, usize)> {
    if loose {
        return loose_opens_on(value, digits);
    }
    let lead = cached_regex!(STRAY, "^(?:[^\\p{L}\\p{N}\\s(\"\u{201c}\u{201d}\u{2018}\u{2019}'\u{ab}\u{bb}]\\s*){0,2}")
        .find(value)
        .map_or(0, |found| found.end());
    let rest = &value[lead..];
    if let Some(after) = rest.strip_prefix(digits) {
        let printed = lead + digits.len();
        if let Some(tail) = cached_regex!(TAIL, r"^([.,:]?)(?:\s+|$)").captures(after) {
            let text = &after[tail.get(0).unwrap().end()..];
            let stopped = !tail[1].is_empty();
            let opens = text.starts_with(|c: char| c.is_uppercase() || matches!(c, '"' | '\u{201c}' | '\u{2018}'));
            if !text.starts_with(char::is_lowercase) && (text.is_empty() && stopped || opens || stopped && text.starts_with(digits)) {
                return Some((true, printed + tail.get(0).unwrap().end()));
            }
        }
        if let Some(first) = cached_regex!(FIRST, r"^[.,]?\s*[\u{2014}\u{2013}\-]{0,2}\s*(\(\s*1\s*\))").captures(after) {
            return Some((true, printed + first.get(1).unwrap().start()));
        }
    }
    let mark = cached_regex!(MARK, "^(\\S{1,4}?)[.,]\\s+[\\p{Lu}\"\u{201c}\u{2018}(]").captures(rest)?;
    let (body, wanted): (Vec<char>, Vec<char>) = (mark[1].chars().collect(), digits.chars().collect());
    if body.len() != wanted.len()
        || body.len() < 2
        || !body.iter().any(char::is_ascii_digit)
        || body.iter().any(|c| "\"\u{201c}\u{201d}\u{2018}\u{2019}'\u{ab}\u{bb}()[]".contains(*c))
    {
        return None;
    }
    let like = |c: char| match c {
        'I' | 'l' | 'i' | '|' | '!' => '1',
        'O' | 'o' | 'Q' | 'D' => '0',
        'S' | 's' => '5',
        'B' => '8',
        'G' | 'b' => '6',
        'Z' | 'z' => '2',
        'g' | 'q' => '9',
        other => other,
    };
    let read = body.iter().zip(&wanted).filter(|(c, digit)| like(**c) == **digit).count();
    let last = mark.get(0).unwrap().as_str().chars().next_back().map_or(0, char::len_utf8);
    (body.len() - read <= 1 && read >= 1).then_some((false, lead + mark.get(0).unwrap().end() - last))
}

fn loose_opens_on(value: &str, digits: &str) -> Option<(bool, usize)> {
    let lead = cached_regex!(LOOSE_STRAY, "^(?:[^\\p{L}\\p{N}\\s(\"\u{201c}\u{201d}\u{2018}\u{2019}'\u{ab}\u{bb}/]\\s*){0,2}")
        .find(value)
        .map_or(0, |found| found.end());
    let rest = &value[lead..];
    if let Some(after) = rest.strip_prefix(digits).filter(|after| !after.starts_with(|c: char| c.is_ascii_digit())) {
        if let Some(tail) = cached_regex!(LOOSE_TAIL, r"^([.,:\-\u{2014}]*)(?:\s+|$)").captures(after).filter(|_| !after.starts_with(".")
            || !after[1..].starts_with(|c: char| c.is_ascii_digit()))
        {
            let text = &after[tail.get(0).unwrap().end()..];
            // (A folio "- 12 -" has only a dash after its number.)
            let folio = !text.is_empty() && text.chars().all(|c| matches!(c, '-' | '\u{2013}' | '\u{2014}' | ' '));
            if !text.starts_with(char::is_lowercase) && !folio && (!text.is_empty() || !tail[1].is_empty()) {
                return Some((true, lead + digits.len() + tail.get(0).unwrap().end()));
            }
        }
    }
    // (The number printed after a margin note's words joined onto its line, one to five words with no figure and no
    // quotation mark: "Appointment : 127. In", "Proof  of  service  46  For", "the Council | (42.".)
    if !value.starts_with(|c: char| c.is_ascii_digit()) {
        let words = value.split_whitespace().take(6).collect::<Vec<_>>();
        for (at, word) in words.iter().enumerate().skip(1) {
            let token = word.trim_start_matches(['(', '|', ':']);
            let before = &words[..at];
            if before.iter().any(|w| w.chars().any(|c| c.is_ascii_digit() || "\"\u{201c}\u{201d}\u{2018}\u{2019}'".contains(c))) {
                break;
            }
            let Some(after) = token.strip_prefix(digits).filter(|after| !after.starts_with(|c: char| c.is_ascii_digit())) else { continue };
            let place = value.find(word).unwrap_or(0) + (word.len() - token.len()) + digits.len();
            let rest = &value[place..];
            let tail = cached_regex!(INLINE_TAIL, r"^(?:[.,]+\s*|\s*\(\s*1\s*\)\s*|\s{2,})").find(rest).map(|found| found.end());
            if let Some(end) = tail.filter(|_| !after.is_empty() || rest.starts_with("  ")) {
                if rest[end..].starts_with(|c: char| c.is_uppercase() || matches!(c, '"' | '\u{201c}' | '(')) {
                    // (Its words open at its subsection's "(1)" where one follows it, so that marker is read.)
                    let open = rest[..end].find('(').unwrap_or(end);
                    return Some((false, place + open));
                }
            }
        }
    }
    let mark = cached_regex!(LOOSE_MARK, r"^(\S{1,4}?)[.,:]+(?:\s+|$)").captures(rest)?;
    let words = &rest[mark.get(0).unwrap().end()..];
    if words.starts_with(char::is_lowercase) {
        return None;
    }
    let like = |c: char| match c {
        'I' | 'l' | 'i' | '|' | '!' | 't' | 'f' | 'T' | 'E' | '£' => Some('1'),
        'O' | 'o' | 'Q' | 'D' | 'C' | 'c' => Some('0'),
        'S' | 's' | '$' => Some('5'),
        'B' | '&' | '%' => Some('8'),
        'G' | 'b' | '@' => Some('6'),
        'Z' | 'z' => Some('2'),
        'g' | 'q' => Some('9'),
        'A' => Some('4'),
        c if c.is_ascii_digit() => Some(c),
        _ => None,
    };
    let (body, wanted): (Vec<char>, Vec<char>) = (mark[1].chars().collect(), digits.chars().collect());
    if body.len() != wanted.len() || body.len() < 2 || body.iter().any(|c| like(*c).is_none()) {
        return None;
    }
    let read = body.iter().zip(&wanted).filter(|(c, digit)| like(**c) == Some(**digit)).count();
    let off = body.len() - read;
    (read >= 1 && (off <= 1 || body.len() >= 3 && off <= 2)).then_some((false, lead + mark.get(0).unwrap().end()))
}

pub(crate) fn dotted_order<'a>(labels: impl Iterator<Item = &'a str>) -> Option<bool> {
    let mut dotted = labels.filter(|value| value.contains('.') && !value.contains('-'));
    let Some(mut prior) = dotted.next() else {
        return Some(false);
    };
    let (mut component, mut fraction, mut different) = (0, 0, false);
    for value in dotted {
        let component_order = compare_labels(prior, value, false);
        let fraction_order = compare_labels(prior, value, true);
        component += usize::from(component_order.is_gt());
        fraction += usize::from(fraction_order.is_gt());
        different |= component_order != fraction_order;
        prior = value;
    }
    if component != fraction {
        return Some(fraction < component);
    }
    (!different).then_some(false)
}

pub(super) fn emphasis_sections(text: &ScalarText<'_>, source: &[Line<'_>]) -> Vec<SectionMark> {
    if !text.value.contains("**") {
        return Vec::new();
    }
    let mut candidates = Vec::new();
    for line in source {
        let lead = leading_ascii_space(line.text);
        let value = &line.text[lead..];
        let Some(value) = value.strip_prefix("**") else {
            continue;
        };
        let Some((label, length)) = provision_label(value) else {
            continue;
        };
        if !value[length..].starts_with("**") {
            continue;
        }
        let rest = &value[length + 2..];
        if !rest.is_empty() && !rest.starts_with([' ', '\t']) {
            continue;
        }
        candidates.push(SectionMark {
            label: label.to_owned(),
            start: line.start + lead,
            content_start: line.start
                + lead
                + 2
                + label.len()
                + 2
                + leading_ascii_space(rest),
            style: section_style(label, false),
            family: SectionFamily::Emphasis,
            aliases: Vec::new(),
        });
    }
    let Some(first) = candidates.first() else {
        return candidates;
    };
    let numeric = first
        .label
        .starts_with(|value: char| value.is_ascii_digit());
    candidates.retain(|value| {
        value
            .label
            .starts_with(|character: char| character.is_ascii_digit())
            == numeric
    });
    let Some(fraction) = dotted_order(candidates.iter().map(|mark| mark.label.as_str())) else {
        return Vec::new();
    };
    let mut result = Vec::<SectionMark>::new();
    for marker in candidates {
        if result
            .last()
            .is_none_or(|prior| compare_labels(&marker.label, &prior.label, fraction).is_gt())
        {
            result.push(marker);
        }
    }
    let length = text.utf16_len();
    let start = result[0].start;
    if start as f64 / length.max(1) as f64 > 0.7
        || (length - start) as f64 / (length.max(1) as f64) < 0.1
    {
        Vec::new()
    } else {
        result
    }
}

pub(super) fn status_sections(text: &ScalarText<'_>, allow_hyphen: bool) -> Vec<SectionMark> {
    let regex = cached_regex!(
        VALUE,
        r"(?imu)^[ \t]*(?:\*\*)?(\d{1,4})(?:[ \t]+(?:to|through|and|à|a|et)[ \t]+|[ \t]*([-–—])[ \t]*)(\d{1,4})(?:\*\*)?[ \t]*[,;:]?[ \t]*(?:\[[ \t]*)?(?:repealed|revoked|abrog(?:ated|é|ée|és|ées)|renumbered|spent|not (?:yet )?in force|omitted)\b"
    );
    // A range is read within its line: the grammar crosses no line break. It opens its line with
    // its first number, after spaces and emphasis; a number in other digits than ASCII reads as
    // none, so only a line opening with an ASCII digit is tried.
    let mut line_start = 0;
    text.value
        .split('\n')
        .filter_map(|line| {
            let start = line_start;
            line_start += line.len() + 1;
            let opening = line.trim_start_matches([' ', '\t']);
            let opening = opening.strip_prefix("**").unwrap_or(opening);
            opening
                .as_bytes()
                .first()
                .is_some_and(u8::is_ascii_digit)
                .then(|| regex.captures(line).map(|capture| (start, capture)))
                .flatten()
        })
        .filter_map(|(line_start, capture)| {
            if allow_hyphen && capture.get(2).is_some() {
                return None;
            }
            let from = capture[1].parse::<u32>().ok()?;
            let to = capture[3].parse::<u32>().ok()?;
            if from >= to || to > from + 400 {
                return None;
            }
            let whole = capture.get(0).unwrap();
            Some(SectionMark {
                label: from.to_string(),
                start: text.utf16_of_byte(line_start + whole.start() + leading_ascii_space(whole.as_str())),
                content_start: text.utf16_of_byte(line_start + whole.end()),
                style: SectionStyle::Integer,
                family: SectionFamily::Range,
                aliases: (from + 1..=to).map(|value| value.to_string()).collect(),
            })
        })
        .collect()
}

pub(super) fn coherent_sections(marks: &[SectionMark]) -> bool {
    let Some(fraction) = dotted_order(marks.iter().map(|mark| mark.label.as_str())) else {
        return false;
    };
    marks
        .windows(2)
        .all(|pair| compare_labels(&pair[0].label, &pair[1].label, fraction).is_lt())
}

pub(super) fn selected_sections(text: &ScalarText<'_>, allow_hyphen: bool) -> Vec<SectionMark> {
    let source = lines(text).collect::<Vec<_>>();
    let emphasis = emphasis_sections(text, &source);
    let flat = statute_spine_from_lines(text, allow_hyphen, &source, true);
    let mut selected = if emphasis.is_empty() {
        flat
    } else if flat.is_empty() {
        emphasis
    } else {
        let occurrences = emphasis
            .iter()
            .map(|value| (value.label.to_ascii_lowercase(), value.content_start))
            .collect::<HashSet<_>>();
        if !flat.iter().any(|value| {
            occurrences.contains(&(value.label.to_ascii_lowercase(), value.content_start))
        }) {
            emphasis
        } else {
            let mut labels = flat
                .into_iter()
                .map(|value| (value.label.to_ascii_lowercase(), value))
                .collect::<HashMap<_, _>>();
            for marker in emphasis.iter().cloned() {
                let key = marker.label.to_ascii_lowercase();
                if labels
                    .get(&key)
                    .is_none_or(|value| value.content_start == marker.content_start)
                {
                    labels.insert(key, marker);
                }
            }
            let mut combined = labels.into_values().collect::<Vec<_>>();
            combined.sort_by_key(|value| value.start);
            if coherent_sections(&combined) {
                combined
            } else {
                emphasis
            }
        }
    };
    let ranges = status_sections(text, allow_hyphen);
    if !ranges.is_empty() {
        let mut labels = selected
            .iter()
            .cloned()
            .map(|value| (value.label.to_ascii_lowercase(), value))
            .collect::<HashMap<_, _>>();
        for marker in ranges {
            for alias in &marker.aliases {
                labels.remove(&alias.to_ascii_lowercase());
            }
            labels.insert(marker.label.to_ascii_lowercase(), marker);
        }
        let mut combined = labels.into_values().collect::<Vec<_>>();
        combined.sort_by_key(|value| value.start);
        if coherent_sections(&combined) {
            selected = combined;
        }
    }
    selected
}

/// A year-shaped section label ("2007 Convention", "1973" in a history or schedule line) that jumps
/// from a section below 1000 with no neighbouring number is text, not a section; genuine runs such
/// as 1799, 1800, 1801 keep their neighbours.
pub(super) fn drop_isolated_year_sections(marks: Vec<SectionMark>) -> Vec<SectionMark> {
    let leading = |mark: &SectionMark| {
        mark.label.split(['.', '-']).next().and_then(|value| {
            value
                .trim_end_matches(|c: char| c.is_ascii_alphabetic())
                .parse::<u32>()
                .ok()
        })
    };
    let values = marks.iter().map(leading).collect::<Vec<_>>();
    // Nearest candidates with a different label; repeated lines of the same text do not vouch.
    let neighbour = |index: usize, forward: bool| {
        let label = &marks[index].label;
        let mut cursor = index;
        loop {
            cursor = if forward {
                cursor + 1
            } else {
                cursor.checked_sub(1)?
            };
            let mark = marks.get(cursor)?;
            if &mark.label != label {
                return values[cursor];
            }
        }
    };
    let keep = (0..marks.len())
        .map(|index| {
            let Some(year) = values[index].filter(|_| marks[index].label.len() == 4) else {
                return true;
            };
            let near = |value: Option<u32>| value.is_some_and(|value| value.abs_diff(year) <= 3);
            let (previous, next) = (neighbour(index, false), neighbour(index, true));
            !((1800..=2099).contains(&year)
                && previous.is_some_and(|value| value < 1000)
                && !near(previous)
                && !near(next))
        })
        .collect::<Vec<_>>();
    let marks = marks
        .into_iter()
        .zip(keep)
        .filter_map(|(mark, keep)| keep.then_some(mark))
        .collect::<Vec<_>>();
    drop_integer_spikes(marks)
}

/// A lone far jump in a run of plain integer sections ("… 204, 900, 205 …", a wrapped line or
/// table row) would otherwise strand every later section in a separate run.
pub(super) fn drop_integer_spikes(marks: Vec<SectionMark>) -> Vec<SectionMark> {
    let integer = |mark: &SectionMark| {
        mark.label
            .bytes()
            .all(|byte| byte.is_ascii_digit())
            .then(|| mark.label.parse::<u32>().ok())
            .flatten()
    };
    let positions = (0..marks.len())
        .filter(|&index| integer(&marks[index]).is_some())
        .collect::<Vec<_>>();
    let mut spikes = HashSet::new();
    // The run must visibly continue for two steps after the spike.
    for window in positions.windows(4) {
        let [a, x, b, c] = [window[0], window[1], window[2], window[3]]
            .map(|index| integer(&marks[index]).unwrap());
        if a < b && b <= a + 3 && b < c && c <= b + 3 && x > b.saturating_add(20) {
            spikes.insert(window[1]);
        }
    }
    marks
        .into_iter()
        .enumerate()
        .filter_map(|(index, mark)| (!spikes.contains(&index)).then_some(mark))
        .collect()
}


/// Where a provider's markdown opens a schedule between `from` and `end` ("## Schedule 1", "## SCHEDULE I —
/// (Section 2)", "## Schedule Reference Generating Unit …"), else `end`: a provision ends where a schedule begins. A
/// heading that only names one ("### Schedule of rates") is a marginal note.
pub(super) fn schedule_start(text: &ScalarText<'_>, from: usize, end: usize) -> usize {
    let heading = cached_regex!(
        VALUE,
        r"^[ \t]*#{1,6}[ \t]+(?:SCHEDULE|Schedule|ANNEX|Annex)(?:[ \t]*$|[ \t]*[^a-z \t])"
    );
    let index = text.lines();
    let first = index.partition_point(|line| line[2] <= from);
    let last = index.partition_point(|line| line[2] < end);
    index[first..last.max(first)]
        .iter()
        .find(|line| heading.is_match(&text.value[line[0]..line[1]]))
        .map_or(end, |line| line[2])
}

pub(super) fn detect_legislation(
    text: &ScalarText<'_>,
    allow_hyphenated_sections: bool,
    native_claims: &[StructureNode],
) -> Vec<StructureNode> {
    let sections = selected_sections(text, allow_hyphenated_sections);
    let merge_native = native_claims
        .iter()
        .any(|claim| claim.kind == NodeKind::Section && claim.parent_id.is_none());
    let mut result = Vec::new();
    let mut parent_blocks = HashMap::<String, Vec<usize>>::new();
    for (index, section) in sections.iter().enumerate() {
        let end = sections
            .get(index + 1)
            .map_or(text.utf16_len(), |value| value.start);
        let end = schedule_start(text, section.content_start, end);
        let mut top = grammar_section(section.start, "section", section.label.clone(), None, section.content_start, None);
        top.range.end = end;
        top.aliases = (!section.aliases.is_empty()).then(|| section.aliases.clone());
        let parent = top.fragment().unwrap();
        let children = enumerated_children(
            text,
            section.start..end,
            "section",
            &section.label,
            &top.id,
            section.content_start,
            matches!(section.family, SectionFamily::Bare | SectionFamily::DotTerm),
            None,
        );
        result.push(top);
        if merge_native && !children.is_empty() {
            parent_blocks
                .entry(parent.to_ascii_lowercase())
                .or_default()
                .extend(result.len()..result.len() + children.len());
        }
        result.extend(children);
    }
    if !merge_native {
        return result;
    }
    let mut retained = vec![true; result.len()];
    for claim in native_claims
        .iter()
        .filter(|claim| claim.kind == NodeKind::Section && claim.parent_id.is_none())
    {
        let Some(label) = claim.label.as_deref().filter(|_| claim.locator_kind.as_deref() == Some("section")) else {
            continue;
        };
        if !provision_label(label).is_some_and(|(value, end)| value == label && end == label.len())
        {
            continue;
        }
        let value = text
            .slice_utf16(claim.range.start..claim.range.end)
            .expect("native claim range is bounded");
        let lead = leading_ascii_space(value);
        let content_start = value[lead..]
            .strip_prefix(label)
            .map_or(claim.range.start, |_| {
                claim.range.start + lead + label.len()
            });
        let parent = claim.fragment().unwrap();
        let children = enumerated_children(
            text,
            claim.range.start..claim.range.end,
            "section",
            label,
            &claim.id,
            content_start,
            false,
            Some(label),
        );
        let positions = parent_blocks
            .entry(parent.to_ascii_lowercase())
            .or_default();
        for &index in positions.iter() {
            let block = &result[index];
            if retained[index]
                && block.range.start >= claim.range.start
                && block.range.end <= claim.range.end
            {
                retained[index] = false;
            }
        }
        positions.extend(result.len()..result.len() + children.len());
        retained.resize(result.len() + children.len(), true);
        result.extend(children);
    }
    let mut retained = retained.into_iter();
    result.retain(|_| retained.next().unwrap());
    result
}
