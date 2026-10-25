//! The scorer's frame: source lines, reading order, blocks over exact source spans, annotations
//! lines and units; a parser structure through the composition the apps read.
use legal_structure::{
    CompositionAnnotation, CompositionBlock, CompositionLine, CompositionLink, CompositionLinks,
    SourceSpan,
};
use legal_structure_model::DocumentStructure;
use serde::Deserialize;
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashMap, HashSet};

pub struct Line {
    pub id: String,
    pub page: usize,
    pub text: Vec<char>,
    pub spatial: (usize, f64, f64),
}

pub struct State {
    pub lines: Vec<Line>,
    pub index: HashMap<String, usize>,
    pub reading_order: Vec<usize>,
    /// columns share source lines, so reading order is finer than line order. A parser's state
    /// has none and reads in line order.
    pub span_rank: HashMap<(usize, usize), usize>,
    pub groups: Vec<CompositionBlock>,
    pub annotations: Vec<CompositionAnnotation>,
    pub continuations: CompositionLinks,
}

impl State {
    pub fn line(&self, id: &str) -> &Line {
        &self.lines[self.index[id]]
    }

    pub fn composition_lines(&self) -> Vec<CompositionLine> {
        self.lines
            .iter()
            .map(|line| CompositionLine {
                id: line.id.clone(),
                text: line.text.iter().collect(),
                page: line.page,
                evidence: BTreeMap::new(),
            })
            .collect()
    }

    pub fn order_ids(&self) -> Vec<String> {
        self.reading_order
            .iter()
            .map(|&n| self.lines[n].id.clone())
            .collect()
    }
}

pub fn anchor(span: &SourceSpan) -> String {
    format!("{}@{}", span.line_id, span.start)
}

/// A block's identity: its declared id, or its first span.
pub fn block_id(block: &CompositionBlock) -> String {
    if !block.id.is_empty() {
        return block.id.clone();
    }
    match block.spans.first() {
        Some(span) => anchor(span),
        None => format!("{}@0", block.line_ids[0]),
    }
}

fn unique_ids(spans: &[SourceSpan]) -> Vec<String> {
    let mut seen = HashSet::new();
    spans
        .iter()
        .filter(|s| seen.insert(s.line_id.clone()))
        .map(|s| s.line_id.clone())
        .collect()
}

fn link(next: String, separator: Option<&str>, kind: &str) -> CompositionLink {
    CompositionLink {
        next,
        separator: separator.map(str::to_owned),
        attributes: BTreeMap::from([("kind".to_owned(), json!(kind))]),
    }
}

fn attributes(value: Value) -> Map<String, Value> {
    value.as_object().cloned().unwrap_or_default()
}

#[derive(Deserialize)]
pub struct Prediction {
    pub schema_version: String,
    pub source_sha256: String,
    #[serde(default)]
    pub parser: Value,
    pub lines: Vec<PredictionLine>,
    pub typed: Vec<Typed>,
    pub units: Vec<Unit>,
    pub notes: Vec<NotePair>,
}

#[derive(Deserialize)]
pub struct PredictionLine {
    pub id: String,
    pub page: usize,
    pub text: String,
    #[serde(default)]
    pub corrected: Option<String>,
}

#[derive(Deserialize)]
pub struct Typed {
    pub region: String,
    #[serde(default)]
    pub text: String,
    #[serde(default)]
    pub spans: Vec<SourceSpan>,
    #[serde(default)]
    pub markers: Vec<Vec<SourceSpan>>,
    #[serde(default)]
    pub references: Vec<Reference>,
    #[serde(default)]
    pub cells: Option<Vec<Vec<SourceSpan>>>,
    /// A transcript line number printed on the line it numbers, which the extraction read into it.
    #[serde(default)]
    pub line_number: Vec<SourceSpan>,
    /// The label that opens a speaker's turn on this line ("Q.", "MR. SMITH:").
    #[serde(default)]
    pub speaker: Vec<SourceSpan>,
}

#[derive(Deserialize)]
pub struct Reference {
    #[serde(default)]
    pub spans: Vec<SourceSpan>,
}

#[derive(Deserialize)]
pub struct Unit {
    pub lines: Vec<usize>,
    /// and the scorer reads none.
    #[serde(default)]
    pub parent: Option<usize>,
    /// A heading's level, as the model gave it: 1 the outermost in its document.
    #[serde(default)]
    pub level: Option<usize>,
    /// A body unit's depth, as the model gave it: 1 directly under the headings, 2 inside a unit
    /// of depth 1; a unit sits inside the nearest unit before it of a smaller depth.
    #[serde(default)]
    pub depth: Option<usize>,
    #[serde(default)]
    pub starts_document: bool,
    /// On a document's first unit, what the document is, as the document pass gave it.
    #[serde(default)]
    pub document_type: Option<String>,
}

/// The documents whose numbered body units are provisions.
const INSTRUMENTS: [&str; 2] = ["contract", "legislation"];

/// The documents that set out others' instruments.
const QUOTING: [&str; 3] = ["judgment", "submission", "article"];

/// Each unit's region as scored: the region of its first typed line, except that in an authored
/// a document typed contract or legislation is a provision. The page pass is never asked which
/// body units are provisions; it follows from the document's type and the unit's number, which
/// two authorings agree on far more often than on that call. A provision the page pass read in a
/// judgment, submission or article is an instrument set out in it, a quote; elsewhere (a schedule
/// tagger's decoded one) keeps its regions as given.
pub fn regions(prediction: &Prediction) -> Vec<&str> {
    let typed = prediction.units.iter().any(|u| u.document_type.is_some());
    let texts: HashMap<&str, Vec<char>> = prediction.lines.iter()
        .map(|l| (l.id.as_str(), l.corrected.as_deref().unwrap_or(&l.text).chars().collect()))
        .collect();
    let printed = |span: &SourceSpan| texts.get(span.line_id.as_str())
        .and_then(|t| t.get(span.start..span.end.min(t.len())))
        .is_some_and(|marker| marker.iter().any(|c| c.is_alphanumeric()));
    let (mut instrument, mut quoting) = (false, false);
    prediction.units.iter().map(|unit| {
        if let Some(kind) = &unit.document_type {
            instrument = INSTRUMENTS.contains(&kind.as_str());
            quoting = QUOTING.contains(&kind.as_str());
        }
        let region = prediction.typed[unit.lines[0]].region.as_str();
        if !typed || !matches!(region, "text" | "list_item" | "provision") {
            return region;
        }
        let numbered = unit.lines.iter().any(|&n| prediction.typed[n].markers.iter().flatten().any(printed));
        match (instrument, numbered, region) {
            (true, true, _) => "provision",
            (true, false, "provision") => "text",
            (false, _, "provision") if quoting => "quote",
            _ => region,
        }
    }).collect()
}

#[derive(Deserialize)]
pub struct NotePair {
    pub line: usize,
    pub reference: Option<usize>,
    pub note: Option<usize>,
}

/// A numbered unit of the parser's is a list item when the parser located it as one; numbered
/// paragraphs, sections and clauses are not, however the number is written.
pub fn parser_list_item(block: &CompositionBlock) -> bool {
    block.attributes.get("locator_kind").and_then(Value::as_str) == Some("list_item")
}


/// The scorer's kinds for typed regions; the rest are running text (block quotes, notes and
/// tables inside their annotations, list items with a list_item locator).
fn kind_of(region: &str) -> &str {
    match region {
        "title" | "heading" | "caption" | "headnote" | "marginal_note" | "furniture" | "page_label"
        | "line_label" | "contents" => region,
        // A block quotation inside a note is scored as note until the parser tells them apart.
        "note_quote" => "note",
        _ => "text",
    }
}

fn own(region: &str) -> bool {
    matches!(region, "furniture" | "page_label" | "line_label")
}



/// A parser structure in the scorer's frame, through the same composition the apps read.
pub fn parsed(structure: &DocumentStructure) -> Result<State, String> {
    if structure.offset_unit != "utf16" {
        return Err("Expected the native UTF-16 structure contract".into());
    }
    let units: Vec<u16> = structure.text.encode_utf16().collect();
    let slice = |start: usize, end: usize| -> Result<String, String> {
        String::from_utf16(
            units
                .get(start..end)
                .ok_or("Invalid native source fragment")?,
        )
        .map_err(|e| e.to_string())
    };
    let mut sources: Vec<(String, String, usize, usize, usize)> = Vec::new();
    if !structure.source_fragments.is_empty() {
        for fragment in &structure.source_fragments {
            let (start, end) = (fragment.range.start, fragment.range.end);
            sources.push((
                fragment.id.clone(),
                slice(start, end)?,
                fragment.page_index + 1,
                start,
                end,
            ));
        }
    } else {
        for page in structure
            .nodes
            .iter()
            .filter(|n| n.kind == legal_structure_model::NodeKind::Page)
        {
            let (mut start, end) = (page.range.start, page.range.end);
            let content = slice(start, end)?;
            if page.line_ids.is_empty() && content.split('\n').next().unwrap_or("").is_empty() {
                continue;
            }
            let pieces: Vec<&str> = content.split('\n').collect();
            if pieces.len() != page.line_ids.len() {
                return Err("Native page source IDs do not match its text range".into());
            }
            for (id, text) in page.line_ids.iter().zip(pieces) {
                let stop = start + text.encode_utf16().count();
                sources.push((
                    id.clone(),
                    text.to_owned(),
                    page.page_indexes[0] + 1,
                    start,
                    stop,
                ));
                start = stop + 1;
            }
        }
    }
    if sources
        .iter()
        .map(|s| s.0.as_str())
        .collect::<HashSet<_>>()
        .len()
        != sources.len()
    {
        return Err("Duplicate native line ID".into());
    }
    let mut lines = Vec::new();
    let mut composition = Vec::new();
    for (k, (id, text, page, start, end)) in sources.iter().enumerate() {
        // The parser's reading order is its text order, so the alignment's page-local diff follows it,
        // columns of a two-column page.
        lines.push(Line {
            id: id.clone(),
            page: *page,
            text: text.chars().collect(),
            spatial: (*page, k as f64, 0.0),
        });
        composition.push(CompositionLine {
            id: id.clone(),
            text: text.clone(),
            page: *page,
            evidence: BTreeMap::from([("range".to_owned(), json!({"start": start, "end": end}))]),
        });
    }
    let prepared = legal_structure::structure_composition_blocks(
        legal_structure::StructureCompositionBlocksRequest {
            structure: structure.clone(),
            lines: composition,
        },
    )?;
    let index: HashMap<String, usize> = lines
        .iter()
        .enumerate()
        .map(|(n, l)| (l.id.clone(), n))
        .collect();
    let mut groups = prepared.groups;
    // A tagger's node states its region; reading list items off the locator (parser_list_item) is
    // for the parser's own nodes.
    let tagged: HashMap<&str, &str> = structure.nodes.iter()
        .filter(|n| n.origin_id == crate::graph::ORIGIN)
        .filter_map(|n| crate::graph::region_of(n).map(|region| (n.id.as_str(), region)))
        .collect();
    for group in &mut groups {
        if let Some(region) = group.attributes.get("native_id").and_then(Value::as_str).and_then(|id| tagged.get(id)) {
            group.attributes.insert("region".into(), json!(region));
        }
    }
    // A PDF parser's constituents are sections under the package's own document.
    let mut annotations = prepared.annotations;
    let roots: Vec<CompositionAnnotation> = annotations
        .iter()
        .filter(|a| a.kind == "document")
        .cloned()
        .collect();
    annotations.retain(|a| a.kind != "document");
    if let Some(root) = roots.into_iter().next() {
        let first = root.line_ids[0].clone();
        annotations.push(root);
        // One document opens on a line: a constituent opening where the root or an earlier
        let mut opened: HashSet<String> = HashSet::from([first.clone()]);
        for node in structure.nodes.iter().filter(|n| {
            n.kind == legal_structure_model::NodeKind::Section
                && n.grammar
                    .as_deref()
                    .is_some_and(|g| g.starts_with("constituent_"))
                && !n.line_ids.is_empty()
        }) {
            if !opened.insert(node.line_ids[0].clone()) {
                continue;
            }
            let kind = &node.grammar.as_deref().unwrap()["constituent_".len()..];
            let relationship = match kind {
                "exhibit" => "exhibit",
                "schedule" => "schedule",
                "annex" => "attachment",
                _ => "component",
            };
            annotations.push(CompositionAnnotation {
                id: node.id.clone(), kind: "document".into(), line_ids: node.line_ids.clone(), spans: Vec::new(),
                attributes: attributes(json!({"kind": kind, "parent": first, "relationship": relationship, "title": [], "facets": {}})),
            });
        }
    }
    let reading_order = (0..lines.len()).collect();
    Ok(State {
        lines,
        index,
        reading_order,
        span_rank: HashMap::new(),
        groups,
        annotations,
        continuations: prepared.continuations,
    })
}
