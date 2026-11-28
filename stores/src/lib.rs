//! The local stores and the providers they mirror: Beaver's A2AJ store (a2aj.sqlite) and the documents of A2AJ it
//! holds, the citator graph built from it, the journals database and its search index, and CourtListener's US
//! decisions (its bulk store, else its API). Each reads its SQLite files read-only (src/sqlite.rs). An engine that reads
//! no local store links none of this, nor SQLite.

// The citation engine's data (legal-citations-data): its tests read the grammar.
#[cfg(test)]
use legal_citations_data as _;

pub mod a2aj;
pub mod a2aj_store;
#[cfg(feature = "citator-graph")]
pub mod citator_graph;
#[cfg(feature = "gold-store")]
pub mod gold_store;
#[cfg(feature = "courtlistener")]
pub mod courtlistener;
#[cfg(feature = "journals")]
pub mod journal_store;
pub mod sqlite;
