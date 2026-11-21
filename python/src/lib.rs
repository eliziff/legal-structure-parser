// The citation engine's data (legal-citations-data): this program runs the citation engine, whose data the program supplies.
use legal_citations_data as _;
use legal_citations as _;
use legal_structure_core::{
    pair_numbered_footnotes as pair, provider_text_document_structure, utf16_len, StructureNode,
    Derivation, NodeKind, DocumentQuery, DocumentStructure, ProviderTextInput,
    ProviderTextSourceKind, ScalarText,
};
use pyo3::exceptions::{PyRuntimeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyAny, PyDict, PyDictMethods, PyList, PyListMethods};
use pyo3::IntoPyObjectExt;

#[pyfunction(signature = (text, include_context=false))]
fn pair_numbered_footnotes<'py>(
    py: Python<'py>,
    text: &str,
    include_context: bool,
) -> PyResult<Bound<'py, PyDict>> {
    let result = py.detach(|| pair(text));
    let coordinates = ScalarText::new(text);
    let notes = PyList::empty(py);
    for note in result.notes {
        let item = PyDict::new(py);
        let body = note.ranges.iter().map(|range| text_slice(&coordinates, range.start, range.end)).collect::<PyResult<Vec<_>>>()?.join(" ");
        item.set_item("label", note.label)?;
        item.set_item("series", note.series)?;
        item.set_item("note_page_index", note.page_indexes.first())?;
        item.set_item("call_page", note.calls.first().and_then(|call| result.pages.iter().rfind(|page| page.range.start <= call.start)).and_then(|page| page.label.clone()))?;
        item.set_item("body", body.trim())?;
        if include_context {
            item.set_item("proposition", note.properties.get("sentence"))?;
        }
        notes.append(item)?;
    }
    let output = PyDict::new(py);
    output.set_item("notes", notes)?;
    output.set_item("pages", result.pages.len())?;
    Ok(output)
}

fn origin_name(origin: Derivation) -> &'static str {
    match origin {
        Derivation::Native => "native",
        Derivation::Heuristic => "heuristic",
    }
}

fn parse_kind(value: &str) -> PyResult<NodeKind> {
    NodeKind::named(value)
        .filter(|kind| matches!(kind, NodeKind::Paragraph | NodeKind::Page | NodeKind::Section))
        .ok_or_else(|| PyValueError::new_err("kind must be paragraph, page, or section"))
}

fn text_slice(text: &ScalarText<'_>, start: usize, end: usize) -> PyResult<String> {
    text.slice_utf16(start..end)
        .map(str::to_owned)
        .ok_or_else(|| PyRuntimeError::new_err("document block splits a Unicode character"))
}

fn numbered<'py>(py: Python<'py>, label: Option<String>) -> PyResult<Bound<'py, PyAny>> {
    let Some(label) = label else {
        return Ok(py.None().into_bound(py));
    };
    let value = label.as_str();
    if let Ok(number) = value.parse::<u64>() {
        number.into_bound_py_any(py)
    } else if let Ok(number) = value.parse::<f64>() {
        if number.is_finite() {
            number.into_bound_py_any(py)
        } else {
            label.into_bound_py_any(py)
        }
    } else {
        label.into_bound_py_any(py)
    }
}

#[pyclass(frozen)]
struct Document {
    structure: DocumentStructure,
    query: DocumentQuery,
}

impl Document {
    fn primary(&self) -> Option<(&'static str, NodeKind)> {
        [
            ("paragraphs", NodeKind::Paragraph),
            ("pages", NodeKind::Page),
            ("sections", NodeKind::Section),
        ]
        .into_iter()
        .find(|(_, kind)| self.top_blocks(*kind).next().is_some())
    }

    fn top_blocks(&self, kind: NodeKind) -> impl Iterator<Item = &StructureNode> + '_ {
        self.query
            .blocks(&self.structure, Some(kind))
            .filter(|node| node.parent_id.is_none())
    }
}

#[pymethods]
impl Document {
    #[new]
    #[pyo3(signature = (
        doc_type,
        citation,
        text,
        *,
        alternate_citation=None,
        dataset=None,
        name=None,
        section_map=None,
        provider="provider-text",
        require_report_start=false
    ))]
    fn new(
        py: Python<'_>,
        doc_type: &str,
        citation: String,
        text: String,
        alternate_citation: Option<String>,
        dataset: Option<String>,
        name: Option<String>,
        section_map: Option<Vec<(String, String)>>,
        provider: &str,
        require_report_start: bool,
    ) -> PyResult<Self> {
        let source_kind = match doc_type {
            "cases" => ProviderTextSourceKind::Cases,
            "laws" => ProviderTextSourceKind::Laws,
            _ => return Err(PyValueError::new_err("doc_type must be cases or laws")),
        };
        let mut input = ProviderTextInput::new(
            citation,
            source_kind,
            if section_map.is_some() {
                String::new()
            } else {
                text
            },
        );
        input.provider = Some(provider.to_owned());
        input.require_report_start = require_report_start;
        input.dataset = dataset;
        input.name = name;
        input.alternate_citation = alternate_citation;
        input.section_map = section_map;
        let structure = py
            .detach(|| provider_text_document_structure(input))
            .map_err(|error| PyValueError::new_err(error.to_string()))?;
        Ok(Self {
            structure,
            query: DocumentQuery::new(),
        })
    }

    #[getter]
    fn kind(&self) -> &'static str {
        self.primary().map_or("none", |(name, _)| name)
    }

    #[getter]
    fn count(&self) -> usize {
        self.primary()
            .map(|(_, kind)| self.top_blocks(kind).count())
            .unwrap_or_default()
    }

    #[getter]
    fn first<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        numbered(
            py,
            self.primary()
                .and_then(|(_, kind)| self.top_blocks(kind).next())
                .and_then(|node| node.label.clone()),
        )
    }

    #[getter]
    fn last<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyAny>> {
        numbered(
            py,
            self.primary()
                .and_then(|(_, kind)| self.top_blocks(kind).last())
                .and_then(|node| node.label.clone()),
        )
    }

    #[getter]
    fn span(&self) -> f64 {
        let Some((_, kind)) = self.primary() else {
            return 0.0;
        };
        let mut blocks = self.top_blocks(kind);
        let Some(first) = blocks.next() else {
            return 0.0;
        };
        let Some(last) = blocks.last() else {
            return 1.0;
        };
        let start = |node: &StructureNode| self.structure.query_range(node).start;
        let value = (start(last) - start(first)) as f64
            / utf16_len(self.structure.query_text()).max(1) as f64;
        (value * 10_000.0).round() / 10_000.0
    }

    fn blocks(&self, kind: &str) -> PyResult<Vec<(String, Vec<String>, usize, usize)>> {
        let kind = parse_kind(kind)?;
        let coordinates = ScalarText::new(self.structure.query_text());
        self.top_blocks(kind)
            .map(|node| {
                let range = self.structure.query_range(node);
                Ok((
                    node.label.clone().unwrap_or_default(),
                    node.aliases.clone().unwrap_or_default(),
                    coordinates.scalar_at_utf16(range.start).ok_or_else(|| {
                        PyRuntimeError::new_err("document block starts inside a Unicode character")
                    })?,
                    coordinates.scalar_at_utf16(range.end).ok_or_else(|| {
                        PyRuntimeError::new_err("document block ends inside a Unicode character")
                    })?,
                ))
            })
            .collect()
    }

    fn segments(&self) -> PyResult<Vec<(String, Option<String>, Option<String>, String)>> {
        let text = ScalarText::new(self.structure.query_text());
        let mut blocks = self
            .primary()
            .map(|(_, kind)| self.top_blocks(kind).collect::<Vec<_>>())
            .unwrap_or_default();
        blocks.sort_by_key(|node| self.structure.query_range(node).start);
        let mut segments = Vec::with_capacity(blocks.len() * 2 + 1);
        let mut cursor = 0;
        for node in blocks {
            let block = self.structure.query_range(node);
            if block.start > cursor {
                segments.push((
                    "text".to_owned(),
                    None,
                    None,
                    text_slice(&text, cursor, block.start)?,
                ));
            }
            segments.push((
                node.kind.name().to_owned(),
                node.label.clone(),
                Some(origin_name(node.source).to_owned()),
                text_slice(&text, block.start, block.end)?,
            ));
            cursor = cursor.max(block.end);
        }
        if cursor < text.utf16_len() || segments.is_empty() {
            segments.push((
                "text".to_owned(),
                None,
                None,
                text_slice(&text, cursor, text.utf16_len())?,
            ));
        }
        Ok(segments)
    }
}

#[pymodule]
fn legal_structure(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_class::<Document>()?;
    module.add_function(wrap_pyfunction!(pair_numbered_footnotes, module)?)
}
