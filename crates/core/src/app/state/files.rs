use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use serde::Serialize;

use crate::app::repo_tree::{RepoFiles, RepoRow};
use crate::domain::files::{FileBlame, FileContent};
use crate::domain::markdown::{MarkdownPresentation, MarkdownView, fits_file, is_markdown_path};
use crate::domain::workspace::{CommitId, RepoPath, Workspace, WorkspaceKey, WorkspaceKind};
use crate::ports::Snapshot;

use super::{AppState, Effect, Load, Msg, Ports, Route, Tab};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileBrowser {
    pub files: Load<Arc<RepoFiles>>,
    pub filter: String,
    pub expanded: BTreeSet<RepoPath>,
    pub rows: Arc<Vec<RepoRow>>,
    listed_head: Option<CommitId>,
    bookmark_head: Option<CommitId>,
    pub tabs: Vec<OpenFile>,
    pub active: Option<RepoPath>,
    list_request: Option<u64>,
}

impl FileBrowser {
    fn new(workspace: &Workspace) -> Self {
        Self {
            files: Load::Loading,
            filter: String::new(),
            expanded: BTreeSet::new(),
            rows: Arc::new(Vec::new()),
            listed_head: None,
            bookmark_head: (workspace.kind == WorkspaceKind::Bookmark)
                .then(|| workspace.head.commit.clone()),
            tabs: Vec::new(),
            active: None,
            list_request: None,
        }
    }

    fn refresh_head(&mut self, workspace: &Workspace) -> bool {
        if let Some(head) = &mut self.bookmark_head
            && *head != workspace.head.commit
        {
            head.clone_from(&workspace.head.commit);
            self.files = Load::Loading;
            self.listed_head = None;
            self.list_request = None;
            for tab in &mut self.tabs {
                tab.content = Load::Loading;
                tab.blame = Load::Idle;
                tab.request = None;
                tab.blame_request = None;
            }
            rebuild_rows(self);
            return true;
        }
        false
    }

    pub fn active_file(&self) -> Option<&OpenFile> {
        let active = self.active.as_ref()?;
        self.tabs.iter().find(|tab| &tab.path == active)
    }

    pub fn tab_views(&self) -> Vec<FileTabView> {
        let parents: Vec<&str> = self
            .tabs
            .iter()
            .map(|tab| {
                tab.path
                    .as_str()
                    .rsplit_once('/')
                    .map_or("", |(folder, _)| folder)
            })
            .collect();
        let names: Vec<&str> = self
            .tabs
            .iter()
            .map(|tab| {
                tab.path
                    .as_str()
                    .rsplit_once('/')
                    .map_or(tab.path.as_str(), |(_, name)| name)
            })
            .collect();
        let mut folders = vec![String::new(); self.tabs.len()];
        let mut seen = vec![false; self.tabs.len()];
        for index in 0..self.tabs.len() {
            if seen[index] {
                continue;
            }
            let group: Vec<usize> = (index..self.tabs.len())
                .filter(|&other| names[other] == names[index])
                .collect();
            for &other in &group {
                seen[other] = true;
            }
            if group.len() < 2 {
                continue;
            }
            let max_depth = group
                .iter()
                .map(|&member| parent_segments(parents[member]).len())
                .max()
                .unwrap_or_default();
            for &member in &group {
                let mut folder = parents[member].to_string();
                for depth in 1..=max_depth {
                    let candidate = parent_suffix(parents[member], depth);
                    let unique = group.iter().all(|&other| {
                        other == member || parent_suffix(parents[other], depth) != candidate
                    });
                    if unique {
                        folder = candidate;
                        break;
                    }
                }
                folders[member] = folder;
            }
        }
        self.tabs
            .iter()
            .enumerate()
            .map(|(index, tab)| FileTabView {
                path: tab.path.clone(),
                name: names[index].to_string(),
                folder: folders[index].clone(),
                active: self.active.as_ref() == Some(&tab.path),
            })
            .collect()
    }
}

fn parent_segments(folder: &str) -> Vec<&str> {
    if folder.is_empty() {
        Vec::new()
    } else {
        folder.split('/').collect()
    }
}

fn parent_suffix(folder: &str, depth: usize) -> String {
    let segments = parent_segments(folder);
    let start = segments.len().saturating_sub(depth);
    segments[start..].join("/")
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenFile {
    pub path: RepoPath,
    pub content: Load<Arc<FileContent>>,
    pub blame: Load<Arc<FileBlame>>,
    request: Option<u64>,
    blame_request: Option<u64>,
    markdown_override: Option<MarkdownView>,
}

impl OpenFile {
    pub fn markdown(&self, preference: MarkdownView) -> MarkdownPresentation {
        let available = is_markdown_path(self.path.as_str())
            && self.has_text_pane()
            && matches!(self.content.ready().map(AsRef::as_ref), Some(FileContent::Text(text)) if fits_file(text));
        MarkdownPresentation {
            available,
            formatted: available
                && self.markdown_override.unwrap_or(preference) == MarkdownView::Formatted,
        }
    }

    pub fn has_text_pane(&self) -> bool {
        matches!(self.content.ready().map(AsRef::as_ref), Some(FileContent::Text(text))
            if text.line_count() > 0 && (text.line_count() > 1 || text.columns() > 0))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FilesMsg {
    Filter(String),
    ToggleDir(RepoPath),
    Open(RepoPath),
    Close(RepoPath),
    Step(i32),
    Listed {
        request: u64,
        result: Result<Arc<RepoFiles>, String>,
    },
    Read {
        request: u64,
        path: RepoPath,
        result: Result<FileContent, String>,
    },
    Blame(RepoPath),
    Blamed {
        request: u64,
        path: RepoPath,
        result: Result<FileBlame, String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FileTabView {
    pub path: RepoPath,
    pub name: String,
    pub folder: String,
    pub active: bool,
}

impl AppState {
    pub fn file_request_mark(&self) -> u64 {
        self.next_file_request
    }

    pub fn file_reads_pending(&self) -> bool {
        self.file_browsers.values().any(|browser| {
            browser.list_request.is_some() || browser.tabs.iter().any(|tab| tab.request.is_some())
        })
    }

    pub fn markdown_workspace(&self) -> Option<&Workspace> {
        let Route::Workspace { name, .. } = &self.route else {
            return None;
        };
        self.workspaces
            .iter()
            .find(|entry| &entry.workspace.name == name)
            .map(|entry| &entry.workspace)
    }

    pub fn file_browser(&self) -> Option<&FileBrowser> {
        self.file_browsers
            .get(&WorkspaceKey::from(self.markdown_workspace()?))
    }
}

pub(super) fn enter(state: &mut AppState, snapshot: Snapshot) -> Vec<Effect> {
    enter_inner(state, snapshot, false)
}

pub(super) fn reload_files(state: &mut AppState, snapshot: Snapshot) -> Vec<Effect> {
    enter_inner(state, snapshot, true)
}

fn enter_inner(state: &mut AppState, snapshot: Snapshot, force: bool) -> Vec<Effect> {
    let Some((workspace, checkout)) = active_workspace(state) else {
        return Vec::new();
    };
    if state.recovery.contains(&workspace.name) {
        return Vec::new();
    }
    let existing = state.file_browsers.get(&checkout);
    let need_list = force || existing.is_none_or(|browser| browser.list_request.is_none());
    let active_path = existing
        .and_then(|browser| browser.active.clone())
        .filter(|path| {
            existing.is_some_and(|browser| browser.tabs.iter().any(|tab| &tab.path == path))
        });
    let list_request = need_list.then(|| next_file_request(state));
    let read_request = active_path.as_ref().map(|_| next_file_request(state));
    let browser = state
        .file_browsers
        .entry(checkout)
        .or_insert_with(|| FileBrowser::new(&workspace));
    let mut effects = Vec::new();
    if let Some(request) = list_request {
        browser.list_request = Some(request);
        if matches!(browser.files, Load::Idle) {
            browser.files = Load::Loading;
        }
        effects.push(Effect::ListFiles {
            workspace: workspace.clone(),
            request,
            snapshot,
        });
    }
    if let (Some(path), Some(request)) = (active_path, read_request)
        && let Some(tab) = browser.tabs.iter_mut().find(|tab| tab.path == path)
    {
        tab.request = Some(request);
        if !matches!(tab.content, Load::Ready(_)) {
            tab.content = Load::Loading;
        }
        effects.push(Effect::ReadFile {
            workspace,
            request,
            path,
        });
    }
    effects
}

pub(super) fn handle(state: &mut AppState, msg: FilesMsg) -> Vec<Effect> {
    match msg {
        FilesMsg::Filter(filter) => {
            if let Some(browser) = active_browser_mut(state)
                && browser.filter != filter
            {
                browser.filter = filter;
                rebuild_rows(browser);
            }
            Vec::new()
        }
        FilesMsg::ToggleDir(path) => {
            let Some(browser) = active_browser_mut(state) else {
                return Vec::new();
            };
            if !browser.filter.trim().is_empty() {
                return Vec::new();
            }
            if !browser.expanded.remove(&path) {
                browser.expanded.insert(path);
            }
            rebuild_rows(browser);
            Vec::new()
        }
        FilesMsg::Open(path) => open_file(state, path),
        FilesMsg::Close(path) => close_file(state, path),
        FilesMsg::Step(delta) => step(state, delta),
        FilesMsg::Listed { request, result } => {
            apply_listed(state, request, result);
            Vec::new()
        }
        FilesMsg::Read {
            request,
            path,
            result,
        } => {
            apply_read(state, request, &path, result);
            Vec::new()
        }
        FilesMsg::Blame(path) => blame_file(state, path),
        FilesMsg::Blamed {
            request,
            path,
            result,
        } => {
            apply_blamed(state, request, &path, result);
            Vec::new()
        }
    }
}

fn blame_file(state: &mut AppState, path: RepoPath) -> Vec<Effect> {
    let Some((workspace, checkout)) = active_workspace(state) else {
        return Vec::new();
    };
    if state.recovery.contains(&workspace.name) {
        return Vec::new();
    }
    let Some(tab) = state
        .file_browsers
        .get(&checkout)
        .and_then(|browser| browser.tabs.iter().find(|tab| tab.path == path))
    else {
        return Vec::new();
    };
    let Load::Ready(content) = &tab.content else {
        return Vec::new();
    };
    let FileContent::Text(text) = content.as_ref() else {
        return Vec::new();
    };
    let request_data =
        matches!(tab.blame, Load::Idle | Load::Failed(_)).then(|| text.as_str().to_owned());
    let request = request_data.as_ref().map(|_| next_file_request(state));
    let browser = state
        .file_browsers
        .get_mut(&checkout)
        .expect("checked browser");
    let tab = browser
        .tabs
        .iter_mut()
        .find(|tab| tab.path == path)
        .expect("checked tab");
    tab.markdown_override = Some(MarkdownView::Text);
    let (Some(text), Some(request)) = (request_data, request) else {
        return Vec::new();
    };
    tab.blame = Load::Loading;
    tab.blame_request = Some(request);
    vec![Effect::Blame {
        workspace,
        request,
        path,
        text,
    }]
}

fn apply_blamed(
    state: &mut AppState,
    request: u64,
    path: &RepoPath,
    result: Result<FileBlame, String>,
) -> bool {
    if request == 0 {
        return false;
    }
    for browser in state.file_browsers.values_mut() {
        let Some(tab) = browser
            .tabs
            .iter_mut()
            .find(|tab| tab.blame_request == Some(request))
        else {
            continue;
        };
        if tab.path != *path {
            return false;
        }
        tab.blame_request = None;
        tab.blame = match result {
            Ok(blame)
                if matches!(&tab.content, Load::Ready(content)
                if matches!(content.as_ref(), FileContent::Text(text) if text.line_count() == blame.len())) =>
            {
                Load::Ready(Arc::new(blame))
            }
            Ok(_) => Load::Failed("blame line count does not match the displayed text".into()),
            Err(error) => Load::Failed(error),
        };
        return true;
    }
    false
}

fn open_file(state: &mut AppState, path: RepoPath) -> Vec<Effect> {
    let Some((workspace, checkout)) = active_workspace(state) else {
        return Vec::new();
    };
    if state.recovery.contains(&workspace.name) {
        return Vec::new();
    }
    let Some(browser) = state.file_browsers.get(&checkout) else {
        return Vec::new();
    };
    let accepted = browser.tabs.iter().any(|tab| tab.path == path)
        || matches!(&browser.files, Load::Ready(files) if files.contains(&path));
    if !accepted {
        return Vec::new();
    }
    let request = next_file_request(state);
    let browser = state
        .file_browsers
        .get_mut(&checkout)
        .expect("checked browser");
    if !browser.tabs.iter().any(|tab| tab.path == path) {
        browser.tabs.push(OpenFile {
            path: path.clone(),
            content: Load::Loading,
            blame: Load::Idle,
            request: None,
            blame_request: None,
            markdown_override: None,
        });
    }
    browser.active = Some(path.clone());
    if add_ancestors(&mut browser.expanded, &path) {
        rebuild_rows(browser);
    }
    let tab = browser
        .tabs
        .iter_mut()
        .find(|tab| tab.path == path)
        .expect("opened tab");
    tab.request = Some(request);
    if !matches!(tab.content, Load::Ready(_)) {
        tab.content = Load::Loading;
    }
    vec![Effect::ReadFile {
        workspace,
        request,
        path,
    }]
}

pub(super) fn open_in_code(
    state: &mut AppState,
    path: RepoPath,
    view: Option<MarkdownView>,
) -> Vec<Effect> {
    let Some((workspace, checkout)) = active_workspace(state) else {
        return Vec::new();
    };
    if state.recovery.contains(&workspace.name) {
        return Vec::new();
    }
    let browser = state
        .file_browsers
        .entry(checkout.clone())
        .or_insert_with(|| FileBrowser::new(&workspace));
    if !browser.tabs.iter().any(|tab| tab.path == path) {
        browser.tabs.push(OpenFile {
            path: path.clone(),
            content: Load::Loading,
            blame: Load::Idle,
            request: None,
            blame_request: None,
            markdown_override: None,
        });
    }
    if let Some(view) = view
        && let Some(tab) = browser.tabs.iter_mut().find(|tab| tab.path == path)
    {
        tab.markdown_override = Some(view);
    }
    browser.active = Some(path.clone());
    if add_ancestors(&mut browser.expanded, &path) {
        rebuild_rows(browser);
    }
    if browser.files.ready().is_some() || browser.list_request.is_some() {
        return read_tab(state, &checkout, workspace, path);
    }
    enter(state, Snapshot::Refresh)
}

pub(super) fn set_markdown_view(state: &mut AppState, view: MarkdownView) {
    if let Some((_, key)) = active_workspace(state)
        && let Some(browser) = state.file_browsers.get_mut(&key)
        && let Some(tab) = browser
            .tabs
            .iter_mut()
            .find(|tab| Some(&tab.path) == browser.active.as_ref())
    {
        tab.markdown_override = None;
    }
    state.settings.markdown_view = view;
}

fn close_file(state: &mut AppState, path: RepoPath) -> Vec<Effect> {
    let Some((workspace, checkout)) = active_workspace(state) else {
        return Vec::new();
    };
    let recovering = state.recovery.contains(&workspace.name);
    let next = {
        let Some(browser) = state.file_browsers.get_mut(&checkout) else {
            return Vec::new();
        };
        let Some(index) = browser.tabs.iter().position(|tab| tab.path == path) else {
            return Vec::new();
        };
        let was_active = browser.active.as_ref() == Some(&path);
        browser.tabs.remove(index);
        if !was_active {
            return Vec::new();
        }
        let next = if index < browser.tabs.len() {
            browser.tabs.get(index).map(|tab| tab.path.clone())
        } else if index > 0 {
            browser.tabs.get(index - 1).map(|tab| tab.path.clone())
        } else {
            None
        };
        browser.active = next.clone();
        next
    };
    let Some(next) = next else {
        return Vec::new();
    };
    if recovering {
        return Vec::new();
    }
    read_tab(state, &checkout, workspace, next)
}

fn step(state: &mut AppState, delta: i32) -> Vec<Effect> {
    let Some((workspace, checkout)) = active_workspace(state) else {
        return Vec::new();
    };
    if state.recovery.contains(&workspace.name) {
        return Vec::new();
    }
    let next = {
        let Some(browser) = state.file_browsers.get(&checkout) else {
            return Vec::new();
        };
        let len = browser.tabs.len();
        if len == 0 {
            return Vec::new();
        }
        let Some(current) = browser
            .active
            .as_ref()
            .and_then(|active| browser.tabs.iter().position(|tab| &tab.path == active))
        else {
            return Vec::new();
        };
        let next = (current as i64 + i64::from(delta)).rem_euclid(len as i64) as usize;
        browser.tabs[next].path.clone()
    };
    let request = next_file_request(state);
    let browser = state
        .file_browsers
        .get_mut(&checkout)
        .expect("checked browser");
    browser.active = Some(next.clone());
    if let Some(tab) = browser.tabs.iter_mut().find(|tab| tab.path == next) {
        tab.request = Some(request);
        if !matches!(tab.content, Load::Ready(_)) {
            tab.content = Load::Loading;
        }
    }
    vec![Effect::ReadFile {
        workspace,
        request,
        path: next,
    }]
}

fn read_tab(
    state: &mut AppState,
    checkout: &WorkspaceKey,
    workspace: Workspace,
    path: RepoPath,
) -> Vec<Effect> {
    let request = next_file_request(state);
    let Some(browser) = state.file_browsers.get_mut(checkout) else {
        return Vec::new();
    };
    if let Some(tab) = browser.tabs.iter_mut().find(|tab| tab.path == path) {
        tab.request = Some(request);
        if !matches!(tab.content, Load::Ready(_)) {
            tab.content = Load::Loading;
        }
    }
    vec![Effect::ReadFile {
        workspace,
        request,
        path,
    }]
}

fn apply_listed(
    state: &mut AppState,
    request: u64,
    result: Result<Arc<RepoFiles>, String>,
) -> bool {
    if request == 0 {
        return false;
    }
    let checkout = state
        .file_browsers
        .iter()
        .find(|(_, browser)| browser.list_request == Some(request))
        .map(|(path, _)| path.clone());
    let Some(checkout) = checkout else {
        return false;
    };
    let head = state
        .workspaces
        .iter()
        .find(|entry| WorkspaceKey::from(&entry.workspace) == checkout)
        .map(|entry| entry.workspace.head.commit.clone());
    let Some(browser) = state.file_browsers.get_mut(&checkout) else {
        return false;
    };
    browser.list_request = None;
    match result {
        Ok(files) => {
            browser.listed_head = head;
            if let Load::Ready(old) = &browser.files
                && old.as_ref() == files.as_ref()
            {
                return false;
            }
            browser.files = Load::Ready(files);
            rebuild_rows(browser);
            true
        }
        Err(text) => {
            if matches!(browser.files, Load::Ready(_)) {
                return false;
            }
            if matches!(&browser.files, Load::Failed(old) if *old == text) {
                return false;
            }
            browser.files = Load::Failed(text);
            rebuild_rows(browser);
            true
        }
    }
}

fn apply_read(
    state: &mut AppState,
    request: u64,
    path: &RepoPath,
    result: Result<FileContent, String>,
) -> bool {
    if request == 0 {
        return false;
    }
    for browser in state.file_browsers.values_mut() {
        let Some(index) = browser
            .tabs
            .iter()
            .position(|tab| tab.request == Some(request))
        else {
            continue;
        };
        if browser.tabs[index].path != *path {
            return false;
        }
        browser.tabs[index].request = None;
        let tab = &mut browser.tabs[index];
        return match result {
            Ok(content) => {
                let blame_reset = !matches!(tab.blame, Load::Idle);
                tab.blame = Load::Idle;
                tab.blame_request = None;
                if let Load::Ready(old) = &tab.content
                    && old.as_ref() == &content
                {
                    return blame_reset;
                }
                tab.content = Load::Ready(Arc::new(content));
                true
            }
            Err(text) => {
                if matches!(tab.content, Load::Ready(_)) {
                    return false;
                }
                if matches!(&tab.content, Load::Failed(old) if *old == text) {
                    return false;
                }
                tab.content = Load::Failed(text);
                true
            }
        };
    }
    false
}

pub(super) fn run_effect(ports: &Ports, effect: Effect) -> Msg {
    match effect {
        Effect::ListFiles {
            workspace,
            request,
            snapshot,
        } => {
            let result = ports
                .vcs
                .list_files(&workspace, snapshot)
                .map(|paths| Arc::new(RepoFiles::new(paths)))
                .map_err(super::vcs_error);
            Msg::Files(FilesMsg::Listed { request, result })
        }
        Effect::ReadFile {
            workspace,
            request,
            path,
        } => {
            let result = ports
                .vcs
                .read_file(&workspace, &path)
                .map_err(super::vcs_error);
            Msg::Files(FilesMsg::Read {
                request,
                path,
                result,
            })
        }
        Effect::Blame {
            workspace,
            request,
            path,
            text,
        } => {
            let result = ports
                .vcs
                .blame(&workspace, &path, &text)
                .map_err(super::vcs_error);
            Msg::Files(FilesMsg::Blamed {
                request,
                path,
                result,
            })
        }
        _ => unreachable!("files::run_effect called with another effect"),
    }
}

pub(super) fn retain_browsers(state: &mut AppState) -> bool {
    let active = match &state.route {
        Route::Workspace {
            name,
            tab: Tab::Files,
        } => Some(name.as_str()),
        _ => None,
    };
    let mut active_moved = false;
    let live: BTreeMap<_, _> = state
        .workspaces
        .iter()
        .map(|entry| &entry.workspace)
        .filter(|workspace| !state.recovery.contains(&workspace.name))
        .map(|workspace| (WorkspaceKey::from(workspace), workspace))
        .collect();
    state.file_browsers.retain(|key, browser| {
        let Some(workspace) = live.get(key) else {
            return false;
        };
        if browser.refresh_head(workspace) && active == Some(workspace.name.as_str()) {
            active_moved = true;
        }
        true
    });
    active_moved
}

pub(super) fn background_reads(state: &AppState, snapshotted: bool) -> Vec<Effect> {
    let Route::Workspace {
        name,
        tab: Tab::Files,
    } = &state.route
    else {
        return Vec::new();
    };
    if state.recovery.contains(name) {
        return Vec::new();
    }
    let Some(entry) = state
        .workspaces
        .iter()
        .find(|entry| &entry.workspace.name == name)
    else {
        return Vec::new();
    };
    let workspace = entry.workspace.clone();
    let key = WorkspaceKey::from(&workspace);
    let head = workspace.head.commit.clone();
    let listed = state.file_browsers.get(&key).is_some_and(|browser| {
        matches!(browser.files, Load::Ready(_)) && browser.listed_head.as_ref() == Some(&head)
    });
    let mut effects = Vec::new();
    // A snapshot in this pass can change the tree before the in-memory head does.
    // Listing still has to run; it just must not snapshot a second time.
    let checkout = workspace.checkout_path().is_some();
    if !listed || (snapshotted && checkout) {
        effects.push(Effect::ListFiles {
            workspace: workspace.clone(),
            request: 0,
            snapshot: if snapshotted || !checkout {
                Snapshot::Skip
            } else {
                Snapshot::Refresh
            },
        });
    }
    if checkout
        && let Some(browser) = state.file_browsers.get(&key)
        && let Some(active) = browser.active_file()
    {
        effects.push(Effect::ReadFile {
            workspace,
            request: 0,
            path: active.path.clone(),
        });
    }
    effects
}

pub(super) fn accept_background(state: &mut AppState, msg: FilesMsg) -> Option<Vec<Effect>> {
    match msg {
        FilesMsg::Listed { request: 0, result } => {
            let (workspace, checkout) = active_files_workspace(state)?;
            if state.recovery.contains(&workspace.name) {
                return None;
            }
            let browser = state
                .file_browsers
                .entry(checkout)
                .or_insert_with(|| FileBrowser::new(&workspace));
            if browser.list_request.is_some() {
                return None;
            }
            let Ok(files) = result else {
                return None;
            };
            browser.listed_head = Some(workspace.head.commit.clone());
            if let Load::Ready(old) = &browser.files
                && old.as_ref() == files.as_ref()
            {
                return None;
            }
            browser.files = Load::Ready(files);
            rebuild_rows(browser);
            Some(Vec::new())
        }
        FilesMsg::Read {
            request: 0,
            path,
            result,
        } => {
            let (workspace, checkout) = active_files_workspace(state)?;
            if state.recovery.contains(&workspace.name) {
                return None;
            }
            let browser = state.file_browsers.get_mut(&checkout)?;
            let tab = browser.tabs.iter_mut().find(|tab| tab.path == path)?;
            if tab.request.is_some() {
                return None;
            }
            let Ok(content) = result else {
                return None;
            };
            if let Load::Ready(old) = &tab.content
                && old.as_ref() == &content
            {
                return None;
            }
            tab.content = Load::Ready(Arc::new(content));
            tab.blame = Load::Idle;
            tab.blame_request = None;
            Some(Vec::new())
        }
        _ => None,
    }
}

fn rebuild_rows(browser: &mut FileBrowser) {
    let rows = match &browser.files {
        Load::Ready(files) if browser.filter.trim().is_empty() => files.rows(&browser.expanded),
        Load::Ready(files) => files.search(&browser.filter),
        Load::Idle | Load::Loading | Load::Failed(_) => Vec::new(),
    };
    browser.rows = Arc::new(rows);
}

fn add_ancestors(expanded: &mut BTreeSet<RepoPath>, path: &RepoPath) -> bool {
    let text = path.as_str();
    let mut changed = false;
    for (index, character) in text.char_indices() {
        if character == '/' && index > 0 {
            changed |= expanded.insert(RepoPath::new(&text[..index]));
        }
    }
    changed
}

fn active_workspace(state: &AppState) -> Option<(Workspace, WorkspaceKey)> {
    let Route::Workspace { name, .. } = &state.route else {
        return None;
    };
    let entry = state
        .workspaces
        .iter()
        .find(|entry| &entry.workspace.name == name)?;
    Some((
        entry.workspace.clone(),
        WorkspaceKey::from(&entry.workspace),
    ))
}

fn active_files_workspace(state: &AppState) -> Option<(Workspace, WorkspaceKey)> {
    let Route::Workspace {
        name,
        tab: Tab::Files,
    } = &state.route
    else {
        return None;
    };
    let entry = state
        .workspaces
        .iter()
        .find(|entry| &entry.workspace.name == name)?;
    Some((
        entry.workspace.clone(),
        WorkspaceKey::from(&entry.workspace),
    ))
}

fn active_checkout(state: &AppState) -> Option<WorkspaceKey> {
    active_workspace(state).map(|(_, checkout)| checkout)
}

fn active_browser_mut(state: &mut AppState) -> Option<&mut FileBrowser> {
    let checkout = active_checkout(state)?;
    state.file_browsers.get_mut(&checkout)
}

fn next_file_request(state: &mut AppState) -> u64 {
    state.next_file_request += 1;
    state.next_file_request
}
