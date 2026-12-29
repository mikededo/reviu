//! In-process jj. One loaded workspace is reused for later reads of the same
//! checkout; a new operation reloads the view without starting a process.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock, Weak};
use std::time::{Duration, Instant, SystemTime};

use futures::StreamExt as _;
use futures::TryStreamExt as _;
use futures::io::AsyncReadExt as _;
use jj_cli::config::ConfigEnv;
use jj_cli::config::config_from_environment;
use jj_cli::config::default_config_layers;
use jj_cli::diff_util::DiffFormat;
use jj_cli::diff_util::DiffRenderer;
use jj_cli::diff_util::LineDiffOptions;
use jj_cli::diff_util::UnifiedDiffOptions;
use jj_cli::diff_util::show_git_diff;
use jj_cli::formatter::PlainTextFormatter;
use jj_cli::revset_util::RevsetExpressionEvaluator;
use jj_cli::revset_util::default_symbol_resolver;
use jj_cli::ui::Ui;
use jj_lib::annotate::FileAnnotator;
use jj_lib::backend::CommitId as JjCommitId;
use jj_lib::backend::FileId;
use jj_lib::backend::MergedTreeValueExt as _;
use jj_lib::backend::TreeValue;
use jj_lib::commit::Commit;
use jj_lib::config::ConfigGetError;
use jj_lib::conflicts::ConflictMarkerStyle;
use jj_lib::conflicts::ConflictMaterializeOptions;
use jj_lib::copies::CopiesTreeDiffEntry;
use jj_lib::copies::CopyRecords;
use jj_lib::default_backend_factories::default_backend_factories;
use jj_lib::default_backend_factories::default_working_copy_factories;
use jj_lib::default_backend_factories::default_workspace_loader_factory;
use jj_lib::file_util::FileIdentity;
use jj_lib::fileset::FilesetDiagnostics;
use jj_lib::fileset::FilesetParseContext;
use jj_lib::git::get_git_backend;
use jj_lib::git::get_git_repo;
use jj_lib::git_backend::GitRepoAtWorkdirError;
use jj_lib::gitignore::GitIgnoreError;
use jj_lib::gitignore::GitIgnoreFile;
use jj_lib::id_prefix::IdPrefixContext;
use jj_lib::lock::FileLock;
use jj_lib::matchers::EverythingMatcher;
use jj_lib::matchers::FilesMatcher;
use jj_lib::matchers::Matcher;
use jj_lib::matchers::NothingMatcher;
use jj_lib::merge::Diff;
use jj_lib::merge::Merge;
use jj_lib::merged_tree::MergedTree;
use jj_lib::object_id::ObjectId as _;
use jj_lib::op_store::OperationId;
use jj_lib::ref_name::WorkspaceName;
use jj_lib::repo::ReadonlyRepo;
use jj_lib::repo::Repo as _;
use jj_lib::repo::RepoLoader;
use jj_lib::repo_path::RepoPath;
use jj_lib::repo_path::RepoPathBuf;
use jj_lib::revset::RevsetDiagnostics;
use jj_lib::revset::RevsetExtensions;
use jj_lib::revset::RevsetParseContext;
use jj_lib::revset::RevsetWorkspaceContext;
use jj_lib::revset::UserRevsetExpression;
use jj_lib::settings::UserSettings;
use jj_lib::signing::Signer;
use jj_lib::store::Store;
use jj_lib::ui_path::RepoPathUiConverter;
use jj_lib::working_copy::SnapshotOptions;
use jj_lib::working_copy::WorkingCopyFreshness;
use jj_lib::workspace::Workspace;
use jj_lib::workspace::WorkspaceLoadError;
use jj_lib::workspace::WorkspaceLoader;
use pollster::FutureExt as _;
use reviu_core::domain::diff::Diff as ReviewDiff;
use reviu_core::domain::diff::{fnv1a_64, parse_git_patch_with_fingerprints};
use reviu_core::domain::files::BlameLine;
use reviu_core::domain::files::{FileBlame, FileContent, MAX_FILE_BYTES};
use reviu_core::domain::pull_request::Distance;
use reviu_core::domain::workspace::ChangeId;
use reviu_core::domain::workspace::CommitId;
use reviu_core::domain::workspace::DiffRange;
use reviu_core::domain::workspace::HistoryCommit;
use reviu_core::domain::workspace::Repo;
use reviu_core::domain::workspace::RepoPath as ReviewPath;
use reviu_core::domain::workspace::Revision;
use reviu_core::domain::workspace::StackGraph;
use reviu_core::domain::workspace::StackNode;
use reviu_core::domain::workspace::Workspace as ReviewWorkspace;
use reviu_core::domain::workspace::workspace_layout;
use reviu_core::domain::workspace::{RefsVersion, WorkspaceKind, WorkspaceLayout};
use reviu_core::ports::DiffTarget;
use reviu_core::ports::PortError;
use reviu_core::ports::Snapshot;

use super::patches::{CachedSection, PatchCache, SectionKey, split_sections};

const REVISION_LIMIT: usize = 100;
const STACK_LIMIT: usize = 4096;
const PREVIEW_HUGE_FILE_BYTES: u64 = 1024 * 1024;
const PREVIEW_MAX_PATHS: usize = 256;
const PREVIEW_MAX_BYTES: u64 = 8 * 1024 * 1024;
// gix's delta cache keeps up to 64 bases, so reading only smaller files keeps
// little.
const OWN_STORE_FILE_BYTES: u64 = 1024 * 1024;
const RENDER_THREADS: usize = 4;
const RENDER_ENTRIES_PER_THREAD: usize = 32;

type DiffKey = (JjCommitId, JjCommitId);

#[derive(Default)]
struct SharedDiffs {
    rendering: Arc<Mutex<()>>,
    in_flight: HashMap<DiffKey, Weak<OnceLock<ReviewDiff>>>,
}

impl SharedDiffs {
    fn join(&mut self, key: DiffKey) -> DiffRead {
        self.in_flight.retain(|_, cell| cell.strong_count() > 0);
        let pending = self.in_flight.entry(key).or_default();
        let result = pending.upgrade().unwrap_or_else(|| {
            let result = Arc::new(OnceLock::new());
            *pending = Arc::downgrade(&result);
            result
        });
        DiffRead {
            rendering: Arc::clone(&self.rendering),
            result,
        }
    }
}

struct DiffRead {
    rendering: Arc<Mutex<()>>,
    result: Arc<OnceLock<ReviewDiff>>,
}

impl DiffRead {
    fn finish(
        self,
        compute: impl FnOnce() -> Result<ReviewDiff, PortError>,
    ) -> Result<ReviewDiff, PortError> {
        // Full renders of distinct ranges can each need hundreds of MB. Only
        // these share the lane: snapshots and previews never wait behind them.
        if self.result.get().is_none() {
            let _render = self
                .rendering
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if self.result.get().is_none() {
                let _ = self.result.set(compute()?);
            }
        }
        Ok(Arc::unwrap_or_clone(self.result)
            .into_inner()
            .expect("completed diff"))
    }
}

pub(super) struct PreparedDiff {
    repo: Arc<ReadonlyRepo>,
    store_path: PathBuf,
    patches: Option<Arc<PatchCache>>,
    base: Commit,
    head: Commit,
    pub(super) range: DiffRange,
    read: DiffRead,
}

impl PreparedDiff {
    pub(super) fn full(self) -> Result<ReviewDiff, PortError> {
        let mut diff = self.read.finish(|| {
            compute_diff_between(
                &self.repo,
                &self.store_path,
                &self.range,
                &self.base,
                &self.head,
                self.patches.as_deref(),
            )
        })?;
        diff.range = self.range;
        Ok(diff)
    }

    pub(super) fn preview(&self) -> Option<ReviewDiff> {
        preview_diff(&self.repo, &self.range, &self.base, &self.head)
            .ok()
            .flatten()
    }
}

pub(super) struct Library {
    sessions: Mutex<HashMap<PathBuf, CachedSession>>,
    patches: Option<Arc<PatchCache>>,
}

struct CachedSession {
    repo: DirIdentity,
    working_copy: DirIdentity,
    session: Arc<Mutex<Session>>,
}

/// Linux can give a new directory the inode of one just deleted, so the inode
/// alone does not tell them apart.
#[derive(PartialEq, Eq)]
struct DirIdentity {
    file: FileIdentity,
    created: Option<SystemTime>,
}

impl DirIdentity {
    fn of(path: &Path) -> Result<Self, PortError> {
        let path = path.canonicalize()?;
        Ok(Self {
            created: std::fs::metadata(&path)?.created().ok(),
            file: FileIdentity::from_symlink_path(path)?,
        })
    }
}

struct Session {
    workspace: Workspace,
    repo: Arc<ReadonlyRepo>,
    settings: Arc<UserSettings>,
    extensions: Arc<RevsetExtensions>,
    id_prefix: IdPrefixContext,
    shared: SharedDiffs,
    loose: Option<(OperationId, Vec<ReviewWorkspace>)>,
}

#[derive(Clone, Copy)]
enum Head<'a> {
    WorkingCopy,
    Commit(&'a CommitId),
}

impl<'a> From<&'a ReviewWorkspace> for Head<'a> {
    fn from(workspace: &'a ReviewWorkspace) -> Self {
        match workspace.kind {
            WorkspaceKind::Checkout => Self::WorkingCopy,
            WorkspaceKind::Bookmark => Self::Commit(&workspace.head.commit),
        }
    }
}

impl Head<'_> {
    fn expression(self) -> Cow<'static, str> {
        match self {
            Self::WorkingCopy => Cow::Borrowed("@"),
            Self::Commit(id) => Cow::Owned(exact_commit_text(id.as_str())),
        }
    }

    fn snapshot(self, requested: Snapshot) -> Snapshot {
        match self {
            Self::WorkingCopy => requested,
            Self::Commit(_) => Snapshot::Skip,
        }
    }
}

impl Library {
    pub(super) fn new(patches: Option<PatchCache>) -> Self {
        Self {
            sessions: Mutex::new(HashMap::new()),
            patches: patches.map(Arc::new),
        }
    }

    pub(super) fn repo_at(&self, cwd: &Path) -> Result<Repo, PortError> {
        let root = main_repo_root(&workspace_root(cwd)?)?;
        let name = root
            .file_name()
            .and_then(|name| name.to_str())
            .map(str::to_string)
            .ok_or_else(|| {
                PortError::InvalidData(format!("repository root {} has no name", root.display()))
            })?;
        Ok(Repo { root, name })
    }

    pub(super) fn checkout_root(&self, cwd: &Path) -> Result<PathBuf, PortError> {
        workspace_root(cwd)
    }

    pub(super) fn workspaces(&self, path: &Path) -> Result<Vec<ReviewWorkspace>, PortError> {
        self.with_repo(path, Snapshot::Skip, |session| session.workspaces())
    }

    pub(super) fn prepare(
        &self,
        workspace: &ReviewWorkspace,
        target: DiffTarget<'_>,
        snapshot: Snapshot,
    ) -> Result<PreparedDiff, PortError> {
        let snapshot = match &target {
            DiffTarget::Task => snapshot,
            DiffTarget::Compare { base, head } => {
                super::validated_oid(base, "base")?;
                if let Some(head) = head {
                    super::validated_oid(head, "head")?;
                    Snapshot::Skip
                } else {
                    snapshot
                }
            }
        };
        let workspace_head = Head::from(workspace);
        self.with_repo(
            &workspace.path,
            workspace_head.snapshot(snapshot),
            |session| {
                let (base, head) = match target {
                    DiffTarget::Task => (
                        session.task_base(workspace_head)?,
                        session.single(&workspace_head.expression())?,
                    ),
                    DiffTarget::Compare { base, head } => (
                        session.commit_hex(base)?,
                        match head {
                            Some(head) => session.commit_hex(head)?,
                            None => session.single(&workspace_head.expression())?,
                        },
                    ),
                };
                let range = match target {
                    DiffTarget::Task => DiffRange {
                        base: our_commit(base.id()),
                        head: our_commit(head.id()),
                    },
                    DiffTarget::Compare {
                        base,
                        head: requested,
                    } => DiffRange {
                        base: base.clone(),
                        head: requested.cloned().unwrap_or_else(|| our_commit(head.id())),
                    },
                };
                let read = session.shared.join((base.id().clone(), head.id().clone()));
                Ok(PreparedDiff {
                    repo: Arc::clone(&session.repo),
                    store_path: session.workspace.repo_path().join("store"),
                    patches: self.patches.clone(),
                    base,
                    head,
                    range,
                    read,
                })
            },
        )
    }

    pub(super) fn file_at(
        &self,
        path: &Path,
        revision: &CommitId,
        file: &ReviewPath,
    ) -> Result<String, PortError> {
        self.with_repo(path, Snapshot::Skip, |session| {
            session.file_at(revision, file)
        })
    }

    pub(super) fn read_committed_file(
        &self,
        workspace: &ReviewWorkspace,
        file: &ReviewPath,
    ) -> Result<FileContent, PortError> {
        self.with_repo(&workspace.path, Snapshot::Skip, |session| {
            session.read_committed_file(&workspace.head.commit, file)
        })
    }

    pub(super) fn list_files(
        &self,
        workspace: &ReviewWorkspace,
        snapshot: Snapshot,
    ) -> Result<Vec<ReviewPath>, PortError> {
        let head = Head::from(workspace);
        self.with_repo(&workspace.path, head.snapshot(snapshot), |session| {
            session.list_files(head)
        })
    }

    pub(super) fn source_tree(
        &self,
        workspace: &ReviewWorkspace,
        revision: &CommitId,
        wanted: &dyn Fn(&str) -> bool,
    ) -> Result<Arc<dyn reviu_core::ports::SourceTree>, PortError> {
        super::validated_oid(revision, "revision")?;
        let (repo, commit) = self.with_repo(&workspace.path, Snapshot::Skip, |session| {
            Ok((Arc::clone(&session.repo), session.commit_hex(revision)?))
        })?;
        super::source_tree::build(&repo, &commit, wanted)
    }

    pub(super) fn revisions(
        &self,
        workspace: &ReviewWorkspace,
    ) -> Result<Vec<HistoryCommit>, PortError> {
        self.with_repo(&workspace.path, Snapshot::Skip, |session| {
            session.revisions(Head::from(workspace))
        })
    }

    pub(super) fn branches(&self, workspace: &ReviewWorkspace) -> Result<Vec<String>, PortError> {
        self.with_repo(&workspace.path, Snapshot::Skip, |session| {
            session.branches(Head::from(workspace))
        })
    }

    pub(super) fn distance(
        &self,
        workspace: &ReviewWorkspace,
        published: &CommitId,
    ) -> Result<Distance, PortError> {
        self.with_repo(&workspace.path, Snapshot::Skip, |session| {
            session.distance(Head::from(workspace), published)
        })
    }

    pub(super) fn layout(&self, path: &Path) -> Result<WorkspaceLayout, PortError> {
        self.with_repo(path, Snapshot::Skip, |session| session.layout())
    }

    /// The operation head alone, a directory read: no view or index to load,
    /// as a refresh would.
    pub(super) fn refs_version(&self, path: &Path) -> Result<RefsVersion, PortError> {
        let root = workspace_root(path)?;
        let session = self.session(&root)?;
        let session = session
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        Ok(RefsVersion::new(
            single_operation_head(session.workspace.repo_loader())?.hex(),
        ))
    }

    pub(super) fn stack(
        &self,
        workspace: &ReviewWorkspace,
        known: &[ReviewWorkspace],
    ) -> Result<Option<StackGraph>, PortError> {
        self.with_repo(&workspace.path, Snapshot::Skip, |session| {
            session.stack(Head::from(workspace), known)
        })
    }

    pub(super) fn blame(
        &self,
        workspace: &ReviewWorkspace,
        file: &ReviewPath,
        text: &str,
    ) -> Result<FileBlame, PortError> {
        self.with_repo(&workspace.path, Snapshot::Skip, |session| {
            session.blame(Head::from(workspace), file, text)
        })
    }

    fn with_repo<T>(
        &self,
        path: &Path,
        snapshot: Snapshot,
        body: impl FnOnce(&mut Session) -> Result<T, PortError>,
    ) -> Result<T, PortError> {
        let root = workspace_root(path)?;
        let session = self.session(&root)?;
        let mut session = session
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        session.refresh(snapshot)?;
        body(&mut session)
    }

    fn session(&self, root: &Path) -> Result<Arc<Mutex<Session>>, PortError> {
        let loader = default_workspace_loader_factory()
            .create(root)
            .map_err(load_error)?;
        let repo = DirIdentity::of(loader.repo_path())?;
        let working_copy = DirIdentity::of(&root.join(".jj/working_copy"))?;
        let mut sessions = self
            .sessions
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some(cached) = sessions.get(root)
            && cached.repo == repo
            && cached.working_copy == working_copy
        {
            return Ok(Arc::clone(&cached.session));
        }
        let session = Arc::new(Mutex::new(Session::open(loader.as_ref())?));
        sessions.insert(
            root.to_path_buf(),
            CachedSession {
                repo,
                working_copy,
                session: Arc::clone(&session),
            },
        );
        Ok(session)
    }
}

const WORKING_COPY_WAIT: Duration = Duration::from_secs(30);
const WORKING_COPY_POLL: Duration = Duration::from_millis(50);

/// jj-lib only offers a wait without a deadline for this lock
/// (`LocalWorkingCopy::start_mutation`), so a holder that never finishes would
/// stall every refresh. Waiting here first bounds that case; a holder that takes
/// the lock between this wait and jj-lib's own is still waited for.
fn wait_for_working_copy(workspace_root: &Path, wait: Duration) -> Result<(), PortError> {
    let path = workspace_root
        .join(".jj")
        .join("working_copy")
        .join("working_copy.lock");
    let deadline = Instant::now() + wait;
    loop {
        if FileLock::try_lock(path.clone())
            .map_err(repo_error)?
            .is_some()
        {
            return Ok(());
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Err(PortError::JjWorkingCopyBusy);
        }
        std::thread::sleep(left.min(WORKING_COPY_POLL));
    }
}

fn single_operation_head(loader: &RepoLoader) -> Result<OperationId, PortError> {
    let mut heads = loader
        .op_heads_store()
        .get_op_heads()
        .block_on()
        .map_err(repo_error)?;
    match heads.pop() {
        Some(head) if heads.is_empty() => Ok(head),
        Some(_) => Err(PortError::JjDivergentOperations),
        None => Err(invalid("jj has no operation head".into())),
    }
}

fn load_head(loader: &RepoLoader, head: &OperationId) -> Result<Arc<ReadonlyRepo>, PortError> {
    let operation = loader.load_operation(head).block_on().map_err(repo_error)?;
    loader.load_at(&operation).block_on().map_err(repo_error)
}

impl Session {
    fn open(loader: &dyn WorkspaceLoader) -> Result<Self, PortError> {
        let settings = settings_for(loader.workspace_root())?;
        let store_factories = default_backend_factories();
        let working_copy_factories = default_working_copy_factories();
        let workspace = loader
            .load(settings.as_ref(), &store_factories, &working_copy_factories)
            .map_err(load_error)?;
        let loader = workspace.repo_loader();
        let repo = load_head(loader, &single_operation_head(loader)?)?;
        Ok(Self {
            workspace,
            repo,
            settings,
            extensions: Arc::new(RevsetExtensions::default()),
            id_prefix: IdPrefixContext::default(),
            shared: SharedDiffs::default(),
            loose: None,
        })
    }

    fn refresh(&mut self, snapshot: Snapshot) -> Result<(), PortError> {
        let loader = self.workspace.repo_loader();
        let head = single_operation_head(loader)?;
        let _git_lock = if snapshot == Snapshot::Refresh {
            self.lock_git_import_export()?
        } else {
            None
        };
        if &head != self.repo.op_id() {
            self.repo = load_head(loader, &head)?;
        }
        if snapshot == Snapshot::Refresh {
            self.snapshot()?;
        }
        Ok(())
    }

    fn lock_git_import_export(&self) -> Result<Option<FileLock>, PortError> {
        let Ok(backend) = get_git_backend(self.repo.store()) else {
            return Ok(None);
        };
        match backend.open_git_repo_at_workdir(self.workspace.workspace_root()) {
            Ok(_) => {}
            Err(
                GitRepoAtWorkdirError::NotFound { .. } | GitRepoAtWorkdirError::Unrelated { .. },
            ) => return Ok(None),
            Err(error) => return Err(repo_error(error)),
        }
        let path = self.workspace.repo_path().join("git_import_export.lock");
        let lock = FileLock::try_lock(path)
            .map_err(repo_error)?
            .ok_or_else(|| invalid("jj is importing or exporting Git refs".into()))?;
        Ok(Some(lock))
    }

    fn snapshot(&mut self) -> Result<(), PortError> {
        let workspace_name = self.workspace.workspace_name().to_owned();
        let workspace_root = self.workspace.workspace_root().to_path_buf();
        wait_for_working_copy(&workspace_root, WORKING_COPY_WAIT)?;
        let mut locked = self
            .workspace
            .start_working_copy_mutation()
            .block_on()
            .map_err(repo_error)?;
        let working_copy = |repo: &ReadonlyRepo| {
            let id = repo
                .view()
                .get_wc_commit_id(&workspace_name)
                .ok_or_else(|| invalid("missing jj working-copy commit".into()))?;
            repo.store().get_commit(id).map_err(repo_error)
        };
        let mut wc_commit = working_copy(&self.repo)?;
        match WorkingCopyFreshness::check_stale(locked.locked_wc(), &wc_commit, &self.repo)
            .block_on()
            .map_err(repo_error)?
        {
            WorkingCopyFreshness::Fresh => {}
            WorkingCopyFreshness::Updated(operation) => {
                self.repo = self
                    .repo
                    .reload_at(&operation)
                    .block_on()
                    .map_err(repo_error)?;
                wc_commit = working_copy(&self.repo)?;
            }
            WorkingCopyFreshness::WorkingCopyStale | WorkingCopyFreshness::SiblingOperation => {
                return Err(PortError::JjStaleWorkingCopy);
            }
        }
        if &single_operation_head(self.repo.loader())? != self.repo.op_id() {
            return Err(PortError::JjStaleWorkingCopy);
        }
        let (new_tree, _) = {
            let matcher = auto_track_matcher(&self.settings, &workspace_root)?;
            let ignores = base_ignores(self.repo.store())?;
            let options = SnapshotOptions {
                base_ignores: ignores,
                progress: None,
                start_tracking_matcher: matcher.as_ref(),
                force_tracking_matcher: &NothingMatcher,
                max_new_file_size: max_new_file_size(&self.settings),
            };
            locked
                .locked_wc()
                .snapshot(&options)
                .block_on()
                .map_err(|error| invalid(error.to_string()))?
        };
        let unchanged = new_tree.tree_ids_and_labels() == wc_commit.tree().tree_ids_and_labels();
        if unchanged {
            locked
                .finish(self.repo.op_id().clone())
                .block_on()
                .map_err(|error| invalid(error.to_string()))?;
            return Ok(());
        }
        let mut tx = self.repo.start_transaction();
        tx.set_is_snapshot(true);
        tx.set_workspace_name(&workspace_name);
        let new_commit = tx
            .repo_mut()
            .rewrite_commit(&wc_commit)
            .set_tree(new_tree)
            .write()
            .block_on()
            .map_err(repo_error)?;
        tx.repo_mut()
            .set_wc_commit(workspace_name.clone(), new_commit.id().clone())
            .map_err(|error| invalid(error.to_string()))?;
        tx.repo_mut()
            .rebase_descendants()
            .block_on()
            .map_err(repo_error)?;
        if get_git_backend(self.repo.store()).is_ok() {
            jj_lib::git::reset_head(
                tx.repo_mut(),
                &workspace_name,
                &workspace_root,
                (Some(&wc_commit), &new_commit),
            )
            .block_on()
            .map_err(|error| invalid(error.to_string()))?;
            jj_lib::git::export_refs(tx.repo_mut()).map_err(|error| invalid(error.to_string()))?;
        }
        let repo = tx
            .commit("snapshot working copy")
            .block_on()
            .map_err(|error| invalid(error.to_string()))?;
        locked
            .finish(repo.op_id().clone())
            .block_on()
            .map_err(|error| invalid(error.to_string()))?;
        self.repo = repo;
        Ok(())
    }

    fn workspaces(&mut self) -> Result<Vec<ReviewWorkspace>, PortError> {
        let mut checkouts = self.checkouts()?;
        checkouts.extend_from_slice(self.loose_bookmarks()?);
        Ok(checkouts)
    }

    fn checkouts(&self) -> Result<Vec<ReviewWorkspace>, PortError> {
        let mut listed = Vec::new();
        for (name, commit_id) in self.repo.view().wc_commit_ids() {
            let commit = self.commit(commit_id)?;
            let path = self
                .repo
                .loader()
                .workspace_store()
                .get_workspace_path(name)
                .map_err(|error| invalid(error.to_string()))?
                .unwrap_or_else(|| self.workspace.workspace_root().to_path_buf());
            listed.push(review_workspace(
                name.as_str(),
                path,
                &commit,
                WorkspaceKind::Checkout,
            ));
        }
        listed.sort_by(|left, right| left.name.cmp(&right.name));
        Ok(listed)
    }

    fn loose_bookmarks(&mut self) -> Result<&[ReviewWorkspace], PortError> {
        if self
            .loose
            .as_ref()
            .is_none_or(|(operation, _)| operation != self.repo.op_id())
        {
            self.loose = Some((self.repo.op_id().clone(), self.list_loose_bookmarks()?));
        }
        Ok(self
            .loose
            .as_ref()
            .expect("loaded loose bookmarks")
            .1
            .as_slice())
    }

    fn list_loose_bookmarks(&self) -> Result<Vec<ReviewWorkspace>, PortError> {
        let view = self.repo.view();
        let mut names = BTreeMap::new();
        for (name, target) in view.local_bookmarks() {
            if let Some(Some(commit)) = target.as_resolved() {
                let first = names.entry(commit.clone()).or_insert(None);
                if !view
                    .wc_commit_ids()
                    .keys()
                    .any(|workspace| workspace.as_str() == name.as_str())
                    && first.is_none_or(|current| name.as_str() < current)
                {
                    *first = Some(name.as_str());
                }
            }
        }
        if names.is_empty() {
            return Ok(Vec::new());
        }
        let roots = self.parsed("::(trunk() | working_copies())")?;
        let expression = UserRevsetExpression::commits(names.keys().cloned().collect())
            .minus(&roots)
            .heads();
        let mut rows = Vec::new();
        let mut heads = self
            .evaluate(expression)
            .evaluate_to_commit_ids()
            .map_err(|error| invalid(error.to_string()))?;
        while let Some(id) = heads.next().block_on() {
            let id = id.map_err(|error| invalid(error.to_string()))?;
            if let Some(name) = names[&id] {
                rows.push(review_workspace(
                    name,
                    self.workspace.workspace_root().to_path_buf(),
                    &self.commit(&id)?,
                    WorkspaceKind::Bookmark,
                ));
            }
        }
        rows.sort_by(|left, right| left.name.cmp(&right.name));
        Ok(rows)
    }

    fn task_base(&self, head: Head<'_>) -> Result<Commit, PortError> {
        self.single(&format!("fork_point(trunk() | {})", head.expression()))
    }

    fn file_value(
        &self,
        revision: &CommitId,
        path: &RepoPath,
    ) -> Result<Merge<Option<TreeValue>>, PortError> {
        self.commit_hex(revision)?
            .tree()
            .path_value(path)
            .block_on()
            .map_err(repo_error)
    }

    fn file_at(&self, revision: &CommitId, file: &ReviewPath) -> Result<String, PortError> {
        let path = repo_path(file)?;
        let value = self.file_value(revision, &path)?;
        let Some(at_path) = value.as_resolved() else {
            return Err(invalid(format!("`{file}` is conflicted")));
        };
        let Some(TreeValue::File { id, .. }) = at_path else {
            return Err(invalid(format!("`{file}` is not a file")));
        };
        let bytes = self.read_blob(&path, id, u64::MAX)?;
        String::from_utf8(bytes).map_err(|error| {
            invalid(format!(
                "invalid UTF-8 in `{file}` at {}: {error}",
                revision.as_str()
            ))
        })
    }

    fn read_committed_file(
        &self,
        revision: &CommitId,
        file: &ReviewPath,
    ) -> Result<FileContent, PortError> {
        let path = repo_path(file)?;
        let value = self.file_value(revision, &path)?;
        let store = self.repo.store();
        match value.as_resolved() {
            Some(None) => Ok(FileContent::Missing),
            Some(Some(TreeValue::File { id, .. })) => Ok(FileContent::from_bytes(self.read_blob(
                &path,
                id,
                MAX_FILE_BYTES + 1,
            )?)),
            Some(Some(TreeValue::Symlink(id))) => {
                let target = store
                    .read_symlink(&path, id)
                    .block_on()
                    .map_err(repo_error)?;
                Ok(FileContent::from_bytes(target.into_bytes()))
            }
            _ => Err(invalid(format!(
                "`{file}` is not a regular file or symlink"
            ))),
        }
    }

    fn read_blob(&self, path: &RepoPath, id: &FileId, limit: u64) -> Result<Vec<u8>, PortError> {
        let mut bytes = Vec::new();
        self.repo
            .store()
            .read_file(path, id)
            .block_on()
            .map_err(repo_error)?
            .take(limit)
            .read_to_end(&mut bytes)
            .block_on()
            .map_err(repo_error)?;
        Ok(bytes)
    }

    fn list_files(&self, head: Head<'_>) -> Result<Vec<ReviewPath>, PortError> {
        let commit = self.single(&head.expression())?;
        let tree = commit.tree();
        let mut paths = Vec::new();
        let mut entries = tree.entries();
        while let Some((path, value)) = entries.next().block_on() {
            let value = value.map_err(repo_error)?;
            if value.is_tree() {
                continue;
            }
            if value.is_absent() {
                continue;
            }
            paths.push(ReviewPath::new(path.as_internal_file_string()));
        }
        paths.sort();
        paths.dedup();
        Ok(paths)
    }

    fn revisions(&self, head: Head<'_>) -> Result<Vec<HistoryCommit>, PortError> {
        let expression = format!("ancestors({}, {REVISION_LIMIT})", head.expression());
        let commits = self.commits(&expression)?;
        commits
            .into_iter()
            .take(REVISION_LIMIT)
            .map(|commit| {
                Ok(HistoryCommit {
                    commit: our_commit(commit.id()),
                    description: description_of(&commit),
                    parents: commit.parent_ids().iter().map(our_commit).collect(),
                })
            })
            .collect()
    }

    fn branches(&self, head: Head<'_>) -> Result<Vec<String>, PortError> {
        let head = head.expression();
        let nearest = self.commits(&format!("heads((trunk()..{head}) & bookmarks())"))?;
        let mut names = Vec::new();
        for commit in nearest {
            names.extend(local_bookmarks(&self.repo, commit.id())?);
        }
        Ok(names)
    }

    fn distance(&self, head: Head<'_>, published: &CommitId) -> Result<Distance, PortError> {
        let checkout = matches!(head, Head::WorkingCopy);
        let head = head.expression();
        // Not `exactly`, which fails when the commit was never fetched.
        let published = super::validated_oid(published, "published")?;
        let published = format!("commit_id(\"{published}\")");
        if self
            .commits(&format!("present({published}) & ::{head}"))?
            .is_empty()
        {
            return Ok(Distance::Different);
        }
        let tip = self.single(&head)?;
        // An empty working copy without a description is only where the next change goes.
        let unwritten = checkout
            && tip.description().is_empty()
            && tip.parent_ids().len() == 1
            && tip
                .is_empty(self.repo.index())
                .block_on()
                .map_err(repo_error)?;
        let ahead = self
            .commits(&format!("{published}..{head}"))?
            .iter()
            .filter(|commit| !(unwritten && commit.id() == tip.id()))
            .count();
        Ok(if ahead > 0 {
            Distance::Ahead(ahead)
        } else {
            Distance::Same
        })
    }

    fn layout(&mut self) -> Result<WorkspaceLayout, PortError> {
        let trunk = self.single("trunk()")?;
        let checkouts = self.checkouts()?;
        let stacking: Vec<_> = checkouts
            .iter()
            .filter(|workspace| !workspace.is_default)
            .cloned()
            .collect();
        let trunk_id = our_commit(trunk.id());
        let expression = format!("::working_copies() ~ ::{}", exact_commit(trunk.id()));
        let nodes = self.stack_nodes(self.parsed(&expression)?, &checkouts)?;
        let mut layout = workspace_layout(&trunk_id, &stacking, &checkouts, &nodes);
        // A truncated read can end a chain early, which looks like a fork point.
        if nodes.len() > STACK_LIMIT {
            layout.bookmarks.clear();
        }

        let loose = self.loose_bookmarks()?.to_vec();
        if !loose.is_empty() {
            let heads = loose
                .iter()
                .map(|workspace| {
                    JjCommitId::try_from_hex(workspace.head.commit.as_str())
                        .expect("listed jj commit id")
                })
                .collect();
            let expression = UserRevsetExpression::commits(heads)
                .ancestors()
                .minus(&UserRevsetExpression::commits(vec![trunk.id().clone()]).ancestors());
            let nodes = self.stack_nodes(expression, &[])?;
            if nodes.len() <= STACK_LIMIT {
                layout
                    .bookmarks
                    .extend(workspace_layout(&trunk_id, &[], &loose, &nodes).bookmarks);
            }
        }
        layout.refs = Some(self.refs_version());
        Ok(layout)
    }

    /// Any operation can move a bookmark, and one that moves none (a
    /// snapshot) also moves a head, which reads the layout anyway.
    fn refs_version(&self) -> RefsVersion {
        RefsVersion::new(self.repo.op_id().hex())
    }

    fn stack(
        &self,
        head: Head<'_>,
        known: &[ReviewWorkspace],
    ) -> Result<Option<StackGraph>, PortError> {
        let base = self.task_base(head)?;
        let head = self.single(&head.expression())?;
        let trunk = self.single("trunk()")?;
        let head_id = our_commit(head.id());
        let base_id = our_commit(base.id());
        if head_id == base_id {
            return Ok(None);
        }
        let workspaces = if known.is_empty() {
            self.checkouts()?
        } else {
            known
                .iter()
                .filter(|workspace| workspace.kind == WorkspaceKind::Checkout)
                .cloned()
                .collect()
        };
        let expression = format!(
            "({base}..{head}) | (({base}..{head}):: & ::(bookmarks() | working_copies()))",
            base = exact_commit(base.id()),
            head = exact_commit(head.id()),
        );
        let nodes = self.stack_nodes(self.parsed(&expression)?, &workspaces)?;
        if nodes.len() > STACK_LIMIT {
            return Ok(None);
        }
        Ok(Some(StackGraph {
            base: base_id,
            base_name: trunk_name(&self.repo, trunk.id())?,
            base_refs: local_bookmarks(&self.repo, base.id())?,
            head: head_id,
            nodes,
        }))
    }

    fn blame(&self, head: Head<'_>, file: &ReviewPath, text: &str) -> Result<FileBlame, PortError> {
        let working_copy = matches!(head, Head::WorkingCopy);
        if text.is_empty() {
            return Ok(if working_copy {
                FileBlame::uncommitted(text)
            } else {
                FileBlame::new(Vec::new(), Vec::new())
            });
        }
        let repo_path = repo_path(file)?;
        let commit = self.single(&head.expression())?;
        let present = commit
            .tree()
            .path_value(repo_path.as_ref())
            .block_on()
            .map_err(repo_error)?
            .is_present();
        if !present {
            return if working_copy {
                Ok(FileBlame::uncommitted(text))
            } else {
                Err(invalid(format!("`{file}` is not present at the bookmark")))
            };
        }
        let mut annotator = FileAnnotator::from_commit(&commit, repo_path.as_ref())
            .block_on()
            .map_err(repo_error)?;
        let expression = self.parsed(&format!("::{}", head.expression()))?;
        let domain = expression
            .resolve_user_expression(
                self.repo.as_ref(),
                &default_symbol_resolver(
                    self.repo.as_ref(),
                    self.extensions.symbol_resolvers(),
                    &self.id_prefix,
                ),
            )
            .map_err(|error| invalid(format!("{error:?}")))?;
        let (domain, _) = domain.into_inner();
        annotator
            .compute(self.repo.as_ref(), &domain)
            .block_on()
            .map_err(|error| invalid(error.to_string()))?;
        let annotation = annotator.to_annotation();
        let wc = commit.id();
        let mut displayed = text.split_inclusive('\n');
        let mut entries = Vec::new();
        let mut entry_by_commit: std::collections::BTreeMap<Option<String>, u32> =
            std::collections::BTreeMap::new();
        let mut lines = Vec::new();
        for (origin, line) in annotation.lines() {
            let line = String::from_utf8_lossy(line);
            let shown = displayed.next().unwrap_or("");
            if shown != line.as_ref() {
                return Err(invalid(
                    "jj annotation does not match the displayed text".into(),
                ));
            }
            let commit = origin
                .map_err(|stopped| invalid(format!("blame stopped at {}", stopped.id().hex())))?;
            let uncommitted =
                working_copy && commit.id() == wc && commit.description().trim().is_empty();
            let key = if uncommitted {
                None
            } else {
                Some(commit.id().hex())
            };
            let entry = if let Some(entry) = entry_by_commit.get(&key).copied() {
                entry
            } else {
                let blame_line = if uncommitted {
                    BlameLine {
                        commit: None,
                        author: String::new(),
                        time: None,
                        summary: String::new(),
                    }
                } else {
                    BlameLine {
                        commit: Some(our_commit(commit.id())),
                        author: commit.author().name.replace('\0', "␀").replace('\n', " "),
                        time: Some(commit.author().timestamp.timestamp.0 / 1000),
                        summary: commit
                            .description()
                            .lines()
                            .next()
                            .unwrap_or("")
                            .replace('\0', "␀"),
                    }
                };
                let index = u32::try_from(entries.len())
                    .map_err(|_| invalid("jj blame has too many entries".to_string()))?;
                entries.push(blame_line);
                entry_by_commit.insert(key, index);
                index
            };
            lines.push(entry);
        }
        if displayed.next().is_some() {
            return Err(invalid(
                "jj annotation does not match the displayed text".into(),
            ));
        }
        Ok(FileBlame::new(lines, entries))
    }

    fn stack_nodes(
        &self,
        expression: Arc<UserRevsetExpression>,
        workspaces: &[ReviewWorkspace],
    ) -> Result<Vec<StackNode>, PortError> {
        let mut commits = self
            .evaluate(expression)
            .evaluate_to_commits()
            .map_err(|error| invalid(error.to_string()))?
            .take(STACK_LIMIT + 1);
        let mut nodes = Vec::new();
        while let Some(commit) = commits.next().block_on() {
            let commit = commit.map_err(|error| invalid(error.to_string()))?;
            let id = our_commit(commit.id());
            let refs = local_bookmarks(&self.repo, commit.id())?;
            let node_workspaces = workspaces
                .iter()
                .filter(|workspace| workspace.head.commit == id)
                .map(|workspace| workspace.name.clone())
                .collect();
            nodes.push(StackNode {
                commit: id,
                parents: commit.parent_ids().iter().map(our_commit).collect(),
                description: commit
                    .description()
                    .lines()
                    .next()
                    .unwrap_or("")
                    .to_string(),
                refs,
                workspaces: node_workspaces,
                empty: commit
                    .is_empty(self.repo.index())
                    .block_on()
                    .map_err(repo_error)?,
            });
        }
        Ok(nodes)
    }

    fn commits(&self, expression: &str) -> Result<Vec<Commit>, PortError> {
        let evaluator = self.evaluate(self.parsed(expression)?);
        evaluator
            .evaluate_to_commits()
            .map_err(|error| invalid(error.to_string()))?
            .try_collect()
            .block_on()
            .map_err(|error| invalid(error.to_string()))
    }

    fn single(&self, expression: &str) -> Result<Commit, PortError> {
        let mut commits = self.commits(expression)?;
        if commits.len() != 1 {
            return Err(invalid(format!(
                "`{expression}` resolved to {} commits",
                commits.len()
            )));
        }
        Ok(commits.pop().expect("one commit"))
    }

    fn commit_hex(&self, id: &CommitId) -> Result<Commit, PortError> {
        self.single(&exact_commit_text(id.as_str()))
    }

    fn commit(&self, id: &JjCommitId) -> Result<Commit, PortError> {
        self.repo.store().get_commit(id).map_err(repo_error)
    }

    fn evaluate(&self, expression: Arc<UserRevsetExpression>) -> RevsetExpressionEvaluator<'_> {
        RevsetExpressionEvaluator::new(
            self.repo.as_ref(),
            Arc::clone(&self.extensions),
            &self.id_prefix,
            expression,
        )
    }

    fn parsed(&self, expression: &str) -> Result<Arc<UserRevsetExpression>, PortError> {
        let aliases = revset_aliases(&self.settings)?;
        let email = self.settings.get_string("user.email").unwrap_or_default();
        let now = jj_lib::backend::Timestamp::now()
            .to_zoned()
            .map_err(|_| invalid("the clock is out of range".into()))?;
        let converter = path_converter(self.workspace.workspace_root());
        let workspace_name = self.workspace.workspace_name();
        let workspace = RevsetWorkspaceContext {
            path_converter: &converter,
            workspace_name,
        };
        let context = RevsetParseContext {
            aliases_map: &aliases,
            local_variables: HashMap::new(),
            user_email: &email,
            current_time: now,
            default_ignored_remote: None,
            fileset_aliases_map: &jj_lib::fileset::FilesetAliasesMap::new(),
            extensions: &self.extensions,
            workspace: Some(workspace),
        };
        jj_lib::revset::parse(&mut RevsetDiagnostics::new(), expression, &context)
            .map_err(|error| invalid(error.to_string()))
    }
}

fn compute_diff_between(
    repo: &ReadonlyRepo,
    store_path: &Path,
    range: &DiffRange,
    base_commit: &Commit,
    head_commit: &Commit,
    patches: Option<&PatchCache>,
) -> Result<ReviewDiff, PortError> {
    let before = base_commit.tree();
    let after = head_commit.tree();
    let mut copies = CopyRecords::default();
    // The Git backend finds renames in the first tree of a conflicted commit only, which can
    // pair a deletion with a file that did not change in the merged tree.
    if !base_commit.has_conflict() && !head_commit.has_conflict() {
        copies.add_records(super::copies::copy_records(repo, base_commit, head_commit)?);
    }
    let (patch, fingerprints) =
        cached_git_diff(repo, store_path, &before, &after, &copies, patches)?;
    let diff = diff_from_patch(range, &patch, &fingerprints)?;
    if diff.files.len() != fingerprints.len() {
        return Err(invalid(format!(
            "jj rendered {} files for {} sections",
            diff.files.len(),
            fingerprints.len()
        )));
    }
    Ok(diff)
}

fn preview_diff(
    repo: &ReadonlyRepo,
    range: &DiffRange,
    base_commit: &Commit,
    head_commit: &Commit,
) -> Result<Option<ReviewDiff>, PortError> {
    if base_commit.has_conflict() || head_commit.has_conflict() {
        return Ok(None);
    }
    let Ok(git_repo) = get_git_repo(repo.store()) else {
        return Ok(None);
    };
    let before = base_commit.tree();
    let after = head_commit.tree();
    let mut partial = false;
    let mut small_paths = Vec::new();
    let mut small_bytes = 0u64;
    // Bound blob lookups, not jj's own directory traversal: jj can buffer a
    // whole directory before the first entry arrives.
    let mut entries = before.diff(&after, &EverythingMatcher).enumerate();
    while let Some((index, entry)) = entries.next().block_on() {
        if index == PREVIEW_MAX_PATHS {
            partial = true;
            break;
        }
        let path = entry.path;
        let values = entry.values.map_err(repo_error)?;
        let before_bytes = regular_file_size(&git_repo, &values.before)?;
        let after_bytes = regular_file_size(&git_repo, &values.after)?;
        if before_bytes.max(after_bytes) > PREVIEW_HUGE_FILE_BYTES {
            partial = true;
            continue;
        }
        let bytes = before_bytes.saturating_add(after_bytes);
        if small_bytes.saturating_add(bytes) > PREVIEW_MAX_BYTES {
            partial = true;
            break;
        }
        small_bytes = small_bytes.saturating_add(bytes);
        small_paths.push(path);
    }
    if !partial || small_paths.is_empty() {
        return Ok(None);
    }
    let matcher = FilesMatcher::new(&small_paths);
    let copies = CopyRecords::default();
    let patch = git_diff(repo, &before, &after, &matcher, &copies)?;
    let diff = diff_from_patch(range, &patch, &[])?;
    if diff.files.is_empty() {
        return Ok(None);
    }
    Ok(Some(diff))
}

fn regular_file_size(
    git_repo: &gix::Repository,
    value: &Merge<Option<TreeValue>>,
) -> Result<u64, PortError> {
    let Some(resolved) = value.as_resolved() else {
        return Err(invalid("conflicted tree value".into()));
    };
    let Some(TreeValue::File { id, .. }) = resolved else {
        return Ok(0);
    };
    let oid = gix::ObjectId::try_from(id.as_bytes()).map_err(|error| invalid(error.to_string()))?;
    let header = git_repo
        .find_header(oid)
        .map_err(|error| invalid(error.to_string()))?;
    Ok(header.size())
}

fn diff_from_patch(
    range: &DiffRange,
    patch: &str,
    fingerprints: &[u64],
) -> Result<ReviewDiff, PortError> {
    let files = parse_git_patch_with_fingerprints(patch, fingerprints)
        .map_err(|error| invalid(format!("invalid git patch: {error}")))?;
    Ok(ReviewDiff {
        range: range.clone(),
        files,
    })
}

/// The store that reads `entries`' files. gix keeps the old side of a large
/// file as a delta base, and the session's store would hold it for as long as
/// Reviu runs, so large files get a store of their own. Opening one loads the
/// pack indexes again, which costs more than rendering small files.
fn render_store(
    repo: &ReadonlyRepo,
    store_path: &Path,
    entries: &[CopiesTreeDiffEntry],
) -> Result<Arc<Store>, PortError> {
    let Ok(git_repo) = get_git_repo(repo.store()) else {
        return Ok(Arc::clone(repo.store()));
    };
    if !reads_large_file(&git_repo, entries)? {
        return Ok(Arc::clone(repo.store()));
    }
    let backend = default_backend_factories()
        .load_backend(repo.settings(), store_path)
        .map_err(|error| invalid(error.to_string()))?;
    Ok(Store::new(
        backend,
        Signer::new(None, Vec::new()),
        repo.store().merge_options().clone(),
    ))
}

fn reads_large_file(
    git_repo: &gix::Repository,
    entries: &[CopiesTreeDiffEntry],
) -> Result<bool, PortError> {
    for entry in entries {
        let Ok(values) = &entry.values else {
            continue;
        };
        for value in values.before.iter().chain(values.after.iter()) {
            let Some(TreeValue::File { id, .. }) = value else {
                continue;
            };
            let oid = gix::ObjectId::try_from(id.as_bytes())
                .map_err(|error| invalid(error.to_string()))?;
            let header = git_repo
                .find_header(oid)
                .map_err(|error| invalid(error.to_string()))?;
            if header.size() > OWN_STORE_FILE_BYTES {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// The same patch as [`git_diff`] over every path, with only the sections
/// the cache lacks rendered, and each section's fingerprint.
fn cached_git_diff(
    repo: &ReadonlyRepo,
    store_path: &Path,
    before: &MergedTree,
    after: &MergedTree,
    copies: &CopyRecords,
    patches: Option<&PatchCache>,
) -> Result<(String, Vec<u64>), PortError> {
    let entries: Vec<CopiesTreeDiffEntry> = before
        .diff_with_copies(after, &EverythingMatcher, copies)
        .collect()
        .block_on();
    let keys: Vec<Option<SectionKey>> = entries.iter().map(SectionKey::of).collect();
    let cached: Vec<Option<CachedSection>> = keys
        .iter()
        .map(|key| {
            key.as_ref()
                .zip(patches)
                .and_then(|(key, patches)| patches.get(key))
        })
        .collect();
    let missing: Vec<CopiesTreeDiffEntry> = entries
        .into_iter()
        .zip(&cached)
        .filter_map(|(entry, section)| section.is_none().then_some(entry))
        .collect();
    let expected = missing.len();
    let store = render_store(repo, store_path, &missing)?;
    let rendered = git_diff_in_parallel(&store, before, after, missing)?;
    let fresh = split_sections(&rendered);
    if fresh.len() != expected {
        return Err(invalid(format!(
            "jj rendered {} patch sections for {expected} paths",
            fresh.len()
        )));
    }
    let mut fresh = fresh.into_iter();
    let mut patch = String::new();
    let mut fingerprints = Vec::with_capacity(keys.len());
    for (key, section) in keys.iter().zip(cached) {
        if let Some(section) = section {
            patch.push_str(&section.text);
            fingerprints.push(section.fingerprint);
            continue;
        }
        let section = fresh.next().expect("one section per missing path");
        let fingerprint = fnv1a_64(section.as_bytes());
        if let (Some(key), Some(patches)) = (key, patches) {
            patches.put(key, section, fingerprint);
        }
        patch.push_str(section);
        fingerprints.push(fingerprint);
    }
    Ok((patch, fingerprints))
}

/// jj renders each path on its own, so the parts join into the same text.
fn git_diff_in_parallel(
    store: &Arc<Store>,
    before: &MergedTree,
    after: &MergedTree,
    mut entries: Vec<CopiesTreeDiffEntry>,
) -> Result<String, PortError> {
    let threads = std::thread::available_parallelism()
        .map_or(1, usize::from)
        .min(RENDER_THREADS);
    let size = entries
        .len()
        .div_ceil(threads)
        .max(RENDER_ENTRIES_PER_THREAD);
    let mut parts = Vec::with_capacity(threads);
    while entries.len() > size {
        let rest = entries.split_off(size);
        parts.push(std::mem::replace(&mut entries, rest));
    }
    if parts.is_empty() {
        return git_diff_entries(store, before, after, entries);
    }
    std::thread::scope(|scope| {
        let others: Vec<_> = parts
            .into_iter()
            .map(|part| {
                std::thread::Builder::new()
                    .spawn_scoped(scope, || git_diff_entries(store, before, after, part))
            })
            .collect();
        let last = git_diff_entries(store, before, after, entries);
        // Join them all before reporting an error: the scope panics if a thread
        // nobody joined did.
        let mut rendered: Vec<_> = others
            .into_iter()
            .map(|thread| {
                thread
                    .map_err(|error| invalid(error.to_string()))?
                    .join()
                    .map_err(|_| invalid("a diff thread stopped".into()))?
            })
            .collect();
        rendered.push(last);
        rendered.into_iter().collect()
    })
}

fn git_diff_entries(
    store: &Arc<Store>,
    before: &MergedTree,
    after: &MergedTree,
    entries: Vec<CopiesTreeDiffEntry>,
) -> Result<String, PortError> {
    if entries.is_empty() {
        return Ok(String::new());
    }
    let materialize = ConflictMaterializeOptions {
        marker_style: ConflictMarkerStyle::Diff,
        marker_len: None,
        merge: store.merge_options().clone(),
    };
    let mut buffer = Vec::new();
    let mut formatter = PlainTextFormatter::new(&mut buffer);
    show_git_diff(
        &mut formatter,
        store,
        futures::stream::iter(entries).boxed(),
        Diff {
            before: before.labels(),
            after: after.labels(),
        },
        &unified_options(),
        &materialize,
    )
    .block_on()
    .map_err(|error| invalid(error.to_string()))?;
    String::from_utf8(buffer).map_err(|error| invalid(format!("diff is not UTF-8: {error}")))
}

fn unified_options() -> UnifiedDiffOptions {
    UnifiedDiffOptions {
        context: 3,
        show_path_prefix: true,
        line_diff: LineDiffOptions::default(),
    }
}

fn git_diff(
    repo: &ReadonlyRepo,
    before: &MergedTree,
    after: &MergedTree,
    matcher: &dyn Matcher,
    copies: &CopyRecords,
) -> Result<String, PortError> {
    let converter = RepoPathUiConverter::Fs {
        cwd: PathBuf::from("/"),
        base: PathBuf::from("/"),
    };
    let renderer = DiffRenderer::new(
        repo,
        &converter,
        ConflictMarkerStyle::Diff,
        vec![DiffFormat::Git(Box::new(unified_options()))],
    );
    let mut buffer = Vec::new();
    let mut formatter = PlainTextFormatter::new(&mut buffer);
    renderer
        .show_diff(
            &Ui::null(),
            &mut formatter,
            Diff { before, after },
            matcher,
            copies,
            80,
        )
        .block_on()
        .map_err(|error| invalid(error.to_string()))?;
    String::from_utf8(buffer).map_err(|error| invalid(format!("diff is not UTF-8: {error}")))
}

fn review_workspace(
    name: &str,
    path: PathBuf,
    commit: &Commit,
    kind: WorkspaceKind,
) -> ReviewWorkspace {
    ReviewWorkspace {
        name: name.to_string(),
        path,
        head: revision_of(commit),
        is_default: kind == WorkspaceKind::Checkout && name == WorkspaceName::DEFAULT.as_str(),
        kind,
        active_at: Some(commit.committer().timestamp.timestamp.0 / 1000),
    }
}

fn revision_of(commit: &Commit) -> Revision {
    Revision {
        commit: our_commit(commit.id()),
        change: ChangeId::new(commit.change_id().hex()),
        description: description_of(commit),
    }
}

/// jj stores a trailing newline that its template `description()` omits.
fn description_of(commit: &Commit) -> String {
    let description = commit.description();
    description
        .strip_suffix('\n')
        .unwrap_or(description)
        .to_string()
}

fn our_commit(id: &JjCommitId) -> CommitId {
    CommitId::new(id.hex())
}

fn exact_commit(id: &JjCommitId) -> String {
    exact_commit_text(&id.hex())
}

fn exact_commit_text(id: &str) -> String {
    format!("exactly(commit_id(\"{id}\"), 1)")
}

fn trunk_name(repo: &ReadonlyRepo, id: &JjCommitId) -> Result<String, PortError> {
    let mut names = local_bookmarks(repo, id)?;
    names.sort();
    names.dedup();
    let name = if names.iter().any(|name| name == "main") {
        "main"
    } else if names.iter().any(|name| name == "master") {
        "master"
    } else if names.len() == 1 {
        names[0].as_str()
    } else {
        "trunk"
    };
    Ok(name.to_string())
}

fn local_bookmarks(repo: &ReadonlyRepo, id: &JjCommitId) -> Result<Vec<String>, PortError> {
    let mut names = Vec::new();
    for (name, target) in repo.view().local_bookmarks() {
        if target.as_resolved().is_none() {
            continue;
        }
        if target.present_adds().any(|added| added == id) {
            names.push(name.as_str().to_string());
        }
    }
    Ok(names)
}

fn repo_path(path: &ReviewPath) -> Result<RepoPathBuf, PortError> {
    RepoPathBuf::from_internal_string(path.as_str()).map_err(|error| invalid(error.to_string()))
}

fn auto_track_matcher(settings: &UserSettings, root: &Path) -> Result<Box<dyn Matcher>, PortError> {
    let pattern = settings
        .get_string("snapshot.auto-track")
        .unwrap_or_else(|_| "all()".to_string());
    if pattern == "all()" {
        return Ok(Box::new(EverythingMatcher));
    }
    if pattern == "none()" {
        return Ok(Box::new(NothingMatcher));
    }
    let converter = path_converter(root);
    let aliases = jj_lib::fileset::FilesetAliasesMap::new();
    let context = FilesetParseContext {
        aliases_map: &aliases,
        path_converter: &converter,
    };
    let expression = jj_lib::fileset::parse(&mut FilesetDiagnostics::new(), &pattern, &context)
        .map_err(|error| invalid(error.to_string()))?;
    Ok(expression.to_matcher())
}

fn base_ignores(store: &jj_lib::store::Store) -> Result<Arc<GitIgnoreFile>, PortError> {
    let mut ignores = GitIgnoreFile::empty();
    if let Ok(backend) = get_git_backend(store) {
        let exclude = backend.git_repo_path().join("info").join("exclude");
        ignores = ignores
            .chain_with_file(RepoPath::root(), exclude)
            .map_err(ignore_error)?;
    }
    Ok(ignores)
}

fn max_new_file_size(settings: &UserSettings) -> u64 {
    let Ok(text) = settings.get_string("snapshot.max-new-file-size") else {
        return 1024 * 1024;
    };
    parse_byte_size(&text).unwrap_or(1024 * 1024)
}

fn parse_byte_size(text: &str) -> Option<u64> {
    let text = text.trim();
    if text == "0" {
        return Some(u64::MAX);
    }
    let (number, unit) = text
        .find(|char: char| !char.is_ascii_digit())
        .map(|index| text.split_at(index))
        .unwrap_or((text, ""));
    let number = number.parse::<u64>().ok()?;
    let scale = match unit.trim() {
        "" | "B" => 1,
        "KiB" => 1024,
        "MiB" => 1024 * 1024,
        "GiB" => 1024 * 1024 * 1024,
        _ => return None,
    };
    number.checked_mul(scale)
}

fn settings_for(root: &Path) -> Result<Arc<UserSettings>, PortError> {
    let mut env = ConfigEnv::from_environment();
    let mut raw = config_from_environment(default_config_layers());
    env.reload_user_config(&mut raw)
        .map_err(|error| invalid(format!("{error:?}")))?;
    env.reset_repo_path(root);
    env.reload_repo_config(&Ui::null(), &mut raw)
        .map_err(|error| invalid(format!("{error:?}")))?;
    env.reset_workspace_path(root);
    env.reload_workspace_config(&Ui::null(), &mut raw)
        .map_err(|error| invalid(format!("{error:?}")))?;
    let stacked = env
        .resolve_config(&raw)
        .map_err(|error| invalid(error.to_string()))?;
    UserSettings::from_config_and_home_dir(stacked, env.home_dir().map(Path::to_path_buf))
        .map(Arc::new)
        .map_err(config_error)
}

fn revset_aliases(settings: &UserSettings) -> Result<jj_lib::revset::RevsetAliasesMap, PortError> {
    jj_cli::cli_util::load_revset_aliases(&Ui::null(), settings.config())
        .map_err(|error| invalid(format!("{error:?}")))
}

fn path_converter(root: &Path) -> RepoPathUiConverter {
    RepoPathUiConverter::Fs {
        cwd: root.to_path_buf(),
        base: root.to_path_buf(),
    }
}

fn main_repo_root(workspace_root: &Path) -> Result<PathBuf, PortError> {
    let dot_jj = workspace_root.join(".jj");
    let marker = dot_jj.join("repo");
    let metadata = std::fs::metadata(&marker)?;
    let repo_dir = if metadata.is_dir() {
        std::fs::canonicalize(&marker)?
    } else if metadata.is_file() {
        let pointer = std::fs::read_to_string(&marker)?;
        let pointer = pointer.trim();
        if pointer.is_empty() {
            return Err(invalid(format!(
                "empty repository pointer in {}",
                marker.display()
            )));
        }
        let pointed = Path::new(pointer);
        let resolved = if pointed.is_absolute() {
            pointed.to_path_buf()
        } else {
            dot_jj.join(pointed)
        };
        std::fs::canonicalize(resolved)?
    } else {
        return Err(invalid(format!(
            "{} is neither a directory nor a file",
            marker.display()
        )));
    };
    repo_dir
        .parent()
        .and_then(Path::parent)
        .map(Path::to_path_buf)
        .ok_or_else(|| {
            invalid(format!(
                "repository directory {} has no main workspace root",
                repo_dir.display()
            ))
        })
}

fn workspace_root(cwd: &Path) -> Result<PathBuf, PortError> {
    let mut current = std::fs::canonicalize(cwd).unwrap_or_else(|_| cwd.to_path_buf());
    loop {
        if current.join(".jj").is_dir() {
            return Ok(current);
        }
        if !current.pop() {
            return Err(PortError::NotARepo(cwd.to_path_buf()));
        }
    }
}

fn load_error(error: WorkspaceLoadError) -> PortError {
    match error {
        WorkspaceLoadError::NoWorkspaceHere(path) | WorkspaceLoadError::RepoDoesNotExist(path) => {
            PortError::NotARepo(path)
        }
        other => invalid(other.to_string()),
    }
}

fn repo_error(error: impl std::fmt::Display) -> PortError {
    invalid(error.to_string())
}

fn config_error(error: ConfigGetError) -> PortError {
    invalid(error.to_string())
}

fn ignore_error(error: GitIgnoreError) -> PortError {
    invalid(error.to_string())
}

fn invalid(text: String) -> PortError {
    PortError::InvalidData(text)
}

/// The repository at `root` with two of its commits, loaded as a diff reads them.
#[cfg(test)]
pub(super) fn commit_pair(
    root: &Path,
    base: &CommitId,
    head: &CommitId,
) -> Result<(Arc<ReadonlyRepo>, Commit, Commit), PortError> {
    let loader = default_workspace_loader_factory()
        .create(root)
        .map_err(load_error)?;
    let session = Session::open(loader.as_ref())?;
    Ok((
        Arc::clone(&session.repo),
        session.commit_hex(base)?,
        session.commit_hex(head)?,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn working_copy_dir() -> (tempfile::TempDir, PathBuf) {
        let tmp = tempfile::tempdir().unwrap();
        let state = tmp.path().join(".jj").join("working_copy");
        std::fs::create_dir_all(&state).unwrap();
        let lock = state.join("working_copy.lock");
        (tmp, lock)
    }

    #[test]
    fn a_held_working_copy_lock_fails_the_wait_at_its_deadline() {
        let (root, lock) = working_copy_dir();
        let _held = FileLock::lock(lock).unwrap();

        let started = Instant::now();
        let result = wait_for_working_copy(root.path(), Duration::from_millis(120));

        assert!(matches!(result, Err(PortError::JjWorkingCopyBusy)));
        assert!(started.elapsed() >= Duration::from_millis(120));
    }

    #[test]
    fn the_wait_ends_when_the_working_copy_lock_is_released() {
        let (root, lock) = working_copy_dir();
        let held = FileLock::lock(lock).unwrap();
        let holder = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(150));
            drop(held);
        });

        let result = wait_for_working_copy(root.path(), Duration::from_secs(30));

        holder.join().unwrap();
        assert!(result.is_ok());
    }

    #[test]
    fn a_free_working_copy_lock_does_not_wait() {
        let (root, _) = working_copy_dir();

        assert!(wait_for_working_copy(root.path(), Duration::ZERO).is_ok());
    }

    #[cfg(unix)]
    fn assert_session_reopens_after_symlink_target_replacement(directory: &str) {
        use std::{fs, os::unix::fs::symlink, process::Command};

        let tmp = tempfile::tempdir().unwrap();
        let output = Command::new("jj")
            .args(["git", "init", "--no-colocate", "ws"])
            .current_dir(tmp.path())
            .output();
        let output = match output {
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return,
            output => output.unwrap(),
        };
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        let root = tmp.path().join("ws");
        let link = root.join(".jj").join(directory);
        let target = tmp.path().join("target");
        let retired = tmp.path().join("retired");
        fs::rename(&link, &target).unwrap();
        symlink(&target, &link).unwrap();
        let library = Library::new(None);
        let before = library.session(&root).unwrap();
        assert!(Arc::ptr_eq(&before, &library.session(&root).unwrap()));

        fs::rename(&target, &retired).unwrap();
        assert!(
            Command::new("cp")
                .arg("-R")
                .arg(&retired)
                .arg(&target)
                .status()
                .unwrap()
                .success()
        );
        let after = library.session(&root).unwrap();
        assert!(!Arc::ptr_eq(&before, &after));
        assert!(Arc::ptr_eq(&after, &library.session(&root).unwrap()));
    }

    #[cfg(unix)]
    #[test]
    fn replacing_only_the_symlinked_repository_reopens_the_session() {
        assert_session_reopens_after_symlink_target_replacement("repo");
    }

    #[cfg(unix)]
    #[test]
    fn replacing_only_the_symlinked_working_copy_reopens_the_session() {
        assert_session_reopens_after_symlink_target_replacement("working_copy");
    }

    #[test]
    fn overlapping_reads_share_only_the_same_immutable_range_and_release_it() {
        let mut reads = SharedDiffs::default();
        let key = (
            JjCommitId::from_bytes(&[1; 20]),
            JjCommitId::from_bytes(&[2; 20]),
        );
        let first = reads.join(key.clone());
        let second = reads.join(key.clone());
        let other = reads.join((key.1.clone(), key.0.clone()));
        let diff = ReviewDiff {
            range: DiffRange {
                base: our_commit(&key.0),
                head: our_commit(&key.1),
            },
            files: Vec::new(),
        };
        first.finish(|| Ok(diff.clone())).expect("first read");
        assert_eq!(
            second
                .finish(|| panic!("rendered twice"))
                .expect("shared read"),
            diff
        );
        assert!(
            other
                .finish(|| Err(invalid("different range".into())))
                .is_err()
        );
        assert!(
            reads
                .join(key.clone())
                .finish(|| Err(invalid("retry".into())))
                .is_err()
        );
        assert_eq!(
            reads.join(key).finish(|| Ok(diff.clone())).expect("retry"),
            diff
        );
    }
}
