//! The structure engine's readers of markup: a decision's HTML or XML as its publisher renders it (the National
//! Archives, GOV.UK, Hansard, GovInfo, CourtListener's renditions) and CourtListener's opinions read whole. They read
//! through the engine (legal-structure), which reads none of this: an edit here recompiles nothing the engine's other
//! readers feed.

// The citation engine's data (legal-citations-data): its tests read the grammar.
#[cfg(test)]
use legal_citations_data as _;

mod native_markup;
#[cfg(feature = "opinion")]
pub mod opinion;

pub use native_markup::{analyze_native_markup, decode_entities, NativeMarkupInput};
