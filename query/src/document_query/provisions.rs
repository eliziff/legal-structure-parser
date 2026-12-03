//! The provisions and notes a typed locator names, read one way for every document a reader looks into: the engine's
//! own structure lookup (`structure_block`) and a PDF's lookup by locator (`legalpdf`'s `PdfDocument::lookup`) both
//! resolve through here.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;
use legal_structure_model::{provision_mark, DocumentStructure, NodeKind, StructureNode};
use super::DocumentQuery;
use legal_locator::{note_label, section_locator, SectionLocator};
use unicode_normalization::UnicodeNormalization;

/// The provisions a locator names, as `DocumentQuery::provisions` reads them.
pub enum Provisions {
    /// `order` the provisions the lookup reads among, `first..=last` the ones named in it: a single provision among
    /// every provision the document prints, or a range's outermost provisions, each with what it holds.
    Found { order: Vec<usize>, first: usize, last: usize },
    /// Each provision a locator could name, where it names more than one (or a range runs backwards).
    Ambiguous(Vec<usize>),
    NotFound,
    /// The document prints no provision of the kind asked for.
    Unavailable,
}

/// What every lookup of a document's provisions reads of the document alone, read once on the first that needs it: a
/// query reads one document, whose nodes do not change under it.
#[derive(Default)]
pub(super) struct ProvisionIndex {
    /// The provisions lookups read among, in the order the text prints them (`provision_order`).
    order: OnceLock<Vec<usize>>,
    /// The names of `order`'s provisions.
    names: OnceLock<Names>,
    /// A parallel translation's provisions (node indexes, in order) and their names.
    translations: OnceLock<(Vec<usize>, Names)>,
    /// The names of the sections the query serves (`DocumentQuery::served`).
    served: OnceLock<Names>,
    /// Each heading's start, its title's words, whether it is an Act's title, and whether it opens a Part,
    /// in the order the text prints them, plus how many distinct Acts' titles the headings print (`instrument_scope`).
    headings: OnceLock<(Vec<(usize, Vec<String>, bool, bool)>, usize)>,
    /// The spans a schedule's title opens ("SCHEDULE 1", "ANNEX B": the "schedule-own" lever's).
    titled: OnceLock<Vec<(usize, usize)>>,
    /// Each node's index by its id: the first node of an id.
    by_id: OnceLock<HashMap<String, usize>>,
    /// The instrument's own count over `order` (the "count-own" lever's).
    count: OnceLock<Count>,
    /// Every section node, a translation's too, in the order its text opens them (`section_openers`).
    openers: OnceLock<Vec<usize>>,
}

/// How a list of sections is named: each name to the places in the list it names, in order. A locator's spelling
/// (`section_alias`) of its place, of its label as a section's and of an alias; of its id as "section:<id>", apart, for a
/// "section" locator alone; a block's name as the query reads one (`names`), case folded: its place, an alias, an alias
/// under its kind's mark; its anchor; and its place as it is, a container's.
#[derive(Default)]
pub(super) struct Names {
    spelled: HashMap<String, Vec<usize>>,
    ids: HashMap<String, Vec<usize>>,
    pub(super) labelled: HashMap<String, Vec<usize>>,
    aliased: HashMap<String, Vec<usize>>,
    anchors: HashMap<String, Vec<usize>>,
    places: HashMap<String, Vec<usize>>,
}

fn add(names: &mut HashMap<String, Vec<usize>>, name: String, at: usize) {
    let places = names.entry(name).or_default();
    if places.last() != Some(&at) {
        places.push(at);
    }
}

impl Names {
    fn of(document: &DocumentStructure, list: &[usize]) -> Self {
        let mut names = Names::default();
        for (at, &index) in list.iter().enumerate() {
            let node = &document.nodes[index];
            let fragment = node.fragment();
            let mark = provision_mark(node.locator_kind.as_deref());
            let section_label = (mark == "sec").then_some(node.label.as_deref()).flatten();
            for value in fragment.iter().map(String::as_str).chain(section_label).chain(node.aliases.iter().flatten().map(String::as_str)) {
                add(&mut names.spelled, section_alias(value), at);
            }
            if !node.id.is_empty() {
                add(&mut names.ids, section_alias(&format!("section:{}", node.id)), at);
            }
            if let Some(fragment) = fragment {
                add(&mut names.labelled, fragment.to_lowercase(), at);
                add(&mut names.places, fragment, at);
            }
            for alias in node.aliases.as_deref().unwrap_or_default() {
                add(&mut names.aliased, alias.to_lowercase(), at);
                if !mark.is_empty() {
                    add(&mut names.aliased, format!("{mark}{alias}").to_lowercase(), at);
                }
            }
            if let Some(anchor) = &node.anchor {
                add(&mut names.anchors, anchor.clone(), at);
            }
        }
        names
    }

    /// Whether `label`, case folded, is a block's name (`names`).
    fn names(&self, folded: &str) -> bool {
        self.labelled.contains_key(folded) || self.aliased.contains_key(folded)
    }

    /// The places of a container whose place is `place` exactly.
    fn placed(&self, place: &str) -> Vec<usize> {
        if place.is_empty() { Vec::new() } else { self.places.get(place).cloned().unwrap_or_default() }
    }
}

/// The instrument's own count over a document's provisions (`sections`), read as the "count-own" lever reads it: the
/// numbered sections themselves (`tops`: each one's place and number), the run of the count each stands in, and the run
/// that is the instrument's own, by its majority and by its text.
struct Count {
    place: HashMap<String, usize>,
    provision: Vec<bool>,
    tops: Vec<(usize, u32)>,
    runs: Vec<usize>,
    top_of: HashMap<usize, usize>,
    majority: Option<usize>,
    by_volume: Option<usize>,
}

impl Count {
    fn of(document: &DocumentStructure, sections: &[usize]) -> Self {
        let provision: Vec<bool> = sections.iter().map(|&index| document.nodes[index].kind == NodeKind::Section
            && provision_mark(document.nodes[index].locator_kind.as_deref()) == "sec").collect();
        let place: HashMap<String, usize> = sections.iter().enumerate().map(|(at, &index)| (document.nodes[index].id.clone(), at)).collect();
        let mut count = Count { place, provision, tops: Vec::new(), runs: Vec::new(), top_of: HashMap::new(), majority: None, by_volume: None };
        let number = |at: usize| {
            let label = document.nodes[sections[at]].label.as_deref().unwrap_or("");
            label[..label.bytes().take_while(u8::is_ascii_digit).count()].parse::<u32>().ok()
        };
        // The numbered sections themselves, in the order the text prints them, and the run each stands in: a run ends
        // where the numbers start over.
        let tops: Vec<(usize, u32)> = (0..sections.len())
            .filter(|&at| count.provision[at] && count.section(document, sections, at) == at)
            .filter_map(|at| number(at).map(|number| (at, number)))
            .collect();
        let mut runs: Vec<usize> = Vec::with_capacity(tops.len());
        for (k, &(_, here)) in tops.iter().enumerate() {
            runs.push(match k.checked_sub(1) {
                Some(before) if here >= tops[before].1 => runs[before],
                Some(before) => runs[before] + 1,
                None => 0,
            });
        }
        if let Some(&last) = runs.last() {
            let mut sizes = vec![0usize; last + 1];
            for &run in &runs {
                sizes[run] += 1;
            }
            count.majority = (0..=last).find(|&run| sizes[run] * 2 > tops.len());
            // (The "count-own-volume" lever's run: the one whose sections hold the most text, half as much again as any
            // other's.)
            let mut totals = vec![0usize; last + 1];
            for (k, &(top, _)) in tops.iter().enumerate() {
                let node = &document.nodes[sections[top]];
                totals[runs[k]] += node.range.end.saturating_sub(node.range.start);
            }
            count.by_volume = (0..totals.len()).max_by_key(|&run| totals[run]).and_then(|best| {
                let second = (0..totals.len()).filter(|&run| run != best).map(|run| totals[run]).max().unwrap_or(0);
                (totals[best] * 2 >= second * 3).then_some(best)
            });
        }
        count.top_of = tops.iter().enumerate().map(|(k, &(top, _))| (top, k)).collect();
        (count.tops, count.runs) = (tops, runs);
        count
    }

    /// The section a provision stands in: the outermost provision over it, itself where none is.
    fn section(&self, document: &DocumentStructure, sections: &[usize], mut at: usize) -> usize {
        for _ in 0..16 {
            let Some(above) = document.nodes[sections[at]].parent_id.as_deref().and_then(|id| self.place.get(id).copied()) else { break };
            if !self.provision[above] {
                break;
            }
            at = above;
        }
        at
    }

    /// The run the section a provision stands in is part of.
    fn run_of(&self, document: &DocumentStructure, sections: &[usize], at: usize) -> Option<usize> {
        self.top_of.get(&self.section(document, sections, at)).map(|&top| self.runs[top])
    }
}

fn nfkc(value: &str) -> Cow<'_, str> {
    if value.is_ascii() { Cow::Borrowed(value) } else { Cow::Owned(value.nfkc().collect()) }
}

/// A provision's name as a locator and its aliases are compared: a typed section locator's place ("s. 5 (2)" is
/// "sec5(2)"), else its words spaced and lowercased.
fn section_alias(raw: &str) -> String {
    let value = nfkc(raw.trim().trim_end_matches('.'));
    match section_locator(&value) {
        Some(SectionLocator::Section(label)) => format!("sec{label}"),
        _ => value.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase(),
    }
}

/// The place a Part, Division or Schedule takes as the instrument grammar reads its heading, its kind's mark and label
/// ("part2", "div2", "scheda": `StructureNode::fragment`): a Part's or Division's number in figures or capital roman
/// numerals. None for another kind; an empty place for a number neither reads.
fn container_label(kind: &str, locator: &str) -> Option<String> {
    match kind {
        "part" | "division" => {
            let number = locator.trim().trim_start_matches(|c: char| c.is_alphabetic() && !"IVXLCDM".contains(c)).trim();
            let value = number.parse::<u32>().ok().or_else(|| legal_structure_model::layout::roman_value(number)
                .filter(|_| number.chars().all(|c| c.is_ascii_uppercase())));
            Some(value.map_or_else(String::new, |value| format!("{}{value}", if kind == "part" { "part" } else { "div" })))
        }
        "schedule" => Some(format!("sched{}", locator.trim().to_lowercase())),
        _ => None,
    }
}

/// A heading's words, without a Part's number before them or a note's number after a year, in capitals.
fn title_words(text: &str) -> Vec<String> {
    let mut words = text.split(|c: char| !c.is_alphanumeric()).filter(|word| !word.is_empty())
        .map(str::to_uppercase).collect::<Vec<_>>();
    if words.first().is_some_and(|word| word == "PART") && words.len() > 2 {
        words.drain(..2);
    }
    let year = |word: &String| word.len() == 4 && word.chars().all(|c| c.is_ascii_digit());
    if words.len() > 1 && words.last().is_some_and(|note| note.len() <= 3 && note.chars().all(|c| c.is_ascii_digit()))
        && year(&words[words.len() - 2]) {
        words.pop();
    }
    words
}

/// Whether a typed note locator (its label as `note_label` reads it, `wanted`) names the note: by its label, or by its
/// id where the id is the reader's own (a publisher's ids are its anchor's namespace, not the label's: its "fn1" may be
/// the note labelled 2).
pub fn note_named(node: &StructureNode, wanted: &str) -> bool {
    !wanted.is_empty() && (note_label(node.label.as_deref().unwrap_or("")) == wanted
        || node.anchor.is_none() && note_label(&node.id) == wanted)
}

impl DocumentQuery {
    /// Where one instrument of a document that prints several is printed ("The Constitution Acts 1867 to 1982"): from
    /// the heading that is its title ("CONSTITUTION ACT, 1982", "PART I Canadian Charter of Rights and Freedoms", a
    /// note's number after it read past) to the next heading that is another Act's title in capitals ("CANADA ACT
    /// 1982", "LOI CONSTITUTIONNELLE DE 1867"). A contents list that names it comes before its body: the last heading
    /// that is its title opens it. None where no heading is its title, or where the document prints one Act.
    fn instrument_scope(&self, document: &DocumentStructure, instrument: &str) -> Option<(usize, usize)> {
        let wanted = title_words(instrument);
        if wanted.is_empty() {
            return None;
        }
        let (headings, acts) = self.provision_index.headings.get_or_init(|| {
            // (Node ranges index the source text, not its rendering.)
            let text = self.source_text(document);
            let own_text = |node: &StructureNode| {
                let ranges = if node.ranges.is_empty() { std::slice::from_ref(&node.range) } else { &node.ranges[..] };
                ranges.iter().filter_map(|range| text.slice_utf16(range.start..range.end)).filter(|part| !part.is_empty())
                    .collect::<Vec<_>>().join("\n")
            };
            // Each heading's start and own text, in the order the text prints them.
            let mut headings: Vec<(usize, String)> = document.nodes.iter()
                .filter(|node| node.kind == NodeKind::Heading || node.role == Some(legal_structure_model::PrimaryRole::Heading))
                .map(|node| (node.range.start, own_text(node)))
                .collect();
            headings.sort_by_key(|(start, _)| *start);
            // Another Act's title: a heading in capitals that ends in its year.
            let act_title = |text: &str| {
                let words = title_words(text);
                !text.chars().any(char::is_lowercase) && words.iter().any(|word| word == "ACT" || word == "LOI")
                    && words.last().is_some_and(|year| year.len() == 4 && year.chars().all(|c| c.is_ascii_digit()))
            };
            let part_title = |text: &str| {
                text.split(|c: char| !c.is_alphanumeric()).filter(|word| !word.is_empty()).take(2)
                    .any(|word| word.eq_ignore_ascii_case("PART") || word.eq_ignore_ascii_case("PARTIE"))
            };
            let acts = headings.iter().filter(|(_, text)| act_title(text)).map(|(_, text)| title_words(text)).collect::<HashSet<_>>().len();
            (headings.into_iter().map(|(start, text)| (start, title_words(&text), act_title(&text), part_title(&text))).collect(), acts)
        });
        let (at, &(start, ref matched_words, _, matched_part)) = headings.iter().enumerate().rev()
            .find(|(_, (_, words, _, _))| *words == wanted)
            .or_else(|| headings.iter().enumerate().rev()
                .find(|(_, (_, words, _, _))| words.len() >= wanted.len() && words.windows(wanted.len()).any(|window| window == wanted)))?;
        let in_part = matched_part || headings.get(at.wrapping_sub(1)).is_some_and(|(_, _, _, part)| *part);
        if *acts < 2 {
            return None;
        }
        let end = headings[at + 1..].iter()
            .find(|(_, words, act, part)| (*act || (in_part && *part)) && *words != wanted && words != matched_words)
            .map_or(usize::MAX, |(end, _, _, _)| *end);
        // Ignore a trailing mention (e.g. in consequential amendments or a TOC) that holds no sections of its own.
        let has_section = document.nodes.iter().any(|n| n.kind == NodeKind::Section && n.range.start >= start && n.range.start < end);
        has_section.then_some((start, end))
    }

    /// The document's provisions, in the order its text prints them: each section the query serves (labelled) and each
    /// that a provision's kind names, but a parallel translation's, which repeat the body's.
    fn provision_order(&self, document: &DocumentStructure) -> &[usize] {
        self.provision_index.order.get_or_init(|| {
            let served: HashSet<usize> = self.served(document, NodeKind::Section).into_iter().collect();
            let mut sections: Vec<usize> = (0..document.nodes.len())
                .filter(|&index| {
                    let node = &document.nodes[index];
                    node.kind == NodeKind::Section
                        && (served.contains(&index) || node.locator_kind.as_deref().is_some_and(|kind| !kind.is_empty()))
                        && node.grammar.as_deref() != Some("translation")
                })
                .collect();
            sections.sort_by_key(|&index| document.nodes[index].range.start);
            sections
        })
    }

    /// Every section node of the document, a parallel translation's too, in the order its text opens them (their
    /// indexes): the section after a place is a search of it, not a read of every node.
    pub fn section_openers(&self, document: &DocumentStructure) -> &[usize] {
        self.provision_index.openers.get_or_init(|| {
            let mut sections: Vec<usize> = (0..document.nodes.len()).filter(|&index| document.nodes[index].kind == NodeKind::Section).collect();
            sections.sort_by_key(|&index| document.nodes[index].range.start);
            sections
        })
    }


    /// The names of the sections the query serves.
    pub(super) fn served_section_names(&self, document: &DocumentStructure) -> &Names {
        self.provision_index.served.get_or_init(|| Names::of(document, &self.served(document, NodeKind::Section)))
    }

    /// The places in `list` (whose names are `names`) of the provisions `locator` names as a provision of `kind`
    /// ("section" for any), in order: by its place, its label as a section's, an alias, its id ("section:<id>"), each as
    /// a locator is spelled (`requested`, `section_alias`); or as the query names a block (`label`, the requested label:
    /// `resolves`: its place, label, aliases under its kind's mark, its anchor where no section the query serves is
    /// named so).
    fn named_in(&self, document: &DocumentStructure, names: &Names, list: &[usize], kind: &str, requested: &str, label: &str) -> Vec<usize> {
        let mut found: Vec<usize> = names.spelled.get(requested).into_iter().flatten()
            .chain(names.ids.get(requested).filter(|_| kind == "section").into_iter().flatten())
            .copied().collect();
        if !label.is_empty() {
            let folded = label.to_lowercase();
            found.extend(names.labelled.get(&folded).into_iter().flatten());
            found.extend(names.aliased.get(&folded).into_iter().flatten());
            if let Some(anchored) = names.anchors.get(label) {
                if !self.served_section_names(document).names(&folded) {
                    found.extend(anchored);
                }
            }
        }
        found.sort_unstable();
        found.dedup();
        if kind != "section" {
            found.retain(|&at| document.nodes[list[at]].locator_kind.as_deref() == Some(kind));
        }
        found
    }

    /// The parallel translation's printing of the one provision `locator` names: the translation's own provision of that
    /// name, where it prints one and no more. A bilingual instrument prints each provision once in each language, and
    /// `provisions` reads the body's.
    pub fn translated_provision(&self, document: &DocumentStructure, kind: &str, locator: &str, near: Option<usize>) -> Option<usize> {
        let kind = if kind == "rule" { "section" } else { kind };
        let place = container_label(kind, locator);
        let (requested, label) = (section_alias(locator), self.requested_label(document, NodeKind::Section, locator));
        let (list, names) = self.provision_index.translations.get_or_init(|| {
            let list: Vec<usize> = (0..document.nodes.len()).filter(|&index| {
                let node = &document.nodes[index];
                node.kind == NodeKind::Section && node.grammar.as_deref() == Some("translation")
            }).collect();
            let names = Names::of(document, &list);
            (list, names)
        });
        let named: Vec<usize> = match &place {
            Some(place) => names.placed(place),
            None => self.named_in(document, names, list, kind, &requested, &label),
        }.into_iter().map(|at| list[at]).collect();
        if let [found] = named[..] {
            return Some(found);
        }
        // (TEMP lever "printings-near": of several, the translation printed nearest the body's own printing, as a
        // parallel instrument sets each provision beside or after its original: "3 La présente loi lie" beside "3 This
        // Act is binding", not a schedule's "3 L'Acte du Grand Tronc".)
        let near = near.filter(|_| legal_structure_model::lever("printings-near"))?;
        let distance = |index: usize| document.nodes[index].range.start.abs_diff(near);
        let best = named.iter().copied().min_by_key(|&index| distance(index))?;
        (named.iter().filter(|&&index| distance(index) == distance(best)).count() == 1).then_some(best)
    }

    /// The provisions `locator` (through `end`, where a range is asked for) names among those of `kind`, within the
    /// instrument `instrument` names where the document prints several. A Part, Division or Schedule is the one its
    /// heading's place names; a code's rules are its sections. A range ("49-51", "5-2-5-3", or a locator to an end)
    /// runs from its first provision through its last, unless a provision is itself numbered so ("1-2"): its dash is
    /// the one both ends are found at; with `ranges` unset, a locator names one provision. A label the body prints
    /// twice is ambiguous, as is a range whose last provision is printed before its first.
    /// Fallback for numbered sections missed by the section spine (short regulations, hanging-indent ListItems, or
    /// prose-classified sections in AB/SK/etc.), preferring body prose over short TOC entries.
    fn fallback_section_node(&self, document: &DocumentStructure, locator: &str, scope: Option<(usize, usize)>) -> Option<usize> {
        let bare = match section_locator(locator) {
            Some(SectionLocator::Section(label)) => label,
            _ => {
                let s = locator.trim();
                if s.as_bytes().first().is_some_and(u8::is_ascii_digit) && s.len() <= 16 && !s.contains(char::is_whitespace) {
                    s.to_owned()
                } else {
                    return None;
                }
            }
        };
        if bare.contains('(') || !bare.as_bytes().first().is_some_and(u8::is_ascii_digit) {
            return None;
        }
        let wanted = format!("sec{bare}");
        let in_scope = |start: usize| scope.is_none_or(|(s, e)| start >= s && start < e);
        let text = self.source_text(document);
        // 1. Exact ListItem label match (e.g. short 1-2 section regulations, AB/SK hanging-indent sections).
        let list_hits: Vec<usize> = document.nodes.iter().enumerate()
            .filter(|(_, n)| n.kind == NodeKind::ListItem && in_scope(n.range.start)
                && n.label.as_deref().is_some_and(|l| section_alias(l) == wanted))
            .map(|(idx, _)| idx)
            .collect();
        if !list_hits.is_empty() {
            return list_hits.into_iter().max_by_key(|&idx| document.nodes[idx].range.end.saturating_sub(document.nodes[idx].range.start));
        }
        // 2. Non-Page node containing a line opening with `<bare>` (or SK Unicode/spaced hyphen `1‑1`/`6 - 4`, or range `4 to 9`).
        let bare = bare.trim_end_matches('.');
        let spaced = bare.contains('-').then(|| bare.replace('-', " - "));
        let bare_num: Option<u32> = bare.split('.').next().and_then(|s| s.parse::<u32>().ok());
        let matches_line = |line: &str| -> bool {
            let mut trimmed = line.trim_start().trim_start_matches(['*', '#']).trim_start();
            for pfx in ["Sections ", "Section ", "Articles ", "Article ", "s. ", "ss. "] {
                if let Some(rest) = trimmed.strip_prefix(pfx) {
                    trimmed = rest.trim_start();
                    break;
                }
            }
            if trimmed.contains("...") || trimmed.contains(". . .") {
                return false;
            }
            let norm: Cow<'_, str> = if trimmed.contains(['\u{2010}', '\u{2011}', '\u{2013}']) {
                Cow::Owned(trimmed.replace(['\u{2010}', '\u{2011}', '\u{2013}'], "-"))
            } else {
                Cow::Borrowed(trimmed)
            };
            let t = norm.as_ref();
            if let Some(rest) = t.strip_prefix(bare)
                .or_else(|| spaced.as_deref().and_then(|sp| t.strip_prefix(sp)))
            {
                let rest = rest.strip_prefix('.').unwrap_or(rest);
                if rest.is_empty()
                    || rest.starts_with(['(', '[', '-', '\u{2014}'])
                    || rest.chars().next().is_some_and(char::is_whitespace)
                        && {
                            let after = rest.trim_start();
                            after.chars().next().is_none_or(|c| c.is_uppercase() || "([\"“«-\u{2014}".contains(c))
                                || after.starts_with("repealed")
                                || after.starts_with("omitted")
                                || after.starts_with("abrogé")
                        }
                {
                    return true;
                }
            }
            // Match range-consolidated repealed/omitted notes: "4 to 9 repealed...", "7 to 10 NOTE:", "7 à 10", "12-20"
            if let Some(n) = bare_num {
                let mut parts = t.split_whitespace();
                if let Some(first) = parts.next() {
                    if let Some((a, b)) = first.split_once('-') {
                        let b_clean = b.trim_end_matches(['.', ':', ',']);
                        if let (Ok(lo), Ok(hi)) = (a.parse::<u32>(), b_clean.parse::<u32>()) {
                            if lo <= n && n <= hi && hi.saturating_sub(lo) <= 2000 {
                                return true;
                            }
                        }
                    } else if let (Some(sep), Some(b)) = (parts.next(), parts.next()) {
                        if matches!(sep, "to" | "à" | "and" | "et") {
                            let b_clean = b.trim_end_matches(['.', ':', ',']);
                            if let (Ok(lo), Ok(hi)) = (first.parse::<u32>(), b_clean.parse::<u32>()) {
                                if lo <= n && n <= hi && hi.saturating_sub(lo) <= 2000 {
                                    return true;
                                }
                            }
                        }
                    }
                }
            }
            false
        };
        let mut best: Option<(usize, usize)> = None;
        for (idx, n) in document.nodes.iter().enumerate() {
            if n.kind == NodeKind::Page || !in_scope(n.range.start) {
                continue;
            }
            let len = n.range.end.saturating_sub(n.range.start);
            if len < bare.len() + 2 {
                continue;
            }
            let Some(slice) = text.slice_utf16(n.range.start..n.range.end) else { continue };
            if slice.lines().any(matches_line) && best.is_none_or(|(_, blen)| len > blen) {
                best = Some((idx, len));
            }
        }
        if best.is_none() {
            for (idx, n) in document.nodes.iter().enumerate() {
                if n.kind != NodeKind::Page || !in_scope(n.range.start) {
                    continue;
                }
                let len = n.range.end.saturating_sub(n.range.start);
                if len < bare.len() + 2 {
                    continue;
                }
                let Some(slice) = text.slice_utf16(n.range.start..n.range.end) else { continue };
                if slice.lines().any(matches_line) {
                    best = Some((idx, len));
                    break;
                }
            }
        }
        best.map(|(idx, _)| idx)
    }

    pub fn provisions(&self, document: &DocumentStructure, kind: &str, locator: &str, end: Option<&str>, instrument: Option<&str>,
        ranges: bool) -> Provisions {
        let order = self.provision_order(document);
        // The instrument's provisions where it is one of several the document prints: those its text opens in its span,
        // one run of the order.
        let scope = instrument.and_then(|instrument| self.instrument_scope(document, instrument));
        let (low, high) = match scope {
            Some((start, end)) => {
                let low = order.partition_point(|&index| document.nodes[index].range.start < start);
                (low, order.partition_point(|&index| document.nodes[index].range.start < end).max(low))
            }
            None => (0, order.len()),
        };
        let sections = &order[low..high];
        let kind = if kind == "rule" { "section" } else { kind };
        let container = container_label(kind, locator).is_some();
        if sections.is_empty()
            || kind != "section" && !container
                && !sections.iter().any(|&index| document.nodes[index].locator_kind.as_deref() == Some(kind)) {
            if kind == "section" && end.is_none() {
                if let Some(idx) = self.fallback_section_node(document, locator, scope) {
                    return Provisions::Found { order: vec![idx], first: 0, last: 0 };
                }
            }
            return Provisions::Unavailable;
        }
        let names = self.provision_index.names.get_or_init(|| Names::of(document, order));
        // TEMP lever (remove before landing): "schedule-own" in LEGALPDF_LEVERS. A schedule's provisions are named through
        // their schedule ("Schedule A, s. 5"): of several provisions a number names, the one that stands in no schedule,
        // annex, appendix or exhibit is the instrument's own.
        let schedule_own = legal_structure_model::lever("schedule-own");
        // (A part printed under a title "SCHEDULE 1", "ANNEX B", "APPENDIX 2", "EXHIBIT A" stands in it, though no reading
        // typed that title a schedule: the spans of the nodes whose text opens on one.)
        let titled: &[(usize, usize)] = if schedule_own {
            self.provision_index.titled.get_or_init(|| {
                // (Node ranges are the source text's; the query text may be its rendering.)
                let text = self.source_text(document);
                // (Its title opening its first line, "SCHEDULE 1", "SCHEDULE C / ANNEXE C"; a margin note "Schedule 2 fees"
                // is no title. It runs to the next such title, the last to the text's end: the outline's containers are the
                // headings' reach, no node's range.)
                let title = |opening: &str| {
                    let first = opening.lines().next().unwrap_or("").trim();
                    first.split('/').all(|half| {
                        let mut words = half.split_whitespace();
                        let word = words.next().unwrap_or("");
                        let name = words.next().unwrap_or("").trim_matches(['"', '\u{201c}', '\u{201d}']);
                        let name = name.trim_end_matches(['.', ':', '\u{2014}', '\u{2013}', '-']);
                        // (In capitals its name may run on, "SCHEDULE 1 PUBLIC BODIES"; "Schedule 2" stands alone.)
                        (words.next().is_none() || word.chars().all(|c| c.is_ascii_uppercase()))
                            && matches!(word, "SCHEDULE" | "Schedule" | "ANNEX" | "Annex" | "ANNEXE" | "Annexe" | "APPENDIX" | "Appendix" | "EXHIBIT" | "Exhibit")
                            && (1..=4).contains(&name.len())
                            && name.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit())
                    })
                };
                let mut starts: Vec<usize> = document.nodes.iter()
                    .filter(|node| matches!(node.kind, NodeKind::Section | NodeKind::Heading))
                    .filter(|node| text.slice_utf16(node.range.start..node.range.end.min(node.range.start + 60)).is_some_and(|opening| title(opening)))
                    .map(|node| node.range.start)
                    .collect();
                starts.sort_unstable();
                starts.dedup();
                starts.iter().enumerate().map(|(k, &start)| (start, starts.get(k + 1).copied().unwrap_or(usize::MAX))).collect()
            })
        } else {
            &[]
        };
        let scheduled = |node: &StructureNode| {
            if titled.iter().any(|&(start, end)| start <= node.range.start && node.range.start < end) {
                return true;
            }
            let by_id = self.provision_index.by_id.get_or_init(|| {
                let mut by_id = HashMap::with_capacity(document.nodes.len());
                for (index, node) in document.nodes.iter().enumerate() {
                    by_id.entry(node.id.clone()).or_insert(index);
                }
                by_id
            });
            let mut parent = node.parent_id.as_deref();
            let mut steps = 0;
            while let Some(id) = parent.filter(|_| steps < 16) {
                let Some(above) = by_id.get(id).map(|&index| &document.nodes[index]) else { break };
                if matches!(above.locator_kind.as_deref(), Some("schedule" | "annex" | "appendix" | "exhibit")) {
                    return true;
                }
                (parent, steps) = (above.parent_id.as_deref(), steps + 1);
            }
            false
        };
        // TEMP lever (remove before landing): "count-own" in LEGALPDF_LEVERS. An instrument numbers its sections once; what
        // else a document prints numbers its own again (a schedule's items, a table's rows, a form's, another paper bound
        // with it, a contents list no fence took). The instrument's own count is the run of sections, each numbered no
        // lower than the one before, that holds more than half of the document's sections: of several provisions a number
        // names, the one whose section stands in that run is the instrument's, where one alone does.
        let count_own = legal_structure_model::lever("count-own");
        let main_count = |named: &[usize]| -> Option<usize> {
            let scoped;
            let count = if scope.is_none() {
                self.provision_index.count.get_or_init(|| Count::of(document, sections))
            } else {
                scoped = Count::of(document, sections);
                &scoped
            };
            if count.runs.is_empty() {
                return None;
            }
            // (TEMP lever "count-own-volume": the run whose sections hold the most text, half as much again as any other's,
            // names the instrument's own (an Act's sections over the one-line entries of its schedules); the majority run
            // otherwise.)
            let volume = legal_structure_model::lever("count-own-volume");
            let by_volume = count.by_volume.filter(|_| volume);
            // TEMP diagnostic (remove before landing; prints only with LEGALPDF_DEBUG_GAPS set).
            if std::env::var_os("LEGALPDF_DEBUG_GAPS").is_some() {
                let mut sizes = vec![(0usize, 0usize); count.runs.last().map_or(0, |last| last + 1)];
                for (k, &(top, _)) in count.tops.iter().enumerate() {
                    let node = &document.nodes[sections[top]];
                    sizes[count.runs[k]].0 += 1;
                    sizes[count.runs[k]].1 += node.range.end.saturating_sub(node.range.start);
                }
                eprintln!("TWINS {:?} runs (sections, text) {:?} majority {:?} volume {:?}",
                    named.iter().map(|&at| document.nodes[sections[at]].label.clone()).collect::<Vec<_>>(), sizes, count.majority, by_volume);
                for &at in named {
                    let run = count.run_of(document, sections, at);
                    let node = &document.nodes[sections[at]];
                    eprintln!("    twin {} run {:?} range {}..{}", node.id, run, node.range.start, node.range.end);
                }
            }
            let main = by_volume.or(count.majority)?;
            let mut inside = named.iter().copied().filter(|&at| count.run_of(document, sections, at) == Some(main));
            let own = inside.next()?;
            inside.next().is_none().then_some(own)
        };
        let named = |locator: &str| -> Vec<usize> {
            let place = container_label(kind, locator);
            let (requested, label) = (section_alias(locator), self.requested_label(document, NodeKind::Section, locator));
            // (Named among the document's provisions, kept to the instrument's.)
            let named: Vec<usize> = match &place {
                Some(place) => names.placed(place),
                None => self.named_in(document, names, order, kind, &requested, &label),
            }.into_iter().filter(|&at| low <= at && at < high).map(|at| at - low).collect();
            if schedule_own && place.is_none() && named.len() > 1 {
                let own: Vec<usize> = named.iter().copied().filter(|&at| !scheduled(&document.nodes[sections[at]])).collect();
                // TEMP diagnostic (remove before landing; prints only with LEGALPDF_DEBUG_GAPS set).
                if std::env::var_os("LEGALPDF_DEBUG_GAPS").is_some() {
                    let text = self.text(document);
                    eprintln!("SCHEDULED titled {:?} own {}", titled.iter().map(|&(start, end)| (start, end, text.slice_utf16(start..start + 30).map(|s| s.replace('\n', "|")))).collect::<Vec<_>>(), own.len());
                    for &(start, _) in titled {
                        for node in document.nodes.iter().filter(|node| node.range.start == start && matches!(node.kind, NodeKind::Section | NodeKind::Heading)) {
                            eprintln!("    title node {} {:?} {}..{}", node.id, node.kind, node.range.start, node.range.end);
                        }
                    }
                    for &at in &named {
                        let node = &document.nodes[sections[at]];
                        eprintln!("    {} {}..{} scheduled {} parent {:?}", node.id, node.range.start, node.range.end, scheduled(node), node.parent_id);
                    }
                }
                if own.len() == 1 {
                    return own;
                }
            }
            if count_own && place.is_none() && named.len() > 1 {
                if let Some(own) = main_count(&named) {
                    return vec![own];
                }
            }
            named
        };
        let (mut first, mut last) = match end.filter(|end| ranges && !end.is_empty()) {
            Some(end) => (named(locator), named(end)),
            None => {
                let whole = named(locator);
                let dashed = || locator.char_indices().filter(|(_, c)| matches!(c, '-' | '\u{2013}')).find_map(|(at, dash)| {
                    let (first, last) = (named(locator[..at].trim()), named(locator[at + dash.len_utf8()..].trim()));
                    (!first.is_empty() && !last.is_empty()).then_some((first, last))
                });
                if whole.is_empty() && ranges { dashed().unwrap_or_default() } else { (whole.clone(), whole) }
            }
        };
        // Disambiguate TOC/Schedule vs Body when multiple sections share the same number.
        if first.len() > 1 {
            if let Some(own) = main_count(&first) {
                first = vec![own];
                if end.is_none() { last = vec![own]; }
            } else if end.is_none() {
                let non_sched: Vec<usize> = first.iter().copied().filter(|&at| !scheduled(&document.nodes[sections[at]])).collect();
                let pool = if non_sched.is_empty() { &first } else { &non_sched };
                if let Some(&best) = pool.iter().max_by_key(|&&at| {
                    let n = &document.nodes[sections[at]];
                    n.range.end.saturating_sub(n.range.start)
                }) {
                    first = vec![best];
                    last = vec![best];
                }
            }
        }
        if last.len() > 1 {
            if let Some(own) = main_count(&last) {
                last = vec![own];
            }
        }
        if first.len() > 1 || last.len() > 1 || first.first().zip(last.first()).is_some_and(|(first, last)| first > last) {
            let mut matches: Vec<usize> = Vec::new();
            for &at in first.iter().chain(&last) {
                if !matches.contains(&sections[at]) {
                    matches.push(sections[at]);
                }
            }
            return Provisions::Ambiguous(matches);
        }
        let (Some(&first), Some(&last)) = (first.first(), last.first()) else {
            // If a bilingual document's primary column missed a section, fall back to its parallel translation column.
            if end.is_none() {
                if let Some(index) = self.translated_provision(document, kind, locator, None) {
                    return Provisions::Found { order: vec![index], first: 0, last: 0 };
                }
                // If a parent section node was omitted while its direct children ("2(1)", "2(a)") are present, span them.
                if !locator.contains('(') && kind == "section" {
                    let wanted = section_alias(locator);
                    let prefix = format!("{wanted}(");
                    let child_positions: Vec<usize> = sections.iter().enumerate()
                        .filter(|(_, &idx)| document.nodes[idx].fragment().is_some_and(|f| section_alias(&f).starts_with(&prefix)))
                        .map(|(pos, _)| pos)
                        .collect();
                    if let (Some(&c_first), Some(&c_last)) = (child_positions.first(), child_positions.last()) {
                        let spanned: HashSet<&str> = sections[c_first..=c_last].iter().map(|&idx| document.nodes[idx].id.as_str()).collect();
                        let mut span: Vec<usize> = sections[c_first..=c_last].iter().copied()
                            .filter(|&idx| document.nodes[idx].parent_id.as_deref().is_none_or(|p| !spanned.contains(p)))
                            .collect();
                        if span.is_empty() { span.push(sections[c_first]); }
                        span.truncate(16);
                        let last = span.len() - 1;
                        return Provisions::Found { order: span, first: 0, last };
                    }
                    if let Some(idx) = self.fallback_section_node(document, locator, scope) {
                        return Provisions::Found { order: vec![idx], first: 0, last: 0 };
                    }
                }
            }
            return Provisions::NotFound;
        };
        if first == last {
            let win_start = first.saturating_sub(4);
            let win_end = (first + 4).min(sections.len() - 1);
            let rel = first - win_start;
            return Provisions::Found { order: sections[win_start..=win_end].to_vec(), first: rel, last: rel };
        }
        // A range's provisions are the outermost from its first through its last, each with what it holds.
        let spanned: HashSet<&str> = sections[first..=last].iter().map(|&index| document.nodes[index].id.as_str()).collect();
        let span: Vec<usize> = sections[first..=last].iter().copied()
            .filter(|&index| document.nodes[index].parent_id.as_deref().is_none_or(|parent| !spanned.contains(parent)))
            .collect();
        let last = span.len() - 1;
        Provisions::Found { order: span, first: 0, last }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use legal_structure_model::{Derivation, DocumentStructure, NodeKind, ScalarRange, StructureNode};

    #[test]
    fn instrument_scope_matches_charter_under_part_i_heading() {
        let parts = [
            ("CONSTITUTION ACT, 1867", NodeKind::Heading, None),
            ("8. The fixing of Salaries.", NodeKind::Section, Some("8")),
            ("CONSTITUTION ACT, 1982", NodeKind::Heading, None),
            ("PART I\nCanadian Charter of Rights and Freedoms", NodeKind::Heading, None),
            ("8 Everyone has the right to be secure against unreasonable search or seizure.", NodeKind::Section, Some("8")),
            ("PART II\nRights of the Aboriginal Peoples of Canada", NodeKind::Heading, None),
            ("35 Existing aboriginal and treaty rights.", NodeKind::Section, Some("35")),
        ];
        let mut text = String::new();
        let mut nodes = Vec::new();
        for (idx, &(part, kind, label)) in parts.iter().enumerate() {
            let start = text.encode_utf16().count();
            text.push_str(part);
            text.push('\n');
            let end = text.encode_utf16().count();
            let mut node = StructureNode::new(format!("n{idx}"), kind, ScalarRange { start, end }, "o", Derivation::Native, None);
            node.label = label.map(str::to_owned);
            nodes.push(node);
        }
        let mut doc = DocumentStructure::new("doc".into(), "test", text, "o");
        doc.nodes = nodes;
        let query = DocumentQuery::default();
        let Provisions::Found { order, first, last } = query.provisions(&doc, "section", "8", None, Some("Canadian Charter of Rights and Freedoms"), true) else {
            panic!("expected Charter s. 8 to resolve inside Part I");
        };
        assert_eq!(first, last);
        assert!(doc.nodes[order[first]].id == "n4", "got {}", doc.nodes[order[first]].id);
        assert!(matches!(query.provisions(&doc, "section", "35", None, Some("Canadian Charter of Rights and Freedoms"), true), Provisions::NotFound));
    }
}
