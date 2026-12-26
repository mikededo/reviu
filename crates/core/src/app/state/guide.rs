use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::Serialize;

use crate::app::context;
use crate::app::guide_author::shell_quote;
use crate::app::guide_view::RequestView;
use crate::domain::diff::{Diff, FileDiff, FileStatus, LineKind};
use crate::domain::guide::{CodeRef, Guide, GuideDraft, GuideSource, Stop};
use crate::domain::review::{GuideRequest, ReviewStatus, Side, StopFingerprint, StopMark, Target};
use crate::domain::settings::{FileKind, file_kind};
use crate::domain::workspace::{DiffRange, Repo, RepoPath, Workspace};
use crate::ports::{PortError, Snapshot, ThreadInfo, ThreadMessage, Vcs};

use super::{
    AppState, DeferredDelivery, Effect, Msg, NoticeKind, OpenWorkspace, Ports, Route, Tab,
    WorkspaceEntry, WorkspaceIdentity, same_checkout,
};

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(tag = "list", rename_all = "snake_case")]
pub enum CodeKey {
    Change {
        stop: String,
        change: usize,
        index: usize,
    },
    Tests {
        stop: String,
        index: usize,
    },
    More {
        stop: String,
        index: usize,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CodeCell {
    pub number: u32,
    pub kind: LineKind,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum CodeRow {
    Gap,
    Line {
        left: Option<CodeCell>,
        right: Option<CodeCell>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ResolvedCode {
    pub rows: Vec<CodeRow>,
    pub saved: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct OtherFile {
    pub path: RepoPath,
    /// Its place in the diff on screen, which the view fills in.
    pub file: Option<usize>,
    pub additions: u32,
    pub deletions: u32,
    pub note: Option<String>,
    pub kind: Option<FileKind>,
    pub status: FileStatus,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ResolvedGuide {
    pub guide: Guide,
    pub code: BTreeMap<CodeKey, ResolvedCode>,
    pub fingerprints: BTreeMap<String, StopMark>,
    /// The changed files no stop shows code from.
    pub files: Vec<OtherFile>,
    /// How many changed files the stops show code from.
    pub explained: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub enum GuideLoad {
    #[default]
    Idle,
    Loading,
    Missing,
    Ready(Arc<ResolvedGuide>),
    Failed(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GuideLoadResult {
    Unchanged,
    Missing,
    Loaded(Arc<ResolvedGuide>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct GuideSend {
    repo: Repo,
    workspace: Workspace,
    previous: Option<String>,
    published: bool,
}

impl GuideSend {
    fn is_for(&self, repo: &Repo, workspace: &Workspace) -> bool {
        self.repo.root == repo.root && super::same_checkout(&self.workspace, workspace)
    }
}

/// The `known` threads worked on this workspace, so they count even when they run
/// elsewhere in the repository: the guide's author, the one last asked for it, then where
/// its feedback went.
pub fn choose_guide_thread<'a>(
    threads: &'a [ThreadInfo],
    known: &[String],
) -> Option<&'a ThreadInfo> {
    let eligible = || threads.iter().filter(|thread| !thread.awaiting_user);
    let known = known
        .iter()
        .find_map(|id| eligible().find(|thread| &thread.id == id));
    if known.is_some() {
        return known;
    }
    let mut here = eligible().filter(|thread| thread.here);
    let only = here.next()?;
    here.next().is_none().then_some(only)
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GuideRequestFailure {
    pub text: String,
    /// The request may have arrived: asking again could repeat it.
    pub uncertain: bool,
    pub thread_url: Option<String>,
}

impl GuideRequestFailure {
    /// `thread` is the one the message was for; none for a thread being started.
    fn new(error: PortError, thread: Option<&ThreadInfo>) -> Self {
        let title = thread.map(|thread| thread.title.as_str());
        let (text, uncertain) = match (&error, title) {
            (PortError::ThreadAnswered, _) => (
                format!(
                    "Ha llegado a «{}» como respuesta a una pregunta suya. Míralo antes de volver a pedirla.",
                    title.unwrap_or_default()
                ),
                true,
            ),
            (PortError::ThreadDeliveryUnknown, Some(title)) => (
                format!("No sabemos si ha llegado a «{title}». Míralo antes de volver a pedirla."),
                true,
            ),
            (PortError::ThreadDeliveryUnknown, None) => (
                "No sabemos si se ha creado el hilo. Míralo en T3 antes de volver a pedirla."
                    .to_string(),
                true,
            ),
            _ => (super::feedback::error_text(error), false),
        };
        Self {
            text,
            uncertain,
            thread_url: thread
                .filter(|thread| uncertain && !thread.url.is_empty())
                .map(|thread| thread.url.clone()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct GuideRequestWatch {
    /// Tells this request from an earlier one to the same thread.
    pub attempt: u64,
    pub lists_read: u32,
    pub working: bool,
    /// How many lists found it at work: what tells one stop from a later one.
    pub runs: u32,
    pub stopped: bool,
    pub progress: GuideProgress,
    progress_request: Option<u64>,
}

/// What can be told about a guide while its thread writes it.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct GuideProgress {
    /// The titles of its stops, once the thread has decided them.
    pub stops: Vec<String>,
    /// The last thing the thread said about this request.
    pub said: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct FailedRequest {
    failure: GuideRequestFailure,
    /// The guide there was when asking: only another one settles the request.
    previous: Option<String>,
}

const WRITE_GUIDE: &str = "Escribe la guía de este cambio para Reviu.";
const UPDATE_GUIDE: &str = "Actualiza la guía de este cambio en Reviu.";

pub fn guide_request_message(workspace_path: &Path, command: &str, update: bool) -> String {
    let intro = if update { UPDATE_GUIDE } else { WRITE_GUIDE };
    let path = workspace_path.display();
    let quoted = shell_quote(&workspace_path.to_string_lossy());
    format!(
        "{intro}\n\nWorkspace: `{path}`\n\nEjecuta `{command} brief --workspace {quoted}` y sigue sus instrucciones. No cambies el código."
    )
}

const SAID_LIMIT: usize = 160;

/// The first line of the last thing the thread said in the turn that answers the request.
fn said_since_request(messages: &[ThreadMessage], workspace_path: &Path) -> Option<String> {
    let path = format!("Workspace: `{}`", workspace_path.display());
    let request = messages.iter().rposition(|message| {
        message.from_user
            && (message.text.starts_with(WRITE_GUIDE) || message.text.starts_with(UPDATE_GUIDE))
            && message.text.contains(&path)
    })?;
    let (asked, after) = messages[request..].split_first()?;
    asked.turn.as_ref()?;
    let text = &after
        .iter()
        .rfind(|message| {
            !message.from_user && message.turn == asked.turn && !message.text.trim().is_empty()
        })?
        .text;
    let line = text.lines().map(str::trim).find(|line| !line.is_empty())?;
    let plain = line.replace("**", "").replace('`', "");
    let plain = plain.trim_start_matches('#').trim().trim_end_matches(':');
    if plain.is_empty() {
        return None;
    }
    if plain.chars().count() <= SAID_LIMIT {
        return Some(plain.to_string());
    }
    let cut: String = plain.chars().take(SAID_LIMIT).collect();
    let cut = cut.rsplit_once(' ').map_or(cut.as_str(), |(head, _)| head);
    Some(format!("{cut}…"))
}

fn hash_field(bytes: &mut Vec<u8>, value: &str) {
    bytes.extend_from_slice(&(value.len() as u64).to_le_bytes());
    bytes.extend_from_slice(value.as_bytes());
}

fn hash_optional(bytes: &mut Vec<u8>, value: Option<&str>) {
    match value {
        Some(value) => {
            bytes.push(1);
            hash_field(bytes, value);
        }
        None => bytes.push(0),
    }
}

fn side_name(side: Side) -> &'static str {
    match side {
        Side::Old => "old",
        Side::New => "new",
    }
}

fn kind_name(kind: Option<FileKind>) -> &'static str {
    match kind {
        None => "none",
        Some(FileKind::Generated) => "generated",
        Some(FileKind::Lockfile) => "lockfile",
        Some(FileKind::Vendored) => "vendored",
        Some(FileKind::AgentConfig) => "agent_config",
        Some(FileKind::Test) => "test",
    }
}

fn hash_reference(bytes: &mut Vec<u8>, reference: &CodeRef, code: Option<&ResolvedCode>) {
    hash_field(bytes, reference.path.as_str());
    hash_field(bytes, side_name(reference.side));
    if let Some(code) = code {
        for row in &code.rows {
            match row {
                CodeRow::Gap => hash_field(bytes, "\u{0}gap"),
                CodeRow::Line { left, right } => {
                    match left {
                        Some(cell) => {
                            bytes.push(1);
                            hash_field(bytes, &cell.text);
                        }
                        None => bytes.push(0),
                    }
                    match right {
                        Some(cell) => {
                            bytes.push(1);
                            hash_field(bytes, &cell.text);
                        }
                        None => bytes.push(0),
                    }
                }
            }
        }
    }
}

fn stop_code_fingerprint(stop: &Stop, code: &BTreeMap<CodeKey, ResolvedCode>) -> u64 {
    let mut bytes = Vec::new();
    let mut has_code = false;
    for (change_index, change) in stop.changes.iter().enumerate() {
        for (index, reference) in change.code.iter().enumerate() {
            has_code = true;
            let key = CodeKey::Change {
                stop: stop.id.clone(),
                change: change_index,
                index,
            };
            hash_reference(&mut bytes, reference, code.get(&key));
        }
    }
    for (index, reference) in stop.tests.iter().enumerate() {
        has_code = true;
        let key = CodeKey::Tests {
            stop: stop.id.clone(),
            index,
        };
        hash_reference(&mut bytes, reference, code.get(&key));
    }
    for (index, reference) in stop.more.iter().enumerate() {
        has_code = true;
        let key = CodeKey::More {
            stop: stop.id.clone(),
            index,
        };
        hash_reference(&mut bytes, reference, code.get(&key));
    }
    if !has_code {
        hash_field(&mut bytes, &stop.title);
        hash_field(&mut bytes, &stop.lead);
    }
    crate::domain::fnv1a_64(&bytes)
}

fn stop_content_fingerprint(stop: &Stop) -> u64 {
    let changes: Vec<_> = stop
        .changes
        .iter()
        .map(|change| (&change.title, &change.body))
        .collect();
    let content = serde_json::to_vec(&(
        &stop.area,
        &stop.title,
        &stop.lead,
        &stop.before,
        &stop.after,
        &stop.context,
        &stop.decisions,
        &stop.questions,
        &stop.visual,
        changes,
    ))
    .expect("serializable stop content");
    crate::domain::fnv1a_64(&content)
}

fn overview_fingerprint(draft: &GuideDraft) -> u64 {
    let mut bytes = Vec::new();
    hash_field(&mut bytes, &draft.title);
    hash_field(&mut bytes, &draft.lead);
    for stop in &draft.stops {
        hash_field(&mut bytes, &stop.id);
        hash_field(&mut bytes, &stop.title);
        hash_optional(&mut bytes, stop.before.as_deref());
        hash_optional(&mut bytes, stop.after.as_deref());
        if stop.before.is_none() && stop.after.is_none() {
            hash_field(&mut bytes, &stop.lead);
        }
    }
    crate::domain::fnv1a_64(&bytes)
}

fn files_fingerprint(files: &[OtherFile]) -> u64 {
    let mut bytes = Vec::new();
    for file in files {
        hash_field(&mut bytes, file.path.as_str());
        hash_field(&mut bytes, &file.additions.to_string());
        hash_field(&mut bytes, &file.deletions.to_string());
        hash_optional(&mut bytes, file.note.as_deref());
        hash_field(&mut bytes, kind_name(file.kind));
    }
    crate::domain::fnv1a_64(&bytes)
}

fn saved_excerpt(reference: &CodeRef) -> ResolvedCode {
    let cell = CodeCell {
        number: reference.start,
        kind: LineKind::Context,
        text: reference.excerpt.clone(),
    };
    let row = match reference.side {
        Side::Old => CodeRow::Line {
            left: Some(cell),
            right: None,
        },
        Side::New => CodeRow::Line {
            left: None,
            right: Some(cell),
        },
    };
    ResolvedCode {
        rows: vec![row],
        saved: true,
    }
}

fn plain_context(source: &str, reference: &CodeRef) -> Option<ResolvedCode> {
    let lines: Vec<&str> = source.lines().collect();
    let start = reference.start as usize;
    let end = reference.end as usize;
    if start == 0 || start > end || end > lines.len() {
        return None;
    }
    let rows = (start..=end)
        .map(|number| {
            let cell = CodeCell {
                number: number as u32,
                kind: LineKind::Context,
                text: lines[number - 1].to_string(),
            };
            match reference.side {
                Side::Old => CodeRow::Line {
                    left: Some(cell),
                    right: None,
                },
                Side::New => CodeRow::Line {
                    left: None,
                    right: Some(cell),
                },
            }
        })
        .collect();
    Some(ResolvedCode { rows, saved: false })
}

fn offset(start: u32, len: u32) -> u32 {
    if len == 0 {
        start
    } else {
        start.saturating_sub(1)
    }
}

fn hunk_old_end(hunk: &crate::domain::diff::Hunk) -> u32 {
    offset(hunk.old_start, hunk.old_len).saturating_add(hunk.old_len)
}

fn hunk_new_end(hunk: &crate::domain::diff::Hunk) -> u32 {
    offset(hunk.new_start, hunk.new_len).saturating_add(hunk.new_len)
}

fn preceding_ends(file: &FileDiff, gap: usize) -> (u32, u32) {
    gap.checked_sub(1)
        .and_then(|index| file.hunks.get(index))
        .map_or((0, 0), |hunk| (hunk_old_end(hunk), hunk_new_end(hunk)))
}

fn range_intersects(range_start: u32, range_end: u32, left: u32, right: u32) -> bool {
    left <= right && range_start <= right && left <= range_end
}

fn needed_gaps_before(file: &FileDiff, reference: &CodeRef) -> Vec<usize> {
    let mut gaps = Vec::new();
    let (range_start, range_end) = (reference.start, reference.end);
    for gap in 0..file.hunks.len() {
        let Some(count) = context::gap_before(file, gap) else {
            continue;
        };
        let (old_end, new_end) = preceding_ends(file, gap);
        let (start, end) = match reference.side {
            Side::Old => (old_end.saturating_add(1), old_end.saturating_add(count)),
            Side::New => (new_end.saturating_add(1), new_end.saturating_add(count)),
        };
        if range_intersects(range_start, range_end, start, end) {
            gaps.push(gap);
        }
    }
    gaps
}

fn needed_gaps(file: &FileDiff, reference: &CodeRef, base_lines: u32) -> Vec<usize> {
    let mut gaps = needed_gaps_before(file, reference);
    let (range_start, range_end) = (reference.start, reference.end);
    if let Some(last) = file.hunks.last() {
        let old_end = hunk_old_end(last);
        let new_end = hunk_new_end(last);
        let tail = base_lines.saturating_sub(old_end);
        if tail > 0 {
            let (start, end) = match reference.side {
                Side::Old => (old_end.saturating_add(1), old_end.saturating_add(tail)),
                Side::New => (new_end.saturating_add(1), new_end.saturating_add(tail)),
            };
            if range_intersects(range_start, range_end, start, end) {
                gaps.push(file.hunks.len());
            }
        }
    }
    gaps
}

#[derive(Clone)]
struct RawLine {
    number: Option<u32>,
    kind: LineKind,
    text: String,
}

struct SplitRow {
    left: Option<RawLine>,
    right: Option<RawLine>,
    run: Option<usize>,
}

fn context_cell(line: &crate::domain::diff::Line, side: Side) -> Option<RawLine> {
    let number = match side {
        Side::Old => line.old_no,
        Side::New => line.new_no,
    }?;
    Some(RawLine {
        number: Some(number),
        kind: LineKind::Context,
        text: line.text.as_str().to_string(),
    })
}

fn changed_cell(line: &crate::domain::diff::Line, side: Side) -> Option<RawLine> {
    let number = match side {
        Side::Old => line.old_no,
        Side::New => line.new_no,
    }?;
    Some(RawLine {
        number: Some(number),
        kind: line.kind,
        text: line.text.as_str().to_string(),
    })
}

fn split_rows(file: &FileDiff) -> Vec<SplitRow> {
    let mut rows = Vec::new();
    let mut next_run = 0usize;
    for hunk in &file.hunks {
        let lines = &hunk.lines;
        let mut index = 0;
        while index < lines.len() {
            if lines[index].kind == LineKind::Context {
                let left = context_cell(&lines[index], Side::Old);
                let right = context_cell(&lines[index], Side::New);
                rows.push(SplitRow {
                    left,
                    right,
                    run: None,
                });
                index += 1;
            } else if lines[index].kind == LineKind::Removed {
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
                let run = Some(next_run);
                next_run += 1;
                let removed_len = removed_end - removed_start;
                let added_len = added_end - added_start;
                let count = removed_len.max(added_len);
                for step in 0..count {
                    let left = (step < removed_len)
                        .then(|| changed_cell(&lines[removed_start + step], Side::Old))
                        .flatten();
                    let right = (step < added_len)
                        .then(|| changed_cell(&lines[added_start + step], Side::New))
                        .flatten();
                    rows.push(SplitRow { left, right, run });
                }
            } else {
                let start = index;
                while index < lines.len() && lines[index].kind == LineKind::Added {
                    index += 1;
                }
                let run = Some(next_run);
                next_run += 1;
                for line in &lines[start..index] {
                    rows.push(SplitRow {
                        left: None,
                        right: changed_cell(line, Side::New),
                        run,
                    });
                }
            }
        }
    }
    rows
}

fn row_side_number(row: &SplitRow, side: Side) -> Option<u32> {
    match side {
        Side::Old => row.left.as_ref().and_then(|line| line.number),
        Side::New => row.right.as_ref().and_then(|line| line.number),
    }
}

fn side_cell(line: &RawLine, _side: Side) -> Option<CodeCell> {
    line.number.map(|number| CodeCell {
        number,
        kind: line.kind,
        text: line.text.clone(),
    })
}

fn is_off_side_change(line: &RawLine, side: Side) -> bool {
    match side {
        Side::New => line.kind == LineKind::Removed,
        Side::Old => line.kind == LineKind::Added,
    }
}

fn resolve_from_diff(
    file: &FileDiff,
    base_source: Option<&str>,
    reference: &CodeRef,
) -> Option<ResolvedCode> {
    let base_lines = base_source.map_or(0, |source| source.lines().count() as u32);
    let gaps = if base_source.is_some() {
        needed_gaps(file, reference, base_lines)
    } else {
        needed_gaps_before(file, reference)
    };
    let mut working = file.clone();
    for gap in gaps {
        let source = base_source?;
        let expanded = context::expand(&working, gap, source)?;
        working = expanded.file.as_ref().clone();
    }
    let rows = split_rows(&working);
    let direct: Vec<usize> = rows
        .iter()
        .enumerate()
        .filter_map(|(index, row)| {
            row_side_number(row, reference.side)
                .filter(|number| *number >= reference.start && *number <= reference.end)
                .map(|_| index)
        })
        .collect();
    if direct.is_empty() {
        return None;
    }
    let first_direct = *direct.first()?;
    let last_direct = *direct.last()?;
    let direct_rows: BTreeSet<usize> = direct.iter().copied().collect();
    let direct_runs: BTreeSet<usize> = direct.iter().filter_map(|&index| rows[index].run).collect();

    let mut kept: Vec<(Option<RawLine>, Option<RawLine>, Option<usize>)> = Vec::new();
    for (index, row) in rows.iter().enumerate() {
        let is_direct = direct_rows.contains(&index);
        let keep_line = |line: &Option<RawLine>, off_side: bool| -> Option<RawLine> {
            let line = line.as_ref()?;
            if line.kind == LineKind::Context {
                return is_direct.then(|| line.clone());
            }
            if !off_side {
                return is_direct.then(|| line.clone());
            }
            let between = index > first_direct && index < last_direct;
            let same_run = row.run.is_some_and(|run| direct_runs.contains(&run));
            (is_direct || between || same_run).then(|| line.clone())
        };
        let left_off = reference.side == Side::New;
        let right_off = reference.side == Side::Old;
        let left = keep_line(
            &row.left,
            left_off
                && row
                    .left
                    .as_ref()
                    .is_some_and(|l| is_off_side_change(l, reference.side)),
        );
        let right = keep_line(
            &row.right,
            right_off
                && row
                    .right
                    .as_ref()
                    .is_some_and(|l| is_off_side_change(l, reference.side)),
        );
        if left.is_some() || right.is_some() {
            kept.push((left, right, row.run));
        }
    }
    if kept.is_empty() {
        return None;
    }
    let has_other_side = match reference.side {
        Side::New => kept.iter().any(|(left, _, _)| {
            left.as_ref()
                .is_some_and(|line| line.kind == LineKind::Removed)
        }),
        Side::Old => kept.iter().any(|(_, right, _)| {
            right
                .as_ref()
                .is_some_and(|line| line.kind == LineKind::Added)
        }),
    };
    let mut output = Vec::new();
    let mut expected = reference.start;
    for (left, right, _) in kept {
        let left = left.and_then(|line| side_cell(&line, Side::Old));
        let right = right.and_then(|line| side_cell(&line, Side::New));
        let mut left = left;
        let mut right = right;
        match reference.side {
            Side::New => {
                if !has_other_side {
                    left = None;
                }
            }
            Side::Old => {
                if !has_other_side {
                    right = None;
                }
            }
        }
        let side_number = match reference.side {
            Side::Old => left.as_ref().map(|cell| cell.number),
            Side::New => right.as_ref().map(|cell| cell.number),
        };
        if let Some(number) = side_number {
            if number > expected && expected <= reference.end {
                output.push(CodeRow::Gap);
            }
            if number <= reference.end {
                expected = number.saturating_add(1);
            }
        }
        output.push(CodeRow::Line { left, right });
    }
    if expected <= reference.end {
        output.push(CodeRow::Gap);
    }
    Some(ResolvedCode {
        rows: output,
        saved: false,
    })
}

fn resolve_reference(
    vcs: &dyn Vcs,
    workspace: &Workspace,
    source: &GuideSource,
    diff: Option<&Diff>,
    reference: &CodeRef,
) -> ResolvedCode {
    let file = diff.and_then(|diff| {
        diff.files.iter().find(|file| {
            file.path == reference.path || file.old_path.as_ref() == Some(&reference.path)
        })
    });
    let Some(file) = file else {
        let revision = match reference.side {
            Side::Old => &source.base,
            Side::New => &source.head,
        };
        return vcs
            .file_at(workspace, revision, &reference.path)
            .ok()
            .and_then(|content| plain_context(&content, reference))
            .unwrap_or_else(|| saved_excerpt(reference));
    };
    let base_path = file.old_path.as_ref().unwrap_or(&file.path);
    if file.hunks.is_empty() {
        let base_source = if file.status == FileStatus::Added {
            Ok(String::new())
        } else {
            vcs.file_at(workspace, &source.base, base_path)
        };
        return base_source
            .ok()
            .and_then(|content| plain_context(&content, reference))
            .unwrap_or_else(|| saved_excerpt(reference));
    }
    let last = file.hunks.last().map(|hunk| match reference.side {
        Side::Old => hunk_old_end(hunk),
        Side::New => hunk_new_end(hunk),
    });
    let needs_tail = last.is_some_and(|end| reference.end > end);
    let needs_base = !needed_gaps_before(file, reference).is_empty() || needs_tail;
    let base_source = if !needs_base {
        None
    } else if file.status == FileStatus::Added {
        Some(String::new())
    } else {
        match vcs.file_at(workspace, &source.base, base_path) {
            Ok(content) => Some(content),
            Err(_) => return saved_excerpt(reference),
        }
    };
    resolve_from_diff(file, base_source.as_deref(), reference)
        .unwrap_or_else(|| saved_excerpt(reference))
}

fn resolve_guide(
    vcs: &dyn Vcs,
    repo: &Repo,
    workspace: &Workspace,
    guide: Guide,
    current: Option<&Diff>,
) -> ResolvedGuide {
    let range = DiffRange {
        base: guide.source.base.clone(),
        head: guide.source.head.clone(),
    };
    let matching = current.filter(|diff| diff.range == range);
    let diff = match matching {
        Some(diff) => Some(diff.clone()),
        None => vcs
            .compare(
                repo,
                workspace,
                &guide.source.base,
                Some(&guide.source.head),
                Snapshot::Skip,
            )
            .ok(),
    };
    let diff_ref = diff.as_ref();
    let mut code = BTreeMap::new();
    for stop in &guide.guide.stops {
        for (change_index, change) in stop.changes.iter().enumerate() {
            for (index, reference) in change.code.iter().enumerate() {
                let key = CodeKey::Change {
                    stop: stop.id.clone(),
                    change: change_index,
                    index,
                };
                code.insert(
                    key,
                    resolve_reference(vcs, workspace, &guide.source, diff_ref, reference),
                );
            }
        }
        for (index, reference) in stop.tests.iter().enumerate() {
            let key = CodeKey::Tests {
                stop: stop.id.clone(),
                index,
            };
            code.insert(
                key,
                resolve_reference(vcs, workspace, &guide.source, diff_ref, reference),
            );
        }
        for (index, reference) in stop.more.iter().enumerate() {
            let key = CodeKey::More {
                stop: stop.id.clone(),
                index,
            };
            code.insert(
                key,
                resolve_reference(vcs, workspace, &guide.source, diff_ref, reference),
            );
        }
    }
    let referenced: BTreeSet<&RepoPath> = guide
        .guide
        .stops
        .iter()
        .flat_map(|stop| {
            stop.changes
                .iter()
                .flat_map(|change| change.code.iter())
                .chain(stop.tests.iter())
                .chain(stop.more.iter())
        })
        .map(|reference| &reference.path)
        .collect();
    let mut files = Vec::new();
    let mut explained = 0;
    if let Some(diff) = diff_ref {
        for file in &diff.files {
            let named = referenced.contains(&file.path)
                || file
                    .old_path
                    .as_ref()
                    .is_some_and(|old| referenced.contains(old));
            if named {
                explained += 1;
                continue;
            }
            let note = guide
                .guide
                .set_aside
                .iter()
                .find(|item| item.path == file.path || file.old_path.as_ref() == Some(&item.path))
                .map(|item| item.note.clone());
            files.push(OtherFile {
                path: file.path.clone(),
                file: None,
                additions: file.additions,
                deletions: file.deletions,
                note,
                kind: file_kind(file.path.as_str()),
                status: file.status,
            });
        }
    }
    let mut fingerprints = BTreeMap::new();
    for stop in &guide.guide.stops {
        fingerprints.insert(
            stop.id.clone(),
            StopMark::Full(StopFingerprint {
                code: stop_code_fingerprint(stop, &code),
                content: stop_content_fingerprint(stop),
            }),
        );
    }
    fingerprints.insert(
        "overview".to_string(),
        StopMark::Legacy(overview_fingerprint(&guide.guide)),
    );
    fingerprints.insert(
        "files".to_string(),
        StopMark::Legacy(files_fingerprint(&files)),
    );
    ResolvedGuide {
        guide,
        code,
        fingerprints,
        files,
        explained,
    }
}

pub(super) fn run_effect(ports: &Ports, effect: Effect) -> Msg {
    match effect {
        Effect::LoadGuide {
            request,
            repo,
            workspace,
            current,
            known,
        } => {
            let result = (|| -> Result<GuideLoadResult, String> {
                let guide = ports
                    .guides
                    .load(&repo, &workspace.name)
                    .map_err(|error| error.to_string())?;
                let Some(guide) = guide else {
                    return Ok(GuideLoadResult::Missing);
                };
                if known.generated_at.as_deref() == Some(guide.source.generated_at.as_str()) {
                    return Ok(GuideLoadResult::Unchanged);
                }
                let target = workspace.clone();
                let resolved = resolve_guide(
                    ports.vcs.as_ref(),
                    &repo,
                    &target,
                    guide,
                    current.as_deref(),
                );
                Ok(GuideLoadResult::Loaded(Arc::new(resolved)))
            })();
            Msg::GuideLoaded {
                request,
                workspace: workspace.name,
                known,
                result,
            }
        }
        Effect::LoadGuideCandidates {
            repo,
            workspace,
            attempt,
        } => {
            let result = ports
                .threads
                .candidates(&repo, &workspace.path)
                .map_err(|error| error.to_string());
            Msg::GuideCandidatesLoaded {
                workspace: workspace.name,
                attempt,
                result,
            }
        }

        Effect::LoadGuideProgress {
            repo,
            workspace,
            thread_id,
            request,
        } => {
            // Both only make the wait clearer: without them the request goes on the same.
            let stops = ports
                .guides
                .plan(&repo, &workspace.name)
                .unwrap_or_default();
            let said = ports
                .threads
                .messages(&thread_id)
                .ok()
                .and_then(|messages| said_since_request(&messages, &workspace.path));
            Msg::GuideProgressLoaded {
                workspace: workspace.name,
                request,
                progress: GuideProgress { stops, said },
            }
        }

        Effect::RequestGuide {
            request,
            repo,
            workspace,
            known,
            update,
            command,
        } => {
            let result = (|| {
                // A plan left by an abandoned request would be taken for this one's.
                let _ = ports.guides.save_plan(&repo, &workspace.name, &[]);
                let mut threads = ports
                    .threads
                    .candidates(&repo, &workspace.path)
                    .map_err(|error| GuideRequestFailure::new(error, None))?;
                let mut message = guide_request_message(&workspace.path, &command, update);
                while let Some(thread) = choose_guide_thread(&threads, &known).cloned() {
                    match ports.threads.send(&thread.id, &message) {
                        Ok(()) => return Ok(thread),
                        Err(PortError::ThreadAwaitingUser) => {
                            threads.retain(|candidate| candidate.id != thread.id);
                        }
                        Err(error) => return Err(GuideRequestFailure::new(error, Some(&thread))),
                    }
                }
                message.push_str("\n\nNo hiciste este cambio: busca primero en T3 el hilo que trabajó en este workspace, léelo para entender los motivos y señala como desconocido lo que no encuentres.");
                ports
                    .threads
                    .start(&repo, &format!("Guía de {}", workspace.name), &message)
                    .map_err(|error| GuideRequestFailure::new(error, None))
            })();
            Msg::GuideRequested { request, result }
        }
        Effect::SettleGuide {
            repo,
            workspace,
            reviewed_head,
            days,
        } => {
            let result =
                ports
                    .guides
                    .settle(
                        &repo,
                        &workspace.name,
                        reviewed_head.as_ref(),
                        days,
                        &|expected_head| {
                            let Some(current) = ports
                                .vcs
                                .workspaces(&repo)?
                                .into_iter()
                                .find(|candidate| super::same_checkout(candidate, &workspace))
                            else {
                                return Ok(false);
                            };
                            let head = ports
                                .vcs
                                .diff(&repo, &current, Snapshot::Refresh)?
                                .range
                                .head;
                            let review = ports.reviews.load(&repo, &workspace.name)?;
                            Ok(&head == expected_head
                                && review.status(&head) == ReviewStatus::Reviewed)
                        },
                    )
                    .map_err(|error| error.to_string());
            Msg::GuideSettled {
                repo,
                workspace,
                result,
            }
        }
        Effect::SettleGoneGuides { repo, live, days } => {
            let result = ports
                .guides
                .settle_gone(&repo, &live, days, &|| {
                    Ok(ports
                        .vcs
                        .workspaces(&repo)?
                        .into_iter()
                        .map(|workspace| workspace.name)
                        .collect())
                })
                .map_err(|error| error.to_string());
            Msg::GuidesSettled { repo, result }
        }
        _ => unreachable!("guide::run_effect called with another effect"),
    }
}

pub(super) fn guide_load_effect(state: &mut AppState, foreground: bool) -> Vec<Effect> {
    let Some(repo) = state.repo.ready().cloned() else {
        return Vec::new();
    };
    let Route::Workspace { name, .. } = &state.route else {
        return Vec::new();
    };
    let name = name.clone();
    if state.recovery.contains(&name) {
        return Vec::new();
    }
    let Some(workspace) = state
        .workspaces
        .iter()
        .find(|entry| entry.workspace.name == name)
        .map(|entry| entry.workspace.clone())
    else {
        return Vec::new();
    };
    let known = known_guide(state);
    let Some(open) = state.open.as_mut().filter(|open| open.name == name) else {
        return Vec::new();
    };
    if open.guide_deleted {
        return Vec::new();
    }
    state.next_guide_request += 1;
    let request = state.next_guide_request;
    let current = open.diff.ready().cloned();
    if !matches!(open.guide_load, GuideLoad::Ready(_)) {
        open.guide_load = GuideLoad::Loading;
    }
    open.guide_load_request = Some(request);
    open.guide_load_foreground = foreground;
    vec![Effect::LoadGuide {
        request,
        repo,
        workspace,
        current,
        known,
    }]
}

pub(in crate::app) fn rail_ids(resolved: &ResolvedGuide) -> Vec<String> {
    let mut ids = vec!["overview".to_string()];
    ids.extend(
        resolved
            .guide
            .guide
            .stops
            .iter()
            .map(|stop| stop.id.clone()),
    );
    if !resolved.files.is_empty() {
        ids.push("files".to_string());
    }
    ids
}

fn active_open(state: &AppState) -> Option<(String, &OpenWorkspace)> {
    let Route::Workspace { name, .. } = &state.route else {
        return None;
    };
    let open = state.open.as_ref().filter(|open| open.name == *name)?;
    Some((name.clone(), open))
}

fn seems_stopped(state: &AppState, workspace: &str) -> bool {
    state
        .guide_watches
        .get(workspace)
        .is_some_and(|watch| watch.lists_read >= 2 && !watch.working)
}

/// The thread can save the guide and stop between two reads, so it only counts as
/// stopped once a read that began after that finds nothing new.
fn read_after_stop(state: &AppState, workspace: &str, known: &KnownGuide) -> bool {
    known.stopped.is_some() && known.stopped == seen_stop(state, workspace)
}

/// The stop of the last request. While another one is being sent it says nothing: the
/// thread may already be at work on it.
fn seen_stop(state: &AppState, workspace: &str) -> Option<(u64, u32)> {
    let repo = state.repo.ready()?;
    if state
        .guide_sends
        .values()
        .any(|send| send.repo.root == repo.root && send.workspace.name == workspace)
    {
        return None;
    }
    let watch = state.guide_watches.get(workspace)?;
    seems_stopped(state, workspace).then_some((watch.attempt, watch.runs))
}

fn confirm_stopped(state: &mut AppState, workspace: &str) -> bool {
    state
        .guide_watches
        .get_mut(workspace)
        .is_some_and(|watch| !std::mem::replace(&mut watch.stopped, true))
}

/// What was known when a read of the guide began: a late read must not undo a newer
/// guide or request.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct KnownGuide {
    /// When the guide on screen was written: what tells it from any other.
    pub generated_at: Option<String>,
    /// The stop of the thread that had already been seen: its request and its runs.
    pub stopped: Option<(u64, u32)>,
}

pub fn known_guide(state: &AppState) -> KnownGuide {
    let Some(open) = state.open.as_ref() else {
        return KnownGuide::default();
    };
    KnownGuide {
        generated_at: shown_guide(&open.guide_load),
        stopped: seen_stop(state, &open.name),
    }
}

fn shown_guide(load: &GuideLoad) -> Option<String> {
    match load {
        GuideLoad::Ready(resolved) => Some(resolved.guide.source.generated_at.clone()),
        _ => None,
    }
}

fn request_key(repo: &Repo, workspace: &Workspace) -> (PathBuf, String, PathBuf) {
    (
        repo.root.clone(),
        workspace.name.clone(),
        workspace.path.clone(),
    )
}

fn may_have_arrived(state: &AppState, repo: &Repo, workspace: &Workspace) -> bool {
    state
        .guide_request_errors
        .get(&request_key(repo, workspace))
        .is_some_and(|failed| failed.failure.uncertain)
}

pub fn guide_view_request(state: &AppState, workspace: &str) -> Option<RequestView> {
    let repo = state.repo.ready()?;
    let entry = state
        .workspaces
        .iter()
        .find(|entry| entry.workspace.name == workspace)?;
    if entry.workspace.checkout_path().is_none() {
        return Some(RequestView::Unavailable);
    }
    if state
        .guide_sends
        .values()
        .any(|send| send.is_for(repo, &entry.workspace))
    {
        return Some(RequestView::Sending);
    }
    if let Some(failed) = state
        .guide_request_errors
        .get(&request_key(repo, &entry.workspace))
    {
        return Some(RequestView::Failed(failed.failure.clone()));
    }
    let request = pending_request(state, repo, entry)?;
    let watch = state.guide_watches.get(workspace);
    let progress = watch
        .map(|watch| watch.progress.clone())
        .unwrap_or_default();
    Some(RequestView::Pending {
        stopped: watch.is_some_and(|watch| watch.stopped),
        stops: progress.stops,
        said: progress.said,
        thread_title: request.thread_title.clone(),
        thread_url: (!request.thread_url.is_empty()).then(|| request.thread_url.clone()),
    })
}

fn pending_request<'a>(
    state: &'a AppState,
    repo: &Repo,
    entry: &'a WorkspaceEntry,
) -> Option<&'a GuideRequest> {
    entry.workspace.checkout_path()?;
    if let Some(deferred) = state
        .deferred_deliveries
        .get(&WorkspaceIdentity::new(&repo.root, &entry.workspace))
        .and_then(|receipts| {
            receipts.iter().rev().find_map(|receipt| match receipt {
                DeferredDelivery::Guide(request) => Some(request),
                _ => None,
            })
        })
    {
        return deferred.as_ref();
    }
    entry.review.guide_request.as_ref()
}

pub(in crate::app) fn stop_for_point<'a>(
    resolved: &'a ResolvedGuide,
    point: &str,
) -> Option<&'a Stop> {
    let (parent, part) = point.split_once('/').unwrap_or((point, ""));
    resolved.guide.guide.stops.iter().find(|stop| match part {
        "visual" => stop.id == parent && stop.visual.is_some(),
        "context" => stop.id == parent && stop.context.is_some(),
        "" => {
            stop.id == point
                || stop.changes.iter().any(|change| change.id == point)
                || stop.decisions.iter().any(|decision| decision.id == point)
                || stop.questions.iter().any(|question| question.id == point)
        }
        _ => false,
    })
}

pub(super) fn reveal_point(state: &mut AppState, point: String) -> Vec<Effect> {
    let Some((_, open)) = active_open(state) else {
        return Vec::new();
    };
    let stop = match &open.guide_load {
        GuideLoad::Ready(resolved) if point != "overview" => {
            let Some(stop) = stop_for_point(resolved, &point) else {
                return Vec::new();
            };
            stop.id.clone()
        }
        _ => point,
    };
    let mut effects = if matches!(
        state.route,
        Route::Workspace {
            tab: Tab::Guide,
            ..
        }
    ) {
        Vec::new()
    } else {
        super::update(state, Msg::SetTab(Tab::Guide))
    };
    effects.extend(select_stop(state, stop));
    effects
}

fn reconcile_stop(
    open: &mut OpenWorkspace,
    old_stops: &[String],
    new_stops: &[String],
    files: bool,
) {
    let current = open.guide_stop.as_str();
    if current == "overview" {
        return;
    }
    if current == "files" {
        if !files {
            open.guide_stop = "overview".to_string();
        }
        return;
    }
    if new_stops.iter().any(|id| id == current) {
        return;
    }
    let next = old_stops
        .iter()
        .skip_while(|id| id.as_str() != current)
        .skip(1)
        .find(|id| new_stops.contains(id));
    open.guide_stop = next.cloned().unwrap_or_else(|| "overview".to_string());
}

fn apply_guide_result(
    state: &mut AppState,
    workspace: &str,
    result: Result<GuideLoadResult, String>,
    foreground: bool,
) -> Vec<Effect> {
    let Some(open) = state.open.as_mut().filter(|open| open.name == workspace) else {
        return Vec::new();
    };
    match result {
        Ok(GuideLoadResult::Unchanged) => Vec::new(),
        Ok(GuideLoadResult::Missing) => {
            if !open.guide_deleted {
                open.guide_load = GuideLoad::Missing;
                open.guide_stop = "overview".to_string();
            }
            Vec::new()
        }
        Ok(GuideLoadResult::Loaded(resolved)) => {
            if open.guide_deleted {
                return Vec::new();
            }
            let old_stops: Vec<String> = match &open.guide_load {
                GuideLoad::Ready(previous) => previous
                    .guide
                    .guide
                    .stops
                    .iter()
                    .map(|stop| stop.id.clone())
                    .collect(),
                _ => Vec::new(),
            };
            let new_stops: Vec<String> = resolved
                .guide
                .guide
                .stops
                .iter()
                .map(|stop| stop.id.clone())
                .collect();
            let files = !resolved.files.is_empty();
            if !matches!(open.guide_load, GuideLoad::Ready(_))
                && let Some(stop) = stop_for_point(&resolved, &open.guide_stop)
            {
                open.guide_stop.clone_from(&stop.id);
            }
            open.guide_load = GuideLoad::Ready(Arc::clone(&resolved));
            reconcile_stop(open, &old_stops, &new_stops, files);
            let mut effects = Vec::new();
            let Some(repo) = state.repo.ready().cloned() else {
                return effects;
            };
            let Some(entry) = state
                .workspaces
                .iter_mut()
                .find(|entry| entry.workspace.name == workspace)
            else {
                return effects;
            };
            let generated = resolved.guide.source.generated_at.as_str();
            let key = request_key(&repo, &entry.workspace);
            if state
                .guide_request_errors
                .get(&key)
                .is_some_and(|failed| failed.previous.as_deref() != Some(generated))
            {
                state.guide_request_errors.remove(&key);
            }
            for send in state
                .guide_sends
                .values_mut()
                .filter(|send| send.is_for(&repo, &entry.workspace))
            {
                if send.previous.as_deref() != Some(generated) {
                    send.published = true;
                }
            }
            if let Some(deferred) = state
                .deferred_deliveries
                .get_mut(&WorkspaceIdentity::new(&repo.root, &entry.workspace))
                && let Some(request) = deferred.iter_mut().rev().find_map(|receipt| match receipt {
                    DeferredDelivery::Guide(request) => Some(request),
                    _ => None,
                })
                && request
                    .as_ref()
                    .is_some_and(|request| request.previous.as_deref() != Some(generated))
            {
                *request = None;
                state.guide_watches.remove(workspace);
            }
            if let Some(request) = entry.review.guide_request.as_ref()
                && request.previous.as_deref() != Some(generated)
                && entry.review_error.is_none()
            {
                entry.review.guide_request = None;
                let review = entry.review.clone();
                super::record_review_edit(state, workspace, super::ReviewEdit::GuideRequest(None));
                state.guide_watches.remove(workspace);
                effects.push(Effect::SaveReview {
                    repo,
                    workspace: workspace.to_string(),
                    review,
                });
            }
            effects
        }
        Err(text) => {
            if foreground {
                state.set_notice(NoticeKind::GuideLoad, "No se pudo cargar la guía");
            }
            if let Some(open) = state.open.as_mut().filter(|open| open.name == workspace)
                && !matches!(open.guide_load, GuideLoad::Ready(_))
            {
                open.guide_load = GuideLoad::Failed(text);
            }
            Vec::new()
        }
    }
}

fn valid_position(state: &AppState, id: &str) -> bool {
    let Some((_, open)) = active_open(state) else {
        return false;
    };
    match &open.guide_load {
        GuideLoad::Ready(resolved) => rail_ids(resolved).iter().any(|item| item == id),
        _ => !id.is_empty(),
    }
}

fn select_stop(state: &mut AppState, id: String) -> Vec<Effect> {
    if !valid_position(state, &id) {
        return Vec::new();
    }
    if let Some((_, open)) = active_open_mut(state) {
        open.guide_stop = id;
    }
    Vec::new()
}

fn active_open_mut(state: &mut AppState) -> Option<(String, &mut OpenWorkspace)> {
    let Route::Workspace { name, .. } = &state.route else {
        return None;
    };
    let name = name.clone();
    let open = state.open.as_mut().filter(|open| open.name == name)?;
    Some((name, open))
}

fn step_stop(state: &mut AppState, delta: isize) -> Vec<Effect> {
    let Some((_, open)) = active_open_mut(state) else {
        return Vec::new();
    };
    let GuideLoad::Ready(resolved) = &open.guide_load else {
        return Vec::new();
    };
    let ids = rail_ids(resolved);
    let current = ids
        .iter()
        .position(|id| id == &open.guide_stop)
        .unwrap_or(0);
    let next = current as isize + delta;
    let next = next.clamp(0, ids.len().saturating_sub(1) as isize) as usize;
    open.guide_stop = ids[next].clone();
    Vec::new()
}

fn mark_read(state: &mut AppState, id: &str, read: bool) -> Vec<Effect> {
    let Some(repo) = state.repo.ready().cloned() else {
        return Vec::new();
    };
    let Some((name, open)) = active_open(state) else {
        return Vec::new();
    };
    let GuideLoad::Ready(resolved) = &open.guide_load else {
        return Vec::new();
    };
    if !rail_ids(resolved).iter().any(|item| item == id) {
        return Vec::new();
    }
    let Some(fingerprint) = resolved.fingerprints.get(id).copied() else {
        return Vec::new();
    };
    let Some(entry) = state
        .workspaces
        .iter_mut()
        .find(|entry| entry.workspace.name == name)
    else {
        return Vec::new();
    };
    if entry.review_error.is_some() {
        return Vec::new();
    }
    let currently = entry.review.is_stop_read(id, fingerprint);
    let edit = if read {
        if currently {
            return Vec::new();
        }
        entry.review.mark_stop_read(id, fingerprint);
        super::ReviewEdit::ReadStop {
            id: id.to_string(),
            fingerprint: Some(fingerprint),
        }
    } else {
        if !entry.review.read_stops.contains_key(id) {
            return Vec::new();
        }
        entry.review.unmark_stop_read(id);
        super::ReviewEdit::ReadStop {
            id: id.to_string(),
            fingerprint: None,
        }
    };
    let review = entry.review.clone();
    super::record_review_edit(state, &name, edit);
    vec![Effect::SaveReview {
        repo,
        workspace: name,
        review,
    }]
}

fn read_stop(state: &mut AppState, id: String, read: bool) -> Vec<Effect> {
    mark_read(state, &id, read)
}

fn read_and_next(state: &mut AppState) -> Vec<Effect> {
    let Some((_, open)) = active_open(state) else {
        return Vec::new();
    };
    let GuideLoad::Ready(resolved) = &open.guide_load else {
        return Vec::new();
    };
    let ids = rail_ids(resolved);
    let Some(current) = ids.iter().position(|id| id == &open.guide_stop) else {
        return Vec::new();
    };
    let current_id = ids[current].clone();
    let mut effects = mark_read(state, &current_id, true);
    if let Some((_, open)) = active_open_mut(state)
        && current + 1 < ids.len()
    {
        open.guide_stop = ids[current + 1].clone();
    }
    effects.retain(|effect| matches!(effect, Effect::SaveReview { .. }));
    effects
}

fn request_guide(state: &mut AppState) -> Vec<Effect> {
    let Some(repo) = state.repo.ready().cloned() else {
        return Vec::new();
    };
    let Some((name, open)) = active_open(state) else {
        return Vec::new();
    };
    let Some(entry) = state
        .workspaces
        .iter()
        .find(|entry| entry.workspace.name == name)
    else {
        return Vec::new();
    };
    let workspace = entry.workspace.clone();
    if workspace.checkout_path().is_none()
        || entry.review_error.is_some()
        || state.recovery.contains(&name)
        || state
            .guide_sends
            .values()
            .any(|send| send.repo.root == repo.root && send.workspace.name == name)
        || (entry.review.guide_request.is_some()
            && !state
                .guide_request_errors
                .contains_key(&request_key(&repo, &workspace))
            && !state
                .guide_watches
                .get(&name)
                .is_some_and(|watch| watch.stopped))
    {
        return Vec::new();
    }
    let (author, previous) = match &open.guide_load {
        GuideLoad::Ready(resolved) => (
            resolved.guide.source.thread_id.clone(),
            Some(resolved.guide.source.generated_at.clone()),
        ),
        GuideLoad::Missing => (None, None),
        GuideLoad::Failed(_) => (
            None,
            entry
                .review
                .guide_request
                .as_ref()
                .and_then(|request| request.previous.clone()),
        ),
        _ => return Vec::new(),
    };
    let asked = entry
        .review
        .guide_request
        .as_ref()
        .map(|request| request.thread_id.clone());
    let update = previous.is_some();
    let feedback = entry
        .review
        .feedback_thread
        .as_ref()
        .filter(|thread| thread.workspace_path == workspace.path)
        .map(|thread| thread.id.clone());
    let known = author.into_iter().chain(asked).chain(feedback).collect();
    state.next_guide_request += 1;
    let request = state.next_guide_request;
    state.guide_sends.insert(
        request,
        GuideSend {
            repo: repo.clone(),
            workspace: workspace.clone(),
            previous,
            published: false,
        },
    );
    state
        .guide_request_errors
        .remove(&request_key(&repo, &workspace));
    if let Some(open) = state.open.as_mut() {
        open.guide_deleted = false;
    }
    vec![Effect::RequestGuide {
        request,
        repo,
        workspace,
        known,
        update,
        command: state.guide_command.clone(),
    }]
}

/// When the guide on screen was written, if the code has changed since.
pub(crate) fn stale_guide(open: &OpenWorkspace) -> Option<&str> {
    let GuideLoad::Ready(resolved) = &open.guide_load else {
        return None;
    };
    let diff = open.diff.ready()?;
    resolved
        .guide
        .is_stale_for(&diff.range)
        .then_some(resolved.guide.source.generated_at.as_str())
}

fn ignore_notice(state: &mut AppState) -> Vec<Effect> {
    let Some(repo) = state.repo.ready().cloned() else {
        return Vec::new();
    };
    let Some((name, open)) = active_open(state) else {
        return Vec::new();
    };
    if !matches!(open.guide_load, GuideLoad::Ready(_)) {
        return Vec::new();
    }
    let stale = stale_guide(open).map(str::to_string);
    let Some(entry) = state
        .workspaces
        .iter_mut()
        .find(|entry| entry.workspace.name == name)
    else {
        return Vec::new();
    };
    if entry.review_error.is_some() {
        return Vec::new();
    }
    let key = request_key(&repo, &entry.workspace);
    if state
        .guide_request_errors
        .get(&key)
        .is_some_and(|failed| failed.failure.uncertain)
    {
        // It may have arrived: forgetting it would stop waiting for its guide and let
        // the reader ask twice without knowing.
        return Vec::new();
    }
    state.guide_request_errors.remove(&key);
    let mut edits = Vec::new();
    if entry.review.guide_request.is_some() {
        if !state
            .guide_watches
            .get(&name)
            .is_some_and(|watch| watch.stopped)
        {
            // Still at work on it: that is not for the reader to dismiss.
            return Vec::new();
        }
        state.guide_watches.remove(&name);
        entry.review.guide_request = None;
        edits.push(super::ReviewEdit::GuideRequest(None));
    }
    if let Some(generated_at) = stale
        && entry.review.ignored_stale_guide.as_ref() != Some(&generated_at)
    {
        entry.review.ignored_stale_guide = Some(generated_at.clone());
        edits.push(super::ReviewEdit::StaleGuideIgnored(generated_at));
    }
    if edits.is_empty() {
        return Vec::new();
    }
    let review = entry.review.clone();
    for edit in edits {
        super::record_review_edit(state, &name, edit);
    }
    vec![Effect::SaveReview {
        repo,
        workspace: name,
        review,
    }]
}

fn watch_again(state: &mut AppState, workspace: &str) {
    state.next_guide_request += 1;
    state.guide_watches.insert(
        workspace.to_string(),
        GuideRequestWatch {
            attempt: state.next_guide_request,
            ..GuideRequestWatch::default()
        },
    );
}

fn guide_requested(
    state: &mut AppState,
    id: u64,
    result: Result<ThreadInfo, GuideRequestFailure>,
) -> Vec<Effect> {
    let Some(send) = state.guide_sends.remove(&id) else {
        return Vec::new();
    };
    let GuideSend {
        repo,
        workspace,
        previous,
        published,
    } = send;
    if published {
        return Vec::new();
    }
    let info = match result {
        Ok(info) => info,
        Err(failure) => {
            // It may have arrived: what was seen of the thread before asking is old.
            if failure.uncertain && state.retains_repo_root(&repo.root) {
                watch_again(state, &workspace.name);
            }
            state.guide_request_errors.insert(
                request_key(&repo, &workspace),
                FailedRequest { failure, previous },
            );
            return Vec::new();
        }
    };
    let request = GuideRequest {
        thread_id: info.id,
        thread_title: info.title,
        thread_url: info.url,
        previous,
    };
    let name = workspace.name.clone();
    let live = state.retains_repo_root(&repo.root);
    let listed = state.listed_workspace(&repo.root, &name);
    let own = listed.is_some_and(|entry| same_checkout(&entry.workspace, &workspace));
    if listed.is_some_and(|entry| !own || entry.review_error.is_some()) {
        state.defer_delivery(
            WorkspaceIdentity::new(&repo.root, &workspace),
            DeferredDelivery::Guide(Some(request)),
        );
        if live {
            watch_again(state, &name);
        }
        return Vec::new();
    }
    if live
        && let Some(entry) = state
            .workspaces
            .iter_mut()
            .find(|entry| super::same_checkout(&entry.workspace, &workspace))
        && entry.review_error.is_none()
    {
        entry.review.guide_request = Some(request.clone());
        let review = entry.review.clone();
        watch_again(state, &name);
        super::record_review_edit(state, &name, super::ReviewEdit::GuideRequest(Some(request)));
        vec![Effect::SaveReview {
            repo,
            workspace: name,
            review,
        }]
    } else {
        vec![Effect::SaveGuideRequest {
            repo,
            workspace: name,
            request,
        }]
    }
}

fn add_guide_line_draft(
    state: &mut AppState,
    id: String,
    workspace: String,
    key: CodeKey,
    (path, text): (RepoPath, String),
    (side, number): (Side, u32),
    body: String,
) -> Vec<Effect> {
    const EMPTY_BODY: &str = "El comentario no puede estar vacío";
    const FAILED: &str = "No se pudo añadir el borrador";
    const STALE: &str = "La guía ha cambiado; vuelve a intentarlo";
    let body = body.trim().to_string();
    if body.is_empty() {
        return super::reject_add_draft(state, EMPTY_BODY);
    }
    if id.trim().is_empty() {
        return super::reject_add_draft(state, FAILED);
    }
    if state
        .workspaces
        .iter()
        .any(|entry| entry.review.drafts.iter().any(|draft| draft.id == id))
    {
        return super::reject_add_draft(state, FAILED);
    }
    let Some(repo) = state.repo.ready().cloned() else {
        return super::reject_add_draft(state, FAILED);
    };
    let Some((name, open)) = active_open(state) else {
        return super::reject_add_draft(state, STALE);
    };
    if name != workspace {
        return super::reject_add_draft(state, STALE);
    }
    let GuideLoad::Ready(resolved) = &open.guide_load else {
        return super::reject_add_draft(state, STALE);
    };
    let Some(code) = resolved.code.get(&key) else {
        return super::reject_add_draft(state, STALE);
    };
    let Some(cell) = code.rows.iter().find_map(|row| match row {
        CodeRow::Gap => None,
        CodeRow::Line { left, right } => match side {
            Side::Old => left,
            Side::New => right,
        }
        .as_ref()
        .filter(|cell| cell.number == number),
    }) else {
        return super::reject_add_draft(state, STALE);
    };
    if cell.text != text || find_code_path(&resolved.guide.guide, &key).as_ref() != Some(&path) {
        return super::reject_add_draft(state, STALE);
    }
    let reference_path = path;
    let point = guide_point_for(&resolved.guide.guide, &key);
    let Some(point) = point else {
        return super::reject_add_draft(state, STALE);
    };
    let Some(entry) = state
        .workspaces
        .iter()
        .find(|entry| entry.workspace.name == workspace)
    else {
        return super::reject_add_draft(state, STALE);
    };
    if entry.review_error.is_some() {
        return super::reject_add_draft(state, FAILED);
    }
    let Some(open) = state.open.as_ref().filter(|open| open.name == workspace) else {
        return super::reject_add_draft(state, STALE);
    };
    let Some(diff) = open.diff.ready() else {
        return super::reject_add_draft(state, STALE);
    };
    let made_at = diff.range.head.clone();
    let target = if matches!(open.comparison, super::Comparison::Task) {
        let file_index = diff.files.iter().position(|file| {
            file.path == reference_path || file.old_path.as_ref() == Some(&reference_path)
        });
        let displayed = file_index.and_then(|index| open.anchor_file(index));
        if let Some(file) = displayed.filter(|file| {
            file.hunks.iter().flat_map(|hunk| &hunk.lines).any(|line| {
                let number_match = match side {
                    Side::Old => line.old_no == Some(number),
                    Side::New => line.new_no == Some(number),
                };
                number_match && line.text.as_str() == text
            })
        }) {
            Target::Lines(super::Anchor {
                path: file.path.clone(),
                side,
                start: number,
                end: number,
                excerpt: text.clone(),
                following_lines: Vec::new(),
                context_base: (side == Side::Old).then(|| diff.range.base.clone()),
                old_path: if side == Side::Old
                    && file.status == crate::domain::diff::FileStatus::Renamed
                {
                    file.old_path.clone()
                } else {
                    None
                },
            })
        } else {
            Target::Guide {
                point: point.clone(),
                title: format!("{}:{number}", reference_path.as_str()),
            }
        }
    } else {
        Target::Guide {
            point: point.clone(),
            title: format!("{}:{number}", reference_path.as_str()),
        }
    };
    let comment = super::Comment {
        id,
        target,
        body,
        reply_to: None,
        made_at,
    };
    let Some(entry) = state
        .workspaces
        .iter_mut()
        .find(|entry| entry.workspace.name == workspace)
    else {
        return Vec::new();
    };
    entry.review.drafts.push(comment.clone());
    let review = entry.review.clone();
    super::rebuild_draft_rows(state, &workspace, [&comment.target]);
    super::record_review_edit(state, &workspace, super::ReviewEdit::DraftAdded(comment));
    vec![Effect::SaveReview {
        repo,
        workspace,
        review,
    }]
}

fn find_code_path(draft: &GuideDraft, key: &CodeKey) -> Option<RepoPath> {
    let stop = |id: &str| draft.stops.iter().find(|stop| stop.id == id);
    match key {
        CodeKey::Change {
            stop: stop_id,
            change,
            index,
        } => stop(stop_id)?
            .changes
            .get(*change)?
            .code
            .get(*index)
            .map(|reference| reference.path.clone()),
        CodeKey::Tests {
            stop: stop_id,
            index,
        } => stop(stop_id)?
            .tests
            .get(*index)
            .map(|reference| reference.path.clone()),
        CodeKey::More {
            stop: stop_id,
            index,
        } => stop(stop_id)?
            .more
            .get(*index)
            .map(|reference| reference.path.clone()),
    }
}

fn guide_point_for(draft: &GuideDraft, key: &CodeKey) -> Option<String> {
    match key {
        CodeKey::Change { stop, change, .. } => draft
            .stops
            .iter()
            .find(|item| &item.id == stop)?
            .changes
            .get(*change)
            .map(|change| change.id.clone()),
        CodeKey::Tests { stop, .. } | CodeKey::More { stop, .. } => Some(stop.clone()),
    }
}

pub(super) fn guide_candidates(
    state: &mut AppState,
    workspace: &str,
    attempt: u64,
    result: Result<Vec<ThreadInfo>, String>,
) -> Option<Vec<Effect>> {
    let threads = result.ok()?;
    let entry = state
        .workspaces
        .iter()
        .find(|entry| entry.workspace.name == workspace)?;
    let request = pending_request(state, state.repo.ready()?, entry)?.clone();
    let watch = state
        .guide_watches
        .entry(workspace.to_string())
        .or_default();
    // A list from before asking again would show the new request as stopped.
    if watch.attempt != attempt {
        return None;
    }
    watch.lists_read = watch.lists_read.saturating_add(1);
    watch.working = threads
        .iter()
        .any(|thread| thread.id == request.thread_id && thread.working);
    watch.runs = watch.runs.saturating_add(u32::from(watch.working));
    let mut changed = watch.working && std::mem::take(&mut watch.stopped);
    let mut effects = Vec::new();
    if request.thread_url.is_empty()
        && let Some(thread) = threads.iter().find(|thread| thread.id == request.thread_id)
        && !thread.url.is_empty()
    {
        let Some(repo) = state.repo.ready().cloned() else {
            return changed.then(Vec::new);
        };
        let Some(entry) = state
            .workspaces
            .iter_mut()
            .find(|entry| entry.workspace.name == workspace)
        else {
            return changed.then(Vec::new);
        };
        if entry.review_error.is_none()
            && let Some(pending) = entry.review.guide_request.as_mut()
        {
            pending.thread_url = thread.url.clone();
            let updated = pending.clone();
            let review = entry.review.clone();
            super::record_review_edit(
                state,
                workspace,
                super::ReviewEdit::GuideRequest(Some(updated)),
            );
            effects.push(Effect::SaveReview {
                repo,
                workspace: workspace.to_string(),
                review,
            });
            changed = true;
        }
    }
    changed.then_some(effects)
}

pub(super) fn handle(state: &mut AppState, msg: Msg) -> Vec<Effect> {
    match msg {
        Msg::GuideLoaded {
            request,
            workspace,
            result,
            ..
        } => {
            let matches = {
                let Route::Workspace { name, .. } = &state.route else {
                    return Vec::new();
                };
                name == &workspace
                    && state.open.as_ref().is_some_and(|open| {
                        open.name == workspace && open.guide_load_request == Some(request)
                    })
            };
            if !matches {
                return Vec::new();
            }
            let foreground = state
                .open
                .as_ref()
                .is_some_and(|open| open.guide_load_foreground);
            if let Some(open) = state.open.as_mut() {
                open.guide_load_request = None;
            }
            apply_guide_result(state, &workspace, result, foreground)
        }
        Msg::SelectStop(id) => select_stop(state, id),
        Msg::NextStop => step_stop(state, 1),
        Msg::PrevStop => step_stop(state, -1),
        Msg::ReadStop { id, read } => read_stop(state, id, read),
        Msg::ReadAndNext => read_and_next(state),
        Msg::RequestGuide => request_guide(state),
        Msg::IgnoreGuideNotice => ignore_notice(state),
        Msg::GuideRequested { request, result } => guide_requested(state, request, result),
        Msg::AddGuideLineDraft {
            id,
            workspace,
            key,
            path,
            text,
            side,
            number,
            body,
        } => add_guide_line_draft(
            state,
            id,
            workspace,
            key,
            (path, text),
            (side, number),
            body,
        ),
        Msg::GuideCandidatesLoaded {
            workspace,
            attempt,
            result,
        } => guide_candidates(state, &workspace, attempt, result).unwrap_or_default(),
        Msg::GuideProgressLoaded {
            workspace,
            request,
            progress,
        } => {
            guide_progress(state, &workspace, request, progress);
            Vec::new()
        }
        Msg::GuideSettled {
            repo,
            workspace,
            result,
        } => {
            if state.retains_repo_root(&repo.root) {
                match result {
                    Ok(true)
                        if state
                            .workspaces
                            .iter()
                            .any(|entry| super::same_checkout(&entry.workspace, &workspace)) =>
                    {
                        // Keep reading while a new guide is on its way.
                        let requested = state
                            .guide_sends
                            .values()
                            .any(|send| send.is_for(&repo, &workspace))
                            || state.workspaces.iter().any(|entry| {
                                entry.workspace.name == workspace.name
                                    && pending_request(state, &repo, entry).is_some()
                            })
                            || may_have_arrived(state, &repo, &workspace);
                        if let Some(open) = state
                            .open
                            .as_mut()
                            .filter(|open| open.name == workspace.name)
                        {
                            open.guide_deleted = !requested;
                        }
                    }
                    Err(_) => {
                        state.guide_settle.remove(&(workspace.name, workspace.path));
                        state.guide_settle_retry = true;
                    }
                    _ => {}
                }
            }
            Vec::new()
        }
        Msg::GuidesSettled { repo, result } => {
            state.guide_gone_in_flight = false;
            if state.retains_repo_root(&repo.root) && result.is_err() {
                state.guide_gone_retry = true;
                return Vec::new();
            }
            settle_gone_effect(state).into_iter().collect()
        }
        Msg::CheckGuideExpiry { hourly } => check_expiry(state, hourly),
        Msg::SetGuideCommand(command) => {
            state.guide_command = command;
            Vec::new()
        }
        _ => Vec::new(),
    }
}

pub(super) fn settle_effect(state: &mut AppState, name: &str) -> Option<Effect> {
    state.settings_load.ready()?;
    let repo = state.repo.ready()?;
    let entry = state
        .workspaces
        .iter()
        .find(|entry| entry.workspace.name == name)?;
    let head = &entry.workspace.head.commit;
    if entry.review_error.is_some() || head.as_str().is_empty() || state.recovery.contains(name) {
        return None;
    }
    let reviewed_head = (entry.review.status(head) == ReviewStatus::Reviewed).then(|| head.clone());
    let days = state.settings.guide_days;
    let key = (name.to_string(), entry.workspace.path.clone());
    let next = (reviewed_head.clone(), days);
    if state.guide_settle.get(&key) == Some(&next) {
        return None;
    }
    state.guide_settle.insert(key, next);
    Some(Effect::SettleGuide {
        repo: repo.clone(),
        workspace: entry.workspace.clone(),
        reviewed_head,
        days,
    })
}

pub(super) fn settle_gone_effect(state: &mut AppState) -> Option<Effect> {
    state.settings_load.ready()?;
    let repo = state.repo.ready()?;
    if state.guide_gone_in_flight {
        return None;
    }
    let days = state.settings.guide_days;
    let live = state.guide_listed.clone();
    if state
        .guide_gone_settle
        .as_ref()
        .is_some_and(|(listed, previous_days)| listed == &live && *previous_days == days)
    {
        return None;
    }
    state.guide_gone_settle = Some((live.clone(), days));
    state.guide_gone_in_flight = true;
    Some(Effect::SettleGoneGuides {
        repo: repo.clone(),
        live,
        days,
    })
}

pub(super) fn settle_all(state: &mut AppState) -> Vec<Effect> {
    if state.settings_load.ready().is_none() {
        return Vec::new();
    }
    let names: Vec<_> = state
        .workspaces
        .iter()
        .map(|entry| entry.workspace.name.clone())
        .collect();
    let mut effects: Vec<_> = names
        .into_iter()
        .filter_map(|name| settle_effect(state, &name))
        .collect();
    effects.extend(settle_gone_effect(state));
    effects
}

fn check_expiry(state: &mut AppState, hourly: bool) -> Vec<Effect> {
    if hourly {
        state.guide_settle.clear();
    }
    if hourly || state.guide_gone_retry {
        state.guide_gone_settle = None;
    }
    state.guide_settle_retry = false;
    state.guide_gone_retry = false;
    settle_all(state)
}

fn guide_progress(
    state: &mut AppState,
    workspace: &str,
    request: u64,
    mut progress: GuideProgress,
) -> bool {
    let requested = state.repo.ready().is_some_and(|repo| {
        state.workspaces.iter().any(|entry| {
            entry.workspace.name == workspace && pending_request(state, repo, entry).is_some()
        })
    });
    if !requested {
        return false;
    }
    let Some(watch) = state.guide_watches.get_mut(workspace) else {
        return false;
    };
    if watch.progress_request != Some(request) {
        return false;
    }
    watch.progress_request = None;
    // One failed read must not blank what is on screen.
    if progress.said.is_none() {
        progress.said = watch.progress.said.clone();
    }
    if progress.stops.is_empty() {
        progress.stops = watch.progress.stops.clone();
    }
    if watch.progress == progress {
        return false;
    }
    watch.progress = progress;
    true
}

impl AppState {
    /// A guide may be on its way to the open workspace. Once its thread has stopped, the
    /// project's own pass is enough to notice a late guide or the thread going on.
    pub fn awaits_guide(&self) -> bool {
        let Route::Workspace { name, .. } = &self.route else {
            return false;
        };
        let Some(repo) = self.repo.ready() else {
            return false;
        };
        self.workspaces
            .iter()
            .find(|entry| {
                &entry.workspace.name == name && entry.workspace.checkout_path().is_some()
            })
            .is_some_and(|entry| {
                let stopped = self
                    .guide_watches
                    .get(name)
                    .is_some_and(|watch| watch.stopped);
                (pending_request(self, repo, entry).is_some() && !stopped)
                    || may_have_arrived(self, repo, &entry.workspace)
                    || self
                        .guide_sends
                        .values()
                        .any(|send| send.is_for(repo, &entry.workspace))
            })
    }

    /// While a guide is awaited only its own watch runs these, so that a guide read
    /// always follows the thread listing of its turn.
    pub fn background_guide_reads(&mut self, turn: usize) -> Vec<Effect> {
        let Some(repo) = self.repo.ready().cloned() else {
            return Vec::new();
        };
        let Route::Workspace { name, tab } = &self.route else {
            return Vec::new();
        };
        if self.recovery.contains(name) {
            return Vec::new();
        }
        let Some(open) = self.open.as_ref().filter(|open| &open.name == name) else {
            return Vec::new();
        };
        if open.guide_deleted {
            return Vec::new();
        }
        let Some(entry) = self
            .workspaces
            .iter()
            .find(|entry| &entry.workspace.name == name)
        else {
            return Vec::new();
        };
        let requested_thread =
            pending_request(self, &repo, entry).map(|request| request.thread_id.clone());
        let pending = requested_thread.is_some();
        let sending = self
            .guide_sends
            .values()
            .any(|send| send.is_for(&repo, &entry.workspace));
        let uncertain = may_have_arrived(self, &repo, &entry.workspace);
        let mut effects = Vec::new();
        let watch = self.guide_watches.get(name);
        let attempt = watch.map_or(0, |watch| watch.attempt);
        if let Some(thread_id) = requested_thread
            && !watch.is_some_and(|watch| watch.stopped)
        {
            self.next_guide_request += 1;
            let progress_request = self.next_guide_request;
            self.guide_watches
                .entry(name.clone())
                .or_default()
                .progress_request = Some(progress_request);
            effects.push(Effect::LoadGuideProgress {
                repo: repo.clone(),
                workspace: entry.workspace.clone(),
                thread_id,
                request: progress_request,
            });
        }
        if pending && turn.is_multiple_of(4) {
            effects.push(Effect::LoadGuideCandidates {
                repo: repo.clone(),
                workspace: entry.workspace.clone(),
                attempt,
            });
        }
        if (matches!(tab, super::Tab::Guide) || pending || sending || uncertain)
            && open.guide_load_request.is_none()
        {
            let known = known_guide(self);
            effects.push(Effect::LoadGuide {
                request: 0,
                repo,
                workspace: entry.workspace.clone(),
                current: open.diff.ready().cloned(),
                known,
            });
        }
        effects
    }

    pub(super) fn accept_guide_background(&mut self, msg: Msg) -> Option<Vec<Effect>> {
        match msg {
            Msg::GuideLoaded {
                request,
                workspace,
                known,
                result,
            } => {
                if request != 0 {
                    return None;
                }
                let Route::Workspace { name, .. } = &self.route else {
                    return None;
                };
                if name != &workspace {
                    return None;
                }
                let open = self.open.as_ref().filter(|open| {
                    open.name == workspace
                        && open.guide_load_request.is_none()
                        && shown_guide(&open.guide_load) == known.generated_at
                })?;
                let effects = match result {
                    Ok(GuideLoadResult::Unchanged) => None,
                    Err(text) => {
                        // The thread may have left a guide nobody can read: say that
                        // instead of showing the old one as if nothing had arrived.
                        if !read_after_stop(self, &workspace, &known) {
                            return None;
                        }
                        let failed = GuideLoad::Failed(text);
                        let open = self.open.as_mut()?;
                        (open.guide_load != failed).then(|| {
                            open.guide_load = failed;
                            Vec::new()
                        })
                    }
                    Ok(GuideLoadResult::Missing)
                        if matches!(open.guide_load, GuideLoad::Missing) =>
                    {
                        None
                    }
                    Ok(GuideLoadResult::Missing) => {
                        let effects = apply_guide_result(
                            self,
                            &workspace,
                            Ok(GuideLoadResult::Missing),
                            false,
                        );
                        Some(effects)
                    }
                    Ok(GuideLoadResult::Loaded(resolved)) => {
                        let effects = apply_guide_result(
                            self,
                            &workspace,
                            Ok(GuideLoadResult::Loaded(resolved)),
                            false,
                        );
                        Some(effects)
                    }
                };
                let confirmed =
                    read_after_stop(self, &workspace, &known) && confirm_stopped(self, &workspace);
                effects.or_else(|| confirmed.then(Vec::new))
            }
            Msg::GuideProgressLoaded {
                workspace,
                request,
                progress,
            } => guide_progress(self, &workspace, request, progress).then(Vec::new),
            Msg::GuideCandidatesLoaded {
                workspace,
                attempt,
                result,
            } => {
                let Route::Workspace { name, .. } = &self.route else {
                    return None;
                };
                if name != &workspace {
                    return None;
                }
                guide_candidates(self, &workspace, attempt, result)
            }
            _ => None,
        }
    }
}
