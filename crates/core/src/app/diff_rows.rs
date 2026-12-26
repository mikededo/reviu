use crate::app::context::{self, ExpandedFile};
use crate::app::file_tree::file_display_order;
use crate::app::test_outline::{Body, Key, Outline, Outlines, Session, TestSort};
use crate::domain::review::{
    Anchor, AnchorState, ChangedSinceSeen, Comment, SeenMark, Side, Target, WorkspaceReview,
    file_lines,
};
use std::collections::{BTreeMap, BTreeSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};

use serde::Serialize;

use crate::domain::diff::{Diff, FileDiff, FileStatus, Hunk, Line, LineKind};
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
    Fold {
        file: usize,
        run: usize,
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
    SeenGap {
        file: usize,
        hunk: usize,
        start: usize,
        end: usize,
        omitted: u32,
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

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) enum FoldPart {
    Hunk {
        hunk: usize,
    },
    TestGap {
        hunk: usize,
        start: usize,
        end: usize,
    },
    SeenGap {
        hunk: usize,
        start: usize,
        end: usize,
        omitted: u32,
    },
    Tail,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FoldId {
    pub path: RepoPath,
    pub side: Side,
    pub line: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FoldRun {
    pub(crate) parts: Vec<FoldPart>,
    first: Option<(Side, u32)>,
    pub(crate) context: bool,
    pub(crate) context_omitted: Option<u32>,
    pub(crate) seen: Option<u32>,
    pub(crate) heading: String,
    has_gap: bool,
}

impl FoldRun {
    fn new(
        source: &FileDiff,
        original: &FileDiff,
        total: Option<u32>,
        parts: Vec<FoldPart>,
    ) -> Self {
        let mut first = None;
        let mut context = false;
        let mut count = 0u32;
        let mut unknown = false;
        let mut seen: Option<u32> = None;
        let mut heading = None;
        let mut has_gap = false;
        for part in &parts {
            first = first.or_else(|| part.first_hidden(source));
            match *part {
                FoldPart::Hunk { hunk } => {
                    heading = original.hunks.get(hunk);
                    if let Some(lines) = context::gap_before(source, hunk) {
                        context = true;
                        count = count.saturating_add(lines);
                    }
                }
                FoldPart::TestGap { start, end, .. } => {
                    has_gap = true;
                    context = true;
                    count = count.saturating_add((end - start) as u32);
                }
                FoldPart::SeenGap { omitted, .. } => {
                    has_gap = true;
                    seen = Some(seen.unwrap_or(0).saturating_add(omitted));
                }
                FoldPart::Tail => {
                    context = true;
                    let (old, _) = context::gap_start(source, source.hunks.len());
                    if let Some(total) = total {
                        count = count.saturating_add(total.saturating_sub(old - 1));
                    } else {
                        unknown = true;
                    }
                }
            }
        }
        Self {
            parts,
            first,
            context,
            context_omitted: (context && !unknown).then_some(count),
            seen,
            heading: heading.map_or_else(String::new, crate::app::view::hunk_text),
            has_gap,
        }
    }

    fn has_gap(&self) -> bool {
        self.has_gap
    }
}

impl FoldPart {
    fn first_hidden(&self, source: &FileDiff) -> Option<(Side, u32)> {
        match *self {
            Self::Hunk { hunk } => {
                context::gap_before(source, hunk)?;
                Some((Side::New, context::gap_start(source, hunk).1))
            }
            Self::Tail => Some((Side::New, context::gap_start(source, source.hunks.len()).1)),
            Self::TestGap { hunk, start, .. } | Self::SeenGap { hunk, start, .. } => {
                let line = source.hunks.get(hunk)?.lines.get(start)?;
                line.new_no
                    .map(|no| (Side::New, no))
                    .or_else(|| line.old_no.map(|no| (Side::Old, no)))
            }
        }
    }

    fn hides(&self, source: &FileDiff, anchor: &SourceAnchor) -> (bool, bool) {
        match *self {
            Self::Hunk { hunk } => {
                let (old, new) = context::gap_start(source, hunk);
                let count = context::gap_before(source, hunk).unwrap_or_default();
                (
                    anchor.new.is_some_and(|no| no >= new && no - new < count),
                    anchor.old.is_some_and(|no| no >= old && no - old < count),
                )
            }
            Self::Tail => {
                let (old, new) = context::gap_start(source, source.hunks.len());
                (
                    anchor.new.is_some_and(|no| no >= new),
                    anchor.old.is_some_and(|no| no >= old),
                )
            }
            Self::TestGap { hunk, start, end }
            | Self::SeenGap {
                hunk, start, end, ..
            } => {
                let lines = &source.hunks[hunk].lines[start..end];
                (
                    anchor.new.is_some() && lines.iter().any(|line| line.new_no == anchor.new),
                    anchor.old.is_some() && lines.iter().any(|line| line.old_no == anchor.old),
                )
            }
        }
    }
}

fn fold_part(row: Row) -> Option<FoldPart> {
    match row {
        Row::HunkHeader { hunk, .. } => Some(FoldPart::Hunk { hunk }),
        Row::TestGap {
            hunk, start, end, ..
        } => Some(FoldPart::TestGap { hunk, start, end }),
        Row::SeenGap {
            hunk,
            start,
            end,
            omitted,
            ..
        } => Some(FoldPart::SeenGap {
            hunk,
            start,
            end,
            omitted,
        }),
        Row::Tail { .. } => Some(FoldPart::Tail),
        _ => None,
    }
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
    Fold {
        file: usize,
        run: usize,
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
    SeenGap {
        file: usize,
        hunk: usize,
        start: usize,
        end: usize,
        omitted: u32,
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
            RowKind::Fold { file, run } => Row::Fold { file, run },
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
            RowKind::SeenGap {
                file,
                hunk,
                start,
                end,
                omitted,
            } => Row::SeenGap {
                file,
                hunk,
                start,
                end,
                omitted,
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
    folds: Vec<FoldRun>,
    hint: AtomicUsize,
}

impl Clone for RowIndex {
    fn clone(&self) -> Self {
        Self {
            len: self.len,
            chunks: self.chunks.clone(),
            folds: self.folds.clone(),
            hint: AtomicUsize::new(self.hint.load(Ordering::Relaxed)),
        }
    }
}

impl PartialEq for RowIndex {
    fn eq(&self, other: &Self) -> bool {
        self.len == other.len && self.chunks == other.chunks && self.folds == other.folds
    }
}

impl Eq for RowIndex {}

impl RowIndex {
    fn empty() -> RowIndex {
        RowIndex {
            len: 0,
            chunks: Vec::new(),
            folds: Vec::new(),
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

    fn collapse_folds(&mut self, summary: impl Fn(usize, Vec<FoldPart>) -> FoldRun) {
        fn part_of(kind: RowKind) -> Option<(usize, FoldPart)> {
            match kind {
                RowKind::HunkHeader { file, hunk } => Some((file, FoldPart::Hunk { hunk })),
                RowKind::TestGap {
                    file,
                    hunk,
                    start,
                    end,
                } => Some((file, FoldPart::TestGap { hunk, start, end })),
                RowKind::SeenGap {
                    file,
                    hunk,
                    start,
                    end,
                    omitted,
                } => Some((
                    file,
                    FoldPart::SeenGap {
                        hunk,
                        start,
                        end,
                        omitted,
                    },
                )),
                RowKind::Tail { file } => Some((file, FoldPart::Tail)),
                _ => None,
            }
        }
        let old = std::mem::take(&mut self.chunks);
        let mut chunks = Vec::with_capacity(old.len());
        let mut folds: Vec<FoldRun> = Vec::new();
        let mut pending: Vec<RowChunk> = Vec::new();
        let mut removed = 0usize;
        for chunk in old.into_iter().chain(std::iter::once(RowChunk {
            start: usize::MAX,
            kind: RowKind::FileHeader { file: usize::MAX },
        })) {
            let next_file = part_of(chunk.kind).map(|(file, _)| file);
            let pending_file = pending
                .first()
                .and_then(|pending: &RowChunk| part_of(pending.kind))
                .map(|(file, _)| file);
            let extend = next_file.is_some() && next_file == pending_file;
            if extend {
                pending.push(chunk);
                continue;
            }
            let sentinel = chunk.start == usize::MAX;
            if !pending.is_empty() {
                let start = pending[0].start - removed;
                if pending.len() == 1 {
                    chunks.push(RowChunk {
                        start,
                        kind: pending[0].kind,
                    });
                } else {
                    let file = part_of(pending[0].kind).map(|(file, _)| file).unwrap_or(0);
                    let parts = pending
                        .iter()
                        .filter_map(|chunk| part_of(chunk.kind).map(|(_, part)| part))
                        .collect();
                    let run = folds.len();
                    folds.push(summary(file, parts));
                    removed += pending.len() - 1;
                    chunks.push(RowChunk {
                        start,
                        kind: RowKind::Fold { file, run },
                    });
                }
                pending.clear();
            }
            if sentinel {
                continue;
            }
            if next_file.is_some() {
                pending.push(chunk);
            } else {
                chunks.push(RowChunk {
                    start: chunk.start - removed,
                    kind: chunk.kind,
                });
            }
        }
        self.chunks = chunks;
        self.folds = folds;
        self.len -= removed;
        self.hint.store(0, Ordering::Relaxed);
    }
    pub(crate) fn fold(&self, run: usize) -> Option<&FoldRun> {
        self.folds.get(run)
    }

    pub(crate) fn crosses_gap(&self, start: usize, end: usize) -> bool {
        let first = self.chunk_at(start.min(end));
        let last = self.chunk_at(start.max(end));
        first.zip(last).is_some_and(|(first, last)| {
            self.chunks[first..last]
                .iter()
                .any(|chunk| match chunk.kind {
                    RowKind::TestGap { .. } | RowKind::SeenGap { .. } => true,
                    RowKind::Fold { run, .. } => self.folds.get(run).is_some_and(FoldRun::has_gap),
                    _ => false,
                })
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
    pub(crate) outlines: BTreeMap<usize, ProjectedOutline>,
    pub rows: RowIndex,
    pub file_starts: Vec<usize>,
    files_by_path: Arc<BTreeMap<String, usize>>,
    pub(crate) file_indices: Arc<[usize]>,
    file_positions: Vec<usize>,
    pub expanded: Arc<BTreeMap<usize, ExpandedFile>>,
    pub(crate) seen: BTreeMap<usize, SeenFile>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct SeenFile {
    pub new_count: u32,
    pub gone_count: u32,
    pub can_toggle: bool,
    pub show_all: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct SeenGapKey {
    hunk: usize,
    start: usize,
    end: usize,
}

fn context_prefix(patch: &[Line], displayed: &[Line]) -> Option<usize> {
    let first = patch.first()?;
    displayed.iter().position(|line| line == first)
}

impl SeenGapKey {
    fn from_display(hunk: usize, prefix: usize, start: usize, end: usize) -> Option<Self> {
        Some(Self {
            hunk,
            start: start.checked_sub(prefix)?,
            end: end.checked_sub(prefix)?,
        })
    }

    fn covers(self, gap: Self) -> bool {
        self.hunk == gap.hunk && self.start <= gap.start && gap.end <= self.end
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct SeenCache {
    entries: BTreeMap<RepoPath, SeenCacheEntry>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct SeenCacheEntry {
    content_fingerprint: u64,
    mark: SeenMark,
    changed: Option<ChangedSinceSeen>,
}

impl SeenCache {
    fn changed(&mut self, review: &WorkspaceReview, file: &FileDiff) -> Option<ChangedSinceSeen> {
        let Some(mark) = review.seen.get(&file.path) else {
            self.entries.remove(&file.path);
            return None;
        };
        if let Some(entry) = self.entries.get(&file.path)
            && entry.content_fingerprint == file.content_fingerprint
            && entry.mark == *mark
        {
            return entry.changed.clone();
        }
        let changed = review.changed_since_seen(file);
        self.entries.insert(
            file.path.clone(),
            SeenCacheEntry {
                content_fingerprint: file.content_fingerprint,
                mark: mark.clone(),
                changed: changed.clone(),
            },
        );
        changed
    }
}

pub(crate) struct SeenView<'a> {
    pub review: &'a WorkspaceReview,
    pub composer: Option<&'a ComposerLines>,
    pub revealed: &'a BTreeMap<RepoPath, BTreeSet<SeenGapKey>>,
    pub show_all: &'a BTreeSet<RepoPath>,
    pub cache: &'a mut SeenCache,
}

pub(crate) struct ContextViews<'a> {
    pub outline: Option<OutlineView<'a>>,
    pub seen: Option<SeenView<'a>>,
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
        let reveal = self
            .outlines
            .line_reveal
            .and_then(|(file, side, line)| (file == file_index).then_some((side, line)));
        let (outline, drafts, targeted) = parsed.with_targets(self.drafts, reveal);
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

#[derive(Debug, Clone)]
pub(crate) struct ProjectedOutline {
    outline: Arc<Outline>,
    find_rows: OnceLock<Arc<[OutlineRun]>>,
}

impl ProjectedOutline {
    fn new(outline: Arc<Outline>) -> Self {
        Self {
            outline,
            find_rows: OnceLock::new(),
        }
    }
}

impl std::ops::Deref for ProjectedOutline {
    type Target = Outline;

    fn deref(&self) -> &Outline {
        &self.outline
    }
}

impl PartialEq for ProjectedOutline {
    fn eq(&self, other: &Self) -> bool {
        self.outline == other.outline
    }
}

impl Eq for ProjectedOutline {}

#[derive(Debug)]
struct OutlineRun {
    hunk: usize,
    lines: std::ops::Range<usize>,
    row: usize,
    first: usize,
    last: usize,
    through: usize,
}

fn index_outline_runs(
    rows: &RowIndex,
    header: usize,
    end: usize,
    outline: &Outline,
) -> Arc<[OutlineRun]> {
    let mut runs = Vec::new();
    let first = rows.chunk_at(header).expect("outline header") + 1;
    for (i, chunk) in rows
        .chunks
        .iter()
        .enumerate()
        .skip(first)
        .take_while(|(_, chunk)| chunk.start < end)
    {
        let finish = rows.chunks.get(i + 1).map_or(end, |next| next.start);
        let mut record = |hunk, start| {
            let end = start + finish - chunk.start;
            runs.push(OutlineRun {
                hunk,
                lines: start..end,
                row: chunk.start - header,
                first: outline.source_index(hunk, start),
                last: outline.source_index(hunk, end - 1),
                through: 0,
            });
        };
        match chunk.kind {
            RowKind::Unified { hunk, start, .. }
            | RowKind::Removed { hunk, start, .. }
            | RowKind::Added { hunk, start, .. } => record(hunk, start),
            RowKind::Paired {
                hunk, left, right, ..
            } => {
                record(hunk, left);
                record(hunk, right);
            }
            _ => {}
        }
    }
    runs.sort_unstable_by_key(|run| run.first);
    let mut through = 0;
    for run in &mut runs {
        through = through.max(run.last);
        run.through = through;
    }
    runs.into()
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
        body.collapse_folds(|_, parts| FoldRun::new(&outline.source, &outline.source, None, parts));
        let fold_base = self.rows.folds.len();
        self.outlines.insert(file, ProjectedOutline::new(outline));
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
            if let RowKind::Fold { run, .. } = &mut chunk.kind {
                *run += fold_base;
            }
        }
        self.rows.folds.extend(body.folds);
        chunks.splice(first..after, body.chunks);
        self.rows.hint.store(0, Ordering::Relaxed);
    }

    pub fn empty() -> DiffRows {
        DiffRows {
            waiting: BTreeSet::new(),
            outlines: BTreeMap::new(),
            rows: RowIndex::empty(),
            file_starts: Vec::new(),
            files_by_path: Arc::default(),
            file_indices: Arc::default(),
            file_positions: Vec::new(),
            expanded: Arc::default(),
            seen: BTreeMap::new(),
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
            ContextViews {
                outline: None,
                seen: None,
            },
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
            Row::Fold { file, run } => {
                let Some(run) = self.rows.fold(run) else {
                    return row;
                };
                match run.parts.first() {
                    Some(FoldPart::Hunk { hunk }) => Row::HunkHeader { file, hunk: *hunk },
                    Some(FoldPart::TestGap { hunk, start, end }) => Row::TestGap {
                        file,
                        hunk: *hunk,
                        start: *start,
                        end: *end,
                    },
                    Some(FoldPart::SeenGap {
                        hunk,
                        start,
                        end,
                        omitted,
                    }) => Row::SeenGap {
                        file,
                        hunk: *hunk,
                        start: *start,
                        end: *end,
                        omitted: *omitted,
                    },
                    Some(FoldPart::Tail) => Row::Tail { file },
                    None => row,
                }
            }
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
        expanded: impl Into<Arc<BTreeMap<usize, ExpandedFile>>>,
        views: ContextViews<'_>,
    ) -> DiffRows {
        let expanded = expanded.into();
        let ContextViews {
            mut outline,
            seen: mut seen_view,
        } = views;
        let mut outlines = BTreeMap::new();
        let mut waiting = BTreeSet::new();
        let mut seen_files = BTreeMap::new();
        let mut rows = RowIndex::empty();
        let mut file_indices = Vec::with_capacity(diff.files.len());
        let mut files_by_path = BTreeMap::new();
        let mut file_positions = vec![usize::MAX; diff.files.len()];
        let order = file_display_order(diff, &visible);
        for file_index in order {
            let Some(file) = diff.files.get(file_index) else {
                continue;
            };
            file_positions[file_index] = file_indices.len();
            file_indices.push(file_index);
            files_by_path
                .entry(file.path.as_str().to_owned())
                .or_insert(file_index);
            rows.push(1, RowKind::FileHeader { file: file_index });
            let changed = seen_view
                .as_mut()
                .and_then(|view| {
                    let SeenView { review, cache, .. } = view;
                    cache.changed(review, file)
                })
                .filter(|changed| changed.new_count > 0 || changed.gone_count > 0);
            let mut seen_info = changed.as_ref().map(|changed| SeenFile {
                new_count: changed.new_count,
                gone_count: changed.gone_count,
                can_toggle: false,
                show_all: seen_view
                    .as_ref()
                    .is_some_and(|view| view.show_all.contains(&file.path)),
            });
            let mut remember_seen = |seen_info: Option<SeenFile>| {
                if let Some(info) = seen_info {
                    seen_files.insert(file_index, info);
                }
            };
            if collapsed.contains(&file.path) {
                remember_seen(seen_info);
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
                remember_seen(seen_info);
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
                remember_seen(seen_info);
                continue;
            }
            let projection = expanded.get(&file_index);
            if let Some(view) = outline.as_mut() {
                match view.outlines.body(file_index, file) {
                    Body::Waiting => {
                        waiting.insert(file_index);
                        remember_seen(seen_info);
                        continue;
                    }
                    Body::Normal => {}
                    Body::Tests(outline) => {
                        let outline = view.push_tests(&mut rows, layout, file_index, &outline);
                        outlines.insert(file_index, ProjectedOutline::new(outline));
                        remember_seen(seen_info);
                        continue;
                    }
                }
            }
            if let Some(info) = seen_info.as_mut() {
                info.can_toggle = true;
            }
            let fold = seen_view.as_ref().is_some()
                && seen_info.as_ref().is_some_and(|info| !info.show_all)
                && changed.is_some();
            remember_seen(seen_info);
            let patch_file = file;
            let file = projection.map_or(file, |entry| entry.file.as_ref());
            let seen = seen_view.as_ref().filter(|_| fold);
            let unseen = seen.map(|_| changed_line_map(patch_file, changed.as_ref()));
            let anchors = seen.map(|view| valid_draft_anchors(file, view.review));
            let composer = seen.and_then(|view| view.composer.filter(|c| c.path == file.path));
            for (hunk_index, hunk) in file.hunks.iter().enumerate() {
                rows.push(
                    1,
                    RowKind::HunkHeader {
                        file: file_index,
                        hunk: hunk_index,
                    },
                );
                if let (Some(view), Some(unseen), Some(anchors)) =
                    (seen, unseen.as_ref(), anchors.as_ref())
                {
                    let visible = seen_visibility(&hunk.lines, unseen, anchors, composer);
                    let revealed = view.revealed.get(&file.path);
                    push_seen_lines(
                        &mut rows,
                        layout,
                        file_index,
                        (hunk_index, &patch_file.hunks[hunk_index].lines),
                        &hunk.lines,
                        &visible,
                        revealed,
                    );
                } else {
                    push_lines(&mut rows, layout, file_index, hunk_index, &hunk.lines, 0);
                }
            }
            if context::tail(file, projection.map(|entry| entry.total)) {
                rows.push(1, RowKind::Tail { file: file_index });
            }
        }
        rows.collapse_folds(|file, parts| {
            let original = &diff.files[file];
            let projection = expanded.get(&file);
            let source = outlines
                .get(&file)
                .map(|outline| outline.source.as_ref())
                .or_else(|| projection.map(|entry| entry.file.as_ref()))
                .unwrap_or(original);
            FoldRun::new(source, original, projection.map(|file| file.total), parts)
        });
        let file_starts = rows
            .chunks
            .iter()
            .filter_map(|chunk| {
                matches!(chunk.kind, RowKind::FileHeader { .. }).then_some(chunk.start)
            })
            .collect();
        rows.chunks.shrink_to_fit();
        DiffRows {
            waiting,
            outlines,
            expanded,
            rows,
            file_starts,
            files_by_path: Arc::new(files_by_path),
            file_indices: file_indices.into(),
            file_positions,
            seen: seen_files,
        }
    }

    fn seen_key<'a>(
        &self,
        diff: &'a Diff,
        file: usize,
        hunk: usize,
        start: usize,
        end: usize,
    ) -> Option<(&'a RepoPath, SeenGapKey)> {
        let patch = diff.files.get(file)?;
        let original = &patch.hunks.get(hunk)?.lines;
        let displayed = &self.file(diff, file)?.hunks.get(hunk)?.lines;
        let prefix = context_prefix(original, displayed)?;
        Some((
            &patch.path,
            SeenGapKey::from_display(hunk, prefix, start, end)?,
        ))
    }

    pub(crate) fn seen_gap_keys<'a>(
        &self,
        diff: &'a Diff,
        row: usize,
    ) -> Vec<(&'a RepoPath, SeenGapKey)> {
        match self.rows.get(row) {
            Some(Row::SeenGap {
                file,
                hunk,
                start,
                end,
                ..
            }) => self
                .seen_key(diff, file, hunk, start, end)
                .into_iter()
                .collect(),
            Some(Row::Fold { file, run }) => self
                .rows
                .fold(run)
                .into_iter()
                .flat_map(|run| run.parts.iter())
                .filter_map(|part| match part {
                    FoldPart::SeenGap {
                        hunk, start, end, ..
                    } => self.seen_key(diff, file, *hunk, *start, *end),
                    _ => None,
                })
                .collect(),
            _ => Vec::new(),
        }
    }

    #[cfg(test)]
    fn seen_gap_key<'a>(&self, diff: &'a Diff, row: usize) -> Option<(&'a RepoPath, SeenGapKey)> {
        self.seen_gap_keys(diff, row).into_iter().next()
    }

    /// The file and gap that hide a line. The gap has no key when the text shown
    /// can't be traced back to the patch.
    pub(crate) fn seen_gap_hiding<'a>(
        &self,
        diff: &'a Diff,
        file: usize,
        side: Side,
        number: u32,
    ) -> Option<(&'a RepoPath, Option<SeenGapKey>)> {
        let path = &diff.files.get(file)?.path;
        let key = |hunk, start, end| {
            self.seen_key(diff, file, hunk, start, end)
                .map(|(_, key)| key)
        };
        let source = self.file(diff, file)?;
        let first = self.row_of_file(file)?;
        for row in first..self.rows.len() {
            if self.file_at(row) != Some(file) {
                break;
            }
            match self.rows.get(row) {
                Some(Row::SeenGap {
                    hunk, start, end, ..
                }) => {
                    if source.hunks[hunk].lines[start..end].iter().any(|line| {
                        let shown = match side {
                            Side::Old => line.old_no,
                            Side::New => line.new_no,
                        };
                        shown == Some(number)
                    }) {
                        return Some((path, key(hunk, start, end)));
                    }
                }
                Some(Row::Fold { file: f, run }) if f == file => {
                    for part in &self.rows.fold(run)?.parts {
                        if let FoldPart::SeenGap {
                            hunk, start, end, ..
                        } = part
                            && source.hunks[*hunk].lines[*start..*end].iter().any(|line| {
                                let shown = match side {
                                    Side::Old => line.old_no,
                                    Side::New => line.new_no,
                                };
                                shown == Some(number)
                            })
                        {
                            return Some((path, key(*hunk, *start, *end)));
                        }
                    }
                }
                _ => {}
            }
        }
        None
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

    pub(super) fn file_for_path(&self, path: &str) -> Option<usize> {
        self.files_by_path.get(path).copied()
    }

    pub(crate) fn row_for_patch_offset(
        &self,
        file: usize,
        offset: (usize, usize),
        side: Side,
    ) -> Option<usize> {
        let position = self.position_of(file)?;
        let index = &self.rows;
        let first = index.chunk_at(self.file_starts[position])? + 1;
        let end = self
            .file_starts
            .get(position + 1)
            .and_then(|&row| index.chunk_at(row))
            .unwrap_or(index.chunks.len());
        let chunks = &index.chunks[first..end];
        let after = chunks.partition_point(|chunk| match chunk.kind {
            RowKind::HunkHeader { hunk, .. } => hunk <= offset.0,
            RowKind::Unified { hunk, start, .. }
            | RowKind::Removed { hunk, start, .. }
            | RowKind::Added { hunk, start, .. }
            | RowKind::SeenGap { hunk, start, .. } => (hunk, start) <= offset,
            RowKind::Paired { hunk, left, .. } => (hunk, left) <= offset,
            RowKind::Fold { run, .. } => match index.fold(run).and_then(|run| run.parts.first()) {
                Some(&FoldPart::Hunk { hunk }) => hunk <= offset.0,
                Some(&FoldPart::SeenGap { hunk, start, .. }) => (hunk, start) <= offset,
                _ => false,
            },
            _ => false,
        });
        (after.saturating_sub(2)..after).rev().find_map(|i| {
            let chunk = chunks[i];
            let (hunk, from) = match chunk.kind {
                RowKind::Unified { hunk, start, .. } => (hunk, start),
                RowKind::Paired {
                    hunk, left, right, ..
                } => (hunk, if side == Side::Old { left } else { right }),
                RowKind::Removed { hunk, start, .. } if side == Side::Old => (hunk, start),
                RowKind::Added { hunk, start, .. } if side == Side::New => (hunk, start),
                _ => return None,
            };
            let row = chunk.start + offset.1.checked_sub(from)?;
            let next = index
                .chunks
                .get(first + i + 1)
                .map_or(index.len, |next| next.start);
            (hunk == offset.0 && row < next).then_some(row)
        })
    }

    pub(crate) fn find_outline_row(&self, file: usize, side: Side, number: u32) -> Option<usize> {
        let outline = self.outlines.get(&file)?;
        let source = outline.source_offset(side, number)?;
        let position = self.position_of(file)?;
        let header = self.file_starts[position];
        let runs = outline.find_rows.get_or_init(|| {
            let end = self
                .file_starts
                .get(position + 1)
                .copied()
                .unwrap_or(self.rows.len());
            index_outline_runs(&self.rows, header, end, outline)
        });
        let first = runs.partition_point(|run| run.through < source);
        runs[first..]
            .iter()
            .take_while(|run| run.first <= source)
            .filter(|run| run.last >= source)
            .filter_map(|run| {
                let lines = &outline.source.hunks[run.hunk].lines[run.lines.clone()];
                let key = |line: &Line| outline.line_source_index(line);
                let offset = lines.binary_search_by_key(&source, key).ok()?;
                Some(header + run.row + offset)
            })
            .min()
    }

    pub(crate) fn row_for_line(
        &self,
        diff: &Diff,
        file: usize,
        side: Side,
        number: u32,
    ) -> Option<usize> {
        let shown = self.file(diff, file)?;
        let start = self.row_of_file(file)? + 1;
        let index = self.rows.chunk_at(start)?;
        for (i, chunk) in self.rows.chunks.iter().enumerate().skip(index) {
            let (hunk, first, contiguous) = match chunk.kind {
                RowKind::FileHeader { .. } => break,
                RowKind::Unified { hunk, start, .. } => (hunk, start, false),
                RowKind::Paired {
                    hunk, left, right, ..
                } => (hunk, if side == Side::Old { left } else { right }, true),
                RowKind::Removed { hunk, start, .. } if side == Side::Old => (hunk, start, true),
                RowKind::Added { hunk, start, .. } if side == Side::New => (hunk, start, true),
                _ => continue,
            };
            let end = self
                .rows
                .chunks
                .get(i + 1)
                .map_or(self.rows.len, |next| next.start);
            let lines = &shown.hunks[hunk].lines[first..first + end - chunk.start];
            let line_number = |line: &Line| match side {
                Side::Old => line.old_no,
                Side::New => line.new_no,
            };
            if contiguous {
                if let Ok(offset) = lines.binary_search_by_key(&Some(number), line_number) {
                    return Some(chunk.start + offset);
                }
            } else if let Some(offset) = lines
                .iter()
                .position(|line| line_number(line) == Some(number))
            {
                return Some(chunk.start + offset);
            }
        }
        None
    }

    pub fn row_of_file(&self, file: usize) -> Option<usize> {
        let position = self.position_of(file)?;
        self.file_starts.get(position).copied()
    }

    fn position_of(&self, file: usize) -> Option<usize> {
        self.file_positions
            .get(file)
            .copied()
            .filter(|&position| position != usize::MAX)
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
                    keep_inset: matches!(
                        old,
                        Row::TestGap { .. } | Row::SeenGap { .. } | Row::Fold { .. }
                    ) == matches!(
                        self.rows.get(mapped),
                        Some(Row::TestGap { .. } | Row::SeenGap { .. } | Row::Fold { .. })
                    ),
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
        if matches!(
            old,
            Row::Fold { .. }
                | Row::SeenGap { .. }
                | Row::TestGap { .. }
                | Row::Tail { .. }
                | Row::HunkHeader { .. }
        ) && let Some(anchor) = before.source_anchor(diff, row)
            && let Some(mapped) = self.locate(diff, &anchor)
        {
            return Some(RowRestore {
                row: mapped,
                keep_inset: self
                    .rows
                    .get(mapped)
                    .is_some_and(|current| self.fold_id(diff, current).is_some()),
            });
        }
        let same = self
            .rows
            .iter()
            .position(|candidate| candidate == old && !matches!(old, Row::Fold { .. }))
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
        if let Some(mapped) = before
            .source_anchor(diff, row)
            .and_then(|anchor| self.locate(diff, &anchor))
        {
            return Some(RowRestore {
                row: mapped,
                keep_inset: false,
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
        let mapped = match before.refresh_anchor(previous, row) {
            Some(anchor) => self.locate_after_refresh(current, &anchor).or_else(|| {
                let file = current
                    .files
                    .iter()
                    .position(|file| file.path == anchor.path)?;
                self.row_of_file(file)
            }),
            None => self.row_after_refresh(before, previous, current, row),
        };
        mapped.map(|row| RowRestore {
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
        let mapped = before
            .source_anchor(diff, row)
            .and_then(|anchor| self.locate(diff, &anchor))
            .or_else(|| self.row_after_context(before, diff, row));
        mapped.map(|row| RowRestore {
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
            Row::Line { hunk, .. } | Row::SplitLine { hunk, .. } | Row::SeenGap { hunk, .. } => {
                (hunk, true)
            }
            Row::HunkHeader { hunk, .. } => (hunk, false),
            // The first appended line takes the place of the tail control.
            // Count insertions before the last hunk, but not its new suffix.
            Row::Tail { .. } => (old.hunks.len().checked_sub(1)?, true),
            Row::Fold { run, .. } => {
                let Some(run) = before.rows.fold(run) else {
                    return Some(start + local);
                };
                let mut position = None;
                for part in &run.parts {
                    match part {
                        crate::app::diff_rows::FoldPart::Tail => {
                            position = Some((old.hunks.len().checked_sub(1)?, true));
                        }
                        crate::app::diff_rows::FoldPart::Hunk { hunk } => {
                            position.get_or_insert((*hunk, false));
                        }
                        crate::app::diff_rows::FoldPart::SeenGap { hunk, .. } => {
                            position = Some((*hunk, true));
                        }
                        crate::app::diff_rows::FoldPart::TestGap { .. } => {}
                    }
                }
                position.unwrap_or((0, false))
            }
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

    pub fn ordered_files(&self) -> &[usize] {
        &self.file_indices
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
    patch: Option<PatchAnchor>,
    test: Option<Option<Key>>,
    /// The outline section a code row sat in. A renamed test shows its
    /// unchanged lines in two sections, so a line number alone can land in
    /// the wrong copy.
    section: Option<Option<Key>>,
}

#[derive(Debug, Clone)]
struct PatchAnchor {
    hunk: usize,
    old_start: u32,
    signature: u64,
    old: Option<usize>,
    new: Option<usize>,
}

fn hunk_signature(hunk: &Hunk) -> u64 {
    let mut hasher = DefaultHasher::new();
    for line in &hunk.lines {
        (line.kind, line.text.as_str(), line.no_newline).hash(&mut hasher);
    }
    hasher.finish()
}

impl PatchAnchor {
    fn from_source(file: &FileDiff, anchor: &SourceAnchor) -> Option<Self> {
        let covers = |number: Option<u32>, start, len| {
            number
                .and_then(|number| number.checked_sub(start))
                .is_some_and(|offset| offset < len)
        };
        let (index, hunk) = file.hunks.iter().enumerate().find(|(_, hunk)| {
            covers(anchor.new, hunk.new_start, hunk.new_len)
                || covers(anchor.old, hunk.old_start, hunk.old_len)
        })?;
        let old = anchor.old.and_then(|number| {
            hunk.lines
                .iter()
                .position(|line| line.old_no == Some(number))
        });
        let new = anchor.new.and_then(|number| {
            hunk.lines
                .iter()
                .position(|line| line.new_no == Some(number))
        });
        Some(Self {
            hunk: index,
            old_start: hunk.old_start,
            signature: hunk_signature(hunk),
            old,
            new,
        })
    }

    fn translated(&self, file: &FileDiff, source: &SourceAnchor) -> Option<SourceAnchor> {
        // Identical hunks: an edit elsewhere in the task leaves the base's numbers alone.
        let hunk = file
            .hunks
            .iter()
            .enumerate()
            .filter(|(_, hunk)| hunk_signature(hunk) == self.signature)
            .min_by_key(|&(index, hunk)| {
                let line = source.new.or(source.old).unwrap_or_default();
                let start = if source.new.is_some() {
                    hunk.new_start
                } else {
                    hunk.old_start
                };
                (
                    hunk.old_start != self.old_start,
                    index != self.hunk,
                    start.abs_diff(line),
                )
            })
            .map(|(_, hunk)| hunk)?;
        let mut anchor = source.clone();
        anchor.old = self.old.and_then(|index| hunk.lines.get(index)?.old_no);
        anchor.new = self.new.and_then(|index| hunk.lines.get(index)?.new_no);
        Some(anchor)
    }
}

impl DiffRows {
    pub(crate) fn fold(&self, run: usize) -> Option<&FoldRun> {
        self.rows.fold(run)
    }

    pub fn fold_id(&self, diff: &Diff, row: Row) -> Option<FoldId> {
        let file = match row {
            Row::Fold { file, .. }
            | Row::Tail { file }
            | Row::HunkHeader { file, .. }
            | Row::SeenGap { file, .. }
            | Row::TestGap { file, .. } => file,
            _ => return None,
        };
        let source = self.file(diff, file)?;
        let (side, line) = if let Row::Fold { run, .. } = row {
            self.rows.fold(run)?.first?
        } else {
            fold_part(row)?.first_hidden(source)?
        };
        Some(FoldId {
            path: source.path.clone(),
            side,
            line,
        })
    }

    pub(crate) fn row_of_fold(&self, diff: &Diff, fold: &FoldId, hint: usize) -> Option<usize> {
        let matches = |row| self.fold_id(diff, row).as_ref() == Some(fold);
        if self.rows.get(hint).is_some_and(matches) {
            return Some(hint);
        }
        let file = diff.files.iter().position(|file| file.path == fold.path)?;
        let start = self.row_of_file(file)?;
        let first = self.rows.chunk_at(start)? + 1;
        self.rows
            .chunks
            .get(first..)?
            .iter()
            .take_while(|chunk| !matches!(chunk.kind, RowKind::FileHeader { .. }))
            .find_map(|chunk| matches(chunk.row(0)).then_some(chunk.start))
    }

    pub fn has_seen_gap(&self, file: Option<usize>) -> bool {
        self.seen_gap_row(file).is_some()
    }

    pub fn seen_gap_row(&self, file: Option<usize>) -> Option<usize> {
        (0..self.rows.len()).find(|&row| {
            if file.is_some_and(|file| self.file_at(row) != Some(file)) {
                return false;
            }
            match self.rows.get(row) {
                Some(Row::SeenGap { .. }) => true,
                Some(Row::Fold { file: f, run }) if file.is_none_or(|file| file == f) => {
                    self.rows.fold(run).is_some_and(|run| {
                        run.parts
                            .iter()
                            .any(|part| matches!(part, FoldPart::SeenGap { .. }))
                    })
                }
                _ => false,
            }
        })
    }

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
            patch: None,
            test: None,
            section: None,
        };
        let row = self.rows.get(row)?;
        let fold_hunk = match row {
            Row::Fold { run, .. } => self.rows.fold(run).and_then(|run| {
                run.parts.iter().find_map(|part| match part {
                    FoldPart::Hunk { hunk }
                    | FoldPart::TestGap { hunk, .. }
                    | FoldPart::SeenGap { hunk, .. } => Some(*hunk),
                    FoldPart::Tail => None,
                })
            }),
            _ => None,
        };
        if let Row::Line { hunk, .. } | Row::SplitLine { hunk, .. } | Row::TestGap { hunk, .. } =
            row
            && let Some(outline) = self.outlines.get(&file)
            && let Some(last) = outline.tests.len().checked_sub(1)
        {
            anchor.section = Some(outline.tests[hunk.min(last)].key.clone());
        } else if let Some(hunk) = fold_hunk
            && let Some(outline) = self.outlines.get(&file)
            && let Some(last) = outline.tests.len().checked_sub(1)
        {
            anchor.section = Some(outline.tests[hunk.min(last)].key.clone());
        }
        let line = match row {
            Row::Line { hunk, line, .. } => &source.hunks[hunk].lines[line],
            Row::Fold { .. }
            | Row::HunkHeader { .. }
            | Row::Tail { .. }
            | Row::SeenGap { .. }
            | Row::TestGap { .. } => {
                let fold = self.fold_id(diff, row)?;
                match fold.side {
                    Side::New => anchor.new = Some(fold.line),
                    Side::Old => anchor.old = Some(fold.line),
                }
                return Some(anchor);
            }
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

    fn refresh_anchor(&self, diff: &Diff, row: usize) -> Option<SourceAnchor> {
        let mut anchor = self.source_anchor(diff, row)?;
        let file = diff.files.get(self.file_at(row)?)?;
        anchor.patch = PatchAnchor::from_source(file, &anchor);
        Some(anchor)
    }

    fn locate_after_refresh(&self, diff: &Diff, anchor: &SourceAnchor) -> Option<usize> {
        let file = diff.files.iter().find(|file| file.path == anchor.path)?;
        anchor
            .patch
            .as_ref()
            .and_then(|patch| patch.translated(file, anchor))
            .and_then(|translated| self.locate(diff, &translated))
            .or_else(|| self.locate(diff, anchor))
    }

    fn locate(&self, diff: &Diff, anchor: &SourceAnchor) -> Option<usize> {
        let file = diff.files.iter().position(|f| f.path == anchor.path)?;
        let source = self.file(diff, file)?;
        let start = self.row_of_file(file)? + 1;
        // Best match first: new side in the anchor's section, old side in
        // it, then the same two anywhere else in the file.
        let mut found: [Option<usize>; 8] = [None; 8];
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
                Row::Fold { run, .. } => {
                    self.rows
                        .fold(run)?
                        .parts
                        .iter()
                        .fold((false, false), |(new, old), part| {
                            let (part_new, part_old) = part.hides(source, anchor);
                            (new || part_new, old || part_old)
                        })
                }
                Row::TestGap { .. }
                | Row::SeenGap { .. }
                | Row::HunkHeader { .. }
                | Row::Tail { .. } => fold_part(row)?.hides(source, anchor),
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
            let visible = matches!(row, Row::Line { .. } | Row::SplitLine { .. });
            let rank = (if visible { 0 } else { 4 }) + (if home { 0 } else { 2 });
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
            let line = before.refresh_anchor(previous, row).and_then(|mut anchor| {
                anchor.path = current.files[destination].path.clone();
                self.locate_after_refresh(current, &anchor)
            });
            return Some(RowRestore {
                row: line.or_else(|| self.row_of_file(destination))?,
                keep_inset: true,
            });
        };
        let carried = saved.filter(|anchor| before.waiting.contains(&old) && &anchor.path == path);
        if self.waiting.contains(&file) {
            *pending = carried.or_else(|| before.refresh_anchor(previous, row));
            return Some(RowRestore {
                row: self.row_of_file(file)?,
                keep_inset: true,
            });
        }
        if let Some(anchor) = carried
            && let Some(row) = self.locate_after_refresh(current, &anchor)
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

fn valid_draft_anchors<'a>(file: &FileDiff, review: &'a WorkspaceReview) -> Vec<&'a Anchor> {
    let candidates: Vec<&Anchor> = review
        .drafts
        .iter()
        .filter_map(|draft| match &draft.target {
            Target::Lines(anchor) if anchor.path == file.path => Some(anchor),
            _ => None,
        })
        .collect();
    if candidates.is_empty() {
        return Vec::new();
    }
    let lines = file_lines(Some(file));
    candidates
        .into_iter()
        .filter(|anchor| lines.state(anchor) == Some(AnchorState::Valid))
        .collect()
}

fn anchor_contains(anchor: &Anchor, line: &Line) -> bool {
    let number = match anchor.side {
        Side::Old => line.old_no,
        Side::New => line.new_no,
    };
    number.is_some_and(|number| anchor.start <= number && number <= anchor.end)
}

fn changed_line_map(
    patch: &FileDiff,
    changed: Option<&ChangedSinceSeen>,
) -> BTreeMap<(Option<u32>, Option<u32>), bool> {
    let mut map = BTreeMap::new();
    let Some(changed) = changed else {
        return map;
    };
    for (offset, line) in patch.hunks.iter().flat_map(|hunk| &hunk.lines).enumerate() {
        let unseen = changed.new_lines.get(offset).copied().unwrap_or(true);
        map.insert((line.old_no, line.new_no), unseen);
    }
    map
}

fn seen_visibility(
    hunk_lines: &[Line],
    unseen: &BTreeMap<(Option<u32>, Option<u32>), bool>,
    anchors: &[&Anchor],
    composer: Option<&ComposerLines>,
) -> Vec<bool> {
    const CONTEXT: usize = 3;
    let mut visible = vec![false; hunk_lines.len()];
    for (index, line) in hunk_lines.iter().enumerate() {
        match unseen.get(&(line.old_no, line.new_no)) {
            Some(true) => {
                visible[index.saturating_sub(CONTEXT)..(index + CONTEXT + 1).min(hunk_lines.len())]
                    .fill(true);
            }
            Some(false) => {}
            None => visible[index] = true,
        }
    }
    for (index, line) in hunk_lines.iter().enumerate() {
        if anchors.iter().any(|anchor| anchor_contains(anchor, line))
            || composer.is_some_and(|composer| composer.contains(line))
        {
            visible[index] = true;
        }
    }
    let mut index = 0;
    while index < hunk_lines.len() {
        if hunk_lines[index].kind == LineKind::Context {
            index += 1;
            continue;
        }
        let start = index;
        let mut removed = false;
        let mut added = false;
        while index < hunk_lines.len() && hunk_lines[index].kind != LineKind::Context {
            match hunk_lines[index].kind {
                LineKind::Removed => removed = true,
                LineKind::Added => added = true,
                LineKind::Context => {}
            }
            index += 1;
        }
        if removed && added && visible[start..index].iter().any(|&shown| shown) {
            visible[start..index].fill(true);
        }
    }
    visible
}

const MIN_FOLD: usize = 4;

fn push_seen_lines(
    rows: &mut RowIndex,
    layout: DiffLayout,
    file: usize,
    (hunk, patch): (usize, &[Line]),
    lines: &[Line],
    visible: &[bool],
    revealed: Option<&BTreeSet<SeenGapKey>>,
) {
    let prefix = revealed.and_then(|_| context_prefix(patch, lines));
    let mut start = 0;
    for run in visible.chunk_by(|a, b| a == b) {
        let end = start + run.len();
        let show = run[0]
            || end - start < MIN_FOLD
            || revealed.zip(prefix).is_some_and(|(set, prefix)| {
                SeenGapKey::from_display(hunk, prefix, start, end)
                    .is_some_and(|gap| set.iter().any(|key| key.covers(gap)))
            });
        if show {
            push_lines(rows, layout, file, hunk, &lines[start..end], start);
        } else {
            rows.push(
                1,
                RowKind::SeenGap {
                    file,
                    hunk,
                    start,
                    end,
                    omitted: (end - start) as u32,
                },
            );
        }
        start = end;
    }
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
        | Row::SeenGap { .. }
        | Row::Tail { .. }
        | Row::FileHeader { .. }
        | Row::HunkHeader { .. }
        | Row::Fold { .. }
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
                old_mode: None,
                new_mode: None,
            }],
        }
    }

    #[test]
    fn an_outline_indexes_runs_only_when_find_needs_to_locate_a_match() {
        use crate::domain::workspace::{ChangeId, Revision};

        let body = 4096;
        let source = format!("it('works', () => {{\n{}}});", "  work();\n".repeat(body));
        let mut diff = synthetic_diff(
            source
                .lines()
                .enumerate()
                .map(|(i, text)| Line {
                    kind: LineKind::Added,
                    old_no: None,
                    new_no: Some((i + 1) as u32),
                    text: text.to_owned().into(),
                    no_newline: false,
                })
                .collect(),
        );
        let file = &mut diff.files[0];
        file.path = RepoPath::new("a.test.ts");
        file.additions = body as u32 + 2;
        file.hunks[0].new_len = file.additions;
        let outline = Outline::from_patch(file).expect("test outline");
        let workspace = Workspace {
            name: "a".into(),
            path: "/repo/a".into(),
            head: Revision {
                commit: diff.range.head.clone(),
                change: ChangeId::new("change"),
                description: String::new(),
            },
            is_default: false,
            kind: Default::default(),
            active_at: None,
        };
        let session = Session {
            open: BTreeMap::from([(outline.identity(&workspace, 0), true)]),
            ..Session::default()
        };
        let mut outlines = Outlines {
            loaded: BTreeMap::from([(0, Some(outline))]),
            ..Outlines::default()
        };
        let view = OutlineView {
            workspace: &workspace,
            outlines: &mut outlines,
            session: &session,
            drafts: &[],
            test_body: TestBody::Changes,
            composer: None,
        };
        let layout = DiffLayout::Unified;
        let mut rows = DiffRows::with_context(
            &diff,
            layout,
            &BTreeSet::new(),
            |_| true,
            |_| false,
            BTreeMap::new(),
            ContextViews {
                outline: Some(OutlineView {
                    outlines: &mut *view.outlines,
                    ..view
                }),
                seen: None,
            },
        );
        let indexed_runs = |rows: &DiffRows| {
            rows.outlines[&0]
                .find_rows
                .get()
                .map_or(0, |runs| runs.len())
        };
        let last = body as u32 + 2;
        assert_eq!(indexed_runs(&rows), 0);
        assert_eq!(rows.row_for_line(&diff, 0, Side::New, last), Some(body + 4));
        assert_eq!(
            indexed_runs(&rows),
            0,
            "ordinary use populated the find cache"
        );
        assert_eq!(rows.find_outline_row(0, Side::New, last), Some(body + 4));
        assert_eq!(
            indexed_runs(&rows),
            1,
            "one displayed run, not thousands of lines"
        );
        rows.rebuild_outline(0, layout, &view);
        assert_eq!(
            indexed_runs(&rows),
            0,
            "a rebuilt outline kept its old index"
        );
        assert_eq!(rows.find_outline_row(0, Side::New, 1), Some(3));
        assert_eq!(indexed_runs(&rows), 1);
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
    fn added_file_patch(lines: &[&str]) -> String {
        let mut patch = format!(
            "diff --git a/f.rs b/f.rs\nnew file mode 100644\n--- /dev/null\n+++ b/f.rs\n@@ -0,0 +1,{} @@\n",
            lines.len()
        );
        for line in lines {
            patch.push('+');
            patch.push_str(line);
            patch.push('\n');
        }
        patch
    }

    fn parsed_diff(patch: &str) -> Diff {
        Diff {
            range: DiffRange {
                base: CommitId::new("base"),
                head: CommitId::new("head"),
            },
            files: crate::domain::diff::parse_git_patch(patch).expect("fixture patch parses"),
        }
    }

    fn seen_rows(
        diff: &Diff,
        review: &WorkspaceReview,
        layout: DiffLayout,
        show_all: &BTreeSet<RepoPath>,
        revealed: &BTreeMap<RepoPath, BTreeSet<SeenGapKey>>,
        composer: Option<&ComposerLines>,
    ) -> DiffRows {
        let mut cache = SeenCache::default();
        DiffRows::with_context(
            diff,
            layout,
            &BTreeSet::new(),
            |_| true,
            |_| false,
            BTreeMap::new(),
            ContextViews {
                outline: None,
                seen: Some(SeenView {
                    review,
                    composer,
                    revealed,
                    show_all,
                    cache: &mut cache,
                }),
            },
        )
    }

    fn gaps(rows: &DiffRows) -> Vec<(usize, usize, u32)> {
        rows.rows
            .iter()
            .flat_map(|row| match row {
                Row::SeenGap {
                    start,
                    end,
                    omitted,
                    ..
                } => vec![(start, end, omitted)],
                Row::Fold { run, .. } => rows
                    .rows
                    .fold(run)
                    .into_iter()
                    .flat_map(|run| run.parts.iter())
                    .filter_map(|part| match part {
                        FoldPart::SeenGap {
                            start,
                            end,
                            omitted,
                            ..
                        } => Some((*start, *end, *omitted)),
                        _ => None,
                    })
                    .collect(),
                _ => Vec::new(),
            })
            .collect()
    }

    fn row_seen(rows: &DiffRows, row: usize) -> Option<(usize, usize, usize, u32)> {
        match rows.rows.get(row)? {
            Row::SeenGap {
                hunk,
                start,
                end,
                omitted,
                ..
            } => Some((hunk, start, end, omitted)),
            Row::Fold { run, .. } => {
                rows.rows
                    .fold(run)?
                    .parts
                    .iter()
                    .find_map(|part| match part {
                        FoldPart::SeenGap {
                            hunk,
                            start,
                            end,
                            omitted,
                        } => Some((*hunk, *start, *end, *omitted)),
                        _ => None,
                    })
            }
            _ => None,
        }
    }

    fn gap_row(rows: &DiffRows) -> Option<usize> {
        (0..rows.rows.len()).find(|&row| row_seen(rows, row).is_some())
    }

    fn visible_rows(rows: &DiffRows) -> Vec<Row> {
        rows.rows
            .iter()
            .filter(|row| matches!(row, Row::Line { .. } | Row::SplitLine { .. }))
            .collect()
    }

    fn seen_gaps(rows: &DiffRows) -> Vec<(usize, usize, usize, u32)> {
        rows.rows
            .iter()
            .flat_map(|row| match row {
                Row::SeenGap {
                    hunk,
                    start,
                    end,
                    omitted,
                    ..
                } => vec![(hunk, start, end, omitted)],
                Row::Fold { run, .. } => rows
                    .rows
                    .fold(run)
                    .into_iter()
                    .flat_map(|run| run.parts.iter())
                    .filter_map(|part| match part {
                        FoldPart::SeenGap {
                            hunk,
                            start,
                            end,
                            omitted,
                        } => Some((*hunk, *start, *end, *omitted)),
                        _ => None,
                    })
                    .collect(),
                _ => Vec::new(),
            })
            .collect()
    }

    fn line_of(kind: LineKind, text: &str, old_no: Option<u32>, new_no: Option<u32>) -> Line {
        Line {
            kind,
            old_no,
            new_no,
            text: text.to_owned().into(),
            no_newline: false,
        }
    }

    fn file_from_hunks(hunks: Vec<Vec<(LineKind, String)>>, content_fp: u64) -> Diff {
        let mut old_base = 1u32;
        let mut new_base = 1u32;
        let mut built = Vec::new();
        for lines in hunks {
            let mut old_no = old_base;
            let mut new_no = new_base;
            let mut old_len = 0;
            let mut new_len = 0;
            let mut out = Vec::new();
            for (kind, text) in lines {
                let line = match kind {
                    LineKind::Context => {
                        let line = line_of(kind, &text, Some(old_no), Some(new_no));
                        old_no += 1;
                        new_no += 1;
                        old_len += 1;
                        new_len += 1;
                        line
                    }
                    LineKind::Added => {
                        let line = line_of(kind, &text, None, Some(new_no));
                        new_no += 1;
                        new_len += 1;
                        line
                    }
                    LineKind::Removed => {
                        let line = line_of(kind, &text, Some(old_no), None);
                        old_no += 1;
                        old_len += 1;
                        line
                    }
                };
                out.push(line);
            }
            old_base = old_no + 5;
            new_base = new_no + 5;
            built.push(Hunk {
                old_start: old_base,
                old_len,
                new_start: new_base,
                new_len,
                heading: String::new(),
                lines: out,
            });
        }
        Diff {
            range: DiffRange {
                base: CommitId::new("base"),
                head: CommitId::new("head"),
            },
            files: vec![FileDiff {
                path: RepoPath::new("f.rs"),
                old_path: None,
                status: FileStatus::Modified,
                binary: false,
                hunks: built,
                additions: 0,
                deletions: 0,
                fingerprint: content_fp,
                content_fingerprint: content_fp,
                old_mode: None,
                new_mode: None,
            }],
        }
    }

    fn test_line_hash(line: &Line) -> u64 {
        let mut bytes = vec![match line.kind {
            LineKind::Context => 0,
            LineKind::Added => 1,
            LineKind::Removed => 2,
        }];
        bytes.extend_from_slice(line.text.as_bytes());
        bytes.push(u8::from(line.no_newline));
        crate::domain::diff::fnv1a_64(&bytes)
    }

    #[test]
    fn a_new_line_in_an_added_file_keeps_three_lines_and_folds_the_rest_in_both_layouts() {
        let before = parsed_diff(&added_file_patch(&[
            "l0", "l1", "l2", "l3", "l4", "l5", "l6", "l7", "l8", "l9",
        ]));
        let after = parsed_diff(&added_file_patch(&[
            "l0", "l1", "l2", "l3", "l4", "l5", "l6", "l7", "l8", "l9", "l10",
        ]));
        let mut review = WorkspaceReview::default();
        review.mark_seen(&before.files[0]);
        assert!(!review.is_seen(&after.files[0]));
        let empty_revealed = BTreeMap::new();
        let empty_show_all = BTreeSet::new();
        for layout in [DiffLayout::Unified, DiffLayout::Split] {
            let rows = seen_rows(
                &after,
                &review,
                layout,
                &empty_show_all,
                &empty_revealed,
                None,
            );
            assert_eq!(gaps(&rows), vec![(0, 7, 7)], "{layout:?}");
            assert_eq!(visible_rows(&rows).len(), 4, "{layout:?}");
            let info = rows.seen.get(&0).expect("seen summary");
            assert_eq!(info.new_count, 1);
            assert_eq!(info.gone_count, 0);
            assert!(info.can_toggle);
            assert!(!info.show_all);
        }
    }

    #[test]
    fn a_file_with_only_removed_lines_folds_with_a_summary_and_can_show_all() {
        let before = parsed_diff(&added_file_patch(&[
            "l0", "l1", "l2", "l3", "l4", "l5", "l6", "l7",
        ]));
        let after = parsed_diff(&added_file_patch(&["l0", "l1", "l4", "l5", "l6", "l7"]));
        let mut review = WorkspaceReview::default();
        review.mark_seen(&before.files[0]);
        let revealed = BTreeMap::new();
        let folded = seen_rows(
            &after,
            &review,
            DiffLayout::Unified,
            &BTreeSet::new(),
            &revealed,
            None,
        );
        let info = folded.seen.get(&0).expect("seen summary");
        assert_eq!(info.new_count, 0);
        assert_eq!(info.gone_count, 2);
        assert!(info.can_toggle);
        assert_eq!(gaps(&folded), vec![(0, 6, 6)]);
        assert!(visible_rows(&folded).is_empty());

        let show_all = BTreeSet::from([RepoPath::new("f.rs")]);
        let all = seen_rows(
            &after,
            &review,
            DiffLayout::Unified,
            &show_all,
            &revealed,
            None,
        );
        assert!(gaps(&all).is_empty());
        assert_eq!(visible_rows(&all).len(), 6);
        assert!(all.seen.get(&0).expect("seen summary").show_all);
    }

    #[test]
    fn drafts_and_an_open_comment_editor_are_never_folded() {
        let before = parsed_diff(&added_file_patch(&[
            "l0", "l1", "l2", "l3", "l4", "l5", "l6", "l7", "l8", "l9",
        ]));
        let after = parsed_diff(&added_file_patch(&[
            "l0", "l1", "l2", "l3", "l4", "l5", "l6", "l7", "l8", "l9", "l10",
        ]));
        let mut review = WorkspaceReview::default();
        review.mark_seen(&before.files[0]);
        review.drafts.push(Comment {
            id: "d1".into(),
            target: Target::Lines(Anchor {
                path: RepoPath::new("f.rs"),
                side: Side::New,
                start: 1,
                end: 1,
                excerpt: "l0".into(),
                following_lines: Vec::new(),
                context_base: None,
                old_path: None,
            }),
            body: "review".into(),
            reply_to: None,
            made_at: CommitId::new("head"),
        });
        let revealed = BTreeMap::new();
        let drafted = seen_rows(
            &after,
            &review,
            DiffLayout::Unified,
            &BTreeSet::new(),
            &revealed,
            None,
        );
        assert_eq!(gaps(&drafted), vec![(1, 7, 6)]);
        assert!(visible_rows(&drafted).contains(&Row::Line {
            file: 0,
            hunk: 0,
            line: 0,
        }));

        let composer = ComposerLines {
            range: after.range.clone(),
            path: RepoPath::new("f.rs"),
            side: Side::New,
            lines: 2..=2,
        };
        let edited = seen_rows(
            &after,
            &review,
            DiffLayout::Unified,
            &BTreeSet::new(),
            &revealed,
            Some(&composer),
        );
        assert_eq!(gaps(&edited), vec![(2, 7, 5)]);
        assert_eq!(visible_rows(&edited).len(), 6);
    }

    #[test]
    fn runs_shorter_than_four_lines_are_not_folded() {
        let before = parsed_diff(&added_file_patch(&["l0", "l1", "l2", "l3", "l4", "l5"]));
        let after = parsed_diff(&added_file_patch(&[
            "l0", "l1", "l2", "new", "l3", "l4", "l5",
        ]));
        let mut review = WorkspaceReview::default();
        review.mark_seen(&before.files[0]);
        for layout in [DiffLayout::Unified, DiffLayout::Split] {
            let rows = seen_rows(
                &after,
                &review,
                layout,
                &BTreeSet::new(),
                &BTreeMap::new(),
                None,
            );
            assert!(gaps(&rows).is_empty(), "{layout:?}");
            assert_eq!(visible_rows(&rows).len(), 7, "{layout:?}");
        }
    }

    #[test]
    fn a_visible_line_in_a_mixed_block_keeps_the_whole_block() {
        let old: Vec<(LineKind, String)> = std::iter::once((LineKind::Context, "top".into()))
            .chain((0..10).map(|i| (LineKind::Removed, format!("old{i}"))))
            .chain((0..10).map(|i| (LineKind::Added, format!("same{i}"))))
            .chain(std::iter::once((LineKind::Context, "bottom".into())))
            .collect();
        let mut new = old.clone();
        new[12] = (LineKind::Added, "changed".into());
        let before = file_from_hunks(vec![old], 1);
        let after = file_from_hunks(vec![new], 2);
        let mut review = WorkspaceReview::default();
        review.mark_seen(&before.files[0]);
        let changed = review.changed_since_seen(&after.files[0]).expect("changed");
        assert_eq!(changed.new_count, 1);
        assert_eq!(changed.gone_count, 1);
        for layout in [DiffLayout::Unified, DiffLayout::Split] {
            let rows = seen_rows(
                &after,
                &review,
                layout,
                &BTreeSet::new(),
                &BTreeMap::new(),
                None,
            );
            assert!(gaps(&rows).is_empty(), "{layout:?}");
            let expected = if layout == DiffLayout::Unified {
                22
            } else {
                12
            };
            assert_eq!(visible_rows(&rows).len(), expected, "{layout:?}");
        }
    }

    #[test]
    fn an_unmatched_context_line_is_visible_with_three_lines_around_it() {
        let mut old = Vec::new();
        for i in 0..10 {
            old.push((LineKind::Context, format!("c{i}")));
        }
        old.push((LineKind::Removed, "old".into()));
        old.push((LineKind::Added, "new".into()));
        for i in 10..20 {
            old.push((LineKind::Context, format!("c{i}")));
        }
        let mut new = old.clone();
        new[5] = (LineKind::Context, "c5 changed".into());
        new.insert(12, (LineKind::Added, "extra".into()));
        let before = file_from_hunks(vec![old], 1);
        let after = file_from_hunks(vec![new], 2);
        let mut review = WorkspaceReview::default();
        review.mark_seen(&before.files[0]);
        let changed = review.changed_since_seen(&after.files[0]).expect("changed");
        assert!(changed.new_lines[5]);
        assert_eq!(changed.new_count, 1);
        assert_eq!(changed.gone_count, 0);
        for layout in [DiffLayout::Unified, DiffLayout::Split] {
            let rows = seen_rows(
                &after,
                &review,
                layout,
                &BTreeSet::new(),
                &BTreeMap::new(),
                None,
            );
            assert_eq!(gaps(&rows), vec![(16, 23, 7)], "{layout:?}");
            for line in 2..=8 {
                let row = if layout == DiffLayout::Unified {
                    Row::Line {
                        file: 0,
                        hunk: 0,
                        line,
                    }
                } else {
                    Row::SplitLine {
                        file: 0,
                        hunk: 0,
                        left: Some(line),
                        right: Some(line),
                    }
                };
                assert!(rows.rows.iter().any(|candidate| candidate == row));
            }
        }
    }

    #[test]
    fn the_64_bit_line_hash_does_not_collide_on_the_known_pair() {
        let before = parsed_diff(&added_file_patch(&["const n = 0x32962731e26db35f;"]));
        let after = parsed_diff(&added_file_patch(&["const n = 0x2ceeb213681b5335;"]));
        let mut review = WorkspaceReview::default();
        review.mark_seen(&before.files[0]);
        let changed = review.changed_since_seen(&after.files[0]).expect("changed");
        assert_eq!(changed.new_count, 1);
        assert_eq!(changed.gone_count, 1);
        assert_eq!(changed.new_lines, vec![true]);
        let rows = seen_rows(
            &after,
            &review,
            DiffLayout::Unified,
            &BTreeSet::new(),
            &BTreeMap::new(),
            None,
        );
        assert!(gaps(&rows).is_empty());
        assert_eq!(visible_rows(&rows).len(), 1);
    }

    #[test]
    fn opening_a_seen_gap_reveals_its_lines_after_a_rebuild() {
        let before = parsed_diff(&added_file_patch(&[
            "l0", "l1", "l2", "l3", "l4", "l5", "l6", "l7", "l8", "l9",
        ]));
        let after = parsed_diff(&added_file_patch(&[
            "l0", "l1", "l2", "l3", "l4", "l5", "l6", "l7", "l8", "l9", "l10",
        ]));
        let mut review = WorkspaceReview::default();
        review.mark_seen(&before.files[0]);
        let empty = seen_rows(
            &after,
            &review,
            DiffLayout::Unified,
            &BTreeSet::new(),
            &BTreeMap::new(),
            None,
        );
        assert_eq!(gaps(&empty), vec![(0, 7, 7)]);
        let (_, key) = empty
            .seen_gap_key(&after, gap_row(&empty).expect("seen gap row"))
            .unwrap();
        let revealed = BTreeMap::from([(RepoPath::new("f.rs"), BTreeSet::from([key]))]);
        for layout in [DiffLayout::Unified, DiffLayout::Split] {
            let opened = seen_rows(&after, &review, layout, &BTreeSet::new(), &revealed, None);
            assert!(gaps(&opened).is_empty(), "{layout:?}");
            assert_eq!(visible_rows(&opened).len(), 11, "{layout:?}");
        }
    }

    #[test]
    fn generated_sequences_never_fold_unseen_lines_and_agree_across_layouts() {
        let alphabet = ["a", "b", "}", "", "else {", "return;"];
        let mut seed = 0x1234_5678_9abc_def0_u64;
        let mut next = || {
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            seed
        };
        for case in 0..40 {
            let hunk_count = 1 + (next() % 3) as usize;
            let mut old_hunks = Vec::new();
            for _ in 0..hunk_count {
                let len = 8 + (next() % 24) as usize;
                let mut lines = Vec::new();
                for _ in 0..len {
                    let kind = match next() % 5 {
                        0 => LineKind::Removed,
                        1 | 2 => LineKind::Added,
                        _ => LineKind::Context,
                    };
                    lines.push((
                        kind,
                        alphabet[(next() % alphabet.len() as u64) as usize].to_string(),
                    ));
                }
                old_hunks.push(lines);
            }
            let mut new_hunks = old_hunks.clone();
            for (index, hunk) in new_hunks.iter_mut().enumerate() {
                match (next() + index as u64) % 5 {
                    0 => {
                        let at = (next() as usize) % hunk.len().max(1);
                        let at = at.min(hunk.len());
                        hunk.insert(at.min(hunk.len()), (LineKind::Added, "inserted".into()));
                    }
                    1 if hunk.len() > 2 => {
                        let at = (next() as usize) % hunk.len();
                        hunk.remove(at);
                    }
                    2 if hunk.len() > 4 => {
                        let at = (next() as usize) % (hunk.len() - 2);
                        hunk.swap(at, at + 2);
                    }
                    3 => {
                        if let Some((kind, text)) =
                            hunk.iter_mut().find(|(kind, _)| *kind == LineKind::Context)
                        {
                            *text = format!("{text} changed");
                            let _ = kind;
                        }
                        hunk.push((LineKind::Added, format!("extra{case}")));
                    }
                    _ => {
                        hunk.push((LineKind::Added, "tail".into()));
                    }
                }
            }
            let before = file_from_hunks(old_hunks, 10 + case as u64);
            let after = file_from_hunks(new_hunks, 1000 + case as u64);
            let recorded: Vec<u64> = before.files[0]
                .hunks
                .iter()
                .flat_map(|hunk| &hunk.lines)
                .map(test_line_hash)
                .collect();
            let mut review = WorkspaceReview::default();
            review.mark_seen(&before.files[0]);
            let mut layout_gaps = Vec::new();
            for layout in [DiffLayout::Unified, DiffLayout::Split] {
                let rows = seen_rows(
                    &after,
                    &review,
                    layout,
                    &BTreeSet::new(),
                    &BTreeMap::new(),
                    None,
                );
                let found = seen_gaps(&rows);
                for &(_, start, end, _) in &found {
                    assert!(end - start >= 4, "case {case}: short gap in {layout:?}");
                }
                let hidden: Vec<u64> = found
                    .iter()
                    .flat_map(|&(hunk, start, end, _)| {
                        after.files[0].hunks[hunk].lines[start..end]
                            .iter()
                            .map(test_line_hash)
                    })
                    .collect();
                let mut cursor = 0;
                for hash in hidden {
                    while cursor < recorded.len() && recorded[cursor] != hash {
                        cursor += 1;
                    }
                    assert!(
                        cursor < recorded.len(),
                        "case {case}: folded an unseen line in {layout:?}"
                    );
                    cursor += 1;
                }
                layout_gaps.push((found, rows));
            }
            assert_eq!(
                layout_gaps[0].0, layout_gaps[1].0,
                "case {case}: layouts disagree"
            );
            let _ = layout_gaps[0].1.rows.len();
        }
        let prefix: Vec<(LineKind, String)> = (0..20)
            .map(|i| (LineKind::Added, format!("prefix{i}")))
            .collect();
        let suffix: Vec<(LineKind, String)> = (0..20)
            .map(|i| (LineKind::Added, format!("suffix{i}")))
            .collect();
        let mut old = prefix.clone();
        old.extend((0..1101).map(|i| (LineKind::Added, format!("old{i}"))));
        old.extend(suffix.clone());
        let mut new = prefix;
        new.extend((0..1101).map(|i| (LineKind::Added, format!("new{i}"))));
        new.extend(suffix);
        let before = file_from_hunks(vec![old], 7);
        let after = file_from_hunks(vec![new], 8);
        let recorded: Vec<u64> = before.files[0]
            .hunks
            .iter()
            .flat_map(|hunk| &hunk.lines)
            .map(test_line_hash)
            .collect();
        let mut review = WorkspaceReview::default();
        review.mark_seen(&before.files[0]);
        let mut unified_gaps = None;
        for layout in [DiffLayout::Unified, DiffLayout::Split] {
            let rows = seen_rows(
                &after,
                &review,
                layout,
                &BTreeSet::new(),
                &BTreeMap::new(),
                None,
            );
            let found = seen_gaps(&rows);
            if let Some(previous) = &unified_gaps {
                assert_eq!(previous, &found);
            } else {
                unified_gaps = Some(found.clone());
            }
            let hidden: Vec<u64> = found
                .iter()
                .flat_map(|&(hunk, start, end, _)| {
                    after.files[0].hunks[hunk].lines[start..end]
                        .iter()
                        .map(test_line_hash)
                })
                .collect();
            let mut cursor = 0;
            for hash in hidden {
                while cursor < recorded.len() && recorded[cursor] != hash {
                    cursor += 1;
                }
                assert!(cursor < recorded.len());
                cursor += 1;
            }
        }
    }
    fn seen_rows_projected(
        diff: &Diff,
        review: &WorkspaceReview,
        layout: DiffLayout,
        expanded: BTreeMap<usize, crate::app::context::ExpandedFile>,
        revealed: &BTreeMap<RepoPath, BTreeSet<SeenGapKey>>,
    ) -> DiffRows {
        let mut cache = SeenCache::default();
        DiffRows::with_context(
            diff,
            layout,
            &BTreeSet::new(),
            |_| true,
            |_| false,
            expanded,
            ContextViews {
                outline: None,
                seen: Some(SeenView {
                    review,
                    composer: None,
                    revealed,
                    show_all: &BTreeSet::new(),
                    cache: &mut cache,
                }),
            },
        )
    }

    fn expanded_fixture() -> (Diff, Diff, String) {
        let old_patch = "diff --git a/f.rs b/f.rs\n--- a/f.rs\n+++ b/f.rs\n@@ -2,13 +2,13 @@\n l2\n l3\n l4\n l5\n l6\n l7\n l8\n l9\n l10\n l11\n-old12\n+new12\n l13\n l14\n";
        let new_patch = "diff --git a/f.rs b/f.rs\n--- a/f.rs\n+++ b/f.rs\n@@ -2,13 +2,14 @@\n l2\n l3\n l4\n l5\n l6\n l7\n l8\n l9\n l10\n l11\n-old12\n+new12\n+extra\n l13\n l14\n";
        let source =
            "l1\nl2\nl3\nl4\nl5\nl6\nl7\nl8\nl9\nl10\nl11\nold12\nl13\nl14\nl15\nl16\n".to_string();
        (parsed_diff(old_patch), parsed_diff(new_patch), source)
    }

    #[test]
    fn expanded_context_is_visible_and_opened_gaps_survive_it() {
        let (before, after, source) = expanded_fixture();
        let mut review = WorkspaceReview::default();
        review.mark_seen(&before.files[0]);
        for layout in [DiffLayout::Unified, DiffLayout::Split] {
            let rows = seen_rows(
                &after,
                &review,
                layout,
                &BTreeSet::new(),
                &BTreeMap::new(),
                None,
            );
            assert_eq!(gaps(&rows), vec![(0, 9, 9)], "{layout:?}");
            let (_, key) = rows
                .seen_gap_key(&after, gap_row(&rows).expect("seen gap row"))
                .unwrap();
            let expanded =
                crate::app::context::expand(&after.files[0], 0, &source).expect("context expands");
            let with_context = seen_rows_projected(
                &after,
                &review,
                layout,
                BTreeMap::from([(0, expanded.clone())]),
                &BTreeMap::new(),
            );
            assert_eq!(gaps(&with_context), vec![(1, 10, 9)], "{layout:?}");
            assert!(with_context.rows.iter().any(|row| matches!(
                row,
                Row::Line {
                    file: 0,
                    line: 0,
                    ..
                } | Row::SplitLine {
                    file: 0,
                    left: Some(0),
                    right: Some(0),
                    ..
                }
            )));
            let revealed = BTreeMap::from([(RepoPath::new("f.rs"), BTreeSet::from([key]))]);
            let opened = seen_rows_projected(
                &after,
                &review,
                layout,
                BTreeMap::from([(0, expanded)]),
                &revealed,
            );
            assert!(gaps(&opened).is_empty(), "{layout:?}");
            let gap = gap_row(&rows).expect("gap row");
            let restored = with_context
                .restore_after_context(&rows, &after, gap)
                .expect("gap survives context");
            assert!(matches!(
                with_context.rows.get(restored.row),
                Some(Row::Line { line: 0, .. } | Row::SplitLine { right: Some(0), .. })
            ));
            let line = if layout == DiffLayout::Unified {
                Row::Line {
                    file: 0,
                    hunk: 0,
                    line: 13,
                }
            } else {
                Row::SplitLine {
                    file: 0,
                    hunk: 0,
                    left: Some(13),
                    right: Some(13),
                }
            };
            let reader = rows
                .rows
                .iter()
                .position(|row| row == line)
                .expect("line row");
            let restored = with_context
                .restore_after_context(&rows, &after, reader)
                .expect("line survives context");
            assert!(
                matches!(
                    with_context.rows.get(restored.row),
                    Some(Row::Line { line: 14, .. } | Row::SplitLine { left: Some(14), .. })
                ),
                "{layout:?}: {:?}",
                with_context.rows.get(restored.row)
            );
        }
    }

    #[test]
    fn a_line_hidden_by_a_rebuild_lands_on_the_gap_that_holds_it() {
        let before = parsed_diff(&added_file_patch(&[
            "l0", "l1", "l2", "l3", "l4", "l5", "l6", "l7", "l8", "l9",
        ]));
        let after = parsed_diff(&added_file_patch(&[
            "l0", "l1", "l2", "l3", "l4", "l5", "l6", "l7", "l8", "l9", "l10",
        ]));
        let mut review = WorkspaceReview::default();
        review.mark_seen(&before.files[0]);
        let composer = ComposerLines {
            range: after.range.clone(),
            path: RepoPath::new("f.rs"),
            side: Side::New,
            lines: 1..=1,
        };
        for layout in [DiffLayout::Unified, DiffLayout::Split] {
            let shown = seen_rows(
                &after,
                &review,
                layout,
                &BTreeSet::new(),
                &BTreeMap::new(),
                Some(&composer),
            );
            let line0 = if layout == DiffLayout::Unified {
                Row::Line {
                    file: 0,
                    hunk: 0,
                    line: 0,
                }
            } else {
                Row::SplitLine {
                    file: 0,
                    hunk: 0,
                    left: None,
                    right: Some(0),
                }
            };
            let reader = shown
                .rows
                .iter()
                .position(|row| row == line0)
                .expect("line 0 visible");
            let hidden = seen_rows(
                &after,
                &review,
                layout,
                &BTreeSet::new(),
                &BTreeMap::new(),
                None,
            );
            let restored = hidden
                .restore_after_rebuild(&shown, &after, reader)
                .expect("line maps to gap");
            assert_eq!(
                row_seen(&hidden, restored.row).map(|(_, start, end, _)| (start, end)),
                Some((0, 7)),
                "{layout:?}: {:?}",
                hidden.rows.get(restored.row)
            );
        }
    }

    #[test]
    fn refresh_keeps_the_same_interior_line_when_its_hunk_shifts() {
        let patch = |start| {
            parsed_diff(&format!(
                "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -{start},3 +{start},3 @@\n first\n-old\n+distinct\n last\n"
            ))
        };
        let old = patch(10);
        let new = patch(11);
        for layout in [DiffLayout::Unified, DiffLayout::Split] {
            let before = DiffRows::build(&old, layout, &BTreeSet::new());
            let after = DiffRows::build(&new, layout, &BTreeSet::new());
            let reader = before
                .rows
                .iter()
                .position(|row| {
                    matches!(
                        row,
                        Row::Line { line: 2, .. } | Row::SplitLine { right: Some(2), .. }
                    )
                })
                .unwrap();
            let restored = after
                .restore_reading(&before, &old, &new, reader, &mut None)
                .unwrap();
            let line = match after.rows.get(restored.row).unwrap() {
                Row::Line { line, .. }
                | Row::SplitLine {
                    right: Some(line), ..
                } => line,
                row => panic!("expected a line, got {row:?}"),
            };
            assert_eq!(
                new.files[0].hunks[0].lines[line].text.as_str(),
                "distinct",
                "{layout:?}"
            );
        }
    }

    #[test]
    fn a_new_identical_hunk_above_does_not_take_the_reading_position() {
        let hunk = |start| format!("@@ -{start},3 +{start},3 @@\n first\n-old\n+new\n last\n");
        let patch = |hunks: String| {
            parsed_diff(&format!(
                "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n{hunks}"
            ))
        };
        let old = patch(hunk(50));
        let new = patch(hunk(10) + &hunk(50));
        for layout in [DiffLayout::Unified, DiffLayout::Split] {
            let before = DiffRows::build(&old, layout, &BTreeSet::new());
            let after = DiffRows::build(&new, layout, &BTreeSet::new());
            let reader = before
                .rows
                .iter()
                .position(|row| matches!(row, Row::Line { .. } | Row::SplitLine { .. }))
                .unwrap();
            let restored = after
                .restore_reading(&before, &old, &new, reader, &mut None)
                .unwrap();
            assert!(
                matches!(
                    after.rows.get(restored.row),
                    Some(Row::Line { hunk: 1, .. } | Row::SplitLine { hunk: 1, .. })
                ),
                "{layout:?}"
            );
        }
    }

    #[test]
    fn a_refresh_never_moves_the_reader_to_another_file() {
        let old = parsed_diff(
            "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1,3 +1,3 @@\n a1\n-old\n+new\n a3\ndiff --git a/b.rs b/b.rs\n--- a/b.rs\n+++ b/b.rs\n@@ -1 +1 @@\n-b1\n+b2\n",
        );
        let new = parsed_diff(
            "diff --git a/a.rs b/a.rs\n--- a/a.rs\n+++ b/a.rs\n@@ -1,2 +1,2 @@\n a1\n-older\n+newer\ndiff --git a/b.rs b/b.rs\n--- a/b.rs\n+++ b/b.rs\n@@ -1 +1 @@\n-b1\n+b2\n",
        );
        let before = DiffRows::build(&old, DiffLayout::Unified, &BTreeSet::new());
        let after = DiffRows::build(&new, DiffLayout::Unified, &BTreeSet::new());
        let reader = before
            .rows
            .iter()
            .position(|row| matches!(row, Row::Line { file: 0, .. }))
            .expect("line in first file");
        let restored = after
            .restore_reading(&before, &old, &new, reader, &mut None)
            .expect("stays in its file");
        assert_eq!(
            after.file_at(restored.row),
            Some(0),
            "line removed in the refresh lands on its file, not another"
        );
    }
}
