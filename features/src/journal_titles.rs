//! The journal article a citation names by the title it quotes, after the ALR Quote Verifier's journal_search.py
//! search_by_title: the searches of a journal index's names to run for it (its quoted titles' words, with the cited
//! journal, volume and first page, among articles of the cited year or the years beside it; a citation without a year
//! takes only names holding every word of the title), and the found name closest to the title, a difflib ratio of at
//! least 0.7 between normalized titles. The host runs the searches against its index.

use regex::Regex;
use serde::{Deserialize, Serialize};
use std::sync::LazyLock;

static TOKEN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\p{L}\p{N}]+").unwrap());
static NOT_WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[^\p{L}\p{N}_\s]").unwrap());

/// A search of the index's names for an article titled `title`, in FTS5's query syntax.
#[derive(Serialize)]
#[cfg_attr(feature = "binding-types", derive(ts_rs::TS))]
pub struct JournalTitleSearch {
    pub title: String,
    pub query: String,
}

/// A name a title's search found, in the order the searches found them.
#[derive(Deserialize)]
#[cfg_attr(feature = "binding-types", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct JournalTitleHit {
    pub title: String,
    pub name: String,
    pub article_id: i64,
}

/// A value's words for the index: NFKC, lower-cased, of two letters or digits or more, the first eight.
fn query_tokens(value: &str) -> Vec<String> {
    use unicode_normalization::UnicodeNormalization;
    let folded = value.nfkc().collect::<String>().to_lowercase();
    TOKEN.find_iter(&folded).map(|word| word.as_str().to_owned()).filter(|word| word.encode_utf16().count() > 1)
        .take(8).collect()
}

fn quoted(words: &[String]) -> Vec<String> {
    words.iter().map(|word| format!("\"{word}\"")).collect()
}

/// The searches to run for the articles a citation quotes the titles of.
pub fn journal_title_searches(citation: &str) -> Vec<JournalTitleSearch> {
    let extracted = legal_citations::extract(citation, &legal_citations::Options::default());
    let cited = extracted.iter().filter(|citation| citation.authority == legal_citations::Authority::Journal
        && citation.fields.year_number.is_some_and(|year| year != 0)).collect::<Vec<_>>();
    let mut years = Vec::new();
    for citation in &cited {
        let year = citation.fields.year_number.unwrap_or(0);
        for offset in [-1, 0, 1] {
            let value = (year + offset).to_string();
            if !years.contains(&value) { years.push(value); }
        }
    }
    let years = quoted(&years);
    let field = |value: &Option<String>| value.clone().unwrap_or_default();
    let published = cited.iter().flat_map(|citation| query_tokens(&format!("{} {} {}", field(&citation.fields.reporter),
        field(&citation.fields.volume), field(&citation.fields.page)))).collect::<Vec<_>>();
    legal_citations::source::quoted_titles(citation).iter().filter_map(|title| {
        let words = quoted(&query_tokens(title));
        if words.is_empty() { return None; }
        let query = if years.is_empty() { words.join(" AND ") } else {
            format!("({}) AND ({})", [words, quoted(&published)].concat().join(" OR "), years.join(" OR "))
        };
        Some(JournalTitleSearch { title: title.to_owned(), query })
    }).collect()
}

/// How alike two titles are: difflib's ratio of their letters, case, punctuation and spacing aside.
fn title_ratio(a: &str, b: &str) -> f64 {
    let fold = |value: &str| legal_structure::normalize_javascript_whitespace(&NOT_WORD.replace_all(&value.to_lowercase(), "")).chars().collect::<Vec<_>>();
    let (x, y) = (fold(a), fold(b));
    if x.is_empty() && y.is_empty() { return 1.0; }
    let same = crate::quote_location::matched_size(&x, &y);
    (2 * same) as f64 / (x.len() + y.len()) as f64
}

/// The article whose found name is closest to the title it was searched for, when close enough.
pub fn journal_title_choice(hits: &[JournalTitleHit]) -> Option<i64> {
    let mut best: Option<(f64, i64)> = None;
    for hit in hits {
        let score = title_ratio(&hit.title, &hit.name);
        if best.is_none_or(|(kept, _)| score > kept) { best = Some((score, hit.article_id)); }
    }
    best.filter(|(score, _)| *score >= 0.7).map(|(_, article)| article)
}
