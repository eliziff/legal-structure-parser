use legal_structure::{javascript_whitespace, utf16_len, ScalarText};
use legal_structure_model::text::JS_WHITESPACE_CLASS as JS_WS;
use legal_document_query::{tokenize_source_text, DocumentWordSpan};
use regex::{Regex, RegexBuilder};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fmt::Write;
use std::sync::OnceLock;
use unicode_normalization::UnicodeNormalization;

const MIN_COPY_TOKENS: usize = 8;
const MIN_COPY_CHARS: usize = 51;
const MIN_COPY_DISTINCT_CONTENT_TOKENS: usize = 4;
const MAX_MARKED_QUOTE_CHARS: usize = 4_000;
const MAX_MARKED_QUOTE_EDITS: usize = 32;
const MAX_FUZZY_SOURCE_CHARS: usize = 50_000;
const COPY_STOP_WORDS: &str = "a an and are as at be but by for from has have if in into is it its of on or that the their there these this to was were will with which would when who whom whose";
static CONTENT: OnceLock<Regex> = OnceLock::new();

#[derive(Deserialize)]
#[cfg_attr(feature = "binding-types", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct VisibleEvidenceText {
    pub evidence_id: String,
    pub text: String,
    #[serde(default)]
    pub labels: Vec<String>,
}

type Repair<'a> = (f64, Option<&'a str>);
type RepairToken = (String, [usize; 2]);

struct MarkedQuote {
    text: String,
    marked: [usize; 2],
    start: usize,
    end: usize,
}

#[derive(Serialize)]
#[cfg_attr(feature = "binding-types", derive(ts_rs::TS))]
pub struct MarkedQuoteSpan {
    pub text: String,
    pub start: usize,
    pub end: usize,
}

fn regex(pattern: &'static str, cell: &'static OnceLock<Regex>) -> &'static Regex {
    cell.get_or_init(|| Regex::new(pattern).expect("quote regex must compile"))
}

fn js_non_ws() -> &'static str {
    static VALUE: OnceLock<String> = OnceLock::new();
    VALUE.get_or_init(|| format!("[^{}]", &JS_WS[1..JS_WS.len() - 1]))
}

fn normalize_repair_word(value: &str) -> String {
    if value.is_ascii() {
        return value.to_ascii_lowercase();
    }
    let mut normalized = String::with_capacity(value.len());
    for character in value.chars() {
        let character = match character {
            '‘' | '’' | '‚' | '′' => '\'',
            '–' | '—' | '−' | '\u{2010}'..='\u{2015}' => '-',
            character => character,
        };
        normalized.extend(character.to_lowercase());
    }
    normalized
}

fn repair_tokens(value: &str, limit: usize) -> Vec<RepairToken> {
    static TOKEN: OnceLock<Regex> = OnceLock::new();
    regex(r"\p{L}[\p{L}\p{N}'’\u{2010}-\u{2015}-]*|\p{N}+", &TOKEN)
        .find_iter(value)
        .take(limit)
        .map(|token| {
            (
                normalize_repair_word(token.as_str()),
                [token.start(), token.end()],
            )
        })
        .collect()
}

fn nearest_verbatim_excerpt<'a>(claim: &[RepairToken], span_text: &'a str) -> Repair<'a> {
    let span = repair_tokens(span_text, 4_000);
    if claim.is_empty() || span.is_empty() {
        return (0.0, None);
    }
    let mut best = 0;
    let mut best_span_end = 0;
    let mut runs = vec![0; claim.len() + 1];
    for (span_index, span_token) in span.iter().enumerate() {
        for claim_index in (0..claim.len()).rev() {
            runs[claim_index + 1] = if span_token.0 == claim[claim_index].0 {
                runs[claim_index] + 1
            } else {
                0
            };
            if runs[claim_index + 1] > best {
                best = runs[claim_index + 1];
                best_span_end = span_index + 1;
            }
        }
    }
    let excerpt = (best >= 6)
        .then(|| &span_text[span[best_span_end - best].1[0]..span[best_span_end - 1].1[1]])
        .filter(|excerpt| utf16_len(excerpt) >= 25);
    (best as f64 / claim.len() as f64, excerpt)
}

fn truncate_suggestion(excerpt: &str) -> &str {
    if utf16_len(excerpt) <= 600 {
        return excerpt;
    }
    let coordinates = ScalarText::new(excerpt);
    let searched = coordinates.byte_at_utf16_floor(601).unwrap();
    let end = excerpt[..searched]
        .rfind(' ')
        .unwrap_or_else(|| excerpt.char_indices().next_back().unwrap().0);
    &excerpt[..end]
}

pub fn quote_repair_suggestion(claim_body: &str, spans: &[String]) -> Option<String> {
    let claim = repair_tokens(claim_body, 400);
    let mut best: Option<Repair<'_>> = None;
    for span in spans {
        let repair = nearest_verbatim_excerpt(&claim, span);
        if repair.1.is_some() && best.as_ref().is_none_or(|best| repair.0 > best.0) {
            best = Some(repair);
        }
    }
    repair_suggestion(best?)
}

fn repair_suggestion(repair: Repair<'_>) -> Option<String> {
    let excerpt = repair.1.filter(|_| repair.0 >= 0.5)?;
    Some(format!(
        "closest verbatim excerpt of its cited span: “{}” — if this serves, resubmit quoting it exactly as shown",
        truncate_suggestion(excerpt)
    ))
}

/// An evidence text's representation, kept for the few latest texts: a source's quotations are checked against
/// the same text one after another.
fn evidence_representation(value: &str) -> std::rc::Rc<String> {
    use std::hash::{Hash, Hasher};
    thread_local!(static KEPT: std::cell::RefCell<Vec<(u64, std::rc::Rc<String>, std::rc::Rc<String>)>> =
        Default::default());
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    value.hash(&mut hasher);
    let hash = hasher.finish();
    KEPT.with(|kept| {
        let mut kept = kept.borrow_mut();
        if let Some((.., made)) = kept.iter().find(|(h, text, _)| *h == hash && text.as_str() == value) {
            return made.clone();
        }
        let made = std::rc::Rc::new(representation(value));
        if kept.len() >= 8 {
            kept.remove(0);
        }
        kept.push((hash, std::rc::Rc::new(value.to_owned()), made.clone()));
        made
    })
}

fn representation(value: &str) -> String {
    // Do not erase apostrophes: only a balanced pair of quotation delimiters may
    // change between single and double when a passage is nested in a quotation.
    let mut normalized = String::with_capacity(value.len());
    let mut separating = false;
    for character in value.nfc().map(|character| match character {
        '“' | '”' | '„' | '‟' => '"',
        '‘' | '’' | '‚' | '‛' | '′' => '\'',
        '\u{2010}'..='\u{2015}' | '−' => '-',
        character => character,
    }) {
        // Emphasis markup is typography an author adds, not a change of words.
        if character == '*' {
            continue;
        }
        // Space around a dash is typography too.
        if javascript_whitespace(character) {
            separating = !normalized.is_empty() && !normalized.ends_with('-');
        } else {
            if separating && character != '-' {
                normalized.push(' ');
            }
            normalized.push(character);
            separating = false;
        }
    }
    let mut characters: Vec<char> = normalized.chars().collect();
    let mut opening = None;
    for index in 0..characters.len() {
        if characters[index] != '\'' {
            continue;
        }
        let previous = index.checked_sub(1).map(|at| characters[at]);
        let next = characters.get(index + 1).copied();
        // Apostrophes within a word (including contractions) are never delimiters.
        if previous.is_some_and(letter_or_number) && next.is_some_and(letter_or_number) {
            continue;
        }
        if let Some(start) = opening {
            if previous.is_some_and(|c| !javascript_whitespace(c))
                && !next.is_some_and(letter_or_number)
            {
                characters[start] = '"';
                characters[index] = '"';
                opening = None;
            }
        } else if !previous.is_some_and(letter_or_number)
            && next.is_some_and(|c| !javascript_whitespace(c))
        {
            opening = Some(index);
        }
    }
    characters.into_iter().collect()
}

fn quote_seam(character: char) -> bool {
    javascript_whitespace(character)
        || matches!(
            character,
            '.' | ',' | ';' | ':' | '!' | '?' | '"' | '\'' | '…' | '-'
        )
}

/// The quoted words without the punctuation an author adjusts where the
/// quotation meets the sentence carrying it: a comma standing in for the
/// source's period or semicolon, a period moved inside the closing quotation
/// mark, a trailing ellipsis. Only the edges give way; everything between them
/// must still be a run of the cited passage.
fn quote_core(expected: &str) -> &str {
    expected.trim_matches(quote_seam)
}

fn citation_marker(text: &str) -> Option<&str> {
    static MARKER: OnceLock<Regex> = OnceLock::new();
    regex(r"\[@[^\]\r\n]+\]", &MARKER)
        .find(text)
        .map(|marker| marker.as_str())
}

fn marked_quotes(text: &str) -> Vec<MarkedQuote> {
    static BLOCK: OnceLock<Regex> = OnceLock::new();
    static INLINE: OnceLock<Regex> = OnceLock::new();
    let coordinates = ScalarText::new(text);
    let make_quote = |marked: regex::Match<'_>, body: &str| {
        let body_start = marked.start() + marked.as_str().find(body).unwrap();
        MarkedQuote {
            text: body.into(),
            marked: [marked.start(), marked.end()],
            start: coordinates.utf16_at_byte(body_start).unwrap(),
            end: coordinates.utf16_at_byte(body_start + body.len()).unwrap(),
        }
    };
    let mut quotes = regex(
        r"(?:^|[\r\n\u{2028}\u{2029}])([ \t]*>+[ \t]?([^\r\n\u{2028}\u{2029}]*))",
        &BLOCK,
    )
    .captures_iter(if text.contains('>') { text } else { "" })
    .filter_map(|captures| {
        let marked = captures.get(1).unwrap();
        let body = captures
            .get(2)
            .unwrap()
            .as_str()
            .trim_matches(javascript_whitespace);
        (!body.is_empty()).then(|| make_quote(marked, body))
    })
    .collect::<Vec<_>>();
    let inline = regex(
        r#""([^"\r\n]+)"|\u{201c}([^\u{201d}\r\n]+)\u{201d}|\u{2018}([^\u{2019}\r\n]+)\u{2019}|\u{00ab}([^\u{00bb}\r\n]+)\u{00bb}"#,
        &INLINE,
    )
    .captures_iter(if text.find(&['"', '“', '‘', '«'][..]).is_some() {
        text
    } else {
        ""
    })
    .filter_map(|captures| {
        let marked = captures.get(0).unwrap();
        if quotes.iter().any(|quote| {
            marked.start() >= quote.marked[0] && marked.end() <= quote.marked[1]
        }) {
            return None;
        }
        let body = captures.iter().skip(1).flatten().next().unwrap().as_str();
        Some(make_quote(marked, body))
    })
    .collect::<Vec<_>>();
    quotes.extend(inline);
    quotes.sort_unstable_by_key(|quote| (quote.start, quote.end));
    quotes
}

pub fn marked_quote_spans(text: &str) -> Vec<MarkedQuoteSpan> {
    marked_quotes(text)
        .into_iter()
        .map(|quote| MarkedQuoteSpan {
            text: quote.text,
            start: quote.start,
            end: quote.end,
        })
        .collect()
}

/// The marks a quotation can be set in, opening or closing.
const QUOTE_MARKS: [char; 10] = ['"', '\u{201c}', '\u{201d}', '\u{00ab}', '\u{00bb}', '\u{201e}', '\'', '\u{2018}', '\u{2019}',
    '\u{201a}'];

/// `text` in the quotation marks `raw` (the quotation as the document sets it, its marks included) opens and closes with;
/// as it is where `raw` has none. A mark `text` already opens or closes with stays, and only the missing one is added.
pub fn quoted_as_written(text: &str, raw: &str) -> String {
    let mark = |value: Option<char>| value.filter(|mark| QUOTE_MARKS.contains(mark));
    let raw = raw.trim_matches(javascript_whitespace);
    let marks = (raw.chars().count() >= 2).then(|| (mark(raw.chars().next()), mark(raw.chars().next_back())));
    let value = text.trim_matches(javascript_whitespace);
    let Some((Some(open), Some(close))) = marks else { return value.to_owned() };
    if value.is_empty() {
        return String::new();
    }
    match (mark(value.chars().next()).is_some(), mark(value.chars().next_back()).is_some()) {
        (true, true) => value.to_owned(),
        (true, false) => format!("{value}{close}"),
        (false, true) => format!("{open}{value}"),
        (false, false) => format!("{open}{value}{close}"),
    }
}

/// Where `quotes` stand in `text` (UTF-16 offsets): each quotation's every occurrence, each searched for after the last,
/// then the spans in order, a span inside or across an earlier one left out, the longer of two at one place kept.
pub fn quote_spans(text: &str, quotes: &[String]) -> Vec<[usize; 2]> {
    let text = text.encode_utf16().collect::<Vec<_>>();
    let mut spans = Vec::new();
    for quote in quotes.iter().map(|quote| quote.trim_matches(javascript_whitespace)).filter(|quote| !quote.is_empty()) {
        let quote = quote.encode_utf16().collect::<Vec<_>>();
        let mut from = 0;
        while let Some(at) = (from + quote.len() <= text.len()).then(|| text[from..].windows(quote.len())
            .position(|window| window == quote.as_slice())).flatten().map(|at| at + from) {
            spans.push([at, at + quote.len()]);
            from = at + quote.len();
        }
    }
    spans.sort_by(|a, b| a[0].cmp(&b[0]).then(b[1].cmp(&a[1])));
    let mut cursor = 0;
    spans.into_iter().filter(|&[start, end]| (start >= cursor).then(|| cursor = end).is_some()).collect()
}

/// A citation of a text, outside its marked quotations, that pinpoints paragraphs: its lookup key and every paragraph
/// it names, a range written out (one reversed or spanning more than 59 past its first, as written).
#[cfg(feature = "citator")]
#[derive(Serialize)]
#[cfg_attr(feature = "binding-types", derive(ts_rs::TS))]
pub struct CitedParagraphs {
    pub key: String,
    pub paragraphs: Vec<String>,
}

/// Offsets in UTF-16 units, as the text's quotations are marked.
#[cfg(feature = "citator")]
pub fn cited_paragraphs(text: &str) -> Result<Vec<CitedParagraphs>, String> {
    use legal_citations::{api, OffsetUnit, Options, PinpointKind};
    let request = api::ExtractRequest { text: text.to_owned(), markup_text: None,
        options: Options { resolve: false, ..Options::default() }, offset_unit: OffsetUnit::Utf16 };
    let quoted = marked_quotes(text);
    Ok(api::extract(&request).map_err(|error| error.to_string())?.citations.into_iter()
        .filter(|citation| !quoted.iter().any(|quote| citation.span.start >= quote.start && citation.span.end <= quote.end))
        .filter_map(|citation| {
            let written = citation.pinpoints.iter().filter(|pinpoint| pinpoint.kind == PinpointKind::Paragraph)
                .map(|pinpoint| pinpoint.last.as_ref().map_or_else(|| pinpoint.first.clone(), |last| format!("{}–{last}", pinpoint.first)))
                .collect::<Vec<_>>();
            (!written.is_empty()).then(|| CitedParagraphs {
                key: citation.key.unwrap_or_else(|| crate::citation_lookup_key(&citation.span.text)),
                paragraphs: legal_structure::expand_labels(&written, "paragraph", 59).into_iter().zip(&written)
                    .flat_map(|(numbers, written)| numbers.unwrap_or_else(|| vec![written.clone()])).collect(),
            })
        }).collect())
}

fn letter_or_number(character: char) -> bool {
    let mut buffer = [0; 4];
    regex(r"[\p{L}\p{N}]", &CONTENT).is_match(character.encode_utf8(&mut buffer))
}

fn flexible_spaces(value: &str) -> String {
    static WHITESPACE_RUN: OnceLock<String> = OnceLock::new();
    regex::escape(value).replace(' ', WHITESPACE_RUN.get_or_init(|| format!("{JS_WS}+")))
}

fn altered_quote_pattern(expected: &str) -> Option<String> {
    static EDIT: OnceLock<Regex> = OnceLock::new();
    // Omissions are written as an ellipsis character, as three or four dots, or
    // as dots spaced apart; each form is one gap. Whitespace has already been
    // collapsed to single spaces by `representation`.
    let edits = regex(r"\[[^\]\r\n]+\]|…|\.{3,4}|\.(?: \.){2,3}", &EDIT)
        .find_iter(expected)
        .take(MAX_MARKED_QUOTE_EDITS + 1)
        .collect::<Vec<_>>();
    if edits.is_empty() || edits.len() > MAX_MARKED_QUOTE_EDITS {
        return None;
    }
    // A single editorial omission is one gap. Repeated ellipses with no
    // quoted content between them are not additional supported edits.
    if edits.windows(2).any(|pair| {
        !pair[0].as_str().starts_with('[')
            && !pair[1].as_str().starts_with('[')
            && expected[pair[0].end()..pair[1].start()]
                .trim_matches(javascript_whitespace)
                .is_empty()
    }) {
        return None;
    }
    let mut cursor = 0;
    let mut pattern = String::from(r"(?:^|[^\p{L}\p{N}])(?:");
    let mut has_content = false;
    for edit in edits {
        let raw_before = &expected[cursor..edit.start()];
        let after = &expected[edit.end()..];
        // Inspect the original boundary, not the trimmed prefix: otherwise every
        // word before a space-separated [replacement] appears to be adjacent.
        let adjacent = raw_before.chars().next_back().is_some_and(|character| {
            letter_or_number(character) || matches!(character, '\'' | '’')
        }) || after.chars().next().is_some_and(|character| {
            letter_or_number(character) || matches!(character, '\'' | '’')
        });
        let before = if adjacent && edit.as_str().starts_with('[') {
            raw_before
        } else {
            raw_before.trim_end_matches(javascript_whitespace)
        };
        pattern.push_str(&flexible_spaces(before));
        has_content |= regex(r"[\p{L}\p{N}]", &CONTENT).is_match(before);
        if edit.as_str().starts_with('[') {
            if adjacent {
                pattern.push_str(js_non_ws());
                pattern.push('*');
            } else {
                // Bounded, explicitly marked insertion/replacement. Unedited
                // words outside the brackets must still match in source order.
                let left_gap = raw_before
                    .chars()
                    .next_back()
                    .is_some_and(javascript_whitespace);
                let right_gap = after.chars().next().is_some_and(javascript_whitespace);
                // Preserve separators without inventing a space at the quote edges
                // or before punctuation. Only explicitly marked words may change.
                match (left_gap, right_gap) {
                    (true, true) => write!(pattern, "{JS_WS}+(?:[^\\r\\n]{{1,512}}?{JS_WS}+)?"),
                    (true, false) => write!(pattern, "(?:{JS_WS}+[^\\r\\n]{{1,512}}?)?"),
                    (false, true) => write!(pattern, "(?:[^\\r\\n]{{1,512}}?{JS_WS}+)?"),
                    (false, false) => write!(pattern, "(?:[^\\r\\n]{{1,512}}?)?"),
                }
                .unwrap();
            }
        } else {
            pattern.push_str("(?s:.*?)");
        }
        cursor = edit.end();
        if !adjacent || !edit.as_str().starts_with('[') {
            while expected[cursor..].starts_with(' ') {
                cursor += 1;
            }
        }
    }
    let tail = &expected[cursor..];
    pattern.push_str(&flexible_spaces(tail));
    if !has_content && !regex(r"[\p{L}\p{N}]", &CONTENT).is_match(tail) {
        return None;
    }
    pattern.push_str(r")(?:$|[^\p{L}\p{N}])");
    Some(pattern)
}

/// A quotation's altered pattern (`altered_quote_pattern`), searched for with each bracket's words as long as a line
/// allows, each captured: that finds every passage the pattern finds and is quick to build (the pattern's bounded runs,
/// 512 characters at most, are slow to build). Where each run it captured is in bounds, its match is the pattern's
/// (it can start no later, and its runs are tried shortest first as the pattern's are); else the pattern decides.
struct AlteredQuote {
    loose: Regex,
    pattern: String,
    exact: OnceLock<Regex>,
}

impl AlteredQuote {
    const RUN: &'static str = "[^\\r\\n]{1,512}?";

    fn new(expected: &str) -> Option<Self> {
        let pattern = altered_quote_pattern(expected)?;
        let mut loose = String::new();
        for (at, part) in pattern.split(Self::RUN).enumerate() {
            if at > 0 { loose.push_str(&format!("(?P<run{at}>[^\\r\\n]+?)")); }
            loose.push_str(part);
        }
        let loose = Regex::new(&loose).expect("altered quote regex must compile");
        Some(Self { loose, pattern, exact: OnceLock::new() })
    }

    /// The bytes of the first passage `available` holds the quotation in, as the pattern finds it.
    fn find(&self, available: &str) -> Option<usize> {
        let found = self.loose.captures(available)?;
        let bounded = self.loose.capture_names().flatten().filter(|name| name.starts_with("run"))
            .all(|name| found.name(name).is_none_or(|run| run.as_str().chars().count() <= 512));
        if bounded { return Some(found.get(0)?.len()); }
        self.exact.get_or_init(|| Regex::new(&self.pattern).expect("altered quote regex must compile"))
            .find(available).map(|found| found.len())
    }
}

fn unmarked_text(text: &str, quotes: &[MarkedQuote], labels: &[&str]) -> String {
    static ARTIFACT: OnceLock<Regex> = OnceLock::new();
    let mut clean = String::with_capacity(text.len());
    let mut cursor = 0;
    for quote in quotes {
        clean.push_str(&text[cursor..quote.marked[0]]);
        clean.push('\0');
        cursor = quote.marked[1];
    }
    clean.push_str(&text[cursor..]);
    let artifact = ARTIFACT.get_or_init(|| {
        Regex::new(&format!(
            r"\[@[^\]\r\n]+\]|\[\d+\]|\[\[[^\]\r\n]+\]\]|\[[^\]\r\n]+\]\([^\)\r\n]+\)|https?://{}+",
            js_non_ws()
        ))
        .expect("prose artifact regex must compile")
    });
    if artifact.is_match(&clean) {
        clean = artifact.replace_all(&clean, "\0").into_owned();
    }
    let mut seen = HashSet::new();
    for &label in labels {
        if utf16_len(label) < 4 || !seen.insert(label) {
            continue;
        }
        let label = RegexBuilder::new(&regex::escape(label))
            .case_insensitive(true)
            .build()
            .expect("evidence label regex must compile");
        if label.is_match(&clean) {
            clean = label.replace_all(&clean, "\0").into_owned();
        }
    }
    clean
}

fn copy_content_word(word: &str) -> bool {
    utf16_len(word) > 2 && !COPY_STOP_WORDS.split(' ').any(|stop| stop == word)
}

fn enough_copy_content(run: &[DocumentWordSpan]) -> bool {
    let mut distinct = HashSet::with_capacity(MIN_COPY_DISTINCT_CONTENT_TOKENS);
    run.iter()
        .filter(|token| copy_content_word(&token.word))
        .any(|token| {
            distinct.insert(token.word.as_str())
                && distinct.len() == MIN_COPY_DISTINCT_CONTENT_TOKENS
        })
}

fn copied_run<'a>(unmarked: &str, sources: &'a [VisibleEvidenceText]) -> Option<(&'a str, String)> {
    let prose = unmarked
        .split('\0')
        .filter(|chunk| !chunk.is_empty())
        .map(|chunk| (chunk, tokenize_source_text(chunk)))
        .filter(|(_, prose)| prose.len() >= MIN_COPY_TOKENS)
        .collect::<Vec<_>>();
    // Prose too short to hold a copied run reads no source.
    if prose.is_empty() {
        return None;
    }
    for source in sources {
        let source_tokens = tokenize_source_text(&source.text);
        if source_tokens.len() < MIN_COPY_TOKENS {
            continue;
        }
        let mut windows = HashMap::<&str, Vec<usize>>::new();
        for index in 0..=source_tokens.len() - MIN_COPY_TOKENS {
            windows
                .entry(source_tokens[index].word.as_str())
                .or_default()
                .push(index);
        }
        for (chunk, prose) in &prose {
            for index in 0..=prose.len() - MIN_COPY_TOKENS {
                for &source_index in windows
                    .get(prose[index].word.as_str())
                    .into_iter()
                    .flatten()
                {
                    if prose[index..index + MIN_COPY_TOKENS]
                        .iter()
                        .zip(&source_tokens[source_index..source_index + MIN_COPY_TOKENS])
                        .any(|(left, right)| left.word != right.word)
                    {
                        continue;
                    }
                    let mut left = 0;
                    while left < index
                        && left < source_index
                        && prose[index - left - 1].word
                            == source_tokens[source_index - left - 1].word
                    {
                        left += 1;
                    }
                    let mut right = MIN_COPY_TOKENS;
                    while index + right < prose.len()
                        && source_index + right < source_tokens.len()
                        && prose[index + right].word == source_tokens[source_index + right].word
                    {
                        right += 1;
                    }
                    let run = &prose[index - left..index + right];
                    let normalized_length = run
                        .iter()
                        .map(|token| utf16_len(&token.word))
                        .sum::<usize>()
                        + run.len().saturating_sub(1);
                    if normalized_length < MIN_COPY_CHARS {
                        continue;
                    }
                    if !enough_copy_content(run) {
                        continue;
                    }
                    let coordinates = ScalarText::new(chunk);
                    let start = coordinates.byte_at_utf16(run[0].start).unwrap();
                    let end = coordinates.byte_at_utf16(run.last().unwrap().end).unwrap();
                    return Some((&source.evidence_id, chunk[start..end].to_owned()));
                }
            }
        }
    }
    None
}

/// Whether a passage holds a quotation: its words as written, whole, with only
/// the edits it marks (brackets, ellipses) and the punctuation where it meets
/// its sentence giving way. A quotation carrying no words claims nothing.
pub(crate) struct QuoteSupport {
    core: String,
    fuzzy: bool,
    altered: OnceLock<Option<std::rc::Rc<AlteredQuote>>>,
    caseless: OnceLock<Box<QuoteSupport>>,
}

/// A quotation's altered pattern, built once a thread for every passage it is held in: a document's quotations are
/// asked of each of its opinions.
fn altered_quote(core: &str) -> Option<std::rc::Rc<AlteredQuote>> {
    thread_local!(static BUILT: std::cell::RefCell<HashMap<String, Option<std::rc::Rc<AlteredQuote>>>> = Default::default());
    BUILT.with(|built| {
        let mut built = built.borrow_mut();
        if let Some(found) = built.get(core) { return found.clone(); }
        if built.len() >= 4_096 { built.clear(); }
        let made = AlteredQuote::new(core).map(std::rc::Rc::new);
        built.insert(core.to_owned(), made.clone());
        made
    })
}

/// How a passage holds a quotation: whether only with its letters' case
/// changed, and how long a run of the passage the quoted words take.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct QuoteHold {
    recased: bool,
    span: usize,
}

impl QuoteSupport {
    pub(crate) fn new(quote: &str) -> Self {
        Self::of_core(quote_core(&representation(quote)).to_owned())
    }

    fn of_core(core: String) -> Self {
        QuoteSupport {
            fuzzy: utf16_len(&core) <= MAX_MARKED_QUOTE_CHARS,
            core,
            altered: OnceLock::new(),
            caseless: OnceLock::new(),
        }
    }

    /// How the passage holds the quotation: as written, else case aside.
    pub(crate) fn hold(&self, passage: &str) -> Option<QuoteHold> {
        let available = evidence_representation(passage);
        if let Some(span) = self.held_in(&available) {
            return Some(QuoteHold { recased: false, span });
        }
        let caseless = self
            .caseless
            .get_or_init(|| Box::new(Self::of_core(self.core.to_lowercase())));
        caseless
            .held_in(&available.to_lowercase())
            .map(|span| QuoteHold { recased: true, span })
    }

    fn held_in(&self, available: &str) -> Option<usize> {
        if contains_whole(available, &self.core) {
            return Some(self.core.len());
        }
        if !self.fuzzy || utf16_len(available) > MAX_FUZZY_SOURCE_CHARS {
            return None;
        }
        self.altered.get_or_init(|| altered_quote(&self.core)).as_ref()?.find(available)
    }
}

/// `needle` in `haystack` where it neither begins nor ends inside a word.
fn contains_whole(haystack: &str, needle: &str) -> bool {
    let open = needle.chars().next().is_some_and(letter_or_number);
    let close = needle.chars().next_back().is_some_and(letter_or_number);
    haystack.match_indices(needle).any(|(at, _)| {
        !(open && haystack[..at].chars().next_back().is_some_and(letter_or_number))
            && !(close && haystack[at + needle.len()..].chars().next().is_some_and(letter_or_number))
    })
}

pub fn grounded_prose_errors(
    text: &str,
    cited_evidence_ids: &[String],
    visible_evidence: &[VisibleEvidenceText],
) -> Vec<String> {
    let quotes = marked_quotes(text);
    let cited = visible_evidence
        .iter()
        .filter(|source| cited_evidence_ids.contains(&source.evidence_id))
        .collect::<Vec<_>>();
    let support = quotes
        .iter()
        .map(|quote| QuoteSupport::new(&quote.text))
        .collect::<Vec<_>>();
    let mut supported = support
        .iter()
        .map(|quote| quote.core.is_empty())
        .collect::<Vec<_>>();
    for &source in &cited {
        let available = evidence_representation(&source.text);
        for (index, quote) in support.iter().enumerate() {
            if !supported[index] {
                supported[index] = quote.held_in(&available).is_some();
            }
        }
    }
    // A quotation the cited passages do not carry may sit in another passage the
    // model has read; naming that passage makes the fix the evidence id, not
    // another read.
    let mut elsewhere: Vec<Option<&str>> = vec![None; quotes.len()];
    for source in visible_evidence
        .iter()
        .filter(|source| !cited_evidence_ids.contains(&source.evidence_id))
    {
        let available = evidence_representation(&source.text);
        for (index, quote) in support.iter().enumerate() {
            if !supported[index] && elsewhere[index].is_none() && quote.held_in(&available).is_some() {
                elsewhere[index] = Some(source.evidence_id.as_str());
            }
        }
    }
    drop(support);
    let mut errors = Vec::new();
    for (index, quote) in quotes.iter().enumerate() {
        if let Some(marker) = citation_marker(&quote.text) {
            errors.push(format!(
                "citation marker inside a quotation; place [@id] after the closing quote: {marker} appears inside quoted text {}",
                serde_json::to_string(&quote.text).unwrap()
            ));
            continue;
        }
        if supported[index] {
            continue;
        }
        let claim = repair_tokens(&quote.text, 400);
        let mut repaired = None;
        for &source in &cited {
            if let Some(suggestion) =
                repair_suggestion(nearest_verbatim_excerpt(&claim, &source.text))
            {
                repaired = Some((source, suggestion));
                break;
            }
        }
        let source = repaired
            .as_ref()
            .map(|(source, _)| *source)
            .or_else(|| cited.first().copied());
        let mut error = format!(
            "quoted text {} does not match its cited evidence",
            serde_json::to_string(&quote.text).unwrap()
        );
        if let Some(source) = source {
            error.push_str(&format!(
                "; {} source window: {}",
                source.evidence_id,
                serde_json::to_string(&source.text).unwrap(),
            ));
        }
        if let Some((_, suggestion)) = repaired {
            error.push_str("; ");
            error.push_str(&suggestion);
        }
        if let Some(evidence_id) = elsewhere[index] {
            error.push_str(&format!(
                "; the quoted words are in {evidence_id}, which this citation does not cite: cite that evidence id"
            ));
        }
        errors.push(error);
    }
    let labels = visible_evidence
        .iter()
        .flat_map(|source| source.labels.iter().map(String::as_str))
        .collect::<Vec<_>>();
    let unmarked = unmarked_text(text, &quotes, &labels);
    if let Some((evidence_id, copied)) = copied_run(&unmarked, visible_evidence) {
        errors.push(format!(
            "unmarked copied passage {} matches visible evidence {}; quote it explicitly or write a genuine paraphrase",
            serde_json::to_string(&copied).unwrap(),
            evidence_id
        ));
    }
    errors
}
