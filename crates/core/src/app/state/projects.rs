use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use crate::app::projects::{ProjectOverview, ProjectSlot, project_paths};
use crate::domain::config::{Config, LaunchApp};
use crate::domain::diff::Diff;
use crate::domain::workspace::Repo;

use super::{
    AppState, DiffStats, Effect, Load, Msg, NoticeKind, Ports, Route, WorkspaceEntry, load_repo,
    open_workspace, set_hidden, set_reviewed,
};
use crate::ports::Snapshot;

pub(super) fn run_effect(ports: &Ports, effect: Effect) -> Msg {
    match effect {
        Effect::LoadConfig => Msg::ConfigLoaded(
            ports
                .config
                .load()
                .and_then(|config| {
                    let discovered = ports.config.discover(&config.roots)?;
                    Ok((config, discovered))
                })
                .map_err(|error| error.to_string()),
        ),
        Effect::LoadOverview { path } => {
            let vcs = ports.vcs_for.vcs(&path);
            let result = load_repo(ports, vcs.as_ref(), &path, |_| Vec::new());
            Msg::OverviewLoaded { path, result }
        }
        Effect::LoadOverviewStats {
            path,
            repo,
            workspace,
        } => {
            let vcs = ports.vcs_for.vcs(&path);
            let result = vcs
                .diff(&repo, &workspace, Snapshot::Skip)
                .map_err(|error| error.to_string());
            Msg::OverviewStatsLoaded {
                path,
                workspace: workspace.name,
                result,
            }
        }
        Effect::AddProject(path) => Msg::ConfigWritten(
            ports
                .config
                .add_project(&path)
                .map_err(|error| error.to_string()),
        ),
        Effect::RemoveProject(path) => Msg::ConfigWritten(
            ports
                .config
                .remove_project(&path)
                .map_err(|error| error.to_string()),
        ),
        Effect::OpenWith { app, path } => Msg::OpenWithFinished(
            ports
                .launcher
                .open_with(&app, &path)
                .map_err(|_| format!("No se pudo abrir en {app}")),
        ),
        Effect::SwitchProject { path } => Msg::ProjectSwitchFailed(path),
        _ => unreachable!("not a project effect"),
    }
}

pub(super) fn update(state: &mut AppState, msg: Msg) -> Vec<Effect> {
    match msg {
        Msg::ConfigLoaded(result) => config_loaded(state, result),
        Msg::OverviewLoaded { path, result } => overview_loaded(state, path, result),
        Msg::OverviewStatsLoaded {
            path,
            workspace,
            result,
        } => {
            overview_stats_loaded(state, &path, &workspace, result);
            Vec::new()
        }
        Msg::ForgetProject(path) => forget(state, &path),
        Msg::OpenProjectWorkspace { project, workspace } => open(state, project, workspace),
        Msg::ProjectSwitchFailed(path) => {
            if state
                .pending_open
                .as_ref()
                .is_some_and(|(root, _)| root == &path)
            {
                state.pending_open = None;
                state.set_notice(NoticeKind::ProjectSwitch, "No se pudo abrir el proyecto");
            }
            Vec::new()
        }
        Msg::ConfigWritten(result) => {
            if result.is_err() {
                state.set_notice(
                    NoticeKind::ConfigWrite,
                    "No se pudo guardar la configuración",
                );
            }
            Vec::new()
        }
        Msg::OpenWithFinished(result) => {
            if let Err(text) = result {
                state.set_notice(NoticeKind::OpenWith, &text);
            }
            Vec::new()
        }
        Msg::ToggleProject(path) => {
            toggle(&mut state.folded_projects, path);
            Vec::new()
        }
        Msg::ToggleEmpty(path) => {
            toggle(&mut state.open_empty, path);
            Vec::new()
        }
        Msg::SetProjectReviewed {
            project,
            workspace,
            reviewed,
        } => {
            if is_live(state, resolved_root(state, &project)) {
                return set_reviewed(state, workspace, reviewed, None);
            }
            edit_overview(state, &project, workspace, |entry| {
                if reviewed {
                    entry.review.mark_reviewed(&entry.workspace.head.commit);
                } else {
                    entry.review.unmark_reviewed();
                }
            })
        }
        Msg::SetProjectHidden {
            project,
            workspace,
            hidden,
        } => {
            if is_live(state, resolved_root(state, &project)) {
                return set_hidden(state, workspace, hidden);
            }
            edit_overview(state, &project, workspace, |entry| {
                entry.review.hidden = hidden
            })
        }
        Msg::OpenIn {
            project,
            workspace,
            app,
        } => open_in(state, &project, &workspace, app),
        _ => unreachable!("not a project message"),
    }
}

fn toggle(paths: &mut BTreeSet<PathBuf>, path: PathBuf) {
    if !paths.remove(&path) {
        paths.insert(path);
    }
}

fn config_loaded(
    state: &mut AppState,
    result: Result<(Config, Vec<PathBuf>), String>,
) -> Vec<Effect> {
    if matches!(state.config, Load::Ready(_) | Load::Failed(_)) {
        return Vec::new();
    }
    let (config, discovered) = match result {
        Ok(result) => result,
        Err(error) => {
            state.config = Load::Failed(error);
            state.projects.clear();
            ensure_live_slot(state);
            state.set_notice(
                NoticeKind::ConfigLoad,
                "No se pudo leer la configuración de proyectos",
            );
            return Vec::new();
        }
    };
    sync_slots(state, project_paths(&config, &discovered));
    state.config = Load::Ready(config);
    settings_ready(state)
}

pub(super) fn settings_ready(state: &mut AppState) -> Vec<Effect> {
    let mut effects = seed_legacy(state);
    effects.extend(ensure_live_slot(state));
    effects.extend(read_overviews(state, |overview| {
        matches!(overview, Load::Idle)
    }));
    effects
}

fn seed_legacy(state: &mut AppState) -> Vec<Effect> {
    let Load::Ready(config) = &mut state.config else {
        return Vec::new();
    };
    if config.has_projects_key
        || state.settings_load.ready().is_none()
        || state.settings.projects.is_empty()
    {
        return Vec::new();
    }
    config.projects = state
        .settings
        .projects
        .iter()
        .map(|repo| repo.root.clone())
        .collect();
    config.has_projects_key = true;
    let discovered: Vec<_> = state
        .projects
        .iter()
        .filter(|slot| !slot.declared)
        .map(|slot| slot.path.clone())
        .collect();
    let paths = project_paths(config, &discovered);
    let effects = paths
        .iter()
        .filter(|(_, declared)| *declared)
        .map(|(root, _)| Effect::AddProject(root.clone()))
        .collect();
    sync_slots(state, paths);
    effects
}

fn sync_slots(state: &mut AppState, paths: Vec<(PathBuf, bool)>) {
    let mut old = std::mem::take(&mut state.projects);
    state.projects = paths
        .into_iter()
        .map(|(path, declared)| {
            let overview = old
                .iter()
                .position(|slot| slot.path == path)
                .map_or(Load::Idle, |index| old.swap_remove(index).overview);
            ProjectSlot {
                path,
                declared,
                overview,
            }
        })
        .collect();
}

fn ensure_live_slot(state: &mut AppState) -> Option<Effect> {
    let path = &state.repo.ready()?.root;
    if let Some(slot) = state.projects.iter_mut().find(|slot| &slot.path == path) {
        slot.overview = Load::Idle;
        return None;
    }
    match &mut state.config {
        Load::Ready(config) if config.has_projects_key || !state.settings_load.is_loading() => {
            config.projects.push(path.clone());
            config.has_projects_key = true;
            let position = state
                .projects
                .iter()
                .position(|slot| !slot.declared)
                .unwrap_or(state.projects.len());
            state.projects.insert(
                position,
                ProjectSlot {
                    path: path.clone(),
                    declared: true,
                    overview: Load::Idle,
                },
            );
            Some(Effect::AddProject(path.clone()))
        }
        Load::Failed(_) => {
            state.projects.push(ProjectSlot {
                path: path.clone(),
                declared: false,
                overview: Load::Idle,
            });
            None
        }
        _ => None,
    }
}

pub(super) fn retain_live(state: &mut AppState, next_root: Option<&Path>) {
    let Some(repo) = state
        .repo
        .ready()
        .filter(|repo| Some(repo.root.as_path()) != next_root)
    else {
        return;
    };
    if !matches!(state.config, Load::Ready(_)) {
        state.projects.retain(|slot| slot.path != repo.root);
        return;
    }
    if let Some(slot) = state
        .projects
        .iter_mut()
        .find(|slot| slot.path == repo.root)
    {
        slot.overview = Load::Ready(ProjectOverview {
            repo: repo.clone(),
            workspaces: state.workspaces.clone(),
        });
    }
}

pub(super) fn repo_ready(state: &mut AppState) -> Vec<Effect> {
    let mut effects: Vec<_> = ensure_live_slot(state).into_iter().collect();
    if state
        .pending_open
        .as_ref()
        .is_some_and(|(path, _)| is_live(state, path))
        && let Some((_, name)) = state.pending_open.take()
    {
        if state
            .workspaces
            .iter()
            .any(|entry| entry.workspace.name == name)
        {
            effects.extend(open_workspace(state, name));
        } else {
            state.route = Route::Home;
            state.set_notice(
                NoticeKind::ProjectSwitch,
                "El workspace ya no está disponible",
            );
        }
    }
    effects
}

pub(super) fn reload_overviews(state: &mut AppState) -> Vec<Effect> {
    read_overviews(state, |_| true)
}

fn read_overviews(
    state: &mut AppState,
    read: impl Fn(&Load<ProjectOverview>) -> bool,
) -> Vec<Effect> {
    if state.config.ready().is_none() {
        return Vec::new();
    }
    let live = state.repo.ready().map(|repo| &repo.root);
    state
        .projects
        .iter_mut()
        .filter(|slot| Some(&slot.path) != live && read(&slot.overview))
        .map(|slot| {
            slot.overview = Load::Loading;
            Effect::LoadOverview {
                path: slot.path.clone(),
            }
        })
        .collect()
}

fn overview_loaded(
    state: &mut AppState,
    path: PathBuf,
    result: Result<(Repo, Vec<WorkspaceEntry>), String>,
) -> Vec<Effect> {
    if is_live(state, &path) {
        return Vec::new();
    }
    let Some(slot) = state
        .projects
        .iter_mut()
        .find(|slot| slot.path == path && slot.overview.is_loading())
    else {
        return Vec::new();
    };
    let (repo, mut workspaces) = match result {
        Ok(value) => value,
        Err(error) => {
            slot.overview = Load::Failed(error);
            return Vec::new();
        }
    };
    let review_failed = workspaces.iter().any(|entry| entry.review_error.is_some());
    let effects = workspaces
        .iter_mut()
        .map(|entry| {
            entry.stats = Load::Loading;
            Effect::LoadOverviewStats {
                path: path.clone(),
                repo: repo.clone(),
                workspace: entry.workspace.clone(),
            }
        })
        .collect();
    slot.overview = Load::Ready(ProjectOverview { repo, workspaces });
    if review_failed {
        state.set_notice(NoticeKind::ReviewLoad, "No se pudo cargar la revisión");
    }
    effects
}

fn overview_stats_loaded(
    state: &mut AppState,
    path: &Path,
    workspace: &str,
    result: Result<Diff, String>,
) {
    if is_live(state, path) {
        return;
    }
    let Some(entry) = overview_mut(state, path).and_then(|overview| {
        overview
            .workspaces
            .iter_mut()
            .find(|entry| entry.workspace.name == workspace && entry.stats.is_loading())
    }) else {
        return;
    };
    entry.stats = match result {
        Ok(diff) => {
            entry.workspace.head.commit = diff.range.head.clone();
            Load::Ready(DiffStats::of(&diff))
        }
        Err(error) => Load::Failed(error),
    };
}

fn is_live(state: &AppState, path: &Path) -> bool {
    state.repo.ready().is_some_and(|repo| repo.root == path)
}

fn resolved_root<'a>(state: &'a AppState, path: &'a Path) -> &'a Path {
    state
        .projects
        .iter()
        .find(|slot| slot.path == path)
        .and_then(|slot| slot.overview.ready())
        .map_or(path, |overview| overview.repo.root.as_path())
}

fn open(state: &mut AppState, project: PathBuf, workspace: String) -> Vec<Effect> {
    let root = resolved_root(state, &project);
    if is_live(state, root) {
        return open_workspace(state, workspace);
    }
    if !state.projects.iter().any(|slot| slot.path == project) {
        return Vec::new();
    }
    state.pending_open = Some((root.to_path_buf(), workspace));
    vec![Effect::SwitchProject { path: project }]
}

fn forget(state: &mut AppState, path: &Path) -> Vec<Effect> {
    if is_live(state, path) || state.config.ready().is_none() {
        return Vec::new();
    }
    let Some(index) = state
        .projects
        .iter()
        .position(|slot| slot.path == path && slot.declared)
    else {
        return Vec::new();
    };
    let root = resolved_root(state, path);
    if state
        .pending_open
        .as_ref()
        .is_some_and(|(pending, _)| pending == root)
    {
        state.pending_open = None;
    }
    state.projects.remove(index);
    state.folded_projects.remove(path);
    state.open_empty.remove(path);
    if let Load::Ready(config) = &mut state.config {
        config.projects.retain(|project| project != path);
    }
    vec![Effect::RemoveProject(path.to_path_buf())]
}

fn overview_mut<'a>(state: &'a mut AppState, path: &Path) -> Option<&'a mut ProjectOverview> {
    let slot = state.projects.iter_mut().find(|slot| slot.path == path)?;
    match &mut slot.overview {
        Load::Ready(overview) => Some(overview),
        _ => None,
    }
}

fn edit_overview(
    state: &mut AppState,
    project: &Path,
    workspace: String,
    edit: impl FnOnce(&mut WorkspaceEntry),
) -> Vec<Effect> {
    let Some(overview) = overview_mut(state, project) else {
        return Vec::new();
    };
    let Some(entry) = overview
        .workspaces
        .iter_mut()
        .find(|entry| entry.workspace.name == workspace && entry.review_error.is_none())
    else {
        return Vec::new();
    };
    edit(entry);
    vec![Effect::SaveReview {
        repo: overview.repo.clone(),
        workspace,
        review: entry.review.clone(),
    }]
}

fn open_in(state: &AppState, project: &Path, workspace: &str, app: LaunchApp) -> Vec<Effect> {
    let Some(app) = state.config.ready().and_then(|config| config.app(app)) else {
        return Vec::new();
    };
    let entries = if is_live(state, project) {
        Some(state.workspaces.as_slice())
    } else {
        state
            .projects
            .iter()
            .find(|slot| slot.path == project)
            .and_then(|slot| slot.overview.ready())
            .map(|overview| overview.workspaces.as_slice())
    };
    entries
        .into_iter()
        .flatten()
        .find(|entry| entry.workspace.name == workspace)
        .map(|entry| Effect::OpenWith {
            app: app.to_owned(),
            path: entry.workspace.path.clone(),
        })
        .into_iter()
        .collect()
}
