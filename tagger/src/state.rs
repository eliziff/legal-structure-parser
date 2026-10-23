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
    pub page_band: Option<f64>,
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
}

#[derive(Deserialize)]
pub struct Reference {
    #[serde(default)]
    pub spans: Vec<SourceSpan>,
}

#[derive(Deserialize)]
pub struct Unit {
    pub lines: Vec<usize>,
    pub parent: Option<usize>,
    #[serde(default)]
    pub level: Option<usize>,
    #[serde(default)]
    pub starts_document: bool,
}

#[derive(Deserialize)]
pub struct NotePair {
    pub line: usize,
    pub reference: Option<usize>,
    pub note: Option<usize>,
}

/// ("1.", "2.1", "(a)", "iv.", bullets) are list items; a bracketed paragraph number ("[12]"), a
/// bare statute section number ("12", before its "(1)") or a parenthesized subsection number
/// ("(2)", "(1.1)") opens running text.
pub fn parser_list_item(state: &State, block: &CompositionBlock) -> bool {
    let locator = block.attributes.get("locator_kind").and_then(Value::as_str);
    if locator == Some("list_item") {
        return true;
    }
    if !matches!(locator, Some("paragraph" | "section" | "clause" | "subclause")) {
        return false;
    }
    let spans: Vec<SourceSpan> =
        serde_json::from_value(block.attributes.get("marker").cloned().unwrap_or_default()).unwrap_or_default();
    let Some(first) = spans.first() else { return false };
    let Some(&n) = state.index.get(&first.line_id) else { return false };
    let chars = &state.lines[n].text;
    let text: String = chars[first.start.min(chars.len())..first.end.min(chars.len())].iter().collect();
    let marker = text.trim();
    let inner = marker.trim_start_matches(['(', '[']).trim_end_matches([')', ']']);
    let digits = !inner.is_empty() && inner.chars().all(|c| c.is_ascii_digit() || c == '.') && !inner.ends_with('.');
    let bare = digits && !inner.contains('.') && !marker.starts_with('(') && !marker.ends_with('.');
    let subsection = digits && marker.starts_with('(') && marker.ends_with(')') && inner.matches('.').count() <= 1;
    !(marker.is_empty() || marker.starts_with('[') || bare || subsection)
}


/// The scorer's kinds for typed regions; the rest are running text (block quotes, notes and
/// tables inside their annotations, list items with a list_item locator).
fn kind_of(region: &str) -> &str {
    match region {
        "heading" | "caption" | "headnote" | "marginal_note" | "furniture" | "page_label"
        | "contents" => region,
        _ => "text",
    }
}

fn own(region: &str) -> bool {
    matches!(region, "furniture" | "page_label")
}


/// One page of the parser's extraction, as the export carries it: its size and its lines' boxes.
pub struct ExtractionPage {
    pub width: f64,
    pub height: f64,
    pub lines: Vec<(String, [f64; 4])>,
}

/// A parser structure in the scorer's frame, through the same composition the apps read.
pub fn parsed(
    structure: &DocumentStructure,
    extraction: &[ExtractionPage],
) -> Result<State, String> {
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
    let mut boxes: HashMap<&str, ([f64; 4], f64)> = HashMap::new();
    for page in extraction {
        for (id, bbox) in &page.lines {
            boxes.insert(
                id.as_str(),
                (
                    [
                        1000.0 * bbox[0] / page.width,
                        1000.0 * bbox[1] / page.height,
                        1000.0 * bbox[2] / page.width,
                        1000.0 * bbox[3] / page.height,
                    ],
                    (bbox[1] + bbox[3]) / 2.0 / page.height,
                ),
            );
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
    for (id, text, page, start, end) in &sources {
        // A line the extraction does not place has no box and no band.
        let (bbox, band) = boxes
            .get(id.as_str())
            .map_or(([0.0; 4], None), |(bbox, band)| (*bbox, Some(*band)));
        lines.push(Line {
            id: id.clone(),
            page: *page,
            text: text.chars().collect(),
            spatial: (*page, (bbox[1] + bbox[3]) / 2.0, bbox[0]),
            page_band: band,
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
    // A tagger's node states its region; the parser-output remap of marked text to list items
    // (parser_list_item) is for the parser's own nodes.
    let tagged: HashMap<&str, &str> = structure.nodes.iter()
        .filter(|n| n.origin_id == crate::graph::ORIGIN)
        .map(|n| (n.id.as_str(), match n.kind {
            legal_structure_model::NodeKind::ListItem => "list_item",
            legal_structure_model::NodeKind::Heading => "heading",
            legal_structure_model::NodeKind::Quote => "quote",
            legal_structure_model::NodeKind::Footnote | legal_structure_model::NodeKind::Endnote => "note",
            _ => "text",
        }))
        .collect();
    for group in &mut groups {
        if let Some(region) = group.attributes.get("native_id").and_then(Value::as_str).and_then(|id| tagged.get(id)) {
            group.attributes.insert("region".into(), json!(region));
        }
    }
    // The structure leaves running heads, folios and print margins out of every node, and names
    // each page's folio line; such a line in the page's outer bands is furniture.
    let folios: HashSet<&str> = structure
        .nodes
        .iter()
        .filter(|n| n.kind == legal_structure_model::NodeKind::Page)
        .filter_map(|n| n.anchor.as_deref())
        .collect();
    for group in &mut groups {
        if !matches!(group.kind.as_str(), "prose" | "text")
            || group.attributes.contains_key("native_id")
        {
            continue;
        }
        if group.line_ids.iter().any(|id| folios.contains(id.as_str())) {
            group.kind = "page_label".into();
        } else if !group.line_ids.is_empty() {
            let bands: Option<Vec<f64>> = group
                .line_ids
                .iter()
                .map(|id| lines[index[id]].page_band)
                .collect();
            if let Some(bands) = bands {
                let middle = bands.iter().sum::<f64>() / bands.len() as f64;
                if !(0.15..=0.85).contains(&middle) {
                    group.kind = "furniture".into();
                }
            }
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
        for node in structure.nodes.iter().filter(|n| {
            n.kind == legal_structure_model::NodeKind::Section
                && n.grammar
                    .as_deref()
                    .is_some_and(|g| g.starts_with("constituent_"))
                && !n.line_ids.is_empty()
        }) {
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
