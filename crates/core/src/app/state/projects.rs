use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use crate::app::projects::{ProjectOverview, ProjectSlot, project_paths};
use crate::domain::config::{Config, LaunchApp};
use crate::domain::diff::Diff;
use crate::domain::workspace::{
    CommitId, RefsVersion, Repo, Workspace, WorkspaceBookmarks, WorkspaceLayout, WorkspaceParent,
};

use super::{
    AppState, Comparison, DiffStats, Effect, Load, Msg, NoticeKind, Ports, Route, WorkspaceEntry,
    checkout, initial_comparison, level_comparison, load_repo, open_workspace_with_comparison,
    select_shown_comparison, set_hidden, set_reviewed,
};
use crate::ports::Snapshot;

type ListedHeads = BTreeMap<String, (PathBuf, CommitId)>;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct ParentReads {
    next_request: u64,
    pub(super) pending_open: Option<u64>,
    open_graph: Option<u64>,
    live: LiveParentReads,
    live_in_flight: BTreeMap<PathBuf, u64>,
    overview_in_flight: BTreeMap<PathBuf, u64>,
    previous: BTreeMap<PathBuf, WorkspaceLayout>,
    stats: BTreeMap<PathBuf, ParentStats>,
    levels: LevelStats,
}

/// A bookmark level's `(base, head)` commits.
type LevelPair = (CommitId, CommitId);

/// The diffs of bookmark levels by project root, kept per fixed pair of
/// commits. `version` moves whenever a pair is dropped or a read settles, so
/// whoever shows them compares one number instead of every pair.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct LevelStats {
    roots: BTreeMap<PathBuf, BTreeMap<LevelPair, LevelStat>>,
    version: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct LevelStat {
    request: u64,
    load: Load<DiffStats>,
}

impl LevelStats {
    fn get(&self, root: &Path, pair: &LevelPair) -> Option<&LevelStat> {
        self.roots.get(root)?.get(pair)
    }

    /// A pair with no read yet, or whose last read failed, so a later layout,
    /// unfold or reload tries it again.
    fn needs_read(&self, root: &Path, pair: &LevelPair) -> bool {
        self.get(root, pair)
            .is_none_or(|stat| matches!(stat.load, Load::Failed(_)))
    }

    fn start(&mut self, root: &Path, pair: LevelPair, request: u64) {
        let load = Load::Loading;
        self.roots
            .entry(root.to_owned())
            .or_default()
            .insert(pair, LevelStat { request, load });
    }

    /// Records a reply if its pair is still kept and it is the pair's latest
    /// read: a reply for a dropped or forgotten pair changes nothing.
    fn settle(
        &mut self,
        root: &Path,
        pair: &LevelPair,
        request: u64,
        result: Result<DiffStats, String>,
    ) {
        let Some(stat) = self
            .roots
            .get_mut(root)
            .and_then(|stats| stats.get_mut(pair))
            .filter(|stat| stat.request == request && stat.load.is_loading())
        else {
            return;
        };
        stat.load = match result {
            Ok(stats) => Load::Ready(stats),
            Err(error) => Load::Failed(error),
        };
        self.version += 1;
    }

    fn retain(&mut self, root: &Path, keep: impl Fn(&LevelPair) -> bool) {
        let Some(stats) = self.roots.get_mut(root) else {
            return;
        };
        let before = stats.len();
        stats.retain(|pair, _| keep(pair));
        if stats.len() != before {
            self.version += 1;
        }
    }

    fn forget(&mut self, root: &Path) {
        if self.roots.remove(root).is_some() {
            self.version += 1;
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct LiveParentReads {
    requested: Option<ListedHeads>,
    queued: Option<ListedHeads>,
    forced: bool,
    applied_poll: u64,
    /// The refs of the last live layout applied, which a pass's own refs
    /// version is compared with.
    refs: Option<RefsVersion>,
}

impl ParentReads {
    fn new_request(&mut self, repo: &Repo) -> (u64, Effect) {
        self.next_request += 1;
        let request = self.next_request;
        let effect = Effect::LoadParents {
            path: repo.root.clone(),
            repo: repo.clone(),
            request,
        };
        (request, effect)
    }

    /// Whether the open project's branches have been read since it opened.
    pub(super) fn live_refs_known(&self) -> bool {
        self.live.refs.is_some()
    }

    fn request_overview(&mut self, repo: &Repo) -> Effect {
        let (request, effect) = self.new_request(repo);
        self.overview_in_flight.insert(repo.root.clone(), request);
        effect
    }

    fn request_pending_open(&mut self, repo: &Repo, heads: ListedHeads) -> Effect {
        let (request, effect) = self.new_request(repo);
        self.pending_open = Some(request);
        self.open_graph = Some(request);
        if self.live_in_flight.contains_key(&repo.root) {
            self.live.queued = Some(heads);
        } else {
            self.live.requested = Some(heads);
            self.live.queued = None;
        }
        effect
    }

    fn force_live(&mut self, repo: &Repo, heads: ListedHeads) -> Option<Effect> {
        self.live.queued = Some(heads);
        self.live.forced = true;
        self.request_live(repo)
    }

    fn request_live(&mut self, repo: &Repo) -> Option<Effect> {
        if self.live_in_flight.contains_key(&repo.root) {
            return None;
        }
        self.live.requested = Some(self.live.queued.take()?);
        self.live.forced = false;
        let (request, effect) = self.new_request(repo);
        self.live_in_flight.insert(repo.root.clone(), request);
        Some(effect)
    }

    /// A reload replaces the open's read with one for the new listing. If the
    /// reload never lists, the next poll must read again, so the open's heads
    /// stop counting as requested.
    pub(super) fn supersede_open(&mut self) {
        self.pending_open = None;
        if self.open_graph.take().is_some() {
            self.live.requested = None;
        }
    }

    pub(super) fn restart(&mut self) {
        // The version keeps moving, so nothing compared with an older one matches.
        let levels = LevelStats {
            version: self.levels.version + 1,
            ..LevelStats::default()
        };
        *self = Self {
            next_request: self.next_request,
            live_in_flight: std::mem::take(&mut self.live_in_flight),
            levels,
            ..Self::default()
        };
    }
}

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
            let result =
                load_repo(ports, vcs.as_ref(), &path, |_| Vec::new()).map_err(super::vcs_error);
            Msg::OverviewLoaded { path, result }
        }
        Effect::LoadParents {
            path,
            repo,
            request,
        } => Msg::ParentsLoaded {
            request,
            result: ports
                .vcs_for
                .vcs(&path)
                .workspace_layout(&repo)
                .map_err(|error| error.to_string()),
            root: path,
        },
        Effect::LoadParentStats {
            repo,
            workspace,
            base,
            request,
        } => Msg::ParentStatsLoaded {
            result: ports
                .vcs_for
                .vcs(&repo.root)
                .compare(&repo, &workspace, &base, None, Snapshot::Skip)
                .map(|diff| DiffStats::of(&diff))
                .map_err(|error| error.to_string()),
            root: repo.root,
            workspace: workspace.name,
            request,
        },
        Effect::LoadLevelStats {
            repo,
            workspace,
            base,
            head,
            request,
        } => Msg::LevelStatsLoaded {
            result: ports
                .vcs_for
                .vcs(&repo.root)
                .compare(&repo, &workspace, &base, Some(&head), Snapshot::Skip)
                .map(|diff| DiffStats::of(&diff))
                .map_err(|error| error.to_string()),
            root: repo.root,
            base,
            head,
            request,
        },
        Effect::LoadOverviewStats {
            path,
            request,
            repo,
            workspace,
        } => {
            let vcs = ports.vcs_for.vcs(&path);
            let result = vcs
                .diff(&repo, &workspace, Snapshot::Skip)
                .map_err(|error| error.to_string());
            Msg::OverviewStatsLoaded {
                path,
                request,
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
        Effect::SeedProjects(paths) => Msg::ProjectsSeeded(
            ports
                .config
                .seed_projects(&paths)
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
            request,
            workspace,
            result,
        } => {
            let selection = super::selected_palette(state);
            if overview_stats_loaded(state, &path, &workspace, request, result) {
                super::refresh_palette_preserving(state, selection);
            }
            Vec::new()
        }
        Msg::ParentsLoaded {
            root,
            request,
            result,
        } => parents_loaded(state, &root, request, result),
        Msg::ParentStatsLoaded {
            root,
            workspace,
            request,
            result,
        } => {
            if let Some(stat) = state
                .parent_reads
                .stats
                .get_mut(&root)
                .and_then(|stats| stats.get_mut(&workspace))
                && stat.request == request
                && stat.load.is_loading()
            {
                match result {
                    Ok(stats) => stat.settle(stats),
                    Err(error) => stat.fail(error),
                }
            }
            Vec::new()
        }
        Msg::ForgetProject(path) => forget(state, &path),
        Msg::OpenProjectWorkspace { project, workspace } => open(state, project, workspace, None),
        Msg::RefsVersionLoaded { root, version } => {
            refs_polled(state, &root, version).unwrap_or_default()
        }
        Msg::ToggleLevels { project, workspace } => {
            toggle(&mut state.open_levels, (project.clone(), workspace));
            read_levels(state, &project)
        }
        Msg::LevelStatsLoaded {
            root,
            base,
            head,
            request,
            result,
        } => {
            state
                .parent_reads
                .levels
                .settle(&root, &(base, head), request, result);
            Vec::new()
        }
        Msg::ProjectSwitchFailed(path) => {
            if state
                .pending_open
                .as_ref()
                .is_some_and(|(root, _)| root == &path)
            {
                state.clear_pending_open();
                state.set_notice(NoticeKind::ProjectSwitch, "No se pudo abrir el proyecto");
            }
            Vec::new()
        }
        Msg::ConfigWritten(result) => {
            if result.is_err() {
                config_write_failed(state);
            }
            Vec::new()
        }
        Msg::ProjectsSeeded(result) => projects_seeded(state, result),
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
        Msg::ToggleStack { project, workspace } => {
            toggle(&mut state.open_stacks, (project, workspace));
            Vec::new()
        }
        Msg::ToggleProjectReviewed { project, workspace } => {
            if is_live(state, &project) {
                let Some(entry) = state
                    .workspaces
                    .iter()
                    .find(|entry| entry.workspace.name == workspace)
                else {
                    return Vec::new();
                };
                let reviewed = !is_reviewed(entry);
                return set_reviewed(state, workspace, reviewed, None);
            }
            edit_overview(state, &project, workspace, |entry| {
                if is_reviewed(entry) {
                    entry.review.unmark_reviewed();
                } else {
                    entry.review.mark_reviewed(&entry.workspace.head.commit);
                }
            })
        }
        Msg::ToggleProjectHidden { project, workspace } => {
            if is_live(state, &project) {
                let Some(entry) = state
                    .workspaces
                    .iter()
                    .find(|entry| entry.workspace.name == workspace)
                else {
                    return Vec::new();
                };
                let hidden = !entry.review.hidden;
                return set_hidden(state, workspace, hidden);
            }
            edit_overview(state, &project, workspace, |entry| {
                entry.review.hidden = !entry.review.hidden;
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

fn toggle<T: Ord>(paths: &mut BTreeSet<T>, path: T) {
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
            clear_unlisted_open(state);
            ensure_live_slot(state);
            state.set_notice(
                NoticeKind::ConfigLoad,
                "No se pudo leer la configuración de proyectos",
            );
            return Vec::new();
        }
    };
    sync_slots(state, project_paths(&config, &discovered));
    clear_unlisted_open(state);
    state.config = Load::Ready(config);
    settings_ready(state)
}

fn clear_unlisted_open(state: &mut AppState) {
    if let Some((root, _)) = &state.pending_open
        && !is_live(state, root)
        && slot_index(state, root).is_none()
    {
        state.clear_pending_open();
    }
}

pub(super) fn settings_ready(state: &mut AppState) -> Vec<Effect> {
    let mut effects = seed_legacy(state);
    ensure_live_slot(state);
    effects.extend(read_overviews(state, |overview| {
        matches!(overview, Load::Idle)
    }));
    effects.extend(finish_config_resolution(state));
    effects
}

fn seed_legacy(state: &mut AppState) -> Vec<Effect> {
    let Some(config) = state.config.ready() else {
        return Vec::new();
    };
    if config.has_projects_key
        || !matches!(state.project_seed, Load::Idle)
        || state.settings_load.ready().is_none()
        || state.settings.projects.is_empty()
    {
        return Vec::new();
    }
    let mut seen = BTreeSet::new();
    let roots = state
        .settings
        .projects
        .iter()
        .filter(|repo| seen.insert(&repo.root))
        .map(|repo| repo.root.clone())
        .collect();
    state.project_seed = Load::Loading;
    vec![Effect::SeedProjects(roots)]
}

impl AppState {
    /// Legacy projects from settings are still being written to the config,
    /// which is read again afterwards: its current project list is not final.
    pub(crate) fn seeding_projects(&self) -> bool {
        let legacy = self
            .config
            .ready()
            .is_some_and(|config| !config.has_projects_key)
            && self.settings_load.ready().is_some()
            && !self.settings.projects.is_empty();
        legacy && matches!(self.project_seed, Load::Idle | Load::Loading)
    }
}

fn projects_seeded(state: &mut AppState, result: Result<bool, String>) -> Vec<Effect> {
    if !state.project_seed.is_loading() {
        return Vec::new();
    }
    let seeded = match result {
        Ok(seeded) => seeded,
        Err(error) => {
            state.project_seed = Load::Failed(error);
            config_write_failed(state);
            return Vec::new();
        }
    };
    state.project_seed = Load::Ready(());
    state.config = Load::Loading;
    state.verify_legacy_seed = !seeded;
    let mut effects = if seeded {
        clear_legacy_projects(state)
    } else {
        Vec::new()
    };
    effects.push(Effect::LoadConfig);
    effects
}

fn clear_legacy_projects(state: &mut AppState) -> Vec<Effect> {
    state.settings.projects.clear();
    super::save_settings_if_loaded(state)
}

fn finish_config_resolution(state: &mut AppState) -> Vec<Effect> {
    let Some(config) = state.config.ready() else {
        return Vec::new();
    };
    let resolving = state.projects.iter().any(|slot| {
        slot.declared
            && !state.project_roots.contains_key(&slot.path)
            && matches!(slot.overview, Load::Idle | Load::Loading)
    });
    let mut effects = Vec::new();
    if state.verify_legacy_seed {
        let resolved: BTreeSet<&Path> = config
            .projects
            .iter()
            .map(|listed| state.project_roots.get(listed).unwrap_or(listed).as_path())
            .collect();
        let confirmed = config.has_projects_key
            && state.settings.projects.iter().all(|legacy| {
                resolved.contains(
                    state
                        .project_roots
                        .get(&legacy.root)
                        .unwrap_or(&legacy.root)
                        .as_path(),
                )
            });
        if confirmed {
            state.verify_legacy_seed = false;
            effects.extend(clear_legacy_projects(state));
        } else if !resolving {
            // Later additions are optimistic and cannot confirm the seed.
            state.verify_legacy_seed = false;
        }
    }
    if !resolving {
        effects.extend(persist_unlisted_projects(state));
    }
    effects
}

fn config_write_failed(state: &mut AppState) {
    state.set_notice(
        NoticeKind::ConfigWrite,
        "No se pudo guardar la configuración",
    );
}

fn sync_slots(state: &mut AppState, paths: Vec<(PathBuf, bool)>) {
    let mut old = std::mem::take(&mut state.projects);
    let mut seen = BTreeSet::new();
    let roots = &state.project_roots;
    state.projects = paths
        .into_iter()
        .filter_map(|(path, declared)| {
            let root = roots.get(&path).unwrap_or(&path);
            if !seen.insert(root.clone()) {
                return None;
            }
            let overview = old
                .iter()
                .position(|slot| roots.get(&slot.path).unwrap_or(&slot.path) == root)
                .map_or(Load::Idle, |index| old.swap_remove(index).overview);
            Some(ProjectSlot {
                path,
                declared,
                overview,
            })
        })
        .collect();
}

fn ensure_live_slot(state: &mut AppState) {
    let Some(root) = state.repo.ready().map(|repo| repo.root.clone()) else {
        return;
    };
    if let Some(index) = slot_index(state, &root) {
        let path = state.projects[index].path.clone();
        state.project_roots.insert(path, root);
        state.projects[index].overview = Load::Idle;
        return;
    }
    match &state.config {
        Load::Ready(config)
            if config.has_projects_key
                || (!state.settings_load.is_loading() && state.settings.projects.is_empty()) =>
        {
            state.deferred_project_adds.push(root.clone());
            state.project_roots.insert(root.clone(), root.clone());
        }
        Load::Failed(_) => {}
        _ => return,
    }
    let position = state
        .projects
        .iter()
        .position(|slot| !slot.declared && !state.deferred_project_adds.contains(&slot.path))
        .unwrap_or(state.projects.len());
    state.projects.insert(
        position,
        ProjectSlot {
            path: root,
            declared: false,
            overview: Load::Idle,
        },
    );
}

fn persist_unlisted_projects(state: &mut AppState) -> Vec<Effect> {
    std::mem::take(&mut state.deferred_project_adds)
        .into_iter()
        .filter_map(|root| {
            let index = slot_index(state, &root)?;
            if state.projects[index].declared || state.projects[index].path != root {
                return None;
            }
            let Load::Ready(config) = &mut state.config else {
                return None;
            };
            config.projects.push(root.clone());
            config.has_projects_key = true;
            let mut slot = state.projects.remove(index);
            slot.declared = true;
            let position = state
                .projects
                .iter()
                .position(|slot| !slot.declared)
                .unwrap_or(state.projects.len());
            state.projects.insert(position, slot);
            Some(Effect::AddProject(root))
        })
        .collect()
}

pub(super) fn retain_live(state: &mut AppState, next_root: Option<&Path>) -> Vec<Effect> {
    let Some(repo) = state
        .repo
        .ready()
        .filter(|repo| Some(repo.root.as_path()) != next_root)
        .cloned()
    else {
        return Vec::new();
    };
    let root = repo.root.clone();
    if state
        .pending_open
        .as_ref()
        .is_some_and(|(pending, _)| pending == &root)
    {
        state.clear_pending_open();
    }
    state.parent_reads.live = LiveParentReads::default();
    let Some(index) = slot_index(state, &root) else {
        state.parent_reads.stats.remove(&root);
        return Vec::new();
    };
    if matches!(state.config, Load::Failed(_)) {
        state.projects.remove(index);
        state.parent_reads.stats.remove(&root);
        state.parent_reads.levels.forget(&root);
        return Vec::new();
    }
    state.next_stats += 1;
    let mut overview = ProjectOverview {
        repo,
        stats_request: state.next_stats,
        workspaces: state.workspaces.clone(),
        parents: state.parents.clone(),
        bookmarks: state.bookmarks.clone(),
    };
    for entry in &mut overview.workspaces {
        for thread in &mut entry.threads {
            thread.working = false;
        }
        // A pending read means the listed head moved past these stats; the
        // overview reads them again rather than showing the old count.
        if state.stats_requests.contains_key(&entry.workspace.name) {
            entry.stats = Load::Idle;
        }
    }
    let mut effects = request_overview_stats(&mut overview);
    let stats = state.parent_reads.stats.entry(root).or_default();
    effects.extend(request_parent_stats(
        &mut state.next_stats,
        stats,
        &overview.repo,
        &overview.workspaces,
        &overview.parents,
        |_, load| load.is_none_or(Load::is_loading),
    ));
    state.projects[index].overview = Load::Ready(overview);
    effects
}

pub(super) fn repo_ready(state: &mut AppState) -> Vec<Effect> {
    ensure_live_slot(state);
    finish_config_resolution(state)
}

fn workspace_is_available(state: &AppState, name: &str) -> bool {
    !state.recovery.contains(name)
        && state
            .workspaces
            .iter()
            .any(|entry| entry.workspace.name == name)
}

fn pending_workspace_gone(state: &mut AppState) {
    state.route = Route::Home;
    state.set_notice(
        NoticeKind::ProjectSwitch,
        "El workspace ya no está disponible",
    );
}

fn finish_pending_open(state: &mut AppState, name: String, comparison: Comparison) -> Vec<Effect> {
    if let Some(effects) = checkout::parents_ready(state, &name, &comparison) {
        state.clear_pending_open();
        return effects;
    }
    state.finish_pending_open(&name);
    if !workspace_is_available(state, &name) {
        pending_workspace_gone(state);
        return Vec::new();
    }
    open_workspace_with_comparison(state, name, comparison)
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
    let roots = &state.project_roots;
    state
        .projects
        .iter_mut()
        .filter_map(|slot| {
            let key = roots.get(&slot.path).unwrap_or(&slot.path);
            if Some(key) == live || !read(&slot.overview) {
                return None;
            }
            if let Load::Ready(overview) = &mut slot.overview {
                let layout = WorkspaceLayout {
                    parents: std::mem::take(&mut overview.parents),
                    bookmarks: std::mem::take(&mut overview.bookmarks),
                    refs: None,
                };
                state.parent_reads.previous.insert(key.clone(), layout);
            }
            state.parent_reads.overview_in_flight.remove(key);
            slot.overview = Load::Loading;
            Some(Effect::LoadOverview { path: key.clone() })
        })
        .collect()
}

impl AppState {
    pub fn resolve_live_project(&mut self, path: PathBuf) -> Vec<Effect> {
        let Some(repo) = self.repo.ready() else {
            return Vec::new();
        };
        let root = repo.root.clone();
        self.project_roots.insert(path, root.clone());
        collapse_slots(self, &root);
        finish_config_resolution(self)
    }

    pub fn overview_root_matches(&self, key: &Path, root: &Path) -> bool {
        slot_index(self, key).is_some_and(|index| {
            self.project_roots
                .get(&self.projects[index].path)
                .is_none_or(|expected| expected == root)
        })
    }
}

fn overview_loaded(
    state: &mut AppState,
    path: PathBuf,
    result: Result<(Repo, Vec<WorkspaceEntry>), String>,
) -> Vec<Effect> {
    if is_live(state, &path) {
        return Vec::new();
    }
    let Some(index) =
        slot_index(state, &path).filter(|&index| state.projects[index].overview.is_loading())
    else {
        return Vec::new();
    };
    let configured = state.projects[index].path.clone();
    let (repo, workspaces) = match result {
        Ok(value) => value,
        Err(error) => {
            state.projects[index].overview = Load::Failed(error);
            return finish_config_resolution(state);
        }
    };
    if !state.overview_root_matches(&path, &repo.root) {
        return Vec::new();
    }
    let root = repo.root.clone();
    let established = slot_index(state, &root)
        .filter(|&other| {
            other != index
                && state
                    .project_roots
                    .contains_key(&state.projects[other].path)
        })
        .map(|other| std::mem::take(&mut state.projects[other].overview));
    state.project_roots.insert(configured, root.clone());
    let Some(survivor) = collapse_slots(state, &root) else {
        return Vec::new();
    };
    if is_live(state, &root) {
        return finish_config_resolution(state);
    }
    if let Some(overview) = established {
        state.projects[survivor].overview = overview;
        return finish_config_resolution(state);
    }

    state.last_stats.resolve(&root, &workspaces);
    let layout = state
        .parent_reads
        .previous
        .remove(&root)
        .unwrap_or_default();
    state.next_stats += 1;
    let mut overview = ProjectOverview {
        repo,
        stats_request: state.next_stats,
        workspaces,
        parents: layout.parents,
        bookmarks: layout.bookmarks,
    };
    retain_listed_parents(&mut overview.parents, overview.workspaces.iter());
    retain_listed_bookmarks(&mut overview.bookmarks, overview.workspaces.iter());
    let review_failed = overview
        .workspaces
        .iter()
        .any(|entry| entry.review_error.is_some());
    let mut effects = request_overview_stats(&mut overview);
    effects.extend(request_parent_stats(
        &mut state.next_stats,
        state.parent_reads.stats.entry(root.clone()).or_default(),
        &overview.repo,
        &overview.workspaces,
        &overview.parents,
        |_, _| true,
    ));
    effects.push(state.parent_reads.request_overview(&overview.repo));
    state.projects[survivor].overview = Load::Ready(overview);
    effects.extend(read_levels(state, &root));
    if review_failed {
        state.set_notice(NoticeKind::ReviewLoad, "No se pudo cargar la revisión");
    }
    effects.extend(finish_config_resolution(state));
    effects
}

fn collapse_slots(state: &mut AppState, root: &Path) -> Option<usize> {
    let first = slot_index(state, root)?;
    let mut folded = false;
    let mut empty_open = false;
    for index in (first + 1..state.projects.len()).rev() {
        if state.project_key(&state.projects[index]) == root {
            let slot = state.projects.remove(index);
            folded |= state.folded_projects.remove(&slot.path);
            empty_open |= state.open_empty.remove(&slot.path);
        }
    }
    let path = &state.projects[first].path;
    if state.folded_projects.remove(path) || folded {
        state.folded_projects.insert(root.to_path_buf());
    }
    if state.open_empty.remove(path) || empty_open {
        state.open_empty.insert(root.to_path_buf());
    }
    if is_live(state, root) {
        state.projects[first].overview = Load::Idle;
    }
    Some(first)
}

fn request_overview_stats(overview: &mut ProjectOverview) -> Vec<Effect> {
    overview
        .workspaces
        .iter_mut()
        .filter_map(|entry| {
            if !matches!(entry.stats, Load::Idle | Load::Loading) {
                return None;
            }
            entry.stats = Load::Loading;
            Some(Effect::LoadOverviewStats {
                path: overview.repo.root.clone(),
                request: overview.stats_request,
                repo: overview.repo.clone(),
                workspace: entry.workspace.clone(),
            })
        })
        .collect()
}

type ParentStats = BTreeMap<String, ParentStat>;

/// The workspace head and the parent tip a parent-relative read compares.
type ParentPair = (CommitId, CommitId);

/// A workspace's stats against its parent's tip. A completed read is kept
/// with the pair it compared, so a later read of the same pair, after a
/// reload or a project switch, shows it instead of nothing until it answers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ParentStat {
    request: u64,
    load: Load<DiffStats>,
    pair: ParentPair,
    last: Option<(ParentPair, DiffStats)>,
}

impl ParentStat {
    fn settle(&mut self, stats: DiffStats) {
        self.load = Load::Ready(stats);
        self.last = Some((self.pair.clone(), stats));
    }

    /// A failed read leaves the workspace without counts, so nothing hides it.
    fn fail(&mut self, error: String) {
        self.load = Load::Failed(error);
        self.last = None;
    }

    fn known(&self) -> Option<DiffStats> {
        match &self.load {
            Load::Ready(stats) => Some(*stats),
            Load::Idle | Load::Loading => self
                .last
                .as_ref()
                .filter(|(pair, _)| *pair == self.pair)
                .map(|(_, stats)| *stats),
            Load::Failed(_) => None,
        }
    }
}

fn request_parent_stats(
    next: &mut u64,
    stats: &mut ParentStats,
    repo: &Repo,
    entries: &[WorkspaceEntry],
    parents: &BTreeMap<String, WorkspaceParent>,
    read: impl Fn(&WorkspaceEntry, Option<&Load<DiffStats>>) -> bool,
) -> Vec<Effect> {
    entries
        .iter()
        .filter_map(|entry| {
            let name = &entry.workspace.name;
            let parent = parents.get(name)?;
            if !read(entry, stats.get(name).map(|stat| &stat.load)) {
                return None;
            }
            *next += 1;
            let last = stats.remove(name).and_then(|stat| stat.last);
            stats.insert(
                name.clone(),
                ParentStat {
                    request: *next,
                    load: Load::Loading,
                    pair: (entry.workspace.head.commit.clone(), parent.tip.clone()),
                    last,
                },
            );
            Some(Effect::LoadParentStats {
                repo: repo.clone(),
                workspace: entry.workspace.clone(),
                base: parent.tip.clone(),
                request: *next,
            })
        })
        .collect()
}

fn listed_heads<'a>(entries: impl Iterator<Item = &'a WorkspaceEntry>) -> ListedHeads {
    entries
        .map(|entry| {
            let ws = &entry.workspace;
            (ws.name.clone(), (ws.path.clone(), ws.head.commit.clone()))
        })
        .collect()
}

pub(super) fn refresh_parent_graph(
    state: &mut AppState,
    repo: &Repo,
    entries: &[WorkspaceEntry],
    retained: &BTreeSet<String>,
) -> Option<Effect> {
    let before = state.parents.len();
    state.parents.retain(|name, parent| {
        retained.contains(name)
            && retained.contains(&parent.name)
            && !state.recovery.contains(name)
            && !state.recovery.contains(&parent.name)
    });
    if state.parents.len() != before
        && let Some(stats) = state.parent_reads.stats.get_mut(&repo.root)
    {
        stats.retain(|name, _| state.parents.contains_key(name));
    }
    state.bookmarks.retain(|name, _| retained.contains(name));
    prune_levels(state, &repo.root);

    let heads = listed_heads(
        entries
            .iter()
            .filter(|entry| !state.recovery.contains(&entry.workspace.name)),
    );
    let reads = &mut state.parent_reads;
    if reads.live.requested.as_ref() != Some(&heads) || reads.live.forced {
        reads.live.queued = Some(heads);
    } else {
        reads.live.queued = None;
    }
    reads.request_live(repo)
}

pub(super) fn prepare_live_parents(
    state: &mut AppState,
    repo: &Repo,
    entries: &[WorkspaceEntry],
) -> Option<Effect> {
    let root = &repo.root;
    let pending = state
        .pending_open
        .as_ref()
        .is_some_and(|(path, _)| path == root);
    state.parent_reads.overview_in_flight.remove(root);
    if is_live(state, root) {
        let retained: BTreeSet<_> = entries
            .iter()
            .filter(|entry| {
                state
                    .workspaces
                    .iter()
                    .any(|old| super::same_checkout(&entry.workspace, &old.workspace))
            })
            .map(|entry| &entry.workspace.name)
            .collect();
        state
            .parents
            .retain(|name, parent| retained.contains(name) && retained.contains(&parent.name));
        state.bookmarks.retain(|name, _| retained.contains(name));
    } else {
        let layout = overview_mut(state, root)
            .map(|overview| WorkspaceLayout {
                parents: std::mem::take(&mut overview.parents),
                bookmarks: std::mem::take(&mut overview.bookmarks),
                refs: None,
            })
            .or_else(|| state.parent_reads.previous.remove(root))
            .unwrap_or_default();
        state.parents = layout.parents;
        state.bookmarks = layout.bookmarks;
    }
    let same_root = state.retains_repo_root(root);
    let listed = entries
        .iter()
        .filter(|entry| !same_root || !state.recovery.contains(&entry.workspace.name));
    retain_listed_parents(&mut state.parents, listed.clone());
    retain_listed_bookmarks(&mut state.bookmarks, listed.clone());
    let heads = listed_heads(listed);
    // The repo may still be the project switched from, so `root`'s levels are
    // the ones just taken into `state.bookmarks`, not its emptied overview's.
    let referenced = level_pairs(&state.bookmarks);
    let reads = &mut state.parent_reads;
    reads.levels.retain(root, |pair| referenced.contains(pair));
    if let Some(stats) = reads.stats.get_mut(root) {
        stats.retain(|name, _| state.parents.contains_key(name));
    }
    if pending {
        Some(reads.request_pending_open(repo, heads))
    } else {
        reads.force_live(repo, heads)
    }
}

pub(super) fn wait_for_checkout_parents(state: &mut AppState, repo: &Repo, name: String) -> Effect {
    let heads = listed_heads(
        state
            .workspaces
            .iter()
            .filter(|entry| !state.recovery.contains(&entry.workspace.name)),
    );
    state.pending_open = Some((repo.root.clone(), name));
    state.parent_reads.request_pending_open(repo, heads)
}

pub(super) fn reload_live_parents(state: &mut AppState, repo: &Repo) -> Option<Effect> {
    let reads = &mut state.parent_reads;
    let heads = reads
        .live
        .queued
        .take()
        .or_else(|| reads.live.requested.take())?;
    reads.force_live(repo, heads)
}

pub(super) fn read_live_parent_stats(state: &mut AppState, repo: &Repo) -> Vec<Effect> {
    // A pending open's graph is the overview's until the fresh one replies,
    // which reads the stats of the edges it keeps or changes.
    if state
        .pending_open
        .as_ref()
        .is_some_and(|(root, _)| *root == repo.root)
    {
        return Vec::new();
    }
    request_parent_stats(
        &mut state.next_stats,
        state
            .parent_reads
            .stats
            .entry(repo.root.clone())
            .or_default(),
        repo,
        &state.workspaces,
        &state.parents,
        |entry, _| !state.recovery.contains(&entry.workspace.name),
    )
}

/// Reads the live edges whose stats are missing or belong to another pair
/// of heads, such as an overview's taken over by a pending open.
fn read_stale_parent_stats(state: &mut AppState) -> Vec<Effect> {
    let Some(repo) = state.repo.ready() else {
        return Vec::new();
    };
    let stats = state
        .parent_reads
        .stats
        .entry(repo.root.clone())
        .or_default();
    let stale: BTreeSet<String> = state
        .workspaces
        .iter()
        .filter(|entry| !state.recovery.contains(&entry.workspace.name))
        .filter_map(|entry| {
            let name = &entry.workspace.name;
            let pair = (
                entry.workspace.head.commit.clone(),
                state.parents.get(name)?.tip.clone(),
            );
            let current = stats.get(name).is_some_and(|stat| stat.pair == pair);
            (!current).then(|| name.clone())
        })
        .collect();
    request_parent_stats(
        &mut state.next_stats,
        stats,
        repo,
        &state.workspaces,
        &state.parents,
        |entry, _| stale.contains(&entry.workspace.name),
    )
}

pub(super) fn refresh_live_parent_stats(
    state: &mut AppState,
    repo: &Repo,
    unchanged: &BTreeSet<String>,
) -> Vec<Effect> {
    let stats = state
        .parent_reads
        .stats
        .entry(repo.root.clone())
        .or_default();
    request_parent_stats(
        &mut state.next_stats,
        stats,
        repo,
        &state.workspaces,
        &state.parents,
        |entry, _| {
            !unchanged.contains(&entry.workspace.name)
                && !state.recovery.contains(&entry.workspace.name)
        },
    )
}

fn retain_listed_parents<'a>(
    parents: &mut BTreeMap<String, WorkspaceParent>,
    entries: impl Iterator<Item = &'a WorkspaceEntry>,
) {
    let checkouts: BTreeSet<_> = entries
        .filter(|entry| entry.workspace.checkout_path().is_some())
        .map(|entry| &entry.workspace.name)
        .collect();
    parents.retain(|name, parent| checkouts.contains(name) && checkouts.contains(&parent.name));
}

fn retain_listed_bookmarks<'a>(
    bookmarks: &mut BTreeMap<String, WorkspaceBookmarks>,
    entries: impl Iterator<Item = &'a WorkspaceEntry>,
) {
    let names: BTreeSet<_> = entries.map(|entry| &entry.workspace.name).collect();
    bookmarks.retain(|name, _| names.contains(name));
}

fn parents_loaded(
    state: &mut AppState,
    root: &Path,
    request: u64,
    result: Result<WorkspaceLayout, String>,
) -> Vec<Effect> {
    if state.parent_reads.pending_open == Some(request)
        && let Some((path, name)) = &state.pending_open
        && path == root
        && is_live(state, root)
    {
        let name = name.clone();
        state.parent_reads.open_graph = None;
        let level = state.pending_open_level.take();
        let mut effects = Vec::new();
        let comparison = match result {
            Ok(layout) => {
                let layout = listed_live_parents(state, layout);
                let task = initial_comparison(layout.parents.get(&name));
                let newer_applied = request <= state.parent_reads.live.applied_poll;
                // A level is never opened from bookmarks older than the ones
                // on screen: a newer poll may have removed it.
                let bookmarks = if newer_applied {
                    state.bookmarks.get(&name).cloned()
                } else {
                    layout.bookmarks.get(&name).cloned()
                };
                let comparison = match &level {
                    Some(commit) => {
                        switch_level_comparison(state, bookmarks.as_ref(), commit).unwrap_or(task)
                    }
                    None => task,
                };
                if !newer_applied {
                    effects.extend(apply_live_parents(state, layout));
                }
                comparison
            }
            // The bookmarks carried from the overview may be stale: a level
            // opens only against a layout read for this switch.
            Err(_) => {
                if level.is_some() {
                    level_gone(state);
                }
                Comparison::Task
            }
        };
        effects.extend(read_stale_parent_stats(state));
        effects.extend(finish_pending_open(state, name, comparison));
        return effects;
    }
    // A cancelled open no longer navigates, but its reply is still the
    // current graph of the live project; polling will not ask again while
    // heads stay the same.
    if state.parent_reads.open_graph == Some(request) && is_live(state, root) {
        state.parent_reads.open_graph = None;
        if let Ok(layout) = result
            && request > state.parent_reads.live.applied_poll
        {
            let layout = listed_live_parents(state, layout);
            return apply_live_parents(state, layout);
        }
        return Vec::new();
    }
    if state.parent_reads.live_in_flight.get(root) == Some(&request) {
        state.parent_reads.live_in_flight.remove(root);
        let Some(repo) = state.repo.ready().filter(|repo| repo.root == root).cloned() else {
            return Vec::new();
        };
        let mut effects = Vec::new();
        if let Ok(layout) = result {
            state.parent_reads.live.applied_poll = request;
            let layout = listed_live_parents(state, layout);
            effects.extend(apply_live_parents(state, layout));
        }
        effects.extend(state.parent_reads.request_live(&repo));
        return effects;
    }
    if state.parent_reads.overview_in_flight.get(root) != Some(&request) {
        return Vec::new();
    }
    state.parent_reads.overview_in_flight.remove(root);
    apply_overview_parents(state, root, result)
}

fn listed_live_parents(state: &AppState, mut layout: WorkspaceLayout) -> WorkspaceLayout {
    let listed = state
        .workspaces
        .iter()
        .filter(|entry| !state.recovery.contains(&entry.workspace.name));
    retain_listed_parents(&mut layout.parents, listed.clone());
    retain_listed_bookmarks(&mut layout.bookmarks, listed);
    layout
}

fn apply_live_parents(state: &mut AppState, layout: WorkspaceLayout) -> Vec<Effect> {
    let Some(repo) = state.repo.ready().cloned() else {
        return Vec::new();
    };
    let previous = std::mem::replace(&mut state.parents, layout.parents);
    state.bookmarks = layout.bookmarks;
    state.parent_reads.live.refs = layout.refs;
    let stats = state
        .parent_reads
        .stats
        .entry(repo.root.clone())
        .or_default();
    stats.retain(|name, _| state.parents.contains_key(name));
    let mut effects = request_parent_stats(
        &mut state.next_stats,
        stats,
        &repo,
        &state.workspaces,
        &state.parents,
        |entry, _| {
            let name = &entry.workspace.name;
            previous.get(name) != state.parents.get(name)
        },
    );
    effects.extend(read_levels(state, &repo.root));
    effects
}

fn apply_overview_parents(
    state: &mut AppState,
    root: &Path,
    result: Result<WorkspaceLayout, String>,
) -> Vec<Effect> {
    let Ok(mut layout) = result else {
        return Vec::new();
    };
    let Some(index) = slot_index(state, root) else {
        return Vec::new();
    };
    let Load::Ready(overview) = &mut state.projects[index].overview else {
        return Vec::new();
    };
    if overview.repo.root != root {
        return Vec::new();
    }
    retain_listed_parents(&mut layout.parents, overview.workspaces.iter());
    retain_listed_bookmarks(&mut layout.bookmarks, overview.workspaces.iter());
    let previous = std::mem::replace(&mut overview.parents, layout.parents);
    overview.bookmarks = layout.bookmarks;
    let stats = state.parent_reads.stats.entry(root.to_owned()).or_default();
    stats.retain(|name, _| overview.parents.contains_key(name));
    let mut effects = request_parent_stats(
        &mut state.next_stats,
        stats,
        &overview.repo,
        &overview.workspaces,
        &overview.parents,
        |entry, _| {
            let name = &entry.workspace.name;
            previous.get(name) != overview.parents.get(name)
        },
    );
    effects.extend(read_levels(state, root));
    effects
}

/// Reads the diff of each level that an open sub-row shows and that has no
/// read yet or whose last one failed, after forgetting the pairs no listed
/// level uses.
fn read_levels(state: &mut AppState, root: &Path) -> Vec<Effect> {
    prune_levels(state, root);
    if !state.open_levels.iter().any(|(project, _)| project == root) {
        return Vec::new();
    }
    let Some((repo, entries, bookmarks)) = layout_source(state, root) else {
        return Vec::new();
    };
    let repo = repo.clone();
    let wanted: Vec<(Workspace, LevelPair)> = entries
        .iter()
        .filter(|entry| {
            let key = (root.to_owned(), entry.workspace.name.clone());
            state.open_levels.contains(&key)
        })
        .filter_map(|entry| {
            let levels = bookmarks.get(&entry.workspace.name)?;
            levels.unfolds().then_some((entry, levels))
        })
        .flat_map(|(entry, levels)| {
            levels
                .level_ranges()
                .map(|(base, head)| (entry.workspace.clone(), (base.clone(), head.clone())))
        })
        .filter(|(_, pair)| state.parent_reads.levels.needs_read(root, pair))
        .collect();
    let mut effects = Vec::new();
    for (workspace, pair) in wanted {
        // Two workspaces can share a pair: one read answers both.
        if !state.parent_reads.levels.needs_read(root, &pair) {
            continue;
        }
        state.next_stats += 1;
        let request = state.next_stats;
        let (base, head) = pair.clone();
        state.parent_reads.levels.start(root, pair, request);
        effects.push(Effect::LoadLevelStats {
            repo: repo.clone(),
            workspace,
            base,
            head,
            request,
        });
    }
    effects
}

/// Forgets the level pairs of `root` that no level of its listed layout
/// uses, so a reply for one of them changes nothing.
fn prune_levels(state: &mut AppState, root: &Path) {
    let referenced = layout_source(state, root)
        .map(|(_, _, bookmarks)| level_pairs(bookmarks))
        .unwrap_or_default();
    state
        .parent_reads
        .levels
        .retain(root, |pair| referenced.contains(pair));
}

fn level_pairs(bookmarks: &BTreeMap<String, WorkspaceBookmarks>) -> BTreeSet<LevelPair> {
    bookmarks
        .values()
        .filter(|levels| levels.unfolds())
        .flat_map(WorkspaceBookmarks::level_ranges)
        .map(|(base, head)| (base.clone(), head.clone()))
        .collect()
}

/// The repo, listing and bookmark levels that `root` is showing, whether it is
/// the live project or a cached overview.
fn layout_source<'a>(
    state: &'a AppState,
    root: &Path,
) -> Option<(
    &'a Repo,
    &'a [WorkspaceEntry],
    &'a BTreeMap<String, WorkspaceBookmarks>,
)> {
    if let Some(repo) = state.repo.ready().filter(|repo| repo.root == root) {
        return Some((repo, &state.workspaces, &state.bookmarks));
    }
    let overview = state.projects[slot_index(state, root)?]
        .overview
        .ready()
        .filter(|overview| overview.repo.root == root)?;
    Some((&overview.repo, &overview.workspaces, &overview.bookmarks))
}

/// The comparison of the level at `commit` that `workspace` shows in the
/// layout `project` has accepted, or `None` when that layout has no such
/// level any more.
fn accepted_level(
    state: &AppState,
    project: &Path,
    workspace: &str,
    commit: &CommitId,
) -> Option<Comparison> {
    let (_, entries, bookmarks) = layout_source(state, project)?;
    entries
        .iter()
        .any(|entry| entry.workspace.name == workspace)
        .then(|| level_comparison(bookmarks.get(workspace)?, commit))
        .flatten()
}

/// The level a switch's click chose, against the layout read for the switch.
/// A level that layout no longer has opens the workspace as a plain click
/// would, with a notice.
fn switch_level_comparison(
    state: &mut AppState,
    bookmarks: Option<&WorkspaceBookmarks>,
    commit: &CommitId,
) -> Option<Comparison> {
    let comparison = bookmarks.and_then(|bookmarks| level_comparison(bookmarks, commit));
    if comparison.is_none() {
        level_gone(state);
    }
    comparison
}

fn level_gone(state: &mut AppState) {
    state.set_notice(
        NoticeKind::Comparison,
        "El intervalo seleccionado no está disponible",
    );
}

/// A bookmark sub-row's click. The level is resolved against the accepted
/// layout, so a row drawn from an older layout cannot open endpoints that
/// layout no longer has; such a click does nothing. The workspace on screen
/// keeps its diff until the level's arrives, as a stack popover choice does.
pub(super) fn open_level(
    state: &mut AppState,
    project: PathBuf,
    workspace: String,
    commit: CommitId,
) -> Vec<Effect> {
    let Some(comparison) = accepted_level(state, &project, &workspace, &commit) else {
        return Vec::new();
    };
    checkout::cancel(state);
    if is_live(state, &project) {
        state.clear_pending_open();
        if let Some(effects) = select_shown_comparison(state, &workspace, comparison.clone()) {
            return effects;
        }
    }
    open(state, project, workspace, Some((commit, comparison)))
}

/// Asks the live layout again when a pass's refs version differs from the
/// one the applied layout was read against: a bookmark or branch can move
/// without any head moving. No applied version, as after a failed first
/// read, differs too, so a later pass still reads it. A read already due or
/// in flight answers for it.
fn refs_polled(
    state: &mut AppState,
    root: &Path,
    version: Option<RefsVersion>,
) -> Option<Vec<Effect>> {
    let repo = state.repo.ready().filter(|repo| repo.root == root)?.clone();
    let version = version?;
    let reads = &state.parent_reads;
    if reads.live.refs.as_ref() == Some(&version)
        || reads.live_in_flight.contains_key(root)
        || reads.live.queued.is_some()
        || reads.open_graph.is_some()
    {
        return None;
    }
    let heads = listed_heads(
        state
            .workspaces
            .iter()
            .filter(|entry| !state.recovery.contains(&entry.workspace.name)),
    );
    let effect = state.parent_reads.force_live(&repo, heads)?;
    Some(vec![effect])
}

impl AppState {
    /// Moves whenever a level's stats appear or go, so the sidebar's
    /// publisher compares one number instead of every pair.
    pub fn level_stats_version(&self) -> u64 {
        self.parent_reads.levels.version
    }

    /// The diff of one bookmark level, once read.
    pub fn level_stats(&self, root: &Path, base: &CommitId, head: &CommitId) -> Option<DiffStats> {
        self.parent_reads
            .levels
            .get(root, &(base.clone(), head.clone()))?
            .load
            .ready()
            .copied()
    }
}

impl AppState {
    pub(super) fn background_parent_stats(
        &self,
        repo: &Repo,
        workspace: &Workspace,
    ) -> Option<Effect> {
        let name = &workspace.name;
        let parent = self.parents.get(name)?;
        let stat = self.parent_reads.stats.get(&repo.root)?.get(name)?;
        if stat.load.is_loading() {
            return None;
        }
        Some(Effect::LoadParentStats {
            repo: repo.clone(),
            workspace: workspace.clone(),
            base: parent.tip.clone(),
            request: stat.request,
        })
    }

    pub(super) fn accept_background_parent_stats(
        &mut self,
        root: &Path,
        workspace: &str,
        request: u64,
        stats: DiffStats,
    ) -> Option<Vec<Effect>> {
        if !is_live(self, root) || self.recovery.contains(workspace) {
            return None;
        }
        let stat = self.parent_reads.stats.get_mut(root)?.get_mut(workspace)?;
        if stat.request != request || stat.load.is_loading() || stat.load.ready() == Some(&stats) {
            return None;
        }
        stat.settle(stats);
        Some(Vec::new())
    }

    /// The ready stats, or while a read of the same head and parent tip is in
    /// flight, the ones the last read of that pair gave.
    pub fn parent_stats(&self, root: &Path, workspace: &str) -> Option<DiffStats> {
        self.parent_reads.stats.get(root)?.get(workspace)?.known()
    }

    /// A parent-relative read is in flight and nothing known stands in for it.
    pub(super) fn awaits_parent_stats(&self, root: &Path, workspace: &str) -> bool {
        self.parent_reads
            .stats
            .get(root)
            .and_then(|stats| stats.get(workspace))
            .is_some_and(|stat| stat.load.is_loading() && stat.known().is_none())
    }

    pub fn needs_level_stats(
        &self,
        root: &Path,
        base: &CommitId,
        head: &CommitId,
        request: u64,
    ) -> bool {
        self.parent_reads
            .levels
            .get(root, &(base.clone(), head.clone()))
            .is_some_and(|stat| stat.request == request && stat.load.is_loading())
    }

    pub fn needs_parent_stats(&self, root: &Path, workspace: &str, request: u64) -> bool {
        self.parent_reads
            .stats
            .get(root)
            .and_then(|stats| stats.get(workspace))
            .is_some_and(|stat| stat.request == request && stat.load.is_loading())
    }
}

fn overview_stats_loaded(
    state: &mut AppState,
    path: &Path,
    workspace: &str,
    request: u64,
    result: Result<Diff, String>,
) -> bool {
    if is_live(state, path) {
        return false;
    }
    let Some(index) = slot_index(state, path) else {
        return false;
    };
    let Load::Ready(overview) = &mut state.projects[index].overview else {
        return false;
    };
    if overview.repo.root != path || overview.stats_request != request {
        return false;
    }
    let Some(entry) = overview
        .workspaces
        .iter_mut()
        .find(|entry| entry.workspace.name == workspace && entry.stats.is_loading())
    else {
        return false;
    };
    let seen = &mut state.last_stats;
    entry.stats = match result {
        Ok(diff) => {
            let stats = DiffStats::of(&diff);
            seen.record(path, &entry.workspace, &diff.range.head, stats);
            entry.workspace.head.commit = diff.range.head.clone();
            Load::Ready(stats)
        }
        Err(error) => {
            seen.forget_workspace(path, &entry.workspace);
            Load::Failed(error)
        }
    };
    true
}

/// The stats each project last read, by resolved root, keyed by workspace
/// name and path and by the head of the diff that produced them. Each listing
/// resolves, against its listed heads, which idle or loading entries may fall
/// back to them in `AppState::known_stats`, so a reload, a switch or an
/// overview read does not show a known-empty workspace as a row for the
/// length of the read. A workspace whose head moved gets no fallback: its old
/// stats could hide new changes. Nor does an empty read of a dirty Git
/// worktree, which its listing cannot tell apart from a later edit. Neither side uses an entry's head, which the
/// open diff or a background refresh can leave out of step with its stats.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct LastStats {
    seen: BTreeMap<PathBuf, Vec<SeenStats>>,
    fallback: BTreeMap<PathBuf, BTreeMap<String, (PathBuf, DiffStats)>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct SeenStats {
    name: String,
    path: PathBuf,
    head: CommitId,
    stats: DiffStats,
}

impl SeenStats {
    /// A Git listing names only the commit, never the worktree's uncommitted
    /// state, so a read of a dirty worktree matches its listing only once the
    /// fingerprint is dropped. Such a match may show the counts it read but
    /// never hides the workspace: the worktree may have changed since.
    fn vouches_for(&self, listed: &CommitId) -> bool {
        self.head == *listed
            || (self.stats.files > 0 && self.head.checkout_id() == listed.checkout_id())
    }
}

impl LastStats {
    pub(super) fn record(
        &mut self,
        root: &Path,
        workspace: &Workspace,
        head: &CommitId,
        stats: DiffStats,
    ) {
        self.forget_workspace(root, workspace);
        self.seen
            .entry(root.to_owned())
            .or_default()
            .push(SeenStats {
                name: workspace.name.clone(),
                path: workspace.path.clone(),
                head: head.clone(),
                stats,
            });
    }

    /// A failed read leaves the workspace discoverable on later listings too.
    pub(super) fn forget_workspace(&mut self, root: &Path, workspace: &Workspace) {
        if let Some(seen) = self.seen.get_mut(root) {
            seen.retain(|seen| seen.name != workspace.name || seen.path != workspace.path);
        }
    }

    fn resolve(&mut self, root: &Path, listing: &[WorkspaceEntry]) {
        let seen = self.seen.get(root).map(Vec::as_slice).unwrap_or_default();
        let fallback = listing
            .iter()
            .filter_map(|entry| {
                let workspace = &entry.workspace;
                let known = seen.iter().find(|seen| {
                    seen.name == workspace.name
                        && seen.path == workspace.path
                        && seen.vouches_for(&workspace.head.commit)
                })?;
                Some((
                    workspace.name.clone(),
                    (workspace.path.clone(), known.stats),
                ))
            })
            .collect();
        self.fallback.insert(root.to_owned(), fallback);
    }

    fn fallback(&self, root: &Path, workspace: &Workspace) -> Option<DiffStats> {
        let (path, stats) = self.fallback.get(root)?.get(&workspace.name)?;
        (*path == workspace.path).then_some(*stats)
    }

    fn forget(&mut self, root: &Path) {
        self.seen.remove(root);
        self.fallback.remove(root);
    }
}

pub(super) fn resolve_known_stats(state: &mut AppState, root: &Path, listing: &[WorkspaceEntry]) {
    state.last_stats.resolve(root, listing);
}

impl AppState {
    /// A failed read shows no stats, so the workspace stays discoverable. A
    /// live recovery entry shows none either, not even its last ready ones:
    /// its reads are suppressed, so nothing would correct stats that hide it.
    pub fn known_stats(&self, root: &Path, entry: &WorkspaceEntry) -> Option<DiffStats> {
        if is_live(self, root) && self.recovery.contains(&entry.workspace.name) {
            return None;
        }
        match &entry.stats {
            Load::Ready(stats) => Some(*stats),
            Load::Idle | Load::Loading => self.last_stats.fallback(root, &entry.workspace),
            Load::Failed(_) => None,
        }
    }

    /// A read is still due to tell whether the entry has changes. A failed
    /// read is settled, and a live recovery entry is never read, so neither
    /// waits.
    pub(super) fn awaits_stats(&self, root: &Path, entry: &WorkspaceEntry) -> bool {
        matches!(entry.stats, Load::Idle | Load::Loading)
            && !(is_live(self, root) && self.recovery.contains(&entry.workspace.name))
            && self.last_stats.fallback(root, &entry.workspace).is_none()
    }
}

fn is_live(state: &AppState, path: &Path) -> bool {
    state.repo.ready().is_some_and(|repo| repo.root == path)
}

fn slot_index(state: &AppState, key: &Path) -> Option<usize> {
    state
        .projects
        .iter()
        .position(|slot| state.project_key(slot) == key)
}

/// Opens `workspace` of `project` on its task, or on a bookmark level already
/// resolved against the accepted layout.
fn open(
    state: &mut AppState,
    project: PathBuf,
    workspace: String,
    level: Option<(CommitId, Comparison)>,
) -> Vec<Effect> {
    state.clear_pending_open();
    if is_live(state, &project) {
        let comparison = match level {
            Some((_, comparison)) => comparison,
            None => initial_comparison(state.parents.get(&workspace)),
        };
        return open_workspace_with_comparison(state, workspace, comparison);
    }
    if slot_index(state, &project).is_none() {
        return Vec::new();
    }
    // A cached task needs no read ahead: the switch shows it from the cache.
    // A chosen level shows its own comparison, so it needs no task either.
    let pending_level = level.map(|(commit, _)| commit);
    let level = pending_level.is_some();
    let prefetch = slot_index(state, &project)
        .and_then(|index| state.projects[index].overview.ready())
        .filter(|overview| !overview.parents.contains_key(&workspace))
        .filter(|_| !level)
        .filter(|_| cached_switch(state, &project, &workspace).is_none())
        .and_then(|overview| {
            let entry = overview
                .workspaces
                .iter()
                .find(|entry| entry.workspace.name == workspace)?;
            Some((overview.repo.clone(), entry.workspace.clone()))
        });
    state.pending_open = Some((project.clone(), workspace));
    state.pending_open_level = pending_level;
    let mut effects: Vec<Effect> = prefetch
        .map(|(repo, workspace)| super::prefetch_task(state, &repo, &workspace))
        .into_iter()
        .collect();
    effects.push(Effect::SwitchProject { path: project });
    effects
}

/// The overview a switch to `root` can stand on to show `workspace` at once:
/// it lists the workspace unstacked, and the task cache holds that checkout
/// at that head. A stacked workspace opens on its parent, which only a fresh
/// parents read can tell, so it waits for one; so does any workspace while
/// the overview's first graph is still being read.
pub(super) fn cached_switch<'a>(
    state: &'a AppState,
    root: &Path,
    workspace: &str,
) -> Option<&'a ProjectOverview> {
    // A chosen level shows its own comparison, which no cached task can stand for.
    if state.pending_open_level.is_some() {
        return None;
    }
    if is_live(state, root) || state.parent_reads.overview_in_flight.contains_key(root) {
        return None;
    }
    let overview = state.projects[slot_index(state, root)?].overview.ready()?;
    if overview.parents.contains_key(workspace) {
        return None;
    }
    let entry = overview
        .workspaces
        .iter()
        .find(|entry| entry.workspace.name == workspace)?;
    state
        .caches_checkout(&overview.repo.root, &entry.workspace)
        .then_some(overview)
}

/// Makes the pending open's project live on its overview's listing, opens
/// the workspace from the task cache and reads the listing again, which
/// reads the task once it confirms the checkout.
pub(super) fn switch_from_cache(state: &mut AppState, project: PathBuf) -> Vec<Effect> {
    let Some((root, name)) = state
        .pending_open
        .clone()
        .filter(|(root, _)| *root == project)
    else {
        return Vec::new();
    };
    let Some(overview) = cached_switch(state, &root, &name) else {
        return Vec::new();
    };
    let (repo, workspaces) = (overview.repo.clone(), overview.workspaces.clone());
    state.clear_pending_open();
    // Caching the departing task can trim the cache: keep the destination out of reach.
    let destination = state.take_cached_of(&root, &name);
    let mut effects = super::live_listing_loaded(state, repo, workspaces);
    state.ready_cache.extend(destination);
    effects.extend(super::revalidate_listing(state, root));
    effects.extend(open_workspace_with_comparison(
        state,
        name,
        Comparison::Task,
    ));
    effects
}

fn forget(state: &mut AppState, root: &Path) -> Vec<Effect> {
    if is_live(state, root) || state.config.ready().is_none() {
        return Vec::new();
    }
    let Some(index) = slot_index(state, root).filter(|&index| state.projects[index].declared)
    else {
        return Vec::new();
    };
    if state
        .pending_open
        .as_ref()
        .is_some_and(|(pending, _)| pending == root)
    {
        state.clear_pending_open();
    }
    let slot = state.projects.remove(index);
    state.folded_projects.remove(root);
    state.open_empty.remove(root);
    state.open_stacks.retain(|(project, _)| project != root);
    state.open_levels.retain(|(project, _)| project != root);
    state.parent_reads.overview_in_flight.remove(root);
    state.parent_reads.stats.remove(root);
    state.parent_reads.levels.forget(root);
    state.parent_reads.previous.remove(root);
    state.last_stats.forget(root);
    state.ready_cache.retain(|cached| cached.root != root);

    let mut effects = Vec::new();
    if let Load::Ready(config) = &mut state.config {
        config.projects.retain(|project| {
            let removed = project == &slot.path
                || state
                    .project_roots
                    .get(project)
                    .is_some_and(|resolved| resolved == root);
            if removed {
                effects.push(Effect::RemoveProject(project.clone()));
            }
            !removed
        });
    }
    state.project_roots.retain(|_, resolved| resolved != root);
    effects.extend(finish_config_resolution(state));
    effects
}

fn overview_mut<'a>(state: &'a mut AppState, path: &Path) -> Option<&'a mut ProjectOverview> {
    let index = slot_index(state, path)?;
    match &mut state.projects[index].overview {
        Load::Ready(overview) if overview.repo.root == path => Some(overview),
        _ => None,
    }
}

fn is_reviewed(entry: &WorkspaceEntry) -> bool {
    entry.review.status(&entry.workspace.head.commit)
        == crate::domain::review::ReviewStatus::Reviewed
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
        slot_index(state, project)
            .and_then(|index| state.projects[index].overview.ready())
            .map(|overview| overview.workspaces.as_slice())
    };
    entries
        .into_iter()
        .flatten()
        .find(|entry| entry.workspace.name == workspace)
        .and_then(|entry| entry.workspace.checkout_path())
        .map(|path| Effect::OpenWith {
            app: app.to_owned(),
            path: path.to_path_buf(),
        })
        .into_iter()
        .collect()
}
