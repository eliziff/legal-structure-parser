
// The citation engine's data (legal-citations-data): its tests run the engine.
#[cfg(test)]
use legal_citations_data as _;
#[cfg(test)]
use legal_citations as _;
pub use legal_structure_lines::{analysis, judgment, numbered_paragraphs, statute, transcript};
#[cfg(feature = "structure-inference")]
pub mod hierarchy;
#[cfg(feature = "structure-inference")]
pub mod numbering_repair;
#[cfg(feature = "structure-inference")]
pub mod note_pairing;
#[cfg(feature = "structure-inference")]
mod text_notes;
#[cfg(feature = "citator")]
mod citator;
#[cfg(all(feature = "citator", feature = "document-query"))]
mod text_units;
mod filing;
pub use filing::{filing_cover, FiledBy, FilingCover, PartyGroup};
use legal_structure_model::document;
mod instrument;
#[cfg(feature = "structure-inference")]
mod instrument_contents;
#[cfg(feature = "structure-inference")]
mod instrument_references;
#[cfg(feature = "journal")]
mod journal;
use legal_locator as locator;
#[cfg(feature = "structure-inference")]
mod provider_text;
pub mod tables;
#[cfg(feature = "citator")]
pub use citator::*;
#[cfg(all(feature = "citator", feature = "document-query"))]
pub use text_units::text_units;
pub use document::{
    provision_mark, CitedAuthority, ContinuationKind, Derivation, DocumentStructure, ManuscriptEdits, MarkupAncestor,
    MarkupElement, NodeKind, NodeReading, PrimaryRole, SourceContinuation, SourceFragment, SourceJoin, StructureNode,
};
#[cfg(feature = "structure-inference")]
pub use text_notes::{pair_numbered_footnotes, NumberedFootnotes};
pub use instrument::*;
#[cfg(feature = "journal")]
pub use journal::{journal_document_structure, journal_text_document_structure, JournalPageLabel};
#[cfg(feature = "document-query")]
pub use legal_document_query::*;
use legal_structure_model::text;
pub use legal_structure_model::AuthoritativeTableCell;
/// The laid-out pages and lines note pairing reads, for programs that hand it lines of their own.
pub use legal_structure_model::layout;
pub use locator::{bare_label, collapse_labels, expand_labels, normalize_compact_numbered_section_locator, normalize_section_locator, parse_ordinal};
#[cfg(feature = "structure-inference")]
pub use provider_text::{
    provider_text_document_structure, provider_text_outline_reading, windows_1252_punctuation, ProviderPage, ProviderSectionMap, ProviderTextInput,
    ProviderTextSourceKind,
};
#[cfg(feature = "structure-inference")]
pub(crate) use tables::AuthoritativeTables;
pub use text::javascript_whitespace;
pub use text::{
    equal_fold, last_scalars, normalize_decimal_digit, normalize_javascript_whitespace, normalize_note_symbol,
    trim_javascript_whitespace, utf16_len, utf16_prefix_ceil, ScalarText, JS_WHITESPACE_CLASS,
};

pub use legal_structure_model::{
    CandidateEvidenceV2, CandidateGrammar, CandidateObservationV2, CandidateRoleV2, DetectionProfile, EngineError,
    Origin, ResolutionRuleV2, ScalarRange, Scope, ScopeKind, StructureCandidateRun,
    StructureMarkerCandidate, UnitRole, DOCUMENT_STRUCTURE_SCHEMA,
};
/// What the structure engine reads, as the caches of its readings are keyed: raised when an edit changes a reading.
pub const ENGINE_VERSION: &str = "1";
pub const ENGINE_ORIGIN: &str = "legalpdf.structure-engine";

#[cfg(feature = "structure-inference")]
use legal_citations_model::engine::cues::canadian_report_start;

/// A range of a reader's text inference reads no node of the kinds named in.
pub struct Exclusion {
    pub range: ScalarRange,
    pub applies_to: Vec<NodeKind>,
}

/// The structure a reader outside the engine (legal-structure-markup's) read, derived as the engine's own readers'
/// is (`derive`): its exclusions kept from inference, a report's first page where its citation gives one.
pub fn derive_reading(structure: DocumentStructure, profile: DetectionProfile, report_start_page: Option<u32>,
    exclusions: Vec<Exclusion>) -> DocumentStructure {
    derive::derive(Evidence { report_start_page, exclusions, ..Evidence::new(structure, profile) }, None)
}

/// What a reader hands `derive`: the structure it read, its own nodes, each naming its parent (`parent_id`)
/// by its id or label until `derive` resolves it; the profile inference reads it by; and what it tells inference.
pub(crate) struct Evidence {
    structure: DocumentStructure,
    profile: DetectionProfile,
    #[cfg_attr(not(feature = "structure-inference"), allow(dead_code))]
    report_start_page: Option<u32>,
    #[cfg_attr(not(feature = "structure-inference"), allow(dead_code))]
    require_report_start: bool,
    #[cfg_attr(not(feature = "structure-inference"), allow(dead_code))]
    allow_hyphenated_sections: bool,
    exclusions: Vec<Exclusion>,
}

impl Evidence {
    fn new(structure: DocumentStructure, profile: DetectionProfile) -> Self {
        Self {
            structure,
            profile,
            report_start_page: None,
            require_report_start: false,
            allow_hyphenated_sections: false,
            exclusions: Vec::new(),
        }
    }

    fn clip_inference(&self, kind: NodeKind, range: ScalarRange) -> Option<ScalarRange> {
        let mut end = range.end;
        for value in self
            .exclusions
            .iter()
            .filter(|value| value.applies_to.contains(&kind))
        {
            if value.range.start <= range.start && range.start < value.range.end {
                return None;
            }
            if value.range.start > range.start {
                end = end.min(value.range.start);
            }
        }
        (end > range.start).then_some(ScalarRange {
            start: range.start,
            end,
        })
    }

}

/// A node inference reads, by its kind, label and span; `derive` numbers it.
#[cfg(feature = "structure-inference")]
fn labelled_node(kind: NodeKind, label: String, start: usize, end: usize) -> StructureNode {
    let mut node = StructureNode::new(
        String::new(),
        kind,
        ScalarRange { start, end },
        ENGINE_ORIGIN,
        Derivation::Heuristic,
        None,
    );
    node.label = Some(label);
    node
}

#[cfg(feature = "structure-inference")]
pub mod inference;

#[cfg(feature = "structure-inference")]
pub mod candidates;
mod derive;
#[cfg(feature = "structure-inference")]
mod statute_outline;
#[cfg(feature = "structure-inference")]
pub use statute_outline::statute_provision_spans;
#[cfg(feature = "structure-inference")]
pub mod case_outline;
#[cfg(feature = "structure-inference")]
pub use case_outline::{judgment_division, judgment_end, reasons_go_on, LIST_NUMBERS};
pub use judgment::{date_line, figure_caption};

#[cfg(feature = "structure-inference")]
pub use candidates::detect_structure_candidate_runs;
