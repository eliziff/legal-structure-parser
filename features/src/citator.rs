//! What the products build on a text's citations, read whole by the engine: the citations a provider's text names, the
//! keys a store looks them up by, the decision a reporter citation names, and whether a model's answer links a decision.
use legal_citations::{Authority, Citation, Form, Format, ParentheticalKind};
use legal_structure::{read_citations, ScalarText};
use serde::Serialize;

pub use legal_citations::excerpt::{classify_citator_excerpt, ExcerptClassification};

#[derive(Serialize)]
#[cfg_attr(feature = "binding-types", derive(ts_rs::TS))]
pub struct ProviderCitationMatch {
    pub text: String,
    pub start: usize,
    pub end: usize,
    pub family: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "binding-types", ts(optional))]
    pub jurisdiction: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "binding-types", ts(optional))]
    pub year: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "binding-types", ts(optional))]
    pub court: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "binding-types", ts(optional))]
    pub number: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "binding-types", ts(optional))]
    pub volume: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "binding-types", ts(optional))]
    pub reporter: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "binding-types", ts(optional))]
    pub page: Option<String>,
}

pub fn provider_citations_in_text(text: &str) -> Vec<ProviderCitationMatch> {
    provider_citations(text, &read_citations(text))
}

/// [`provider_citations_in_text`] over the text's citations already read (`reference_names::read_citations`).
pub fn provider_citations(text: &str, read: &[Citation]) -> Vec<ProviderCitationMatch> {
    let coordinates = ScalarText::new(text);
    read.iter().filter_map(|cite| {
        if cite.form != Form::Full { return None; }
        let family = match cite.format {
            Some(Format::Neutral) => "neutral", Some(Format::Reporter) => "reporter",
            Some(Format::CanLii) => "canlii", Some(Format::Database) => "database",
            _ if cite.authority.is_legislation() => "statute", _ => return None,
        };
        let end = cite.parentheticals.iter().filter(|item| item.kind == ParentheticalKind::Court
            && item.span.start >= cite.span.end && text[cite.span.end..item.span.start].trim().is_empty())
            .map(|item| item.span.end).max().unwrap_or(cite.span.end);
        Some(ProviderCitationMatch { text: text[cite.span.start..end].to_owned(),
            start: coordinates.utf16_at_byte(cite.span.start).unwrap(),
            end: coordinates.utf16_at_byte(end).unwrap(), family,
            jurisdiction: cite.jurisdiction.clone(), year: cite.fields.year.clone(),
            court: cite.court.as_ref().map(|court| court.text.clone()).or_else(|| cite.fields.series.clone()),
            number: cite.fields.number.clone(), volume: cite.fields.volume.clone(),
            reporter: cite.fields.reporter.clone(), page: cite.fields.page.clone() })
    }).collect()
}

/// Whether a model's answer links a Canadian decision, which it must not cite by address: a markdown link or a bare
/// address to a page whose paragraphs CanLII's or Decisia's anchors reach, a B.C. court's judgment text or the Supreme
/// Court's case page. A link whose label writes a Canadian neutral citation (of a court CanLII routes, from 1900) is
/// read as that citation, and its address is not counted.
pub fn canadian_decision_link(answer: &str) -> bool {
    use std::sync::LazyLock;
    static LABELLED: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"\[([^\]\r\n]+)\]\(([^)\r\n]*)\)").unwrap());
    static LINKED: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"\[[^\]\r\n]+\]\((https?://[^\s)]+)\)").unwrap());
    static BARE: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r#"https?://[^\s<>"')\]]+"#).unwrap());
    let cited = |label: &str| provider_citations_in_text(label).into_iter().any(|cite| cite.family == "neutral"
        && cite.year.as_deref().is_some_and(|year| year.starts_with("19") || year.starts_with("20"))
        && legal_citations::url::source_canlii_routes().contains_key(&cite.court.unwrap_or_default().to_uppercase()));
    let decision = |raw: &str| url::Url::parse(raw).is_ok_and(|url| {
        let host = url.host_str().unwrap_or("");
        let (host, path) = (host.strip_prefix("www.").unwrap_or(host), url.path().to_lowercase());
        legal_citations::url::source_anchor_within(url.as_str(), "paragraph", "par1", None).is_some()
            || (host == "bccourts.ca" && path.contains("/jdb-txt/")) || (host == "scc-csc.ca" && path.contains("/case-dossier/"))
    });
    let read = LABELLED.replace_all(answer, |found: &regex::Captures| {
        if cited(&found[1]) { found[1].to_owned() } else { found[0].to_owned() }
    });
    LINKED.captures_iter(&read).any(|found| decision(&found[1]))
        || BARE.find_iter(&read).any(|found| decision(found.as_str().trim_end_matches(['.', ',', ';', ':', '!', '?'])))
}

pub fn citation_lookup_key(text: &str) -> String {
    legal_citations::key::key_for_text(text).unwrap_or_default()
}

/// The decision a Canadian reporter citation names, for a store that does not index the reporter to find by its style
/// of cause: the style as written, the citation's year, and the neutral codes of the court the citation names
/// (`(Ont CA)`, or the one court its reporter reports). None where the text is not one such citation with its style,
/// year and court. A volume's bracketed year is taken as the decision's: allowing the year before let the 1993 Haig v
/// Canada name the 1992 one.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[cfg_attr(feature = "binding-types", derive(ts_rs::TS))]
pub struct ReporterDecision {
    pub name: String,
    pub year: i32,
    pub courts: Vec<String>,
}

pub fn reporter_decision(text: &str) -> Option<ReporterDecision> {
    let citations = read_citations(text);
    let [citation] = citations.iter().filter(|citation| citation.form == Form::Full).collect::<Vec<_>>()[..]
        else { return None };
    if citation.format != Some(Format::Reporter) || citation.authority != Authority::Case || citation.is_ambiguous() {
        return None;
    }
    let name = citation.style.as_ref()?.text.trim().to_owned();
    let year = citation.fields.year_number?;
    let court = legal_citations::registry::registry().court(&citation.court.as_ref()?.id)?;
    if !(court.jurisdiction == "ca" || court.jurisdiction.starts_with("ca-")) || court.neutral.is_empty() || name.is_empty() {
        return None;
    }
    Some(ReporterDecision { name, year,
        courts: court.neutral.iter().map(|code| code.to_uppercase()).collect() })
}

pub fn caselaw_citation_lookup_key(text: &str) -> Result<String, &'static str> {
    legal_citations::key::key_for_text(text).map_err(|error| match error {
        legal_citations::key::KeyError::NoCitation => "no citation was found",
        legal_citations::key::KeyError::Multiple(_) => "citation must identify one citation form; multiple citations were found",
        legal_citations::key::KeyError::NoIdentity => "the citation has no unambiguous authority identity",
    })
}

pub fn has_citation_in_text(text: &str) -> Result<bool, String> { Ok(legal_citations::has_citation(text)) }
