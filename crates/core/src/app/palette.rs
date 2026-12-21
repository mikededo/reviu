use std::path::PathBuf;

use serde::Serialize;

use crate::app::shortcuts::{self, Surface};
use crate::app::state::{
    AppState, DiffLayout, GuideLoad, Route, Tab, ThemeChoice, workspace_visible,
};
use crate::app::view::project_workspaces;
use crate::domain::review::ReviewStatus;
use crate::domain::workspace::RepoPath;

const MAX_ITEMS: usize = 50;

/// File titles lowered once per accepted diff, so a keystroke only scores them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PaletteFile {
    pub index: usize,
    pub title: String,
    pub detail: String,
    pub folded: String,
    pub path: String,
}

pub(crate) fn prepare_files(diff: &crate::domain::diff::Diff) -> Vec<PaletteFile> {
    diff.files
        .iter()
        .enumerate()
        .map(|(index, file)| {
            let path = file.path.as_str();
            let (detail, title) = match path.rsplit_once('/') {
                Some((directory, name)) => (directory.to_string(), name.to_string()),
                None => (String::new(), path.to_string()),
            };
            let folded = title.to_lowercase();
            PaletteFile {
                index,
                title,
                detail,
                folded,
                path: path.to_string(),
            }
        })
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PaletteGroup {
    Workspaces,
    Files,
    Guide,
    Actions,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Command {
    OpenWorkspace(String),
    OpenProjectWorkspace {
        project: PathBuf,
        workspace: String,
    },
    JumpToFile(usize),
    GoHome,
    Reload,
    SetTab(Tab),
    SetLayout(DiffLayout),
    SetWrapCode(bool),
    UpdateGuide,
    SetTheme(ThemeChoice),
    ToggleReviewed,
    SendFeedback,
    MarkSelectedSeen,
    ShowHidden(bool),
    OpenGuideStop {
        workspace: String,
        stop: String,
    },
    Shortcut {
        surface: Surface,
        action: &'static str,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PaletteIcon {
    File,
    Workspace(ReviewStatus),
    Guide,
    Folder,
    Refresh,
    Code,
    Split,
    Unified,
    Wrap,
    Sun,
    Moon,
    CheckCircle,
    Eye,
    Arrow,
}

impl PaletteIcon {
    pub fn name(self) -> &'static str {
        match self {
            Self::File => "file",
            Self::Workspace(ReviewStatus::Unreviewed) => "workspace_new",
            Self::Workspace(ReviewStatus::NewChanges) => "workspace_changed",
            Self::Workspace(ReviewStatus::FeedbackSent) => "workspace_sent",
            Self::Workspace(ReviewStatus::Reviewed) => "workspace_done",
            Self::Guide => "guide",
            Self::Folder => "folder",
            Self::Refresh => "refresh",
            Self::Code => "code",
            Self::Split => "split",
            Self::Unified => "unified",
            Self::Wrap => "wrap",
            Self::Sun => "sun",
            Self::Moon => "moon",
            Self::CheckCircle => "check_circle",
            Self::Eye => "eye",
            Self::Arrow => "arrow",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PaletteItem {
    pub icon: PaletteIcon,
    pub group: PaletteGroup,
    pub title: String,
    pub detail: String,
    pub key: Option<&'static str>,
    pub command: Command,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PaletteState {
    pub query: String,
    pub selected: usize,
    pub items: Vec<PaletteItem>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PaletteKey {
    File(RepoPath),
    Command(Command),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum PaletteMsg {
    Open,
    Close,
    Query(String),
    Move(i32),
    Confirm,
}

pub fn items(state: &AppState, query: &str) -> Vec<PaletteItem> {
    capped(state, ranked(state, query), None)
}

pub(crate) fn items_keeping(state: &AppState, query: &str, keep: &PaletteKey) -> Vec<PaletteItem> {
    capped(state, ranked(state, query), Some(keep))
}

pub(crate) fn item_key(state: &AppState, item: &PaletteItem) -> Option<PaletteKey> {
    match &item.command {
        Command::JumpToFile(index) => {
            let diff = state.open.as_ref()?.diff.ready()?;
            diff.files
                .get(*index)
                .map(|file| PaletteKey::File(file.path.clone()))
        }
        command => Some(PaletteKey::Command(command.clone())),
    }
}

fn capped(
    state: &AppState,
    mut ranked: Vec<PaletteItem>,
    keep: Option<&PaletteKey>,
) -> Vec<PaletteItem> {
    if ranked.len() <= MAX_ITEMS {
        return ranked;
    }
    if let Some(key) = keep
        && let Some(index) = ranked
            .iter()
            .position(|item| item_key(state, item).as_ref() == Some(key))
        && index >= MAX_ITEMS
    {
        let selected = ranked.remove(index);
        ranked.truncate(MAX_ITEMS - 1);
        ranked.push(selected);
        return ranked;
    }
    ranked.truncate(MAX_ITEMS);
    ranked
}

fn ranked(state: &AppState, query: &str) -> Vec<PaletteItem> {
    let (filter, rest) = parse_query(query);
    let needle = rest.to_lowercase();
    let want_files = match filter {
        Filter::Only(PaletteGroup::Files) => true,
        Filter::Bare => !needle.is_empty(),
        Filter::Only(_) => false,
    };
    let candidates = candidates(state);
    if needle.is_empty() {
        let mut items: Vec<PaletteItem> = candidates
            .into_iter()
            .filter(|item| match filter {
                Filter::Bare => item.group != PaletteGroup::Files,
                Filter::Only(group) => item.group == group,
            })
            .collect();
        if want_files {
            items.extend(file_items(state).into_iter().map(|(_, item)| item));
        }
        return items;
    }
    let mut scored: Vec<((usize, usize), PaletteItem)> = Vec::new();
    for item in candidates {
        if let Filter::Only(group) = filter
            && item.group != group
        {
            continue;
        }
        if let Some(score) = match_title(&item.title, &needle) {
            scored.push((score, item));
        }
    }
    if want_files {
        for (folded, item) in file_items(state) {
            if let Some(score) = match_folded(&folded, &needle) {
                scored.push((score, item));
            }
        }
    }
    scored.sort_by_key(|(score, _)| *score);
    scored.into_iter().map(|(_, item)| item).collect()
}

fn file_items(state: &AppState) -> Vec<(String, PaletteItem)> {
    let prepared = {
        let Some(open) = state.open.as_ref() else {
            return Vec::new();
        };
        if open.palette_files.is_empty() {
            open.diff
                .ready()
                .map(|diff| prepare_files(diff))
                .unwrap_or_default()
        } else {
            open.palette_files.clone()
        }
    };
    prepared
        .into_iter()
        .filter(|file| !state.settings.hides_file(&file.path))
        .map(|file| {
            (
                file.folded.clone(),
                PaletteItem {
                    group: PaletteGroup::Files,
                    icon: PaletteIcon::File,
                    title: file.title.clone(),
                    detail: file.detail.clone(),
                    key: None,
                    command: Command::JumpToFile(file.index),
                },
            )
        })
        .collect()
}

enum Filter {
    Bare,
    Only(PaletteGroup),
}

fn parse_query(query: &str) -> (Filter, &str) {
    if let Some(rest) = query.strip_prefix('>') {
        (Filter::Only(PaletteGroup::Actions), rest.trim())
    } else if let Some(rest) = query.strip_prefix('@') {
        (Filter::Only(PaletteGroup::Files), rest.trim())
    } else {
        (Filter::Bare, query.trim())
    }
}

fn candidates(state: &AppState) -> Vec<PaletteItem> {
    let mut items = Vec::new();
    for project in project_workspaces(state) {
        for entry in project
            .entries
            .iter()
            .filter(|entry| workspace_visible(state, project.root, entry))
        {
            let name = entry.workspace.name.clone();
            let review_status = entry.review.status(&entry.workspace.head.commit);
            let status = status_label(review_status);
            let (detail, command) = if project.live {
                (status.to_string(), Command::OpenWorkspace(name.clone()))
            } else {
                (
                    format!("{status} · {}", project.name),
                    Command::OpenProjectWorkspace {
                        project: project.root.to_path_buf(),
                        workspace: name.clone(),
                    },
                )
            };
            items.push(PaletteItem {
                group: PaletteGroup::Workspaces,
                icon: PaletteIcon::Workspace(review_status),
                title: name,
                detail,
                key: None,
                command,
            });
        }
    }
    if let Some(open) = state.open.as_ref()
        && let GuideLoad::Ready(resolved) = &open.guide_load
    {
        for stop in &resolved.guide.guide.stops {
            items.push(PaletteItem {
                group: PaletteGroup::Guide,
                icon: PaletteIcon::Guide,
                title: stop.title.clone(),
                detail: stop.area.clone(),
                key: None,
                command: Command::OpenGuideStop {
                    workspace: open.name.clone(),
                    stop: stop.id.clone(),
                },
            });
        }
    }
    items.push(action(Command::GoHome, "Ir a Inicio"));
    items.push(action(Command::Reload, "Recargar"));
    if let Route::Workspace { tab, .. } = &state.route {
        for other in [Tab::Code, Tab::Guide, Tab::Files] {
            if other == *tab {
                continue;
            }
            let title = match other {
                Tab::Code => "Ir a Cambios",
                Tab::Guide => "Ir a Guía",
                Tab::Files => "Ir a Código",
            };
            let name = match other {
                Tab::Code => "tab_code",
                Tab::Guide => "tab_guide",
                Tab::Files => "tab_files",
            };
            items.push(
                action(Command::SetTab(other), title)
                    .with_key(shortcuts::hint(Surface::Workspace, name)),
            );
        }
        items.push(action(Command::SendFeedback, "Enviar feedback"));
        if let Some(open) = &state.open
            && super::state::guide::stale_guide(open).is_some()
            && super::state::guide_view_request(state, &open.name).is_none()
        {
            items.push(action(Command::UpdateGuide, "Actualizar guía"));
        }
    }
    let (other_layout, layout_title) = match state.settings.layout {
        DiffLayout::Unified => (DiffLayout::Split, "Vista: Dividido"),
        DiffLayout::Split => (DiffLayout::Unified, "Vista: Unificado"),
    };
    let layout_key = shortcuts::available(state, Surface::Code, "toggle_layout")
        .then(|| shortcuts::hint(Surface::Code, "toggle_layout"))
        .flatten();
    items.push(action(Command::SetLayout(other_layout), layout_title).with_key(layout_key));
    let wrap = state.settings.wrap_code;
    let wrap_title = if wrap {
        "No ajustar las líneas largas"
    } else {
        "Ajustar las líneas largas"
    };
    items.push(action(Command::SetWrapCode(!wrap), wrap_title));
    for theme in [ThemeChoice::System, ThemeChoice::Dark, ThemeChoice::Light] {
        if theme != state.settings.theme {
            items.push(action(
                Command::SetTheme(theme),
                format!("Cambiar tema: {}", theme_label(theme)),
            ));
        }
    }
    if let Some((_, _, reviewed)) = super::state::open_reviewed(state) {
        let title = if reviewed {
            "Quitar la marca de revisada"
        } else {
            "Marcar la tarea como revisada"
        };
        items.push(action(Command::ToggleReviewed, title));
    }
    if state
        .open
        .as_ref()
        .is_some_and(|open| !open.selected.is_empty())
        && open_review_available(state)
    {
        items.push(action(
            Command::MarkSelectedSeen,
            "Marcar seleccionados como vistos",
        ));
    }
    if state.workspaces.iter().any(|entry| entry.review.hidden) {
        let title = if state.show_hidden {
            "Dejar de mostrar los workspaces ocultos"
        } else {
            "Mostrar workspaces ocultos"
        };
        items.push(action(Command::ShowHidden(!state.show_hidden), title));
    }
    for binding in shortcut_bindings(state).filter(|binding| binding.action != "toggle_layout") {
        items.push(
            action(
                Command::Shortcut {
                    surface: binding.surface,
                    action: binding.action,
                },
                binding.title,
            )
            .with_key(Some(binding.hint)),
        );
    }
    items
}

fn shortcut_bindings(state: &AppState) -> impl Iterator<Item = &'static shortcuts::Binding> {
    let tab = match state.route {
        Route::Workspace { tab, .. } => Some(tab),
        Route::Home => None,
    };
    tab.into_iter()
        .flat_map(shortcuts::bindings)
        .filter(|binding| {
            !binding.action.starts_with("tab_")
                && shortcuts::available(state, binding.surface, binding.action)
        })
}

pub(super) fn shortcut_actions(state: &AppState) -> impl Iterator<Item = (Surface, &'static str)> {
    shortcut_bindings(state).map(|binding| (binding.surface, binding.action))
}

fn action(command: Command, title: impl Into<String>) -> PaletteItem {
    let icon = match command {
        Command::GoHome => PaletteIcon::Folder,
        Command::Reload => PaletteIcon::Refresh,
        Command::SetTab(Tab::Guide) | Command::UpdateGuide => PaletteIcon::Guide,
        Command::SetTab(_) => PaletteIcon::Code,
        Command::SetLayout(DiffLayout::Split) => PaletteIcon::Split,
        Command::SetLayout(DiffLayout::Unified) => PaletteIcon::Unified,
        Command::SetWrapCode(_) => PaletteIcon::Wrap,
        Command::SetTheme(ThemeChoice::Light) => PaletteIcon::Sun,
        Command::SetTheme(_) => PaletteIcon::Moon,
        Command::ToggleReviewed => PaletteIcon::CheckCircle,
        Command::MarkSelectedSeen | Command::ShowHidden(_) => PaletteIcon::Eye,
        _ => PaletteIcon::Arrow,
    };
    PaletteItem {
        icon,
        group: PaletteGroup::Actions,
        title: title.into(),
        detail: String::new(),
        key: None,
        command,
    }
}

impl PaletteItem {
    fn with_key(mut self, key: Option<&'static str>) -> Self {
        self.key = key;
        self
    }
}

fn open_review_available(state: &AppState) -> bool {
    let Some(open) = state.open.as_ref() else {
        return false;
    };
    state
        .workspaces
        .iter()
        .find(|entry| entry.workspace.name == open.name)
        .is_some_and(|entry| entry.review_error.is_none())
}

fn status_label(status: ReviewStatus) -> &'static str {
    match status {
        ReviewStatus::Unreviewed => "Sin revisar",
        ReviewStatus::NewChanges => "Nuevos cambios",
        ReviewStatus::FeedbackSent => "Feedback enviado",
        ReviewStatus::Reviewed => "Revisada",
    }
}

fn theme_label(theme: ThemeChoice) -> &'static str {
    match theme {
        ThemeChoice::System => "Sistema",
        ThemeChoice::Dark => "Oscuro",
        ThemeChoice::Light => "Claro",
    }
}

fn match_title(title: &str, needle: &str) -> Option<(usize, usize)> {
    match_folded(&title.to_lowercase(), needle)
}

fn match_folded(folded: &str, needle: &str) -> Option<(usize, usize)> {
    let title: Vec<char> = folded.chars().collect();
    let needle: Vec<char> = needle.chars().collect();
    let first = *needle.first()?;
    let mut best: Option<(usize, usize)> = None;
    for start in 0..title.len() {
        if title[start] != first {
            continue;
        }
        let mut matched = start;
        let mut complete = true;
        for &wanted in &needle[1..] {
            let Some(offset) = title[matched + 1..]
                .iter()
                .position(|&character| character == wanted)
            else {
                complete = false;
                break;
            };
            matched += 1 + offset;
        }
        if !complete {
            continue;
        }
        let score = (matched - start, start);
        if best.is_none_or(|current| score < current) {
            best = Some(score);
        }
    }
    best
}
