//! A passage's link on a source's page: the address the citation engine gives the page at the passage's anchor,
//! with the text fragments the planner gives the passage's block and quotations. These are the links Beaver's
//! legalSourceLinks.ts makes (buildLegalSourcePinpoint, citedPassageLink, and A2AJ Law Web's).

use legal_structure::{provision_mark, NodeKind, DocumentQuery, DocumentStructure, TextFragmentPlan};
use legal_document_query::source_text_fragment_plan;
#[cfg(feature = "courtlistener")]
use legal_document_query::TextFragmentPage;
use regex::Regex;
use std::sync::OnceLock;
use legal_citations::reference_names::{cited_names, read_citations, reference_name_ends};
use legal_citations::url::{
    is_pdf_address, law_web_document, passage_locator, publisher_annotates_legal_references,
    publisher_glues_section_labels, publisher_may_repeat_passages, source_anchor_within, source_url,
};
use serde::{Deserialize, Serialize};
#[cfg(feature = "courtlistener")]
use crate::courtlistener_page::{print_page, PrintedPage};
use crate::quote_location::{QuoteBlockKind, QuoteLocation, QuoteSource};
#[cfg(feature = "courtlistener")]
pub use crate::courtlistener_page::{courtlistener_page_document, courtlistener_printed_renditions,CourtListenerAnchor, CourtListenerCluster, CourtListenerOpinion};

/// A PDF of the source a reader may be sent to instead of its page.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[cfg_attr(feature = "binding-types", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct VerifiedPdf {
    pub url: String,
    #[serde(default)]
    #[cfg_attr(feature = "binding-types", ts(as = "Option<bool>", optional))]
    pub pdf_only: bool,
}

/// The PDF a Decisia decision's page offers, read off its index page; none where `page` is no Decisia decision's, or
/// its index offers none or could not be had.
pub fn decisia_pdf(page: &str) -> Option<VerifiedPdf> {
    let index = legal_citations::url::decisia_index(page)?;
    let reply = crate::http::send(&index, "text/html,application/xhtml+xml", None, None, Some(crate::http::DAY)).ok()?;
    (200..300).contains(&reply.status).then(|| decisia_markup_pdf(&reply.body, &index)).flatten()
}

pub use legal_citations::url::decisia_index;

/// The PDF a Decisia decision's index page (`markup`, at `index`) offers in its own controls.
pub fn decisia_markup_pdf(markup: &str, index: &str) -> Option<VerifiedPdf> {
    legal_citations::url::decisia_pdf(markup, index).map(|(url, pdf_only)| VerifiedPdf { url, pdf_only })
}

#[derive(Clone, Debug, Deserialize)]
#[cfg_attr(feature = "binding-types", derive(ts_rs::TS))]
#[cfg_attr(feature = "binding-types", ts(optional_fields = nullable))]
#[serde(rename_all = "camelCase")]
pub struct PassageLinkRequest {
    pub url: String,
    pub anchor: Option<String>,
    pub block_text: String,
    #[serde(default)]
    #[cfg_attr(feature = "binding-types", ts(as = "Option<Vec<String>>", optional))]
    pub quotes: Vec<String>,
    /// Prefer one directive per HTML block where that paints the same words, each once.
    #[serde(default)]
    #[cfg_attr(feature = "binding-types", ts(as = "Option<bool>", optional))]
    pub prefer_independent_html_blocks: bool,
    pub verified_pdf: Option<VerifiedPdf>,
}

#[derive(Clone, Debug, Serialize)]
#[cfg_attr(feature = "binding-types", derive(ts_rs::TS))]
#[serde(rename_all = "camelCase")]
pub struct PassageLink {
    pub target: String,
    pub plan: Option<TextFragmentPlan>,
}

/// A passage of an A2AJ document, for the link it is routed to (`source_link`).
#[derive(Clone, Debug, Deserialize)]
#[cfg_attr(feature = "binding-types", derive(ts_rs::TS))]
#[cfg_attr(feature = "binding-types", ts(optional_fields = nullable))]
#[serde(rename_all = "camelCase")]
pub struct SourceLinkRequest {
    /// The publisher's page A2AJ names for the document, where it names one.
    pub url: Option<String>,
    /// The document's citation, as A2AJ Law Web's reader finds it.
    pub citation: String,
    /// `cases` or `laws`.
    #[serde(default)]
    #[cfg_attr(feature = "binding-types", ts(as = "Option<String>", optional))]
    pub doc_type: String,
    /// The passage's locator where the citation pinpoints one: its kind (`paragraph`, `section`, `page`) and the label
    /// the document prints (`12`, `5(2)`, `3`).
    pub locator: Option<SourceLocator>,
    pub block_text: String,
    #[serde(default)]
    #[cfg_attr(feature = "binding-types", ts(as = "Option<Vec<String>>", optional))]
    pub quotes: Vec<String>,
    /// The citation's pinpoints (`par12`, `sec6subsec1`, `sec6(1)(c)`): a passage cited without a quotation is
    /// linked at them, as a citation's pinpoint is (`cited_passage_link`).
    #[serde(default)]
    #[cfg_attr(feature = "binding-types", ts(as = "Option<Vec<String>>", optional))]
    pub pinpoints: Vec<String>,
    pub verified_pdf: Option<VerifiedPdf>,
}

#[derive(Clone, Debug, Deserialize)]
#[cfg_attr(feature = "binding-types", derive(ts_rs::TS))]
pub struct SourceLocator {
    pub kind: String,
    pub label: String,
}

/// The link a passage of an A2AJ document is routed to, planned against `structure` (the document's text): on the
/// publisher's page A2AJ names where that page prints an anchor for the pinpoint (the anchor is where a link lands
/// when its words do not paint), else on the document's CanLII page; the page that exists where only one does; else
/// on A2AJ Law Web's reader, where the passage plans whole there. Measured 2026-10-18 on 3,904 passages judged on
/// both pages: publisher always 99.08% painted on the words / 99.28% on the words or at the anchor; CanLII always
/// 98.13 / 99.46; this rule 99.15 / 99.54. Only the page linked is planned. `canlii`: the document's CanLII page, as
/// its reading read it off its citations (`a2aj::Metadata::canlii_url`).
pub fn source_link(query: &DocumentQuery, structure: &DocumentStructure, canlii: Option<&str>, request: &SourceLinkRequest)
    -> Option<String> {
    // A pinpoint cited without a quotation: its paragraph's or provision's anchor in the engine's form (`par12`,
    // `sec6subsec1`; a provision's part, "6(1)(c)", is anchored at its provision and painted from `pinpoints`), as the
    // measured routing linked it.
    let locator = request.locator.as_ref().map(|locator| (locator.kind.as_str(), locator.label.as_str()));
    let pinpoint = request.quotes.is_empty().then_some(locator).flatten()
        .and_then(|(kind, label)| match kind {
            "paragraph" => Some(("paragraph", format!("par{label}"))),
            "section" => {
                let provision = label.split('(').next().unwrap_or(label).trim();
                (!provision.is_empty()).then(|| ("section", format!("{}{provision}", provision_mark(Some("section")))))
            }
            _ => None,
        });
    let anchor_on = |page: &str| match &pinpoint {
        Some((kind, engine)) => source_anchor_within(page, kind, engine, None),
        None => locator.and_then(|(kind, label)| source_anchor_within(page, kind, label, None)),
    };
    let link = |page: &str, verified_pdf: Option<VerifiedPdf>| match &pinpoint {
        Some((kind, engine)) => pinpoint_link(query, structure, page, kind, engine, &request.pinpoints),
        None => passage_link(query, structure, &PassageLinkRequest {
            url: page.to_owned(), anchor: anchor_on(page), block_text: request.block_text.clone(),
            quotes: request.quotes.clone(), prefer_independent_html_blocks: false, verified_pdf,
        }),
    };
    let laws = request.doc_type == "laws";
    let publisher = || request.url.as_deref().and_then(|page| link(page, request.verified_pdf.clone()));
    let canlii = || canlii.and_then(|page| link(page, None));
    let routed = if request.url.as_deref().and_then(anchor_on).is_some() {
        publisher().or_else(canlii)
    } else {
        canlii().or_else(publisher)
    };
    routed.map(|link| link.target).or_else(|| law_web_link(query, structure, &request.citation,
        if laws { "laws" } else { "cases" }, &request.block_text, &request.quotes))
}

/// A source a passage of it is linked on, as a host's reference names it: its provider, its kind (`legislation` for
/// a statute), its citation and its page.
#[derive(Clone, Debug, Deserialize)]
#[cfg_attr(feature = "binding-types", derive(ts_rs::TS))]
#[cfg_attr(feature = "binding-types", ts(optional_fields = nullable))]
pub struct LinkedSource {
    pub provider: String,
    pub kind: String,
    pub citation: Option<String>,
    pub url: Option<String>,
}

impl LinkedSource {
    /// How its quotations are located: a provider's text, a PDF attached for it (a statute's by its provisions).
    pub fn quote_source(&self) -> QuoteSource {
        match (self.provider.as_str(), self.kind.as_str()) {
            ("attached", "legislation") => QuoteSource::Legislation,
            ("attached", _) => QuoteSource::Pdf,
            _ => QuoteSource::Text,
        }
    }

    /// A passage of its A2AJ text, linked where the engine routes it (`source_link`); None for another provider's.
    pub fn routed_link(&self, query: &DocumentQuery, structure: &DocumentStructure, canlii: Option<&str>,
        locator: Option<SourceLocator>, block_text: String, quotes: Vec<String>, pinpoints: Vec<String>) -> Option<String> {
        let citation = self.citation.clone().filter(|citation| !citation.is_empty() && self.provider == "a2aj")?;
        let doc_type = if self.kind == "legislation" { "laws" } else { "cases" }.into();
        source_link(query, structure, canlii, &SourceLinkRequest { url: self.url.clone(), citation, doc_type, locator,
            block_text, quotes, pinpoints, verified_pdf: None })
    }
}

/// `link` of an address as a host writes it: a path on the host ("/api/…") linked as an address on a local origin and
/// given back as a path, None where its link leaves the host; any other address linked as written.
pub fn on_host(raw: &str, link: impl FnOnce(&str) -> Option<String>) -> Option<String> {
    const HOST: &str = "http://mike.local";
    if !raw.starts_with('/') || raw.starts_with("//") || raw.contains('\\') { return link(raw); }
    link(&format!("{HOST}{raw}"))?.strip_prefix(HOST).filter(|path| path.starts_with('/')).map(str::to_owned)
}

pub fn host_source_url(raw: &str, anchor: Option<&str>) -> Option<String> { on_host(raw, |url| source_url(url, anchor)) }

pub fn host_passage_link(query: &DocumentQuery, structure: &DocumentStructure, request: &PassageLinkRequest) -> Option<PassageLink> {
    let mut plan = None;
    let target = on_host(&request.url, |url| passage_link(query, structure, &PassageLinkRequest { url: url.to_owned(), ..request.clone() })
        .map(|link| { plan = link.plan; link.target }))?;
    Some(PassageLink { target, plan })
}

/// The link opening a source at a quotation found in it: the page of the block holding the quoted words, at the
/// block's anchor where the page has one for its label (CanLII's #par12 or #sec4), else its node's, painting the words
/// found; an A2AJ text's where the engine routes the passage; a CourtListener case's on the page CourtListener prints
/// for it (`page`, its model from bulk data: courtlistener_quote_link). None for a quotation in no block, or a source
/// with no page.
pub fn quote_link(query: &DocumentQuery, structure: &DocumentStructure, canlii: Option<&str>, source: &LinkedSource,
    #[cfg(feature = "courtlistener")] page: Option<&CourtListenerPage>, found: &QuoteLocation, quote: &str) -> Option<String> {
    #[cfg(feature = "courtlistener")]
    if let Some(page) = page {
        let url = source.url.as_deref().filter(|url| !url.is_empty())?;
        return courtlistener_quote_link(page, url, found, quote).map(|link| link.target);
    }
    #[cfg(not(feature = "courtlistener"))]
    let _ = quote;
    let url = source.url.as_deref().filter(|url| !url.is_empty() && !found.text.is_empty())?;
    let label = found.labels.first().filter(|label| label.kind != QuoteBlockKind::PdfPage);
    let (kind, node) = match label.map(|label| label.kind) {
        Some(QuoteBlockKind::Paragraph) => ("paragraph", NodeKind::Paragraph),
        Some(QuoteBlockKind::Section) => ("section", NodeKind::Section),
        _ => ("page", NodeKind::Page),
    };
    let anchor = label.and_then(|label| (label.kind != QuoteBlockKind::Page).then(|| source_anchor_within(url, kind, &label.shown, None)).flatten()
        .or_else(|| (!label.label.is_empty()).then(|| query.read_range(structure, node, &label.label, &label.label, 0)?
            .selected.into_iter().next()?.reading.node.anchor.clone()).flatten()));
    let quotes = vec![if found.correction.fragment.is_empty() { quote } else { found.correction.fragment.as_str() }.to_owned()];
    let locator = label.filter(|label| label.kind != QuoteBlockKind::Page).map(|label| SourceLocator { kind: kind.into(), label: label.label.clone() });
    (found.location != "unmatched" && host_source_url(url, anchor.as_deref()).is_some()).then(|| source.routed_link(query, structure,
        canlii, locator, found.text.clone(), quotes.clone(), Vec::new())).flatten()
        .or_else(|| host_passage_link(query, structure, &PassageLinkRequest { url: url.to_owned(), anchor, block_text: found.text.clone(),
            quotes, prefer_independent_html_blocks: false, verified_pdf: None }).map(|link| link.target))
}

/// A pinpoint linked on `page` as a citation's pinpoint is (`cited_passage_link`: the cited paragraph or provision,
/// the part its pinpoints name, painted where it plans whole), at the anchor that page prints for it, or its words
/// alone where the page prints none.
fn pinpoint_link(query: &DocumentQuery, structure: &DocumentStructure, page: &str, kind: &str, engine: &str,
    pinpoints: &[String]) -> Option<PassageLink> {
    let page = page.split('#').next().unwrap_or(page);
    let linked = cited_passage_link(query, structure, &format!("{page}#{engine}"), pinpoints)?;
    let (base, fragment) = linked.split_once('#').unwrap_or((&linked, ""));
    let directives = fragment.strip_prefix(engine).unwrap_or("");
    let fragment = format!("{}{directives}", source_anchor_within(base, kind, engine, None).unwrap_or_default());
    Some(PassageLink { target: if fragment.is_empty() { base.to_owned() } else { format!("{base}#{fragment}") }, plan: None })
}

fn append_directives(url: &str, directives: &[String]) -> String {
    match (directives.is_empty(), url.contains('#')) {
        (true, _) => url.to_owned(),
        (false, true) => format!("{url}:~:{}", directives.join("&")),
        (false, false) => format!("{url}#:~:{}", directives.join("&")),
    }
}

/// Where the names of legal references end in a document's text: those its reading's citations give (`known`), else
/// those its text is read for here, once per document (DocumentQuery::read_legal_reference_ends).
fn legal_reference_ends(text: &str, known: Option<&[String]>) -> Vec<usize> {
    match known {
        Some(names) => reference_name_ends(text, names),
        None => reference_name_ends(text, &cited_names(&read_citations(text))),
    }
}

/// The passage's link on the page at `request.url`:the page at the passage's anchor, its block's or quotations'
/// fragments planned against `structure`; a verified PDF where the page cannot be planned whole and the PDF can.
pub fn passage_link(query: &DocumentQuery, structure: &DocumentStructure, request: &PassageLinkRequest)
    -> Option<PassageLink> {
    let base = source_url(&request.url, request.anchor.as_deref())?;
    if request.block_text.is_empty() {
        return Some(PassageLink { target: base, plan: None });
    }
    let plan = |url: &str, pdf: bool| {
        let annotated = publisher_annotates_legal_references(url);
        if annotated {
            query.read_legal_reference_ends(structure, legal_reference_ends);
        }
        let fragments = |split: bool| query.text_fragment_plan(structure, &request.block_text, &request.quotes, pdf,
            annotated, split, publisher_may_repeat_passages(url), publisher_glues_section_labels(url));
        let whole = fragments(false);
        let value = whole.directives.first().and_then(|directive| directive.strip_prefix("text=")).unwrap_or("");
        let simple_range = whole.directives.len() == 1 && value.split(',').count() == 2
            && !value.contains("-,") && !value.contains(",-");
        if !request.prefer_independent_html_blocks || pdf || !simple_range {
            return whole;
        }
        let blocks = fragments(true);
        if blocks.source_safe_complete && blocks.directives.len() >= 2 && blocks.painted_words == whole.painted_words
            && query.text_statistics(structure, &blocks.paint_quotes).iter().all(|found| found.occurrences == 1) {
            blocks
        } else {
            whole
        }
    };
    let verified = request.verified_pdf.as_ref()
        .and_then(|pdf| source_url(&pdf.url, request.anchor.as_deref()).map(|url| (url, pdf.pdf_only)));
    let mut target = base.clone();
    let mut pdf = is_pdf_address(&target);
    if !pdf {
        if let Some((url, true)) = &verified {
            target = url.clone();
            pdf = true;
        }
    }
    let mut selected = plan(&target, pdf);
    if !pdf && !selected.source_safe_complete {
        if let Some((url, _)) = &verified {
            let fallback = plan(url, true);
            if fallback.source_safe_complete || fallback.painted_words > selected.painted_words {
                target = url.clone();
                selected = fallback;
            }
        }
    }
    Some(PassageLink { target: append_directives(&target, &selected.directives), plan: Some(selected) })
}

/// The link citing a passage by its anchor (`…#par12`, `…#sec7`): the paragraph's, or the provision's (the part
/// of it a pinpoint names, else its opening block), fragments added where they plan whole.
pub fn cited_passage_link(query: &DocumentQuery, structure: &DocumentStructure, url: &str, pinpoints: &[String])
    -> Option<String> {
    let url = source_url(url, None)?;
    let Some((locator, part)) = passage_locator(&url, pinpoints) else { return Some(url) };
    let section = locator.kind == "section";
    let (pdf, annotated) = (is_pdf_address(&url), publisher_annotates_legal_references(&url));
    if annotated {
        query.read_legal_reference_ends(structure, legal_reference_ends);
    }
    let kind = if section { NodeKind::Section } else { NodeKind::Paragraph };
    let plan = |target: &str| query.range_fragment_plan(structure, kind, target, target, pdf, annotated, section,
        publisher_may_repeat_passages(&url), publisher_glues_section_labels(&url))
        .filter(|plan| plan.source_safe_complete && !plan.directives.is_empty());
    // A part the pinpoint names is painted or nothing is: the provision's opening block in its place would paint the
    // wrong part (measured 2026-10-18, 13 links).
    let planned = match part.as_deref() { Some(part) => plan(part), None => plan(&locator.label) };
    Some(planned.map_or_else(|| url.clone(), |plan| append_directives(&url, &plan.directives)))
}

/// The passage on A2AJ Law Web's reader of the document, planned over the text that reader shows
/// ([`law_web_page_text`]): None where the plan is incomplete there.
pub fn law_web_link(query: &DocumentQuery, structure: &DocumentStructure, citation: &str, doc_type: &str,
    block_text: &str, quotes: &[String]) -> Option<String> {
    let laws = doc_type == "laws";
    let page = query.source_page(|| law_web_page_text(&structure.text, laws, Some(LAW_WEB_FIRST_FETCH)));
    let shown = |text: &str| law_web_page_text(text, laws, None);
    let quotes = quotes.iter().map(|quote| shown(quote)).collect::<Vec<_>>();
    let plan = source_text_fragment_plan(&shown(block_text), page, &quotes);
    if citation.is_empty() || !plan.source_safe_complete || plan.directives.is_empty() {
        return None;
    }
    Some(format!("{}#:~:{}", law_web_document(citation, doc_type), plan.directives.join("&")))
}

/// A case's page on CourtListener, read from its bulk data alone (courtlistener_page.rs prints it as CourtListener's code
/// publishes it): the words the page prints (`text`, one line per block), which of them are page labels and note calls,
/// and the places it can be linked at.
#[cfg(feature = "courtlistener")]
pub struct CourtListenerPage {
    page: TextFragmentPage,
    marks: Vec<(usize, usize)>,
    anchors: Vec<CourtListenerAnchor>,
    article: usize,
    /// The page's letters and digits, lowercase, marks left out; for each byte of them the byte of the text it came from.
    letters: String,
    source: Vec<u32>,
    /// Where the text's words start and end (bytes, in order), as a browser's text-fragment matcher reads words (UAX #29):
    /// an underscore joins them ("justice____"), and so does a stop between digits ("1833.12", a year and a note's call).
    word_starts: Vec<usize>,
    word_ends: Vec<usize>,
}

/// A word a reader's text glues to the star page before it ("*504light", "*427a" stays a page): the word alone.
#[cfg(feature = "courtlistener")]
fn unglued_star(word: &str) -> &str {
    let Some(rest) = word.strip_prefix('*') else { return word };
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    let tail = &rest[digits..];
    if digits == 0 || tail.chars().count() <= 1 { word } else { tail }
}

/// A character's letters and digits as the page's words are matched: compatibility forms taken apart ("ﬀ" is "ff"),
/// accents dropped, lowercased.
#[cfg(feature = "courtlistener")]
fn letter_keys(character: char, mut push: impl FnMut(char)) {
    unicode_normalization::char::decompose_compatible(character, |part| {
        if part.is_alphanumeric() && !unicode_normalization::char::is_combining_mark(part) {
            part.to_lowercase().for_each(&mut push);
        }
    });
}

#[cfg(feature = "courtlistener")]
fn star_page(word: &str) -> bool {
    word.strip_prefix('*').is_some_and(|number| !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit()))
}

#[cfg(feature = "courtlistener")]
impl CourtListenerPage {
    /// The page of a case from its bulk data.
    pub fn new(cluster: &CourtListenerCluster) -> Self {
        let PrintedPage { text, marks, anchors, article } = print_page(cluster);
        let (mut letters, mut source) = (String::with_capacity(text.len()), Vec::with_capacity(text.len()));
        let mut open = marks.iter().peekable();
        for (at, character) in text.char_indices() {
            while open.peek().is_some_and(|mark| mark.1 <= at) {
                open.next();
            }
            if open.peek().is_some_and(|mark| mark.0 <= at) {
                continue;
            }
            letter_keys(character, |lower| {
                letters.push(lower);
                source.resize(letters.len(), at as u32);
            });
        }
        let mut words = Vec::<(usize, usize)>::new();
        for (at, segment) in unicode_segmentation::UnicodeSegmentation::split_word_bound_indices(text.as_str()) {
            // A run of underscores is a word too, as ICU's word rule reads it ("____").
            if segment.chars().any(|character| character.is_alphanumeric() || character == '_') {
                words.push((at, at + segment.len()));
            }
        }
        // A mark printed inside a word leaves it one word ("evi*228dence"): the word ending where the mark starts and
        // the one running on past where it ends (from inside it, "228dence", or right after it) are read as one.
        let mut glued = vec![false; words.len()];
        for &(start, end) in &marks {
            let before = words.partition_point(|word| word.1 < start);
            if words.get(before).is_some_and(|word| word.1 == start)
                && words.get(before + 1).is_some_and(|word| word.0 >= start && word.0 <= end && word.1 > end) {
                glued[before] = true;
            }
        }
        let (mut word_starts, mut word_ends) = (Vec::new(), Vec::new());
        for (index, &(start, end)) in words.iter().enumerate() {
            if index == 0 || !glued[index - 1] {
                word_starts.push(start);
                word_ends.push(end);
            } else if let Some(last) = word_ends.last_mut() {
                *last = end;
            }
        }
        Self { page: TextFragmentPage::new(text), marks, anchors, article, letters, source, word_starts, word_ends }
    }

    /// `start..end` widened to whole words, so a term starts and ends on a browser's word boundary: a word the span
    /// begins or ends inside is taken whole ("in*922tent", "*1356It", "justice____", "752.4"), since a browser matches
    /// across a page mark but never inside a word (Chrome, 2026-11-19). None where no word stands inside.
    fn on_words(&self, start: usize, end: usize) -> Option<(usize, usize)> {
        let word = self.word_starts.partition_point(|&at| at <= start);
        let first = match word.checked_sub(1) {
            Some(index) if self.word_ends[index] > start => self.word_starts[index],
            _ => *self.word_starts.get(word)?,
        };
        let word = self.word_ends.partition_point(|&at| at < end);
        let last = match self.word_ends.get(word) {
            Some(&word_end) if self.word_starts[word] < end => word_end,
            _ => *self.word_ends.get(word.checked_sub(1)?)?,
        };
        (first < last).then_some((first, last))
    }

    /// The byte of the text where the opinion tab's article begins: above it the site's menu, sidebar and caption.
    pub fn article_start(&self) -> usize {
        self.article
    }

    pub fn text(&self) -> &str {
        self.page.text()
    }

    pub fn marks(&self) -> &[(usize, usize)] {
        &self.marks
    }

    pub fn anchors(&self) -> &[CourtListenerAnchor] {
        &self.anchors
    }

    /// Which of the places the page prints the words from byte `start` to `end` this is, and how many there are (read
    /// past marks, as `locate` reads them): `(ordinal, occurrences)`.
    pub fn occurrence(&self, start: usize, end: usize) -> (usize, usize) {
        let (from, to) = (self.source.partition_point(|&at| (at as usize) < start), self.source.partition_point(|&at| (at as usize) < end));
        let Some(key) = self.letters.get(from..to).filter(|key| !key.is_empty()) else { return (0, 0) };
        let places = self.letters.match_indices(key).map(|(at, _)| at).collect::<Vec<_>>();
        (places.partition_point(|&at| at < from), places.len())
    }

    /// The page's words from byte `start` to `end` without its marks (its page labels and note calls): the words a
    /// reader reads there.
    pub fn unmarked(&self, start: usize, end: usize) -> String {
        let mut words = String::new();
        let mut at = start;
        for &(mark_start, mark_end) in self.marks.iter().skip(self.marks.partition_point(|mark| mark.1 <= start)) {
            if mark_start >= end {
                break;
            }
            words.push_str(&self.text()[at..mark_start.max(at)]);
            at = at.max(mark_end);
        }
        words.push_str(&self.text()[at.min(end)..end]);
        words
    }

    /// Where `words` print, read past marks, line ends and word breaks: the bytes of the text from their first to their
    /// last, inside `within` where given.
    fn locate(&self, words: &str, within: Option<(usize, usize)>) -> Option<(usize, usize)> {
        // A paragraph's printed number stands in a reader's text; a page holding that paragraph in another record's
        // printing has none.
        self.locate_words(words, within).or_else(|| {
            let (first, rest) = words.trim_start().split_once(char::is_whitespace)?;
            first.bytes().all(|byte| byte.is_ascii_digit()).then(|| self.locate_words(rest, within)).flatten()
        })
    }

    fn locate_words(&self, words: &str, within: Option<(usize, usize)>) -> Option<(usize, usize)> {
        self.locate_after(words, within.map_or(0, |(start, _)| start), within.map(|(_, end)| end), false)
    }

    /// Where `words` print first (the `latest` time) at or after byte `after` of the text, ending by byte `limit` where
    /// given.
    fn locate_after(&self, words: &str, after: usize, limit: Option<usize>, latest: bool) -> Option<(usize, usize)> {
        // A reader's text may hold a star page ("stems *76 from"), left out of `letters` as a mark.
        let mut wanted = String::new();
        words.split_whitespace().filter(|word| !star_page(word)).map(unglued_star).flat_map(str::chars)
            .for_each(|character| letter_keys(character, |lower| wanted.push(lower)));
        if wanted.is_empty() {
            return None;
        }
        // Only the letters from `after` to `limit` are searched (a character's bytes share their source byte, so the
        // bound falls between characters).
        let from = self.source.partition_point(|&at| (at as usize) < after);
        let to = limit.map_or(self.letters.len(), |limit| self.source.partition_point(|&at| (at as usize) < limit));
        let letters = self.letters.get(from..to)?;
        let found = from + if latest { letters.rfind(&wanted)? } else { letters.find(&wanted)? };
        let start = self.source[found] as usize;
        let last = self.source[found + wanted.len() - 1] as usize;
        Some((start, last + self.text()[last..].chars().next().map_or(0, char::len_utf8)))
    }

    /// Where the page prints the case's words a located quotation quotes (the CourtListener text the locator matched
    /// it to): its correction's fragment in the passage; else the quotation as corrected to the source's words (the
    /// author's changes bracketed, omissions as ellipses) in the region the locator found it in, part by part.
    pub fn quoted_words(&self, found: &QuoteLocation, quote: &str) -> Vec<(usize, usize)> {
        let correction = &found.correction;
        let quote = quote.to_owned();
        let words = if !correction.fragment.is_empty() { &correction.fragment }
            else if correction.corrected.is_empty() { &quote } else { &correction.corrected };
        // Inside the case's text the locator found them in, where the page prints it so: the region around them, else
        // the passage; else from the page of the reporter it found them on. The first copy of the words anywhere on the
        // page may be another passage's (a syllabus, an earlier quotation of the same words); only failing all of
        // these, anywhere.
        let bound = [&correction.region, &found.text].into_iter().filter(|text| !text.is_empty())
            .find_map(|text| self.locate(text, None)).or_else(|| self.found_page(found));
        let spans = self.quoted_spans(bound, std::slice::from_ref(words));
        if spans.is_empty() && bound.is_some() { self.quoted_spans(None, std::slice::from_ref(words)) } else { spans }
    }

    /// From the page of the reporter the locator found a quotation on, where this page prints its label once, to the
    /// page's end: a quotation starts on its page and may run past any later label (another reporter's among them).
    fn found_page(&self, found: &QuoteLocation) -> Option<(usize, usize)> {
        let label = found.labels.iter().filter(|label| label.kind == QuoteBlockKind::Page)
            .find_map(|label| self.anchors.iter().find(|anchor| anchor.kind == "page" && anchor.unique && anchor.id == label.label))?;
        Some((label.at, self.text().len()))
    }

    /// Where the words of a passage print on the page (bytes of its text), inside `block` (bytes of the text) where
    /// given: each a term's words, starting and ending on a browser's word boundary. The page
    /// prints its marks among them (a star page, a note's call), which a reader's text does not hold. A quotation the
    /// page does not print whole is its parts between its edits (an omission, a bracketed change: quote_verification's
    /// marks) of three words or more (fewer stand anywhere): the longest where the passage holds it, the others
    /// nearest it on their side, in order; a part the page does not print there is not its words.
    fn quoted_spans(&self, block: Option<(usize, usize)>, quotes: &[String]) -> Vec<(usize, usize)> {
        static EDIT: std::sync::OnceLock<regex::Regex> = std::sync::OnceLock::new();
        let edit = EDIT.get_or_init(|| regex::Regex::new(r"\[[^\]\r\n]*\]|…|\.{3,4}|\.(?: \.){2,3}|\*(?: ?\*){2}").unwrap());
        let end = block.map_or(self.text().len(), |block| block.1);
        let mut spans = Vec::new();
        for quote in quotes {
            // The whole quotation where the page prints it so; else its parts.
            if let Some(span) = self.locate(quote, block).and_then(|(start, end)| self.on_words(start, end)) {
                spans.push(span);
                continue;
            }
            // Parts only inside the passage the page prints: a part alone is too short to be found anywhere else.
            let Some((start, _)) = block else { continue };
            let parts = edit.split(quote).filter(|part| part.split(|character: char| !character.is_alphanumeric())
                .filter(|word| !word.is_empty()).count() >= 3).collect::<Vec<_>>();
            let Some(longest) = (0..parts.len()).max_by_key(|&index| parts[index].len()) else { continue };
            let found = |part: &str, after: usize, limit: usize, latest: bool| self.locate_after(part, after, Some(limit), latest)
                .and_then(|(start, end)| self.on_words(start, end));
            let Some(anchor) = found(parts[longest], start, end, false) else { continue };
            let mut placed = vec![anchor];
            let mut before = anchor.0;
            for part in parts[..longest].iter().rev() {
                if let Some(span) = found(part, start, before, true) {
                    before = span.0;
                    placed.insert(0, span);
                }
            }
            let mut after = anchor.1;
            for part in &parts[longest + 1..] {
                if let Some(span) = found(part, after, end, false) {
                    after = span.1;
                    placed.push(span);
                }
            }
            spans.extend(placed);
        }
        spans.into_iter().flat_map(|span| self.without_underscores(span)).collect()
    }

    /// `span` in parts without its words that hold an underscore: the page prints an OCR'd rule or blank ("plea____",
    /// "___ So.2d at ___") as letters a browser reads as one word with them (UAX #29 joins "_"), and a plan spells no
    /// underscore (the shared planner reads `_` as markdown emphasis), so a term spanning one matches nothing (Chrome,
    /// 2026-11-21: 13 links).
    fn without_underscores(&self, (start, end): (usize, usize)) -> Vec<(usize, usize)> {
        let text = self.text();
        let first = self.word_starts.partition_point(|&at| at < start);
        let last = self.word_ends.partition_point(|&at| at <= end);
        let mut parts = Vec::new();
        let mut open: Option<(usize, usize)> = None;
        for word in first..last {
            let (word_start, word_end) = (self.word_starts[word], self.word_ends[word]);
            if text[word_start..word_end].contains('_') {
                parts.extend(open.take());
            } else {
                open = Some(open.map_or((word_start, word_end), |(part_start, _)| (part_start, word_end)));
            }
        }
        parts.extend(open);
        parts
    }

    /// The page's own blocks (one a line) that hold `spans`, from the line of the first to the line of the last: the
    /// block a plan reads around the words. A located passage may be a whole opinion, where the words stand more than once.
    pub fn lines_around(&self, spans: &[(usize, usize)]) -> (usize, usize) {
        let text = self.text();
        let (first, last) = (spans.iter().map(|span| span.0).min().unwrap_or(0), spans.iter().map(|span| span.1).max().unwrap_or(0));
        (text[..first].rfind('\n').map_or(0, |at| at + 1), text[last..].find('\n').map_or(text.len(), |at| last + at))
    }
}

/// Which of a case's opinions a quotation is linked from, of the locator's findings in each (`order` the opinion's
/// place on the page): a finding first, then an exact one (score 0.98 or more), then where the judge's pinpoint sends a
/// reader (cited), the passage above it, anywhere in a passage, the document; then the higher score, then the earlier
/// opinion. The product (engine quote_locate_document) and the dev check (courtlistener-fragments) choose by it.
#[cfg(feature = "courtlistener")]
pub fn location_order(left: (usize, &QuoteLocation), right: (usize, &QuoteLocation)) -> std::cmp::Ordering {
    let tier = |location: &str| match location {
        "cited" => 0, "cited_parent" => 1, "uncited" => 2, "alternate" => 3, "uncited_document" => 4, "alternate_document" => 5, _ => 6,
    };
    (left.1.location == "unmatched").cmp(&(right.1.location == "unmatched"))
        .then((right.1.score >= 0.98).cmp(&(left.1.score >= 0.98)))
        .then(tier(&left.1.location).cmp(&tier(&right.1.location)))
        .then(right.1.score.total_cmp(&left.1.score))
        .then(left.0.cmp(&right.0))
}

/// The link opening a CourtListener case's page at a quotation of it: what `quote_link` gives a CourtListener source,
/// and what the dev check measures. As Law Web's (`law_web_link`): the case's words the locator matched the quotation
/// to, where the page prints them (`CourtListenerPage::quoted_words`, its star pages and note calls among them),
/// planned over the page's lines that hold them (where the page model finds none, the locator's passage and words, as
/// the planner aligns them itself); the page's anchor for the page the locator found them on, where the page prints it
/// once, beside the fragment. A quotation the case does not hold gets no link; one the plan does not complete for, the
/// page at its anchor.
#[cfg(feature = "courtlistener")]
pub fn courtlistener_quote_link(page: &CourtListenerPage, url: &str, found: &QuoteLocation, quote: &str) -> Option<PassageLink> {
    if found.location == "unmatched" || found.text.is_empty() {
        return None;
    }
    let anchor = found.labels.iter().filter(|label| label.kind == QuoteBlockKind::Page)
        .find_map(|label| page.anchors.iter().find(|anchor| anchor.kind == "page" && anchor.unique && anchor.id == label.label));
    let base = source_url(url, anchor.map(|anchor| anchor.id.as_str()))?;
    // The case's words for a quotation of three words or more are three or more ("follows from Chevron itself", the
    // case's "from"): fewer stand anywhere, and paint no passage.
    let words = |value: &str| value.split(|character: char| !character.is_alphanumeric()).filter(|word| !word.is_empty()).count();
    if !found.correction.fragment.is_empty() && words(&found.correction.fragment) < 3 && words(quote) >= 3 {
        return Some(PassageLink { target: base, plan: None });
    }
    let text = page.text();
    let spans = page.quoted_words(found, quote);
    let (block, quotes) = if spans.is_empty() {
        (found.text.clone(), vec![if found.correction.fragment.is_empty() { quote } else { found.correction.fragment.as_str() }.to_owned()])
    } else {
        let (start, end) = page.lines_around(&spans);
        (text[start..end].to_owned(), spans.iter().map(|span| text[span.0..span.1].to_owned()).collect())
    };
    let plan = source_text_fragment_plan(&block, &page.page, &quotes);
    let directives = if plan.source_safe_complete { plan.directives.clone() } else { Vec::new() };
    Some(PassageLink { target: append_directives(&base, &directives), plan: Some(plan) })
}

/// The characters Law Web's reader asks /fetch for first (document.js: `end_char: offset + CHUNK + 1`, CHUNK
/// 200,000); it shows no more until "load more" is pressed.
const LAW_WEB_FIRST_FETCH: usize = 200_001;

/// The text Law Web's reader shows for `text` (github.com/a2aj-ca/a2aj-law-web, document.js): a case's text as it
/// is; a law's lines drawn by renderLawText, each a block of its own, blank lines dropped, a heading's `#` marks
/// dropped and `*emphasis*` shown without its stars. Only the first `limit` characters where given.
pub fn law_web_page_text(text: &str, laws: bool, limit: Option<usize>) -> String {
    static HEADING: OnceLock<Regex> = OnceLock::new();
    static EMPHASIS: OnceLock<Regex> = OnceLock::new();
    let fetched = match limit {
        Some(limit) => text.char_indices().nth(limit).map_or(text, |(at, _)| &text[..at]),
        None => text,
    };
    if !laws {
        return fetched.to_owned();
    }
    let heading = HEADING.get_or_init(|| Regex::new(r"^#{1,5}\s+(.*)").unwrap());
    let emphasis = EMPHASIS.get_or_init(|| Regex::new(r"\*([^*\n]+)\*").unwrap());
    fetched.split('\n').filter(|line| !line.trim().is_empty()).map(|line| match heading.captures(line) {
        Some(found) => found[1].to_owned(),
        None => emphasis.replace_all(line, "$1").into_owned(),
    }).collect::<Vec<_>>().join("\n")
}
