//! What the products build on the structure engine, apart from it (the local stores are legal-structure-stores'):
//! quote location and verification, passage links, journal-title search, a printed statute's currency, document outlines and
//! reading order. The engine's document readers (`legal-structure`) read none of this, so an edit
//! here leaves them, and every cache keyed on them, untouched.

// The citation engine's data (legal-citations-data): its tests run the engine.
#[cfg(test)]
use legal_citations_data as _;
#[cfg(test)]
use legal_citations as _;
pub mod http;
#[cfg(feature = "foreign-case")]
pub mod foreign_case;
#[cfg(all(feature = "courtlistener", feature = "document-query", feature = "canada"))]
mod courtlistener_page;
#[cfg(feature = "journals")]
mod journal_titles;
#[cfg(all(feature = "structure-inference", feature = "document-query"))]
mod outline;
#[cfg(all(feature = "citator", feature = "document-query", feature = "canada"))]
mod passage_links;
#[cfg(all(feature = "structure-inference", feature = "document-query"))]
mod printed_statute;
#[cfg(feature = "document-query")]
mod quote_location;
#[cfg(feature = "document-query")]
mod quote_verification;

#[cfg(feature = "journals")]
pub use journal_titles::{
    journal_title_choice, journal_title_searches, JournalTitleHit, JournalTitleSearch,
};
#[cfg(all(feature = "structure-inference", feature = "document-query"))]
pub use outline::{document_outline, text_outline, OutlineEntry, OutlineKind};
#[cfg(all(feature = "citator", feature = "document-query", feature = "canada"))]
pub use passage_links::{
    cited_passage_link, decisia_index, decisia_markup_pdf, decisia_pdf, host_passage_link, host_source_url, law_web_link, on_host, passage_link,
    quote_link, source_link, LinkedSource, PassageLink, PassageLinkRequest, SourceLinkRequest, SourceLocator, VerifiedPdf,
};
#[cfg(all(feature = "courtlistener", feature = "document-query", feature = "canada"))]
pub use passage_links::{
    courtlistener_page_document, courtlistener_printed_renditions, courtlistener_quote_link, location_order,
    CourtListenerAnchor, CourtListenerCluster, CourtListenerOpinion, CourtListenerPage,
};
#[cfg(all(feature = "structure-inference", feature = "document-query"))]
pub use printed_statute::statute_currency;
#[cfg(feature = "document-query")]
pub use quote_location::{
    character_plan, corrected_quote, editorial_quote, highlight_runs, locate_document_quotes, quotation_diff, quote_occurrences,
    quote_text_comparison, sequence_opcodes, QuotationDiff,
    verbatim_repair, CitedPinpoint, LocatedQuote, QuoteBlockKind, QuoteBlockLabel, QuoteComparison,
    QuoteLocation, QuoteLocator, QuoteSource, QuoteToLocate,
};
#[cfg(feature = "quote-verification")]
pub use quote_verification::*;
#[cfg(feature = "citator")]
mod brief;
#[cfg(feature = "citator")]
pub use brief::{brief_reading, brief_review, brief_text, AttachedSource, BriefAuthority, BriefOccurrence, BriefReading,
    BriefReview, BriefText, BriefUnit, CitedCase, Locator, OccurrencePinpoint, OccurrenceReference, SourceDecision,
    SourceIdentity, StatuteCandidate, StatuteHit};
#[cfg(all(feature = "citator", feature = "canada", feature = "canlii"))]
pub use brief::{statute_name_key, statute_urls};
mod propositions;
pub use propositions::{footnote_propositions, FootnotePropositions, QuoteContext};
#[cfg(all(feature = "citator", feature = "quote-verification"))]
mod discrepancies;
#[cfg(all(feature = "citator", feature = "quote-verification"))]
pub use discrepancies::{correction_words, discrepancies, discrepancy_correction, discrepancy_occurrences, pinpoint_correction,
    CitedSource as DiscrepancySource, Correction as BriefCorrection, Finding as DiscrepancyFinding};
#[cfg(feature = "quote-verification")]
pub use propositions::{proposition_quotations, PropositionQuotation, QuotationCandidate, UnitCitation, UnitCitations};

#[cfg(feature = "citator")]
mod citator;
#[cfg(feature = "citator")]
pub use citator::*;
mod source_identity;
#[cfg(feature = "citator")]
pub use source_identity::citation_key_version;
pub use source_identity::AliasGroup;
mod cited_answer;
pub mod search_query;
pub use cited_answer::*;
