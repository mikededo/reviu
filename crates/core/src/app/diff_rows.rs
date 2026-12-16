use crate::app::context::{self, ExpandedFile};
use crate::app::file_tree::file_display_order;
use std::collections::{BTreeMap, BTreeSet};

use serde::Serialize;

use crate::domain::diff::{Diff, FileDiff, FileStatus, Line, LineKind};
use crate::domain::settings::DiffLayout;
use crate::domain::workspace::RepoPath;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Row {
    FileHeader {
        file: usize,
    },
    Tail {
        file: usize,
    },
    HunkHeader {
        file: usize,
        hunk: usize,
    },
    Line {
        file: usize,
        hunk: usize,
        line: usize,
    },
    SplitLine {
        file: usize,
        hunk: usize,
        left: Option<usize>,
        right: Option<usize>,
    },
    Note {
        file: usize,
        note: FileNote,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FileNote {
    Binary,
    ModeOnly,
    RenamedOnly,
    Empty,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffRows {
    pub rows: Vec<Row>,
    pub file_starts: Vec<usize>,
    file_indices: Vec<usize>,
    pub expanded: BTreeMap<usize, ExpandedFile>,
}

impl DiffRows {
    pub fn empty() -> DiffRows {
        DiffRows {
            rows: Vec::new(),
            file_starts: Vec::new(),
            file_indices: Vec::new(),
            expanded: BTreeMap::new(),
        }
    }

    pub fn build(diff: &Diff, layout: DiffLayout, collapsed: &BTreeSet<RepoPath>) -> DiffRows {
        Self::build_filtered(diff, layout, collapsed, |_| true)
    }

    pub fn build_filtered(
        diff: &Diff,
        layout: DiffLayout,
        collapsed: &BTreeSet<RepoPath>,
        visible: impl Fn(&FileDiff) -> bool,
    ) -> DiffRows {
        Self::with_context(diff, layout, collapsed, visible, BTreeMap::new())
    }

    pub fn file<'a>(&'a self, diff: &'a Diff, index: usize) -> Option<&'a FileDiff> {
        self.expanded
            .get(&index)
            .map(|expanded| expanded.file.as_ref())
            .or_else(|| diff.files.get(index))
    }

    pub(crate) fn with_context(
        diff: &Diff,
        layout: DiffLayout,
        collapsed: &BTreeSet<RepoPath>,
        visible: impl Fn(&FileDiff) -> bool,
        expanded: BTreeMap<usize, ExpandedFile>,
    ) -> DiffRows {
        let mut rows = Vec::new();
        let mut file_starts = Vec::with_capacity(diff.files.len());
        let mut file_indices = Vec::with_capacity(diff.files.len());
        let order = file_display_order(diff, &visible);
        for file_index in order {
            let Some(file) = diff.files.get(file_index) else {
                continue;
            };
            file_starts.push(rows.len());
            file_indices.push(file_index);
            rows.push(Row::FileHeader { file: file_index });
            if collapsed.contains(&file.path) {
                continue;
            }
            if file.hunks.is_empty() {
                rows.push(Row::Note {
                    file: file_index,
                    note: file_note(file),
                });
                continue;
            }
            let projection = expanded.get(&file_index);
            let file = projection.map_or(file, |entry| entry.file.as_ref());
            for (hunk_index, hunk) in file.hunks.iter().enumerate() {
                rows.push(Row::HunkHeader {
                    file: file_index,
                    hunk: hunk_index,
                });
                match layout {
                    DiffLayout::Unified => {
                        for line_index in 0..hunk.lines.len() {
                            rows.push(Row::Line {
                                file: file_index,
                                hunk: hunk_index,
                                line: line_index,
                            });
                        }
                    }
                    DiffLayout::Split => {
                        push_split_rows(&mut rows, file_index, hunk_index, &hunk.lines);
                    }
                }
            }
            if context::tail(file, projection.map(|entry| entry.total)) {
                rows.push(Row::Tail { file: file_index });
            }
        }
        DiffRows {
            expanded,
            rows,
            file_starts,
            file_indices,
        }
    }

    pub fn file_at(&self, row: usize) -> Option<usize> {
        if row >= self.rows.len() {
            return None;
        }
        let position = self
            .file_starts
            .partition_point(|&start| start <= row)
            .checked_sub(1)?;
        self.file_indices.get(position).copied()
    }

    pub fn row_of_file(&self, file: usize) -> Option<usize> {
        let position = self.position_of(file)?;
        self.file_starts.get(position).copied()
    }

    fn position_of(&self, file: usize) -> Option<usize> {
        self.file_indices.iter().position(|&index| index == file)
    }

    /// Keep a reader in the same file when a working-copy edit adds or
    /// removes earlier files. A shorter file must not spill into its neighbor.
    pub fn row_after_refresh(
        &self,
        before: &Self,
        previous: &Diff,
        current: &Diff,
        row: usize,
    ) -> Option<usize> {
        let (path, local) = before.reading_anchor(previous, row)?;
        self.row_for_anchor(current, &path, local)
    }

    pub fn reading_anchor(&self, diff: &Diff, row: usize) -> Option<(RepoPath, usize)> {
        let index = self.file_at(row)?;
        Some((
            diff.files.get(index)?.path.clone(),
            row.checked_sub(self.row_of_file(index)?)?,
        ))
    }

    pub fn row_for_anchor(&self, current: &Diff, path: &RepoPath, local: usize) -> Option<usize> {
        let index = current.files.iter().position(|file| &file.path == path)?;
        let start = self.row_of_file(index)?;
        let end = self
            .next_file(index)
            .and_then(|next| self.row_of_file(next))
            .unwrap_or(self.rows.len());
        Some((start + local).min(end.checked_sub(1)?))
    }

    /// Translate a reading position across a context expansion of the same patch.
    /// Each revealed context line adds one row in either layout. A tail control
    /// can also disappear, so use the new file start for later files.
    pub fn row_after_context(&self, before: &Self, diff: &Diff, row: usize) -> Option<usize> {
        let file = before.file_at(row)?;
        let local = row.checked_sub(before.row_of_file(file)?)?;
        let start = self.row_of_file(file)?;
        let old = before.file(diff, file)?;
        let new = self.file(diff, file)?;
        let (hunk, inside) = match *before.rows.get(row)? {
            Row::Line { hunk, .. } | Row::SplitLine { hunk, .. } => (hunk, true),
            Row::HunkHeader { hunk, .. } => (hunk, false),
            // The first appended line takes the place of the tail control.
            // Count insertions before the last hunk, but not its new suffix.
            Row::Tail { .. } => (old.hunks.len().checked_sub(1)?, true),
            Row::Note { .. } | Row::FileHeader { .. } => return Some(start + local),
        };
        let mut shifted = start + local;
        for (a, b) in old.hunks.iter().zip(&new.hunks).take(hunk) {
            shifted += b.lines.len().checked_sub(a.lines.len())?;
        }
        if inside {
            let gap = context::gap_before(old, hunk).unwrap_or_default();
            shifted +=
                gap.checked_sub(context::gap_before(new, hunk).unwrap_or_default())? as usize;
        }
        Some(shifted.min(self.rows.len().checked_sub(1)?))
    }

    pub fn next_file(&self, file: usize) -> Option<usize> {
        let position = self.position_of(file)?;
        self.file_indices.get(position + 1).copied()
    }

    pub fn prev_file(&self, file: usize) -> Option<usize> {
        let position = self.position_of(file)?;
        position
            .checked_sub(1)
            .and_then(|position| self.file_indices.get(position).copied())
    }

    pub fn next_change(&self, diff: &Diff, from_row: usize) -> Option<usize> {
        let start = from_row.saturating_add(1);
        (start..self.rows.len()).find(|&row| self.is_change_start(diff, row))
    }

    pub fn prev_change(&self, diff: &Diff, from_row: usize) -> Option<usize> {
        let end = from_row.min(self.rows.len());
        (0..end).rev().find(|&row| self.is_change_start(diff, row))
    }

    fn is_change_start(&self, diff: &Diff, row: usize) -> bool {
        row_is_change(self, diff, &self.rows[row])
            && (row == 0 || !row_is_change(self, diff, &self.rows[row - 1]))
    }
}

fn file_note(file: &FileDiff) -> FileNote {
    if file.binary {
        return FileNote::Binary;
    }
    match file.status {
        FileStatus::Renamed | FileStatus::Copied => FileNote::RenamedOnly,
        FileStatus::Added | FileStatus::Deleted => FileNote::Empty,
        FileStatus::Modified => FileNote::ModeOnly,
    }
}

fn push_split_rows(rows: &mut Vec<Row>, file: usize, hunk: usize, lines: &[Line]) {
    let mut index = 0;
    while index < lines.len() {
        match lines[index].kind {
            LineKind::Context => {
                rows.push(Row::SplitLine {
                    file,
                    hunk,
                    left: Some(index),
                    right: Some(index),
                });
                index += 1;
            }
            LineKind::Removed => {
                let removed_start = index;
                while index < lines.len() && lines[index].kind == LineKind::Removed {
                    index += 1;
                }
                let removed_end = index;
                let added_start = index;
                while index < lines.len() && lines[index].kind == LineKind::Added {
                    index += 1;
                }
                let added_end = index;
                let removed_len = removed_end - removed_start;
                let added_len = added_end - added_start;
                for offset in 0..removed_len.max(added_len) {
                    let left = (offset < removed_len).then_some(removed_start + offset);
                    let right = (offset < added_len).then_some(added_start + offset);
                    rows.push(Row::SplitLine {
                        file,
                        hunk,
                        left,
                        right,
                    });
                }
            }
            LineKind::Added => {
                rows.push(Row::SplitLine {
                    file,
                    hunk,
                    left: None,
                    right: Some(index),
                });
                index += 1;
            }
        }
    }
}

fn row_is_change(rows: &DiffRows, diff: &Diff, row: &Row) -> bool {
    match row {
        Row::Line { file, hunk, line } => rows
            .file(diff, *file)
            .and_then(|file| file.hunks.get(*hunk))
            .and_then(|hunk| hunk.lines.get(*line))
            .is_some_and(is_changed),
        Row::SplitLine {
            file,
            hunk,
            left,
            right,
        } => {
            let Some(lines) = rows
                .file(diff, *file)
                .and_then(|file| file.hunks.get(*hunk))
                .map(|hunk| hunk.lines.as_slice())
            else {
                return false;
            };
            left.iter()
                .chain(right.iter())
                .filter_map(|&index| lines.get(index))
                .any(is_changed)
        }
        Row::Tail { .. } | Row::FileHeader { .. } | Row::HunkHeader { .. } | Row::Note { .. } => {
            false
        }
    }
}

fn is_changed(line: &Line) -> bool {
    !matches!(line.kind, LineKind::Context)
}
