use std::collections::{BTreeMap, HashMap};

use crate::app::state::{Comparison, OpenWorkspace};
use crate::domain::review::{Anchor, FileLines, Side, file_lines};
use crate::domain::workspace::{CommitId, RepoPath};

use super::SentCodeState;

pub(in crate::app) enum Evidence {
    Unknown,
    Unchanged(u32),
    Changed,
}

impl Evidence {
    pub(super) fn state(&self) -> SentCodeState {
        match self {
            Self::Unknown => SentCodeState::Unknown,
            Self::Unchanged(_) => SentCodeState::Unchanged,
            Self::Changed => SentCodeState::Changed,
        }
    }
}

pub(in crate::app) struct SentDiff<'a> {
    open: &'a OpenWorkspace,
    base: &'a CommitId,
    shows_checkout: bool,
    files: BTreeMap<&'a RepoPath, usize>,
    indexed: HashMap<usize, IndexedFile<'a>>,
}

impl<'a> SentDiff<'a> {
    pub(in crate::app) fn new(open: &'a OpenWorkspace, checkout: &CommitId) -> Option<Self> {
        let diff = open.diff.ready()?;
        Some(Self {
            open,
            base: &diff.range.base,
            shows_checkout: &diff.range.head == checkout,
            files: diff
                .files
                .iter()
                .enumerate()
                .map(|(i, file)| (&file.path, i))
                .collect(),
            indexed: HashMap::new(),
        })
    }

    pub(super) fn reveals(&self, path: &RepoPath) -> bool {
        self.files
            .get(path)
            .is_some_and(|&file| self.open.rows.row_of_file(file).is_some())
    }

    pub(in crate::app) fn evidence(&mut self, anchor: &Anchor) -> Evidence {
        if !self.shows_checkout
            || (anchor.side == Side::Old
                && (self.open.comparison != Comparison::Task
                    || anchor.context_base.as_ref() != Some(self.base)))
            || anchor.start == 0
            || anchor.end.checked_sub(anchor.start).map(|len| len as usize)
                != Some(anchor.following_lines.len())
        {
            return Evidence::Unknown;
        }
        let Some(&index) = self.files.get(&anchor.path) else {
            return Evidence::Unknown;
        };
        self.indexed
            .entry(index)
            .or_insert_with(|| IndexedFile::new(file_lines(self.open.anchor_file(index))))
            .evidence(anchor)
    }
}

struct IndexedFile<'a> {
    lines: FileLines<'a>,
    old: HashMap<&'a str, Vec<u32>>,
    new: HashMap<&'a str, Vec<u32>>,
}

impl<'a> IndexedFile<'a> {
    fn new(lines: FileLines<'a>) -> Self {
        let locations = |side| {
            let mut locations: HashMap<_, Vec<_>> = HashMap::new();
            for (&number, &text) in lines.on(side) {
                locations.entry(text).or_default().push(number);
            }
            locations
        };
        Self {
            old: locations(Side::Old),
            new: locations(Side::New),
            lines,
        }
    }

    fn evidence(&self, anchor: &Anchor) -> Evidence {
        let lines = self.lines.on(anchor.side);
        let starts = match anchor.side {
            Side::Old => &self.old,
            Side::New => &self.new,
        };
        let matches = |start: u32| {
            anchor
                .following_lines
                .iter()
                .enumerate()
                .all(|(offset, text)| {
                    start
                        .checked_add(offset as u32 + 1)
                        .and_then(|line| lines.get(&line))
                        .is_some_and(|line| *line == text)
                })
        };
        if lines
            .get(&anchor.start)
            .is_some_and(|line| *line == anchor.excerpt)
            && matches(anchor.start)
        {
            return Evidence::Unchanged(anchor.start);
        }
        if let Some(nearest) = starts
            .get(anchor.excerpt.as_str())
            .into_iter()
            .flatten()
            .copied()
            .filter(|&start| matches(start))
            .min_by_key(|&start| start.abs_diff(anchor.start))
        {
            return Evidence::Unchanged(nearest);
        }
        let loaded = lines.range(anchor.start..=anchor.end).count();
        if loaded == anchor.following_lines.len() + 1 {
            Evidence::Changed
        } else {
            Evidence::Unknown
        }
    }
}
