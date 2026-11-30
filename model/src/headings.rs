//! Format-agnostic heading series classification and outline hierarchy normalization.
//! Shared identically across PDF, DOCX, HTML, and OCR structure builders.

use crate::{NodeKind, PrimaryRole, ScalarText, StructureNode};
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum HeadingSeries {
    Decimal(usize),
    UpperRoman(u8),
    UpperAlpha(u8),
    Arabic(u8),
    LowerRoman(u8),
    LowerAlpha(u8),
}

impl HeadingSeries {
    fn rank_weight(self) -> Option<u8> {
        match self {
            HeadingSeries::Decimal(_) => None,
            HeadingSeries::UpperRoman(_) => Some(1),
            HeadingSeries::UpperAlpha(_) | HeadingSeries::Arabic(_) => Some(2),
            HeadingSeries::LowerRoman(_) | HeadingSeries::LowerAlpha(_) => Some(3),
        }
    }
}

pub fn is_ascii_roman(tok: &str, uppercase: bool) -> bool {
    if !(1..=6).contains(&tok.len()) {
        return false;
    }
    let up = tok.to_ascii_uppercase();
    let case_ok = if uppercase {
        tok.bytes().all(|b| b.is_ascii_uppercase())
    } else {
        tok.bytes().all(|b| b.is_ascii_lowercase())
    };
    case_ok
        && matches!(
            up.as_str(),
            "I" | "II" | "III" | "IV" | "V" | "VI" | "VII" | "VIII" | "IX" | "X"
                | "XI" | "XII" | "XIII" | "XIV" | "XV" | "XVI" | "XVII" | "XVIII"
                | "XIX" | "XX"
        )
}

pub fn strip_division_prefix(t: &str) -> (&str, bool) {
    for kw in [
        "PART ", "Part ", "PARTIE ", "Partie ", "SECTION ", "Section ", "CHAPTER ", "Chapter ",
        "CHAPITRE ", "Chapitre ",
    ] {
        if let Some(rest) = t.strip_prefix(kw) {
            return (rest.trim_start(), true);
        }
    }
    (t, false)
}

fn classify_kerning_split_roman(t: &str) -> Option<(HeadingSeries, String)> {
    let bytes = t.as_bytes();
    let mut end = 0usize;
    while end < bytes.len() && matches!(bytes[end], b'I' | b'V' | b'X' | b' ') {
        end += 1;
    }
    let core = t[..end].trim_end();
    if core.is_empty() || !core.contains(' ') {
        return None;
    }
    let rest = &t[core.len()..];
    let (delim_style, after_delim) = if let Some(after) = rest.strip_prefix('.') {
        (0u8, after)
    } else if let Some(after) = rest.strip_prefix(')') {
        (1u8, after)
    } else {
        return None;
    };
    if !after_delim.is_empty() && !after_delim.starts_with(char::is_whitespace) {
        return None;
    }
    if !core
        .split_whitespace()
        .all(|part| !part.is_empty() && part.bytes().all(|b| matches!(b, b'I' | b'V' | b'X')))
    {
        return None;
    }
    let compact: String = core
        .chars()
        .filter(|&c| matches!(c, 'I' | 'V' | 'X'))
        .collect();
    (compact.len() >= 2 && is_ascii_roman(&compact, true))
        .then_some((HeadingSeries::UpperRoman(delim_style), compact))
}

pub fn classify_heading_series(text: &str) -> Option<(HeadingSeries, String)> {
    let t0 = text.trim();
    if t0.is_empty() {
        return None;
    }
    // 1. Hierarchical decimal numbering (`1.1`, `1.2.1`, etc.)
    let lead_dec: String = t0
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect();
    if lead_dec.contains('.') {
        let stripped = lead_dec.trim_end_matches('.');
        let segs: Vec<&str> = stripped.split('.').collect();
        if segs.len() >= 2
            && segs
                .iter()
                .all(|s| !s.is_empty() && s.len() <= 3 && s.bytes().all(|b| b.is_ascii_digit()))
        {
            let rest = &t0[lead_dec.len()..];
            if rest.is_empty()
                || rest.starts_with(char::is_whitespace)
                || rest.starts_with([':', '-', '\u{2013}', '\u{2014}'])
            {
                return Some((HeadingSeries::Decimal(segs.len().min(5)), stripped.to_owned()));
            }
        }
    }
    // 1b. Composite 2-level markers (`II.1`, `IV.2`, `3.A.`, `5.A`)
    let lead_comp: String = t0
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '.')
        .collect();
    if lead_comp.contains('.') {
        let stripped = lead_comp.trim_end_matches('.');
        let segs: Vec<&str> = stripped.split('.').collect();
        if segs.len() == 2 {
            let (a, b) = (segs[0], segs[1]);
            let is_comp = (is_ascii_roman(a, true)
                && !b.is_empty()
                && b.len() <= 2
                && b.bytes().all(|c| c.is_ascii_digit()))
                || (!a.is_empty()
                    && a.len() <= 2
                    && a.bytes().all(|c| c.is_ascii_digit())
                    && b.len() == 1
                    && b.bytes().all(|c| c.is_ascii_uppercase()));
            if is_comp {
                let rest = &t0[lead_comp.len()..];
                if rest.is_empty()
                    || rest.starts_with(char::is_whitespace)
                    || rest.starts_with([':', '-', '\u{2013}', '\u{2014}'])
                {
                    return Some((HeadingSeries::Decimal(2), stripped.to_owned()));
                }
            }
        }
    }
    // 2. Parenthesized `(I)`, `(A)`, `(1)`, `(i)`, `(a)`
    if let Some(after_open) = t0.strip_prefix('(') {
        if let Some((inner, after_close)) = after_open.split_once(')') {
            let tok = inner.trim();
            if (1..=6).contains(&tok.len())
                && (after_close.is_empty()
                    || after_close.starts_with(char::is_whitespace)
                    || after_close.starts_with(['.', ':']))
            {
                if tok.bytes().all(|b| b.is_ascii_digit()) && tok.len() <= 2 {
                    return Some((HeadingSeries::Arabic(2), tok.to_owned()));
                }
                if is_ascii_roman(tok, true) {
                    return Some((HeadingSeries::UpperRoman(2), tok.to_owned()));
                }
                if tok.len() == 1 && tok.bytes().all(|b| b.is_ascii_uppercase()) {
                    return Some((HeadingSeries::UpperAlpha(2), tok.to_owned()));
                }
                if is_ascii_roman(tok, false) {
                    return Some((HeadingSeries::LowerRoman(2), tok.to_owned()));
                }
                if tok.len() == 1 && tok.bytes().all(|b| b.is_ascii_lowercase()) {
                    return Some((HeadingSeries::LowerAlpha(2), tok.to_owned()));
                }
            }
        }
    }
    // 3. `I.`, `PART I.`, `A.`, `A)`, `1.`, `1)`, `i.`, `a.`
    let (t, had_div_kw) = strip_division_prefix(t0);
    if let Some(hit) = classify_kerning_split_roman(t) {
        return Some(hit);
    }
    let end = t
        .char_indices()
        .find(|&(_, c)| {
            matches!(c, '.' | ')' | ':' | '-' | '\u{2013}' | '\u{2014}') || c.is_whitespace()
        })
        .map_or(t.len(), |(i, _)| i);
    if end == 0 || end > 6 {
        return None;
    }
    let tok = &t[..end];
    let delim_ch = t[end..].chars().next();
    let rest = delim_ch.map_or("", |c| &t[end + c.len_utf8()..]);
    let delim_style = match delim_ch {
        Some(')') => 1u8,
        Some('.' | ':') => 0u8,
        Some('-' | '\u{2013}' | '\u{2014}')
            if had_div_kw
                || is_ascii_roman(tok, true)
                || tok.bytes().all(|b| b.is_ascii_digit()) =>
        {
            0u8
        }
        Some(c) if c.is_whitespace() => {
            if !had_div_kw && !is_ascii_roman(tok, true) {
                return None;
            }
            let first_rest = rest.trim_start().chars().next();
            if tok == "I" && first_rest.is_some_and(char::is_lowercase) {
                return None;
            }
            if !had_div_kw
                && !first_rest.is_some_and(|c| c.is_uppercase() || c.is_ascii_digit())
            {
                return None;
            }
            0u8
        }
        None if had_div_kw => 0u8,
        _ => return None,
    };
    // Guard against acronyms/abbreviations like `U.S. Policy` or `A.M.`.
    if delim_ch == Some('.') && tok.len() == 1 {
        let mut rchars = rest.chars();
        if rchars.next().is_some_and(|c| c.is_ascii_alphabetic()) && rchars.next() == Some('.') {
            return None;
        }
    }
    // For unspaced `.X` (e.g. `1.Entering the Field`), require `X` is alphabetic (not digit) and delim was `.` or `)`.
    if !rest.is_empty() && !rest.starts_with(char::is_whitespace) && delim_ch == Some('.') {
        let next_c = rest.chars().next();
        if !next_c.is_some_and(char::is_alphabetic) {
            return None;
        }
    }
    if tok.bytes().all(|b| b.is_ascii_digit()) && tok.len() <= 2 {
        return Some((HeadingSeries::Arabic(delim_style), tok.to_owned()));
    }
    if is_ascii_roman(tok, true) {
        return Some((HeadingSeries::UpperRoman(delim_style), tok.to_owned()));
    }
    if tok.len() == 1 && tok.bytes().all(|b| b.is_ascii_uppercase()) && !had_div_kw {
        return Some((HeadingSeries::UpperAlpha(delim_style), tok.to_owned()));
    }
    if is_ascii_roman(tok, false) && !had_div_kw {
        return Some((HeadingSeries::LowerRoman(delim_style), tok.to_owned()));
    }
    if tok.len() == 1 && tok.bytes().all(|b| b.is_ascii_lowercase()) && !had_div_kw {
        return Some((HeadingSeries::LowerAlpha(delim_style), tok.to_owned()));
    }
    None
}

pub fn is_canonical_top_heading(text: &str) -> bool {
    let cleaned = text
        .trim()
        .trim_end_matches(|c: char| {
            matches!(c, '.' | ':' | '-' | '\u{2013}' | '\u{2014}') || c.is_whitespace()
        })
        .to_ascii_lowercase();
    matches!(
        cleaned.as_str(),
        "abstract"
            | "résumé"
            | "resume"
            | "introduction"
            | "conclusion"
            | "conclusions"
            | "bibliography"
            | "bibliographie"
            | "appendix"
            | "annexe"
            | "postscript"
            | "epilogue"
            | "table des matières"
            | "table des matieres"
            | "table of contents"
    )
}

pub fn normalize_heading_hierarchy(
    nodes: &mut [StructureNode],
    text: &str,
    levels: &mut HashMap<String, usize>,
) -> Vec<(usize, usize)> {
    let mut indices: Vec<usize> = Vec::new();
    let mut series_list: Vec<Option<(HeadingSeries, String)>> = Vec::new();
    let mut is_canon: Vec<bool> = Vec::new();
    let text_view = ScalarText::new(text);

    for (ni, n) in nodes.iter().enumerate() {
        if n.kind != NodeKind::Heading
            || n.grammar.as_deref() == Some("contents")
            || matches!(
                n.role,
                Some(PrimaryRole::Furniture | PrimaryRole::PageLabel | PrimaryRole::LineLabel)
            )
        {
            continue;
        }
        let h_txt = text_view
            .slice_utf16(n.range.start..n.range.end)
            .unwrap_or("");
        indices.push(ni);
        series_list.push(classify_heading_series(h_txt));
        is_canon.push(is_canonical_top_heading(h_txt));
    }
    if indices.is_empty() {
        return Vec::new();
    }

    // Disambiguate ambiguous single-letter Roman markers (`I`, `i`, `V`, `v`, `X`, `x`) when alpha context is present without Roman `II`/`ii`.
    for delim in 0u8..=2u8 {
        let has_multi_upper_roman = series_list
            .iter()
            .flatten()
            .any(|(s, tok)| *s == HeadingSeries::UpperRoman(delim) && tok.len() >= 2);
        let has_upper_alpha_h = series_list
            .iter()
            .flatten()
            .any(|(s, tok)| *s == HeadingSeries::UpperAlpha(delim) && matches!(tok.as_str(), "G" | "H"));
        if !has_multi_upper_roman && has_upper_alpha_h {
            for item in &mut series_list {
                if let Some((s, tok)) = item {
                    if *s == HeadingSeries::UpperRoman(delim) && tok.len() == 1 {
                        *s = HeadingSeries::UpperAlpha(delim);
                    }
                }
            }
        }
        let has_multi_lower_roman = series_list
            .iter()
            .flatten()
            .any(|(s, tok)| *s == HeadingSeries::LowerRoman(delim) && tok.len() >= 2);
        let has_lower_alpha_h = series_list
            .iter()
            .flatten()
            .any(|(s, tok)| *s == HeadingSeries::LowerAlpha(delim) && matches!(tok.as_str(), "g" | "h"));
        if !has_multi_lower_roman && has_lower_alpha_h {
            for item in &mut series_list {
                if let Some((s, tok)) = item {
                    if *s == HeadingSeries::LowerRoman(delim) && tok.len() == 1 {
                        *s = HeadingSeries::LowerAlpha(delim);
                    }
                }
            }
        }
    }

    // Assign levels with a scope-aware heading-series stack so siblings share levels and depth never jumps > prev_lvl + 1.
    let mut stack: Vec<(Option<HeadingSeries>, usize)> = Vec::new();
    let mut seen_top_level: HashMap<HeadingSeries, usize> = HashMap::new();
    let mut assigned = Vec::with_capacity(indices.len());
    let mut prev_lvl = 0usize;
    let mut prev_raw = 0usize;
    for k in 0..indices.len() {
        let ni = indices[k];
        let raw = nodes[ni]
            .line_ids
            .iter()
            .find_map(|lid| levels.get(lid).copied())
            .or(nodes[ni].level)
            .unwrap_or(1)
            .max(1);
        let max_lvl = if prev_lvl == 0 { 1 } else { prev_lvl + 1 };
        let lvl = match series_list[k] {
            Some((HeadingSeries::Decimal(d), _)) => {
                let l = if prev_lvl == 0 { 1 } else { d.min(max_lvl).max(1) };
                while stack.last().is_some_and(|&(_, sl)| sl >= l) {
                    stack.pop();
                }
                stack.push((None, l));
                l
            }
            Some((s, _)) => {
                let rw = s.rank_weight().unwrap_or(9);
                let min_sub_lvl = stack
                    .iter()
                    .rev()
                    .find_map(|&(opt_s, top_l)| {
                        opt_s
                            .filter(|top_s| top_s.rank_weight().unwrap_or(9) < rw)
                            .map(|_| top_l + 1)
                    })
                    .or_else(|| {
                        seen_top_level
                            .iter()
                            .filter(|&(prev_s, _)| prev_s.rank_weight().is_some_and(|prw| prw < rw))
                            .map(|(_, &prev_l)| prev_l + 1)
                            .max()
                    })
                    .unwrap_or(1)
                    .min(max_lvl);
                let l = if let Some(pos) =
                    stack.iter().rposition(|&(existing, _)| existing == Some(s))
                {
                    let l = stack[pos].1;
                    stack.truncate(pos + 1);
                    l
                } else if let Some(&l) = seen_top_level
                    .get(&s)
                    .filter(|&&l| l >= min_sub_lvl && l <= max_lvl)
                {
                    while stack.last().is_some_and(|&(_, sl)| sl >= l) {
                        stack.pop();
                    }
                    stack.push((Some(s), l));
                    l
                } else {
                    if stack.iter().all(|(opt_s, _)| opt_s.is_none()) && min_sub_lvl == 1 {
                        stack.clear();
                    }
                    while stack.last().is_some_and(|&(opt_s, _)| match opt_s {
                        Some(top_s) => top_s.rank_weight().unwrap_or(9) > rw,
                        None => raw <= prev_raw && min_sub_lvl == 1,
                    }) {
                        stack.pop();
                    }
                    let base = stack.last().map_or(0, |&(_, sl)| sl);
                    let max_after_clear = if base == 0 && min_sub_lvl == 1 { 1 } else { max_lvl };
                    let l = (base + 1).max(min_sub_lvl).min(max_after_clear).max(1);
                    stack.push((Some(s), l));
                    l
                };
                seen_top_level
                    .entry(s)
                    .and_modify(|e| *e = (*e).min(l))
                    .or_insert(l);
                l
            }
            None if is_canon[k] => {
                stack.clear();
                stack.push((None, 1));
                1
            }
            None => {
                let l = if prev_lvl == 0 {
                    1
                } else if raw > prev_raw {
                    prev_lvl + 1
                } else {
                    raw.min(max_lvl)
                };
                while stack.last().is_some_and(|&(_, sl)| sl >= l) {
                    stack.pop();
                }
                stack.push((None, l));
                l
            }
        };
        assigned.push(lvl.max(1));
        prev_lvl = lvl.max(1);
        prev_raw = raw;
    }

    if let Some(min_lvl) = assigned.iter().copied().min().filter(|&m| m > 1) {
        let shift = min_lvl - 1;
        for l in &mut assigned {
            *l = l.saturating_sub(shift).max(1);
        }
    }

    let mut updates = Vec::with_capacity(indices.len());
    for (&ni, new_lvl) in indices.iter().zip(assigned) {
        nodes[ni].level = Some(new_lvl);
        if nodes[ni].markup_attributes.contains_key("heading_level") {
            nodes[ni]
                .markup_attributes
                .insert("heading_level".to_owned(), new_lvl.to_string());
        }
        for lid in &nodes[ni].line_ids {
            levels.insert(lid.clone(), new_lvl);
        }
        updates.push((ni, new_lvl));
    }
    updates
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Derivation, ScalarRange};

    fn make_headings(items: &[(&str, usize)]) -> (String, Vec<StructureNode>, HashMap<String, usize>) {
        let mut text = String::new();
        let mut nodes = Vec::new();
        let mut levels = HashMap::new();
        for (i, &(label, raw_lvl)) in items.iter().enumerate() {
            let start = text.encode_utf16().count();
            text.push_str(label);
            let end = text.encode_utf16().count();
            text.push('\n');
            let lid = format!("l{i}");
            let mut n = StructureNode::new(
                format!("h{i}"),
                NodeKind::Heading,
                ScalarRange { start, end },
                "test",
                Derivation::Heuristic,
                None,
            );
            n.level = Some(raw_lvl);
            n.line_ids = vec![lid.clone()];
            levels.insert(lid, raw_lvl);
            nodes.push(n);
        }
        (text, nodes, levels)
    }

    #[test]
    fn normalizes_journal_and_composite_heading_ladders() {
        let (text, mut nodes, mut levels) = make_headings(&[
            ("Introduction", 2),
            ("I. Background", 1),
            ("A. Early Doctrine", 3),
            ("1. Statutory Frame", 4),
            ("II. Analysis", 2),
            ("II.1 Comparative View", 1),
            ("Conclusion", 3),
        ]);
        let updates = normalize_heading_hierarchy(&mut nodes, &text, &mut levels);
        let lvls: Vec<usize> = updates.into_iter().map(|(_, l)| l).collect();
        assert_eq!(lvls, vec![1, 1, 2, 3, 1, 2, 1]);
    }

    #[test]
    fn unnumbered_heading_after_roman_does_not_flatten_upper_alpha() {
        let (text, mut nodes, mut levels) = make_headings(&[
            ("III. DWH v. DJR:", 1),
            ("A NON-NORMATIVE QUEER FAMILY GOES TO COURT", 1),
            ("A. The Facts", 1),
            ("B. Analysis", 1),
        ]);
        let updates = normalize_heading_hierarchy(&mut nodes, &text, &mut levels);
        let lvls: Vec<usize> = updates.into_iter().map(|(_, l)| l).collect();
        assert_eq!(lvls, vec![1, 1, 2, 2]);
    }

    #[test]
    fn classifies_composite_and_guards_acronyms() {
        assert_eq!(
            classify_heading_series("II.1 Comparative View"),
            Some((HeadingSeries::Decimal(2), "II.1".to_owned()))
        );
        assert_eq!(
            classify_heading_series("3.A. Overview"),
            Some((HeadingSeries::Decimal(2), "3.A".to_owned()))
        );
        assert_eq!(classify_heading_series("U.S. Policy"), None);
    }

    #[test]
    fn classifies_kerning_split_upper_roman_headings() {
        assert_eq!(
            classify_heading_series("I V. Attitudes to International Law"),
            Some((HeadingSeries::UpperRoman(0), "IV".to_owned()))
        );
        assert_eq!(
            classify_heading_series("PART V I. Overview"),
            Some((HeadingSeries::UpperRoman(0), "VI".to_owned()))
        );
        assert_eq!(
            classify_heading_series("I X) Conclusion"),
            Some((HeadingSeries::UpperRoman(1), "IX".to_owned()))
        );
        assert_eq!(classify_heading_series("I think so"), None);
        assert_eq!(classify_heading_series("I v. something"), None);
    }

    #[test]
    fn subordinate_series_never_reuses_shallower_seen_level() {
        let (text, mut nodes, mut levels) = make_headings(&[
            ("Introduction", 1),
            ("A. Intro Sub", 1),
            ("II. Main", 1),
            ("A. Sub", 1),
            ("B. Sub", 1),
            ("1. Point", 1),
            ("a. Detail", 1),
        ]);
        let updates = normalize_heading_hierarchy(&mut nodes, &text, &mut levels);
        let lvls: Vec<usize> = updates.into_iter().map(|(_, l)| l).collect();
        assert_eq!(lvls, vec![1, 1, 1, 2, 2, 3, 4]);
    }
}
