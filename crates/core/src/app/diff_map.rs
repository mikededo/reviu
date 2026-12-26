use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use serde::Serialize;

use crate::app::diff_rows::{DiffRows, FoldPart, Row};
use crate::app::state::{AppState, Comparison, OpenWorkspace, WorkspaceEntry};
use crate::app::test_outline::Status as TestStatus;
use crate::app::view::draft_anchor_current;
use crate::app::view::sent_code::{Evidence, SentDiff};
use crate::domain::diff::{Diff, Line, LineKind};
use crate::domain::review::{FileLines, Side, Target, WorkspaceReview, file_lines};
use crate::domain::workspace::CommitId;

pub const MAP_BUCKETS: usize = 256;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct MapBucket {
    pub added: bool,
    pub removed: bool,
    pub comment: bool,
    pub seen: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DiffMap {
    pub rows: usize,
    pub buckets: Vec<MapBucket>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct MapCache {
    project: PathBuf,
    workspace: String,
    checkout: CommitId,
    task: bool,
    diff: Arc<Diff>,
    rows: Arc<DiffRows>,
    comments: Vec<CommentAnchor>,
    map: Arc<DiffMap>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct CommentAnchor {
    target: Target,
    draft_commit: Option<CommitId>,
}

fn comments(review: &WorkspaceReview) -> impl Iterator<Item = (&Target, Option<&CommitId>)> {
    review
        .drafts
        .iter()
        .map(|comment| (&comment.target, Some(&comment.made_at)))
        .chain(
            review
                .sent_comments
                .iter()
                .map(|sent| (&sent.comment.target, None)),
        )
        .filter(|(target, _)| !matches!(target, Target::Guide { .. }))
}

#[derive(Default)]
struct FileComments {
    header: bool,
    lines: HashMap<(Side, u32), bool>,
}

impl FileComments {
    fn mark(&mut self, line: &Line, hidden: bool, bucket: &mut MapBucket) {
        for (side, number) in [(Side::Old, line.old_no), (Side::New, line.new_no)] {
            if let Some(number) = number {
                let key = (side, number);
                if self
                    .lines
                    .get(&key)
                    .is_some_and(|&current| current || hidden)
                {
                    self.lines.remove(&key);
                    bucket.comment = true;
                }
            }
        }
    }
}

fn comment_locations(
    open: &OpenWorkspace,
    diff: &Diff,
    entry: &WorkspaceEntry,
) -> HashMap<usize, FileComments> {
    let mut anchors = comments(&entry.review).peekable();
    if anchors.peek().is_none() {
        return HashMap::new();
    }
    let resolve = |path: &str| open.rows.file_for_path(path);
    let mut lines: HashMap<usize, FileLines<'_>> = HashMap::new();
    let mut sent = None;
    let mut locations: HashMap<usize, FileComments> = HashMap::new();
    for (target, draft_commit) in anchors {
        match target {
            Target::File(path) => {
                if let Some(file) = resolve(path.as_str()) {
                    locations.entry(file).or_default().header = true;
                }
            }
            Target::Lines(anchor) => {
                let Some(file) = resolve(anchor.path.as_str()) else {
                    continue;
                };
                let (number, current) = if let Some(commit) = draft_commit {
                    let current = draft_anchor_current(
                        lines
                            .entry(file)
                            .or_insert_with(|| file_lines(open.anchor_file(file))),
                        anchor,
                        commit,
                        &diff.range,
                        true,
                    );
                    (anchor.end, current)
                } else {
                    let evidence = sent
                        .get_or_insert_with(|| SentDiff::new(open, &entry.workspace.head.commit))
                        .as_mut()
                        .map_or(Evidence::Unknown, |diff| diff.evidence(anchor));
                    match evidence {
                        Evidence::Unchanged(line) => (line, true),
                        Evidence::Changed | Evidence::Unknown => (anchor.start, false),
                    }
                };
                let visible = locations
                    .entry(file)
                    .or_default()
                    .lines
                    .entry((anchor.side, number))
                    .or_default();
                *visible |= current;
            }
            Target::Guide { .. } => {}
        }
    }
    locations
}

fn file_of(row: Row) -> usize {
    match row {
        Row::TestHeader { file, .. }
        | Row::Test { file, .. }
        | Row::FileHeader { file }
        | Row::Tail { file }
        | Row::HunkHeader { file, .. }
        | Row::Fold { file, .. }
        | Row::TestGap { file, .. }
        | Row::SeenGap { file, .. }
        | Row::Line { file, .. }
        | Row::SplitLine { file, .. }
        | Row::Note { file, .. } => file,
    }
}

fn mark_line(bucket: &mut MapBucket, comments: &mut FileComments, line: &Line) {
    bucket.added |= line.kind == LineKind::Added;
    bucket.removed |= line.kind == LineKind::Removed;
    if !comments.lines.is_empty() {
        comments.mark(line, false, bucket);
    }
}

fn mark_hidden<'a>(
    bucket: &mut MapBucket,
    comments: &mut FileComments,
    lines: impl Iterator<Item = &'a Line>,
) {
    if !comments.lines.is_empty() {
        for line in lines {
            comments.mark(line, true, bucket);
        }
    }
}

fn build(open: &OpenWorkspace, diff: &Diff, entry: &WorkspaceEntry) -> DiffMap {
    let rows = &open.rows;
    let row_count = rows.rows.len();
    let bucket_count = row_count.min(MAP_BUCKETS);
    let mut buckets = vec![
        MapBucket {
            seen: true,
            ..MapBucket::default()
        };
        bucket_count
    ];
    let mut locations = comment_locations(open, diff, entry);
    let mut active_file = usize::MAX;
    let mut header_bucket = 0;
    let mut seen = false;
    let mut displayed = None;
    let mut comments = FileComments::default();
    let mut iter = rows.rows.iter().enumerate().peekable();
    while let Some((index, row)) = iter.next() {
        let file = file_of(row);
        let at = index * bucket_count / row_count;
        if file != active_file {
            if !comments.lines.is_empty() {
                buckets[header_bucket].comment = true;
            }
            active_file = file;
            header_bucket = at;
            displayed = rows.file(diff, file);
            seen = entry
                .review
                .is_seen_in(&diff.files[file], open.comparison == Comparison::Task);
            comments = locations.remove(&file).unwrap_or_default();
        }
        let bucket = &mut buckets[at];
        bucket.seen &= seen;
        let Some(source) = displayed else { continue };
        match row {
            Row::FileHeader { .. } => {
                bucket.comment |= comments.header;
                let hidden_body = !iter.peek().is_some_and(|&(_, next)| {
                    file_of(next) == file && !matches!(next, Row::Note { .. })
                });
                if hidden_body {
                    bucket.added |= source.additions > 0;
                    bucket.removed |= source.deletions > 0;
                }
            }
            Row::Line { hunk, line, .. } => {
                mark_line(bucket, &mut comments, &source.hunks[hunk].lines[line])
            }
            Row::SplitLine {
                hunk, left, right, ..
            } => {
                for line in [left, right].into_iter().flatten() {
                    mark_line(bucket, &mut comments, &source.hunks[hunk].lines[line]);
                }
            }
            Row::Test { index, open, .. } => {
                let outline = &rows.outlines[&file];
                let test = &outline.tests[index];
                bucket.added |= test.additions > 0 || test.status == TestStatus::Added;
                bucket.removed |= test.deletions > 0 || test.status == TestStatus::Removed;
                if !open {
                    mark_hidden(
                        bucket,
                        &mut comments,
                        source.hunks[outline.hunks(index)]
                            .iter()
                            .flat_map(|hunk| &hunk.lines),
                    );
                }
            }
            Row::TestGap {
                hunk, start, end, ..
            }
            | Row::SeenGap {
                hunk, start, end, ..
            } => {
                mark_hidden(
                    bucket,
                    &mut comments,
                    source.hunks[hunk].lines[start..end].iter(),
                );
            }
            Row::Fold { run, .. } => {
                for part in rows.rows.fold(run).iter().flat_map(|run| &run.parts) {
                    if let FoldPart::TestGap { hunk, start, end }
                    | FoldPart::SeenGap {
                        hunk, start, end, ..
                    } = part
                    {
                        let lines = &source.hunks[*hunk].lines[*start..*end];
                        mark_hidden(bucket, &mut comments, lines.iter());
                    }
                }
            }
            Row::TestHeader { .. }
            | Row::Tail { .. }
            | Row::HunkHeader { .. }
            | Row::Note { .. } => {}
        }
    }
    if !comments.lines.is_empty() {
        buckets[header_bucket].comment = true;
    }
    DiffMap {
        rows: row_count,
        buckets,
    }
}

pub fn diff_map(state: &AppState) -> Option<Arc<DiffMap>> {
    state.map_cache.as_ref().map(|cache| Arc::clone(&cache.map))
}

#[cfg(feature = "test-counters")]
pub fn map_builds(state: &AppState) -> usize {
    state.map_builds
}

pub(super) fn refresh(state: &mut AppState) {
    let Some((project, open, diff, entry)) = state.repo.ready().and_then(|repo| {
        let open = state.open.as_ref()?;
        let entry = state
            .workspaces
            .iter()
            .find(|entry| entry.workspace.name == open.name)?;
        Some((&repo.root, open, open.diff.ready()?, entry))
    }) else {
        state.map_cache = None;
        return;
    };
    let task = open.comparison == Comparison::Task;
    let checkout = &entry.workspace.head.commit;
    if let Some(cache) = &state.map_cache
        && cache.project == *project
        && cache.workspace == open.name
        && cache.checkout == *checkout
        && cache.task == task
        && Arc::ptr_eq(&cache.diff, diff)
        && Arc::ptr_eq(&cache.rows, &open.rows)
        && cache
            .comments
            .iter()
            .map(|comment| (&comment.target, comment.draft_commit.as_ref()))
            .eq(comments(&entry.review))
    {
        return;
    }
    #[cfg(feature = "test-counters")]
    {
        state.map_builds += 1;
    }
    state.map_cache = Some(MapCache {
        project: project.clone(),
        workspace: open.name.clone(),
        checkout: checkout.clone(),
        task,
        diff: Arc::clone(diff),
        rows: Arc::clone(&open.rows),
        comments: comments(&entry.review)
            .map(|(target, draft_commit)| CommentAnchor {
                target: target.clone(),
                draft_commit: draft_commit.cloned(),
            })
            .collect(),
        map: Arc::new(build(open, diff, entry)),
    });
}
