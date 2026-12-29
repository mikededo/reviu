mod connectors;
pub(super) mod sent_code;

pub use connectors::{
    SidebarConnector, SidebarConnectorStart, SidebarConnectors, stack_connectors,
};

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Range;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::app::context;
use crate::app::diff_rows::{FileNote, Row};
use crate::app::file_tree::{TreeKind, TreeRow};
use crate::app::find;
pub use crate::app::guide_view::*;
use crate::app::state::guide::{GuideLoad, ResolvedGuide, stop_for_point};
use crate::app::state::{
    AppState, Comparison, DiffStats, InstalledUpdate, Load, OpenWorkspace, Route, ThemeDraft,
    UpdateNotice, WorkspaceEntry, shown_since_label, sidebar_pending, workspace_active,
    workspace_pending, workspace_visible,
};
use crate::domain::config::LaunchApp;
use crate::domain::diff::{Diff, FileDiff, FileStatus, Hunk, Line, LineKind};
use crate::domain::diff_detail::{FileDetail, MoveTarget, paired_line, word_marks};
use crate::domain::markdown::{MAX_ANSWER_CELLS, tables_fit};
use crate::domain::review::{
    Anchor, AnchorState, Comment, FileLines, ReviewStatus, Side, Target, file_lines,
    sent_comment_id,
};
use crate::domain::theme::{
    Appearance, CustomTheme, ThemeId, ThemeNameError, TokenGroup, TokenKind, catalog,
    check_theme_name, offered_included_themes, resolve_theme, valid_tokens,
};
use crate::domain::workspace::{
    CommitId, DiffRange, Repo, RepoPath, WorkspaceBookmarks, WorkspaceParent,
};
use sent_code::{Evidence, SentDiff};

pub(super) fn can_open_formatted(
    state: &AppState,
    open: &OpenWorkspace,
    diff: &Diff,
    file: &FileDiff,
) -> bool {
    use crate::domain::markdown::{MAX_RENDER_LINES, MarkdownView, is_markdown_path};
    let Some(workspace) = state
        .markdown_workspace()
        .filter(|workspace| workspace.name == open.name)
    else {
        return false;
    };
    let current_endpoint = if workspace.checkout_path().is_some() {
        !matches!(open.comparison, Comparison::Range { head: Some(_), .. })
    } else {
        diff.range.head == workspace.head.commit
    };
    current_endpoint
        && is_markdown_path(file.path.as_str())
        && file.status != FileStatus::Deleted
        && !file.binary
        && file.additions as usize <= MAX_RENDER_LINES
        && state
            .file_browser()
            .and_then(|browser| browser.tabs.iter().find(|tab| tab.path == file.path))
            .is_none_or(|tab| {
                tab.content.ready().is_none() || tab.markdown(MarkdownView::Formatted).available
            })
}

pub fn notice_text(state: &AppState) -> Option<&str> {
    if state.draft_undo_token().is_some() {
        return Some("Comentario eliminado");
    }
    state
        .feedback_close_notice()
        .or_else(|| state.notice.as_ref().map(|notice| notice.text.as_str()))
        .filter(|text| *text != "No se pudo abrir el repositorio" || !needs_project(state))
}

pub fn update_notice(state: &AppState) -> Option<UpdateNotice> {
    state.update_notice
}

pub fn installed_update(state: &AppState) -> Option<&InstalledUpdate> {
    state.installed_update.as_ref()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub enum ProjectState {
    Loading,
    Ready,
    Failed(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SidebarProject {
    pub path: PathBuf,
    pub name: String,
    pub live: bool,
    pub folded: bool,
    pub state: ProjectState,
    pub removable: bool,
    pub inert: bool,
    pub rows: Vec<SidebarItem>,
    pub empty: Vec<SidebarItem>,
    pub empty_open: bool,
    pub bookmark_rows: Vec<SidebarItem>,
    pub rail: Vec<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SidebarItem {
    pub name: String,
    #[serde(rename = "path")]
    pub checkout_path: Option<PathBuf>,
    pub status: ReviewStatus,
    pub working: bool,
    pub active: bool,
    pub hidden: bool,
    pub visibility_label: &'static str,
    pub stats: Option<DiffStats>,
    pub stacked: bool,
    pub parent: Option<String>,
    pub more: u32,
    pub open: bool,
    /// Bookmark levels of the workspace's own changes; the toggle shows at two or more.
    pub levels: u32,
    pub levels_open: bool,
    /// Set on a bookmark sub-row, which stands under its workspace row.
    pub level: Option<SidebarLevel>,
}

/// The bookmark level a sub-row shows. Its click names `workspace` and the
/// level's `commit`; core finds the range in the layout it holds then.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SidebarLevel {
    pub workspace: String,
    pub label: String,
    pub name: String,
    pub commit: CommitId,
}

pub fn sidebar(state: &AppState) -> Vec<SidebarProject> {
    sidebar_at_depth(state, SidebarDepth::Visible)
}

#[derive(Clone, Copy)]
enum SidebarDepth {
    Visible,
    Full,
}

fn sidebar_at_depth(state: &AppState, depth: SidebarDepth) -> Vec<SidebarProject> {
    let live = state.repo.ready();
    let mut projects: Vec<_> = state
        .projects
        .iter()
        .map(|slot| {
            let key = state.project_key(slot);
            if let Some(repo) = live.filter(|repo| repo.root == key) {
                return live_sidebar(state, repo, depth);
            }
            let (repo, loading) = match &slot.overview {
                Load::Ready(overview) => (Some(&overview.repo), ProjectState::Ready),
                Load::Idle | Load::Loading => (None, ProjectState::Loading),
                Load::Failed(error) => (None, ProjectState::Failed(error.clone())),
            };
            let mut project = sidebar_project(state, key, repo, false, loading, slot.declared);
            if let Some(overview) = slot.overview.ready() {
                sidebar_rows(
                    state,
                    &mut project,
                    &overview.workspaces,
                    &overview.parents,
                    &overview.bookmarks,
                    depth,
                );
            }
            project
        })
        .collect();
    if let Some(repo) = live
        && !projects.iter().any(|project| project.live)
    {
        projects.push(live_sidebar(state, repo, depth));
    }
    projects.sort_by_key(|project| project.inert);
    projects
}

fn live_sidebar(state: &AppState, repo: &Repo, depth: SidebarDepth) -> SidebarProject {
    let mut project = sidebar_project(
        state,
        &repo.root,
        Some(repo),
        true,
        ProjectState::Ready,
        false,
    );
    sidebar_rows(
        state,
        &mut project,
        &state.workspaces,
        &state.parents,
        &state.bookmarks,
        depth,
    );
    project
}

fn sidebar_project(
    state: &AppState,
    path: &Path,
    repo: Option<&Repo>,
    live: bool,
    loading: ProjectState,
    removable: bool,
) -> SidebarProject {
    SidebarProject {
        path: path.to_path_buf(),
        name: project_name(path, repo),
        live,
        folded: state.folded_projects.contains(path),
        state: loading,
        removable,
        inert: false,
        rows: Vec::new(),
        empty: Vec::new(),
        empty_open: state.open_empty.contains(path),
        bookmark_rows: Vec::new(),
        rail: Vec::new(),
    }
}

fn sidebar_rows(
    state: &AppState,
    project: &mut SidebarProject,
    entries: &[WorkspaceEntry],
    parents: &BTreeMap<String, WorkspaceParent>,
    bookmarks: &BTreeMap<String, WorkspaceBookmarks>,
    depth: SidebarDepth,
) {
    let mut rows = Vec::new();
    let mut bookmark_rows = Vec::new();
    let mut pending = false;
    for entry in entries {
        let hidden = entry.review.hidden;
        if hidden && !state.show_hidden {
            continue;
        }
        if sidebar_pending(state, &project.path, parents, entry) {
            pending = true;
            continue;
        }
        let status = status_of(entry);
        let stats = sidebar_stats(state, &project.path, parents, entry);
        let empty = stats.is_some_and(|stats| stats.files == 0);
        let active =
            project.live && crate::app::state::workspace_active(state, &entry.workspace.name);
        let item = SidebarItem {
            name: entry.workspace.name.clone(),
            checkout_path: entry.workspace.checkout_path().map(Path::to_path_buf),
            status,
            working: working(entry),
            active,
            hidden,
            visibility_label: visibility_label(hidden),
            stats,
            stacked: false,
            parent: None,
            more: 0,
            open: false,
            levels: 0,
            levels_open: false,
            level: None,
        };
        if item.checkout_path.is_none() {
            if !empty {
                bookmark_rows.push(item);
            }
        } else if !empty || (active && state.settings.hide_empty) {
            rows.push(item);
        } else if !state.settings.hide_empty {
            project.empty.push(item);
        }
    }
    let forest = sidebar_forest(state, &project.path, rows, parents, depth);
    project.rows = with_levels(state, &project.path, project.live, forest, bookmarks);
    project.bookmark_rows =
        with_levels(state, &project.path, project.live, bookmark_rows, bookmarks);
    project.inert = !pending
        && project.rows.is_empty()
        && project.empty.is_empty()
        && project.bookmark_rows.is_empty();
    let mut rail: Vec<usize> = project
        .rows
        .iter()
        .enumerate()
        .filter(|(_, row)| !row.stacked)
        .map(|(index, _)| index)
        .collect();
    if !project.empty.is_empty() {
        let empty_group = project.rows.len();
        rail.push(empty_group);
        if project.empty_open {
            rail.extend(empty_group + 1..=empty_group + project.empty.len());
        }
    }
    project.rail = rail;
}

pub fn sidebar_stats(
    state: &AppState,
    root: &Path,
    parents: &BTreeMap<String, WorkspaceParent>,
    entry: &WorkspaceEntry,
) -> Option<DiffStats> {
    if parents.contains_key(&entry.workspace.name) {
        state.parent_stats(root, &entry.workspace.name)
    } else {
        state.known_stats(root, entry)
    }
}

fn sidebar_forest(
    state: &AppState,
    root: &Path,
    rows: Vec<SidebarItem>,
    parents: &BTreeMap<String, WorkspaceParent>,
    depth: SidebarDepth,
) -> Vec<SidebarItem> {
    let in_forest = |row: &SidebarItem| !row.stats.is_some_and(|stats| stats.files == 0);
    let indices: BTreeMap<_, _> = rows
        .iter()
        .enumerate()
        .filter(|(_, row)| in_forest(row))
        .map(|(index, row)| (row.name.as_str(), index))
        .collect();
    let names: Vec<String> = rows.iter().map(|row| row.name.clone()).collect();
    let mut roots = Vec::new();
    let mut parent_of = vec![None; rows.len()];
    let mut children = vec![Vec::new(); rows.len()];
    for (index, row) in rows.iter().enumerate() {
        let parent = parents
            .get(&row.name)
            .and_then(|parent| indices.get(parent.name.as_str()));
        if let Some(&parent) = parent.filter(|_| in_forest(row)) {
            parent_of[index] = Some(parent);
            children[parent].push(index);
        } else {
            roots.push(index);
        }
    }
    let mut output = Vec::with_capacity(rows.len());
    for index in roots {
        output.push(rows[index].clone());
        for &child in &children[index] {
            let mut row = rows[child].clone();
            row.stacked = true;
            row.parent = Some(names[index].clone());
            let mut pending = children[child].iter().rev().copied().collect::<Vec<_>>();
            let mut descendants = Vec::new();
            while let Some(next) = pending.pop() {
                descendants.push(next);
                pending.extend(children[next].iter().rev().copied());
            }
            row.more = descendants.len() as u32;
            row.open = row.more > 0
                && (matches!(depth, SidebarDepth::Full)
                    || state
                        .open_stacks
                        .contains(&(root.to_owned(), row.name.clone())));
            let open = row.open;
            output.push(row);
            if open {
                output.extend(descendants.into_iter().map(|index| {
                    let mut row = rows[index].clone();
                    row.stacked = true;
                    row.parent = parent_of[index].map(|parent| names[parent].clone());
                    row
                }));
            }
        }
    }
    output
}

/// Puts a sub-row under each unfolded workspace row with two or more bookmark
/// levels, right after the row and before its stacked workspaces.
fn with_levels(
    state: &AppState,
    root: &Path,
    live: bool,
    rows: Vec<SidebarItem>,
    bookmarks: &BTreeMap<String, WorkspaceBookmarks>,
) -> Vec<SidebarItem> {
    let mut output = Vec::with_capacity(rows.len());
    for mut row in rows {
        let Some(bookmarks) = bookmarks
            .get(&row.name)
            .filter(|bookmarks| bookmarks.unfolds())
        else {
            output.push(row);
            continue;
        };
        row.levels = bookmarks.levels.len() as u32;
        row.levels_open = state
            .open_levels
            .contains(&(root.to_owned(), row.name.clone()));
        if !row.levels_open {
            output.push(row);
            continue;
        }
        let levels = level_rows(state, root, live, &row, bookmarks);
        // The sub-row that is open takes the selection, so its workspace row does not.
        row.active = row.active && !levels.iter().any(|level| level.active);
        output.push(row);
        output.extend(levels);
    }
    output
}

/// A level row hangs from its workspace row as a stacked workspace does, so
/// the connectors give it the same lane: a turn under a root workspace, the
/// straight line under a stacked one. It is keyed by its workspace and commit,
/// which a level inserted below it cannot reuse.
fn level_rows(
    state: &AppState,
    root: &Path,
    live: bool,
    row: &SidebarItem,
    bookmarks: &WorkspaceBookmarks,
) -> Vec<SidebarItem> {
    let open = state
        .open
        .as_ref()
        .filter(|open| live && open.name == row.name && workspace_active(state, &row.name));
    bookmarks
        .level_ranges()
        .zip(&bookmarks.levels)
        .map(|((base, commit), level)| {
            let (label, name) = level_names(&level.refs);
            let opened = bookmarks.opened_head(commit);
            let active = open.is_some_and(|open| {
                matches!(&open.comparison, Comparison::Range { base: shown, head }
                    if shown == base && head.as_ref() == opened)
            });
            SidebarItem {
                // A name no workspace can take keeps the sub-row apart in the connectors.
                name: format!("{}\u{1}{}", row.name, commit.as_str()),
                checkout_path: row.checkout_path.clone(),
                status: row.status,
                working: false,
                active,
                hidden: row.hidden,
                visibility_label: row.visibility_label,
                stats: state.level_stats(root, base, commit),
                stacked: true,
                parent: Some(row.name.clone()),
                more: 0,
                open: false,
                levels: 0,
                levels_open: false,
                level: Some(SidebarLevel {
                    workspace: row.name.clone(),
                    label,
                    name,
                    commit: commit.clone(),
                }),
            }
        })
        .collect()
}

/// A bookmark's label drops its first `segment/`, as `miquelddg/x` shows `x`;
/// the full names go in the description.
fn level_names(refs: &[String]) -> (String, String) {
    let label = refs
        .iter()
        .map(|name| name.split_once('/').map_or(name.as_str(), |(_, rest)| rest))
        .collect::<Vec<_>>()
        .join(" · ");
    (label, refs.join(" · "))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ProjectItem {
    pub name: String,
    pub root: String,
    pub active: bool,
    pub removable: bool,
}

/// Every known project, the latest active first: a project is as active as its most recently
/// written workspace. Projects whose workspaces have not loaded keep the config's order after them.
pub fn projects(state: &AppState) -> Vec<ProjectItem> {
    let live = state.repo.ready();
    let mut items: Vec<_> = state
        .projects
        .iter()
        .map(|slot| {
            let key = state.project_key(slot);
            let active = live.is_some_and(|repo| repo.root == key);
            let (repo, entries) = if active {
                (live, Some(state.workspaces.as_slice()))
            } else {
                let overview = slot.overview.ready();
                (
                    overview.map(|overview| &overview.repo),
                    overview.map(|overview| overview.workspaces.as_slice()),
                )
            };
            let item = ProjectItem {
                name: project_name(key, repo),
                root: key.display().to_string(),
                active,
                removable: slot.declared && !active,
            };
            (item, entries.and_then(latest_activity))
        })
        .collect();
    if let Some(repo) = live
        && !items.iter().any(|(project, _)| project.active)
    {
        let item = ProjectItem {
            name: repo.name.clone(),
            root: repo.root.display().to_string(),
            active: true,
            removable: false,
        };
        items.push((item, latest_activity(&state.workspaces)));
    }
    items.sort_by_key(|(_, active_at)| std::cmp::Reverse(*active_at));
    items.into_iter().map(|(item, _)| item).collect()
}

fn latest_activity(entries: &[WorkspaceEntry]) -> Option<i64> {
    entries
        .iter()
        .filter_map(|entry| entry.workspace.active_at)
        .max()
}

fn project_name(path: &Path, repo: Option<&Repo>) -> String {
    repo.map_or_else(
        || {
            path.file_name()
                .unwrap_or(path.as_os_str())
                .to_string_lossy()
                .into_owned()
        },
        |repo| repo.name.clone(),
    )
}

pub fn can_launch(state: &AppState, app: LaunchApp) -> bool {
    state
        .config
        .ready()
        .and_then(|config| config.app(app))
        .is_some()
}

/// A change count as the lists show it: in full below 10 000, else rounded
/// to three digits with a `k` or `M`, as `12.3k`, `196k` or `1.23M`. Past
/// 999.5 million the millions take a fourth digit, `4290M`: no unit beyond
/// `M` reads the same in Spanish and English, and no diff gets there.
pub fn short_count(value: u32) -> String {
    if value < 10_000 {
        return value.to_string();
    }
    let value = u64::from(value);
    // Round once, half up, to three significant digits; the unit follows the
    // rounded value, so 999 500 reads `1M`, not `1000k`.
    let step = 10u64.pow(value.ilog10() - 2);
    let rounded = (value + step / 2) / step * step;
    let (unit, places, suffix) = if rounded < 1_000_000 {
        (1_000, 3, "k")
    } else {
        (1_000_000, 6, "M")
    };
    let whole = (rounded / unit).to_string();
    let fraction = format!("{:0places$}", rounded % unit);
    let fraction = fraction[..3usize.saturating_sub(whole.len())].trim_end_matches('0');
    if fraction.is_empty() {
        format!("{whole}{suffix}")
    } else {
        format!("{whole}.{fraction}{suffix}")
    }
}

/// `path` with the home folder written `~`, as a shell prompt shows it. A
/// folder that only starts with the same letters, `/Users/me2` for
/// `/Users/me`, keeps its whole path.
pub fn tilde_path(path: &Path, home: Option<&Path>) -> String {
    let Some(rest) = home
        .filter(|home| home.parent().is_some())
        .and_then(|home| path.strip_prefix(home).ok())
    else {
        return path.display().to_string();
    };
    if rest.as_os_str().is_empty() {
        "~".to_string()
    } else {
        format!("~/{}", rest.display())
    }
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
    pub settled: bool,
    pub inicio_count: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct HomeCard {
    pub name: String,
    pub project: PathBuf,
    pub repo: String,
    pub title: String,
    pub status: ReviewStatus,
    pub working: bool,
    pub drafts: u32,
    pub stats: Load<DiffStats>,
    pub active_at: Option<i64>,
    pub visibility_label: &'static str,
}

pub fn needs_project(state: &AppState) -> bool {
    matches!(&state.repo, Load::Failed(message) if message.starts_with("not a repository:"))
}

/// One listed project's workspaces, for the lists that reach every project.
pub(crate) struct ProjectWorkspaces<'a> {
    pub root: &'a Path,
    pub name: String,
    pub live: bool,
    pub entries: &'a [WorkspaceEntry],
}

/// The open project first, then every other listed project whose overview has loaded, in
/// the sidebar's order.
pub(crate) fn project_workspaces(state: &AppState) -> Vec<ProjectWorkspaces<'_>> {
    let live = state.repo.ready();
    let mut lists: Vec<ProjectWorkspaces<'_>> = live
        .map(|repo| ProjectWorkspaces {
            root: &repo.root,
            name: repo.name.clone(),
            live: true,
            entries: &state.workspaces,
        })
        .into_iter()
        .collect();
    for slot in &state.projects {
        let key = state.project_key(slot);
        if live.is_some_and(|repo| repo.root == key) {
            continue;
        }
        if let Some(overview) = slot.overview.ready() {
            lists.push(ProjectWorkspaces {
                root: key,
                name: project_name(key, Some(&overview.repo)),
                live: false,
                entries: &overview.workspaces,
            });
        }
    }
    lists
}

/// Home lists only this many workspaces; the palette reaches the rest.
pub const HOME_RECENT: usize = 5;

pub fn home(state: &AppState) -> HomeModel {
    let mut reviewed = 0;
    let mut total = 0;
    let mut additions = 0;
    let mut deletions = 0;
    let mut drafts = 0;
    let mut next = None;
    let mut cards = Vec::new();
    let mut reviews_read = true;
    for entry in visible(state) {
        reviews_read &= entry.review_error.is_none();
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
    }
    for project in project_workspaces(state) {
        for entry in project
            .entries
            .iter()
            .filter(|entry| workspace_visible(state, project.root, entry))
        {
            cards.push(HomeCard {
                name: entry.workspace.name.clone(),
                project: project.root.to_path_buf(),
                repo: project.name.clone(),
                title: card_title(entry),
                status: status_of(entry),
                working: working(entry),
                drafts: drafts_of(entry),
                stats: entry.stats.clone(),
                active_at: entry.workspace.active_at,
                visibility_label: visibility_label(entry.review.hidden),
            });
        }
    }
    // Latest activity first; workspaces without a known time keep the sidebar's order after them.
    cards.sort_by_key(|card| std::cmp::Reverse(card.active_at));
    cards.truncate(HOME_RECENT);
    let settled = home_settled(state);
    let inicio_count = (settled && reviews_read && home_reads_succeeded(state))
        .then(|| format!("{reviewed}/{total}"));
    HomeModel {
        reviewed,
        total,
        additions,
        deletions,
        drafts,
        has_hidden: state.workspaces.iter().any(|entry| entry.review.hidden),
        next,
        cards,
        settled,
        inicio_count,
    }
}

fn visibility_label(hidden: bool) -> &'static str {
    if hidden { "Mostrar" } else { "Ocultar" }
}

fn home_reads_succeeded(state: &AppState) -> bool {
    let Some(repo) = state.repo.ready() else {
        return false;
    };
    state.settings_load.ready().is_some()
        && state.config.ready().is_some()
        && state
            .projects
            .iter()
            .all(|slot| state.project_key(slot) == repo.root || slot.overview.ready().is_some())
}

/// Every list Home draws from has been read and every workspace in it has
/// been decided, so an empty *Recientes* is final.
pub fn home_settled(state: &AppState) -> bool {
    let live = state.repo.ready().map(|repo| repo.root.as_path());
    state.settings_load.is_settled()
        && state.config.is_settled()
        && !state.seeding_projects()
        && state.repo.is_settled()
        && state
            .projects
            .iter()
            .all(|slot| Some(state.project_key(slot)) == live || slot.overview.is_settled())
        && project_workspaces(state).iter().all(|project| {
            !project
                .entries
                .iter()
                .any(|entry| workspace_pending(state, project.root, entry))
        })
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct HeaderModel {
    pub can_review: bool,
    pub name: String,
    pub repo: String,
    pub status: ReviewStatus,
    pub working: bool,
    pub base: String,
    pub head: String,
    pub base_id: String,
    pub head_id: String,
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
    let open = state
        .open
        .as_ref()
        .filter(|open| open.name == *name && open.diff.ready().is_some());
    let displayed = open.and_then(|open| open.diff.ready());
    let (base, head, base_id, head_id, files, additions, deletions, status) = match displayed {
        Some(diff) => {
            let stats = DiffStats::of(diff);
            let (base, head) =
                range_names(state, entry, open.expect("open workspace"), &diff.range);
            (
                base,
                head,
                diff.range.base.short(),
                diff.range.head.short(),
                stats.files,
                stats.additions,
                stats.deletions,
                entry.review.status(&diff.range.head),
            )
        }
        None => (
            String::new(),
            String::new(),
            String::new(),
            String::new(),
            0,
            0,
            0,
            status_of(entry),
        ),
    };
    Some(HeaderModel {
        can_review: displayed.is_some() && entry.review_error.is_none(),
        name: entry.workspace.name.clone(),
        repo: repo_name(state),
        status,
        working: working(entry),
        base,
        head,
        base_id,
        head_id,
        files,
        additions,
        deletions,
        drafts: drafts_of(entry),
    })
}

fn range_names(
    state: &AppState,
    entry: &WorkspaceEntry,
    open: &OpenWorkspace,
    range: &DiffRange,
) -> (String, String) {
    let base = if matches!(open.comparison, Comparison::SinceReview { .. }) {
        shown_since_label(state).map(str::to_string)
    } else {
        None
    }
    .unwrap_or_else(|| side_name(state, entry, &range.base, false));
    let follows_checkout = !matches!(open.comparison, Comparison::Range { head: Some(_), .. });
    let head = side_name(state, entry, &range.head, follows_checkout);
    (base, head)
}

fn side_name(state: &AppState, entry: &WorkspaceEntry, commit: &CommitId, is_head: bool) -> String {
    let mut refs = BTreeSet::new();
    for bookmarks in state.bookmarks.values() {
        for level in &bookmarks.levels {
            if &level.commit == commit {
                refs.extend(level.refs.iter().cloned());
            }
        }
    }
    if let Some(stack) = state.open.as_ref().and_then(|open| open.stack.as_ref()) {
        for level in &stack.levels {
            if &level.commit == commit {
                refs.extend(level.refs.iter().cloned());
            }
        }
    }
    if entry.workspace.checkout_path().is_none() && &entry.workspace.head.commit == commit {
        refs.insert(entry.workspace.name.clone());
    }
    if let Some(name) = refs.into_iter().next() {
        return name;
    }
    if let Some(parent) = state.parents.get(&entry.workspace.name)
        && &parent.tip == commit
    {
        return parent.name.clone();
    }
    if is_head
        && entry.workspace.checkout_path().is_some()
        && &entry.workspace.head.commit == commit
    {
        return "cambios locales".to_string();
    }
    commit.short()
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct DraftView {
    pub id: String,
    pub body: String,
    pub path: String,
    pub side: Option<Side>,
    pub start: Option<u32>,
    pub end: Option<u32>,
    pub excerpt: String,
    pub outdated: bool,
    pub point: Option<String>,
    pub title: Option<String>,
    pub reply_to: Option<String>,
}

pub(super) fn draft_anchor_current(
    lines: &FileLines<'_>,
    anchor: &Anchor,
    made_at: &CommitId,
    range: &crate::domain::workspace::DiffRange,
    path_exists: bool,
) -> bool {
    match lines.state(anchor) {
        Some(status) => status == AnchorState::Valid,
        None => {
            path_exists
                && anchor.context_base.as_ref() == Some(&range.base)
                && *made_at == range.head
        }
    }
}

pub fn drafts(state: &AppState) -> Vec<DraftView> {
    let Route::Workspace { name, .. } = &state.route else {
        return Vec::new();
    };
    let Some(entry) = state
        .workspaces
        .iter()
        .find(|entry| entry.workspace.name == *name)
    else {
        return Vec::new();
    };
    if state.previewing(name) || entry.review.drafts.is_empty() {
        return Vec::new();
    }
    let Some((open, diff)) = state
        .open
        .as_ref()
        .filter(|open| open.name == *name)
        .and_then(|open| Some((open, open.diff.ready()?)))
    else {
        return entry
            .review
            .drafts
            .iter()
            .map(draft_view_without_diff)
            .collect();
    };
    let files: BTreeMap<&str, &FileDiff> = diff
        .files
        .iter()
        .enumerate()
        .map(|(index, file)| {
            let displayed = open.anchor_file(index).unwrap_or(file);
            (file.path.as_str(), displayed)
        })
        .collect();
    let mut line_maps: BTreeMap<&str, FileLines<'_>> = BTreeMap::new();
    for draft in &entry.review.drafts {
        if let Target::Lines(anchor) = &draft.target {
            line_maps
                .entry(anchor.path.as_str())
                .or_insert_with(|| file_lines(files.get(anchor.path.as_str()).copied()));
        }
    }
    entry
        .review
        .drafts
        .iter()
        .map(|draft| match &draft.target {
            Target::Lines(anchor) => DraftView {
                id: draft.id.clone(),
                body: draft.body.clone(),
                path: anchor.path.as_str().to_string(),
                side: Some(anchor.side),
                start: Some(anchor.start),
                end: Some(anchor.end),
                excerpt: anchor.excerpt.clone(),
                outdated: line_maps.get(anchor.path.as_str()).is_none_or(|lines| {
                    !draft_anchor_current(
                        lines,
                        anchor,
                        &draft.made_at,
                        &diff.range,
                        files.contains_key(anchor.path.as_str()),
                    )
                }),
                point: None,
                title: None,
                reply_to: draft.reply_to.clone(),
            },
            Target::File(path) => DraftView {
                id: draft.id.clone(),
                body: draft.body.clone(),
                path: path.as_str().to_string(),
                side: None,
                start: None,
                end: None,
                excerpt: String::new(),
                outdated: !files.contains_key(path.as_str()),
                point: None,
                title: None,
                reply_to: draft.reply_to.clone(),
            },
            Target::Guide { point, title } => DraftView {
                id: draft.id.clone(),
                body: draft.body.clone(),
                path: String::new(),
                side: None,
                start: None,
                end: None,
                excerpt: String::new(),
                outdated: false,
                point: Some(point.clone()),
                title: Some(title.clone()),
                reply_to: draft.reply_to.clone(),
            },
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ReviewPreview {
    pub revision: String,
    pub note: String,
    pub message: String,
    pub editable: bool,
    pub files: Vec<ReviewFileGroup>,
    pub guide: Vec<ReviewGuideItemView>,
    pub sent: SentReviewView,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ReviewFileGroup {
    pub path: String,
    pub dir: String,
    pub name: String,
    pub items: Vec<ReviewItemView>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ReviewItemView {
    pub id: String,
    pub range: Option<String>,
    pub excerpt: String,
    pub body: String,
    pub outdated: bool,
    pub reply_to: Option<String>,
    /// Its file is in the displayed diff, so its header can take the reader there.
    pub revealable: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ReviewGuideItemView {
    pub id: String,
    pub point: String,
    pub title: String,
    pub stop_title: String,
    pub body: String,
    pub reply_to: Option<String>,
    pub answer: Option<String>,
    pub answer_formatted: bool,
    /// Its stop is in the loaded guide, or the guide has yet to load.
    pub revealable: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SentCodeState {
    Changed,
    Unchanged,
    Unknown,
}

impl SentCodeState {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Changed => "changed",
            Self::Unchanged => "unchanged",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SentReviewView {
    pub files: Vec<SentFileGroup>,
    pub guide: Vec<ReviewGuideItemView>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SentFileGroup {
    pub path: String,
    pub dir: String,
    pub name: String,
    pub items: Vec<SentItemView>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SentItemView {
    pub id: String,
    pub range: Option<String>,
    pub body: String,
    pub answer: Option<String>,
    pub answer_formatted: bool,
    pub side: Option<Side>,
    pub start: Option<u32>,
    pub end: Option<u32>,
    pub code: SentCodeState,
    pub revealable: bool,
}

pub fn review_preview(state: &AppState) -> ReviewPreview {
    let Route::Workspace { name, .. } = &state.route else {
        return ReviewPreview::empty();
    };
    let Some(entry) = state
        .workspaces
        .iter()
        .find(|entry| entry.workspace.name == *name)
    else {
        return ReviewPreview::empty();
    };
    if state.previewing(name) {
        return ReviewPreview::empty();
    }
    let drafts = drafts(state);
    let files = grouped_files(&drafts, |path| reveal_file(state, name, path).is_some());
    let resolved = state
        .open
        .as_ref()
        .filter(|open| open.name == *name)
        .and_then(|open| match &open.guide_load {
            GuideLoad::Ready(resolved) => Some(resolved.as_ref()),
            _ => None,
        });
    let guide = guide_items(&drafts, resolved);
    let sent = sent_review(state, name, entry, resolved);
    let diff = state
        .open
        .as_ref()
        .filter(|open| open.name == *name)
        .and_then(|open| open.diff.ready());
    let old_paths = old_paths(entry, diff.map(|diff| diff.as_ref()));
    let revision = diff
        .map(|diff| diff.range.head.short())
        .unwrap_or_else(|| entry.workspace.head.commit.short());
    let location = preview_location(state, name, entry);
    ReviewPreview {
        message: review_message(ReviewMessage {
            name,
            revision: &revision,
            location,
            files: &files,
            old_paths: &old_paths,
            guide: &guide,
            note: &entry.review.note,
            sent_ids: None,
            footer: None,
        }),
        revision,
        note: entry.review.note.clone(),
        editable: entry.review_error.is_none() && state.repo.ready().is_some(),
        files,
        guide,
        sent,
    }
}

impl ReviewPreview {
    fn empty() -> Self {
        Self {
            revision: String::new(),
            note: String::new(),
            message: String::new(),
            editable: false,
            files: Vec::new(),
            guide: Vec::new(),
            sent: SentReviewView {
                files: Vec::new(),
                guide: Vec::new(),
            },
        }
    }
}

pub(crate) fn format_answer(text: &str) -> bool {
    const MAX_BYTES: usize = 16 * 1024;
    const MAX_LINES: usize = 400;
    text.len() <= MAX_BYTES
        && text.lines().take(MAX_LINES + 1).count() <= MAX_LINES
        && tables_fit(text, MAX_ANSWER_CELLS)
}

fn sent_review(
    state: &AppState,
    name: &str,
    entry: &WorkspaceEntry,
    resolved: Option<&ResolvedGuide>,
) -> SentReviewView {
    let mut files: BTreeMap<&str, Vec<SentItemView>> = BTreeMap::new();
    let mut guide = Vec::new();
    let mut diff = state
        .open
        .as_ref()
        .filter(|open| open.name == name && !entry.review.sent_comments.is_empty())
        .and_then(|open| SentDiff::new(open, &entry.workspace.head.commit));
    let answers = state
        .repo
        .ready()
        .and_then(|repo| state.answers_for(&repo.root, &entry.workspace));
    for sent in &entry.review.sent_comments {
        let comment = &sent.comment;
        let answer = answers
            .and_then(|answers| answers.get(&sent.id))
            .map(|answer| answer.body.clone());
        let answer_formatted = answer.as_deref().is_some_and(format_answer);
        match &comment.target {
            Target::Guide { point, title } => guide.push(ReviewGuideItemView {
                id: sent.id.clone(),
                point: point.clone(),
                stop_title: resolved
                    .and_then(|guide| stop_for_point(guide, point))
                    .map_or_else(|| title.clone(), |stop| stop.title.clone()),
                title: title.clone(),
                body: comment.body.clone(),
                reply_to: comment.reply_to.clone(),
                answer,
                answer_formatted,
                revealable: reveals_point(resolved, point),
            }),
            Target::Lines(anchor) => {
                files
                    .entry(anchor.path.as_str())
                    .or_default()
                    .push(SentItemView {
                        id: sent.id.clone(),
                        range: range_label(Some(anchor.side), Some(anchor.start), Some(anchor.end)),
                        body: comment.body.clone(),
                        answer,
                        answer_formatted,
                        side: Some(anchor.side),
                        start: Some(anchor.start),
                        end: Some(anchor.end),
                        code: diff
                            .as_mut()
                            .map_or(SentCodeState::Unknown, |diff| diff.evidence(anchor).state()),
                        revealable: diff.as_ref().is_some_and(|diff| diff.reveals(&anchor.path)),
                    })
            }
            Target::File(path) => files.entry(path.as_str()).or_default().push(SentItemView {
                id: sent.id.clone(),
                range: None,
                body: comment.body.clone(),
                answer,
                answer_formatted,
                side: None,
                start: None,
                end: None,
                code: SentCodeState::Unknown,
                revealable: diff.as_ref().is_some_and(|diff| diff.reveals(path)),
            }),
        }
    }
    let files = files
        .into_iter()
        .map(|(path, items)| {
            let (dir, name) = path.split_at(path.rfind('/').map_or(0, |slash| slash + 1));
            SentFileGroup {
                path: path.to_owned(),
                dir: dir.to_owned(),
                name: name.to_owned(),
                items,
            }
        })
        .collect();
    SentReviewView { files, guide }
}

pub(in crate::app) fn sent_line(
    state: &AppState,
    workspace: &str,
    anchor: &Anchor,
) -> Option<(Side, u32)> {
    let open = state.open.as_ref().filter(|open| open.name == workspace)?;
    let entry = state
        .workspaces
        .iter()
        .find(|entry| entry.workspace.name == workspace)?;
    match SentDiff::new(open, &entry.workspace.head.commit)?.evidence(anchor) {
        Evidence::Unchanged(line) => Some((anchor.side, line)),
        _ => None,
    }
}

/// The diff file a comment on `path` reveals: present in the displayed diff
/// and not hidden by the visibility settings.
pub(in crate::app) fn reveal_file(state: &AppState, workspace: &str, path: &str) -> Option<usize> {
    let open = state.open.as_ref().filter(|open| open.name == workspace)?;
    open.diff.ready()?;
    open.rows.file_for_path(path)
}

/// Whether a comment on the guide at `point` has a stop to open. Before the
/// guide loads, the Guide tab resolves it, so it counts as revealable.
pub(in crate::app) fn reveals_point(resolved: Option<&ResolvedGuide>, point: &str) -> bool {
    point == "overview" || resolved.is_none_or(|guide| stop_for_point(guide, point).is_some())
}

fn grouped_files(drafts: &[DraftView], revealable: impl Fn(&str) -> bool) -> Vec<ReviewFileGroup> {
    let mut groups: BTreeMap<&str, Vec<ReviewItemView>> = BTreeMap::new();
    for draft in drafts.iter().filter(|draft| draft.point.is_none()) {
        groups
            .entry(draft.path.as_str())
            .or_default()
            .push(ReviewItemView {
                id: draft.id.clone(),
                range: draft_range(draft),
                excerpt: draft.excerpt.clone(),
                body: draft.body.clone(),
                outdated: draft.outdated,
                reply_to: draft.reply_to.clone(),
                revealable: revealable(&draft.path),
            });
    }
    groups
        .into_iter()
        .map(|(path, items)| {
            let (dir, name) = path.split_at(path.rfind('/').map_or(0, |slash| slash + 1));
            ReviewFileGroup {
                path: path.to_owned(),
                dir: dir.to_owned(),
                name: name.to_owned(),
                items,
            }
        })
        .collect()
}

fn draft_range(draft: &DraftView) -> Option<String> {
    range_label(draft.side, draft.start, draft.end)
}

fn range_label(side: Option<Side>, start: Option<u32>, end: Option<u32>) -> Option<String> {
    let range = match (start, end) {
        (Some(start), Some(end)) if end != start => format!("L{start}–L{end}"),
        (Some(start), _) => format!("L{start}"),
        _ => return None,
    };
    if side == Some(Side::Old) {
        Some(format!("{range} (anterior)"))
    } else {
        Some(range)
    }
}

fn guide_items(drafts: &[DraftView], resolved: Option<&ResolvedGuide>) -> Vec<ReviewGuideItemView> {
    drafts
        .iter()
        .filter_map(|draft| {
            let point = draft.point.as_ref()?;
            let title = draft.title.clone().unwrap_or_default();
            Some(ReviewGuideItemView {
                id: draft.id.clone(),
                point: point.clone(),
                stop_title: resolved
                    .and_then(|guide| stop_for_point(guide, point))
                    .map_or_else(|| title.clone(), |stop| stop.title.clone()),
                title,
                body: draft.body.clone(),
                reply_to: draft.reply_to.clone(),
                answer: None,
                answer_formatted: false,
                revealable: reveals_point(resolved, point),
            })
        })
        .collect()
}

struct ReviewMessage<'a> {
    name: &'a str,
    revision: &'a str,
    location: Option<String>,
    files: &'a [ReviewFileGroup],
    old_paths: &'a BTreeMap<&'a str, &'a str>,
    guide: &'a [ReviewGuideItemView],
    note: &'a str,
    sent_ids: Option<&'a BTreeMap<&'a str, String>>,
    footer: Option<&'a str>,
}

fn review_message(message: ReviewMessage<'_>) -> String {
    let ReviewMessage {
        name,
        revision,
        location,
        files,
        old_paths,
        guide,
        note,
        sent_ids,
        footer,
    } = message;
    let thread = sent_ids.is_some();
    let reply_prefix = |reply_to: &Option<String>| {
        if !thread {
            return String::new();
        }
        reply_to
            .as_deref()
            .map(|id| format!("Sobre tu respuesta a {id} · "))
            .unwrap_or_default()
    };
    let mut printed_id = false;
    let mut with_id = |line: &mut String, id: &str| {
        if let Some(id) = sent_ids.and_then(|ids| ids.get(id)) {
            line.push_str(&format!(" · {id}"));
            printed_id = true;
        }
    };
    let mut body = Vec::new();
    for group in files {
        for item in &group.items {
            let mut location = format!(
                "{}:{}",
                old_paths
                    .get(item.id.as_str())
                    .copied()
                    .unwrap_or(&group.path),
                item.range.as_deref().unwrap_or("Archivo")
            );
            if item.outdated {
                location.push_str(" · desactualizado");
            }
            with_id(&mut location, &item.id);
            body.push(format!("{}{location}", reply_prefix(&item.reply_to)));
            if !item.excerpt.trim().is_empty() {
                body.extend(item.excerpt.lines().map(|line| format!("> {line}")));
            }
            body.push(item.body.clone());
            body.push(String::new());
        }
    }
    if !guide.is_empty() {
        body.push("Sobre la guía".to_string());
        for item in guide {
            let mut title = format!("{}{}", reply_prefix(&item.reply_to), item.title);
            with_id(&mut title, &item.id);
            body.push(title);
            body.push(item.body.clone());
            body.push(String::new());
        }
    }
    let note = note.trim();
    if !note.is_empty() {
        body.push("Nota general".to_string());
        body.push(note.to_string());
    }
    while body.last().is_some_and(String::is_empty) {
        body.pop();
    }
    if body.is_empty() {
        return String::new();
    }
    let mut lines = vec![format!("Feedback de revisión · {name} (rev {revision})")];
    lines.extend(location);
    lines.push(String::new());
    lines.extend(body);
    if let Some(footer) = footer.filter(|_| printed_id) {
        lines.push(String::new());
        lines.push(footer.to_string());
    }
    lines.join("\n")
}

fn old_paths<'a>(entry: &'a WorkspaceEntry, diff: Option<&'a Diff>) -> BTreeMap<&'a str, &'a str> {
    entry
        .review
        .drafts
        .iter()
        .filter_map(|draft| {
            let Target::Lines(anchor) = &draft.target else {
                return None;
            };
            if anchor.side != Side::Old {
                return None;
            }
            let old_path = anchor.old_path.as_ref().or_else(|| {
                diff?
                    .files
                    .iter()
                    .find(|file| file.path == anchor.path && file.status == FileStatus::Renamed)?
                    .old_path
                    .as_ref()
            })?;
            Some((draft.id.as_str(), old_path.as_str()))
        })
        .collect()
}

fn preview_location(state: &AppState, name: &str, entry: &WorkspaceEntry) -> Option<String> {
    if entry.workspace.checkout_path().is_none() {
        Some(format!(
            "Bookmark: {name} (sin workspace propio; repo: {})",
            entry.workspace.path.display()
        ))
    } else {
        super::state::feedback::new_thread_path(state)
            .map(|path| format!("Ruta del workspace: {}", path.display()))
    }
}

pub fn thread_message(state: &AppState, head: &CommitId) -> String {
    let Route::Workspace { name, .. } = &state.route else {
        return String::new();
    };
    let Some(entry) = state
        .workspaces
        .iter()
        .find(|entry| entry.workspace.name == *name)
    else {
        return String::new();
    };
    if state.previewing(name) {
        return String::new();
    }
    let preview = review_preview(state);
    let Some(checkout) = entry.workspace.checkout_path() else {
        return preview.message;
    };
    let diff = state
        .open
        .as_ref()
        .filter(|open| open.name == *name)
        .and_then(|open| open.diff.ready());
    let paths = old_paths(entry, diff.map(|diff| diff.as_ref()));
    let ids: BTreeMap<&str, String> = entry
        .review
        .drafts
        .iter()
        .map(|draft| {
            (
                draft.id.as_str(),
                sent_comment_id(&draft.id, &draft.target, &draft.body, head),
            )
        })
        .collect();
    let base = state
        .guide_command
        .strip_suffix(" guide")
        .unwrap_or(&state.guide_command);
    let quoted = crate::app::guide_author::shell_quote(&checkout.to_string_lossy());
    let footer = format!(
        "Para responder a cada comentario ejecuta:\n\n```sh\n{base} feedback reply <id> \"<respuesta>\" --workspace {quoted}\n```\n\nResponder no resuelve el comentario: solo «Resuelto» lo hace. Lo que necesite más discusión va en el hilo."
    );
    review_message(ReviewMessage {
        name,
        revision: &preview.revision,
        location: preview_location(state, name, entry),
        files: &preview.files,
        old_paths: &paths,
        guide: &preview.guide,
        note: &entry.review.note,
        sent_ids: Some(&ids),
        footer: Some(&footer),
    })
}

fn draft_view_without_diff(draft: &Comment) -> DraftView {
    match &draft.target {
        Target::Lines(anchor) => DraftView {
            id: draft.id.clone(),
            body: draft.body.clone(),
            path: anchor.path.as_str().to_string(),
            side: Some(anchor.side),
            start: Some(anchor.start),
            end: Some(anchor.end),
            excerpt: anchor.excerpt.clone(),
            outdated: false,
            point: None,
            title: None,
            reply_to: draft.reply_to.clone(),
        },
        Target::File(path) => DraftView {
            id: draft.id.clone(),
            body: draft.body.clone(),
            path: path.as_str().to_string(),
            side: None,
            start: None,
            end: None,
            excerpt: String::new(),
            outdated: false,
            point: None,
            title: None,
            reply_to: draft.reply_to.clone(),
        },
        Target::Guide { point, title } => DraftView {
            id: draft.id.clone(),
            body: draft.body.clone(),
            path: String::new(),
            side: None,
            start: None,
            end: None,
            excerpt: String::new(),
            outdated: false,
            point: Some(point.clone()),
            title: Some(title.clone()),
            reply_to: draft.reply_to.clone(),
        },
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffTarget {
    pub workspace: String,
    pub base: CommitId,
    pub head: CommitId,
    pub path: String,
    pub side: Side,
    pub line: u32,
}

/// A drag can only extend over lines present in the same patch hunk.
pub fn range_target(state: &AppState, start: usize, end: usize, side: Side) -> Option<DiffTarget> {
    let projection = &state.open.as_ref()?.rows;
    let rows = &projection.rows;
    let location = |index: usize| match rows.get(index)? {
        Row::Line { file, hunk, .. } | Row::SplitLine { file, hunk, .. } => Some((file, hunk)),
        _ => None,
    };
    let origin = location(start)?;
    if origin != location(end)? || rows.crosses_gap(start, end) {
        return None;
    }
    diff_target(state, start, side)?;
    diff_target(state, end, side)
}

pub fn comment_target_at_cursor(state: &AppState, cursor: usize) -> Option<DiffTarget> {
    let rows = &state.open.as_ref()?.rows.rows;
    for (row, entry) in rows.iter().enumerate().skip(cursor) {
        if row != cursor && matches!(entry, Row::FileHeader { .. }) {
            break;
        }
        if let Some(target) =
            diff_target(state, row, Side::New).or_else(|| diff_target(state, row, Side::Old))
        {
            return Some(target);
        }
    }
    None
}

pub fn resize_comment_range(
    state: &AppState,
    start: ComposerAnchor<'_>,
    end: u32,
    grow: bool,
) -> Option<u32> {
    let next = if grow {
        end.checked_add(1)?
    } else {
        end.checked_sub(1)?
    };
    if next < start.line {
        return None;
    }
    let side = start.side;
    let end_anchor = ComposerAnchor {
        line: next,
        ..start
    };
    let workspace = start.workspace;
    let line = start.line;
    let first = composer_row(state, start)?;
    let last = composer_row(state, end_anchor)?;
    let target = range_target(state, first, last, side)?;
    let scope = state.workspace_scope(workspace)?;
    let place = super::state::DiffBufferPlace {
        range: DiffRange {
            base: target.base,
            head: target.head,
        },
        path: RepoPath::new(target.path),
        lines: Some((side, line, target.line)),
    };
    state
        .comment_buffers
        .read_diff(&scope, &place)
        .is_none()
        .then_some(target.line)
}

pub fn diff_target(state: &AppState, row: usize, side: Side) -> Option<DiffTarget> {
    let Route::Workspace { name, .. } = &state.route else {
        return None;
    };
    let open = state.open.as_ref().filter(|open| open.name == *name)?;
    let diff = open.diff.ready()?;
    let (file, hunk, line) = match open.rows.rows.get(row)? {
        Row::Line { file, hunk, line } => (file, hunk, line),
        Row::SplitLine {
            file,
            hunk,
            left,
            right,
        } => {
            let line = match side {
                Side::Old => left,
                Side::New => right,
            }?;
            (file, hunk, line)
        }
        Row::TestHeader { .. }
        | Row::Test { .. }
        | Row::Tail { .. }
        | Row::FileHeader { .. }
        | Row::HunkHeader { .. }
        | Row::TestGap { .. }
        | Row::SeenGap { .. }
        | Row::Fold { .. }
        | Row::Note { .. } => {
            return None;
        }
    };
    let file = open.rows.file(diff, file)?;
    let line = file.hunks.get(hunk)?.lines.get(line)?;
    let line_number = match side {
        Side::Old => line.old_no,
        Side::New => line.new_no,
    }?;
    Some(DiffTarget {
        workspace: open.name.clone(),
        base: diff.range.base.clone(),
        head: diff.range.head.clone(),
        path: file.path.as_str().to_string(),
        side,
        line: line_number,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct TextMark {
    pub start: usize,
    pub end: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LineTreatment {
    Plain,
    Whitespace,
    Moved,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct MoveLink {
    pub destination: (RepoPath, Side, u32),
    pub label: String,
    pub description: String,
    pub path: String,
    pub side: Side,
    pub line: u32,
    pub clickable: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RowView {
    TestHeader {
        sort: &'static str,
    },
    Test {
        title: String,
        status: &'static str,
        extra: Option<String>,
        open: bool,
    },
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
        /// Its body waits behind the size note: the header offers to show it.
        held: bool,
        /// Lines changed since the reader marked the file seen.
        seen_label: Option<String>,
        /// Action that switches between the whole diff and only what is new.
        seen_toggle: Option<&'static str>,
        markdown: bool,
    },
    Tail {
        omitted: Option<u32>,
    },
    HunkHeader {
        text: String,
        omitted: Option<u32>,
    },
    SeenGap {
        omitted: u32,
    },
    Fold {
        context: bool,
        context_omitted: Option<u32>,
        seen: Option<u32>,
        text: String,
    },
    Line {
        kind: LineKind,
        old_no: Option<u32>,
        new_no: Option<u32>,
        text: String,
        #[serde(skip)]
        display_offset: DisplayOffset,
        #[serde(skip)]
        source_indent: Option<String>,
        one_sided: bool,
        digits: u32,
        no_newline: bool,
        #[serde(skip)]
        treatment: LineTreatment,
        #[serde(skip)]
        marks: Vec<TextMark>,
        #[serde(skip)]
        move_link: Option<MoveLink>,
    },
    SplitLine {
        left: Option<SideLine>,
        right: Option<SideLine>,
        one_sided: bool,
        digits: u32,
    },
    Note {
        file: usize,
        note: FileNote,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SideLine {
    pub kind: LineKind,
    pub no: u32,
    pub text: String,
    #[serde(skip)]
    pub display_offset: DisplayOffset,
    #[serde(skip)]
    pub source_indent: Option<String>,
    pub no_newline: bool,
    #[serde(skip)]
    pub treatment: LineTreatment,
    #[serde(skip)]
    pub marks: Vec<TextMark>,
    #[serde(skip)]
    pub move_link: Option<MoveLink>,
}

pub fn row_count(state: &AppState) -> usize {
    let Some(open) = state.open.as_ref() else {
        return 0;
    };
    if open.displayed_diff().is_none() {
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

/// Whether every visible file is collapsed, which turns the global action
/// into "expand all". With no visible file there is nothing to expand.
pub fn all_collapsed(state: &AppState) -> bool {
    let Some(open) = state.open.as_ref() else {
        return false;
    };
    let Some(diff) = open.displayed_diff() else {
        return false;
    };
    let mut visible = diff
        .files
        .iter()
        .filter(|file| !state.settings.hides_file(file.path.as_str()))
        .peekable();
    visible.peek().is_some() && visible.all(|file| open.collapsed.contains(&file.path))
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
        .filter(|file| {
            entry
                .review
                .is_seen_in(file, open.comparison == Comparison::Task)
        })
        .count()
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TreeProgress {
    pub seen: usize,
    pub files: usize,
    pub ratio: f64,
}

pub fn tree_progress(state: &AppState) -> TreeProgress {
    let Some(open) = state.open.as_ref() else {
        return TreeProgress {
            seen: 0,
            files: 0,
            ratio: 0.0,
        };
    };
    let Some(diff) = open.diff.ready() else {
        return TreeProgress {
            seen: 0,
            files: 0,
            ratio: 0.0,
        };
    };
    let entry = state
        .workspaces
        .iter()
        .find(|entry| entry.workspace.name == open.name);
    let mut seen = 0;
    let mut files = 0;
    for file in &diff.files {
        if state.settings.hides_file(file.path.as_str()) {
            continue;
        }
        files += 1;
        if entry.is_some_and(|entry| {
            entry
                .review
                .is_seen_in(file, open.comparison == Comparison::Task)
        }) {
            seen += 1;
        }
    }
    TreeProgress {
        seen,
        files,
        ratio: if files == 0 {
            0.0
        } else {
            seen as f64 / files as f64
        },
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TreeFooterKind {
    MarkReviewed,
    ReviewComments,
    NextPending,
    NothingPending,
}

impl TreeFooterKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::MarkReviewed => "mark_reviewed",
            Self::ReviewComments => "review_comments",
            Self::NextPending => "next_pending",
            Self::NothingPending => "nothing_pending",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TreeFooter {
    pub kind: TreeFooterKind,
    pub label: String,
    pub button: Option<String>,
    pub target: Option<PendingWorkspace>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PendingWorkspace {
    pub project: PathBuf,
    pub name: String,
    pub project_label: String,
}

fn project_items(project: &SidebarProject) -> impl Iterator<Item = &SidebarItem> {
    project
        .rows
        .iter()
        .chain(&project.empty)
        .chain(&project.bookmark_rows)
        .filter(|item| item.level.is_none())
}

fn is_pending(item: &SidebarItem) -> bool {
    !item.hidden
        && matches!(
            item.status,
            ReviewStatus::Unreviewed | ReviewStatus::NewChanges
        )
        && item.stats.is_some_and(|stats| stats.files > 0)
}

pub fn next_pending_workspace(state: &AppState) -> Option<PendingWorkspace> {
    let Route::Workspace { name: current, .. } = &state.route else {
        return None;
    };
    let root = &state.repo.ready()?.root;
    let projects = sidebar_at_depth(state, SidebarDepth::Full);
    let select = |project: &SidebarProject, item: &SidebarItem| PendingWorkspace {
        project: project.path.clone(),
        name: item.name.clone(),
        project_label: project.name.clone(),
    };
    if let Some(project) = projects.iter().find(|project| project.path == *root) {
        let items: Vec<_> = project_items(project).collect();
        let start = items
            .iter()
            .position(|item| item.name == *current)
            .map_or(0, |index| index + 1);
        if let Some(item) = items[start..]
            .iter()
            .chain(&items[..start])
            .copied()
            .find(|item| item.name != *current && is_pending(item))
        {
            return Some(select(project, item));
        }
    }
    projects
        .iter()
        .filter(|project| project.path != *root)
        .find_map(|project| {
            let item = project_items(project).find(|item| is_pending(item))?;
            Some(select(project, item))
        })
}

pub fn tree_footer(state: &AppState) -> Option<TreeFooter> {
    tree_footer_with(state, tree_progress(state), || {
        next_pending_workspace(state)
    })
}

pub fn tree_footer_with(
    state: &AppState,
    progress: TreeProgress,
    next_pending: impl FnOnce() -> Option<PendingWorkspace>,
) -> Option<TreeFooter> {
    let Route::Workspace { name, .. } = &state.route else {
        return None;
    };
    let open = state.open.as_ref().filter(|open| open.name == *name)?;
    if open.comparison != Comparison::Task
        || open.pending_comparison.is_some()
        || open.selected.len() > 1
        || progress.files == 0
        || progress.seen != progress.files
    {
        return None;
    }
    let diff = open.diff.ready()?;
    let entry = state
        .workspaces
        .iter()
        .find(|entry| entry.workspace.name == open.name)?;
    if entry.review_error.is_some() {
        return None;
    }
    let feedback = match entry.review.drafts.len() {
        0 if entry.review.note.trim().is_empty() => None,
        0 => Some("feedback sin enviar".to_owned()),
        1 => Some("1 comentario sin enviar".to_owned()),
        drafts => Some(format!("{drafts} comentarios sin enviar")),
    };
    if let Some(feedback) = feedback {
        return Some(TreeFooter {
            kind: TreeFooterKind::ReviewComments,
            label: format!("Todo visto · {feedback}"),
            button: Some("Revisar comentarios".into()),
            target: None,
        });
    }
    match entry.review.status(&diff.range.head) {
        ReviewStatus::Reviewed | ReviewStatus::FeedbackSent => {
            if let Some(pending) = next_pending() {
                let name = if state
                    .repo
                    .ready()
                    .is_some_and(|repo| repo.root == pending.project)
                {
                    pending.name.clone()
                } else {
                    format!("{} / {}", pending.project_label, pending.name)
                };
                Some(TreeFooter {
                    kind: TreeFooterKind::NextPending,
                    label: "Todo visto".into(),
                    button: Some(format!("Siguiente: {name}")),
                    target: Some(pending),
                })
            } else {
                Some(TreeFooter {
                    kind: TreeFooterKind::NothingPending,
                    label: "No queda nada por revisar".into(),
                    button: None,
                    target: None,
                })
            }
        }
        ReviewStatus::Unreviewed | ReviewStatus::NewChanges => Some(TreeFooter {
            kind: TreeFooterKind::MarkReviewed,
            label: "Todo visto".into(),
            button: Some("Marcar como revisada".into()),
            target: None,
        }),
    }
}

pub const COMPOSER_MAX_WIDTH: f64 = 720.0;
pub const COMPOSER_MIN_WIDTH: f64 = 320.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ComposerLayout {
    Inline { width: f64 },
    DockedLeft { width: f64 },
    DockedCenter { width: f64 },
}

fn docked_layout(
    panel_open: bool,
    panel_width: f64,
    body_width: Option<f64>,
    padding: f64,
) -> ComposerLayout {
    if !panel_open {
        return ComposerLayout::DockedCenter {
            width: COMPOSER_MAX_WIDTH,
        };
    }
    let Some(body_width) = body_width.filter(|width| width.is_finite() && *width > 0.0) else {
        return ComposerLayout::DockedCenter {
            width: COMPOSER_MIN_WIDTH,
        };
    };
    let pad = if padding.is_finite() && padding >= 0.0 {
        padding
    } else {
        0.0
    };
    let left = if panel_width.is_finite() && panel_width > 0.0 {
        body_width - panel_width - pad
    } else {
        f64::NAN
    };
    if left.is_finite() && left >= COMPOSER_MIN_WIDTH {
        return ComposerLayout::DockedLeft {
            width: left.min(COMPOSER_MAX_WIDTH),
        };
    }
    let width = if body_width < COMPOSER_MIN_WIDTH {
        body_width
    } else {
        (body_width - pad * 2.0).clamp(COMPOSER_MIN_WIDTH, COMPOSER_MAX_WIDTH)
    };
    ComposerLayout::DockedCenter { width }
}

pub fn composer_layout(
    has_anchor: bool,
    panel_open: bool,
    list_width: Option<f64>,
    indent: f64,
    panel_width: f64,
    body_width: Option<f64>,
    padding: f64,
) -> ComposerLayout {
    if has_anchor {
        if !panel_open {
            return ComposerLayout::Inline {
                width: COMPOSER_MAX_WIDTH,
            };
        }
        if let Some(list_width) = list_width
            && list_width.is_finite()
            && list_width > 0.0
            && indent.is_finite()
            && panel_width.is_finite()
            && panel_width > 0.0
        {
            let available = list_width - panel_width - indent;
            if available.is_finite() && available >= COMPOSER_MIN_WIDTH {
                return ComposerLayout::Inline {
                    width: available.min(COMPOSER_MAX_WIDTH),
                };
            }
        }
    }
    docked_layout(panel_open, panel_width, body_width, padding)
}

pub fn composer_reveal_delta(
    anchor_bottom: f64,
    composer_height: f64,
    viewport_top: f64,
    viewport_bottom: f64,
) -> Option<f64> {
    if !anchor_bottom.is_finite()
        || !composer_height.is_finite()
        || composer_height <= 0.0
        || !viewport_top.is_finite()
        || !viewport_bottom.is_finite()
        || viewport_bottom <= viewport_top
    {
        return None;
    }
    let bottom = anchor_bottom + composer_height;
    let delta = bottom - viewport_bottom;
    if composer_height > viewport_bottom - viewport_top {
        return (delta != 0.0).then_some(delta);
    }
    (delta > 0.0).then_some(delta)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ComposerAnchor<'a> {
    pub workspace: &'a str,
    pub base: Option<&'a str>,
    pub head: Option<&'a str>,
    pub path: &'a str,
    pub side: Side,
    pub line: u32,
    pub outdated: bool,
    pub draft_id: Option<&'a str>,
}

pub fn composer_row(state: &AppState, anchor: ComposerAnchor<'_>) -> Option<usize> {
    if anchor.outdated {
        return None;
    }
    let Route::Workspace { name, .. } = &state.route else {
        return None;
    };
    if name != anchor.workspace {
        return None;
    }
    let open = state.open.as_ref().filter(|open| open.name == *name)?;
    let diff = open.diff.ready()?;
    if anchor
        .base
        .is_some_and(|base| base != diff.range.base.as_str())
        || anchor
            .head
            .is_some_and(|head| head != diff.range.head.as_str())
    {
        return None;
    }
    if let Some(id) = anchor.draft_id {
        let draft = drafts(state).into_iter().find(|draft| draft.id == id)?;
        if draft.outdated
            || draft.path != anchor.path
            || draft.side != Some(anchor.side)
            || draft.end != Some(anchor.line)
        {
            return None;
        }
    }
    let file = diff
        .files
        .iter()
        .position(|file| file.path.as_str() == anchor.path)?;
    open.rows.row_for_line(diff, file, anchor.side, anchor.line)
}

pub fn draft_row(state: &AppState, workspace: &str, id: &str) -> Option<usize> {
    let Route::Workspace { name, .. } = &state.route else {
        return None;
    };
    if name != workspace {
        return None;
    }
    let draft = drafts(state).into_iter().find(|draft| draft.id == id)?;
    if draft.outdated {
        return None;
    }
    let side = draft.side?;
    let line = draft.end?;
    let open = state.open.as_ref().filter(|open| open.name == *name)?;
    let diff = open.diff.ready()?;
    composer_row(
        state,
        ComposerAnchor {
            workspace,
            base: Some(diff.range.base.as_str()),
            head: Some(diff.range.head.as_str()),
            path: draft.path.as_str(),
            side,
            line,
            outdated: false,
            draft_id: None,
        },
    )
}

pub fn row_view(state: &AppState, index: usize) -> Option<RowView> {
    let open = state.open.as_ref()?;
    row_view_of(state, open.rows.rows.get(index)?)
}

/// The most columns a line of the file can take. A tab is shown as two at most, and a
/// character outside ASCII can be twice as wide: too much only leaves room at the end.
pub fn longest_line(file: &FileDiff) -> usize {
    file.hunks
        .iter()
        .flat_map(|hunk| &hunk.lines)
        .map(|line| crate::domain::files::line_columns(line.text.as_str()))
        .max()
        .unwrap_or_default()
}

pub fn row_view_of(state: &AppState, row: Row) -> Option<RowView> {
    let open = state.open.as_ref()?;
    let diff = open.displayed_diff()?;
    match row {
        Row::TestHeader { sort, .. } => Some(RowView::TestHeader {
            sort: match sort {
                crate::app::test_outline::TestSort::Title => "title",
                crate::app::test_outline::TestSort::Status => "status",
            },
        }),
        Row::Test {
            file,
            index,
            open: expanded,
        } => {
            use crate::app::test_outline::Status;
            let test = open.rows.outlines.get(&file)?.tests.get(index)?;
            Some(RowView::Test {
                title: test.title.clone(),
                status: match test.status {
                    Status::Added => "added",
                    Status::Removed => "removed",
                    Status::Modified => "modified",
                },
                extra: (test.extra > 0).then(|| format!("+{} más", test.extra)),
                open: expanded,
            })
        }
        Row::FileHeader { file } => {
            let file_diff = diff.files.get(file)?;
            let seen = open.diff.ready().is_some()
                && state
                    .workspaces
                    .iter()
                    .find(|entry| entry.workspace.name == open.name)
                    .is_some_and(|entry| {
                        entry
                            .review
                            .is_seen_in(file_diff, open.comparison == Comparison::Task)
                    });
            let collapsed = open.collapsed.contains(&file_diff.path);
            let seen_info = open.rows.seen.get(&file);
            let seen_label =
                seen_info.and_then(|info| seen_change_label(info.new_count, info.gone_count));
            let seen_toggle = seen_info.filter(|info| info.can_toggle).map(|info| {
                if info.show_all {
                    "Ver solo lo nuevo"
                } else {
                    "Ver todo"
                }
            });
            Some(RowView::FileHeader {
                file,
                path: file_diff.path.as_str().to_string(),
                old_path: file_diff
                    .old_path
                    .as_ref()
                    .map(|path| path.as_str().to_string()),
                status: file_diff.status,
                additions: file_diff.additions,
                deletions: file_diff.deletions,
                seen,
                collapsed,
                selected: open.selected.contains(&file),
                held: !collapsed
                    && crate::app::diff_rows::held_back(
                        file_diff,
                        state.settings.large_diff_lines,
                        &open.shown_large,
                    ),
                seen_label,
                seen_toggle,
                markdown: can_open_formatted(state, open, diff, file_diff),
            })
        }
        Row::Tail { file } => Some(RowView::Tail {
            omitted: open.rows.expanded.get(&file).and_then(context::tail_count),
        }),
        Row::TestGap { start, end, .. } => Some(RowView::HunkHeader {
            omitted: Some((end - start) as u32),
            text: String::new(),
        }),
        Row::SeenGap { omitted, .. } => Some(RowView::SeenGap { omitted }),
        Row::Fold { run, .. } => {
            let run = open.rows.fold(run)?;
            Some(RowView::Fold {
                context: run.context,
                context_omitted: run.context_omitted,
                seen: run.seen,
                text: run.heading.clone(),
            })
        }
        Row::HunkHeader { file, hunk } => {
            let original = diff.files.get(file)?.hunks.get(hunk)?;
            Some(RowView::HunkHeader {
                omitted: context::gap_before(open.rows.file(diff, file)?, hunk),
                text: hunk_text(original),
            })
        }
        Row::Line {
            file,
            hunk,
            line: line_index,
        } => {
            let file_rows = open.rows.file(diff, file)?;
            let lines = &file_rows.hunks.get(hunk)?.lines;
            let line = lines.get(line_index)?;
            let side = if line.kind == LineKind::Removed {
                Side::Old
            } else {
                Side::New
            };
            let (text, display_offset, source_indent) =
                display_line(line, test_indent(state, file, hunk, side));
            let detail = open.displayed_detail().and_then(|detail| detail.file(file));
            let (treatment, move_link) =
                line_state(open, detail, line, side, file_rows.path.as_str());
            let marks = if treatment == LineTreatment::Whitespace {
                Vec::new()
            } else {
                line_marks(lines, line_index, display_offset)
            };
            Some(RowView::Line {
                kind: line.kind,
                old_no: line.old_no,
                new_no: line.new_no,
                text,
                display_offset,
                source_indent,
                one_sided: one_sided(file_rows),
                digits: gutter_digits(file_rows),
                no_newline: line.no_newline,
                treatment,
                marks,
                move_link,
            })
        }
        Row::SplitLine {
            file,
            hunk,
            left,
            right,
        } => {
            let file_rows = open.rows.file(diff, file)?;
            let lines = &file_rows.hunks.get(hunk)?.lines;
            let detail = open.displayed_detail().and_then(|detail| detail.file(file));
            let side = |index: Option<usize>, side| {
                let line_index = index?;
                let line = lines.get(line_index)?;
                let indent = test_indent(state, file, hunk, side);
                let (text, display_offset, source_indent) = display_line(line, indent);
                let (treatment, move_link) =
                    line_state(open, detail, line, side, file_rows.path.as_str());
                let marks = if treatment == LineTreatment::Whitespace {
                    Vec::new()
                } else {
                    line_marks(lines, line_index, display_offset)
                };
                let no = if side == Side::Old {
                    line.old_no.or(line.new_no)
                } else {
                    line.new_no.or(line.old_no)
                }
                .unwrap_or(0);
                Some(SideLine {
                    kind: line.kind,
                    no,
                    text,
                    display_offset,
                    source_indent,
                    no_newline: line.no_newline,
                    treatment,
                    marks,
                    move_link,
                })
            };
            let left = side(left, Side::Old);
            let right = side(right, Side::New);
            Some(RowView::SplitLine {
                left,
                right,
                one_sided: one_sided(file_rows),
                digits: gutter_digits(file_rows),
            })
        }
        Row::Note { file, note } => {
            diff.files.get(file)?;
            Some(RowView::Note { file, note })
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FindView {
    pub query: String,
    pub count: Option<String>,
    pub current: usize,
    pub total: usize,
    pub capped: bool,
    pub has_matches: bool,
    pub pending: bool,
    pub focus_token: u64,
    pub select_all: bool,
    pub version: u64,
    pub jump: Option<u64>,
}

fn find_thousands(value: usize) -> String {
    let digits = value.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    let first = digits.len() % 3;
    let mut index = 0;
    while index < digits.len() {
        if index > 0 && (index == first || (index > first && (index - first).is_multiple_of(3))) {
            out.push('.');
        }
        out.push(digits.as_bytes()[index] as char);
        index += 1;
    }
    out
}

pub fn find(state: &AppState) -> Option<FindView> {
    let open = state.open.as_ref()?;
    let find = open.find.as_ref()?;
    let result = find.result.as_ref();
    let total = result.map_or(0, |result| result.matches.len());
    let capped = result.is_some_and(|result| result.capped);
    let current = find.current.filter(|&index| index < total).unwrap_or(0);
    let count = if find.query.is_empty() || result.is_none() {
        None
    } else if total == 0 {
        Some("Sin resultados".to_string())
    } else if capped {
        Some(format!(
            "{} de 10.000+",
            find_thousands(current.saturating_add(1))
        ))
    } else {
        Some(format!(
            "{} de {}",
            find_thousands(current.saturating_add(1)),
            find_thousands(total)
        ))
    };
    Some(FindView {
        query: find.query.clone(),
        count,
        current,
        total,
        capped,
        has_matches: total > 0,
        pending: find.pending,
        focus_token: find.focus_token,
        select_all: find.select_all,
        version: open.find_version,
        jump: find.jump.as_ref().map(|(id, _)| *id),
    })
}

pub fn find_jump_row(state: &AppState, id: u64) -> Option<usize> {
    let open = state.open.as_ref()?;
    let (request, hit) = open.find.as_ref()?.jump.as_ref()?;
    if *request != id {
        return None;
    }
    super::state::visible_find_row(open, hit)
}

pub fn find_row_marks(state: &AppState, row_index: usize) -> Option<find::FindRowMarks> {
    let open = state.open.as_ref()?;
    let find = open.find.as_ref()?;
    let result = find.result.as_ref()?;
    let diff = open.displayed_diff()?;
    let row = open.rows.rows.get(row_index)?;
    let mut marks = find::FindRowMarks::default();
    let file_index = open.rows.file_at(row_index)?;
    let file = open.rows.file(diff, file_index)?;
    let marks_for = |hunk: usize, index: usize, side: Side| {
        let line = &file.hunks[hunk].lines[index];
        let Some(range) = result.on_line(&file.path, line) else {
            return Vec::new();
        };
        let (_, offset, _) = display_line(line, test_indent(state, file_index, hunk, side));
        let offsets = expanded_byte_offsets(line.text.as_str());
        range
            .filter_map(|index| {
                let hit = &result.matches[index];
                let (start, end) = offset.span(offsets[hit.start], offsets[hit.end])?;
                Some(find::FindMark {
                    start,
                    end,
                    current: find.current == Some(index),
                })
            })
            .collect()
    };
    match row {
        Row::Line { hunk, line, .. } => {
            let (side, _) = find::address(&file.hunks[hunk].lines[line])?;
            marks.unified = marks_for(hunk, line, side);
        }
        Row::SplitLine {
            hunk, left, right, ..
        } => {
            marks.left = left.map_or_else(Vec::new, |line| marks_for(hunk, line, Side::Old));
            marks.right = right.map_or_else(Vec::new, |line| marks_for(hunk, line, Side::New));
        }
        _ => return None,
    }
    (!marks.unified.is_empty() || !marks.left.is_empty() || !marks.right.is_empty())
        .then_some(marks)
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
    pub drafts: u32,
}

pub fn tree(state: &AppState) -> Vec<TreeRowView> {
    let Some(open) = state.open.as_ref() else {
        return Vec::new();
    };
    let diff = open.displayed_diff().map(|diff| &**diff);
    let draft_counts = if open.diff.ready().is_some() {
        draft_counts_by_path(state, &open.name)
    } else {
        HashMap::new()
    };
    open.tree
        .iter()
        .map(|row| tree_row(row, &open.selected, diff, &draft_counts))
        .collect()
}

fn draft_counts_by_path<'a>(state: &'a AppState, workspace: &str) -> HashMap<&'a str, u32> {
    let mut counts = HashMap::new();
    let Some(entry) = state
        .workspaces
        .iter()
        .find(|entry| entry.workspace.name == workspace)
    else {
        return counts;
    };
    for draft in &entry.review.drafts {
        let path = match &draft.target {
            Target::File(path) => path.as_str(),
            Target::Lines(anchor) => anchor.path.as_str(),
            Target::Guide { .. } => continue,
        };
        let count = counts.entry(path).or_insert(0_u32);
        *count = count.saturating_add(1);
    }
    counts
}

fn tree_row(
    row: &TreeRow,
    selected: &std::collections::BTreeSet<usize>,
    diff: Option<&Diff>,
    draft_counts: &HashMap<&str, u32>,
) -> TreeRowView {
    let (dir, collapsed, file, status, seen) = match &row.kind {
        TreeKind::Dir { collapsed } => (true, *collapsed, None, None, false),
        TreeKind::File { file, status, seen } => (false, false, Some(*file), Some(*status), *seen),
    };
    let (additions, deletions) = file
        .and_then(|file| diff.and_then(|diff| diff.files.get(file)))
        .map_or((0, 0), |file| (file.additions, file.deletions));
    let drafts = if dir {
        0
    } else {
        draft_counts.get(row.path.as_str()).copied().unwrap_or(0)
    };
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
        drafts,
    }
}

fn visible(state: &AppState) -> impl Iterator<Item = &WorkspaceEntry> {
    let root = state.repo.ready().map(|repo| repo.root.as_path());
    state
        .workspaces
        .iter()
        .filter(move |entry| root.is_some_and(|root| workspace_visible(state, root, entry)))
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

fn seen_change_label(new_count: u32, gone_count: u32) -> Option<String> {
    let new_lines = match new_count {
        0 => None,
        1 => Some("1 línea nueva".to_string()),
        count => Some(format!("{count} líneas nuevas")),
    };
    let gone_lines = match gone_count {
        0 => None,
        1 => Some("1 quitada".to_string()),
        count => Some(format!("{count} quitadas")),
    };
    match (new_lines, gone_lines) {
        (Some(new_lines), Some(gone_lines)) => Some(format!("{new_lines} · {gone_lines}")),
        (Some(new_lines), None) => Some(new_lines),
        (None, Some(gone_lines)) => Some(gone_lines),
        (None, None) => None,
    }
}

pub(crate) fn hunk_text(hunk: &Hunk) -> String {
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

fn one_sided(file: &FileDiff) -> bool {
    matches!(file.status, FileStatus::Added | FileStatus::Deleted)
}

pub(super) fn test_indent(state: &AppState, file: usize, hunk: usize, side: Side) -> &str {
    if !state.settings.strip_test_indent {
        return "";
    }
    state
        .open
        .as_ref()
        .and_then(|open| open.rows.outlines.get(&file))
        .and_then(|outline| outline.tests.get(hunk))
        .map_or("", |test| match side {
            Side::Old => test.old_indent.as_ref(),
            Side::New => test.new_indent.as_ref(),
        })
}

pub const CODE_TAB_WIDTH: usize = 2;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct DisplayOffset(usize);

impl DisplayOffset {
    pub(super) fn stripped(self) -> usize {
        self.0
    }

    pub fn span(self, start: usize, end: usize) -> Option<(usize, usize)> {
        let start = start.saturating_sub(self.0);
        let end = end.saturating_sub(self.0);
        (start < end).then_some((start, end))
    }
}

pub(super) fn display_line(line: &Line, indent: &str) -> (String, DisplayOffset, Option<String>) {
    let text = line.text.as_str();
    let prefix = text.chars().zip(indent.chars()).take_while(|(a, b)| a == b);
    let mut column = 0;
    let mut bytes = 0;
    let mut shown = 0;
    for (ch, _) in prefix {
        let width = if ch == '\t' {
            CODE_TAB_WIDTH - column % CODE_TAB_WIDTH
        } else {
            1
        };
        column += width;
        bytes += ch.len_utf8();
        shown += if ch == '\t' { width } else { ch.len_utf8() };
    }
    let rest = &text[bytes..];
    let source_indent = (bytes != 0).then(|| {
        let end = text.len() - text.trim_start_matches([' ', '\t']).len();
        text[..end].to_owned()
    });
    if bytes == 0 || !rest.contains('\t') {
        return (rest.to_owned(), DisplayOffset(shown), source_indent);
    }
    let mut display = String::with_capacity(rest.len());
    for ch in rest.chars() {
        if ch == '\t' {
            let width = CODE_TAB_WIDTH - column % CODE_TAB_WIDTH;
            display.extend(std::iter::repeat_n(' ', width));
            column += width;
        } else {
            display.push(ch);
            column += 1;
        }
    }
    (display, DisplayOffset(shown), source_indent)
}

pub(crate) fn line_digits(number: u32) -> u32 {
    number.max(1).ilog10() + 1
}

fn gutter_digits(file: &FileDiff) -> u32 {
    let last = file.hunks.last().map_or(0, |hunk| {
        let old_end = hunk
            .old_start
            .saturating_add(hunk.old_len.saturating_sub(1));
        let new_end = hunk
            .new_start
            .saturating_add(hunk.new_len.saturating_sub(1));
        old_end.max(new_end)
    });
    line_digits(last)
}

fn move_label(source_path: &str, target: &MoveTarget, short_path: &str) -> String {
    if target.path.as_str() == source_path {
        format!("L{}", target.line)
    } else {
        format!("{short_path}:{}", target.line)
    }
}

fn move_description(side: Side, target: &MoveTarget) -> String {
    let prefix = match side {
        Side::Old => "Movido a",
        Side::New => "Movido desde",
    };
    format!("{prefix} {}:L{}", target.path, target.line)
}

fn line_state(
    open: &OpenWorkspace,
    detail: Option<&FileDetail>,
    line: &Line,
    side: Side,
    source_path: &str,
) -> (LineTreatment, Option<MoveLink>) {
    if line.kind == LineKind::Context {
        return (LineTreatment::Plain, None);
    }
    let number = match side {
        Side::Old => line.old_no,
        Side::New => line.new_no,
    };
    let (Some(detail), Some(number)) = (detail, number) else {
        return (LineTreatment::Plain, None);
    };
    let treatment = if detail.is_whitespace(side, number) {
        LineTreatment::Whitespace
    } else if detail.is_moved(side, number) {
        LineTreatment::Moved
    } else {
        LineTreatment::Plain
    };
    let move_link = detail.move_link(side, number).map(|target| MoveLink {
        destination: (target.path.clone(), target.side, target.line),
        label: move_label(
            source_path,
            target,
            open.displayed_detail()
                .map_or(target.path.as_str(), |detail| {
                    detail.short_path(&target.path)
                }),
        ),
        description: move_description(side, target),
        path: source_path.to_string(),
        side,
        line: number,
        clickable: open.rows.row_of_file(target.file).is_some(),
    });
    (treatment, move_link)
}

fn hash_line_detail(hasher: &mut DefaultHasher, treatment: LineTreatment, link: Option<&MoveLink>) {
    let tag = match treatment {
        LineTreatment::Plain => 0u8,
        LineTreatment::Whitespace => 1u8,
        LineTreatment::Moved => 2u8,
    };
    tag.hash(hasher);
    if let Some(link) = link {
        1u8.hash(hasher);
        link.label.hash(hasher);
        link.destination.hash(hasher);
        link.description.hash(hasher);
        link.path.hash(hasher);
        link.side.hash(hasher);
        link.line.hash(hasher);
        link.clickable.hash(hasher);
    } else {
        0u8.hash(hasher);
    }
}

pub fn row_detail_key(state: &AppState, row: Row) -> u64 {
    let Some(open) = state.open.as_ref() else {
        return 0;
    };
    let Some(diff) = open.displayed_diff() else {
        return 0;
    };
    let Some(detail) = open.displayed_detail() else {
        return 0;
    };
    let mut hasher = DefaultHasher::new();
    match row {
        Row::Line {
            file,
            hunk,
            line: line_index,
        } => {
            let Some(file_rows) = open.rows.file(diff, file) else {
                return 0;
            };
            let Some(line) = file_rows
                .hunks
                .get(hunk)
                .and_then(|hunk| hunk.lines.get(line_index))
            else {
                return 0;
            };
            let side = if line.kind == LineKind::Removed {
                Side::Old
            } else {
                Side::New
            };
            let (treatment, link) =
                line_state(open, detail.file(file), line, side, file_rows.path.as_str());
            if treatment == LineTreatment::Plain && link.is_none() {
                return 0;
            }
            hash_line_detail(&mut hasher, treatment, link.as_ref());
        }
        Row::SplitLine {
            file,
            hunk,
            left,
            right,
        } => {
            let Some(file_rows) = open.rows.file(diff, file) else {
                return 0;
            };
            let mut any = false;
            for (index, side) in [(left, Side::Old), (right, Side::New)] {
                let Some(line) = index.and_then(|index| {
                    file_rows
                        .hunks
                        .get(hunk)
                        .and_then(|hunk| hunk.lines.get(index))
                }) else {
                    continue;
                };
                let (treatment, link) =
                    line_state(open, detail.file(file), line, side, file_rows.path.as_str());
                if treatment == LineTreatment::Plain && link.is_none() {
                    continue;
                }
                any = true;
                match side {
                    Side::Old => 0u8.hash(&mut hasher),
                    Side::New => 1u8.hash(&mut hasher),
                }
                hash_line_detail(&mut hasher, treatment, link.as_ref());
            }
            if !any {
                return 0;
            }
        }
        _ => return 0,
    }
    hasher.finish()
}

fn line_marks(lines: &[Line], index: usize, offset: DisplayOffset) -> Vec<TextMark> {
    let Some(partner) = paired_line(lines, index) else {
        return Vec::new();
    };
    let line = &lines[index];
    let (removed_index, added_index) = match line.kind {
        LineKind::Removed => (index, partner),
        LineKind::Added => (partner, index),
        LineKind::Context => return Vec::new(),
    };
    let marks = word_marks(
        lines[removed_index].text.as_str(),
        lines[added_index].text.as_str(),
    );
    let ranges = if line.kind == LineKind::Removed {
        &marks.removed
    } else {
        &marks.added
    };
    display_marks(line.text.as_str(), offset, ranges)
}

fn expanded_byte_offsets(text: &str) -> Vec<usize> {
    let mut offsets = vec![usize::MAX; text.len() + 1];
    offsets[0] = 0;
    let mut display = 0usize;
    let mut column = 0usize;
    for (index, ch) in text.char_indices() {
        if ch == '\t' {
            let spaces = CODE_TAB_WIDTH - column % CODE_TAB_WIDTH;
            display += spaces;
            column += spaces;
        } else {
            display += ch.len_utf8();
            column += 1;
        }
        offsets[index + ch.len_utf8()] = display;
    }
    offsets
}

fn display_marks(text: &str, offset: DisplayOffset, ranges: &[Range<usize>]) -> Vec<TextMark> {
    if ranges.is_empty() {
        return Vec::new();
    }
    let offsets = expanded_byte_offsets(text);
    ranges
        .iter()
        .filter_map(|range| {
            let start = *offsets.get(range.start)?;
            let end = *offsets.get(range.end)?;
            if start == usize::MAX || end == usize::MAX {
                return None;
            }
            let (start, end) = offset.span(start, end)?;
            Some(TextMark { start, end })
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq)]
pub struct ThemesView {
    pub dark: Option<ThemeId>,
    pub light: Option<ThemeId>,
    pub can_edit: bool,
    pub custom: Vec<CustomThemeView>,
    pub draft: Option<DraftThemeView>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CustomThemeView {
    pub id: ThemeId,
    pub name: String,
    pub base: Appearance,
    pub tokens: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct DraftThemeView {
    pub name: String,
    pub base: Appearance,
    pub is_new: bool,
    pub dirty: bool,
    pub name_error: Option<String>,
    pub can_save: bool,
    pub filter: String,
    pub tokens: BTreeMap<String, String>,
    pub groups: Vec<ThemeGroupView>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ThemeGroupView {
    pub id: &'static str,
    pub title: &'static str,
    pub tokens: Vec<ThemeTokenView>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ThemeTokenView {
    pub name: &'static str,
    pub label: &'static str,
    pub kind: TokenKind,
    pub overridden: bool,
}

pub fn themes(state: &AppState) -> ThemesView {
    let resolved = |appearance: Appearance| {
        let assigned = match appearance {
            Appearance::Dark => state.settings.dark_theme.as_ref(),
            Appearance::Light => state.settings.light_theme.as_ref(),
        };
        resolve_theme(&state.settings.themes, assigned, appearance)
    };
    let custom = state
        .settings
        .themes
        .iter()
        .map(|theme| CustomThemeView {
            id: theme.id.clone(),
            name: theme.name.clone(),
            base: theme.base,
            tokens: valid_tokens(theme),
        })
        .collect();
    let draft = state.theme_draft.as_ref().map(|draft| {
        let editing = draft.saved.as_ref().map(|saved| saved.id.as_str());
        let name_error = theme_name_error(&draft.theme.name, &state.settings.themes, editing);
        DraftThemeView {
            name: draft.theme.name.clone(),
            base: draft.theme.base,
            is_new: draft.saved.is_none(),
            dirty: draft.dirty(),
            can_save: theme_can_save(draft, name_error.as_deref()),
            name_error,
            filter: draft.filter.clone(),
            tokens: valid_tokens(&draft.theme),
            groups: theme_groups(draft),
        }
    });
    ThemesView {
        can_edit: state.can_edit_themes(),
        dark: resolved(Appearance::Dark),
        light: resolved(Appearance::Light),
        custom,
        draft,
    }
}

/// One theme the picker offers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OfferedTheme {
    Base,
    Included(ThemeId),
    Custom(ThemeId),
}

/// The themes the picker offers for one appearance: its default theme, then
/// the others by name, whoever made them. Names that fold alike keep the
/// base theme first, then the included.
pub fn offered_themes(themes: &[CustomTheme], appearance: Appearance) -> Vec<OfferedTheme> {
    let default = appearance.default_theme();
    let included = offered_included_themes(themes)
        .filter(|theme| theme.base == appearance)
        .map(|theme| (fold(theme.name), OfferedTheme::Included(theme.id.clone())));
    let custom = themes
        .iter()
        .filter(|theme| theme.base == appearance)
        .map(|theme| {
            (
                fold(theme.name.trim()),
                OfferedTheme::Custom(theme.id.clone()),
            )
        });
    let mut offered: Vec<_> = std::iter::once((fold(appearance.base_name()), OfferedTheme::Base))
        .chain(included)
        .chain(custom)
        .collect();
    offered.sort_by_key(|(name, theme)| {
        let leads = matches!(
            theme,
            OfferedTheme::Included(id) | OfferedTheme::Custom(id) if *id == default
        );
        (!leads, name.clone())
    });
    offered.into_iter().map(|(_, theme)| theme).collect()
}

pub fn theme_groups(draft: &ThemeDraft) -> Vec<ThemeGroupView> {
    let overrides = valid_tokens(&draft.theme);
    let needle = fold(&draft.filter);
    TokenGroup::ALL
        .into_iter()
        .filter_map(|group| {
            let title = group.title();
            let group_matches = needle.is_empty() || fold(title).contains(&needle);
            let tokens: Vec<ThemeTokenView> = catalog()
                .iter()
                .filter(|spec| spec.group == group)
                .filter(|spec| {
                    group_matches
                        || fold(spec.label).contains(&needle)
                        || fold(spec.name).contains(&needle)
                })
                .map(|spec| ThemeTokenView {
                    name: spec.name,
                    label: spec.label,
                    kind: spec.kind,
                    overridden: overrides.contains_key(spec.name),
                })
                .collect();
            (!tokens.is_empty()).then_some(ThemeGroupView {
                id: group.id(),
                title,
                tokens,
            })
        })
        .collect()
}

pub fn theme_name_error(
    name: &str,
    themes: &[CustomTheme],
    editing: Option<&str>,
) -> Option<String> {
    let editing = editing.map(ThemeId::new);
    check_theme_name(name, themes, editing.as_ref())
        .err()
        .map(name_error_text)
        .map(str::to_string)
}

pub fn theme_can_save(draft: &ThemeDraft, name_error: Option<&str>) -> bool {
    name_error.is_none() && draft.dirty()
}

fn name_error_text(error: ThemeNameError) -> &'static str {
    match error {
        ThemeNameError::Empty => "El nombre no puede estar vacío",
        ThemeNameError::TooLong => "El nombre no puede superar los 60 caracteres",
        ThemeNameError::Duplicate => "Ya existe un tema con ese nombre",
    }
}

fn fold(text: &str) -> String {
    text.chars()
        .flat_map(char::to_lowercase)
        .map(|character| match character {
            'á' | 'à' | 'ä' | 'â' | 'ã' => 'a',
            'é' | 'è' | 'ë' | 'ê' => 'e',
            'í' | 'ì' | 'ï' | 'î' => 'i',
            'ó' | 'ò' | 'ö' | 'ô' | 'õ' => 'o',
            'ú' | 'ù' | 'ü' | 'û' => 'u',
            'ñ' => 'n',
            'ç' => 'c',
            'ý' | 'ÿ' => 'y',
            other => other,
        })
        .collect()
}
