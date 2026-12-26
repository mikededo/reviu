use crate::app::context::{self, ExpandedFile};
use crate::app::file_tree::file_display_order;
use crate::app::test_outline::{Body, Key, Outline, Outlines, Session, TestSort};
use crate::domain::review::{Comment, Side};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use serde::Serialize;

use crate::domain::diff::{Diff, FileDiff, FileStatus, Line, LineKind};
use crate::domain::settings::{DiffLayout, TestBody};
use crate::domain::workspace::{DiffRange, RepoPath, Workspace};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Row {
    TestHeader {
        file: usize,
        sort: TestSort,
    },
    Test {
        file: usize,
        index: usize,
        open: bool,
    },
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
    TestGap {
        file: usize,
        hunk: usize,
        start: usize,
        end: usize,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FileNote {
    Binary,
    ModeOnly,
    RenamedOnly,
    Empty,
    /// Held back for its size until the reader asks for it.
    Large {
        lines: u32,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct RowChunk {
    // Runs are contiguous: the next start (or index length) is the end.
    start: usize,
    kind: RowKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RowKind {
    TestHeader {
        file: usize,
        sort: TestSort,
    },
    Test {
        file: usize,
        index: usize,
        open: bool,
    },
    FileHeader {
        file: usize,
    },
    Note {
        file: usize,
        note: FileNote,
    },
    Tail {
        file: usize,
    },
    HunkHeader {
        file: usize,
        hunk: usize,
    },
    TestGap {
        file: usize,
        hunk: usize,
        start: usize,
        end: usize,
    },
    Unified {
        file: usize,
        hunk: usize,
        start: usize,
    },
    Paired {
        file: usize,
        hunk: usize,
        left: usize,
        right: usize,
    },
    Removed {
        file: usize,
        hunk: usize,
        start: usize,
    },
    Added {
        file: usize,
        hunk: usize,
        start: usize,
    },
}

impl RowChunk {
    fn row(&self, offset: usize) -> Row {
        match self.kind {
            RowKind::TestHeader { file, sort } => Row::TestHeader { file, sort },
            RowKind::Test { file, index, open } => Row::Test { file, index, open },
            RowKind::FileHeader { file } => Row::FileHeader { file },
            RowKind::Note { file, note } => Row::Note { file, note },
            RowKind::Tail { file } => Row::Tail { file },
            RowKind::HunkHeader { file, hunk } => Row::HunkHeader { file, hunk },
            RowKind::TestGap {
                file,
                hunk,
                start,
                end,
            } => Row::TestGap {
                file,
                hunk,
                start,
                end,
            },
            RowKind::Unified { file, hunk, start } => Row::Line {
                file,
                hunk,
                line: start + offset,
            },
            RowKind::Paired {
                file,
                hunk,
                left,
                right,
            } => Row::SplitLine {
                file,
                hunk,
                left: Some(left + offset),
                right: Some(right + offset),
            },
            RowKind::Removed { file, hunk, start } => Row::SplitLine {
                file,
                hunk,
                left: Some(start + offset),
                right: None,
            },
            RowKind::Added { file, hunk, start } => Row::SplitLine {
                file,
                hunk,
                left: None,
                right: Some(start + offset),
            },
        }
    }
}

#[derive(Debug)]
pub struct RowIndex {
    len: usize,
    chunks: Vec<RowChunk>,
    hint: AtomicUsize,
}

impl Clone for RowIndex {
    fn clone(&self) -> Self {
        Self {
            len: self.len,
            chunks: self.chunks.clone(),
            hint: AtomicUsize::new(self.hint.load(Ordering::Relaxed)),
        }
    }
}

impl PartialEq for RowIndex {
    fn eq(&self, other: &Self) -> bool {
        self.len == other.len && self.chunks == other.chunks
    }
}

impl Eq for RowIndex {}

impl RowIndex {
    fn empty() -> RowIndex {
        RowIndex {
            len: 0,
            chunks: Vec::new(),
            hint: AtomicUsize::new(0),
        }
    }

    fn push(&mut self, rows: usize, kind: RowKind) {
        if rows == 0 {
            return;
        }
        let start = self.len;
        self.chunks.push(RowChunk { start, kind });
        self.len += rows;
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn get(&self, row: usize) -> Option<Row> {
        if row >= self.len {
            return None;
        }
        let hint = self.hint.load(Ordering::Relaxed);
        if let Some(chunk) = self.chunk_of(hint, row) {
            return Some(chunk.row(row - chunk.start));
        }
        let next = hint.saturating_add(1);
        if let Some(chunk) = self.chunk_of(next, row) {
            self.hint.store(next, Ordering::Relaxed);
            return Some(chunk.row(row - chunk.start));
        }
        let position = self.chunk_at(row)?;
        self.hint.store(position, Ordering::Relaxed);
        let chunk = self.chunks.get(position)?;
        Some(chunk.row(row - chunk.start))
    }

    fn chunk_of(&self, position: usize, row: usize) -> Option<RowChunk> {
        let chunk = *self.chunks.get(position)?;
        let end = self
            .chunks
            .get(position + 1)
            .map_or(self.len, |next| next.start);
        (row >= chunk.start && row < end).then_some(chunk)
    }

    pub(crate) fn crosses_test_gap(&self, start: usize, end: usize) -> bool {
        let first = self.chunk_at(start.min(end));
        let last = self.chunk_at(start.max(end));
        first.zip(last).is_some_and(|(first, last)| {
            self.chunks[first..last]
                .iter()
                .any(|chunk| matches!(chunk.kind, RowKind::TestGap { .. }))
        })
    }

    pub fn iter(&self) -> RowIndexIter<'_> {
        self.iter_from(0)
    }

    fn iter_from(&self, start: usize) -> RowIndexIter<'_> {
        let row = start.min(self.len);
        let chunk = if row < self.len {
            self.chunk_at(row).unwrap_or(self.chunks.len())
        } else {
            self.chunks.len()
        };
        RowIndexIter {
            index: self,
            row,
            end: self.len,
            chunk,
        }
    }

    fn iter_rev(&self, end: usize) -> RowIndexRevIter<'_> {
        let end = end.min(self.len);
        let chunk = if end == 0 {
            self.chunks.len()
        } else {
            self.chunk_at(end - 1).unwrap_or(self.chunks.len())
        };
        RowIndexRevIter {
            index: self,
            row: end,
            chunk,
        }
    }

    fn chunk_at(&self, row: usize) -> Option<usize> {
        if row >= self.len {
            return None;
        }
        self.chunks
            .partition_point(|chunk| chunk.start <= row)
            .checked_sub(1)
    }
}

pub struct RowIndexIter<'a> {
    index: &'a RowIndex,
    row: usize,
    end: usize,
    chunk: usize,
}

impl Iterator for RowIndexIter<'_> {
    type Item = Row;

    fn next(&mut self) -> Option<Row> {
        if self.row >= self.end {
            return None;
        }
        if self
            .index
            .chunks
            .get(self.chunk + 1)
            .is_some_and(|next| next.start == self.row)
        {
            self.chunk += 1;
        }
        let chunk = self.index.chunks.get(self.chunk)?;
        let offset = self.row - chunk.start;
        self.row += 1;
        Some(chunk.row(offset))
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        let remaining = self.end.saturating_sub(self.row);
        (remaining, Some(remaining))
    }
}

impl ExactSizeIterator for RowIndexIter<'_> {}

impl<'a> IntoIterator for &'a RowIndex {
    type Item = Row;
    type IntoIter = RowIndexIter<'a>;

    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

struct RowIndexRevIter<'a> {
    index: &'a RowIndex,
    row: usize,
    chunk: usize,
}

impl Iterator for RowIndexRevIter<'_> {
    type Item = Row;

    fn next(&mut self) -> Option<Row> {
        if self.row == 0 {
            return None;
        }
        self.row -= 1;
        loop {
            let chunk = self.index.chunks.get(self.chunk)?;
            if self.row < chunk.start {
                if self.chunk == 0 {
                    return None;
                }
                self.chunk -= 1;
                continue;
            }
            return Some(chunk.row(self.row - chunk.start));
        }
    }

    fn size_hint(&self) -> (usize, Option<usize>) {
        (self.row, Some(self.row))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RowRestore {
    pub row: usize,
    pub keep_inset: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffRows {
    waiting: BTreeSet<usize>,
    pub(crate) outlines: BTreeMap<usize, Arc<Outline>>,
    pub rows: RowIndex,
    pub file_starts: Vec<usize>,
    file_indices: Vec<usize>,
    pub expanded: BTreeMap<usize, ExpandedFile>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComposerLines {
    pub range: DiffRange,
    pub path: RepoPath,
    pub side: Side,
    pub lines: std::ops::RangeInclusive<u32>,
}

impl ComposerLines {
    fn contains(&self, line: &Line) -> bool {
        let number = match self.side {
            Side::Old => line.old_no,
            Side::New => line.new_no,
        };
        number.is_some_and(|number| self.lines.contains(&number))
    }
}

pub(crate) struct OutlineView<'a> {
    pub workspace: &'a Workspace,
    pub outlines: &'a mut Outlines,
    pub session: &'a Session,
    pub drafts: &'a [Comment],
    pub test_body: TestBody,
    pub composer: Option<&'a ComposerLines>,
}

impl OutlineView<'_> {
    fn push_tests(
        &self,
        rows: &mut RowIndex,
        layout: DiffLayout,
        file_index: usize,
        parsed: &Arc<Outline>,
    ) -> Arc<Outline> {
        let (outline, drafts, targeted) = parsed.with_drafts(self.drafts);
        let sort = self.session.sort;
        rows.push(
            1,
            RowKind::TestHeader {
                file: file_index,
                sort,
            },
        );
        for index in outline.order(sort, &drafts) {
            let draft = drafts[index];
            let key = outline.identity(self.workspace, index);
            let open = self.session.open.get(&key).copied().unwrap_or(draft);
            rows.push(
                1,
                RowKind::Test {
                    file: file_index,
                    index,
                    open,
                },
            );
            if open {
                for hunk in outline.hunks(index) {
                    if self.test_body == TestBody::Changes && outline.tests[index].key.is_some() {
                        self.push_test_changes(rows, layout, file_index, hunk, &outline, &targeted);
                    } else {
                        push_lines(
                            rows,
                            layout,
                            file_index,
                            hunk,
                            &outline.source.hunks[hunk].lines,
                            0,
                        );
                    }
                }
            }
        }

        outline
    }

    fn push_test_changes(
        &self,
        rows: &mut RowIndex,
        layout: DiffLayout,
        file: usize,
        hunk: usize,
        outline: &Outline,
        targeted: &[bool],
    ) {
        const CONTEXT: usize = 3;
        let lines = &outline.source.hunks[hunk].lines;
        let composer = self
            .composer
            .filter(|target| target.path == outline.source.path);
        let mut visible = vec![false; lines.len()];
        for (index, line) in lines.iter().enumerate() {
            if is_changed(line) || targeted.get(outline.source_index(hunk, index)) == Some(&true) {
                visible[index.saturating_sub(CONTEXT)..(index + CONTEXT + 1).min(lines.len())]
                    .fill(true);
            } else if composer.is_some_and(|target| target.contains(line)) {
                visible[index] = true;
            }
        }
        if let Some(spans) = self.outlines.revealed.get(&(file, hunk)) {
            for span in spans {
                visible[span.clone()].fill(true);
            }
        }
        let mut start = 0;
        for run in visible.chunk_by(|a, b| a == b) {
            let end = start + run.len();
            if run[0] {
                push_lines(rows, layout, file, hunk, &lines[start..end], start);
            } else {
                rows.push(
                    1,
                    RowKind::TestGap {
                        file,
                        hunk,
                        start,
                        end,
                    },
                );
            }
            start = end;
        }
    }
}

impl DiffRows {
    pub(crate) fn rebuild_outline(
        &mut self,
        file: usize,
        layout: DiffLayout,
        view: &OutlineView<'_>,
    ) {
        let Some(Some(parsed)) = view.outlines.loaded.get(&file) else {
            return;
        };
        let Some(position) = self.position_of(file) else {
            return;
        };
        let start = self.file_starts[position] + 1;
        let end = self
            .file_starts
            .get(position + 1)
            .copied()
            .unwrap_or(self.rows.len());
        let mut body = RowIndex::empty();
        let outline = view.push_tests(&mut body, layout, file, parsed);
        self.outlines.insert(file, outline);
        let chunks = &mut self.rows.chunks;
        let first = chunks.partition_point(|c| c.start < start);
        let after = chunks.partition_point(|c| c.start < end);
        let shift = |offset: usize| offset - end + start + body.len;
        for chunk in &mut chunks[after..] {
            chunk.start = shift(chunk.start);
        }
        for offset in &mut self.file_starts[position + 1..] {
            *offset = shift(*offset);
        }
        self.rows.len = shift(self.rows.len);
        for chunk in &mut body.chunks {
            chunk.start += start;
        }
        chunks.splice(first..after, body.chunks);
        self.rows.hint.store(0, Ordering::Relaxed);
    }

    pub fn empty() -> DiffRows {
        DiffRows {
            waiting: BTreeSet::new(),
            outlines: BTreeMap::new(),
            rows: RowIndex::empty(),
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
        Self::with_context(
            diff,
            layout,
            collapsed,
            visible,
            |_| false,
            BTreeMap::new(),
            None,
        )
    }

    pub fn file<'a>(&'a self, diff: &'a Diff, index: usize) -> Option<&'a FileDiff> {
        self.outlines
            .get(&index)
            .map(|outline| outline.source.as_ref())
            .or_else(|| {
                self.expanded
                    .get(&index)
                    .map(|expanded| expanded.file.as_ref())
            })
            .or_else(|| diff.files.get(index))
    }

    /// Whole-file syntax and row identity use verified offsets, not the
    /// transient runs shown under the outside section.
    pub fn source_row(&self, row: Row) -> Row {
        match row {
            Row::Line { file, hunk, line } if self.outlines.contains_key(&file) => Row::Line {
                file,
                hunk: 0,
                line: self.outlines[&file].source_index(hunk, line),
            },
            Row::SplitLine {
                file,
                hunk,
                left,
                right,
            } if self.outlines.contains_key(&file) => {
                let index = |line| self.outlines[&file].source_index(hunk, line);
                Row::SplitLine {
                    file,
                    hunk: 0,
                    left: left.map(index),
                    right: right.map(index),
                }
            }
            _ => row,
        }
    }

    pub fn projection(&self, index: usize) -> Option<&ExpandedFile> {
        self.outlines
            .get(&index)
            .map(|outline| &outline.verified)
            .or_else(|| self.expanded.get(&index))
    }

    pub fn projection_keys(&self) -> impl Iterator<Item = (usize, u64)> + '_ {
        self.expanded
            .keys()
            .filter(|index| !self.outlines.contains_key(index))
            .chain(self.outlines.keys())
            .filter_map(|&index| Some((index, self.projection(index)?.syntax_key)))
    }

    pub(crate) fn with_context(
        diff: &Diff,
        layout: DiffLayout,
        collapsed: &BTreeSet<RepoPath>,
        visible: impl Fn(&FileDiff) -> bool,
        held: impl Fn(&FileDiff) -> bool,
        expanded: BTreeMap<usize, ExpandedFile>,
        mut view: Option<OutlineView<'_>>,
    ) -> DiffRows {
        let mut outlines = BTreeMap::new();
        let mut waiting = BTreeSet::new();
        let mut rows = RowIndex::empty();
        let mut file_starts = Vec::with_capacity(diff.files.len());
        let mut file_indices = Vec::with_capacity(diff.files.len());
        let order = file_display_order(diff, &visible);
        for file_index in order {
            let Some(file) = diff.files.get(file_index) else {
                continue;
            };
            file_starts.push(rows.len());
            file_indices.push(file_index);
            rows.push(1, RowKind::FileHeader { file: file_index });
            if collapsed.contains(&file.path) {
                continue;
            }
            if held(file) {
                rows.push(
                    1,
                    RowKind::Note {
                        file: file_index,
                        note: FileNote::Large {
                            lines: changed_lines(file),
                        },
                    },
                );
                continue;
            }
            if file.hunks.is_empty() {
                rows.push(
                    1,
                    RowKind::Note {
                        file: file_index,
                        note: file_note(file),
                    },
                );
                continue;
            }
            let projection = expanded.get(&file_index);
            if let Some(view) = view.as_mut() {
                match view.outlines.body(file_index, file) {
                    Body::Waiting => {
                        waiting.insert(file_index);
                        continue;
                    }
                    Body::Normal => {}
                    Body::Tests(outline) => {
                        let outline = view.push_tests(&mut rows, layout, file_index, &outline);
                        outlines.insert(file_index, outline);
                        continue;
                    }
                }
            }
            let file = projection.map_or(file, |entry| entry.file.as_ref());
            for (hunk_index, hunk) in file.hunks.iter().enumerate() {
                rows.push(
                    1,
                    RowKind::HunkHeader {
                        file: file_index,
                        hunk: hunk_index,
                    },
                );
                push_lines(&mut rows, layout, file_index, hunk_index, &hunk.lines, 0);
            }
            if context::tail(file, projection.map(|entry| entry.total)) {
                rows.push(1, RowKind::Tail { file: file_index });
            }
        }
        rows.chunks.shrink_to_fit();
        DiffRows {
            waiting,
            outlines,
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

    /// Keep the reader on the same row when the same patch is projected
    /// again (collapse, expand, layout or visibility changes). A row that is
    /// gone falls back to its section or file header without the old row's inset.
    pub fn restore_after_rebuild(
        &self,
        before: &Self,
        diff: &Diff,
        row: usize,
    ) -> Option<RowRestore> {
        let old = before.rows.get(row)?;
        let file = before.file_at(row)?;
        if self.outlines.contains_key(&file) || before.outlines.contains_key(&file) {
            let start = self.row_of_file(file)?;
            if matches!(old, Row::TestHeader { .. }) && self.outlines.contains_key(&file) {
                return Some(RowRestore {
                    row: start + 1,
                    keep_inset: true,
                });
            }
            if let Some(mapped) = before
                .source_anchor(diff, row)
                .and_then(|anchor| self.locate(diff, &anchor))
            {
                return Some(RowRestore {
                    row: mapped,
                    keep_inset: matches!(old, Row::TestGap { .. })
                        == matches!(self.rows.get(mapped), Some(Row::TestGap { .. })),
                });
            }
            if let Row::Line { hunk, .. } | Row::SplitLine { hunk, .. } = old
                && let Some(previous) = before.outlines.get(&file)
                && hunk >= previous.tests.len() - 1
                && previous.tests.last()?.key.is_none()
                && let Some(offset) = self
                    .rows
                    .iter_from(start + 1)
                    .take_while(|r| !matches!(r, Row::FileHeader { .. }))
                    .position(
                        |r| matches!(r, Row::Test { index, .. } if self.test_key(file, index).is_none()),
                    )
            {
                return Some(RowRestore {
                    row: start + 1 + offset,
                    keep_inset: false,
                });
            }
            return Some(RowRestore {
                row: start,
                keep_inset: matches!(old, Row::FileHeader { .. }),
            });
        }
        let same = self
            .rows
            .iter()
            .position(|candidate| candidate == old)
            // A layout switch pairs lines differently, but the reader is
            // still inside the same source line and keeps its inset into it.
            .or_else(|| {
                self.rows
                    .iter()
                    .position(|candidate| shares_line(candidate, old))
            });
        if let Some(index) = same {
            // A collapsed file is only its header. Keeping the inset would
            // scroll away the header the reader just marked.
            let folded = matches!(old, Row::FileHeader { .. })
                && before.has_body(row)
                && !self.has_body(index);
            return Some(RowRestore {
                row: index,
                keep_inset: !folded,
            });
        }
        let (path, local) = before.reading_anchor(diff, row)?;
        let mapped = self.row_for_anchor(diff, &path, local)?;
        Some(RowRestore {
            row: mapped,
            keep_inset: matches!(old, Row::FileHeader { .. }),
        })
    }

    /// Whether the file whose header is at `header` shows any row under it.
    fn has_body(&self, header: usize) -> bool {
        self.rows
            .get(header + 1)
            .is_some_and(|row| !matches!(row, Row::FileHeader { .. }))
    }

    pub fn restore_after_refresh(
        &self,
        before: &Self,
        previous: &Diff,
        current: &Diff,
        row: usize,
    ) -> Option<RowRestore> {
        let outline = before
            .file_at(row)
            .is_some_and(|i| before.outlines.contains_key(&i));
        outline
            .then(|| before.source_anchor(previous, row))
            .flatten()
            .and_then(|anchor| self.locate(current, &anchor))
            .or_else(|| self.row_after_refresh(before, previous, current, row))
            .map(|row| RowRestore {
                row,
                keep_inset: true,
            })
    }

    pub fn restore_after_context(
        &self,
        before: &Self,
        diff: &Diff,
        row: usize,
    ) -> Option<RowRestore> {
        self.row_after_context(before, diff, row)
            .map(|row| RowRestore {
                row,
                keep_inset: true,
            })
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
        let (hunk, inside) = match before.rows.get(row)? {
            Row::Line { hunk, .. } | Row::SplitLine { hunk, .. } => (hunk, true),
            Row::HunkHeader { hunk, .. } => (hunk, false),
            // The first appended line takes the place of the tail control.
            // Count insertions before the last hunk, but not its new suffix.
            Row::Tail { .. } => (old.hunks.len().checked_sub(1)?, true),
            Row::Test { .. }
            | Row::TestHeader { .. }
            | Row::TestGap { .. }
            | Row::Note { .. }
            | Row::FileHeader { .. } => return Some(start + local),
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
        if start >= self.rows.len() {
            return None;
        }
        let mut previous_change = start > 0
            && self
                .rows
                .get(start - 1)
                .is_some_and(|row| row_is_change(self, diff, row));
        for (row, current) in (start..).zip(self.rows.iter_from(start)) {
            let change = row_is_change(self, diff, current);
            if change && (!previous_change || matches!(current, Row::Test { .. })) {
                return Some(row);
            }
            previous_change = change;
        }
        None
    }

    pub fn prev_change(&self, diff: &Diff, from_row: usize) -> Option<usize> {
        let end = from_row.min(self.rows.len());
        if end == 0 {
            return None;
        }
        let mut higher: Option<(usize, bool)> = None;
        let mut row = end;
        for current in self.rows.iter_rev(end) {
            row -= 1;
            let change = row_is_change(self, diff, current);
            if let Some((index, true)) = higher
                && !change
            {
                return Some(index);
            }
            if matches!(current, Row::Test { open: false, .. }) {
                return Some(row);
            }
            higher = Some((row, change));
        }
        match higher {
            Some((0, true)) => Some(0),
            _ => None,
        }
    }
}

/// A header can temporarily stand for a body while its whole file is in flight.
#[derive(Debug, Clone)]
pub struct SourceAnchor {
    path: RepoPath,
    old: Option<u32>,
    new: Option<u32>,
    test: Option<Option<Key>>,
    /// The outline section a code row sat in. A renamed test shows its
    /// unchanged lines in two sections, so a line number alone can land in
    /// the wrong copy.
    section: Option<Option<Key>>,
}

impl DiffRows {
    pub(crate) fn waiting_for(&self, file: usize) -> bool {
        self.waiting.contains(&file)
    }

    pub fn test_key(&self, file: usize, index: usize) -> Option<&Key> {
        self.outlines.get(&file)?.tests.get(index)?.key.as_ref()
    }

    fn source_anchor(&self, diff: &Diff, row: usize) -> Option<SourceAnchor> {
        let file = self.file_at(row)?;
        let source = self.file(diff, file)?;
        let mut anchor = SourceAnchor {
            path: source.path.clone(),
            old: None,
            new: None,
            test: None,
            section: None,
        };
        let row = self.rows.get(row)?;
        if let Row::Line { hunk, .. } | Row::SplitLine { hunk, .. } | Row::TestGap { hunk, .. } =
            row
            && let Some(outline) = self.outlines.get(&file)
            && let Some(last) = outline.tests.len().checked_sub(1)
        {
            anchor.section = Some(outline.tests[hunk.min(last)].key.clone());
        }
        let line = match row {
            Row::Line { hunk, line, .. }
            | Row::TestGap {
                hunk, start: line, ..
            } => &source.hunks[hunk].lines[line],
            Row::SplitLine {
                hunk, left, right, ..
            } => {
                let lines = &source.hunks[hunk].lines;
                anchor.old = left.and_then(|i| lines[i].old_no);
                anchor.new = right.and_then(|i| lines[i].new_no);
                return Some(anchor);
            }
            Row::Test { index, .. } => {
                anchor.test = Some(self.test_key(file, index).cloned());
                let lines = &source.hunks[index].lines;
                lines
                    .iter()
                    .find(|line| is_changed(line))
                    .or_else(|| lines.first())?
            }
            _ => return None,
        };
        anchor.old = line.old_no;
        anchor.new = line.new_no;
        Some(anchor)
    }

    fn locate(&self, diff: &Diff, anchor: &SourceAnchor) -> Option<usize> {
        let file = diff.files.iter().position(|f| f.path == anchor.path)?;
        let source = self.file(diff, file)?;
        let start = self.row_of_file(file)? + 1;
        // Best match first: new side in the anchor's section, old side in
        // it, then the same two anywhere else in the file.
        let mut found: [Option<usize>; 4] = [None; 4];
        let mut current: Option<Option<&Key>> = None;
        for (offset, row) in self.rows.iter_from(start).enumerate() {
            let at = start + offset;
            let (new, old) = match row {
                Row::FileHeader { .. } => break,
                Row::Test { index, open, .. } => {
                    current = Some(self.test_key(file, index));
                    if anchor
                        .test
                        .as_ref()
                        .is_some_and(|key| key.as_ref() == self.test_key(file, index))
                    {
                        return Some(at);
                    }
                    if open {
                        continue;
                    }
                    let hunks = self.outlines.get(&file)?.hunks(index);
                    let mut lines = source.hunks[hunks].iter().flat_map(|h| &h.lines);
                    (
                        anchor.new.is_some() && lines.clone().any(|l| l.new_no == anchor.new),
                        anchor.old.is_some() && lines.any(|l| l.old_no == anchor.old),
                    )
                }
                Row::TestGap {
                    hunk, start, end, ..
                } => {
                    let lines = &source.hunks[hunk].lines[start..end];
                    (
                        anchor.new.is_some() && lines.iter().any(|l| l.new_no == anchor.new),
                        anchor.old.is_some() && lines.iter().any(|l| l.old_no == anchor.old),
                    )
                }
                Row::Line { hunk, line, .. } => {
                    let l = &source.hunks[hunk].lines[line];
                    (
                        anchor.new.is_some() && l.new_no == anchor.new,
                        anchor.old.is_some() && l.old_no == anchor.old,
                    )
                }
                Row::SplitLine {
                    hunk, left, right, ..
                } => {
                    let lines = &source.hunks[hunk].lines;
                    (
                        right
                            .is_some_and(|i| anchor.new.is_some() && lines[i].new_no == anchor.new),
                        left.is_some_and(|i| anchor.old.is_some() && lines[i].old_no == anchor.old),
                    )
                }
                _ => continue,
            };
            let home = anchor
                .section
                .as_ref()
                .is_none_or(|section| current == Some(section.as_ref()));
            let rank = if home { 0 } else { 2 };
            if new {
                found[rank].get_or_insert(at);
            }
            if old {
                found[rank + 1] = Some(at);
            }
            if found[0].is_some() {
                break;
            }
        }
        found.into_iter().flatten().next()
    }

    pub fn restore_reading(
        &self,
        before: &Self,
        previous: &Diff,
        current: &Diff,
        row: usize,
        pending: &mut Option<SourceAnchor>,
    ) -> Option<RowRestore> {
        let saved = pending.take();
        let old = before.file_at(row)?;
        let path = &previous.files.get(old)?.path;
        let Some(file) = current.files.iter().position(|f| &f.path == path) else {
            // A preview can show the deletion half of a rename as its own file.
            let destination = current.files.iter().position(|f| {
                f.status == FileStatus::Renamed && f.old_path.as_ref() == Some(path)
            })?;
            let line = before.source_anchor(previous, row).and_then(|mut anchor| {
                anchor.path = current.files[destination].path.clone();
                self.locate(current, &anchor)
            });
            return Some(RowRestore {
                row: line.or_else(|| self.row_of_file(destination))?,
                keep_inset: true,
            });
        };
        let carried = saved.filter(|anchor| before.waiting.contains(&old) && &anchor.path == path);
        if self.waiting.contains(&file) {
            *pending = carried.or_else(|| before.source_anchor(previous, row));
            return Some(RowRestore {
                row: self.row_of_file(file)?,
                keep_inset: true,
            });
        }
        if let Some(anchor) = carried
            && let Some(row) = self.locate(current, &anchor)
        {
            return Some(RowRestore {
                row,
                keep_inset: true,
            });
        }
        if !std::ptr::eq(previous, current) {
            self.restore_after_refresh(before, previous, current, row)
        } else if before.expanded != self.expanded {
            self.restore_after_context(before, current, row)
        } else {
            self.restore_after_rebuild(before, current, row)
        }
    }
}

pub fn changed_lines(file: &FileDiff) -> u32 {
    file.additions.saturating_add(file.deletions)
}

/// Whether `file` waits behind a size note: it changes more lines than
/// `limit` (0 is no limit) and this exact patch was not asked for.
pub fn held_back(file: &FileDiff, limit: u32, shown: &BTreeMap<RepoPath, u64>) -> bool {
    limit > 0 && changed_lines(file) > limit && shown.get(&file.path) != Some(&file.fingerprint)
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

/// Whether two rows show a common source line of the same hunk, as the
/// unified and split projections of one patch do.
fn shares_line(a: Row, b: Row) -> bool {
    fn lines(row: Row) -> Option<(usize, usize, [Option<usize>; 2])> {
        match row {
            Row::Line { file, hunk, line } => Some((file, hunk, [Some(line), None])),
            Row::SplitLine {
                file,
                hunk,
                left,
                right,
            } => Some((file, hunk, [left, right])),
            _ => None,
        }
    }
    let (Some((file_a, hunk_a, a)), Some((file_b, hunk_b, b))) = (lines(a), lines(b)) else {
        return false;
    };
    file_a == file_b && hunk_a == hunk_b && a.iter().flatten().any(|line| b.contains(&Some(*line)))
}

fn push_lines(
    rows: &mut RowIndex,
    layout: DiffLayout,
    file: usize,
    hunk: usize,
    lines: &[Line],
    offset: usize,
) {
    match layout {
        DiffLayout::Unified => rows.push(
            lines.len(),
            RowKind::Unified {
                file,
                hunk,
                start: offset,
            },
        ),
        DiffLayout::Split => push_split_rows(rows, file, hunk, lines, offset),
    }
}

fn push_split_rows(rows: &mut RowIndex, file: usize, hunk: usize, lines: &[Line], offset: usize) {
    let mut index = 0;
    while index < lines.len() {
        match lines[index].kind {
            LineKind::Context => {
                let start = index;
                while index < lines.len() && lines[index].kind == LineKind::Context {
                    index += 1;
                }
                let len = index - start;
                rows.push(
                    len,
                    RowKind::Paired {
                        file,
                        hunk,
                        left: start + offset,
                        right: start + offset,
                    },
                );
            }
            LineKind::Removed => {
                let removed_start = index;
                while index < lines.len() && lines[index].kind == LineKind::Removed {
                    index += 1;
                }
                let removed_len = index - removed_start;
                let added_start = index;
                while index < lines.len() && lines[index].kind == LineKind::Added {
                    index += 1;
                }
                let added_len = index - added_start;
                let paired = removed_len.min(added_len);
                rows.push(
                    paired,
                    RowKind::Paired {
                        file,
                        hunk,
                        left: removed_start + offset,
                        right: added_start + offset,
                    },
                );
                rows.push(
                    removed_len - paired,
                    RowKind::Removed {
                        file,
                        hunk,
                        start: removed_start + paired + offset,
                    },
                );
                rows.push(
                    added_len - paired,
                    RowKind::Added {
                        file,
                        hunk,
                        start: added_start + paired + offset,
                    },
                );
            }
            LineKind::Added => {
                let start = index;
                while index < lines.len() && lines[index].kind == LineKind::Added {
                    index += 1;
                }
                let len = index - start;
                rows.push(
                    len,
                    RowKind::Added {
                        file,
                        hunk,
                        start: start + offset,
                    },
                );
            }
        }
    }
}

fn row_is_change(rows: &DiffRows, diff: &Diff, row: Row) -> bool {
    match row {
        Row::Line { file, hunk, line } => rows
            .file(diff, file)
            .and_then(|file| file.hunks.get(hunk))
            .and_then(|hunk| hunk.lines.get(line))
            .is_some_and(is_changed),
        Row::SplitLine {
            file,
            hunk,
            left,
            right,
        } => {
            let Some(lines) = rows
                .file(diff, file)
                .and_then(|file| file.hunks.get(hunk))
                .map(|hunk| hunk.lines.as_slice())
            else {
                return false;
            };
            left.iter()
                .chain(right.iter())
                .filter_map(|&index| lines.get(index))
                .any(is_changed)
        }
        Row::Test { open, .. } => !open,
        // A held file's changes are behind its note: stop there, as at a closed test.
        Row::Note {
            note: FileNote::Large { .. },
            ..
        } => true,
        Row::TestHeader { .. }
        | Row::TestGap { .. }
        | Row::Tail { .. }
        | Row::FileHeader { .. }
        | Row::HunkHeader { .. }
        | Row::Note { .. } => false,
    }
}

fn is_changed(line: &Line) -> bool {
    !matches!(line.kind, LineKind::Context)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::diff::Hunk;
    use crate::domain::workspace::{CommitId, DiffRange};

    fn line(kind: LineKind) -> Line {
        Line {
            kind,
            old_no: None,
            new_no: None,
            text: String::new().into(),
            no_newline: false,
        }
    }

    fn synthetic_diff(lines: Vec<Line>) -> Diff {
        Diff {
            range: DiffRange {
                base: CommitId::new("base"),
                head: CommitId::new("head"),
            },
            files: vec![FileDiff {
                path: RepoPath::new("large.txt"),
                old_path: None,
                status: FileStatus::Added,
                binary: false,
                hunks: vec![Hunk {
                    old_start: 1,
                    old_len: 0,
                    new_start: 1,
                    new_len: 0,
                    heading: String::new(),
                    lines,
                }],
                additions: 0,
                deletions: 0,
                fingerprint: 0,
                content_fingerprint: 0,
            }],
        }
    }

    #[test]
    fn large_unified_diff_stores_one_run_instead_of_every_line() {
        let line_count = 20_000;
        let diff = synthetic_diff(vec![line(LineKind::Context); line_count]);
        let rows = DiffRows::build(&diff, DiffLayout::Unified, &BTreeSet::new());
        let index = rows.rows;
        assert_eq!(index.len(), line_count + 2);
        assert_eq!(index.chunks.len(), 3);
        assert_eq!(index.get(0), Some(Row::FileHeader { file: 0 }));
        assert_eq!(index.get(1), Some(Row::HunkHeader { file: 0, hunk: 0 }));
        assert_eq!(
            index.get(line_count + 1),
            Some(Row::Line {
                file: 0,
                hunk: 0,
                line: line_count - 1,
            })
        );
        let chunk_bytes = index.chunks.len() * std::mem::size_of::<RowChunk>();
        let row_bytes = index.len() * std::mem::size_of::<Row>();
        assert!(chunk_bytes < row_bytes);
        assert_eq!(index.iter().count(), index.len());
        assert_eq!((&index).into_iter().count(), index.len());
    }

    #[test]
    fn large_split_context_stays_one_run_and_pairs_uneven_replacement() {
        let context = 20_000;
        let mut lines = vec![line(LineKind::Context); context];
        lines.push(line(LineKind::Removed));
        lines.push(line(LineKind::Added));
        let diff = synthetic_diff(lines);
        let rows = DiffRows::build(&diff, DiffLayout::Split, &BTreeSet::new());
        let index = rows.rows;
        assert_eq!(index.len(), context + 3);
        assert_eq!(index.chunks.len(), 4);
        assert_eq!(
            index.get(context + 1),
            Some(Row::SplitLine {
                file: 0,
                hunk: 0,
                left: Some(context - 1),
                right: Some(context - 1),
            })
        );
        assert_eq!(
            index.get(context + 2),
            Some(Row::SplitLine {
                file: 0,
                hunk: 0,
                left: Some(context),
                right: Some(context + 1),
            })
        );
    }

    #[test]
    fn fragmented_split_index_fits_the_flat_row_budget() {
        let patch = format!(
            "diff --git a/f b/f\n--- a/f\n+++ b/f\n@@ -1,2000 +1,2000 @@\n{}",
            "-old\n+new\n same\n".repeat(1000)
        );
        let mut diff = synthetic_diff(Vec::new());
        diff.files = crate::domain::diff::parse_git_patch(&patch).expect("valid patch");
        let index = DiffRows::build(&diff, DiffLayout::Split, &BTreeSet::new()).rows;
        assert_eq!(index.len(), 2002);
        assert!(index.chunks.capacity() * size_of::<RowChunk>() <= index.len() * size_of::<Row>());
    }

    #[test]
    fn hinted_get_matches_iteration_across_access_orders() {
        let diff = synthetic_diff(vec![
            line(LineKind::Context),
            line(LineKind::Removed),
            line(LineKind::Removed),
            line(LineKind::Added),
            line(LineKind::Context),
            line(LineKind::Context),
            line(LineKind::Removed),
            line(LineKind::Added),
            line(LineKind::Added),
            line(LineKind::Context),
        ]);
        for layout in [DiffLayout::Unified, DiffLayout::Split] {
            let index = DiffRows::build(&diff, layout, &BTreeSet::new()).rows;
            let expected: Vec<Row> = index.iter().collect();
            assert_eq!(index.len(), expected.len());
            for (row, &expected_row) in expected.iter().enumerate() {
                assert_eq!(index.get(row), Some(expected_row));
            }
            for (row, &expected_row) in expected.iter().enumerate().rev() {
                assert_eq!(index.get(row), Some(expected_row));
            }
            let mut seed = 0x9e37_79b9_usize;
            for _ in 0..expected.len() * 4 {
                seed = seed
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1_442_695_040_888_963_407);
                let row = seed % (expected.len() + 2);
                assert_eq!(index.get(row), expected.get(row).copied());
            }
            // Equality must ignore the hint, so compare indexes whose hints differ.
            let jumped = index.clone();
            let _ = index.get(0);
            let _ = jumped.get(expected.len() - 1);
            assert_ne!(
                index.hint.load(Ordering::Relaxed),
                jumped.hint.load(Ordering::Relaxed)
            );
            assert_eq!(jumped, index);
            assert_eq!(index.get(expected.len()), None);
            assert_eq!(index.get(usize::MAX), None);
        }
        let empty = RowIndex::empty();
        assert_eq!(empty.get(0), None);
        assert_eq!(empty.iter().count(), 0);
    }

    #[test]
    fn alternating_split_pairing_is_one_run_per_changed_pair() {
        let pairs = 5_000;
        let lines: Vec<Line> = (0..pairs)
            .flat_map(|_| [line(LineKind::Removed), line(LineKind::Added)])
            .collect();
        let diff = synthetic_diff(lines);
        let rows = DiffRows::build(&diff, DiffLayout::Split, &BTreeSet::new());
        let index = rows.rows;
        assert_eq!(index.len(), pairs + 2);
        assert_eq!(index.chunks.len(), pairs + 2);
        assert_eq!(
            index.get(index.len() - 1),
            Some(Row::SplitLine {
                file: 0,
                hunk: 0,
                left: Some(2 * pairs - 2),
                right: Some(2 * pairs - 1),
            })
        );
    }
}
