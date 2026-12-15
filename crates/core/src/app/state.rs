use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::Serialize;

use crate::app::diff_rows::DiffRows;
use crate::app::file_tree::{TreeRow, file_tree};
use crate::app::palette::{self, Command, PaletteMsg, PaletteState};
use crate::domain::diff::Diff;
use crate::domain::review::{ReviewStatus, WorkspaceReview};
use crate::domain::workspace::{Repo, RepoPath, Workspace};
use crate::ports::{ReviewStore, Snapshot, ThreadInfo, Threads, Vcs};

pub use crate::domain::settings::{DiffLayout, Settings, ThemeChoice};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub enum Load<T> {
    #[default]
    Idle,
    Loading,
    Ready(T),
    Failed(String),
}

impl<T> Load<T> {
    pub fn ready(&self) -> Option<&T> {
        match self {
            Load::Ready(value) => Some(value),
            Load::Idle | Load::Loading | Load::Failed(_) => None,
        }
    }

    pub fn is_loading(&self) -> bool {
        matches!(self, Load::Loading)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Route {
    Home,
    Workspace { name: String, tab: Tab },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Tab {
    #[default]
    Code,
    Guide,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
pub struct DiffStats {
    pub files: u32,
    pub additions: u32,
    pub deletions: u32,
}

impl DiffStats {
    pub fn of(diff: &Diff) -> DiffStats {
        let mut stats = DiffStats {
            files: diff.files.len() as u32,
            additions: 0,
            deletions: 0,
        };
        for file in &diff.files {
            stats.additions = stats.additions.saturating_add(file.additions);
            stats.deletions = stats.deletions.saturating_add(file.deletions);
        }
        stats
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceEntry {
    pub workspace: Workspace,
    pub review: WorkspaceReview,
    pub review_error: Option<String>,
    pub threads: Vec<ThreadInfo>,
    pub stats: Load<DiffStats>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenWorkspace {
    pub name: String,
    pub request: u64,
    pub diff: Load<Arc<Diff>>,
    pub rows: Arc<DiffRows>,
    pub tree: Arc<Vec<TreeRow>>,
    pub filter: String,
    pub collapsed: BTreeSet<RepoPath>,
    pub collapsed_dirs: BTreeSet<RepoPath>,
    pub selected: BTreeSet<usize>,
    pub select_anchor: Option<usize>,
    pub scroll_to: Option<ScrollRequest>,
}

impl OpenWorkspace {
    fn new(name: String, request: u64) -> Self {
        Self {
            name,
            request,
            diff: Load::Loading,
            rows: Arc::new(empty_rows()),
            tree: Arc::new(Vec::new()),
            filter: String::new(),
            collapsed: BTreeSet::new(),
            collapsed_dirs: BTreeSet::new(),
            selected: BTreeSet::new(),
            select_anchor: None,
            scroll_to: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ScrollRequest {
    pub id: u64,
    pub row: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub text: String,
    pub error: bool,
}

impl Notice {
    fn error(text: &str) -> Self {
        Self {
            text: text.to_string(),
            error: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppState {
    pub repo: Load<Repo>,
    pub workspaces: Vec<WorkspaceEntry>,
    pub show_hidden: bool,
    pub route: Route,
    pub open: Option<OpenWorkspace>,
    pub settings: Settings,
    pub settings_load: Load<()>,
    pub palette: Option<PaletteState>,
    pub notice: Option<Notice>,
    pub next_request: u64,
    pub next_scroll: u64,
}

impl AppState {
    pub fn new() -> Self {
        Self {
            repo: Load::Idle,
            workspaces: Vec::new(),
            show_hidden: false,
            route: Route::Home,
            open: None,
            settings: Settings::default(),
            settings_load: Load::Idle,
            palette: None,
            notice: None,
            next_request: 0,
            next_scroll: 0,
        }
    }
}

impl Default for AppState {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Msg {
    Started {
        cwd: PathBuf,
    },
    SettingsLoaded(Result<Settings, String>),
    RepoLoaded(Result<(Repo, Vec<WorkspaceEntry>), String>),
    StatsLoaded {
        workspace: String,
        stats: Result<DiffStats, String>,
    },
    GoHome,
    OpenWorkspace(String),
    Reload,
    DiffLoaded {
        request: u64,
        result: Result<Diff, String>,
    },
    SetTab(Tab),
    SetLayout(DiffLayout),
    SetTheme(ThemeChoice),
    SetFilter(String),
    ToggleDir(RepoPath),
    ClickFile {
        file: usize,
        shift: bool,
        toggle: bool,
    },
    ToggleCollapsed(usize),
    ToggleSeen(usize),
    MarkSelectedSeen,
    NextChange {
        from_row: usize,
    },
    PrevChange {
        from_row: usize,
    },
    NextFile {
        from_row: usize,
    },
    PrevFile {
        from_row: usize,
    },
    ScrollApplied(u64),
    SetReviewed {
        workspace: String,
        reviewed: bool,
    },
    SetHidden {
        workspace: String,
        hidden: bool,
    },
    ShowHidden(bool),
    Palette(PaletteMsg),
    Saved(Result<(), String>),
    DismissNotice,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    LoadSettings,
    SaveSettings(Settings),
    LoadRepo {
        cwd: PathBuf,
    },
    LoadStats {
        repo: Repo,
        workspace: Workspace,
    },
    LoadDiff {
        request: u64,
        repo: Repo,
        workspace: Workspace,
        snapshot: Snapshot,
    },
    SaveReview {
        repo: Repo,
        workspace: String,
        review: WorkspaceReview,
    },
}

pub struct Ports {
    pub vcs: Arc<dyn Vcs>,
    pub reviews: Arc<dyn ReviewStore>,
    pub guides: Arc<dyn crate::ports::GuideStore>,
    pub threads: Arc<dyn Threads>,
    pub settings: Arc<dyn crate::ports::SettingsStore>,
}

pub fn run_effect(ports: &Ports, effect: Effect) -> Msg {
    match effect {
        Effect::LoadSettings => {
            Msg::SettingsLoaded(ports.settings.load().map_err(|error| error.to_string()))
        }
        Effect::SaveSettings(settings) => Msg::Saved(
            ports
                .settings
                .save(&settings)
                .map_err(|error| error.to_string()),
        ),
        Effect::LoadRepo { cwd } => load_repo(ports, &cwd),
        Effect::LoadStats { repo, workspace } => {
            let stats = ports
                .vcs
                .diff(&repo, &workspace, Snapshot::Skip)
                .map(|diff| DiffStats::of(&diff))
                .map_err(|error| error.to_string());
            Msg::StatsLoaded {
                workspace: workspace.name,
                stats,
            }
        }
        Effect::LoadDiff {
            request,
            repo,
            workspace,
            snapshot,
        } => {
            let result = ports
                .vcs
                .diff(&repo, &workspace, snapshot)
                .map_err(|error| error.to_string());
            Msg::DiffLoaded { request, result }
        }
        Effect::SaveReview {
            repo,
            workspace,
            review,
        } => Msg::Saved(
            ports
                .reviews
                .save(&repo, &workspace, &review)
                .map_err(|error| error.to_string()),
        ),
    }
}

fn load_repo(ports: &Ports, cwd: &Path) -> Msg {
    let repo = match ports.vcs.repo(cwd) {
        Ok(repo) => repo,
        Err(error) => return Msg::RepoLoaded(Err(error.to_string())),
    };
    let workspaces = match ports.vcs.workspaces(&repo) {
        Ok(workspaces) => workspaces,
        Err(error) => return Msg::RepoLoaded(Err(error.to_string())),
    };
    let entries = workspaces
        .into_iter()
        .map(|workspace| {
            let (review, review_error) = match ports.reviews.load(&repo, &workspace.name) {
                Ok(review) => (review, None),
                Err(error) => (WorkspaceReview::default(), Some(error.to_string())),
            };
            let threads = ports
                .threads
                .for_workspace(&workspace.path)
                .unwrap_or_default();
            WorkspaceEntry {
                workspace,
                review,
                review_error,
                threads,
                stats: Load::Idle,
            }
        })
        .collect();
    Msg::RepoLoaded(Ok((repo, entries)))
}

pub fn update(state: &mut AppState, msg: Msg) -> Vec<Effect> {
    match msg {
        Msg::Started { cwd } => {
            state.repo = Load::Loading;
            state.settings_load = Load::Loading;
            vec![Effect::LoadSettings, Effect::LoadRepo { cwd }]
        }
        Msg::SettingsLoaded(result) => {
            match result {
                Ok(settings) => {
                    state.settings = settings;
                    state.settings_load = Load::Ready(());
                    rebuild_rows(state);
                }
                Err(text) => {
                    state.settings_load = Load::Failed(text);
                    state.notice = Some(Notice::error("No se pudo cargar la configuración"));
                }
            }
            Vec::new()
        }
        Msg::RepoLoaded(Ok((repo, mut workspaces))) => {
            if let Some(index) = workspaces
                .iter()
                .position(|entry| entry.workspace.name == "default")
            {
                let default = workspaces.remove(index);
                workspaces.push(default);
            }
            let review_failed = workspaces.iter().any(|entry| entry.review_error.is_some());
            state.repo = Load::Ready(repo.clone());
            state.workspaces = workspaces;
            if review_failed {
                state.notice = Some(Notice::error("No se pudo cargar la revisión"));
            }
            refresh_palette(state);
            state
                .workspaces
                .iter()
                .map(|entry| Effect::LoadStats {
                    repo: repo.clone(),
                    workspace: entry.workspace.clone(),
                })
                .collect()
        }
        Msg::RepoLoaded(Err(text)) => {
            state.repo = Load::Failed(text);
            state.notice = Some(Notice::error("No se pudo abrir el repositorio"));
            Vec::new()
        }
        Msg::StatsLoaded { workspace, stats } => {
            if let Some(entry) = state
                .workspaces
                .iter_mut()
                .find(|entry| entry.workspace.name == workspace)
            {
                entry.stats = match stats {
                    Ok(stats) => Load::Ready(stats),
                    Err(text) => Load::Failed(text),
                };
            }
            Vec::new()
        }
        Msg::GoHome => {
            state.route = Route::Home;
            Vec::new()
        }
        Msg::OpenWorkspace(name) => open_workspace(state, name),
        Msg::Reload => reload(state),
        Msg::DiffLoaded { request, result } => {
            diff_loaded(state, request, result);
            Vec::new()
        }
        Msg::SetTab(tab) => {
            if let Route::Workspace { tab: current, .. } = &mut state.route {
                *current = tab;
            }
            Vec::new()
        }
        Msg::SetLayout(layout) => {
            state.settings.layout = layout;
            rebuild_rows(state);
            save_settings_if_loaded(state)
        }
        Msg::SetTheme(theme) => {
            state.settings.theme = theme;
            save_settings_if_loaded(state)
        }
        Msg::SetFilter(filter) => {
            if let Some(open) = state.open.as_mut() {
                open.filter = filter;
            }
            rebuild_tree(state);
            Vec::new()
        }
        Msg::ToggleDir(path) => {
            if let Some(open) = state.open.as_mut() {
                toggle_set(&mut open.collapsed_dirs, path);
            }
            rebuild_tree(state);
            Vec::new()
        }
        Msg::ClickFile {
            file,
            shift,
            toggle,
        } => {
            click_file(state, file, shift, toggle);
            Vec::new()
        }
        Msg::ToggleCollapsed(file) => {
            toggle_collapsed(state, file);
            Vec::new()
        }
        Msg::ToggleSeen(file) => toggle_seen(state, file),
        Msg::MarkSelectedSeen => mark_selected_seen(state),
        Msg::NextChange { from_row } => {
            let row = match &state.open {
                Some(open) => match &open.diff {
                    Load::Ready(diff) => open.rows.next_change(diff, from_row),
                    _ => None,
                },
                None => None,
            };
            set_scroll(state, row);
            Vec::new()
        }
        Msg::PrevChange { from_row } => {
            let row = match &state.open {
                Some(open) => match &open.diff {
                    Load::Ready(diff) => open.rows.prev_change(diff, from_row),
                    _ => None,
                },
                None => None,
            };
            set_scroll(state, row);
            Vec::new()
        }
        Msg::NextFile { from_row } => {
            let row = match &state.open {
                Some(open) if matches!(open.diff, Load::Ready(_)) => open
                    .rows
                    .file_at(from_row)
                    .and_then(|file| open.rows.row_of_file(file + 1)),
                _ => None,
            };
            set_scroll(state, row);
            Vec::new()
        }
        Msg::PrevFile { from_row } => {
            let row = match &state.open {
                Some(open) if matches!(open.diff, Load::Ready(_)) => open
                    .rows
                    .file_at(from_row)
                    .and_then(|file| file.checked_sub(1))
                    .and_then(|file| open.rows.row_of_file(file)),
                _ => None,
            };
            set_scroll(state, row);
            Vec::new()
        }
        Msg::ScrollApplied(id) => {
            scroll_applied(state, id);
            Vec::new()
        }
        Msg::SetReviewed {
            workspace,
            reviewed,
        } => set_reviewed(state, workspace, reviewed),
        Msg::SetHidden { workspace, hidden } => set_hidden(state, workspace, hidden),
        Msg::ShowHidden(show) => {
            state.show_hidden = show;
            Vec::new()
        }
        Msg::Palette(msg) => palette_update(state, msg),
        Msg::Saved(Ok(())) => Vec::new(),
        Msg::Saved(Err(_)) => {
            state.notice = Some(Notice::error("No se pudo guardar"));
            Vec::new()
        }
        Msg::DismissNotice => {
            state.notice = None;
            Vec::new()
        }
    }
}

fn open_workspace(state: &mut AppState, name: String) -> Vec<Effect> {
    let Some(workspace) = state
        .workspaces
        .iter()
        .find(|entry| entry.workspace.name == name)
        .map(|entry| entry.workspace.clone())
    else {
        return Vec::new();
    };
    let Some(repo) = state.repo.ready().cloned() else {
        return Vec::new();
    };
    let already_open = matches!(
        &state.open,
        Some(open) if open.name == name && matches!(open.diff, Load::Ready(_) | Load::Loading)
    );
    if already_open {
        state.route = Route::Workspace {
            name,
            tab: Tab::Code,
        };
        return Vec::new();
    }
    state.next_request += 1;
    let request = state.next_request;
    state.open = Some(OpenWorkspace::new(name.clone(), request));
    state.route = Route::Workspace {
        name,
        tab: Tab::Code,
    };
    vec![Effect::LoadDiff {
        request,
        repo,
        workspace,
        snapshot: Snapshot::Refresh,
    }]
}

fn reload(state: &mut AppState) -> Vec<Effect> {
    let Route::Workspace { name, .. } = &state.route else {
        if let Some(repo) = state.repo.ready() {
            return vec![Effect::LoadRepo {
                cwd: repo.root.clone(),
            }];
        }
        return Vec::new();
    };
    let name = name.clone();
    let Some(workspace) = state
        .workspaces
        .iter()
        .find(|entry| entry.workspace.name == name)
        .map(|entry| entry.workspace.clone())
    else {
        return Vec::new();
    };
    let Some(repo) = state.repo.ready().cloned() else {
        return Vec::new();
    };
    state.next_request += 1;
    let request = state.next_request;
    if !matches!(&state.open, Some(open) if open.name == name) {
        state.open = Some(OpenWorkspace::new(name, request));
    }
    if let Some(open) = state.open.as_mut() {
        open.request = request;
        if !matches!(open.diff, Load::Ready(_)) {
            open.diff = Load::Loading;
        }
    }
    vec![Effect::LoadDiff {
        request,
        repo,
        workspace,
        snapshot: Snapshot::Refresh,
    }]
}

fn diff_loaded(state: &mut AppState, request: u64, result: Result<Diff, String>) {
    let AppState {
        open,
        workspaces,
        settings,
        notice,
        ..
    } = state;
    let Some(open) = open.as_mut() else {
        return;
    };
    if open.request != request {
        return;
    }
    match result {
        Ok(diff) => {
            let first = !matches!(open.diff, Load::Ready(_));
            if let Some(entry) = workspaces
                .iter_mut()
                .find(|entry| entry.workspace.name == open.name)
            {
                entry.workspace.head.commit = diff.range.head.clone();
                entry.stats = Load::Ready(DiffStats::of(&diff));
                if first {
                    open.collapsed = diff
                        .files
                        .iter()
                        .filter(|file| entry.review.is_seen(file))
                        .map(|file| file.path.clone())
                        .collect();
                }
            }
            let file_count = diff.files.len();
            open.selected.retain(|&index| index < file_count);
            open.select_anchor = open.select_anchor.filter(|&index| index < file_count);
            open.diff = Load::Ready(Arc::new(diff));
            let layout = settings.layout;
            if let Load::Ready(diff) = &open.diff {
                open.rows = Arc::new(DiffRows::build(diff, layout, &open.collapsed));
                if let Some(entry) = workspaces
                    .iter()
                    .find(|entry| entry.workspace.name == open.name)
                {
                    open.tree = Arc::new(file_tree(
                        diff,
                        &entry.review,
                        &open.filter,
                        &open.collapsed_dirs,
                    ));
                }
            }
        }
        Err(text) => {
            if !matches!(open.diff, Load::Ready(_)) {
                open.diff = Load::Failed(text);
            }
            *notice = Some(Notice::error("No se pudo cargar el diff"));
        }
    }
}

fn click_file(state: &mut AppState, file: usize, shift: bool, toggle: bool) {
    let AppState {
        open, next_scroll, ..
    } = state;
    let Some(open) = open.as_mut() else {
        return;
    };
    let file_count = match &open.diff {
        Load::Ready(diff) => diff.files.len(),
        _ => return,
    };
    if file >= file_count {
        return;
    }
    if toggle {
        if !open.selected.remove(&file) {
            open.selected.insert(file);
        }
        open.select_anchor = Some(file);
        return;
    }
    if shift {
        if let Some(anchor) = open.select_anchor.filter(|&anchor| anchor < file_count) {
            let start = anchor.min(file);
            let end = anchor.max(file);
            open.selected = (start..=end).collect();
            return;
        }
        open.selected = BTreeSet::from([file]);
        open.select_anchor = Some(file);
        return;
    }
    open.selected = BTreeSet::from([file]);
    open.select_anchor = Some(file);
    if let Some(row) = open.rows.row_of_file(file) {
        *next_scroll += 1;
        open.scroll_to = Some(ScrollRequest {
            id: *next_scroll,
            row,
        });
    }
}

fn toggle_collapsed(state: &mut AppState, file_index: usize) {
    let path = {
        let Some(open) = state.open.as_ref() else {
            return;
        };
        let Load::Ready(diff) = &open.diff else {
            return;
        };
        let Some(file) = diff.files.get(file_index) else {
            return;
        };
        file.path.clone()
    };
    if let Some(open) = state.open.as_mut() {
        toggle_set(&mut open.collapsed, path);
    }
    rebuild_rows(state);
}

fn toggle_seen(state: &mut AppState, file_index: usize) -> Vec<Effect> {
    let effect = {
        let AppState {
            open,
            workspaces,
            repo,
            ..
        } = state;
        let Some(open) = open.as_mut() else {
            return Vec::new();
        };
        let Load::Ready(diff) = &open.diff else {
            return Vec::new();
        };
        let Some(file) = diff.files.get(file_index) else {
            return Vec::new();
        };
        let path = file.path.clone();
        let Some(entry) = workspaces
            .iter_mut()
            .find(|entry| entry.workspace.name == open.name)
        else {
            return Vec::new();
        };
        if entry.review_error.is_some() {
            return Vec::new();
        }
        if entry.review.is_seen(file) {
            entry.review.unmark_seen(&path);
            open.collapsed.remove(&path);
        } else {
            entry.review.mark_seen(file);
            open.collapsed.insert(path);
        }
        repo.ready().cloned().map(|repo| Effect::SaveReview {
            repo,
            workspace: open.name.clone(),
            review: entry.review.clone(),
        })
    };
    rebuild_rows(state);
    rebuild_tree(state);
    effect.into_iter().collect()
}

fn mark_selected_seen(state: &mut AppState) -> Vec<Effect> {
    let effect = {
        let AppState {
            open,
            workspaces,
            repo,
            ..
        } = state;
        let Some(open) = open.as_mut() else {
            return Vec::new();
        };
        if open.selected.is_empty() {
            return Vec::new();
        }
        let Load::Ready(diff) = &open.diff else {
            return Vec::new();
        };
        let Some(entry) = workspaces
            .iter_mut()
            .find(|entry| entry.workspace.name == open.name)
        else {
            return Vec::new();
        };
        if entry.review_error.is_some() {
            return Vec::new();
        }
        let mut marked = false;
        for &index in &open.selected {
            if let Some(file) = diff.files.get(index) {
                entry.review.mark_seen(file);
                open.collapsed.insert(file.path.clone());
                marked = true;
            }
        }
        if !marked {
            return Vec::new();
        }
        repo.ready().cloned().map(|repo| Effect::SaveReview {
            repo,
            workspace: open.name.clone(),
            review: entry.review.clone(),
        })
    };
    rebuild_rows(state);
    rebuild_tree(state);
    effect.into_iter().collect()
}

fn set_scroll(state: &mut AppState, row: Option<usize>) {
    let Some(row) = row else {
        return;
    };
    let AppState {
        open, next_scroll, ..
    } = state;
    let Some(open) = open.as_mut() else {
        return;
    };
    *next_scroll += 1;
    open.scroll_to = Some(ScrollRequest {
        id: *next_scroll,
        row,
    });
}

fn scroll_applied(state: &mut AppState, id: u64) {
    if let Some(open) = state.open.as_mut()
        && let Some(request) = &open.scroll_to
        && request.id == id
    {
        open.scroll_to = None;
    }
}

fn set_reviewed(state: &mut AppState, workspace: String, reviewed: bool) -> Vec<Effect> {
    let AppState {
        workspaces, repo, ..
    } = state;
    let Some(entry) = workspaces
        .iter_mut()
        .find(|entry| entry.workspace.name == workspace)
    else {
        return Vec::new();
    };
    if entry.review_error.is_some() {
        return Vec::new();
    }
    if reviewed {
        let head = entry.workspace.head.commit.clone();
        entry.review.mark_reviewed(&head);
    } else {
        entry.review.unmark_reviewed();
    }
    let Some(repo) = repo.ready().cloned() else {
        return Vec::new();
    };
    vec![Effect::SaveReview {
        repo,
        workspace,
        review: entry.review.clone(),
    }]
}

fn set_hidden(state: &mut AppState, workspace: String, hidden: bool) -> Vec<Effect> {
    let AppState {
        workspaces,
        repo,
        route,
        ..
    } = state;
    let Some(entry) = workspaces
        .iter_mut()
        .find(|entry| entry.workspace.name == workspace)
    else {
        return Vec::new();
    };
    if entry.review_error.is_some() {
        return Vec::new();
    }
    entry.review.hidden = hidden;
    if hidden
        && let Route::Workspace { name, .. } = &*route
        && name == &workspace
    {
        *route = Route::Home;
    }
    let Some(repo) = repo.ready().cloned() else {
        return Vec::new();
    };
    let review = entry.review.clone();
    vec![Effect::SaveReview {
        repo,
        workspace,
        review,
    }]
}

fn palette_update(state: &mut AppState, msg: PaletteMsg) -> Vec<Effect> {
    match msg {
        PaletteMsg::Open => {
            let items = palette::items(state, "");
            state.palette = Some(PaletteState {
                query: String::new(),
                selected: 0,
                items,
            });
            Vec::new()
        }
        PaletteMsg::Close => {
            state.palette = None;
            Vec::new()
        }
        PaletteMsg::Query(query) => {
            if state.palette.is_none() {
                return Vec::new();
            }
            let items = palette::items(state, &query);
            if let Some(palette) = state.palette.as_mut() {
                palette.query = query;
                palette.selected = 0;
                palette.items = items;
            }
            Vec::new()
        }
        PaletteMsg::Move(delta) => {
            let Some(palette) = state.palette.as_mut() else {
                return Vec::new();
            };
            let len = palette.items.len() as i64;
            if len == 0 {
                return Vec::new();
            }
            palette.selected =
                (palette.selected as i64 + i64::from(delta)).rem_euclid(len) as usize;
            Vec::new()
        }
        PaletteMsg::Confirm => {
            let Some(palette) = state.palette.take() else {
                return Vec::new();
            };
            let Some(item) = palette.items.get(palette.selected) else {
                return Vec::new();
            };
            match item.command.clone() {
                Command::OpenWorkspace(name) => update(state, Msg::OpenWorkspace(name)),
                Command::JumpToFile(file) => update(
                    state,
                    Msg::ClickFile {
                        file,
                        shift: false,
                        toggle: false,
                    },
                ),
                Command::GoHome => update(state, Msg::GoHome),
                Command::Reload => update(state, Msg::Reload),
                Command::SetTab(tab) => update(state, Msg::SetTab(tab)),
                Command::SetLayout(layout) => update(state, Msg::SetLayout(layout)),
                Command::SetTheme(theme) => update(state, Msg::SetTheme(theme)),
                Command::MarkSelectedSeen => update(state, Msg::MarkSelectedSeen),
                Command::ShowHidden(show) => update(state, Msg::ShowHidden(show)),
                Command::ToggleReviewed => {
                    let Some((workspace, reviewed)) = open_reviewed(state) else {
                        return Vec::new();
                    };
                    update(
                        state,
                        Msg::SetReviewed {
                            workspace,
                            reviewed: !reviewed,
                        },
                    )
                }
            }
        }
    }
}

fn refresh_palette(state: &mut AppState) {
    let Some((query, previous)) = state.palette.as_ref().map(|palette| {
        (
            palette.query.clone(),
            palette
                .items
                .get(palette.selected)
                .map(|item| item.command.clone()),
        )
    }) else {
        return;
    };
    let items = palette::items(state, &query);
    let selected = match previous {
        Some(command) => {
            let Some(index) = items.iter().position(|item| item.command == command) else {
                state.palette = None;
                return;
            };
            index
        }
        None => 0,
    };
    if let Some(palette) = state.palette.as_mut() {
        palette.items = items;
        palette.selected = selected;
    }
}

fn open_reviewed(state: &AppState) -> Option<(String, bool)> {
    let name = state.open.as_ref()?.name.clone();
    let entry = state
        .workspaces
        .iter()
        .find(|entry| entry.workspace.name == name)?;
    let reviewed = entry.review.status(&entry.workspace.head.commit) == ReviewStatus::Reviewed;
    Some((name, reviewed))
}

fn rebuild_rows(state: &mut AppState) {
    let layout = state.settings.layout;
    if let Some(open) = state.open.as_mut()
        && let Load::Ready(diff) = &open.diff
    {
        open.rows = Arc::new(DiffRows::build(diff, layout, &open.collapsed));
    }
}

fn rebuild_tree(state: &mut AppState) {
    let AppState {
        open, workspaces, ..
    } = state;
    let Some(open) = open.as_mut() else {
        return;
    };
    let Load::Ready(diff) = &open.diff else {
        return;
    };
    let Some(entry) = workspaces
        .iter()
        .find(|entry| entry.workspace.name == open.name)
    else {
        return;
    };
    open.tree = Arc::new(file_tree(
        diff,
        &entry.review,
        &open.filter,
        &open.collapsed_dirs,
    ));
}

fn save_settings_if_loaded(state: &AppState) -> Vec<Effect> {
    if state.settings_load.ready().is_some() {
        vec![Effect::SaveSettings(state.settings.clone())]
    } else {
        Vec::new()
    }
}

fn toggle_set(set: &mut BTreeSet<RepoPath>, path: RepoPath) {
    if !set.remove(&path) {
        set.insert(path);
    }
}

fn empty_rows() -> DiffRows {
    DiffRows {
        rows: Vec::new(),
        file_starts: Vec::new(),
    }
}
