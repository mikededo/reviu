use serde::Serialize;

use crate::app::diff_rows::{FileNote, Row};
use crate::app::file_tree::{TreeKind, TreeRow};
use crate::app::state::{AppState, DiffStats, Load, Route, WorkspaceEntry, workspace_visible};
use crate::domain::diff::{Diff, FileStatus, Hunk, Line, LineKind};
use crate::domain::review::ReviewStatus;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SidebarItem {
    pub name: String,
    pub status: ReviewStatus,
    pub working: bool,
    pub active: bool,
    pub hidden: bool,
}

pub fn sidebar(state: &AppState) -> Vec<SidebarItem> {
    let active = match &state.route {
        Route::Workspace { name, .. } => Some(name.as_str()),
        Route::Home => None,
    };
    state
        .workspaces
        .iter()
        .filter(|entry| workspace_visible(state, entry))
        .map(|entry| SidebarItem {
            name: entry.workspace.name.clone(),
            status: status_of(entry),
            working: working(entry),
            active: active == Some(entry.workspace.name.as_str()),
            hidden: entry.review.hidden,
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct HomeModel {
    pub reviewed: u32,
    pub total: u32,
    pub additions: u32,
    pub deletions: u32,
    pub drafts: u32,
    pub has_hidden: bool,
    pub next: Option<String>,
    pub cards: Vec<HomeCard>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct HomeCard {
    pub name: String,
    pub repo: String,
    pub title: String,
    pub status: ReviewStatus,
    pub working: bool,
    pub drafts: u32,
    pub stats: Load<DiffStats>,
}

pub fn home(state: &AppState) -> HomeModel {
    let repo_name = repo_name(state);
    let mut reviewed = 0;
    let mut total = 0;
    let mut additions = 0;
    let mut deletions = 0;
    let mut drafts = 0;
    let mut next = None;
    let mut cards = Vec::new();
    for entry in visible(state) {
        let status = status_of(entry);
        let entry_drafts = drafts_of(entry);
        total += 1;
        if status == ReviewStatus::Reviewed {
            reviewed += 1;
        } else if next.is_none() {
            next = Some(entry.workspace.name.clone());
        }
        if let Load::Ready(stats) = &entry.stats {
            additions += stats.additions;
            deletions += stats.deletions;
        }
        drafts += entry_drafts;
        cards.push(HomeCard {
            name: entry.workspace.name.clone(),
            repo: repo_name.clone(),
            title: card_title(entry),
            status,
            working: working(entry),
            drafts: entry_drafts,
            stats: entry.stats.clone(),
        });
    }
    HomeModel {
        reviewed,
        total,
        additions,
        deletions,
        drafts,
        has_hidden: state.workspaces.iter().any(|entry| entry.review.hidden),
        next,
        cards,
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct HeaderModel {
    pub name: String,
    pub repo: String,
    pub status: ReviewStatus,
    pub working: bool,
    pub base: String,
    pub head: String,
    pub files: u32,
    pub additions: u32,
    pub deletions: u32,
    pub drafts: u32,
}

pub fn header(state: &AppState) -> Option<HeaderModel> {
    let Route::Workspace { name, .. } = &state.route else {
        return None;
    };
    let entry = state
        .workspaces
        .iter()
        .find(|entry| entry.workspace.name == *name)?;
    let (base, head, files, additions, deletions) = state
        .open
        .as_ref()
        .filter(|open| open.name == *name)
        .and_then(|open| open.diff.ready())
        .map(|diff| {
            let stats = DiffStats::of(diff);
            (
                diff.range.base.short(),
                diff.range.head.short(),
                stats.files,
                stats.additions,
                stats.deletions,
            )
        })
        .unwrap_or_default();
    Some(HeaderModel {
        name: entry.workspace.name.clone(),
        repo: repo_name(state),
        status: status_of(entry),
        working: working(entry),
        base,
        head,
        files,
        additions,
        deletions,
        drafts: drafts_of(entry),
    })
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RowView {
    FileHeader {
        file: usize,
        path: String,
        old_path: Option<String>,
        status: FileStatus,
        additions: u32,
        deletions: u32,
        seen: bool,
        collapsed: bool,
        selected: bool,
    },
    HunkHeader {
        text: String,
    },
    Line {
        kind: LineKind,
        old_no: Option<u32>,
        new_no: Option<u32>,
        text: String,
    },
    SplitLine {
        left: Option<SideLine>,
        right: Option<SideLine>,
    },
    Note {
        note: FileNote,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SideLine {
    pub kind: LineKind,
    pub no: u32,
    pub text: String,
}

pub fn row_count(state: &AppState) -> usize {
    let Some(open) = state.open.as_ref() else {
        return 0;
    };
    if open.diff.ready().is_none() {
        return 0;
    }
    open.rows.rows.len()
}

pub fn hidden_files(state: &AppState) -> usize {
    let Some(open) = state.open.as_ref() else {
        return 0;
    };
    let Some(diff) = open.diff.ready() else {
        return 0;
    };
    diff.files
        .iter()
        .filter(|file| state.settings.hides_file(file.path.as_str()))
        .count()
}

pub fn seen_count(state: &AppState) -> usize {
    let Some(open) = state.open.as_ref() else {
        return 0;
    };
    let Some(diff) = open.diff.ready() else {
        return 0;
    };
    let Some(entry) = state
        .workspaces
        .iter()
        .find(|entry| entry.workspace.name == open.name)
    else {
        return 0;
    };
    diff.files
        .iter()
        .filter(|file| entry.review.is_seen(file))
        .count()
}

pub fn row_view(state: &AppState, row: usize) -> Option<RowView> {
    let open = state.open.as_ref()?;
    let diff = open.diff.ready()?;
    let row = open.rows.rows.get(row)?;
    match row {
        Row::FileHeader { file } => {
            let file_diff = diff.files.get(*file)?;
            let seen = state
                .workspaces
                .iter()
                .find(|entry| entry.workspace.name == open.name)
                .is_some_and(|entry| entry.review.is_seen(file_diff));
            Some(RowView::FileHeader {
                file: *file,
                path: file_diff.path.as_str().to_string(),
                old_path: file_diff
                    .old_path
                    .as_ref()
                    .map(|path| path.as_str().to_string()),
                status: file_diff.status,
                additions: file_diff.additions,
                deletions: file_diff.deletions,
                seen,
                collapsed: open.collapsed.contains(&file_diff.path),
                selected: open.selected.contains(file),
            })
        }
        Row::HunkHeader { file, hunk } => {
            let hunk = diff.files.get(*file)?.hunks.get(*hunk)?;
            Some(RowView::HunkHeader {
                text: hunk_text(hunk),
            })
        }
        Row::Line { file, hunk, line } => {
            let line = diff.files.get(*file)?.hunks.get(*hunk)?.lines.get(*line)?;
            Some(RowView::Line {
                kind: line.kind,
                old_no: line.old_no,
                new_no: line.new_no,
                text: line.text.clone(),
            })
        }
        Row::SplitLine {
            file,
            hunk,
            left,
            right,
        } => {
            let lines = &diff.files.get(*file)?.hunks.get(*hunk)?.lines;
            let left = left.and_then(|index| lines.get(index).map(|line| side_line(line, true)));
            let right = right.and_then(|index| lines.get(index).map(|line| side_line(line, false)));
            Some(RowView::SplitLine { left, right })
        }
        Row::Note { file, note } => {
            diff.files.get(*file)?;
            Some(RowView::Note { note: *note })
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct TreeRowView {
    pub depth: u16,
    pub name: String,
    pub path: String,
    pub dir: bool,
    pub collapsed: bool,
    pub file: Option<usize>,
    pub status: Option<FileStatus>,
    pub additions: u32,
    pub deletions: u32,
    pub seen: bool,
    pub selected: bool,
    pub current: bool,
}

pub fn tree(state: &AppState) -> Vec<TreeRowView> {
    let Some(open) = state.open.as_ref() else {
        return Vec::new();
    };
    let diff = open.diff.ready().map(|diff| &**diff);
    open.tree
        .iter()
        .map(|row| tree_row(row, &open.selected, diff))
        .collect()
}

fn tree_row(
    row: &TreeRow,
    selected: &std::collections::BTreeSet<usize>,
    diff: Option<&Diff>,
) -> TreeRowView {
    let (dir, collapsed, file, status, seen) = match &row.kind {
        TreeKind::Dir { collapsed } => (true, *collapsed, None, None, false),
        TreeKind::File { file, status, seen } => (false, false, Some(*file), Some(*status), *seen),
    };
    let (additions, deletions) = file
        .and_then(|file| diff.and_then(|diff| diff.files.get(file)))
        .map_or((0, 0), |file| (file.additions, file.deletions));
    TreeRowView {
        depth: row.depth,
        name: row.name.clone(),
        path: row.path.as_str().to_string(),
        dir,
        collapsed,
        file,
        status,
        additions,
        deletions,
        seen,
        selected: file.is_some_and(|file| selected.contains(&file)),
        current: false,
    }
}

fn visible(state: &AppState) -> impl Iterator<Item = &WorkspaceEntry> {
    state
        .workspaces
        .iter()
        .filter(|entry| workspace_visible(state, entry))
}

fn repo_name(state: &AppState) -> String {
    state
        .repo
        .ready()
        .map(|repo| repo.name.clone())
        .unwrap_or_default()
}

fn status_of(entry: &WorkspaceEntry) -> ReviewStatus {
    entry.review.status(&entry.workspace.head.commit)
}

fn working(entry: &WorkspaceEntry) -> bool {
    entry.threads.iter().any(|thread| thread.working)
}

fn drafts_of(entry: &WorkspaceEntry) -> u32 {
    entry.review.drafts.len() as u32
}

fn card_title(entry: &WorkspaceEntry) -> String {
    let first = entry
        .workspace
        .head
        .description
        .lines()
        .next()
        .unwrap_or("");
    if first.is_empty() {
        entry.workspace.name.clone()
    } else {
        first.to_string()
    }
}

fn hunk_text(hunk: &Hunk) -> String {
    let base = format!(
        "@@ -{},{} +{},{} @@",
        hunk.old_start, hunk.old_len, hunk.new_start, hunk.new_len
    );
    if hunk.heading.is_empty() {
        base
    } else {
        format!("{base} {}", hunk.heading)
    }
}

fn side_line(line: &Line, old_side: bool) -> SideLine {
    let no = if old_side {
        line.old_no.or(line.new_no)
    } else {
        line.new_no.or(line.old_no)
    }
    .unwrap_or(0);
    SideLine {
        kind: line.kind,
        no,
        text: line.text.clone(),
    }
}
