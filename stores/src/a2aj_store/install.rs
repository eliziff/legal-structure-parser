//! Installs and removes A2AJ courts/jurisdictions in a local `a2aj.sqlite` store: schema v3 creation,
//! full-text search indexes (`document_search`, `name_search`), citation/name lookup key generation,
//! identity-preserving document updates, and metadata updates.

use super::name_key;
use crate::a2aj::doc_type as normalize_doc_type;
use crate::sqlite::{self, sql};
use legal_structure_features::{citation_key_version, citation_lookup_key};
use rusqlite::{params, types::ValueRef, Connection, OpenFlags, OptionalExtension};
use serde::Deserialize;
use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS document (
  id INTEGER PRIMARY KEY, doc_type TEXT NOT NULL, dataset TEXT NOT NULL,
  citation_en TEXT, citation_fr TEXT, citation2_en TEXT, citation2_fr TEXT, name_en TEXT, name_fr TEXT,
  document_date_en TEXT, document_date_fr TEXT, url_en TEXT, url_fr TEXT,
  unofficial_text_en TEXT, unofficial_text_fr TEXT, unofficial_sections_en TEXT, unofficial_sections_fr TEXT,
  cases_cited_en TEXT, cases_cited_fr TEXT, cases_citing_en TEXT, cases_citing_fr TEXT,
  citing_cases_count INTEGER, upstream_license TEXT);
CREATE TABLE IF NOT EXISTS citation_lookup (citation_key TEXT NOT NULL, document_id INTEGER NOT NULL,
  PRIMARY KEY (citation_key, document_id)) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS name_lookup (name_key TEXT NOT NULL, document_id INTEGER NOT NULL,
  PRIMARY KEY (name_key, document_id)) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS source_file (doc_type TEXT NOT NULL, dataset TEXT NOT NULL, path TEXT NOT NULL,
  sha256 TEXT NOT NULL, size INTEGER NOT NULL, revision TEXT NOT NULL, installed_at TEXT NOT NULL,
  PRIMARY KEY (doc_type, dataset));
CREATE INDEX IF NOT EXISTS document_dataset_idx ON document(doc_type, dataset);
CREATE INDEX IF NOT EXISTS document_date_en_idx ON document(document_date_en);
CREATE INDEX IF NOT EXISTS document_date_fr_idx ON document(document_date_fr);
CREATE INDEX IF NOT EXISTS citation_lookup_document_idx ON citation_lookup(document_id);
CREATE INDEX IF NOT EXISTS name_lookup_document_idx ON name_lookup(document_id);
CREATE VIRTUAL TABLE IF NOT EXISTS document_search USING fts5(citation_en, citation_fr, citation2_en, citation2_fr,
  name_en, name_fr, unofficial_text_en, unofficial_text_fr, content='document', content_rowid='id');
CREATE VIRTUAL TABLE IF NOT EXISTS name_search USING fts5(citation_en, citation_fr, citation2_en, citation2_fr,
  name_en, name_fr, content='document', content_rowid='id');";

const DOC_COLS: &str = "doc_type, dataset, citation_en, citation_fr, citation2_en, citation2_fr, name_en, name_fr,
  document_date_en, document_date_fr, url_en, url_fr, unofficial_text_en, unofficial_text_fr,
  unofficial_sections_en, unofficial_sections_fr, cases_cited_en, cases_cited_fr, cases_citing_en,
  cases_citing_fr, citing_cases_count, upstream_license";

const DOC_ROW_COLS: &str = "citation_en, citation_fr, citation2_en, citation2_fr, name_en, name_fr,
  document_date_en, document_date_fr, url_en, url_fr, unofficial_text_en, unofficial_text_fr,
  unofficial_sections_en, unofficial_sections_fr, cases_cited_en, cases_cited_fr, cases_citing_en,
  cases_citing_fr, citing_cases_count, upstream_license";

const SEARCH_DOC_COLS: &str = "citation_en, citation_fr, citation2_en, citation2_fr, name_en, name_fr, unofficial_text_en, unofficial_text_fr";
const SEARCH_NAME_COLS: &str = "citation_en, citation_fr, citation2_en, citation2_fr, name_en, name_fr";

#[derive(Clone, PartialEq, Eq, Deserialize)]
#[cfg_attr(feature = "binding-types", derive(ts_rs::TS), ts(optional_fields = nullable))]
pub struct ImportRow {
    pub citation_en: Option<String>,
    pub citation_fr: Option<String>,
    pub citation2_en: Option<String>,
    pub citation2_fr: Option<String>,
    pub name_en: Option<String>,
    pub name_fr: Option<String>,
    pub document_date_en: Option<String>,
    pub document_date_fr: Option<String>,
    pub url_en: Option<String>,
    pub url_fr: Option<String>,
    pub unofficial_text_en: Option<String>,
    pub unofficial_text_fr: Option<String>,
    pub unofficial_sections_en: Option<String>,
    pub unofficial_sections_fr: Option<String>,
    pub cases_cited_en: Option<String>,
    pub cases_cited_fr: Option<String>,
    pub cases_citing_en: Option<String>,
    pub cases_citing_fr: Option<String>,
    pub citing_cases_count: Option<i64>,
    pub upstream_license: Option<String>,
}

type Identity = [Option<String>; 4];

impl ImportRow {
    fn identity(&self) -> Identity {
        [
            self.citation_en.clone(),
            self.citation_fr.clone(),
            self.citation2_en.clone(),
            self.citation2_fr.clone(),
        ]
    }

    fn from_row(row: &rusqlite::Row) -> rusqlite::Result<Self> {
        let text = |index: usize| -> rusqlite::Result<Option<String>> {
            Ok(match row.get_ref(index)? {
                ValueRef::Null => None,
                ValueRef::Text(bytes) => Some(String::from_utf8_lossy(bytes).into_owned()),
                ValueRef::Integer(value) => Some(value.to_string()),
                ValueRef::Real(value) => Some(value.to_string()),
                ValueRef::Blob(_) => None,
            })
        };
        let citing_cases_count = match row.get_ref(18)? {
            ValueRef::Integer(value) => Some(value),
            ValueRef::Real(value) => Some(value as i64),
            _ => None,
        };
        Ok(Self {
            citation_en: text(0)?,
            citation_fr: text(1)?,
            citation2_en: text(2)?,
            citation2_fr: text(3)?,
            name_en: text(4)?,
            name_fr: text(5)?,
            document_date_en: text(6)?,
            document_date_fr: text(7)?,
            url_en: text(8)?,
            url_fr: text(9)?,
            unofficial_text_en: text(10)?,
            unofficial_text_fr: text(11)?,
            unofficial_sections_en: text(12)?,
            unofficial_sections_fr: text(13)?,
            cases_cited_en: text(14)?,
            cases_cited_fr: text(15)?,
            cases_citing_en: text(16)?,
            cases_citing_fr: text(17)?,
            citing_cases_count,
            upstream_license: text(19)?,
        })
    }
}

struct CourtImport {
    doc_type: String,
    dataset: String,
    existing: HashMap<Identity, VecDeque<i64>>,
    kept: HashSet<i64>,
    documents: i64,
}

struct InstallSession {
    path: PathBuf,
    connection: Connection,
    court: Option<CourtImport>,
}

static WRITER: Mutex<Option<InstallSession>> = Mutex::new(None);

fn session_error() -> String {
    "A2AJ install session is not open".to_owned()
}

fn with_session<T>(path: &Path, work: impl FnOnce(&mut InstallSession) -> Result<T, String>) -> Result<T, String> {
    let mut guard = WRITER.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let session = guard.as_mut().filter(|session| session.path == path).ok_or_else(session_error)?;
    work(session)
}

fn cell_opt(value: ValueRef<'_>) -> Option<String> {
    match value {
        ValueRef::Text(bytes) => Some(String::from_utf8_lossy(bytes).into_owned()),
        _ => None,
    }
}

fn table_has_rows(connection: &Connection, table: &str) -> Result<bool, String> {
    connection
        .query_row(&format!("SELECT 1 FROM {table} LIMIT 1"), [], |_| Ok(()))
        .optional()
        .map(|found| found.is_some())
        .map_err(sql)
}

fn rekey(connection: &Connection) -> Result<(), String> {
    let version = citation_key_version();
    let stored: Option<String> = connection
        .query_row("SELECT value FROM meta WHERE key = 'citation_key_version'", [], |row| row.get(0))
        .optional()
        .map_err(sql)?;
    if stored.as_deref() == Some(version.as_str()) {
        return Ok(());
    }
    connection.execute_batch("BEGIN IMMEDIATE").map_err(sql)?;
    let work = (|| -> Result<(), String> {
        connection.execute_batch("DELETE FROM citation_lookup").map_err(sql)?;
        let mut page = connection
            .prepare_cached(
                "SELECT id, citation_en, citation_fr, citation2_en, citation2_fr FROM document WHERE id > ? ORDER BY id LIMIT 5000",
            )
            .map_err(sql)?;
        let mut add = connection
            .prepare_cached("INSERT OR IGNORE INTO citation_lookup VALUES (?, ?)")
            .map_err(sql)?;
        let mut last = 0i64;
        loop {
            let batch = page
                .query_map([last], |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        [
                            cell_opt(row.get_ref(1)?),
                            cell_opt(row.get_ref(2)?),
                            cell_opt(row.get_ref(3)?),
                            cell_opt(row.get_ref(4)?),
                        ],
                    ))
                })
                .and_then(|rows| rows.collect::<Result<Vec<_>, _>>())
                .map_err(sql)?;
            if batch.is_empty() {
                break;
            }
            for (id, citations) in &batch {
                let keys: BTreeSet<String> = citations
                    .iter()
                    .flatten()
                    .map(|value| citation_lookup_key(value))
                    .filter(|key| !key.is_empty())
                    .collect();
                for key in keys {
                    add.execute(params![key, id]).map_err(sql)?;
                }
                last = *id;
            }
        }
        connection
            .execute("INSERT OR REPLACE INTO meta VALUES ('citation_key_version', ?)", [&version])
            .map_err(sql)?;
        Ok(())
    })();
    match work {
        Ok(()) => connection.execute_batch("COMMIT").map_err(sql),
        Err(error) => {
            let _ = connection.execute_batch("ROLLBACK");
            Err(error)
        }
    }
}

/// Opens `path` for installing or removing courts/jurisdictions, initializing schema v3 and rekeying when needed.
pub fn install_open(path: &Path, wal: bool) -> Result<(), String> {
    sqlite::forget();
    {
        let mut guard = WRITER.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(mut previous) = guard.take() {
            if previous.court.take().is_some() {
                let _ = previous.connection.execute_batch("ROLLBACK");
            }
        }
    }
    if let Some(parent) = path.parent().filter(|parent| !parent.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent).map_err(|error| error.to_string())?;
    }
    let connection = Connection::open_with_flags(
        path,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )
    .map_err(sql)?;
    let pragmas = if wal {
        "PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA temp_store=MEMORY; PRAGMA cache_size=-262144;"
    } else {
        "PRAGMA journal_mode=MEMORY; PRAGMA synchronous=OFF; PRAGMA temp_store=MEMORY; PRAGMA cache_size=-65536;"
    };
    connection.execute_batch(&format!("{pragmas}\n{SCHEMA}")).map_err(sql)?;
    connection
        .execute("INSERT OR IGNORE INTO meta VALUES ('schema_version', '3')", [])
        .map_err(sql)?;
    if !table_has_rows(&connection, "name_search_docsize")? && table_has_rows(&connection, "document")? {
        connection
            .execute_batch("INSERT INTO name_search(name_search) VALUES ('rebuild')")
            .map_err(sql)?;
    }
    rekey(&connection)?;
    let mut guard = WRITER.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    *guard = Some(InstallSession { path: path.to_path_buf(), connection, court: None });
    Ok(())
}

/// Closes any open install session for `path`, optionally writing final `meta` counts and checkpointing WAL.
pub fn install_close(path: &Path, imported_at: Option<&str>, wal_checkpoint: bool) -> Result<(), String> {
    let session = {
        let mut guard = WRITER.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        match guard.take() {
            Some(session) if session.path == path => Some(session),
            other => {
                *guard = other;
                None
            }
        }
    };
    let Some(mut session) = session else {
        sqlite::forget();
        return Ok(());
    };
    if session.court.take().is_some() {
        let _ = session.connection.execute_batch("ROLLBACK");
    }
    if let Some(imported_at) = imported_at {
        let count = |table: &str| -> Result<String, String> {
            session
                .connection
                .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| row.get::<_, i64>(0))
                .map(|count| count.to_string())
                .map_err(sql)
        };
        let doc_count = count("document")?;
        let cite_count = count("citation_lookup")?;
        let name_count = count("name_lookup")?;
        let mut meta = session
            .connection
            .prepare_cached("INSERT OR REPLACE INTO meta VALUES (?, ?)")
            .map_err(sql)?;
        meta.execute(["fts", "true"]).map_err(sql)?;
        meta.execute(["document_count", &doc_count]).map_err(sql)?;
        meta.execute(["citation_count", &cite_count]).map_err(sql)?;
        meta.execute(["name_count", &name_count]).map_err(sql)?;
        meta.execute(["imported_at", imported_at]).map_err(sql)?;
        session
            .connection
            .execute_batch(
                "DELETE FROM meta WHERE key IN ('source_revisions', 'consolidated_snapshots', 'file_count', 'skipped_count')",
            )
            .map_err(sql)?;
    }
    if wal_checkpoint {
        let _ = session.connection.execute_batch("PRAGMA wal_checkpoint(TRUNCATE)");
    }
    drop(session);
    sqlite::forget();
    Ok(())
}

/// Removes one court/jurisdiction from the open store session in a single transaction.
pub fn remove_court(path: &Path, doc_type: &str, dataset: &str) -> Result<(), String> {
    let kind = normalize_doc_type(doc_type);
    with_session(path, |session| {
        if session.court.take().is_some() {
            let _ = session.connection.execute_batch("ROLLBACK");
        }
        let conn = &session.connection;
        conn.execute_batch("BEGIN IMMEDIATE").map_err(sql)?;
        let work = (|| -> Result<(), String> {
            for (table, cols) in [("document_search", SEARCH_DOC_COLS), ("name_search", SEARCH_NAME_COLS)] {
                conn.prepare_cached(&format!(
                    "INSERT INTO {table}({table}, rowid, {cols}) SELECT 'delete', id, {cols} FROM document WHERE doc_type = ? AND dataset = ?"
                ))
                .map_err(sql)?
                .execute([kind, dataset])
                .map_err(sql)?;
            }
            for table in ["citation_lookup", "name_lookup"] {
                conn.prepare_cached(&format!(
                    "DELETE FROM {table} WHERE document_id IN (SELECT id FROM document WHERE doc_type = ? AND dataset = ?)"
                ))
                .map_err(sql)?
                .execute([kind, dataset])
                .map_err(sql)?;
            }
            conn.prepare_cached("DELETE FROM document WHERE doc_type = ? AND dataset = ?")
                .map_err(sql)?
                .execute([kind, dataset])
                .map_err(sql)?;
            conn.prepare_cached("DELETE FROM source_file WHERE doc_type = ? AND dataset = ?")
                .map_err(sql)?
                .execute([kind, dataset])
                .map_err(sql)?;
            Ok(())
        })();
        match work {
            Ok(()) => conn.execute_batch("COMMIT").map_err(sql),
            Err(error) => {
                let _ = conn.execute_batch("ROLLBACK");
                Err(error)
            }
        }
    })
}

/// Begins replacing one court/jurisdiction inside the open store transaction.
pub fn import_court_begin(path: &Path, doc_type: &str, dataset: &str) -> Result<(), String> {
    let kind = normalize_doc_type(doc_type).to_owned();
    with_session(path, |session| {
        if session.court.take().is_some() {
            let _ = session.connection.execute_batch("ROLLBACK");
        }
        let conn = &session.connection;
        let mut existing: HashMap<Identity, VecDeque<i64>> = HashMap::new();
        {
            let mut stmt = conn
                .prepare_cached(
                    "SELECT id, citation_en, citation_fr, citation2_en, citation2_fr FROM document WHERE doc_type = ? AND dataset = ? ORDER BY id",
                )
                .map_err(sql)?;
            let rows = stmt
                .query_map([kind.as_str(), dataset], |row| {
                    Ok((
                        row.get::<_, i64>(0)?,
                        [
                            cell_opt(row.get_ref(1)?),
                            cell_opt(row.get_ref(2)?),
                            cell_opt(row.get_ref(3)?),
                            cell_opt(row.get_ref(4)?),
                        ],
                    ))
                })
                .and_then(|rows| rows.collect::<Result<Vec<_>, _>>())
                .map_err(sql)?;
            for (id, identity) in rows {
                existing.entry(identity).or_default().push_back(id);
            }
        }
        conn.execute_batch("BEGIN IMMEDIATE").map_err(sql)?;
        let clear = (|| -> Result<(), String> {
            conn.prepare_cached("DELETE FROM citation_lookup WHERE document_id IN (SELECT id FROM document WHERE doc_type = ? AND dataset = ?)")
                .map_err(sql)?
                .execute([kind.as_str(), dataset])
                .map_err(sql)?;
            conn.prepare_cached("DELETE FROM name_lookup WHERE document_id IN (SELECT id FROM document WHERE doc_type = ? AND dataset = ?)")
                .map_err(sql)?
                .execute([kind.as_str(), dataset])
                .map_err(sql)?;
            Ok(())
        })();
        if let Err(error) = clear {
            let _ = conn.execute_batch("ROLLBACK");
            return Err(error);
        }
        session.court = Some(CourtImport {
            doc_type: kind,
            dataset: dataset.to_owned(),
            existing,
            kept: HashSet::new(),
            documents: 0,
        });
        Ok(())
    })
}

fn add_search(conn: &Connection, id: i64, row: &ImportRow) -> Result<(), String> {
    conn.prepare_cached(&format!(
        "INSERT INTO document_search(rowid, {SEARCH_DOC_COLS}) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)"
    ))
    .map_err(sql)?
    .execute(params![
        id,
        &row.citation_en,
        &row.citation_fr,
        &row.citation2_en,
        &row.citation2_fr,
        &row.name_en,
        &row.name_fr,
        &row.unofficial_text_en,
        &row.unofficial_text_fr
    ])
    .map_err(sql)?;
    conn.prepare_cached(&format!(
        "INSERT INTO name_search(rowid, {SEARCH_NAME_COLS}) VALUES (?, ?, ?, ?, ?, ?, ?)"
    ))
    .map_err(sql)?
    .execute(params![
        id,
        &row.citation_en,
        &row.citation_fr,
        &row.citation2_en,
        &row.citation2_fr,
        &row.name_en,
        &row.name_fr
    ])
    .map_err(sql)?;
    Ok(())
}

fn drop_search(conn: &Connection, id: i64) -> Result<(), String> {
    for (table, cols) in [("document_search", SEARCH_DOC_COLS), ("name_search", SEARCH_NAME_COLS)] {
        conn.prepare_cached(&format!(
            "INSERT INTO {table}({table}, rowid, {cols}) SELECT 'delete', id, {cols} FROM document WHERE id = ?"
        ))
        .map_err(sql)?
        .execute([id])
        .map_err(sql)?;
    }
    Ok(())
}

/// Imports one Parquet window of documents for the court opened by `import_court_begin`.
pub fn import_court_batch(path: &Path, rows: &[ImportRow]) -> Result<i64, String> {
    with_session(path, |session| {
        let court = session.court.as_mut().ok_or_else(|| "A2AJ court transaction is not active".to_owned())?;
        let conn = &session.connection;
        let work = (|| -> Result<i64, String> {
            let mut select = conn
                .prepare_cached(&format!("SELECT {DOC_ROW_COLS} FROM document WHERE id = ?"))
                .map_err(sql)?;
            let mut insert = conn
                .prepare_cached(&format!(
                    "INSERT INTO document ({DOC_COLS}) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)"
                ))
                .map_err(sql)?;
            let mut update = conn
                .prepare_cached(
                    "UPDATE document SET doc_type = ?, dataset = ?, citation_en = ?, citation_fr = ?, citation2_en = ?, citation2_fr = ?,
                     name_en = ?, name_fr = ?, document_date_en = ?, document_date_fr = ?, url_en = ?, url_fr = ?,
                     unofficial_text_en = ?, unofficial_text_fr = ?, unofficial_sections_en = ?, unofficial_sections_fr = ?,
                     cases_cited_en = ?, cases_cited_fr = ?, cases_citing_en = ?, cases_citing_fr = ?,
                     citing_cases_count = ?, upstream_license = ? WHERE id = ?",
                )
                .map_err(sql)?;
            let mut cite_row = conn
                .prepare_cached("INSERT OR IGNORE INTO citation_lookup VALUES (?, ?)")
                .map_err(sql)?;
            let mut name_row = conn
                .prepare_cached("INSERT OR IGNORE INTO name_lookup VALUES (?, ?)")
                .map_err(sql)?;

            for row in rows {
                let citations: BTreeSet<String> = [&row.citation_en, &row.citation_fr, &row.citation2_en, &row.citation2_fr]
                    .into_iter()
                    .flatten()
                    .map(|value| citation_lookup_key(value))
                    .filter(|key| !key.is_empty())
                    .collect();
                if citations.is_empty() {
                    continue;
                }
                let names: BTreeSet<String> = [&row.name_en, &row.name_fr]
                    .into_iter()
                    .flatten()
                    .map(|value| name_key(value))
                    .filter(|key| !key.is_empty())
                    .collect();
                let claimed = court.existing.get_mut(&row.identity()).and_then(VecDeque::pop_front);
                let id = match claimed {
                    None => {
                        insert
                            .execute(params![
                                &court.doc_type,
                                &court.dataset,
                                &row.citation_en,
                                &row.citation_fr,
                                &row.citation2_en,
                                &row.citation2_fr,
                                &row.name_en,
                                &row.name_fr,
                                &row.document_date_en,
                                &row.document_date_fr,
                                &row.url_en,
                                &row.url_fr,
                                &row.unofficial_text_en,
                                &row.unofficial_text_fr,
                                &row.unofficial_sections_en,
                                &row.unofficial_sections_fr,
                                &row.cases_cited_en,
                                &row.cases_cited_fr,
                                &row.cases_citing_en,
                                &row.cases_citing_fr,
                                row.citing_cases_count,
                                &row.upstream_license
                            ])
                            .map_err(sql)?;
                        let id = conn.last_insert_rowid();
                        add_search(conn, id, row)?;
                        id
                    }
                    Some(id) => {
                        let before = select.query_row([id], ImportRow::from_row).map_err(sql)?;
                        if before != *row {
                            drop_search(conn, id)?;
                            update
                                .execute(params![
                                    &court.doc_type,
                                    &court.dataset,
                                    &row.citation_en,
                                    &row.citation_fr,
                                    &row.citation2_en,
                                    &row.citation2_fr,
                                    &row.name_en,
                                    &row.name_fr,
                                    &row.document_date_en,
                                    &row.document_date_fr,
                                    &row.url_en,
                                    &row.url_fr,
                                    &row.unofficial_text_en,
                                    &row.unofficial_text_fr,
                                    &row.unofficial_sections_en,
                                    &row.unofficial_sections_fr,
                                    &row.cases_cited_en,
                                    &row.cases_cited_fr,
                                    &row.cases_citing_en,
                                    &row.cases_citing_fr,
                                    row.citing_cases_count,
                                    &row.upstream_license,
                                    id
                                ])
                                .map_err(sql)?;
                            add_search(conn, id, row)?;
                        }
                        id
                    }
                };
                court.kept.insert(id);
                for key in citations {
                    cite_row.execute(params![key, id]).map_err(sql)?;
                }
                for key in names {
                    name_row.execute(params![key, id]).map_err(sql)?;
                }
                court.documents += 1;
            }
            Ok(court.documents)
        })();
        if let Err(error) = work {
            session.court = None;
            let _ = conn.execute_batch("ROLLBACK");
            return Err(error);
        }
        work
    })
}

/// Finishes the open court import transaction: deletes vanished documents, records `source_file`, and commits.
pub fn import_court_end(
    path: &Path,
    repo_path: &str,
    sha256: &str,
    size: i64,
    revision: &str,
    installed_at: &str,
) -> Result<i64, String> {
    with_session(path, |session| {
        let court = session.court.take().ok_or_else(|| "A2AJ court transaction is not active".to_owned())?;
        let conn = &session.connection;
        let work = (|| -> Result<i64, String> {
            let mut remove = conn.prepare_cached("DELETE FROM document WHERE id = ?").map_err(sql)?;
            for id in court.existing.into_values().flatten() {
                if court.kept.contains(&id) {
                    continue;
                }
                drop_search(conn, id)?;
                remove.execute([id]).map_err(sql)?;
            }
            conn.prepare_cached("INSERT OR REPLACE INTO source_file VALUES (?, ?, ?, ?, ?, ?, ?)")
                .map_err(sql)?
                .execute(params![&court.doc_type, &court.dataset, repo_path, sha256, size, revision, installed_at])
                .map_err(sql)?;
            conn.execute_batch("COMMIT").map_err(sql)?;
            Ok(court.documents)
        })();
        if let Err(error) = work {
            let _ = conn.execute_batch("ROLLBACK");
            return Err(error);
        }
        work
    })
}
