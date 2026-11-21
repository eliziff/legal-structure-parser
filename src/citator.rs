//! A text's citations as structure inference and the draft read them: where each sits, and its pinpoints. The engine
//! is read through legal-citations-model; what the products build on whole citations is the features crate's citator.
use crate::ScalarText;
use legal_citations_model::engine;
use legal_citations_model::{Authority, Citation, Form, Format, PinpointValue, Span};

/// A text's citations as each reading below takes them, their parallel citations ungrouped: one extraction, which a
/// caller wanting several of the readings of one text makes once and lends to each.
pub fn read_citations(text: &str) -> Vec<Citation> {
    engine::extract_unresolved(text)
}
use serde::Serialize;

/// Where a citation sits in its unit, as a draft records it: its authority's citation (the style its core is written
/// with), its core, its pinpoints first to last, and the words that introduce them ("at para 105").
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[cfg_attr(feature = "binding-types", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct OccurrenceSpans {
    pub authority_span: Span,
    pub core_span: Span,
    pub pinpoint_span: Option<Span>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "binding-types", ts(optional))]
    pub pinpoint_phrase: Option<Span>,
}

/// A citation read in a text: its whole extent, where its parts sit, and its pinpoints in a draft's form. Every place is
/// in UTF-16 units of the unit the text starts at `offset` in.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[cfg_attr(feature = "binding-types", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct CitationOccurrence {
    pub text: String,
    pub start: usize,
    pub end: usize,
    pub spans: OccurrenceSpans,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "binding-types", ts(optional))]
    pub format: Option<Format>,
    pub pinpoints: Vec<PinpointValue>,
    #[cfg_attr(feature = "binding-types", ts(type = r#""case" | "statute" | "journal" | "book" | "parliamentary" | "other""#))]
    pub kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "binding-types", ts(optional))]
    pub short_form: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "binding-types", ts(optional))]
    pub explicit_short_form: Option<String>,
    pub reasons: Vec<&'static str>,
}

/// A supra or ibid read in a text, as [`CitationOccurrence`] places it: its authority's citation is the written short
/// name through the marker, its core the marker ("supra note 6").
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
#[cfg_attr(feature = "binding-types", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct AuthorityReferenceOccurrence {
    pub text: String,
    pub start: usize,
    pub end: usize,
    pub spans: OccurrenceSpans,
    pub pinpoints: Vec<PinpointValue>,
    #[cfg_attr(feature = "binding-types", ts(type = r#""ibid" | "supra""#))]
    pub kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "binding-types", ts(optional))]
    pub note_number: Option<usize>,
}

/// A text's places in UTF-16 units of the unit it starts at `offset` in.
struct Places<'a> { text: &'a str, coordinates: ScalarText<'a>, offset: usize }

impl<'a> Places<'a> {
    fn new(text: &'a str, offset: usize) -> Self { Self { text, coordinates: ScalarText::new(text), offset } }

    fn span(&self, start: usize, end: usize) -> Span {
        Span { text: self.text[start..end].to_owned(), start: self.offset + self.coordinates.utf16_at_byte(start).unwrap(),
            end: self.offset + self.coordinates.utf16_at_byte(end).unwrap() }
    }

    /// The citation's spans from its authority's and core's byte ranges, and its pinpoints.
    fn place(&self, authority: (usize, usize), core: (usize, usize), citation: &Citation) -> (OccurrenceSpans, Vec<PinpointValue>) {
        let (pinpoint, phrase) = pinpoint_extent(citation.pinpoints.iter().map(|pinpoint| (pinpoint.span.start, pinpoint.span.end)),
            citation.fields.pin_cite.as_ref().map(|phrase| (phrase.start, phrase.end)));
        let pinpoints = citation.pinpoints.iter().map(|pinpoint| {
            let at = self.span(pinpoint.span.start, pinpoint.span.end);
            PinpointValue::read(pinpoint, at.start, at.end)
        }).collect();
        (OccurrenceSpans { authority_span: self.span(authority.0, authority.1), core_span: self.span(core.0, core.1),
            pinpoint_span: pinpoint.map(|(start, end)| self.span(start, end)),
            pinpoint_phrase: phrase.map(|(start, end)| self.span(start, end)) }, pinpoints)
    }
}

/// Where a citation writes its pinpoints, first to last, and the words that introduce them ("at para 105") where those
/// hold them all.
pub fn pinpoint_extent(pinpoints: impl IntoIterator<Item = (usize, usize)>, phrase: Option<(usize, usize)>)
    -> (Option<(usize, usize)>, Option<(usize, usize)>) {
    let mut ordered = pinpoints.into_iter().collect::<Vec<_>>();
    ordered.sort_by_key(|range| range.0);
    let pinpoint = ordered.first().zip(ordered.last()).map(|(first, last)| (first.0, last.1));
    (pinpoint, phrase.filter(|phrase| pinpoint.is_some_and(|(start, end)| phrase.0 <= start && phrase.1 >= end)))
}

pub fn citation_occurrences_in_text(text: &str, offset: usize) -> Vec<CitationOccurrence> {
    citation_occurrences(text, &read_citations(text), offset)
}

/// [`citation_occurrences_in_text`] over the text's citations already read (`reference_names::read_citations`).
pub fn citation_occurrences(text: &str, read: &[Citation], offset: usize) -> Vec<CitationOccurrence> {
    let places = Places::new(text, offset);
    read.iter().filter(|cite| matches!(cite.form, Form::Full | Form::Short)).map(|cite| {
        let start = cite.style.as_ref().map_or(cite.span.start, |style| style.start);
        let end = cite.fields.explicit_short_span.as_ref().or(cite.fields.pin_cite.as_ref())
            .map_or(cite.span.end, |suffix| suffix.end.max(cite.span.end));
        let full = places.span(start, end);
        let kind = match cite.reasons.first().map(String::as_str) {
            Some("journal_grammar" | "article_grammar") => "journal",
            Some("book_grammar") => "book",
            Some("parliamentary_grammar") => "parliamentary",
            Some("ca_statute_grammar" | "titled_statute_grammar" | "statute_grammar" | "provider_statute_routing") => "statute",
            Some("provider_routing" | "reporter_grammar") => "case",
            Some("citation_grammar") => if cite.reasons.iter().any(|reason| reason == "kind_unclassified") { "other" } else { "case" },
            Some("online_grammar") => "other",
            _ => match &cite.authority {
                Authority::Case => "case", Authority::Journal => "journal",
                Authority::Book | Authority::BookChapter => "book",
                Authority::Bill | Authority::ParliamentaryPaper | Authority::Debate => "parliamentary",
                authority if authority.is_legislation() => "statute", _ => "other",
            },
        };
        // Keep this adapter's original reason vocabulary and borrowed-string
        // contract. The full engine record exposes its additional diagnostics.
        let reasons = cite.reasons.iter().enumerate().filter_map(|(index, reason)| {
            if index > 0 && !matches!(reason.as_str(), "same_text_style" | "pinpoint_grammar" | "short_form_suffix" | "kind_unclassified") { return None; }
            if reason == "pinpoint_grammar" && cite.fields.pin_cite_kind.is_none() { return None; }
            let reason = match reason.as_str() {
                "neutral_grammar" | "canlii_grammar" | "database_grammar" | "provider_statute_routing" => "provider_routing",
                "code_grammar" | "regulation_grammar" => "statute_grammar",
                reason => reason,
            };
            ["article_grammar", "book_grammar", "ca_statute_grammar", "citation_grammar",
                "journal_grammar", "kind_unclassified", "online_grammar", "parliamentary_grammar",
                "pinpoint_grammar", "provider_routing", "reporter_grammar", "same_text_style",
                "short_form_suffix", "statute_grammar", "titled_statute_grammar"]
                .into_iter().find(|known| *known == reason)
        }).collect();
        let (spans, pinpoints) = places.place((start, cite.span.end), (cite.span.start, cite.span.end), cite);
        CitationOccurrence { text: full.text, start: full.start, end: full.end, spans, format: cite.format.clone(), pinpoints,
            kind, short_form: cite.short_name.clone(), explicit_short_form: cite.explicit_short_name.clone(), reasons }
    }).collect()
}

pub fn authority_references_in_text(text: &str, offset: usize) -> Vec<AuthorityReferenceOccurrence> {
    let places = Places::new(text, offset);
    engine::find_references(text).into_iter().filter_map(|cite| {
        let reference = cite.fields.inline_reference.as_ref()?;
        let full = places.span(cite.full_span.start, cite.full_span.end);
        let (spans, pinpoints) = places.place((cite.full_span.start, reference.span.end),
            (reference.span.start, reference.span.end), &cite);
        Some(AuthorityReferenceOccurrence { text: full.text, start: full.start, end: full.end, spans, pinpoints,
            kind: match cite.form { Form::Ibid => "ibid", Form::Supra => "supra", _ => unreachable!() },
            note_number: reference.note })
    }).collect()
}
