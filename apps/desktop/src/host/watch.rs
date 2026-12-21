//! Wakes the background pass when the open workspace changes on disk.

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use jj_lib::config::StackedConfig;
use jj_lib::default_backend_factories::{
    default_backend_factories, default_working_copy_factories, default_workspace_loader_factory,
};
use jj_lib::gitignore::GitIgnoreFile;
use jj_lib::local_working_copy::LocalWorkingCopy;
use jj_lib::repo_path::RepoPath;
use jj_lib::settings::UserSettings;
use notify::event::RemoveKind;
use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use zgx::task::LatestSender;

pub(super) struct WorkspaceWatch {
    path: PathBuf,
    // Held so the watch stays registered.
    #[allow(dead_code)]
    watcher: RecommendedWatcher,
}

impl WorkspaceWatch {
    pub(super) fn start(path: PathBuf, touched: LatestSender<()>) -> Option<Self> {
        let root = path.canonicalize().ok()?;
        let mut filter = WatchFilter::new(root.clone());
        let mut watcher =
            notify::recommended_watcher(move |event: Result<Event, notify::Error>| {
                if event.is_ok_and(|event| filter.wakes(&event)) {
                    touched.send(());
                }
            })
            .ok()?;
        watcher.watch(&root, RecursiveMode::Recursive).ok()?;
        Some(Self { path, watcher })
    }

    pub(super) fn path(&self) -> &Path {
        &self.path
    }
}

pub(super) struct WatchFilter {
    root: PathBuf,
    jj: bool,
    jj_workspace: Option<jj_lib::workspace::Workspace>,
    jj_ignores: HashMap<PathBuf, Arc<GitIgnoreFile>>,
    git_excludes: Option<gix::worktree::Stack>,
    git: Option<gix::ThreadSafeRepository>,
}

impl WatchFilter {
    pub(super) fn new(root: PathBuf) -> Self {
        let jj = root.join(".jj").is_dir();
        let git = (!jj).then(|| gix::discover(&root).ok()).flatten();
        let git = git.filter(|repo| repo.workdir() == Some(root.as_path()));
        Self {
            root,
            jj,
            jj_workspace: None,
            jj_ignores: HashMap::new(),
            git_excludes: None,
            git: git.map(gix::Repository::into_sync),
        }
    }

    pub(super) fn wakes(&mut self, event: &Event) -> bool {
        if matches!(event.kind, EventKind::Access(_)) {
            return false;
        }
        if event.need_rescan() {
            self.invalidate_ignores();
            self.jj_workspace = None;
            return true;
        }
        if event.paths.iter().any(|path| {
            path.file_name().is_some_and(|name| name == ".gitignore")
                || path.ends_with("info/exclude")
                || path.ends_with(".git/index")
        }) {
            self.invalidate_ignores();
        }
        if event
            .paths
            .iter()
            .any(|path| path.ends_with(".jj/working_copy/tree_state"))
        {
            self.jj_workspace = None;
        }
        event.paths.iter().any(|path| {
            let Ok(relative) = path.strip_prefix(&self.root) else {
                return false;
            };
            if relative.components().any(
                |part| matches!(part, Component::Normal(name) if name == ".jj" || name == ".git"),
            ) {
                return false;
            }
            let directory = matches!(event.kind, EventKind::Remove(RemoveKind::Folder))
                || path.symlink_metadata().is_ok_and(|meta| meta.is_dir());
            if self.jj {
                self.jj_ignored(relative, directory) != Some(true)
            } else {
                self.git_ignored(relative, directory) != Some(true)
            }
        })
    }

    fn invalidate_ignores(&mut self) {
        self.jj_ignores.clear();
        self.git_excludes = None;
    }

    fn git_ignored(&mut self, path: &Path, directory: bool) -> Option<bool> {
        let repo = self.git.as_ref()?.to_thread_local();
        if self.git_excludes.is_none() {
            use gix::worktree::stack::state::ignore::Source;
            let index = repo.index_or_empty().ok()?;
            self.git_excludes = Some(
                repo.excludes(&index, None, Source::WorktreeThenIdMappingIfNotSkipped)
                    .ok()?
                    .detach(),
            );
        }
        let mode = directory.then_some(gix::index::entry::Mode::DIR);
        if !self
            .git_excludes
            .as_mut()?
            .at_path(path, mode, &repo.objects)
            .ok()?
            .is_excluded()
        {
            return Some(false);
        }
        let index = repo.index_or_empty().ok()?;
        let bytes = gix::path::into_bstr(path).ok()?;
        if index.entry_by_path(&bytes).is_some() {
            return Some(false);
        }
        let prefix = format!("{}/", path.to_str()?);
        Some(index.prefixed_entries(prefix.as_str().into()).is_none())
    }

    fn jj_ignored(&mut self, path: &Path, directory: bool) -> Option<bool> {
        let path = RepoPath::from_internal_string(path.to_str()?).ok()?;
        let entry_dir = if directory { path } else { path.parent()? };
        let mut ignores = self.jj_ignores.get(Path::new("")).cloned().or_else(|| {
            self.jj_workspace = self.jj_workspace.take().or_else(|| load_jj(&self.root));
            let workspace = self.jj_workspace.as_ref()?;
            let mut base = GitIgnoreFile::empty();
            if let Ok(backend) = jj_lib::git::get_git_backend(workspace.repo_loader().store()) {
                base = base
                    .chain_with_file(
                        RepoPath::root(),
                        backend.git_repo_path().join("info/exclude"),
                    )
                    .ok()?;
            }
            let root = self.root.join(".gitignore");
            let base = chain_ignore(&base, RepoPath::root(), root)?;
            self.jj_ignores.insert(PathBuf::new(), base.clone());
            Some(base)
        })?;
        let dirs: Vec<_> = entry_dir
            .ancestors()
            .take_while(|dir| !dir.is_root())
            .collect();
        let mut ignored = false;
        for dir in dirs.into_iter().rev() {
            if ignores.matches_dir(dir) {
                ignored = true;
                break;
            }
            let relative = Path::new(dir.as_internal_file_string());
            ignores = if let Some(cached) = self.jj_ignores.get(relative) {
                cached.clone()
            } else {
                let next =
                    chain_ignore(&ignores, dir, self.root.join(relative).join(".gitignore"))?;
                self.jj_ignores.insert(relative.into(), next.clone());
                next
            };
        }
        if !ignored && (directory || !ignores.matches_file(path)) {
            return Some(false);
        }
        if self.jj_workspace.is_none() {
            self.jj_workspace = load_jj(&self.root);
        }
        let copy = self
            .jj_workspace
            .as_ref()?
            .working_copy()
            .downcast_ref::<LocalWorkingCopy>()?;
        let files = copy.file_states().ok()?;
        Some(files.prefixed(path).is_empty())
    }
}

fn chain_ignore(
    base: &Arc<GitIgnoreFile>,
    dir: &RepoPath,
    file: PathBuf,
) -> Option<Arc<GitIgnoreFile>> {
    if file.symlink_metadata().is_ok_and(|meta| meta.is_file()) {
        base.chain_with_file(dir, file).ok()
    } else {
        Some(base.clone())
    }
}

fn load_jj(root: &Path) -> Option<jj_lib::workspace::Workspace> {
    let settings =
        UserSettings::from_config_and_home_dir(StackedConfig::with_defaults(), None).ok()?;
    default_workspace_loader_factory()
        .create(root)
        .ok()?
        .load(
            &settings,
            &default_backend_factories(),
            &default_working_copy_factories(),
        )
        .ok()
}
