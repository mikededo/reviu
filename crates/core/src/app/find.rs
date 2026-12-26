use std::collections::{BTreeMap, HashMap};
use std::ops::Range;
use std::sync::Arc;

use crate::app::context::ExpandedFile;
use crate::domain::diff::{Diff, FileDiff, Line, LineText};
use crate::domain::review::Side;
use crate::domain::workspace::RepoPath;

pub const FIND_LIMIT: usize = 10_000;
const CANCEL_INTERVAL: usize = 2048;

type LineNumber = (Side, u32);

pub(crate) fn address(line: &Line) -> Option<LineNumber> {
    line.new_no
        .map(|n| (Side::New, n))
        .or_else(|| line.old_no.map(|n| (Side::Old, n)))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FindStart {
    First,
    File(usize),
    Line(usize, Side, u32),
    AfterFile(usize),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FindSource {
    pub(crate) diff: Arc<Diff>,
    pub(crate) order: Arc<[usize]>,
    pub(crate) expanded: Arc<BTreeMap<usize, ExpandedFile>>,
    pub(crate) start: FindStart,
    pub(crate) anchor: Option<FindAnchor>,
}

impl FindSource {
    fn file(&self, index: usize) -> &FileDiff {
        self.expanded
            .get(&index)
            .map_or(&self.diff.files[index], |file| &file.file)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FindMatch {
    pub path: Arc<RepoPath>,
    pub side: Side,
    pub number: u32,
    pub start: usize,
    pub end: usize,
    pub(crate) file: usize,
    pub(crate) offset: (usize, usize),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FindAnchor {
    pub hit: FindMatch,
    pub text: LineText,
}

impl FindMatch {
    pub(crate) fn anchor(
        &self,
        diff: &Diff,
        expanded: &BTreeMap<usize, ExpandedFile>,
    ) -> FindAnchor {
        let file = expanded
            .get(&self.file)
            .map_or(&diff.files[self.file], |file| &file.file);
        let (hunk, line) = self.offset;
        FindAnchor {
            hit: self.clone(),
            text: file.hunks[hunk].lines[line].text.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FindOutcome {
    pub matches: Vec<FindMatch>,
    pub capped: bool,
    pub current: Option<usize>,
    lines: HashMap<Arc<RepoPath>, HashMap<LineNumber, Range<usize>>>,
}

impl FindOutcome {
    pub(crate) fn on_line(&self, path: &RepoPath, line: &Line) -> Option<Range<usize>> {
        self.lines.get(path)?.get(&address(line)?).cloned()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FindState {
    pub query: String,
    pub request: u64,
    pub result: Option<Arc<FindOutcome>>,
    pub current: Option<usize>,
    pub(crate) anchor: Option<FindAnchor>,
    pub(crate) jump: Option<(u64, FindMatch)>,
    pub pending: bool,
    pub(crate) typing: bool,
    pub(crate) shown: bool,
    pub focus_token: u64,
    pub select_all: bool,
}

impl FindState {
    pub fn current_match(&self) -> Option<(usize, &FindMatch)> {
        let index = self.current?;
        Some((index, self.result.as_ref()?.matches.get(index)?))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FindMark {
    pub start: usize,
    pub end: usize,
    pub current: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FindRowMarks {
    pub unified: Vec<FindMark>,
    pub left: Vec<FindMark>,
    pub right: Vec<FindMark>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FindMsg {
    Open,
    Close,
    Query(String),
    Next,
    Prev,
}

struct Pattern {
    text: String,
    sensitive: bool,
}

#[derive(Default)]
struct FoldedLine {
    text: String,
    units: Vec<(usize, usize, usize)>,
}

impl Pattern {
    fn new(query: &str) -> Self {
        let sensitive = query.chars().any(char::is_uppercase);
        let text = if sensitive {
            query.to_owned()
        } else {
            query.chars().flat_map(char::to_lowercase).collect()
        };
        Self { text, sensitive }
    }

    fn visit(
        &self,
        text: &str,
        folded: &mut FoldedLine,
        mut emit: impl FnMut(usize, usize) -> bool,
    ) {
        if self.text.is_empty() || self.text.len() > text.len() && text.is_ascii() {
            return;
        }
        if self.sensitive {
            for (start, found) in text.match_indices(&self.text) {
                if !emit(start, start + found.len()) {
                    break;
                }
            }
        } else if text.is_ascii() {
            let needle = self.text.as_bytes();
            if !needle.is_ascii() {
                return;
            }
            let mut from = 0;
            while let Some(bytes) = text.as_bytes().get(from..from + needle.len()) {
                if bytes.eq_ignore_ascii_case(needle) {
                    if !emit(from, from + needle.len()) {
                        break;
                    }
                    from += needle.len();
                } else {
                    from += 1;
                }
            }
        } else {
            folded.text.clear();
            folded.units.clear();
            for (start, ch) in text.char_indices() {
                folded.text.extend(ch.to_lowercase());
                folded
                    .units
                    .push((folded.text.len(), start, start + ch.len_utf8()));
            }
            let mut from = 0;
            while let Some(at) = folded.text[from..].find(&self.text) {
                let start = from + at;
                let a = folded.units.partition_point(|unit| unit.0 <= start);
                let b = folded
                    .units
                    .partition_point(|unit| unit.0 < start + self.text.len());
                let (next, _, end) = folded.units[b];
                if !emit(folded.units[a].1, end) {
                    break;
                }
                // The rest of the same source character cannot start another match.
                from = next;
            }
        }
    }
}

pub fn line_matches(text: &str, query: &str) -> Vec<Range<usize>> {
    let mut found = Vec::new();
    Pattern::new(query).visit(text, &mut FoldedLine::default(), |start, end| {
        found.push(start..end);
        true
    });
    found
}

pub fn search(source: &FindSource, query: &str) -> FindOutcome {
    search_until_cancelled(source, query, || false).unwrap_or_default()
}

pub fn search_until_cancelled(
    source: &FindSource,
    query: &str,
    cancelled: impl Fn() -> bool,
) -> Option<FindOutcome> {
    let pattern = Pattern::new(query);
    let mut buffer = FoldedLine::default();
    let mut outcome = FindOutcome::default();
    let mut passed = matches!(source.start, FindStart::First);
    let mut preferred = None;
    'files: for &file in source.order.iter() {
        if cancelled() {
            return None;
        }
        let data = source.file(file);
        let path = Arc::new(data.path.clone());
        let mut lines = HashMap::new();
        passed |= source.start == FindStart::File(file);
        for (hunk, patch) in data.hunks.iter().enumerate() {
            for (offset, line) in patch.lines.iter().enumerate() {
                if offset.is_multiple_of(CANCEL_INTERVAL) && cancelled() {
                    return None;
                }
                if let FindStart::Line(target, side, number) = source.start
                    && file == target
                {
                    let here = match side {
                        Side::Old => line.old_no,
                        Side::New => line.new_no,
                    };
                    passed |= here.is_some_and(|here| here >= number);
                }
                let Some((side, number)) = address(line) else {
                    continue;
                };
                let text = line.text.as_str();
                let first = outcome.matches.len();
                pattern.visit(text, &mut buffer, |start, end| {
                    let index = outcome.matches.len();
                    if passed {
                        outcome.current.get_or_insert(index);
                    }
                    if let Some(anchor) = &source.anchor
                        && anchor.hit.side == side
                        && anchor.hit.path == path
                        && anchor.text == line.text
                    {
                        let score = (
                            anchor.hit.number.abs_diff(number),
                            anchor.hit.start.abs_diff(start),
                        );
                        if preferred.is_none_or(|(best, _)| score < best) {
                            preferred = Some((score, index));
                        }
                    }
                    outcome.matches.push(FindMatch {
                        path: path.clone(),
                        side,
                        number,
                        start,
                        end,
                        file,
                        offset: (hunk, offset),
                    });
                    outcome.matches.len() < FIND_LIMIT
                });
                if first != outcome.matches.len() {
                    lines.insert((side, number), first..outcome.matches.len());
                    if outcome.matches.len() == FIND_LIMIT {
                        outcome.capped = true;
                        outcome.lines.insert(path, lines);
                        break 'files;
                    }
                }
            }
        }
        if !lines.is_empty() {
            outcome.lines.insert(path, lines);
        }
        passed |= matches!(source.start, FindStart::Line(target, ..) | FindStart::AfterFile(target) if target == file);
    }
    outcome.current = preferred
        .map(|(_, index)| index)
        .or(outcome.current)
        .or_else(|| (!outcome.matches.is_empty()).then_some(0));
    (!cancelled()).then_some(outcome)
}
